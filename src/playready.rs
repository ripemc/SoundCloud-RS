//! Native Windows PlayReady playback for SoundCloud's CENC HLS streams.
//!
//! The CDM, license session and Media Foundation media engine live on one
//! dedicated MTA thread. Playback commands are asynchronous and
//! the worker publishes snapshots without holding the mutex across COM calls. The UI
//! never blocks on the media pipeline.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;

use crate::playready_win::PlayReadyEngine;

pub(crate) const PLAYREADY_ORIGIN: &str = "{6f5c6f7e-3b9b-4c0b-9b0d-1f6f1b7c4d21}";
const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);

pub(crate) const START_TIMEOUT: Duration = Duration::from_secs(30);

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
        reply: oneshot::Sender<Result<()>>,
    },
    Start(f32),
    Preload {
        file_url: String,
        reply: oneshot::Sender<Result<()>>,
    },
    Replay,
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
    cancelled: Arc<AtomicBool>,
    background: Arc<AtomicBool>,
    state: Arc<Mutex<PlaybackState>>,
    duration_hint: Duration,
}

impl ProtectedAudio {
    /// Creates the native CDM/session and returns the worker plus the
    /// PlayReady license challenge to POST to SoundCloud.
    pub async fn prepare(
        pssh: Vec<u8>,
        store_path: &Path,
        origin_id: &str,
        ctx: egui::Context,
    ) -> Result<(Self, Vec<u8>)> {
        tokio::fs::create_dir_all(store_path)
            .await
            .context("create PlayReady store")?;
        let store = store_path
            .to_str()
            .ok_or_else(|| anyhow!("PlayReady store path is not UTF-8"))?
            .to_owned();
        let origin = origin_id.to_owned();
        let (tx, rx) = mpsc::channel::<Command>();
        let (ready_tx, ready_rx) = oneshot::channel::<Result<Vec<u8>>>();
        let state = Arc::new(Mutex::new(PlaybackState::default()));
        let shared = state.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let background = Arc::new(AtomicBool::new(false));
        let control = WorkerControl {
            cancelled: cancelled.clone(),
            background: background.clone(),
            ctx,
        };
        std::thread::Builder::new()
            .name("sc-playready".into())
            .spawn(move || worker_main(pssh, store, origin, rx, ready_tx, shared, control))
            .context("start PlayReady worker")?;
        let challenge = tokio::time::timeout(COMMAND_TIMEOUT, ready_rx)
            .await
            .context("PlayReady startup timed out")?
            .context("PlayReady worker exited")??;
        Ok((
            Self {
                tx: Some(tx),
                cancelled,
                background,
                state,
                duration_hint: Duration::ZERO,
            },
            challenge,
        ))
    }

    pub async fn update_license(&self, license: Vec<u8>) -> Result<()> {
        let (reply, wait) = oneshot::channel();
        self.send(Command::UpdateLicense { license, reply })?;
        tokio::time::timeout(COMMAND_TIMEOUT, wait)
            .await
            .context("PlayReady license update timed out")?
            .context("PlayReady worker exited")?
    }

    pub fn start(&mut self, duration: Duration, volume: f32) -> Result<()> {
        self.duration_hint = duration;
        self.send(Command::Start(volume))
    }

    pub fn set_background(&self, background: bool) {
        self.background.store(background, Ordering::Relaxed);
    }

    /// Opens the protected file and prepares the MediaEngine paused, so when
    /// the track becomes current only Play/volume changes are needed.
    pub async fn preload(&mut self, path: &Path) -> Result<()> {
        let url =
            url::Url::from_file_path(path).map_err(|_| anyhow!("invalid protected media path"))?;
        let file_url = url.to_string();
        let (reply, wait) = oneshot::channel();
        self.send(Command::Preload { file_url, reply })?;
        tokio::time::timeout(START_TIMEOUT + Duration::from_secs(5), wait)
            .await
            .context("PlayReady media preload timed out")?
            .context("PlayReady worker exited")?
    }

    pub fn replay_finished(&self) -> bool {
        let Ok(mut snapshot) = self.state.lock() else {
            return false;
        };
        if !snapshot.finished || snapshot.error.is_some() || self.send(Command::Replay).is_err() {
            return false;
        }
        snapshot.finished = false;
        snapshot.paused = false;
        snapshot.position = 0.0;
        true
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
        self.cancelled.store(true, Ordering::Release);
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Command::Stop);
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

struct WorkerControl {
    cancelled: Arc<AtomicBool>,
    background: Arc<AtomicBool>,
    ctx: egui::Context,
}

fn worker_main(
    pssh: Vec<u8>,
    store_path: String,
    origin_id: String,
    rx: Receiver<Command>,
    ready: oneshot::Sender<Result<Vec<u8>>>,
    state: Arc<Mutex<PlaybackState>>,
    WorkerControl {
        cancelled,
        background,
        ctx,
    }: WorkerControl,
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

    let mut media_duration = 0.0;
    let mut started = false;
    let mut paused = false;
    while !cancelled.load(Ordering::Acquire) {
        let command = if started {
            rx.recv_timeout(poll_delay(paused, background.load(Ordering::Relaxed)))
        } else {
            rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        };
        if cancelled.load(Ordering::Acquire) {
            break;
        }
        match command {
            Ok(Command::UpdateLicense { license, reply }) => {
                let res = engine
                    .update_license(&license)
                    .map_err(|e| anyhow!("лицензия PlayReady отклонена: {e}"));
                let _ = reply.send(res);
            }
            Ok(Command::Preload { file_url, reply }) => {
                let res = engine
                    .open(&file_url)
                    .and_then(|_| engine.prestart_muted(&cancelled))
                    .map_err(|e| anyhow!("не удалось подготовить защищённый трек: {e}"));
                let _ = reply.send(res);
            }
            Ok(Command::Start(volume)) => {
                engine.set_volume(volume as f64);
                if let Err(e) = engine.begin_play() {
                    if let Ok(mut snapshot) = state.lock() {
                        snapshot.error = Some(e.to_string());
                    }
                    ctx.request_repaint();
                    break;
                }
                started = true;
            }
            Ok(Command::Replay) => {
                if let Err(e) = engine.replay() {
                    if let Ok(mut snapshot) = state.lock() {
                        snapshot.error = Some(e.to_string());
                    }
                    ctx.request_repaint();
                    break;
                }
                started = true;
            }
            Ok(Command::Pause) => engine.pause(),
            Ok(Command::Resume) => engine.play(),
            Ok(Command::Seek(seconds)) => {
                let _ = engine.seek(seconds);
            }
            Ok(Command::SetVolume(volume)) => engine.set_volume(volume as f64),
            Ok(Command::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if started {
            engine.pump();
            // The UI can read the last snapshot even if a COM call stalls.
            let position = engine.position().max(0.0);
            if media_duration <= 0. {
                media_duration = engine.duration().max(0.0);
            }
            let duration = media_duration;
            let was_paused = paused;
            paused = engine.is_paused();
            let finished = engine.is_finished();
            let error = engine.take_error();
            let failed = error.is_some();
            let wake = was_paused != paused || finished || failed;
            if let Ok(mut s) = state.lock() {
                s.position = position;
                s.duration = duration;
                s.paused = paused;
                s.finished = finished;
                if s.error.is_none() {
                    s.error = error;
                }
            }
            if wake {
                ctx.request_repaint();
            }
            // The UI either reuses this session immediately or drops it on transition.
            if finished {
                started = false;
            }
            if failed {
                break;
            }
        }
    }
    // Drop releases the engine and its runtime on this MTA thread.
}

fn poll_delay(paused: bool, background: bool) -> Duration {
    Duration::from_millis(if paused {
        500
    } else if background {
        220
    } else {
        15
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_polling_is_slower_than_background_and_active_playback() {
        assert!(poll_delay(true, false) > poll_delay(false, true));
        assert!(poll_delay(false, true) > poll_delay(false, false));
    }

    #[test]
    fn start_and_stop_do_not_require_worker_acknowledgement() {
        let (tx, rx) = mpsc::channel();
        let mut audio = ProtectedAudio {
            tx: Some(tx),
            state: Default::default(),
            cancelled: Default::default(),
            background: Default::default(),
            duration_hint: Duration::ZERO,
        };
        audio.start(Duration::from_secs(90), 0.5).unwrap();
        assert_eq!(audio.duration(), Duration::from_secs(90));
        audio.stop();
        assert!(matches!(rx.try_recv(), Ok(Command::Start(_))));
        assert!(matches!(rx.try_recv(), Ok(Command::Stop)));
        assert!(audio.cancelled.load(Ordering::Acquire));
    }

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
