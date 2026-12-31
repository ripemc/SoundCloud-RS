//! Shared page snapshots and view state. Screen-specific behavior lives in the corresponding modules.
use super::*;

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
    // An error is a completed attempt. Retry only on explicit refresh.
    pub(super) fn needs_first_page(&self) -> bool {
        !self.loading && !self.loaded
    }
    pub(super) fn begin(&mut self) {
        self.loading = true;
        self.error = None;
    }

    pub(super) fn reset(&mut self) {
        self.items = Rc::default();
        self.next = None;
        self.loading = true;
        self.loaded = false;
        self.error = None;
    }

    pub(super) fn apply(&mut self, append: bool, result: Result<Collection<T>, String>) {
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
pub(super) enum SearchTab {
    All,
    Tracks,
    Playlists,
    Users,
}

pub(super) struct SearchState {
    pub(super) ranked: Vec<Hit>,
    #[cfg(feature = "playback-bench")]
    pub(super) started: Option<Instant>,
    pub(super) query: String,
    pub(super) submitted: String,
    pub(super) tab: SearchTab,
    pub(super) tab_changed: Option<Instant>,
    pub(super) tracks: Page<Track>,
    pub(super) playlists: Page<Playlist>,
    pub(super) users: Page<User>,
    pub(super) seq: u64,
    pub(super) last_edit: Option<Instant>,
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

pub(super) const HOME_LIKES_STEP: usize = 8;

pub(super) struct HeroTint {
    pub(super) track: u64,
    pub(super) from: [Color32; 33],
    pub(super) to: Color32,
    pub(super) start: Instant,
}
pub(super) struct HomeState {
    pub(super) featured: usize,
    pub(super) section: HomeSection,
    pub(super) hero: Option<HeroTint>,
    pub(super) changed: Option<(Instant, HomeSection)>,
    pub(super) playlist_changed: Option<Instant>,
    pub(super) playlist_pending: Option<usize>,
    pub(super) popular: Page<Track>,
    pub(super) likes_visible: usize,
    pub(super) playlist_page: usize,
    pub(super) expanded_playlist: Option<u64>,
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

pub(super) struct PlaylistView {
    pub(super) id: u64,
    pub(super) data: Option<Rc<Playlist>>,
    pub(super) loading: bool,
    pub(super) error: Option<String>,
}

pub(super) struct UserView {
    pub(super) links: Vec<crate::model::ArtistLink>,
    pub(super) user: User,
    pub(super) data: Option<Rc<UserProfileData>>,
    pub(super) loading: bool,
    pub(super) error: Option<String>,
    pub(super) expanded_album: Option<u64>,
    pub(super) show_all_tracks: bool,
    pub(super) album_page: usize,
}

pub(super) struct TrackView {
    pub(super) id: u64,
    pub(super) data: Option<Rc<Track>>,
    pub(super) loading: bool,
    pub(super) error: Option<String>,
}

#[derive(Default)]
pub(super) struct SubscriptionsState {
    pub(super) display: Vec<usize>,
    pub(super) users: Vec<User>,
    pub(super) latest: HashMap<u64, Option<LatestRelease>>,
    pub(super) loading: bool,
    pub(super) loaded: bool,
    pub(super) checked: HashMap<u64, Instant>,
    pub(super) in_flight: HashSet<u64>,
    pub(super) rate_limited_until: Option<Instant>,
    pub(super) pending: std::collections::VecDeque<u64>,
    pub(super) next_scan: Option<Instant>,
    pub(super) failed: HashSet<u64>,
    pub(super) error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum Repeat {
    Off,
    All,
    One,
}

pub(super) struct PlayerState {
    pub(super) track: Option<Rc<Track>>,
    pub(super) loading: bool,
    pub(super) downloading_id: Option<u64>,
    pub(super) drm_request: Option<(u64, u64)>,
    pub(super) received: u64,
    pub(super) total: Option<u64>,
    pub(super) position: f64,
    pub(super) seek_drag: Option<f64>,
}

impl PlayerState {
    pub(super) fn preparing_drm(&self, seq: u64) -> bool {
        self.loading
            && self
                .drm_request
                .is_some_and(|(request, id)| request == seq && self.accepts_download(id))
    }

    pub(super) fn accepts_download(&self, id: u64) -> bool {
        self.downloading_id == Some(id) && self.track.as_ref().is_some_and(|t| t.id == id)
    }
}

pub(super) struct PreparedTrack {
    pub(super) path: PathBuf,
    pub(super) duration_ms: u64,
    pub(super) protected: Option<crate::playready::ProtectedAudio>,
}
impl Default for PlayerState {
    fn default() -> Self {
        Self {
            track: None,
            loading: false,
            downloading_id: None,
            drm_request: None,
            received: 0,
            total: None,
            position: 0.0,
            seek_drag: None,
        }
    }
}

pub(super) struct LoginUi {
    pub(super) browsers: Vec<crate::shell::Browser>,
    pub(super) browser: usize,
    pub(super) external: bool,
    pub(super) open: bool,
    pub(super) waiting: bool,
    pub(super) error: Option<String>,
    pub(super) token: String,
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

#[test]
fn first_page_does_not_repeat_during_loading_or_after_errors() {
    let mut p: Page<Track> = Page::default();
    assert!(p.needs_first_page());
    p.begin();
    assert!(!p.needs_first_page());
    p.apply(false, Err("offline".into()));
    assert!(!p.needs_first_page());
    p.reset();
    assert!(!p.needs_first_page());
    p.apply(false, Ok(Collection::default()));
    assert!(!p.needs_first_page());
}

#[test]
fn drm_notice_requires_current_selected_download() {
    let mut p = PlayerState::default();
    p.track = Some(Rc::new(Track {
        id: 42,
        ..Default::default()
    }));
    p.drm_request = Some((7, 42));
    assert!(!p.preparing_drm(7));
    p.loading = true;
    p.downloading_id = Some(42);
    assert!(p.preparing_drm(7));
    assert!(!p.preparing_drm(8));
    p.drm_request = Some((7, 99));
    assert!(!p.preparing_drm(7));
    p.drm_request = Some((7, 42));
    p.loading = false;
    assert!(!p.preparing_drm(7));
}
