mod rank;
mod updates;
use rank::Hit;
use std::rc::Rc;
mod events;
mod playback;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Frame, Id, Layout, Margin, Rect, Response, RichText,
    ScrollArea, Sense, Stroke, Ui, Vec2,
};

use crate::api::ApiClient;
use crate::audio::AudioEngine;
use crate::auth::{self, Session};
use crate::backend::{AppEvent, Backend};
use crate::client_id;
use crate::dislikes::{self, DislikeStore};
use crate::images::ImageCache;
use crate::model::{
    Collection, LatestRelease, Me, Playlist, Track, User, UserLite, UserProfileData, format_count,
    format_duration,
};
use crate::paths::{AppPaths, Settings};
use crate::theme;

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

pub struct Page<T> {
    pub items: Rc<Vec<T>>,
    pub next: Option<String>,
    pub loading: bool,
    pub loaded: bool,
    pub error: Option<String>,
}

impl<T> Default for Page<T> {
    fn default() -> Self {
        Self {
            items: Rc::default(),
            next: None,
            loading: false,
            loaded: false,
            error: None,
        }
    }
}

impl<T: Clone> Page<T> {
    fn begin(&mut self) {
        self.loading = true;
        self.error = None;
    }

    fn reset(&mut self) {
        self.items = Rc::default();
        self.next = None;
        self.loading = true;
        self.loaded = false;
        self.error = None;
    }

    fn apply(&mut self, append: bool, result: Result<Collection<T>, String>) {
        self.loading = false;
        match result {
            Ok(page) => {
                if append {
                    Rc::make_mut(&mut self.items).extend(page.collection);
                } else {
                    self.items = Rc::new(page.collection);
                }
                self.next = page.next_href;
                self.loaded = true;
                self.error = None;
            }
            Err(e) => {
                self.error = Some(e);
                self.loaded = true;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SearchTab {
    All,
    Tracks,
    Playlists,
    Users,
}

struct SearchState {
    ranked: Vec<Hit>,
    #[cfg(feature = "playback-bench")]
    started: Option<Instant>,
    query: String,
    submitted: String,
    tab: SearchTab,
    tab_changed: Option<Instant>,
    tracks: Page<Track>,
    playlists: Page<Playlist>,
    users: Page<User>,
    seq: u64,
    last_edit: Option<Instant>,
}

impl Default for SearchState {
    fn default() -> Self {
        Self {
            query: String::new(),
            submitted: String::new(),
            ranked: Vec::new(),
            #[cfg(feature = "playback-bench")]
            started: None,
            tab: SearchTab::All,
            tab_changed: None,
            tracks: Page::default(),
            playlists: Page::default(),
            users: Page::default(),
            seq: 0,
            last_edit: None,
        }
    }
}

const HOME_LIKES_STEP: usize = 8;

struct HeroTint {
    track: u64,
    from: [Color32; 33],
    to: Color32,
    start: Instant,
}
struct HomeState {
    featured: usize,
    section: HomeSection,
    hero: Option<HeroTint>,
    changed: Option<Instant>,
    playlist_changed: Option<Instant>,
    playlist_pending: Option<usize>,
    popular: Page<Track>,
    likes_visible: usize,
    playlist_page: usize,
    expanded_playlist: Option<u64>,
}

impl Default for HomeState {
    fn default() -> Self {
        Self {
            featured: 0,
            section: HomeSection::ForYou,
            hero: None,
            changed: None,
            playlist_changed: None,
            playlist_pending: None,
            popular: Page::default(),
            likes_visible: HOME_LIKES_STEP,
            playlist_page: 0,
            expanded_playlist: None,
        }
    }
}

struct PlaylistView {
    id: u64,
    data: Option<Rc<Playlist>>,
    loading: bool,
    error: Option<String>,
}

struct UserView {
    user: User,
    data: Option<Rc<UserProfileData>>,
    loading: bool,
    error: Option<String>,
    expanded_album: Option<u64>,
    show_all_tracks: bool,
    album_page: usize,
}

struct TrackView {
    id: u64,
    data: Option<Rc<Track>>,
    loading: bool,
    error: Option<String>,
}

#[derive(Default)]
struct SubscriptionsState {
    display: Vec<usize>,
    users: Vec<User>,
    latest: HashMap<u64, Option<LatestRelease>>,
    loading: bool,
    loaded: bool,
    checked: HashMap<u64, Instant>,
    in_flight: HashSet<u64>,
    rate_limited_until: Option<Instant>,
    pending: std::collections::VecDeque<u64>,
    next_scan: Option<Instant>,
    failed: HashSet<u64>,
    error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Repeat {
    Off,
    All,
    One,
}

struct PlayerState {
    track: Option<Rc<Track>>,
    loading: bool,
    downloading_id: Option<u64>,
    received: u64,
    total: Option<u64>,
    position: f64,
    seek_drag: Option<f64>,
}

impl PlayerState {
    fn accepts_download(&self, id: u64) -> bool {
        self.downloading_id == Some(id) && self.track.as_ref().is_some_and(|t| t.id == id)
    }
}
impl Default for PlayerState {
    fn default() -> Self {
        Self {
            track: None,
            loading: false,
            downloading_id: None,
            received: 0,
            total: None,
            position: 0.0,
            seek_drag: None,
        }
    }
}

struct LoginUi {
    browsers: Vec<crate::shell::Browser>,
    browser: usize,
    external: bool,
    open: bool,
    waiting: bool,
    error: Option<String>,
    token: String,
}

impl Default for LoginUi {
    fn default() -> Self {
        Self {
            open: false,
            browsers: Vec::new(),
            browser: 0,
            external: false,
            waiting: false,
            error: None,
            token: String::new(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToastKind {
    Info,
    Ok,
    Error,
}

struct Toast {
    text: String,
    kind: ToastKind,
    at: Instant,
    ttl: Duration,
}

pub struct App {
    paths: AppPaths,
    settings: Settings,
    api: ApiClient,
    backend: Backend,
    rx: Receiver<(u64, AppEvent)>,
    images: ImageCache,
    audio: AudioEngine,

    session: Option<Session>,
    me: Option<Me>,
    liked: HashSet<u64>,
    dislikes: DislikeStore,
    dislike_pending: HashSet<u64>,
    dislike_failed: HashSet<u64>,

    route: Route,
    nav: Vec<Route>,

    search: SearchState,
    route_changed: Option<Instant>,
    editor: Option<ui::editor::Editor>,
    home: HomeState,
    likes: Page<Track>,
    playlists: Page<Playlist>,
    my_tracks: Page<Track>,
    recs: Page<Track>,
    recs_seed: Option<u64>,
    for_you: Page<Track>,
    for_you_seed: Option<u64>,
    playlist_view: Option<PlaylistView>,
    artist_tracks: Page<Track>,
    artist_seq: u64,
    user_view: Option<UserView>,
    track_view: Option<TrackView>,
    subscriptions: SubscriptionsState,
    following_ids: HashSet<u64>,
    follow_pending: HashSet<u64>,
    pending_follow: Option<(User, bool)>,
    follow_view: Option<crate::like_window::FollowView>,
    release_popup: Option<u64>,

    queue: Rc<Vec<Track>>,
    queue_pos: usize,
    shuffle: bool,
    repeat: Repeat,
    player: PlayerState,

    login: LoginUi,
    updates: updates::Updates,
    settings_tab: usize,
    settings_open: bool,
    net_check: Option<crate::netcheck::NetReport>,
    net_check_running: bool,
    net_check_open: bool,
    panel_draft: Option<[f32; 2]>,
    like_view: Option<crate::like_window::LikeView>,
    pending_likes: HashMap<u64, (bool, Track)>,
    queue_open: bool,
    hotkey_capture: bool,
    toasts: Vec<Toast>,

    home_seq: u64,
    refreshing: bool,
    last_refresh_attempt: Option<Instant>,
    pending_paste: bool,
    settings_dirty: bool,
    last_save: Instant,
    cache_size: Option<u64>,
    minimized_at: Option<Instant>,
    queue_seq: PlaybackGeneration,
    radio_seq: PlaybackGeneration,
    window_style_applied: bool,
    logic_frames: u64,
    taskbar: Option<crate::taskbar::TaskbarButtons>,
    smtc: Option<crate::smtc::MediaControls>,
    synced_playing: bool,
    synced_track: Option<u64>,
    synced_pos_ms: u64,
}

impl App {
    pub fn new(cc: &impl raw_window_handle::HasWindowHandle, ctx: &egui::Context) -> Self {
        #[cfg(feature = "playback-bench")]
        crate::bench::sample("renderer");
        theme::install(ctx);

        let paths = AppPaths::discover();
        let settings = Settings::load(&paths.settings_file());
        let fresh = auth::now_unix() - settings.client_id_at < 7 * 24 * 3600;
        let client_id = settings
            .client_id
            .clone()
            .filter(|id| id.len() >= 20)
            .filter(|_| fresh)
            .unwrap_or_else(|| client_id::FALLBACK_CLIENT_ID.to_string());

        let api = ApiClient::new(
            client_id.clone(),
            settings.bypass,
            settings.warp.then(|| paths.warp_file()),
        )
        .expect("HTTP client");
        let (tx, rx) = crossbeam_channel::unbounded();
        let backend =
            Backend::new(api.clone(), tx, ctx.clone(), paths.clone()).expect("network runtime");
        let audio = AudioEngine::new(settings.volume);
        let session = Session::load(&paths.session_file());
        if let Some(s) = &session {
            api.set_token(Some(s.access_token.clone()));
        }
        api.configure_fast_like(&paths.fast_like_file());
        let dislikes = DislikeStore::load(&paths.dislikes_file());

        let mut app = Self {
            paths,
            settings,
            api,
            backend,
            rx,
            images: ImageCache::default(),
            audio,
            session,
            me: None,
            liked: HashSet::new(),
            dislikes,
            dislike_pending: HashSet::new(),
            dislike_failed: HashSet::new(),
            route: Route::Home,
            nav: Vec::new(),
            search: SearchState::default(),
            route_changed: None,
            editor: None,
            home: HomeState::default(),
            likes: Page::default(),
            playlists: Page::default(),
            my_tracks: Page::default(),
            recs: Page::default(),
            recs_seed: None,
            for_you: Page::default(),
            for_you_seed: None,
            playlist_view: None,
            artist_tracks: Page::default(),
            artist_seq: 0,
            user_view: None,
            track_view: None,
            subscriptions: SubscriptionsState::default(),
            following_ids: HashSet::new(),
            follow_pending: HashSet::new(),
            pending_follow: None,
            follow_view: None,
            release_popup: None,
            queue: Rc::default(),
            queue_pos: 0,
            shuffle: false,
            repeat: Repeat::Off,
            player: PlayerState::default(),
            login: LoginUi::default(),
            updates: Default::default(),
            settings_tab: 0,
            settings_open: false,
            net_check: None,
            net_check_running: false,
            net_check_open: false,
            panel_draft: None,
            like_view: None,
            pending_likes: HashMap::new(),
            queue_open: false,
            hotkey_capture: false,
            toasts: Vec::new(),
            home_seq: 0,
            refreshing: false,
            last_refresh_attempt: None,
            pending_paste: false,
            settings_dirty: false,
            last_save: Instant::now(),
            cache_size: None,
            minimized_at: None,
            queue_seq: PlaybackGeneration::default(),
            radio_seq: PlaybackGeneration::default(),
            window_style_applied: false,
            logic_frames: 0,
            taskbar: None,
            smtc: None,
            synced_playing: false,
            synced_track: None,
            synced_pos_ms: 0,
        };

        #[cfg(feature = "playback-bench")]
        crate::bench::sample("backend");
        #[cfg(feature = "playback-bench")]
        if app.session.is_none() && crate::bench::isolate() {
            app.taskbar = crate::taskbar::TaskbarButtons::install(cc, ctx);
            crate::bench::sample("taskbar");
            app.smtc = crate::smtc::MediaControls::install(cc, ctx);
            crate::bench::sample("media");
            return app;
        }
        if app.session.is_some() {
            if app.session.as_ref().is_some_and(|s| s.needs_refresh()) {
                app.refreshing = true;
                let s = app.session.clone().unwrap();
                app.backend.refresh(s, client_id.clone());
            } else {
                app.backend.me();
            }
        }

        if app.settings.client_id.is_none()
            || auth::now_unix() - app.settings.client_id_at > 7 * 24 * 3600
        {
            app.backend.discover_client_id();
        }

        app.load_home(false);
        if app.session.is_some() {
            app.load_followings();
        }
        app.ensure_dislike_related();
        app.backend.trim_cache(app.settings.cache_limit_mb);
        #[cfg(feature = "playback-bench")]
        crate::bench::sample("requests");
        app.taskbar = crate::taskbar::TaskbarButtons::install(cc, ctx);
        app.smtc = crate::smtc::MediaControls::install(cc, ctx);
        #[cfg(feature = "playback-bench")]
        crate::bench::sample("media");
        app.start_net_check(false);
        app.restore_update();
        app
    }

    pub fn open_login(&mut self) {
        self.login.open = true;
    }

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

    fn client_id(&self) -> String {
        self.api.client_id()
    }

    fn toast(&mut self, text: impl Into<String>, kind: ToastKind) {
        self.toasts.push(Toast {
            text: text.into(),
            kind,
            at: Instant::now(),
            ttl: Duration::from_secs(if kind == ToastKind::Error { 7 } else { 4 }),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    fn save_settings(&mut self) {
        self.settings.volume = self.audio.volume();
        if let Err(e) = self.settings.save(&self.paths.settings_file()) {
            self.toast(
                format!("Не удалось сохранить настройки: {e}"),
                ToastKind::Error,
            );
        }
        self.settings_dirty = false;
        self.last_save = Instant::now();
    }

    fn load_home(&mut self, force: bool) {
        if self.home.popular.loaded && !force {
            return;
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
        if self.session.is_some() {
            if force || !self.likes.loaded {
                self.likes.begin();
                self.backend.likes(false, None);
            }
            if force || !self.playlists.loaded {
                self.playlists.begin();
                self.backend.my_playlists(false, None);
            }
            self.backend.me();
        }
    }

    fn enter_search(&mut self) {
        if !matches!(self.route, Route::Search) {
            if self.nav.len() >= 64 {
                self.nav.remove(0);
            }
            self.nav.push(self.route.clone());
            self.route = Route::Search;
            self.drop_details();
        }
    }
    fn drop_details(&mut self) {
        self.route_changed = Some(Instant::now());
        self.backend.cancel_playlist();
        self.playlist_view = None;
        self.user_view = None;
        self.artist_tracks = Page::default();
        self.artist_seq += 1;
        self.track_view = None;
    }
    fn trigger_search(&mut self) {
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

    fn load_more_search(&mut self) {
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

    fn load_more_likes(&mut self) {
        if self.likes.loading {
            return;
        }
        if let Some(next) = self.likes.next.clone() {
            self.likes.begin();
            self.backend.likes(true, Some(next));
        }
    }

    fn show_more_home_likes(&mut self) {
        self.home.likes_visible = self.home.likes_visible.saturating_add(HOME_LIKES_STEP);
        if self.home.likes_visible > self.likes.items.len() && self.likes.next.is_some() {
            self.load_more_likes();
        }
    }

    fn load_more_my_tracks(&mut self) {
        if self.my_tracks.loading {
            return;
        }
        if let Some(next) = self.my_tracks.next.clone() {
            self.my_tracks.begin();
            self.backend.my_tracks(true, Some(next));
        }
    }

    fn load_followings(&mut self) {
        if self.session.is_none() || self.subscriptions.loading {
            return;
        }
        self.subscriptions.loading = true;
        self.subscriptions.error = None;
        self.backend.followings();
    }

    fn sort_subscriptions(&mut self) {
        self.subscriptions.sort();
        self.subscriptions.pending.clear();
        self.subscriptions.next_scan = None;
    }

    fn navigate(&mut self, route: Route) {
        if self.route.same(&route) {
            return;
        }
        self.nav.push(self.route.clone());
        self.route = route;
        self.ensure_route();
    }

    fn back(&mut self) {
        if let Some(route) = self.nav.pop() {
            self.route = route;
            self.ensure_route();
        }
    }

    fn more_artist_tracks(&mut self) {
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
    fn ensure_route(&mut self) {
        // Detail routes fetch fresh data on entry. Drop inactive snapshots.
        self.drop_details();
        self.search.last_edit = None;
        match self.route.clone() {
            Route::Home | Route::HomeSection(_) => {
                if !self.home.popular.loaded {
                    self.load_home(false);
                }
            }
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
                    if !self.likes.loaded {
                        self.likes.begin();
                        self.backend.likes(false, None);
                    }
                    if !self.subscriptions.loaded && !self.subscriptions.loading {
                        self.load_followings();
                    }
                }
            }
            Route::Playlists => {
                if self.session.is_none() {
                    self.login.open = true;
                } else if !self.playlists.loaded {
                    self.playlists.begin();
                    self.backend.my_playlists(false, None);
                }
            }
            Route::MyTracks => {
                if self.session.is_none() {
                    self.login.open = true;
                } else if !self.my_tracks.loaded {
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

    fn logout_local(&mut self) {
        self.editor = None;
        if let Some(mut s) = self.session.take() {
            s.zeroize();
        }
        self.backend.invalidate_session();
        self.playlist_view = None;
        if let Err(e) = Session::clear_file(&self.paths.session_file()) {
            self.toast(
                format!("Не удалось удалить сохранённую сессию: {e}"),
                ToastKind::Error,
            );
        }
        self.api.set_token(None);
        self.me = None;
        self.liked.clear();
        self.pending_likes.clear();
        self.like_view = None;
        self.likes = Page::default();
        self.playlists = Page::default();
        self.my_tracks = Page::default();
        self.recs = Page::default();
        self.recs_seed = None;
        self.for_you = Page::default();
        self.for_you_seed = None;
        self.subscriptions = SubscriptionsState::default();
        self.following_ids.clear();
        self.follow_pending.clear();
        self.pending_follow = None;
        self.follow_view = None;
        self.release_popup = None;
        self.user_view = None;
        self.track_view = None;
        self.pending_paste = false;
        self.refreshing = false;
    }

    fn handle_auth_error(&mut self, msg: &str) {
        if self.refreshing || self.login.waiting {
            return;
        }
        if self.session.is_some() {
            let recently = self
                .last_refresh_attempt
                .is_some_and(|t| t.elapsed() < Duration::from_secs(20));
            if recently {
                return;
            }
            if let Some(s) = self.session.clone().filter(|s| s.refresh_token.is_some()) {
                self.refreshing = true;
                self.last_refresh_attempt = Some(Instant::now());
                self.backend.refresh(s, self.client_id());
                return;
            }
        }
        self.logout_local();
        self.login.open = true;
        self.login.waiting = false;
        self.login.error = Some(msg.to_string());
    }

    fn start_net_check(&mut self, open: bool) {
        self.net_check_running = true;
        if open {
            self.net_check_open = true;
        }
        self.backend
            .net_check(self.settings.bypass, self.settings.warp);
    }

    fn tick_like_view(&mut self, ctx: &egui::Context) {
        if let Some(mut view) = self.like_view.take() {
            if view.epoch == self.backend.epoch() {
                match view.tick(ctx) {
                    Ok(false) => self.like_view = Some(view),
                    result => {
                        if matches!(result, Ok(true))
                            && let Some(session) = view.take_fast_like()
                        {
                            self.api.set_fast_like(session);
                        }
                        self.backend
                            .finish_like(view.track, view.like, result.map(|_| ()));
                    }
                }
            } else {
                self.pending_likes.clear();
            }
        }
    }

    fn handle_list_error(&mut self, e: String) {
        if e.contains("Нужен вход") {
            self.handle_auth_error(&e);
        }
    }

    fn current_is(&self, id: u64) -> bool {
        self.player.track.as_ref().is_some_and(|t| t.id == id)
    }

    fn is_liked(&self, id: u64) -> bool {
        self.pending_likes
            .get(&id)
            .map_or_else(|| self.liked.contains(&id), |(like, _)| *like)
    }

    fn is_disliked(&self, id: u64) -> bool {
        self.dislikes.contains(id)
    }

    fn save_dislikes(&mut self) {
        if let Err(e) = self.dislikes.save(&self.paths.dislikes_file()) {
            self.toast(
                format!("Не удалось сохранить дизлайки: {e}"),
                ToastKind::Error,
            );
        }
    }

    fn ensure_dislike_related(&mut self) {
        for id in self.dislikes.missing_related() {
            if self.dislike_failed.contains(&id) {
                continue;
            }
            if self.dislike_pending.insert(id) {
                self.backend.dislike_related(id);
            }
        }
    }

    fn rerank_recs(&mut self) {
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

    fn toggle_dislike(&mut self, track: &Track) {
        let id = track.id;
        if !self.pending_likes.is_empty() {
            self.toast("Дождитесь подтверждения лайка", ToastKind::Info);
            return;
        }
        if self.dislikes.contains(id) {
            self.dislikes.remove(id);
            self.dislike_pending.remove(&id);
            self.dislike_failed.remove(&id);
            self.save_dislikes();
            self.toast("Дизлайк снят", ToastKind::Info);
        } else {
            self.dislikes.add(id);
            self.save_dislikes();
            if self.liked.remove(&id) && self.session.is_some() {
                self.pending_likes.insert(id, (false, track.clone()));
                self.backend.like(id, false);
            }
            Rc::make_mut(&mut self.recs.items).retain(|t| t.id != id);
            Rc::make_mut(&mut self.for_you.items).retain(|t| t.id != id);
            if self.dislike_pending.insert(id) {
                self.backend.dislike_related(id);
            }
            self.toast(
                "Дизлайк сохранён — трек больше не рекомендуем",
                ToastKind::Info,
            );
        }
        self.rerank_recs();
    }

    fn clear_dislikes(&mut self) {
        self.dislikes.clear();
        self.dislike_pending.clear();
        self.dislike_failed.clear();
        self.save_dislikes();
        self.rerank_recs();
    }

    fn toggle_like(&mut self, track: &Track) {
        let id = track.id;
        if self.session.is_none() {
            self.login.open = true;
            return;
        }
        if !self.pending_likes.is_empty() {
            self.toast("Дождитесь подтверждения лайка", ToastKind::Info);
            return;
        }
        let like = !self.liked.contains(&id);
        self.pending_likes.insert(id, (like, track.clone()));
        if like {
            self.liked.insert(id);
        } else {
            self.liked.remove(&id);
        }
        self.backend.like(id, like);
    }

    fn play_radio(&mut self, seed: Track) {
        self.cancel_card_play();
        if !seed.is_playable() {
            self.toast("Этот трек недоступен для радио", ToastKind::Error);
            return;
        }
        self.toast("Подбираю радио…", ToastKind::Info);
        self.backend.radio(seed, self.radio_seq.advance());
    }

    fn ensure_recommendations(&mut self) {
        if self.recs_seed.is_some() && self.for_you_seed.is_some() {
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

    fn handle_hotkeys(&mut self, ctx: &egui::Context) {
        let captured = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    if is_modifier_key(*key) {
                        None
                    } else {
                        Some((*key, *modifiers))
                    }
                }
                _ => None,
            })
        });
        if self.hotkey_capture {
            if let Some((key, modifiers)) = captured {
                if key == egui::Key::Escape {
                    self.hotkey_capture = false;
                } else {
                    self.settings.restart_hotkey = format_hotkey(key, modifiers);
                    self.settings_dirty = true;
                    self.hotkey_capture = false;
                }
            }
            return;
        }
        if let Some((key, ctrl, shift, alt)) = parse_hotkey(&self.settings.restart_hotkey) {
            let pressed = ctx.input(|i| {
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::Key {
                            key: k,
                            pressed: true,
                            modifiers,
                            ..
                        } if *k == key
                            && modifiers.ctrl == ctrl
                            && modifiers.shift == shift
                            && modifiers.alt == alt
                    )
                })
            });
            if pressed && self.settings.restart_enabled {
                self.restart_app();
            }
        }
        let player_keys_allowed = self.panel_draft.is_none()
            && !self.settings_open
            && !self.login.open
            && !self.net_check_open
            && !self.queue_open
            && !ctx.text_edit_focused();
        if player_keys_allowed && self.settings.space_enabled {
            let space = ctx.input(|i| {
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::Key {
                            key: egui::Key::Space,
                            pressed: true,
                            repeat: false,
                            modifiers,
                            ..
                        } if !modifiers.ctrl
                            && !modifiers.shift
                            && !modifiers.alt
                            && !modifiers.command
                            && !modifiers.mac_cmd
                    )
                })
            });
            if space {
                ctx.input_mut(|i| {
                    i.events.retain(|e| {
                        !matches!(
                            e,
                            egui::Event::Key {
                                key: egui::Key::Space,
                                pressed: true,
                                ..
                            }
                        )
                    });
                });
                self.toggle_play();
            }
        }
    }

    fn restart_app(&mut self) {
        self.save_settings();
        let mut args = std::env::args_os().skip(1);
        let mut keep = Vec::new();
        while let Some(arg) = args.next() {
            if arg == "--resume-update" {
                args.next();
            } else {
                keep.push(arg);
            }
        }
        match std::env::current_exe()
            .and_then(|exe| std::process::Command::new(exe).args(keep).spawn())
        {
            Ok(_) => {
                self.updates = Default::default();
                std::process::exit(0)
            }
            Err(_) => self.toast("Не удалось перезапустить плеер", ToastKind::Error),
        }
    }

    fn clipboard_input(&self, ctx: &egui::Context) {
        // Poll the physical Ctrl+V state every frame (this also consumes the
        // one-shot "pressed" bit). egui-winit swallows Ctrl+V even when its own
        // clipboard read fails, so we handle the shortcut ourselves.
        let shortcut_paste = crate::clipboard::paste_shortcut_pressed();
        let focused = ctx.input(|i| i.focused);
        if focused && shortcut_paste {
            let has_paste =
                ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))));
            if !has_paste {
                if let Some(text) = crate::clipboard::get_text() {
                    ctx.input_mut(|i| i.events.push(egui::Event::Paste(text)));
                }
            }
        }

        let (cmd, paste, copy, cut) = ctx.input(|i| {
            (
                i.modifiers.command,
                i.key_pressed(egui::Key::V),
                i.key_pressed(egui::Key::C),
                i.key_pressed(egui::Key::X),
            )
        });
        if !cmd {
            return;
        }
        let (has_paste, has_copy, has_cut) = ctx.input(|i| {
            let mut p = false;
            let mut c = false;
            let mut x = false;
            for e in &i.events {
                match e {
                    egui::Event::Paste(_) => p = true,
                    egui::Event::Copy => c = true,
                    egui::Event::Cut => x = true,
                    _ => {}
                }
            }
            (p, c, x)
        });
        if paste && !has_paste {
            if let Some(text) = crate::clipboard::get_text() {
                ctx.input_mut(|i| i.events.push(egui::Event::Paste(text)));
            }
        }
        if copy && !has_copy {
            ctx.input_mut(|i| i.events.push(egui::Event::Copy));
        }
        if cut && !has_cut {
            ctx.input_mut(|i| i.events.push(egui::Event::Cut));
        }
    }

    fn clipboard_output(&self, ctx: &egui::Context) {
        let copies: Vec<String> = ctx.output_mut(|out| {
            let mut texts = Vec::new();
            out.commands.retain(|cmd| match cmd {
                egui::OutputCommand::CopyText(text) => {
                    texts.push(text.clone());
                    false
                }
                _ => true,
            });
            texts
        });
        for text in copies {
            crate::clipboard::set_text(&text);
        }
    }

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
        static START: OnceLock<Instant> = OnceLock::new();
        static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);
        let sec = START.get_or_init(Instant::now).elapsed().as_secs();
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

    fn tick(&mut self) {
        #[cfg(feature = "playback-bench")]
        self.benchmark_tick();
        if self.audio.is_active() && !self.player.loading && !self.audio.is_paused() {
            self.player.position = self.audio.position().as_secs_f64();
        }
        if self.audio.is_active() && self.audio.is_finished() && !self.player.loading {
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

        self.ensure_recommendations();
        self.toasts.retain(|t| t.at.elapsed() < t.ttl);
    }

    fn busy_loading(&self) -> bool {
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

    fn playing(&self) -> bool {
        self.audio.is_active() && !self.audio.is_paused()
    }

    fn deadlines(&self, ctx: &egui::Context) {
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

    fn social_line(&self) -> String {
        if let Some(me) = &self.me {
            let followers = me.followers_count.unwrap_or(0);
            let tracks = me.track_count.unwrap_or(0);
            format!(
                "{} подписчиков · {} треков",
                format_count(followers),
                tracks
            )
        } else {
            "Неофициальный клиент SoundCloud".into()
        }
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _: &egui::Context, input: &mut egui::RawInput) {
        // epaint uses the advertised maximum as the width of the glyph atlas.
        // Leave the GPU's own limit alone on smaller devices.
        input.max_texture_side = input.max_texture_side.map(|side| side.min(4096));
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.run_logic(ctx, frame, frame.winit_window());
    }
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.draw(ui, frame);
    }
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_settings();
    }
}
impl App {
    pub fn run_logic(
        &mut self,
        ctx: &egui::Context,
        frame: &impl raw_window_handle::HasWindowHandle,
        window: Option<&std::sync::Arc<winit::window::Window>>,
    ) {
        // Wait until eframe has shown the window once, then remove the Windows
        // outline / winit's 1px undecorated-shadow strip.
        if !self.window_style_applied && self.logic_frames >= 1 {
            self.window_style_applied = crate::window_style::configure_main_window(frame, window);
        }
        self.logic_frames = self.logic_frames.saturating_add(1);
        if crate::taskbar::take_readd_request()
            && let Some(taskbar) = self.taskbar.as_mut()
        {
            let _ = taskbar.refresh_buttons();
        }
        for command in crate::taskbar::take_commands() {
            match command {
                crate::taskbar::PlayerCommand::Previous => self.prev_track(),
                crate::taskbar::PlayerCommand::Toggle => self.toggle_play(),
                crate::taskbar::PlayerCommand::Next => self.next_track(false),
                crate::taskbar::PlayerCommand::Like => {
                    if let Some(track) = self.player.track.clone() {
                        self.toggle_like(&track);
                    }
                }
                crate::taskbar::PlayerCommand::Dislike => {
                    if let Some(track) = self.player.track.clone() {
                        self.toggle_dislike(&track);
                    }
                }
            }
        }
        for command in crate::smtc::take_commands() {
            match command {
                crate::smtc::MediaCommand::Play => self.media_play(),
                crate::smtc::MediaCommand::Pause => self.media_pause(),
                crate::smtc::MediaCommand::Next => self.next_track(false),
                crate::smtc::MediaCommand::Previous => self.prev_track(),
                crate::smtc::MediaCommand::Seek(seconds) => self.seek_to(seconds),
            }
        }
        #[cfg(feature = "playback-bench")]
        if crate::bench::isolate() && self.logic_frames < 3 {
            ctx.request_repaint();
            if self.logic_frames == 1 && std::env::var_os("SC_BENCH_COVERS").is_some() {
                for i in 0..8 {
                    self.images
                        .insert(ctx, format!("probe-{i}"), crate::bench::test_cover(i));
                }
            }
            crate::bench::sample("empty_frame");
            return;
        }
        self.poll_events(ctx, frame);
        self.tick_like_view(ctx);
        if self.update_tick(ctx) {
            return;
        }
        self.tick();
        let taskbar_liked = self
            .player
            .track
            .as_ref()
            .is_some_and(|track| self.is_liked(track.id));
        let taskbar_disliked = self
            .player
            .track
            .as_ref()
            .is_some_and(|track| self.is_disliked(track.id));
        if let Some(taskbar) = self.taskbar.as_mut() {
            taskbar.set_playing(self.audio.is_active() && !self.audio.is_paused());
            taskbar.set_liked(taskbar_liked);
            taskbar.set_disliked(taskbar_disliked);
        }
        let playing = self.playing();
        let position = Duration::from_secs_f64(self.player.position.max(0.0));
        let now_playing = self
            .player
            .track
            .as_ref()
            .map(|track| crate::smtc::NowPlaying {
                id: track.id,
                title: track.title(),
                artist: track.artist(),
                duration: track.duration(),
                cover_url: track.cover_url(),
            });
        let cover_request = if let Some(smtc) = self.smtc.as_mut() {
            smtc.sync(now_playing, playing, self.player.loading, position)
        } else {
            None
        };
        if let Some(url) = cover_request {
            self.backend.cover_art(url);
        }
        self.synced_playing = playing;
        self.synced_track = self.player.track.as_ref().map(|track| track.id);
        self.synced_pos_ms = position.as_millis() as u64;
        let hidden = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if hidden {
            let elapsed = self.minimized_at.get_or_insert_with(Instant::now).elapsed();
            if elapsed >= BACKGROUND_DELAY {
                self.images
                    .background(self.player.track.as_deref().and_then(Track::cover_url));
            } else {
                ctx.request_repaint_after(BACKGROUND_DELAY - elapsed);
            }
        } else {
            self.minimized_at = None;
        }
        let remaining = self.audio.duration().saturating_sub(position);
        if let Some(d) = frame_delay(
            self.busy_loading(),
            playing,
            hidden || !ctx.input(|i| i.focused),
            remaining,
        ) {
            ctx.request_repaint_after(d);
        }
        self.deadlines(ctx);
    }

    pub fn background_images(&mut self) -> impl Iterator<Item = egui::TextureId> + '_ {
        self.images
            .background(self.player.track.as_deref().and_then(Track::cover_url));
        self.images.ids()
    }
    pub fn draw(&mut self, ui: &mut Ui, frame: &impl raw_window_handle::HasWindowHandle) {
        let ctx = ui.ctx().clone();
        let verifying = self.like_view.as_ref().is_some_and(|v| v.shows_window());
        if self.panel_draft.is_none() && !verifying && self.editor.is_none() {
            self.handle_hotkeys(&ctx);
        }
        if !verifying {
            self.clipboard_input(&ctx);
        }

        self.draw_player(ui);
        self.draw_top(ui);
        self.draw_content(ui);
        self.draw_like_status_overlay(&ctx);
        self.draw_window_chrome(&ctx);
        self.draw_panel_editor(&ctx);
        self.draw_login_window(&ctx);
        self.draw_settings_window(&ctx);
        self.draw_net_check_window(&ctx);
        self.draw_queue_window(&ctx);
        self.draw_editor(&ctx);
        self.draw_toasts(&ctx);
        self.draw_update(&ctx);
        #[cfg(feature = "playback-bench")]
        if self.logic_frames == 1 || self.logic_frames == 6 || self.logic_frames == 60 {
            let [w, h] = ctx.fonts(|f| f.font_image_size());
            crate::bench::sample(&format!("atlas_{w}x{h}"));
        }
        if let Some(mut view) = self.like_view.take() {
            if view.epoch == self.backend.epoch() {
                match view.update(&ctx) {
                    Ok(false) => self.like_view = Some(view),
                    result => {
                        self.backend
                            .finish_like(view.track, view.like, result.map(|_| ()));
                    }
                }
            } else {
                self.pending_likes.clear();
            }
        }
        if self.follow_view.is_none()
            && let Some((user, follow)) = self.pending_follow.take()
        {
            match crate::like_window::FollowView::start(
                frame,
                &self.api,
                self.backend.epoch(),
                user.clone(),
                follow,
            ) {
                Ok(view) => {
                    self.follow_view = Some(view);
                    ctx.request_repaint_after(Duration::from_millis(80));
                }
                Err(e) => {
                    self.follow_pending.remove(&user.id);
                    let msg = e.to_string();
                    self.toast(
                        format!("Не удалось изменить подписку: {msg}"),
                        ToastKind::Error,
                    );
                    if msg.contains("Нужен вход") {
                        self.handle_auth_error(&msg);
                    }
                }
            }
        }
        if let Some(mut view) = self.follow_view.take() {
            if view.epoch == self.backend.epoch() {
                match view.update(&ctx) {
                    Ok(false) => {
                        self.follow_view = Some(view);
                    }
                    Ok(true) => {
                        self.follow_pending.remove(&view.user.id);
                        if view.follow {
                            self.following_ids.insert(view.user.id);
                            if !self
                                .subscriptions
                                .users
                                .iter()
                                .any(|u| u.id == view.user.id)
                            {
                                self.subscriptions.users.insert(0, view.user.clone());
                            }
                        } else {
                            self.following_ids.remove(&view.user.id);
                            self.subscriptions.users.retain(|u| u.id != view.user.id);
                            self.subscriptions.latest.remove(&view.user.id);
                            self.subscriptions.checked.remove(&view.user.id);
                            self.subscriptions.failed.remove(&view.user.id);
                        }
                        self.sort_subscriptions();
                        self.toast(
                            if view.follow {
                                "Вы подписались на артиста"
                            } else {
                                "Подписка отменена"
                            },
                            ToastKind::Ok,
                        );
                        ctx.request_repaint();
                    }
                    Err(e) => {
                        self.follow_pending.remove(&view.user.id);
                        let msg = e.to_string();
                        self.toast(
                            format!("Не удалось изменить подписку: {msg}"),
                            ToastKind::Error,
                        );
                        if msg.contains("Нужен вход") {
                            self.handle_auth_error(&msg);
                        }
                        ctx.request_repaint();
                    }
                }
            } else {
                self.follow_pending.clear();
            }
        }
        if !self.like_view.as_ref().is_some_and(|v| v.shows_window()) {
            self.clipboard_output(&ctx);
        }

        // Taskbar/SMTC state is synchronized in `logic`; if a UI click changed
        // playback state, request one extra frame so those controls update even
        // when the UI becomes idle afterwards.
        self.deadlines(&ctx);
        let playing_now = self.playing();
        let track_now = self.player.track.as_ref().map(|track| track.id);
        let pos_now_ms = (self.player.position.max(0.0) * 1000.0).round() as u64;
        if playing_now != self.synced_playing
            || track_now != self.synced_track
            || (!playing_now && pos_now_ms.abs_diff(self.synced_pos_ms) >= 400)
        {
            ctx.request_repaint();
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if !self.updates.closing {
            self.save_settings();
        }
        if let Some(s) = &mut self.session {
            s.zeroize();
        }
    }
}

impl SearchState {
    fn loading_any(&self) -> bool {
        self.tracks.loading || self.playlists.loading || self.users.loading
    }
}

fn parse_hotkey(text: &str) -> Option<(egui::Key, bool, bool, bool)> {
    let mut ctrl = false;
    let mut shift = false;
    let mut alt = false;
    let mut key = None;
    for part in text.split('+') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "shift" => shift = true,
            "alt" => alt = true,
            _ => {
                if let Some(k) = egui::Key::from_name(part) {
                    key = Some(k);
                }
            }
        }
    }
    key.map(|k| (k, ctrl, shift, alt))
}

fn format_hotkey(key: egui::Key, modifiers: egui::Modifiers) -> String {
    let mut parts = Vec::new();
    if modifiers.ctrl || modifiers.command {
        parts.push("Ctrl".to_string());
    }
    if modifiers.alt {
        parts.push("Alt".to_string());
    }
    if modifiers.shift {
        parts.push("Shift".to_string());
    }
    parts.push(key.name().to_string());
    parts.join("+")
}

fn is_modifier_key(key: egui::Key) -> bool {
    matches!(
        key,
        egui::Key::ShiftLeft
            | egui::Key::ShiftRight
            | egui::Key::ControlLeft
            | egui::Key::ControlRight
            | egui::Key::AltLeft
            | egui::Key::AltRight
            | egui::Key::SuperLeft
            | egui::Key::SuperRight
    )
}

mod ui;

#[cfg(test)]
mod hotkey_tests {
    use super::{format_hotkey, is_modifier_key, parse_hotkey};
    use egui::{Key, Modifiers};

    #[test]
    fn parses_ctrl_r() {
        assert_eq!(parse_hotkey("Ctrl+R"), Some((Key::R, true, false, false)));
    }

    #[test]
    fn accepts_extra_spaces_and_order() {
        assert_eq!(
            parse_hotkey(" Alt + Ctrl + F5 "),
            Some((Key::F5, true, false, true))
        );
    }

    #[test]
    fn rejects_incomplete_combo() {
        assert!(parse_hotkey("").is_none());
        assert!(parse_hotkey("Ctrl+Shift").is_none());
    }

    #[test]
    fn formats_capture_in_order() {
        let mods = Modifiers {
            ctrl: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert_eq!(format_hotkey(Key::R, mods), "Ctrl+Alt+Shift+R");
    }

    #[test]
    fn modifier_keys_are_skipped_while_capturing() {
        assert!(is_modifier_key(Key::ControlLeft));
        assert!(!is_modifier_key(Key::R));
    }
}

fn accept_event(current: u64, epoch: u64, event: &AppEvent) -> bool {
    current == epoch
        || !matches!(
            event,
            AppEvent::RefreshUnavailable(_)
                | AppEvent::Refreshed(_)
                | AppEvent::LoginFinished { .. }
                | AppEvent::LoginFailed(_)
                | AppEvent::Me(_)
                | AppEvent::Followings(_)
                | AppEvent::ReleaseLimited
                | AppEvent::SubscriptionReleases(_)
                | AppEvent::Radio { .. }
                | AppEvent::ArtistTracks { .. }
                | AppEvent::UserProfile { .. }
                | AppEvent::QueueTail(..)
                | AppEvent::Playlist(..)
                | AppEvent::TrackPage(..)
                | AppEvent::Likes { .. }
                | AppEvent::LikeReady { .. }
                | AppEvent::Liked { .. }
                | AppEvent::PlaylistSaved(_)
                | AppEvent::Playlists { .. }
                | AppEvent::MyTracks { .. }
                | AppEvent::Recommendations { .. }
        )
}

#[test]
fn late_refresh_after_logout_is_ignored() {
    let s = crate::auth::session_from_input("abcdefghijklmnop", None).unwrap();
    let result = AppEvent::Refreshed(Ok(s));
    assert!(accept_event(3, 3, &result));
    assert!(!accept_event(4, 3, &result));
    assert!(!accept_event(
        4,
        3,
        &AppEvent::Refreshed(Err("late".into()))
    ));
    assert!(!accept_event(4, 3, &AppEvent::Me(Err("late".into()))));
}
#[test]
fn rapid_track_switch_ignores_stale_downloads() {
    let mut p = PlayerState::default();
    for id in 1..=100 {
        p.track = Some(Rc::new(Track {
            id,
            ..Default::default()
        }));
        p.downloading_id = Some(id);
        assert!(!p.accepts_download(id - 1));
        assert!(p.accepts_download(id));
        p.downloading_id = None;
        assert!(!p.accepts_download(id));
    }
}

#[test]
fn old_session_cannot_open_like_window() {
    assert!(!accept_event(
        2,
        1,
        &AppEvent::LikeReady {
            user: 1,
            id: 2,
            like: true,
            actual_liked: None
        }
    ));
    assert!(!accept_event(
        2,
        1,
        &AppEvent::Liked {
            id: 2,
            like: true,
            result: Ok(())
        }
    ));
}

impl SubscriptionsState {
    // Keep SoundCloud's subscription order intact. Only recent releases get a date key.
    fn key(
        latest: &HashMap<u64, Option<LatestRelease>>,
        user: &User,
        index: usize,
        now: i64,
    ) -> (std::cmp::Reverse<i64>, usize) {
        let date = latest
            .get(&user.id)
            .and_then(Option::as_ref)
            .map(|r| r.timestamp)
            .filter(|&t| Self::recent(t, now))
            .unwrap_or(0);
        (std::cmp::Reverse(date), index)
    }

    fn sort(&mut self) {
        let now = auth::now_unix();
        self.display.clear();
        self.display.extend(0..self.users.len());
        self.display
            .sort_unstable_by_key(|&i| Self::key(&self.latest, &self.users[i], i, now));
    }
    fn recent(timestamp: i64, now: i64) -> bool {
        timestamp > 0 && now.saturating_sub(timestamp) <= 30 * 24 * 3600
    }

    fn next_batch(&mut self, now: Instant) -> Vec<u64> {
        if self.in_flight.len() >= 3
            || self.loading
            || self.rate_limited_until.is_some_and(|t| t > now)
        {
            return vec![];
        }
        if self.pending.is_empty() {
            if !self.in_flight.is_empty() || self.next_scan.is_some_and(|t| now < t) {
                return vec![];
            }
            self.sort();
            self.pending = self
                .users
                .iter()
                .filter(|u| self.needs_release(u.id, now))
                .map(|u| u.id)
                .collect();
            self.next_scan = Some(now + Duration::from_secs(60));
        }
        let batch: Vec<_> = self
            .pending
            .drain(..self.pending.len().min(3 - self.in_flight.len()))
            .collect();
        self.in_flight.extend(batch.iter().copied());
        batch
    }

    fn apply_releases(
        &mut self,
        updates: Vec<(u64, Option<LatestRelease>, bool)>,
        following: &HashSet<u64>,
        now: Instant,
    ) {
        for (id, latest, complete) in updates {
            self.in_flight.remove(&id);
            if !following.contains(&id) {
                continue;
            }
            self.checked.insert(id, now);
            let old = self
                .latest
                .get(&id)
                .and_then(Option::as_ref)
                .map_or(0, |r| r.timestamp);
            let new = latest.as_ref().map_or(0, |r| r.timestamp);
            if complete {
                self.failed.remove(&id);
            } else {
                self.failed.insert(id);
                if new <= old {
                    continue;
                }
            }
            self.latest.insert(id, latest);
            let unix = auth::now_unix();
            if old != new && (Self::recent(old, unix) || Self::recent(new, unix)) {
                if self.display.len() != self.users.len() {
                    self.sort();
                    continue;
                }
                if let Some(pos) = self.display.iter().position(|&i| self.users[i].id == id) {
                    let i = self.display.remove(pos);
                    let key = Self::key(&self.latest, &self.users[i], i, unix);
                    let at = self.display.partition_point(|&j| {
                        Self::key(&self.latest, &self.users[j], j, unix) < key
                    });
                    self.display.insert(at, i);
                }
            }
        }
    }

    fn needs_release(&self, id: u64, now: Instant) -> bool {
        let ttl = if self.latest.contains_key(&id) && !self.failed.contains(&id) {
            900
        } else {
            60
        };
        self.checked
            .get(&id)
            .is_none_or(|t| now.saturating_duration_since(*t) >= Duration::from_secs(ttl))
    }
}
#[test]
fn stale_social_events_are_rejected() {
    for event in [
        AppEvent::Followings(Ok(vec![])),
        AppEvent::SubscriptionReleases(vec![]),
        AppEvent::ReleaseLimited,
        AppEvent::Radio {
            seq: 1,
            seed: Track::default(),
            result: Err(String::new()),
        },
    ] {
        assert!(!accept_event(2, 1, &event));
        assert!(accept_event(2, 2, &event));
    }
}
#[test]
fn releases_reorder_immediately_without_skipping_offscreen_artists() {
    let now = Instant::now();
    let mut state = SubscriptionsState::default();
    let following: HashSet<_> = (1..=503).collect();
    state.users = (1..=503)
        .map(|id| User {
            id,
            username: format!("artist {id:03}"),
            ..Default::default()
        })
        .collect();
    let mut checked = HashSet::new();
    loop {
        let ids = state.next_batch(now);
        if ids.is_empty() {
            break;
        }
        assert!(ids.len() <= 3 && state.next_batch(now).is_empty());

        let updates = ids
            .into_iter()
            .map(|id| {
                assert!(checked.insert(id));
                (
                    id,
                    Some(LatestRelease {
                        timestamp: if id % 2 == 0 {
                            auth::now_unix() - id as i64
                        } else {
                            1
                        },
                        ..Default::default()
                    }),
                    true,
                )
            })
            .collect();
        state.apply_releases(updates, &following, now);
        assert_eq!(state.users[state.display[0]].id, 2);
    }
    assert_eq!(checked, following);
    assert_eq!(
        state
            .display
            .iter()
            .map(|&i| state.users[i].id)
            .collect::<Vec<_>>(),
        (2..=502)
            .step_by(2)
            .chain((1..=503).step_by(2))
            .collect::<Vec<_>>()
    );
}

#[test]
fn release_slots_refill_without_waiting_for_other_artists() {
    let mut state = SubscriptionsState::default();
    let now = Instant::now();
    state.users = (1..=5)
        .map(|id| User {
            id,
            ..Default::default()
        })
        .collect();
    assert_eq!(state.next_batch(now), [1, 2, 3]);
    state.apply_releases(vec![(2, None, true)], &HashSet::from([1, 2, 3, 4, 5]), now);
    assert_eq!(state.next_batch(now), [4]);
    state.rate_limited_until = Some(now + Duration::from_secs(60));
    state.apply_releases(vec![(3, None, false)], &HashSet::from([1, 2, 3, 4, 5]), now);
    assert!(state.next_batch(now).is_empty());
    assert_eq!(state.next_batch(now + Duration::from_secs(60)), [5]);
}

#[test]
fn release_order_uses_dates_then_original_subscription_order() {
    let now = auth::now_unix();
    let mut sub = SubscriptionsState::default();
    let ids = [98, 32, 1, 77, 5, 111, 15];
    sub.users = ids
        .into_iter()
        .map(|id| User {
            id,
            ..Default::default()
        })
        .collect();
    sub.sort();
    let following = ids.into_iter().collect();
    for (id, age) in [
        (15, 40),
        (77, 100),
        (111, 40),
        (32, 30),
        (1, 32 * 86400),
        (98, 90 * 86400),
    ] {
        sub.apply_releases(
            vec![(
                id,
                Some(LatestRelease {
                    timestamp: now - age,
                    ..Default::default()
                }),
                true,
            )],
            &following,
            Instant::now(),
        );
    }
    for _ in 0..2 {
        assert_eq!(
            sub.display
                .iter()
                .map(|&i| sub.users[i].id)
                .collect::<Vec<_>>(),
            [32, 111, 15, 77, 98, 1, 5]
        );
        sub.sort();
    }
}

#[test]
fn partial_release_keeps_newest_and_retries_only_failed_artists() {
    let now = Instant::now();
    let mut state = SubscriptionsState::default();
    let following = HashSet::from([1, 2]);
    state.users = vec![
        User {
            id: 1,
            ..Default::default()
        },
        User {
            id: 2,
            ..Default::default()
        },
    ];
    let base = auth::now_unix() - 20;
    let release = |timestamp| {
        Some(LatestRelease {
            timestamp: base + timestamp,
            ..Default::default()
        })
    };
    state.apply_releases(
        vec![
            (1, None, true),
            (2, release(10), false),
            (3, release(20), true),
        ],
        &following,
        now,
    );
    assert_eq!(state.users[state.display[0]].id, 2);
    assert!(!state.latest.contains_key(&3));
    let later = now + Duration::from_secs(60);
    assert_eq!(state.next_batch(later), vec![2]);
    state.apply_releases(vec![(2, release(5), false)], &following, later);
    assert_eq!(state.latest[&2].as_ref().unwrap().timestamp, base + 10);
    state.apply_releases(vec![(2, None, true)], &following, later);
    assert!(state.failed.is_empty());
    assert!(state.latest[&2].is_none());
}

#[test]
fn release_cache_has_backoff_and_expiry() {
    let mut state = SubscriptionsState::default();
    let now = Instant::now();
    assert!(state.needs_release(1, now));
    state.checked.insert(1, now);
    assert!(!state.needs_release(1, now));
    assert!(state.needs_release(1, now + Duration::from_secs(60)));
    state.latest.insert(1, None);
    assert!(!state.needs_release(1, now + Duration::from_secs(60)));
    assert!(state.needs_release(1, now + Duration::from_secs(900)));
}

#[test]
fn page_snapshot_shares_rows_until_update() {
    let mut page = Page::<Track>::default();
    Rc::make_mut(&mut page.items).resize(500, Track::default());
    let snapshot = page.items.clone();
    assert!(Rc::ptr_eq(&snapshot, &page.items));
    page.reset();
    assert_eq!(snapshot.len(), 500);
    assert!(page.items.is_empty());
}

#[derive(Default)]
struct PlaybackGeneration(u64);
impl PlaybackGeneration {
    fn advance(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(1);
        self.0
    }
    fn current(&self, id: u64) -> bool {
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

const SEARCH_DELAY: Duration = Duration::from_millis(260);
const SAVE_DELAY: Duration = Duration::from_secs(2);
pub(crate) const BACKGROUND_DELAY: Duration = Duration::from_secs(10);

fn frame_delay(
    busy: bool,
    playing: bool,
    minimized: bool,
    remaining: Duration,
) -> Option<Duration> {
    if busy && !minimized {
        return Some(Duration::from_millis(120));
    }
    if !playing {
        return busy.then_some(Duration::from_secs(1));
    }
    // Stay responsive at the end of a track even if the window is minimized.
    let ms = if remaining <= Duration::from_secs(1) {
        60
    } else if minimized {
        1000
    } else {
        120
    };
    Some(Duration::from_millis(ms))
}
#[test]
fn background_playback_slows_only_away_from_transition() {
    let far = Duration::from_secs(30);
    assert_eq!(frame_delay(false, false, false, far), None);
    assert_eq!(
        frame_delay(false, true, false, far),
        Some(Duration::from_millis(120))
    );
    assert_eq!(
        frame_delay(false, true, true, far),
        Some(Duration::from_secs(1))
    );
    assert_eq!(
        frame_delay(false, true, true, Duration::ZERO),
        Some(Duration::from_millis(60))
    );
    assert_eq!(
        frame_delay(true, false, true, far),
        Some(Duration::from_secs(1))
    );
}

fn taste_seeds(likes: &[Track], dislikes: &DislikeStore) -> Vec<u64> {
    let mut ids = Vec::with_capacity(3);
    let mut artists = HashSet::new();
    for t in likes.iter().take(50) {
        if t.id == 0 || dislikes.contains(t.id) || ids.contains(&t.id) {
            continue;
        }
        if let Some(id) = t.user.as_ref().map(|u| u.id).filter(|id| *id != 0)
            && !artists.insert(id)
        {
            continue;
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

#[test]
#[ignore = "read-only public SoundCloud timing, direct network only"]
fn time_public_releases() {
    let ids = [
        856062, 203410014, 177989887, 28899140, 91082187, 990088180, 7421335, 12025, 1761196392,
        1285025987, 166354982, 311524472,
    ];
    let (tx, rx) = crossbeam_channel::unbounded();
    let mut backend = Backend::new(
        ApiClient::new(client_id::FALLBACK_CLIENT_ID.to_owned(), false, None).unwrap(),
        tx,
        egui::Context::default(),
        AppPaths::with_root(std::env::temp_dir()),
    )
    .unwrap();
    let mut sub = SubscriptionsState::default();
    let following = ids.into_iter().collect();
    sub.users = ids
        .into_iter()
        .map(|id| User {
            id,
            ..Default::default()
        })
        .collect();
    let start = Instant::now();
    while sub.checked.len() < ids.len() {
        let batch = sub.next_batch(Instant::now());
        if !batch.is_empty() {
            backend.subscription_releases(batch);
        }
        if let (_, AppEvent::SubscriptionReleases(updates)) =
            rx.recv_timeout(Duration::from_secs(50)).unwrap()
        {
            for (id, r, ok) in &updates {
                println!(
                    "release {} {} {} {}",
                    start.elapsed().as_millis(),
                    id,
                    ok,
                    r.as_ref().map_or(0, |x| x.timestamp)
                );
            }
            sub.apply_releases(updates, &following, Instant::now());
        }
    }
}
