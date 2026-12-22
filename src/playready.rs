//! Native Windows PlayReady playback for SoundCloud's CENC HLS streams.
//!
//! The CDM, license session and Media Foundation media engine live on one
//! dedicated MTA thread. Commands are short synchronous messages; playback
//! position/state is exposed through shared atomics-like snapshots so the UI
//! never blocks on the media pipeline.

use std::path::Path;
use std::sync::mpsc::{self, Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;

use crate::playready_win::PlayReadyEngine;

pub(crate) const PLAYREADY_ORIGIN: &str = "{6f5c6f7e-3b9b-4c0b-9b0d-1f6f1b7c4d21}";
const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);

/// Warms the PlayReady CDM/PMP trusted-input stack in the background so the
/// first protected track does not pay the several-second cold start.
pub fn start_prewarm(store_path: std::path::PathBuf, cache_dir: std::path::PathBuf) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::fs::create_dir_all(&store_path);
    let _ = std::thread::Builder::new()
        .name("sc-playready-warm".into())
        .spawn(move || {
            let Some(store) = store_path.to_str() else {
                return;
            };
            // If a protected track is already cached, use its PSSH to warm the
            // cold GenerateRequest/session path as well.
            let mut cached_pssh = None;
            if let Ok(entries) = std::fs::read_dir(&cache_dir) {
                let mut paths: Vec<_> = entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| {
                        matches!(
                            path.extension().and_then(|e| e.to_str()),
                            Some("mp4" | "mp3")
                        )
                    })
                    .collect();
                paths.sort();
                for path in paths {
                    if let Some(pssh) = crate::fmp4::playready_pssh_file(&path) {
                        cached_pssh = Some(pssh);
                        break;
                    }
                }
            }
            match PlayReadyEngine::warm(store, PLAYREADY_ORIGIN, cached_pssh.as_deref()) {
                Ok(engine) => {
                    let _keep_alive = engine;
                    loop {
                        std::thread::park_timeout(Duration::from_secs(3600));
                    }
                }
                Err(_) => {}
            }
        });
}

pub struct LicenseRequest {
    pub headers: Vec<(String, String)>,
    pub challenge: Vec<u8>,
}

fn decode_utf16le(bytes: &[u8]) -> String {
    let units = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
    char::decode_utf16(units)
        .map(|r| r.unwrap_or('\u{fffd}'))
        .collect()
}

fn tag_text<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut rest = xml;
    while let Some(pos) = rest.find(&open) {
        let after = &rest[pos + open.len()..];
        let after = if after
            .chars()
            .next()
            .is_some_and(|c| c == '>' || c.is_whitespace())
        {
            after
        } else {
            rest = after;
            continue;
        };
        let Some(gt) = after.find('>') else {
            return None;
        };
        let body = &after[gt + 1..];
        let Some(end) = body.find(&close) else {
            return None;
        };
        return Some(body[..end].trim());
    }
    None
}

/// Parses the PlayReady KeyMessage XML (UTF-16LE) returned by the CDM into
/// the SOAP headers and decoded challenge body for the license HTTP request.
pub fn parse_license_request(message: &[u8]) -> Result<LicenseRequest> {
    if message.len() < 2 || message.len() % 2 != 0 {
        bail!("PlayReady license message is malformed");
    }
    let xml = decode_utf16le(message);
    let mut headers = Vec::new();
    let mut rest = xml.as_str();
    while let Some(pos) = rest.find("<HttpHeader>") {
        let after = &rest[pos + "<HttpHeader>".len()..];
        let Some(end) = after.find("</HttpHeader>") else {
            break;
        };
        let block = &after[..end];
        if let (Some(name), Some(value)) = (tag_text(block, "name"), tag_text(block, "value")) {
            headers.push((name.to_string(), value.to_string()));
        }
        rest = &after[end + "</HttpHeader>".len()..];
    }
    let challenge_b64 =
        tag_text(&xml, "Challenge").ok_or_else(|| anyhow!("PlayReady challenge is missing"))?;
    let challenge = base64::engine::general_purpose::STANDARD
        .decode(challenge_b64.split_whitespace().collect::<String>())
        .context("decode PlayReady challenge")?;
    if challenge.is_empty() {
        bail!("PlayReady challenge is empty");
    }
    Ok(LicenseRequest { headers, challenge })
}

#[derive(Default)]
struct PlaybackState {
    position: f64,
    duration: f64,
    paused: bool,
    finished: bool,
    error: Option<String>,
}

enum Command {
    UpdateLicense {
        license: Vec<u8>,
        reply: SyncSender<Result<()>>,
    },
    Load {
        file_url: String,
        volume: f32,
        reply: SyncSender<Result<()>>,
    },
    Preload {
        file_url: String,
        reply: SyncSender<Result<()>>,
    },
    Pause,
    Resume,
    Seek(f64),
    SetVolume(f32),
    Stop,
}

/// A licensed CDM session that can later be attached to a Media Foundation
/// playback engine. Dropping it shuts down the worker and releases the CDM.
pub struct ProtectedAudio {
    tx: Option<mpsc::Sender<Command>>,
    join: Option<JoinHandle<()>>,
    state: Arc<Mutex<PlaybackState>>,
    duration_hint: Duration,
}

impl ProtectedAudio {
    /// Creates the native CDM/session and returns the worker plus the
    /// PlayReady license challenge to POST to SoundCloud.
    pub fn prepare(pssh: Vec<u8>, store_path: &Path, origin_id: &str) -> Result<(Self, Vec<u8>)> {
        std::fs::create_dir_all(store_path).context("create PlayReady store")?;
        let store = store_path
            .to_str()
            .ok_or_else(|| anyhow!("PlayReady store path is not UTF-8"))?
            .to_owned();
        let origin = origin_id.to_owned();
        let (tx, rx) = mpsc::channel::<Command>();
        let (ready_tx, ready_rx) = sync_channel::<Result<Vec<u8>>>(1);
        let state = Arc::new(Mutex::new(PlaybackState::default()));
        let shared = state.clone();
        let join = std::thread::Builder::new()
            .name("sc-playready".into())
            .spawn(move || worker_main(pssh, store, origin, rx, ready_tx, shared))
            .context("start PlayReady worker")?;
        let challenge = match ready_rx.recv_timeout(COMMAND_TIMEOUT) {
            Ok(Ok(challenge)) => challenge,
            Ok(Err(e)) => {
                let _ = join.join();
                return Err(e);
            }
            Err(_) => {
                let _ = tx.send(Command::Stop);
                let _ = join.join();
                bail!("PlayReady startup timed out");
            }
        };
        Ok((
            Self {
                tx: Some(tx),
                join: Some(join),
                state,
                duration_hint: Duration::ZERO,
            },
            challenge,
        ))
    }

    pub fn update_license(&self, license: Vec<u8>) -> Result<()> {
        let (reply, wait) = sync_channel(1);
        self.send(Command::UpdateLicense { license, reply })?;
        wait.recv_timeout(COMMAND_TIMEOUT)
            .map_err(|_| anyhow!("PlayReady license update timed out"))?
    }

    pub fn load(&mut self, path: &Path, duration: Duration, volume: f32) -> Result<()> {
        self.duration_hint = duration;
        let url =
            url::Url::from_file_path(path).map_err(|_| anyhow!("invalid protected media path"))?;
        let file_url = url.to_string();
        let (reply, wait) = sync_channel(1);
        self.send(Command::Load {
            file_url,
            volume,
            reply,
        })?;
        wait.recv_timeout(COMMAND_TIMEOUT)
            .map_err(|_| anyhow!("PlayReady media open timed out"))?
    }

    /// Opens the protected file and prepares the MediaEngine paused, so when
    /// the track becomes current only Play/volume changes are needed.
    pub fn preload(&mut self, path: &Path) -> Result<()> {
        let url =
            url::Url::from_file_path(path).map_err(|_| anyhow!("invalid protected media path"))?;
        let file_url = url.to_string();
        let (reply, wait) = sync_channel(1);
        self.send(Command::Preload { file_url, reply })?;
        wait.recv_timeout(COMMAND_TIMEOUT)
            .map_err(|_| anyhow!("PlayReady media preload timed out"))?
    }

    pub fn pause(&self) {
        let _ = self.send(Command::Pause);
    }

    pub fn resume(&self) {
        let _ = self.send(Command::Resume);
    }

    pub fn seek(&self, pos: Duration) {
        let _ = self.send(Command::Seek(pos.as_secs_f64()));
    }

    pub fn set_volume(&self, volume: f32) {
        let _ = self.send(Command::SetVolume(volume));
    }

    pub fn position(&self) -> Duration {
        let raw = self.state.lock().ok().map(|s| s.position).unwrap_or(0.0);
        let seconds = if raw.is_finite() { raw.max(0.0) } else { 0.0 };
        Duration::from_secs_f64(seconds).min(self.duration())
    }

    pub fn duration(&self) -> Duration {
        let media = self.state.lock().ok().map(|s| s.duration).unwrap_or(0.0);
        if media.is_finite() && media > 0.0 {
            Duration::from_secs_f64(media)
        } else {
            self.duration_hint
        }
    }

    pub fn is_paused(&self) -> bool {
        self.state.lock().ok().is_some_and(|s| s.paused)
    }

    pub fn is_finished(&self) -> bool {
        self.state.lock().ok().is_some_and(|s| s.finished)
    }

    pub fn take_error(&self) -> Option<String> {
        self.state.lock().ok().and_then(|mut s| s.error.take())
    }

    pub fn stop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Command::Stop);
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }

    fn send(&self, command: Command) -> Result<()> {
        self.tx
            .as_ref()
            .ok_or_else(|| anyhow!("PlayReady player is stopped"))?
            .send(command)
            .map_err(|_| anyhow!("PlayReady player is stopped"))
    }
}

impl Drop for ProtectedAudio {
    fn drop(&mut self) {
        self.stop();
    }
}

fn worker_main(
    pssh: Vec<u8>,
    store_path: String,
    origin_id: String,
    rx: Receiver<Command>,
    ready: SyncSender<Result<Vec<u8>>>,
    state: Arc<Mutex<PlaybackState>>,
) {
    let (mut engine, challenge) = match PlayReadyEngine::create(&pssh, &store_path, &origin_id) {
        Ok(created) => created,
        Err(e) => {
            let _ = ready.send(Err(anyhow!("не удалось запустить PlayReady: {e}")));
            return;
        }
    };
    if challenge.is_empty() {
        let _ = ready.send(Err(anyhow!("PlayReady не выдал запрос лицензии")));
        return;
    }
    if ready.send(Ok(challenge)).is_err() {
        return;
    }

    let mut loaded = false;
    'worker: loop {
        let command = if loaded {
            rx.recv_timeout(Duration::from_millis(15))
        } else {
            rx.recv_timeout(Duration::from_millis(200))
        };
        match command {
            Ok(Command::UpdateLicense { license, reply }) => {
                let res = engine
                    .update_license(&license)
                    .map_err(|e| anyhow!("лицензия PlayReady отклонена: {e}"));
                let _ = reply.send(res);
            }
            Ok(Command::Preload { file_url, reply }) => {
                let res = if loaded {
                    Ok(())
                } else {
                    engine
                        .open(&file_url, false, 0.0)
                        .and_then(|_| engine.prestart_muted())
                        .map_err(|e| anyhow!("не удалось подготовить защищённый трек: {e}"))
                };
                if res.is_ok() {
                    loaded = true;
                }
                let _ = reply.send(res);
            }
            Ok(Command::Load {
                file_url,
                volume,
                reply,
            }) => {
                let res = if loaded {
                    engine.set_volume(volume as f64);
                    engine
                        .start_playback()
                        .map_err(|e| anyhow!("не удалось запустить защищённый трек: {e}"))
                } else {
                    engine
                        .open(&file_url, true, volume as f64)
                        .map_err(|e| anyhow!("не удалось открыть защищённый трек: {e}"))
                };
                if res.is_ok() {
                    loaded = true;
                }
                let _ = reply.send(res);
            }
            Ok(Command::Pause) => engine.pause(),
            Ok(Command::Resume) => engine.play(),
            Ok(Command::Seek(seconds)) => {
                let _ = engine.seek(seconds);
            }
            Ok(Command::SetVolume(volume)) => engine.set_volume(volume as f64),
            Ok(Command::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break 'worker,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        engine.pump();
        if loaded {
            if let Ok(mut s) = state.lock() {
                s.position = engine.position().max(0.0);
                s.duration = engine.duration().max(0.0);
                s.paused = engine.is_paused();
                s.finished = engine.is_finished();
                if s.error.is_none() {
                    if let Some(error) = engine.take_error() {
                        s.error = Some(error);
                    }
                }
            }
        }
    }
    engine.shutdown();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_key_message() {
        let xml = "<PlayReadyKeyMessage type=\"LicenseAcquisition\"><LicenseAcquisition Version=\"1\"><Challenge encoding=\"base64encoded\">AQID</Challenge><HttpHeaders><HttpHeader><name>Content-Type</name><value>text/xml; charset=utf-8</value></HttpHeader></HttpHeaders></LicenseAcquisition></PlayReadyKeyMessage>";
        let mut bytes = Vec::new();
        for unit in xml.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let req = parse_license_request(&bytes).unwrap();
        assert_eq!(req.challenge, vec![1, 2, 3]);
        assert_eq!(req.headers[0].0, "Content-Type");
    }
}
