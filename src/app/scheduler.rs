//! Playback ticks, deferred work and frame scheduling.
use super::*;

const SEARCH_DELAY: Duration = Duration::from_millis(260);
const SAVE_DELAY: Duration = Duration::from_secs(2);
pub(crate) const BACKGROUND_DELAY: Duration = Duration::from_secs(10);

pub(super) fn frame_delay(
    busy: bool,
    playing: bool,
    background: bool,
    remaining: Duration,
    interval: Duration,
) -> Option<Duration> {
    if !busy && !playing {
        return None;
    }
    let tick = if background {
        interval
    } else {
        Duration::from_millis(120)
    };
    Some(if playing && remaining <= Duration::from_secs(1) {
        tick.min(Duration::from_millis(60))
    } else {
        tick
    })
}
#[test]
fn background_playback_slows_only_away_from_transition() {
    let far = Duration::from_secs(30);
    let tick = Duration::from_millis(200);
    assert_eq!(frame_delay(false, false, true, far, tick), None);
    assert_eq!(
        frame_delay(false, true, false, far, tick),
        Some(Duration::from_millis(120))
    );
    assert_eq!(frame_delay(false, true, true, far, tick), Some(tick));
    assert_eq!(
        frame_delay(false, true, true, Duration::ZERO, tick),
        Some(Duration::from_millis(60))
    );
    assert_eq!(frame_delay(true, false, true, far, tick), Some(tick));
    assert_eq!(
        frame_delay(false, true, true, far, Duration::from_secs(1)),
        Some(Duration::from_secs(1))
    );
}

impl App {
    #[cfg(feature = "playback-bench")]
    fn benchmark_tick(&mut self) {
        use std::{fs::OpenOptions, io::Write, sync::OnceLock};
        static ROOT: OnceLock<Option<PathBuf>> = OnceLock::new();
        let Some(root) = ROOT.get_or_init(|| {
            let path = PathBuf::from(std::env::var_os("SC_DATA_DIR")?);
            (std::env::var_os("SC_PLAYBACK_BENCH").is_some()
                && path.join("bench.flag").is_file()
                && !path.join("session.bin").exists())
            .then_some(path)
        }) else {
            return;
        };
        // A public, session-free mixed queue exercises real downloads and transitions.
        static START: OnceLock<Instant> = OnceLock::new();
        let sec = START.get_or_init(Instant::now).elapsed().as_secs();
        if sec >= 20
            && self.queue.is_empty()
            && let Ok(raw) = std::fs::read(root.join("mixed.json"))
            && let Ok(tracks) = serde_json::from_slice::<Vec<Track>>(&raw)
            && !tracks.is_empty()
            && tracks.iter().all(Track::is_playable)
        {
            self.audio.set_volume(0.0);
            self.repeat = Repeat::All;
            self.play_track(tracks[0].clone(), tracks, 0);
        }
        if self.audio.position().as_secs() >= 35
            && self.audio.duration().as_secs() > 45
            && self.audio.position().as_secs() + 8 < self.audio.duration().as_secs()
            && root.join("short.flag").is_file()
        {
            let _ = self
                .audio
                .seek(self.audio.duration() - Duration::from_secs(5));
        }
        if self.queue.is_empty()
            && std::env::var_os("SC_BENCH_TRACK").is_some()
            && let Some(track) = self.track_view.as_ref().and_then(|v| v.data.clone())
        {
            self.audio.set_volume(0.);
            let mut test = (*track).clone();
            if let Ok(raw) = std::fs::read(root.join("public-aac.json"))
                && let Ok(t) = serde_json::from_slice::<Track>(&raw)
                && t.id == test.id
                && t.supported_transcodings()
                    .first()
                    .is_some_and(|c| c.is_hls_aac())
            {
                test = t;
            }
            if std::env::var_os("SC_BENCH_FORCE_WIDGET").is_some() {
                test.media = Some(crate::model::Media {
                    transcodings: vec![crate::model::Transcoding {
                        format: crate::model::TranscodingFormat {
                            protocol: "cbc-encrypted-hls".into(),
                            ..Default::default()
                        },
                        ..Default::default()
                    }],
                });
            }
            self.play_track(test.clone(), vec![test], 0);
        }
        // Offline replay uses only test cache entries, never remote URLs.
        if self.queue.is_empty() && root.join("replay.json").is_file() {
            if let Some(tracks) = crate::bench::cached_tracks(root) {
                self.audio.set_volume(0.0);
                self.repeat = if root.join("repeat-one.flag").is_file() {
                    Repeat::One
                } else {
                    Repeat::All
                };
                self.play_track(tracks[0].clone(), tracks, 0);
            }
        }
        if self.search.tracks.error.is_some() && self.queue.is_empty() {
            static RETRIES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            if RETRIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 3 {
                self.trigger_search();
            }
        }
        if self.queue.is_empty() && !self.search.tracks.items.is_empty() {
            let tracks: Vec<_> = self
                .search
                .tracks
                .items
                .iter()
                .filter(|t| t.is_playable())
                .take(3)
                .cloned()
                .collect();
            if let Some(first) = tracks.first().cloned() {
                self.audio.set_volume(0.0);
                self.repeat = Repeat::All;
                self.play_track(first, tracks, 0);
            }
        }

        static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);

        if LAST.swap(sec, std::sync::atomic::Ordering::Relaxed) != sec
            && let Ok(mut log) = OpenOptions::new()
                .create(true)
                .append(true)
                .open(root.join("position.csv"))
        {
            crate::bench::sample(&sec.to_string());
            let _ = writeln!(
                log,
                "{},{},{},{},{}",
                sec,
                self.queue_pos,
                self.audio.position().as_millis(),
                self.audio.is_active(),
                self.player.loading
            );
        }
    }

    pub(super) fn tick(&mut self) {
        #[cfg(feature = "playback-bench")]
        self.benchmark_tick();
        if self.audio.is_active() && !self.player.loading && !self.audio.is_paused() {
            let position = self.audio.position();
            self.player.position = position.as_secs_f64();
            if self.prefetch_pending
                && self.audio.duration().saturating_sub(position) <= Duration::from_secs(45)
            {
                self.prefetch_next();
            }
        }
        if let Some(error) = self.audio.take_error() {
            self.audio.stop();
            self.player.loading = false;
            self.player.downloading_id = None;
            self.toast(
                format!("Не удалось воспроизвести: {error}"),
                ToastKind::Error,
            );
        } else if self.audio.is_active() && self.audio.is_finished() && !self.player.loading {
            self.next_track(true);
        }

        if let Some(last) = self.search.last_edit {
            if last.elapsed() >= SEARCH_DELAY
                && self.search.query.trim() != self.search.submitted
                && !self.search.query.trim().is_empty()
                && matches!(self.route, Route::Search)
            {
                self.search.last_edit = None;
                self.trigger_search();
            }
        }

        if self.settings_dirty && self.last_save.elapsed() >= SAVE_DELAY {
            self.save_settings();
        }

        self.toasts.retain(|t| t.at.elapsed() < t.ttl);
    }

    pub(super) fn busy_loading(&self) -> bool {
        !self.pending_likes.is_empty()
            || self.like_view.is_some()
            || self.player.loading
            || self.login.waiting
            || self.refreshing
            || self.home.popular.loading
            || self.recs.loading
            || self.for_you.loading
            || self.likes.loading
            || self.playlists.loading
            || self.my_tracks.loading
            || self.search.loading_any()
            || self.playlist_view.as_ref().is_some_and(|v| v.loading)
            || self.user_view.as_ref().is_some_and(|v| v.loading)
            || self.track_view.as_ref().is_some_and(|v| v.loading)
            || self.subscriptions.loading
            || !self.subscriptions.in_flight.is_empty()
            || self.follow_view.is_some()
            || (self.net_check_running && self.net_check_open)
    }

    pub(super) fn playing(&self) -> bool {
        self.audio.is_active() && !self.audio.is_paused()
    }

    pub(super) fn deadlines(&self, ctx: &egui::Context) {
        #[cfg(feature = "playback-bench")]
        if self.queue.is_empty()
            && std::env::var_os("SC_PLAYBACK_BENCH").is_some()
            && std::env::var_os("SC_DATA_DIR")
                .is_some_and(|p| PathBuf::from(p).join("mixed.json").is_file())
        {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        if self.settings_dirty {
            ctx.request_repaint_after(SAVE_DELAY.saturating_sub(self.last_save.elapsed()));
        }
        if let Some(last) = self.search.last_edit
            && matches!(self.route, Route::Search)
            && !self.search.query.trim().is_empty()
            && self.search.query.trim() != self.search.submitted
        {
            ctx.request_repaint_after(SEARCH_DELAY.saturating_sub(last.elapsed()));
        }
        if let Some(delay) = self
            .toasts
            .iter()
            .map(|t| t.ttl.saturating_sub(t.at.elapsed()))
            .min()
        {
            ctx.request_repaint_after(delay);
        }
    }
}
