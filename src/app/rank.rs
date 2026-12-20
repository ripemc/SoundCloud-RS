use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Artist(usize),
    Track(usize),
    Playlist(usize),
}

fn key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
fn score(q: &str, text: &str) -> u8 {
    let s = key(text);
    if q.is_empty() {
        0
    } else if s == q {
        100
    } else if s.starts_with(q) {
        65
    } else if s.contains(q) {
        40
    } else {
        0
    }
}
impl SearchState {
    pub(super) fn rank(&mut self) {
        let q = key(&self.submitted);
        let mut candidates = Vec::with_capacity(34);
        let mut offer = |weight: u8, priority: u8, popularity: u64, hit: Hit| {
            candidates.push(((weight, priority, popularity), hit))
        };
        for (i, t) in self.tracks.items.iter().take(16).enumerate() {
            let s = score(&q, t.title()).max(score(&q, &format!("{} {}", t.artist(), t.title())));
            offer(
                s,
                2,
                if s == 100 {
                    t.playback_count.unwrap_or(0)
                } else {
                    0
                },
                Hit::Track(i),
            );
        }
        for (i, u) in self.users.items.iter().take(10).enumerate() {
            let s = score(&q, u.name()).max(score(&q, u.permalink.as_deref().unwrap_or("")));
            offer(
                s,
                // An exact track title beats a namesake account unless the
                // account owns a returned track or has an established audience.
                if s == 100
                    && (u.followers_count.unwrap_or(0) >= 1000
                        || self
                            .tracks
                            .items
                            .iter()
                            .take(16)
                            .any(|t| t.user.as_ref().is_some_and(|a| a.id == u.id && u.id != 0)))
                {
                    3
                } else {
                    1
                },
                if s == 100 {
                    u.followers_count.unwrap_or(0)
                } else {
                    0
                },
                Hit::Artist(i),
            );
        }
        for (i, p) in self.playlists.items.iter().take(8).enumerate() {
            offer(score(&q, p.title()), 0, 0, Hit::Playlist(i));
        }
        candidates.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        // For an artist query, prefer their work to other profiles with the same name.
        if let Some((_, Hit::Artist(i))) = candidates.first().copied() {
            let artist = self.users.items[i].id;
            if artist != 0 {
                candidates[1..].sort_by_key(|(_, hit)| {
                    let owner = match hit {
                        Hit::Track(j) => self.tracks.items[*j].user.as_ref(),
                        Hit::Playlist(j) => self.playlists.items[*j].user.as_ref(),
                        Hit::Artist(_) => None,
                    };
                    !owner.is_some_and(|user| user.id == artist)
                });
            }
        }
        self.ranked.clear();
        let mut seen = HashSet::new();
        for (_, hit) in candidates {
            let (kind, id) = match hit {
                Hit::Artist(i) => (0, self.users.items[i].id),
                Hit::Track(i) => (1, self.tracks.items[i].id),
                Hit::Playlist(i) => (2, self.playlists.items[i].id),
            };
            if id == 0 || seen.insert((kind, id)) {
                self.ranked.push(hit);
            }
        }
        #[cfg(feature = "playback-bench")]
        if let Some(start) = self.started {
            crate::bench::sample(&format!(
                "results_{}_{}_{}_{}",
                start.elapsed().as_millis(),
                self.tracks.items.len(),
                self.users.items.len(),
                self.playlists.items.len()
            ));
        }
    }
}

#[test]
fn exact_artist_precedes_namesakes_and_tracks() {
    let mut s = SearchState {
        submitted: "  OnDa andar ".into(),
        ..Default::default()
    };
    s.tracks.items = Rc::new(vec![Track {
        title: "Onda Andar".into(),
        ..Default::default()
    }]);
    s.rank();
    assert_eq!(s.ranked.first().copied(), Some(Hit::Track(0)));
    s.users.items = Rc::new(
        [2, 10000]
            .map(|n| User {
                username: "ONDA ANDAR".into(),
                followers_count: Some(n),
                ..Default::default()
            })
            .to_vec(),
    );
    s.rank();
    assert_eq!(s.ranked.first().copied(), Some(Hit::Artist(1)));
}
#[test]
fn exact_playlist_precedes_prefix() {
    let mut s = SearchState {
        submitted: "ночная смена".into(),
        ..Default::default()
    };
    s.users.items = Rc::new(vec![User {
        username: "Ночная смена 2".into(),
        ..Default::default()
    }]);
    s.playlists.items = Rc::new(vec![Playlist {
        title: "Ночная — смена".into(),
        ..Default::default()
    }]);
    s.rank();
    assert_eq!(s.ranked.first().copied(), Some(Hit::Playlist(0)));
}

#[test]
fn track_beats_unrelated_small_namesake() {
    let mut s = SearchState {
        submitted: "Blinding Lights".into(),
        ..Default::default()
    };
    s.users.items = Rc::new(vec![User {
        id: 5,
        username: "Blinding Lights".into(),
        followers_count: Some(28),
        ..Default::default()
    }]);
    s.rank();
    assert_eq!(s.ranked.first().copied(), Some(Hit::Artist(0)));
    s.tracks.items = Rc::new(vec![Track {
        title: "Blinding Lights".into(),
        ..Default::default()
    }]);
    s.rank();
    assert_eq!(s.ranked.first().copied(), Some(Hit::Track(0)));
    assert_eq!(s.ranked.len(), 2);
}
#[test]
fn related_tracks_first() {
    let mut s = SearchState {
        submitted: "Море".into(),
        ..Default::default()
    };
    let user = User {
        id: 42,
        username: "море".into(),
        ..Default::default()
    };
    s.users.items = Rc::new(vec![user.clone()]);
    s.tracks.items = Rc::new(vec![
        Track::default(),
        Track {
            user: Some(user),
            title: "Море".into(),
            ..Default::default()
        },
    ]);
    s.rank();
    assert_eq!(s.ranked.first().copied(), Some(Hit::Artist(0)));
    assert_eq!(s.ranked, [Hit::Artist(0), Hit::Track(1), Hit::Track(0)]);
}

#[test]
fn ranked_catalog_deduplicates_within_each_kind() {
    let mut s = SearchState {
        submitted: "ambient".into(),
        ..Default::default()
    };
    s.tracks.items = Rc::new(
        ["other", "Ambient", "Ambient"]
            .into_iter()
            .enumerate()
            .map(|(i, title)| Track {
                id: if i == 0 { 9 } else { 7 },
                title: title.into(),
                ..Default::default()
            })
            .collect(),
    );
    s.playlists.items = Rc::new(vec![Playlist {
        id: 7,
        title: "Ambient mix".into(),
        ..Default::default()
    }]);
    s.rank();
    assert_eq!(s.ranked, [Hit::Track(1), Hit::Playlist(0), Hit::Track(0)]);
}

#[test]
fn artists_music_precedes_unrelated_namesakes() {
    let mut s = SearchState {
        submitted: "Khalid".into(),
        ..Default::default()
    };
    let artist = User {
        id: 1,
        username: "Khalid".into(),
        followers_count: Some(500000),
        ..Default::default()
    };
    s.users.items = Rc::new(vec![
        artist.clone(),
        User {
            id: 2,
            username: "Khalid".into(),
            ..Default::default()
        },
    ]);
    s.tracks.items = Rc::new(vec![Track {
        id: 7,
        title: "Location".into(),
        user: Some(artist),
        ..Default::default()
    }]);
    s.rank();
    assert_eq!(s.ranked, [Hit::Artist(0), Hit::Track(0), Hit::Artist(1)]);
}
