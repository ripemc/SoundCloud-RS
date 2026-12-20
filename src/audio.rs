use std::fs::File;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use rodio::{Decoder, MixerDeviceSink, Player};

/// Lowest supported output volume: 0 is full mute (reachable at the far-left
/// end of the expanded low-volume zone).
pub const VOLUME_MIN: f32 = 0.0;
/// Highest supported output volume (100 on the 0..100 scale).
pub const VOLUME_MAX: f32 = 1.0;

pub struct AudioEngine {
    player: Option<Player>,
    sink: Option<MixerDeviceSink>,
    volume: f32,
    duration: Duration,
}
impl AudioEngine {
    pub fn new(volume: f32) -> Self {
        Self {
            player: None,
            sink: None,
            volume: volume.clamp(VOLUME_MIN, VOLUME_MAX),
            duration: Duration::ZERO,
        }
    }
    pub fn play_file(&mut self, path: &Path, duration: Duration) -> Result<()> {
        #[cfg(feature = "playback-bench")]
        crate::bench::sample("audio_start");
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
        player.append(decoder);
        player.play();
        self.player = Some(player);
        self.duration = duration;
        #[cfg(feature = "playback-bench")]
        crate::bench::sample("playing");
        Ok(())
    }

    pub fn stop(&mut self) {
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
        if let Some(p) = &self.player {
            p.pause();
        }
    }

    pub fn resume(&self) {
        if let Some(p) = &self.player {
            p.play();
        }
    }

    pub fn toggle(&mut self) {
        if let Some(p) = &self.player {
            if p.is_paused() {
                p.play();
            } else {
                p.pause();
            }
        }
    }

    pub fn is_paused(&self) -> bool {
        self.player.as_ref().is_some_and(|p| p.is_paused())
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(VOLUME_MIN, VOLUME_MAX);
        if let Some(p) = &self.player {
            p.set_volume(self.volume);
        }
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn seek(&self, pos: Duration) -> Result<()> {
        let p = self
            .player
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("nothing playing"))?;
        let max = self.duration.saturating_sub(Duration::from_millis(250));
        p.try_seek(pos.min(max)).context("seek")
    }

    pub fn position(&self) -> Duration {
        self.player
            .as_ref()
            .map(|p| p.get_pos())
            .unwrap_or(Duration::ZERO)
            .min(self.duration)
    }

    pub fn duration(&self) -> Duration {
        self.duration
    }

    pub fn is_finished(&self) -> bool {
        match &self.player {
            Some(p) => p.empty() && !p.is_paused(),
            None => false,
        }
    }

    pub fn is_active(&self) -> bool {
        self.player.is_some()
    }
}

#[test]
fn idle_audio_has_no_device() {
    let engine = AudioEngine::new(0.5);
    assert!(engine.sink.is_none());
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
    std::fs::write(&path, wav).unwrap();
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
