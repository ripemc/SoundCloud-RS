use super::*;
// Never skip ahead over an unresolved track. Later entries retain server order.
fn split_queue_head(tracks: &mut Vec<Track>) -> Option<Vec<Track>> {
    let tail = tracks
        .iter()
        .position(Track::is_placeholder)
        .map(|i| tracks.split_off(i));
    tracks.retain(Track::is_playable);

    tail
}

#[test]
fn playlist_starts_before_tail_and_preserves_order() {
    use crate::model::{Media, Transcoding, TranscodingFormat};
    let song = |id| Track {
        id,
        media: Some(Media {
            transcodings: vec![Transcoding {
                format: TranscodingFormat {
                    protocol: "progressive".into(),
                    mime_type: "audio/mpeg".into(),
                },
                ..Default::default()
            }],
        }),
        ..Default::default()
    };
    let mut tracks = vec![
        Track {
            streamable: Some(false),
            ..song(1)
        },
        song(2),
        song(3),
        Track {
            id: 4,
            ..Default::default()
        },
        song(5),
    ];
    let tail = split_queue_head(&mut tracks).unwrap();
    assert_eq!(tracks.iter().map(|t| t.id).collect::<Vec<_>>(), [2, 3]);
    assert_eq!(tail.iter().map(|t| t.id).collect::<Vec<_>>(), [4, 5]);
    assert!(split_queue_head(&mut tracks).is_none());
}
impl App {
    pub(super) fn reset_queue_tail(&mut self) {
        self.backend.cancel_tail();
        self.queue_seq.advance();
        self.prepared = None;
        self.prefetch_pending = false;
        self.prefetch_target = None;
    }

    pub(super) fn play_collection(&mut self, mut tracks: Vec<Track>, shuffle: bool) {
        let tail = split_queue_head(&mut tracks);
        if tracks.is_empty() {
            self.toast("В плейлисте нет доступных треков", ToastKind::Error);
            return;
        }
        self.shuffle = shuffle;
        self.play_track(tracks[0].clone(), tracks, 0);
        if let Some(rest) = tail {
            self.backend.queue_tail(self.queue_seq.0, rest);
        }
    }

    // Only the two grid routes use playlist_view for a pending Play click.
    pub(super) fn cancel_card_play(&mut self) {
        if matches!(self.route, Route::Playlists | Route::Search) && self.playlist_view.is_some() {
            self.backend.cancel_playlist();
            self.playlist_view = None;
        }
    }

    pub(super) fn play_track(
        &mut self,
        track: Track,
        context: impl Into<Rc<Vec<Track>>>,
        index: usize,
    ) {
        if !track.is_playable() {
            self.toast("Этот трек нельзя воспроизвести", ToastKind::Error);
            return;
        }
        let context = context.into();
        if !context.is_empty() {
            self.reset_queue_tail();
            self.queue = context;
            self.queue_pos = index.min(self.queue.len().saturating_sub(1));
        } else if let Some(pos) = self.queue.iter().position(|t| t.id == track.id) {
            self.queue_pos = pos;
        } else {
            Rc::make_mut(&mut self.queue).push(track);
            self.queue_pos = self.queue.len() - 1;
        }
        self.start_current();
    }

    pub(super) fn start_current(&mut self) {
        self.cancel_card_play();
        self.radio_seq.advance();
        if self.queue.is_empty() {
            return;
        }
        self.queue_pos = self.queue_pos.min(self.queue.len() - 1);
        let track = self.queue[self.queue_pos].clone();
        if !track.is_playable() {
            self.toast("Трек недоступен", ToastKind::Error);
            return;
        }
        self.audio.stop();
        self.player.seek_drag = None;
        self.start_download(track);
    }

    pub(super) fn start_download(&mut self, track: Track) {
        self.prefetch_pending = false;
        self.prefetch_target = None;
        self.player.track = Some(Rc::new(track.clone()));
        if let Some((id, prepared)) = self.prepared.take() {
            if id == track.id
                && prepared
                    .path
                    .with_extension("mp3")
                    .ends_with(track.cache_key())
                && prepared.path.is_file()
            {
                self.player.loading = true;
                self.player.downloading_id = None;
                self.player.received = 0;
                self.player.total = None;
                self.player.position = 0.0;
                self.finish_download(&prepared.path, prepared.duration_ms, prepared.protected);
                return;
            }
        }
        self.player.loading = true;
        self.player.downloading_id = Some(track.id);
        self.player.received = 0;
        self.player.total = None;
        self.player.position = 0.0;
        self.backend.download(track);
    }

    pub(super) fn finish_download(
        &mut self,
        path: &PathBuf,
        duration_ms: u64,
        protected: Option<crate::playready::ProtectedAudio>,
    ) {
        let duration = Duration::from_millis(duration_ms.max(1));
        let result = match protected {
            Some(player) => self.audio.play_protected(player, duration),
            None => self.audio.play_file(path, duration),
        };
        match result {
            Ok(()) => {
                self.player.loading = false;
                self.player.downloading_id = None;
                self.player.position = 0.0;
                self.prefetch_pending = true;
                self.backend.trim_cache(self.settings.cache_limit_mb);
            }
            Err(e) => {
                self.player.loading = false;
                self.player.downloading_id = None;
                self.toast(format!("Не удалось воспроизвести: {e}"), ToastKind::Error);
            }
        }
    }

    pub(super) fn reset_prefetch(&mut self) {
        if self.prefetch_target.take().is_some() && !self.player.loading {
            self.backend.cancel_download();
        }
        self.prepared = None;
        self.prefetch_pending = self.audio.is_active();
    }

    pub(super) fn prefetch_next(&mut self) {
        // Avoid keeping a second CDM alive for 45s on a predictable transition.
        if !self.shuffle && self.queue.len() > 1 && self.repeat != Repeat::One {
            let next = self
                .queue
                .get(self.queue_pos + 1)
                .or_else(|| (self.repeat == Repeat::All).then(|| &self.queue[0]));
            if next.is_some_and(|t| {
                t.media.as_ref().is_some_and(|m| {
                    m.transcodings
                        .iter()
                        .any(|c| c.format.protocol == "ctr-encrypted-hls")
                })
            }) && self.audio.duration().saturating_sub(self.audio.position())
                > Duration::from_secs(18)
            {
                return;
            }
        }
        self.prefetch_pending = false;
        self.prefetch_target = None;
        if self.repeat == Repeat::One || self.queue.len() < 2 {
            return;
        }
        let next = if self.shuffle {
            self.random_other_index()
        } else if self.queue_pos + 1 < self.queue.len() {
            Some(self.queue_pos + 1)
        } else if self.repeat == Repeat::All {
            Some(0)
        } else {
            None
        };
        if let Some(i) = next {
            let id = self.queue[i].id;
            if self.current_is(id) {
                return;
            }
            if self
                .prepared
                .as_ref()
                .is_some_and(|(ready, _)| *ready == id)
            {
                return;
            }
            if self
                .prepared
                .as_ref()
                .is_some_and(|(ready, _)| *ready != id)
            {
                self.prepared = None;
            }
            self.prefetch_target = Some(id);
            self.backend.download(self.queue[i].clone());
        }
    }

    pub(super) fn random_other_index(&self) -> Option<usize> {
        let mut candidates = (0..self.queue.len())
            .filter(|i| *i != self.queue_pos && !self.is_disliked(self.queue[*i].id));
        let count = candidates.clone().count();
        if count == 0 {
            return None;
        }
        let mut byte = [0u8; 8];
        let _ = getrandom::fill(&mut byte);
        let n = u64::from_le_bytes(byte) as usize;
        candidates.nth(n % count)
    }

    pub(super) fn next_track(&mut self, auto: bool) {
        if self.queue.is_empty() {
            return;
        }
        if auto && self.repeat == Repeat::One {
            if self
                .queue
                .get(self.queue_pos)
                .is_some_and(|t| self.current_is(t.id))
                && self.audio.replay_finished()
            {
                self.player.position = 0.0;
                self.player.seek_drag = None;
                return;
            }
            // A drained rodio queue has no source left to seek.
            self.start_current();
            return;
        }
        if self.shuffle {
            let prefetched = self.prepared.as_ref().and_then(|(id, _)| {
                self.queue
                    .iter()
                    .position(|t| t.id == *id && !self.is_disliked(t.id))
            });
            if let Some(i) = prefetched.or_else(|| self.random_other_index()) {
                self.queue_pos = i;
                self.start_current();
            } else if auto {
                if self.repeat == Repeat::All {
                    self.start_current();
                } else {
                    self.finish_queue();
                }
            }
            return;
        }
        let len = self.queue.len();
        let start = self.queue_pos;
        for _ in 0..len {
            if self.queue_pos + 1 < len {
                self.queue_pos += 1;
            } else if !auto || self.repeat == Repeat::All {
                self.queue_pos = 0;
            } else {
                self.finish_queue();
                return;
            }
            if !self.is_disliked(self.queue[self.queue_pos].id) {
                self.start_current();
                return;
            }
            if self.queue_pos == start {
                break;
            }
        }
        self.queue_pos = start;
        self.finish_queue();
    }

    fn finish_queue(&mut self) {
        self.player.position = self.audio.duration().as_secs_f64();
        self.backend.cancel_download();
        self.prepared = None;
        self.prefetch_target = None;
        self.prefetch_pending = false;
        self.audio.release();
    }

    pub(super) fn prev_track(&mut self) {
        if self.queue.is_empty() {
            return;
        }
        if self.audio.position() > Duration::from_secs(3) {
            self.seek_to(0.0);
            return;
        }
        if self.queue_pos > 0 {
            self.queue_pos -= 1;
        } else {
            self.queue_pos = self.queue.len() - 1;
        }
        self.start_current();
    }

    pub(super) fn toggle_play(&mut self) {
        self.cancel_card_play();
        if self.player.loading {
            return;
        }
        if self.audio.is_active() {
            self.audio.toggle();
        } else if !self.queue.is_empty() {
            self.start_current();
        }
    }

    pub(super) fn media_play(&mut self) {
        if self.player.loading {
            return;
        }
        if self.audio.is_active() {
            if self.audio.is_paused() {
                self.audio.resume();
            }
        } else if !self.queue.is_empty() {
            self.start_current();
        }
    }

    pub(super) fn media_pause(&mut self) {
        if self.player.loading {
            return;
        }
        if self.audio.is_active() && !self.audio.is_paused() {
            self.audio.pause();
        }
    }

    pub(super) fn seek_to(&mut self, seconds: f64) {
        if !self.audio.is_active() || !seconds.is_finite() {
            return;
        }
        let s = seconds.clamp(0.0, self.audio.duration().as_secs_f64());
        if self.audio.seek(Duration::from_secs_f64(s)).is_ok() {
            self.now.caption = Default::default();
            self.player.position = self.audio.position().as_secs_f64();
        } else {
            self.toast("Не удалось перемотать трек", ToastKind::Error);
        }
    }
}

impl App {
    pub(super) fn current_is(&self, id: u64) -> bool {
        self.player.track.as_ref().is_some_and(|t| t.id == id)
    }
}

#[derive(Default)]
pub(super) struct PlaybackGeneration(u64);
impl PlaybackGeneration {
    pub(super) fn advance(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(1);
        self.0
    }
    pub(super) fn current(&self, id: u64) -> bool {
        self.0 == id
    }
}
#[test]
fn radio_is_invalidated_by_later_playback() {
    let mut g = PlaybackGeneration::default();
    let a = g.advance();
    let b = g.advance();
    assert!(!g.current(a));
    assert!(g.current(b));
    g.advance();
    assert!(!g.current(b));
}
