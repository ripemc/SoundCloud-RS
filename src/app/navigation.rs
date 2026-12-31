//! Route identity, history and requests made when entering a page.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeSection {
    Popular,
    Recommendations,
    ForYou,
}

#[derive(Clone, Debug)]
pub enum Route {
    Home,
    HomeSection(HomeSection),
    Search,
    Likes,
    Playlists,
    Playlist(u64),
    User(User),
    ArtistTracks(User, bool),
    MyTracks,
    Track(u64),
}

impl Route {
    pub(super) fn needs_followings(&self) -> bool {
        matches!(self, Route::Likes | Route::User(_))
    }
    pub(super) fn shows_feed(&self) -> bool {
        matches!(self, Route::Home | Route::HomeSection(_))
    }
    pub(super) fn shows_recommendations(&self) -> bool {
        matches!(
            self,
            Route::Home | Route::HomeSection(HomeSection::Recommendations | HomeSection::ForYou)
        )
    }
    fn same(&self, other: &Route) -> bool {
        match (self, other) {
            (Route::Home, Route::Home)
            | (Route::Search, Route::Search)
            | (Route::Likes, Route::Likes)
            | (Route::Playlists, Route::Playlists)
            | (Route::MyTracks, Route::MyTracks) => true,
            (Route::HomeSection(a), Route::HomeSection(b)) => a == b,
            (Route::Playlist(a), Route::Playlist(b)) => a == b,
            (Route::ArtistTracks(a, x), Route::ArtistTracks(b, y)) => a.id == b.id && x == y,
            (Route::User(a), Route::User(b)) => a.id == b.id,
            (Route::Track(a), Route::Track(b)) => a == b,
            _ => false,
        }
    }
}

impl App {
    /// Dev/testing helper: jump straight to a screen (`--route likes`, `--route settings`, ...).
    pub fn open_route(&mut self, name: &str) {
        if let Some(q) = name.strip_prefix("search:") {
            self.search.query = q.to_string();
            self.search.submitted = String::new();
            self.trigger_search();
            return;
        }
        if let Some(q) = name.strip_prefix("artists:") {
            self.search.query = q.to_string();
            self.search.submitted = String::new();
            self.search.tab = SearchTab::Users;
            self.trigger_search();
            return;
        }
        if let Some(id) = name.strip_prefix("playlist:") {
            if let Ok(id) = id.parse::<u64>() {
                self.navigate(Route::Playlist(id));
            }
            return;
        }
        if let Some(id) = name.strip_prefix("track:") {
            if let Ok(id) = id.parse::<u64>() {
                self.navigate(Route::Track(id));
            }
            return;
        }
        if let Some(id) = name.strip_prefix("user:") {
            if let Ok(id) = id.parse::<u64>() {
                self.navigate(Route::User(User {
                    id,
                    ..Default::default()
                }));
            }
            return;
        }
        match name {
            "hotkeys" => self.open_keys(),
            "settings" => {
                self.settings_open = true;
                self.backend.cache_size(false);
            }
            "queue" => self.queue_open = true,
            "login" => self.login.open = true,
            "search" => self.navigate(Route::Search),
            "likes" => self.navigate(Route::Likes),
            "playlists" => self.navigate(Route::Playlists),
            "my-tracks" | "mytracks" => self.navigate(Route::MyTracks),
            "home" => self.navigate(Route::Home),
            "home-popular" => self.navigate(Route::HomeSection(HomeSection::Popular)),
            "home-recommendations" | "home-recs" => {
                self.navigate(Route::HomeSection(HomeSection::Recommendations))
            }
            "home-for-you" => self.navigate(Route::HomeSection(HomeSection::ForYou)),
            _ => {}
        }
    }

    pub(super) fn drop_details(&mut self) {
        self.route_changed = Some(Instant::now());
        self.backend.cancel_playlist();
        self.playlist_view = None;
        self.user_view = None;
        self.artist_tracks = Page::default();
        self.artist_seq += 1;
        self.track_view = None;
    }

    pub(super) fn remember_route(&mut self) {
        if self.nav.len() >= 64 {
            self.nav.remove(0);
        }
        self.nav.push(self.route.clone());
    }
    pub(super) fn navigate(&mut self, route: Route) {
        self.now.open = false;
        if self.route.same(&route) {
            return;
        }
        self.remember_route();
        self.route = route;
        self.ensure_route();
    }

    pub(super) fn back(&mut self) {
        if self.now.open {
            self.now.open = false;
            return;
        }
        if let Some(route) = self.nav.pop() {
            self.route = route;
            self.ensure_route();
        }
    }

    pub(super) fn ensure_route(&mut self) {
        // Detail routes fetch fresh data on entry. Drop inactive snapshots.
        self.drop_details();
        self.search.last_edit = None;
        self.ensure_followings();
        match self.route.clone() {
            Route::Home | Route::HomeSection(_) => {}
            Route::Search => {
                if self.search.query.trim() != self.search.submitted {
                    self.trigger_search();
                }
            }
            Route::Likes => {
                if self.session.is_none() {
                    self.login.open = true;
                } else {
                    self.sort_subscriptions();
                    self.ensure_likes();
                }
            }
            Route::Playlists => {
                if self.session.is_none() {
                    self.login.open = true;
                } else if self.playlists.needs_first_page() {
                    self.playlists.begin();
                    self.backend.my_playlists(false, None);
                }
            }
            Route::MyTracks => {
                if self.session.is_none() {
                    self.login.open = true;
                } else if self.my_tracks.needs_first_page() {
                    self.my_tracks.begin();
                    self.backend.my_tracks(false, None);
                }
            }
            Route::Playlist(id) => {
                self.playlist_view = Some(PlaylistView {
                    id,
                    data: None,
                    loading: true,
                    error: None,
                });
                self.backend.playlist(id);
            }
            Route::ArtistTracks(_, _) => self.more_artist_tracks(),
            Route::User(user) => {
                self.user_view = Some(UserView {
                    links: Vec::new(),
                    user: user.clone(),
                    data: None,
                    loading: true,
                    error: None,
                    expanded_album: None,
                    show_all_tracks: false,
                    album_page: 0,
                });
                self.backend.user_profile(user);
            }
            Route::Track(id) => {
                self.track_view = Some(TrackView {
                    id,
                    data: None,
                    loading: true,
                    error: None,
                });
                self.backend.track_page(id);
            }
        }
    }
}

#[test]
fn load_only_data_used_by_the_active_route() {
    for route in [
        Route::Search,
        Route::MyTracks,
        Route::Playlist(3),
        Route::Playlists,
        Route::Track(5),
    ] {
        assert!(!route.needs_followings() && !route.shows_feed() && !route.shows_recommendations());
    }
    assert!(Route::Likes.needs_followings());
    assert!(Route::User(User::default()).needs_followings());
    assert!(!Route::Home.needs_followings());
    assert!(Route::Home.shows_recommendations());
    assert!(Route::HomeSection(HomeSection::Popular).shows_feed());
    assert!(!Route::HomeSection(HomeSection::Popular).shows_recommendations());
    for kind in [HomeSection::Recommendations, HomeSection::ForYou] {
        assert!(Route::HomeSection(kind).shows_recommendations());
    }
}
