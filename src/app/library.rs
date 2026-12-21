//! Home, library and artist page requests and pagination.
use super::*;

impl App {
    pub(super) fn ensure_likes(&mut self) {
        // Hearts are visible on every screen, including the player and search.
        if self.session.is_some() && !self.refreshing && self.likes.needs_first_page() {
            self.likes.begin();
            self.backend.likes(false, None);
        }
    }

    pub(super) fn ensure_visible_library(&mut self, ctx: &egui::Context) {
        #[cfg(feature = "playback-bench")]
        if crate::bench::isolate() {
            return;
        }
        if !self.route.shows_feed()
            || self.updates.minimize
            || ctx.input(|i| i.viewport().minimized == Some(true))
        {
            return;
        }
        if self.home.popular.needs_first_page() {
            self.load_home(false);
        }
        if self.refreshing {
            return;
        }
        if matches!(self.route, Route::Home)
            && self.session.is_some()
            && self.playlists.needs_first_page()
        {
            self.playlists.begin();
            self.backend.my_playlists(false, None);
        }
        if self.route.shows_recommendations() {
            self.ensure_recommendations();
        }
    }

    pub(super) fn refresh_home(&mut self) {
        if self.session.is_some() {
            self.backend.me(true);
        }
        self.load_home(true);
    }

    pub(super) fn load_home(&mut self, force: bool) {
        if !self.home.popular.needs_first_page() && !force {
            return;
        }
        if self.home.popular.needs_first_page() {
            self.ensure_dislike_related();
        }
        self.home_seq += 1;
        self.home.popular.reset();
        if force {
            self.recs = Page::default();
            self.recs_seed = None;
            self.for_you = Page::default();
            self.for_you_seed = None;
            self.backend.cancel_playlist();
            self.playlist_view = None;
            self.home.likes_visible = HOME_LIKES_STEP;
            self.home.playlist_page = 0;
            self.home.playlist_pending = None;
            self.home.expanded_playlist = None;
        }
        let seq = self.home_seq;
        self.backend.popular(seq);
        if self.session.is_some() && !self.refreshing {
            if force || self.likes.needs_first_page() {
                self.likes.begin();
                self.backend.likes(false, None);
            }
            if force && matches!(self.route, Route::Home) {
                self.playlists.begin();
                self.backend.my_playlists(false, None);
            }
        }
    }

    pub(super) fn load_more_likes(&mut self) {
        if self.likes.loading {
            return;
        }
        if let Some(next) = self.likes.next.clone() {
            self.likes.begin();
            self.backend.likes(true, Some(next));
        }
    }

    pub(super) fn show_more_home_likes(&mut self) {
        self.home.likes_visible = self.home.likes_visible.saturating_add(HOME_LIKES_STEP);
        if self.home.likes_visible > self.likes.items.len() && self.likes.next.is_some() {
            self.load_more_likes();
        }
    }

    pub(super) fn load_more_my_tracks(&mut self) {
        if self.my_tracks.loading {
            return;
        }
        if let Some(next) = self.my_tracks.next.clone() {
            self.my_tracks.begin();
            self.backend.my_tracks(true, Some(next));
        }
    }

    pub(super) fn more_artist_tracks(&mut self) {
        let Route::ArtistTracks(ref user, popular) = self.route else {
            return;
        };
        let p = &mut self.artist_tracks;
        if p.loading || p.loaded && p.next.is_none() && p.error.is_none() {
            return;
        }
        p.begin();
        self.backend
            .artist_tracks(user.id, popular, self.artist_seq, p.next.clone());
    }
}
