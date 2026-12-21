//! Search requests and tab-specific pagination.
use super::*;

impl App {
    pub(super) fn enter_search(&mut self) {
        if !matches!(self.route, Route::Search) {
            if self.nav.len() >= 64 {
                self.nav.remove(0);
            }
            self.nav.push(self.route.clone());
            self.route = Route::Search;
            self.drop_details();
        }
    }

    pub(super) fn trigger_search(&mut self) {
        let q = self.search.query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.enter_search();
        self.search.last_edit = None;
        if self.search.submitted != q {
            self.backend.cancel_search();
            self.search.seq += 1;
            self.search.submitted = q.clone();
            self.search.ranked.clear();
            #[cfg(feature = "playback-bench")]
            {
                self.search.started = Some(Instant::now());
            }
            self.search.tracks = Page::default();
            self.search.users = Page::default();
            self.search.playlists = Page::default();
        }
        let seq = self.search.seq;
        let tab = self.search.tab;
        let need = |kind, loading: bool, loaded: bool, failed: bool| {
            (tab == SearchTab::All || tab == kind) && !loading && (!loaded || failed)
        };
        let t = &mut self.search.tracks;
        if need(
            SearchTab::Tracks,
            t.loading,
            t.loaded,
            t.error.is_some() && t.items.is_empty(),
        ) {
            t.begin();
            self.backend.search_tracks(seq, q.clone(), false, None);
        }
        let u = &mut self.search.users;
        if need(
            SearchTab::Users,
            u.loading,
            u.loaded,
            u.error.is_some() && u.items.is_empty(),
        ) {
            u.begin();
            self.backend.search_users(seq, q.clone(), false, None);
        }
        let p = &mut self.search.playlists;
        if need(
            SearchTab::Playlists,
            p.loading,
            p.loaded,
            p.error.is_some() && p.items.is_empty(),
        ) {
            p.begin();
            self.backend.search_playlists(seq, q, false, None);
        }
    }

    pub(super) fn load_more_search(&mut self) {
        match self.search.tab {
            SearchTab::All => return,
            SearchTab::Tracks if self.search.tracks.loading => return,
            SearchTab::Users if self.search.users.loading => return,
            SearchTab::Playlists if self.search.playlists.loading => return,
            SearchTab::Tracks => {
                if let Some(next) = self.search.tracks.next.clone() {
                    self.search.tracks.begin();
                    self.backend.search_tracks(
                        self.search.seq,
                        self.search.submitted.clone(),
                        true,
                        Some(next),
                    );
                }
            }
            SearchTab::Playlists => {
                if let Some(next) = self.search.playlists.next.clone() {
                    self.search.playlists.begin();
                    self.backend.search_playlists(
                        self.search.seq,
                        self.search.submitted.clone(),
                        true,
                        Some(next),
                    );
                }
            }
            SearchTab::Users => {
                if let Some(next) = self.search.users.next.clone() {
                    self.search.users.begin();
                    self.backend.search_users(
                        self.search.seq,
                        self.search.submitted.clone(),
                        true,
                        Some(next),
                    );
                }
            }
        }
    }
}

impl SearchState {
    pub(super) fn loading_any(&self) -> bool {
        self.tracks.loading || self.playlists.loading || self.users.loading
    }
}
