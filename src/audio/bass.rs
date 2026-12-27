use rodio::Source;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};

#[derive(Default)]
pub(super) struct Level {
    pub enabled: AtomicBool,
    pub value: AtomicU32,
}

// Audio thread only. Forward samples verbatim, publish one peak per ~12 ms.
// Average the channels before two low-pass stages, without storing PCM.
pub(super) struct Meter<S> {
    source: S,
    level: Arc<Level>,
    active: bool,
    block: usize,
    remaining: usize,
    channels: usize,
    channel: usize,
    sum: f32,
    alpha: f32,
    low: f32,
    filtered: f32,
    peak: f32,
    display: f32,
}
impl<S: Source> Meter<S> {
    pub fn new(source: S, level: Arc<Level>) -> Self {
        let rate = source.sample_rate().get() as f32;
        let channels = source.channels().get() as usize;
        let block = (rate / 80.).max(1.) as usize * channels;
        Self {
            source,
            level,
            active: false,
            block,
            remaining: 0,
            channels,
            channel: 0,
            sum: 0.,
            alpha: 1. - (-std::f32::consts::TAU * 140. / rate).exp(),
            low: 0.,
            filtered: 0.,
            peak: 0.,
            display: 0.,
        }
    }
    fn reset(&mut self) {
        self.low = 0.;
        self.filtered = 0.;
        self.sum = 0.;
        self.channel = 0;
        self.peak = 0.;
        self.display = 0.;
        self.level.value.store(0, Ordering::Relaxed);
    }
}
impl<S: Source> Iterator for Meter<S> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        let sample = self.source.next()?;
        if self.remaining == 0 {
            let enabled = self.level.enabled.load(Ordering::Relaxed);
            if self.active && enabled {
                self.display = (self.peak * 2.).min(1.).max(self.display * 0.91);
                self.level
                    .value
                    .store(self.display.to_bits(), Ordering::Relaxed);
                self.peak = 0.;
            } else if self.active {
                self.reset()
            }
            self.active = enabled;
            self.remaining = self.block;
        }
        self.remaining -= 1;
        if self.active {
            self.sum += sample;
            self.channel += 1;
            if self.channel == self.channels {
                self.low += self.alpha * (self.sum / self.channels as f32 - self.low);
                self.filtered += self.alpha * (self.low - self.filtered);
                self.peak = self.peak.max(self.filtered.abs());
                self.channel = 0;
                self.sum = 0.;
            }
        }
        Some(sample)
    }
}
impl<S: Source> Source for Meter<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.source.current_span_len()
    }
    fn channels(&self) -> rodio::ChannelCount {
        self.source.channels()
    }
    fn sample_rate(&self) -> rodio::SampleRate {
        self.source.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.source.total_duration()
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        self.source.try_seek(pos)?;
        self.reset();
        self.remaining = 0;
        Ok(())
    }
}
#[test]
fn detects_bass_without_changing_samples() {
    let measure = |hz: f32| {
        let level = Arc::new(Level::default());
        level.enabled.store(true, Ordering::Relaxed);
        let samples: Vec<_> = (0..12000)
            .map(|i| 0.3 * (i as f32 * std::f32::consts::TAU * hz / 48000.).sin())
            .collect();
        let src = rodio::buffer::SamplesBuffer::new(
            1.try_into().unwrap(),
            48000.try_into().unwrap(),
            samples.clone(),
        );
        let mut meter = Meter::new(src, level.clone());
        assert!(
            meter
                .by_ref()
                .take(10000)
                .eq(samples.iter().copied().take(10000))
        );
        let v = f32::from_bits(level.value.load(Ordering::Relaxed));
        level.enabled.store(false, Ordering::Relaxed);
        assert!(meter.eq(samples.into_iter().skip(10000)));
        assert_eq!(level.value.load(Ordering::Relaxed), 0);
        v
    };
    assert!(measure(60.) > 0.4 && measure(1500.) < 0.05);
}
