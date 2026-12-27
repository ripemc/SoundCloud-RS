mod bass;
use std::fs::File;
use std::path::Path;
use std::sync::{Arc, atomic::Ordering};
use std::time::Duration;

use anyhow::{Context, Result};
use rodio::{Decoder, MixerDeviceSink, Player};

/// Lowest supported output volume: 0 is full mute (reachable at the far-left
/// end of the expanded low-volume zone).
pub const VOLUME_MIN: f32 = 0.0;
/// Highest supported output volume (100 on the 0..100 scale).
pub const VOLUME_MAX: f32 = 1.0;

pub struct AudioEngine {
    meter: Arc<bass::Level>,
    player: Option<Player>,
    protected: Option<crate::playready::ProtectedAudio>,
    sink: Option<MixerDeviceSink>,
    volume: f32,
    duration: Duration,
}
impl AudioEngine {
    pub fn new(volume: f32) -> Self {
        Self {
            meter: Default::default(),
            player: None,
            protected: None,
            sink: None,
            volume: volume.clamp(VOLUME_MIN, VOLUME_MAX),
            duration: Duration::ZERO,
        }
    }
    pub fn play_file(&mut self, path: &Path, duration: Duration) -> Result<()> {
        #[cfg(feature = "playback-bench")]
        crate::bench::sample("audio_start");
        if let Some(mut protected) = self.protected.take() {
            protected.stop();
        }
        if self.sink.is_none() {
            self.sink = Some(
                rodio::DeviceSinkBuilder::open_default_sink()
                    .context("Аудиоустройство недоступно")?,
            );
        }
        #[cfg(feature = "playback-bench")]
        crate::bench::sample("device");
        let sink = self.sink.as_ref().unwrap();
        self.player = None;
        let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
        let decoder = Decoder::try_from(file).context("decode audio file")?;
        #[cfg(feature = "playback-bench")]
        crate::bench::sample("decoder");
        let player = Player::connect_new(sink.mixer());
        player.set_volume(self.volume);
        self.meter = Default::default();
        player.append(bass::Meter::new(decoder, self.meter.clone()));
        player.play();
        self.player = Some(player);
        self.duration = duration;
        #[cfg(feature = "playback-bench")]
        crate::bench::sample("playing");
        Ok(())
    }

    pub fn play_protected(
        &mut self,
        mut protected: crate::playready::ProtectedAudio,
        duration: Duration,
    ) -> Result<()> {
        if let Some(p) = &self.player {
            p.stop();
        }
        self.player = None;
        self.sink = None;
        if let Some(mut old) = self.protected.take() {
            old.stop();
        }
        if let Err(e) = protected.start(duration, self.volume) {
            protected.stop();
            return Err(e);
        }
        self.protected = Some(protected);
        self.duration = duration;
        Ok(())
    }

    pub fn set_metering(&self, on: bool) {
        self.meter.enabled.store(on, Ordering::Relaxed);
    }
    pub fn bass(&self) -> Option<f32> {
        if self.is_paused() {
            return Some(0.);
        }
        self.protected
            .is_none()
            .then(|| f32::from_bits(self.meter.value.load(Ordering::Relaxed)))
    }
    pub fn set_background(&self, background: bool) {
        if let Some(p) = &self.protected {
            p.set_background(background);
        }
    }

    pub fn stop(&mut self) {
        if let Some(mut protected) = self.protected.take() {
            protected.stop();
        }
        if let Some(p) = &self.player {
            p.stop();
        }
        self.player = None;
        self.duration = Duration::ZERO;
    }

    // Called at the end of playback, not between adjacent tracks.
    pub fn release(&mut self) {
        self.stop();
        self.sink = None;
    }

    pub fn pause(&self) {
        if let Some(p) = &self.protected {
            p.pause();
        }
        if let Some(p) = &self.player {
            p.pause();
        }
    }

    pub fn resume(&self) {
        if let Some(p) = &self.protected {
            p.resume();
        }
        if let Some(p) = &self.player {
            p.play();
        }
    }

    pub fn toggle(&mut self) {
        if self.protected.is_some() {
            if self.is_paused() {
                self.resume();
            } else {
                self.pause();
            }
            return;
        }
        if let Some(p) = &self.player {
            if p.is_paused() {
                p.play();
            } else {
                p.pause();
            }
        }
    }

    pub fn is_paused(&self) -> bool {
        if let Some(p) = &self.protected {
            return p.is_paused();
        }
        self.player.as_ref().is_some_and(|p| p.is_paused())
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(VOLUME_MIN, VOLUME_MAX);
        if let Some(p) = &self.protected {
            p.set_volume(self.volume);
        }
        if let Some(p) = &self.player {
            p.set_volume(self.volume);
        }
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn seek(&self, pos: Duration) -> Result<()> {
        if let Some(p) = &self.protected {
            p.seek(pos.min(self.duration));
            return Ok(());
        }
        let p = self
            .player
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("nothing playing"))?;
        let max = self.duration.saturating_sub(Duration::from_millis(250));
        p.try_seek(pos.min(max)).context("seek")
    }

    pub fn position(&self) -> Duration {
        if let Some(p) = &self.protected {
            return p.position().min(self.duration);
        }
        self.player
            .as_ref()
            .map(|p| p.get_pos())
            .unwrap_or(Duration::ZERO)
            .min(self.duration)
    }

    pub fn duration(&self) -> Duration {
        self.duration
    }

    pub fn take_error(&self) -> Option<String> {
        self.protected.as_ref().and_then(|p| p.take_error())
    }

    pub fn replay_finished(&self) -> bool {
        self.protected.as_ref().is_some_and(|p| p.replay_finished())
    }

    pub fn is_finished(&self) -> bool {
        if let Some(p) = &self.protected {
            return p.is_finished();
        }
        match &self.player {
            Some(p) => p.empty() && !p.is_paused(),
            None => false,
        }
    }

    pub fn is_active(&self) -> bool {
        self.protected.is_some() || self.player.is_some()
    }
}

#[test]
fn idle_audio_has_no_device() {
    let engine = AudioEngine::new(0.5);
    assert!(engine.sink.is_none());
    assert!(engine.protected.is_none());
    assert_eq!(engine.volume(), 0.5);
}

#[test]
#[ignore = "uses the default output with silent PCM"]
fn silent_playback_pause_seek_resume() {
    let path = std::env::temp_dir().join(format!("sc-audio-test-{}.wav", std::process::id()));
    let mut wav = Vec::from(*b"RIFF");
    let size = 16000u32 * 6;
    wav.extend((size + 36).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(8000u32.to_le_bytes());
    wav.extend(16000u32.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    wav.resize(wav.len() + size as usize, 0);
    std::fs::write(&path, &wav).unwrap();
    let mut engine = AudioEngine::new(0.0);
    engine.play_file(&path, Duration::from_secs(6)).unwrap();
    std::thread::sleep(Duration::from_millis(450));
    assert!(engine.position() > Duration::ZERO);
    engine.pause();
    std::thread::sleep(Duration::from_millis(80));
    assert!(engine.is_paused());
    engine.resume();
    engine.seek(Duration::from_secs(2)).unwrap();
    std::thread::sleep(Duration::from_millis(250));
    assert!(engine.position() >= Duration::from_secs(2));
    engine.release();
    assert!(!engine.is_active());
    assert!(engine.sink.is_none());
    drop(engine);
    std::fs::remove_file(path).unwrap();
}
