//! Recommendation seeds, filtering and radio requests.
use super::*;

impl App {
    pub(super) fn rerank_recs(&mut self) {
        if !self.recs.items.is_empty() {
            let seed = self.recs_seed;
            let items = Rc::unwrap_or_clone(std::mem::take(&mut self.recs.items));
            self.recs.items = Rc::new(dislikes::rank_related(items, &self.dislikes, seed));
        }
        if !self.for_you.items.is_empty() {
            let seed = self.for_you_seed;
            let items = Rc::unwrap_or_clone(std::mem::take(&mut self.for_you.items));
            self.for_you.items = Rc::new(dislikes::rank_related(items, &self.dislikes, seed));
        }
    }

    pub(super) fn play_radio(&mut self, seed: Track) {
        self.cancel_card_play();
        if !seed.is_playable() {
            self.toast("Этот трек недоступен для радио", ToastKind::Error);
            return;
        }
        self.toast("Подбираю радио…", ToastKind::Info);
        self.backend.radio(seed, self.radio_seq.advance());
    }

    pub(super) fn ensure_recommendations(&mut self) {
        if !self.recs.needs_first_page() && !self.for_you.needs_first_page() {
            return;
        }
        // Do not race the user's library with the charts request.
        if self.session.is_some() && (self.likes.loading || !self.likes.loaded) {
            return;
        }
        let valid = |t: &&Track| t.id != 0 && !self.is_disliked(t.id);
        let likes = if self.session.is_some() {
            self.likes.items.as_slice()
        } else {
            &[]
        };
        if likes.is_empty()
            && self.likes.error.is_none()
            && self.player.track.is_none()
            && self.home.popular.items.is_empty()
        {
            return;
        }
        let first = likes.iter().find(valid).map(|t| t.id);
        let mut picks = taste_seeds(likes, &self.dislikes);
        // The most recent like already feeds For You. Prefer other artists for Recommendations.
        if picks.len() > 1 {
            picks.remove(0);
        }
        if self.session.is_some() && self.likes.error.is_some() && picks.is_empty() {
            self.recs.error = self.likes.error.clone();
            self.recs.loaded = true;
            self.for_you.error = self.likes.error.clone();
            self.for_you.loaded = true;
            return;
        }
        if picks.is_empty() {
            if let Some(t) = self
                .player
                .track
                .as_deref()
                .filter(valid)
                .or_else(|| self.home.popular.items.iter().find(valid))
            {
                picks.push(t.id);
            }
        }
        let personal = first
            .or_else(|| {
                self.home
                    .popular
                    .items
                    .iter()
                    .filter(valid)
                    .nth(1)
                    .map(|t| t.id)
            })
            .or_else(|| picks.first().copied());
        if !self.for_you.loaded
            && !self.for_you.loading
            && let Some(id) = personal
        {
            self.for_you_seed = Some(id);
            self.for_you.begin();
            self.backend.recommendations(vec![id], true, self.home_seq);
        }
        if !self.recs.loaded
            && !self.recs.loading
            && let Some(&id) = picks.first()
        {
            self.recs_seed = Some(id);
            self.recs.begin();
            self.backend.recommendations(picks, false, self.home_seq);
        }
    }
}

fn taste_seeds(likes: &[Track], dislikes: &DislikeStore) -> Vec<u64> {
    let mut ids = Vec::with_capacity(3);
    let mut artists = [0; 3];
    for t in likes.iter().take(50) {
        if t.id == 0 || dislikes.contains(t.id) || ids.contains(&t.id) {
            continue;
        }
        if let Some(id) = t.user.as_ref().map(|u| u.id).filter(|id| *id != 0) {
            if artists.contains(&id) {
                continue;
            }
            artists[ids.len()] = id;
        }
        ids.push(t.id);
        if ids.len() == 3 {
            break;
        }
    }
    ids
}
#[test]
fn recommendations_use_distinct_liked_artists_without_dislikes() {
    let mut d = DislikeStore::default();
    d.add(3);
    let tracks: Vec<_> = [1, 1, 2, 3, 4, 5]
        .into_iter()
        .enumerate()
        .map(|(i, id)| Track {
            id: i as u64 + 1,
            user: Some(User {
                id,
                ..Default::default()
            }),
            ..Default::default()
        })
        .collect();
    assert_eq!(taste_seeds(&tracks, &d), [1, 4, 5]);
}
