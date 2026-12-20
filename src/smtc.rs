//! Windows System Media Transport Controls (SMTC) integration.
//!
//! Exposes the current track, playback state and timeline to Windows media
//! controls (hardware media keys, Bluetooth headsets, the Windows media
//! flyout, Phone Link, etc.). Button presses and seek requests are queued and
//! handled from `App::logic`, so they work even when the window is hidden.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Foundation::{TimeSpan, TypedEventHandler, Uri};
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, MusicDisplayProperties,
    PlaybackPositionChangeRequestedEventArgs, SystemMediaTransportControls,
    SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
    SystemMediaTransportControlsDisplayUpdater, SystemMediaTransportControlsTimelineProperties,
};
use windows::Storage::Streams::{
    DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
use windows::core::HSTRING;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaCommand {
    Play,
    Pause,
    Next,
    Previous,
    Seek(f64),
}

static COMMANDS: Mutex<VecDeque<MediaCommand>> = Mutex::new(VecDeque::new());
static CONTEXT: Mutex<Option<egui::Context>> = Mutex::new(None);

pub fn take_commands() -> Vec<MediaCommand> {
    let mut queue = match COMMANDS.lock() {
        Ok(q) => q,
        Err(poisoned) => poisoned.into_inner(),
    };
    queue.drain(..).collect()
}

fn push_command(command: MediaCommand) {
    if let Ok(mut queue) = COMMANDS.lock() {
        queue.push_back(command);
    }
    if let Ok(slot) = CONTEXT.lock()
        && let Some(ctx) = slot.as_ref()
    {
        ctx.request_repaint();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlaybackState {
    Playing,
    Paused,
}

pub struct NowPlaying<'a> {
    pub id: u64,
    pub title: &'a str,
    pub artist: &'a str,
    pub duration: Duration,
    pub cover_url: Option<&'a str>,
}

pub struct MediaControls {
    controls: SystemMediaTransportControls,
    updater: SystemMediaTransportControlsDisplayUpdater,
    music: MusicDisplayProperties,
    timeline: SystemMediaTransportControlsTimelineProperties,
    button_token: Option<i64>,
    position_token: Option<i64>,
    enabled: bool,
    track: Option<(u64, Duration)>,
    cover_url: Option<String>,
    state: Option<PlaybackState>,
    last_position: Option<Duration>,
    last_timeline_at: Instant,
}

impl MediaControls {
    pub fn install<H: HasWindowHandle>(provider: &H, ctx: &egui::Context) -> Option<Self> {
        let handle = provider.window_handle().ok()?;
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return None;
        };
        let hwnd = HWND(win32.hwnd.get() as *mut std::ffi::c_void);
        let _ = unsafe {
            windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            )
        };
        match unsafe { Self::install_hwnd(hwnd, ctx) } {
            Ok(controls) => Some(controls),
            Err(e) => {
                eprintln!("system media transport controls unavailable: {e}");
                None
            }
        }
    }

    unsafe fn install_hwnd(hwnd: HWND, ctx: &egui::Context) -> windows::core::Result<Self> {
        let interop: ISystemMediaTransportControlsInterop = windows::core::factory::<
            SystemMediaTransportControls,
            ISystemMediaTransportControlsInterop,
        >()?;
        let controls: SystemMediaTransportControls = unsafe { interop.GetForWindow(hwnd) }?;
        let updater = controls.DisplayUpdater()?;
        updater.SetType(MediaPlaybackType::Music)?;
        let music = updater.MusicProperties()?;
        let timeline = SystemMediaTransportControlsTimelineProperties::new()?;

        controls.SetIsEnabled(false)?;
        controls.SetIsPlayEnabled(true)?;
        controls.SetIsPauseEnabled(true)?;
        controls.SetIsNextEnabled(true)?;
        controls.SetIsPreviousEnabled(true)?;
        controls.SetIsStopEnabled(false)?;
        controls.SetIsFastForwardEnabled(false)?;
        controls.SetIsRewindEnabled(false)?;

        let button_handler = TypedEventHandler::<
            SystemMediaTransportControls,
            SystemMediaTransportControlsButtonPressedEventArgs,
        >::new(move |_, args| {
            if let Ok(args) = args.ok()
                && let Ok(button) = args.Button()
            {
                let command = match button {
                    SystemMediaTransportControlsButton::Play => Some(MediaCommand::Play),
                    SystemMediaTransportControlsButton::Pause => Some(MediaCommand::Pause),
                    SystemMediaTransportControlsButton::Next => Some(MediaCommand::Next),
                    SystemMediaTransportControlsButton::Previous => Some(MediaCommand::Previous),
                    SystemMediaTransportControlsButton::Stop => Some(MediaCommand::Pause),
                    _ => None,
                };
                if let Some(command) = command {
                    push_command(command);
                }
            }
            Ok(())
        });
        let button_token = controls.ButtonPressed(&button_handler)?;

        let position_handler = TypedEventHandler::<
            SystemMediaTransportControls,
            PlaybackPositionChangeRequestedEventArgs,
        >::new(|_, args| {
            if let Ok(args) = args.ok()
                && let Ok(position) = args.RequestedPlaybackPosition()
            {
                let seconds = position.Duration as f64 / 10_000_000.0;
                push_command(MediaCommand::Seek(seconds.max(0.0)));
            }
            Ok(())
        });
        let position_token = controls.PlaybackPositionChangeRequested(&position_handler)?;

        if let Ok(mut slot) = CONTEXT.lock() {
            *slot = Some(ctx.clone());
        }

        Ok(Self {
            controls,
            updater,
            music,
            timeline,
            button_token: Some(button_token),
            position_token: Some(position_token),
            enabled: false,
            track: None,
            cover_url: None,
            state: None,
            last_position: None,
            last_timeline_at: Instant::now() - Duration::from_secs(10),
        })
    }

    /// Pushes the current player state into SMTC. Safe to call every frame;
    /// COM calls are deduplicated and throttled internally.
    pub fn sync(
        &mut self,
        playing: Option<NowPlaying<'_>>,
        is_playing: bool,
        loading: bool,
        position: Duration,
    ) -> Option<String> {
        let Some(track) = playing else {
            if self.enabled {
                let _ = self
                    .controls
                    .SetPlaybackStatus(MediaPlaybackStatus::Stopped);
                let _ = self.updater.ClearAll();
                let _ = self.updater.Update();
                let _ = self.controls.SetIsEnabled(false);
                self.enabled = false;
            }
            self.track = None;
            self.cover_url = None;
            self.state = None;
            self.last_position = None;
            return None;
        };

        let track_changed = self.track != Some((track.id, track.duration));
        if !self.enabled {
            let _ = self.controls.SetIsEnabled(true);
            self.enabled = true;
        }
        let mut cover_request = None;
        if track_changed {
            // Reset stale metadata/thumbnail before filling in the new track.
            let _ = self.updater.ClearAll();
            let _ = self.updater.SetType(MediaPlaybackType::Music);
            if let Ok(music) = self.updater.MusicProperties() {
                self.music = music;
            }
            let title = HSTRING::from(track.title);
            let artist = HSTRING::from(track.artist);
            let empty = HSTRING::new();
            let _ = self.music.SetTitle(&title);
            let _ = self.music.SetArtist(&artist);
            let _ = self.music.SetAlbumArtist(&artist);
            let _ = self.music.SetAlbumTitle(&empty);
            self.cover_url = track.cover_url.map(str::to_owned);
            if let Some(url) = track.cover_url {
                // Set an immediate URI-based preview when Windows can fetch it;
                // the backend fetch below replaces it with bytes loaded through
                // the app's own proxy/mirror path.
                if let Ok(uri) = Uri::CreateUri(&HSTRING::from(url))
                    && let Ok(stream) = RandomAccessStreamReference::CreateFromUri(&uri)
                {
                    let _ = self.updater.SetThumbnail(&stream);
                }
                cover_request = Some(url.to_string());
            }
            let ticks = duration_ticks(track.duration);
            let _ = self.timeline.SetStartTime(TimeSpan { Duration: 0 });
            let _ = self.timeline.SetMinSeekTime(TimeSpan { Duration: 0 });
            let _ = self.timeline.SetEndTime(TimeSpan { Duration: ticks });
            let _ = self.timeline.SetMaxSeekTime(TimeSpan { Duration: ticks });
            let _ = self.timeline.SetPosition(TimeSpan { Duration: 0 });
            let _ = self.controls.UpdateTimelineProperties(&self.timeline);
            let _ = self.updater.Update();
            self.track = Some((track.id, track.duration));
            self.last_position = None;
        }

        let state = if is_playing && !loading {
            PlaybackState::Playing
        } else {
            PlaybackState::Paused
        };
        if self.state != Some(state) {
            let status = match state {
                PlaybackState::Playing => MediaPlaybackStatus::Playing,
                PlaybackState::Paused => MediaPlaybackStatus::Paused,
            };
            let _ = self.controls.SetPlaybackStatus(status);
            self.state = Some(state);
        }

        let clamped = if track.duration.is_zero() {
            position
        } else {
            position.min(track.duration)
        };
        let timeline_due = match self.last_position {
            None => true,
            Some(last) => {
                let moved = last.abs_diff(clamped) >= Duration::from_millis(400);
                let periodic = state == PlaybackState::Playing
                    && self.last_timeline_at.elapsed() >= Duration::from_secs(1);
                moved || periodic
            }
        };
        if timeline_due {
            let _ = self.timeline.SetPosition(TimeSpan {
                Duration: duration_ticks(clamped),
            });
            let _ = self.controls.UpdateTimelineProperties(&self.timeline);
            self.last_position = Some(clamped);
            self.last_timeline_at = Instant::now();
        }
        cover_request
    }

    /// Replaces the current track's artwork with bytes fetched by the app
    /// (so mirrors/proxy work the same way as for in-app covers).
    pub fn set_cover(&mut self, url: &str, bytes: &[u8]) {
        if !self.enabled || bytes.is_empty() || self.cover_url.as_deref() != Some(url) {
            return;
        }
        if let Ok(stream) = stream_reference_from_bytes(bytes) {
            let _ = self.updater.SetThumbnail(&stream);
            let _ = self.updater.Update();
        }
    }
}

impl Drop for MediaControls {
    fn drop(&mut self) {
        if let Some(token) = self.button_token.take() {
            let _ = self.controls.RemoveButtonPressed(token);
        }
        if let Some(token) = self.position_token.take() {
            let _ = self.controls.RemovePlaybackPositionChangeRequested(token);
        }
        let _ = self.controls.SetIsEnabled(false);
        if let Ok(mut slot) = CONTEXT.lock() {
            *slot = None;
        }
    }
}

fn stream_reference_from_bytes(bytes: &[u8]) -> windows::core::Result<RandomAccessStreamReference> {
    let stream = InMemoryRandomAccessStream::new()?;
    let output = stream.GetOutputStreamAt(0)?;
    let writer = DataWriter::CreateDataWriter(&output)?;
    writer.WriteBytes(bytes)?;
    writer.StoreAsync()?.join()?;
    writer.FlushAsync()?.join()?;
    let _ = writer.Close();
    stream.Seek(0)?;
    RandomAccessStreamReference::CreateFromStream(&stream)
}

fn duration_ticks(duration: Duration) -> i64 {
    (duration.as_nanos() / 100).min(i64::MAX as u128) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_ticks_use_100ns_units() {
        assert_eq!(duration_ticks(Duration::from_secs(1)), 10_000_000);
        assert_eq!(duration_ticks(Duration::from_millis(250)), 2_500_000);
    }
}
