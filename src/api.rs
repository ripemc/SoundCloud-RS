use std::{
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::Duration,
};

use anyhow::{Context, Result, anyhow};
use reqwest::{
    Client, StatusCode,
    header::{HeaderMap, HeaderName, HeaderValue},
};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::model::{Collection, LikeItem, Me, Playlist, Track, User};

pub const API_BASE: &str = "https://api-v2.soundcloud.com";
pub const USER_AGENT: &str = concat!(
    "SoundCloudRS/",
    env!("CARGO_PKG_VERSION"),
    " (Windows; native Rust client)"
);

#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: u16,
    pub message: String,
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HTTP {}: {}", self.status, self.message)
    }
}

impl std::error::Error for ApiError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    Progressive,
    Hls,
}

#[derive(Debug, Clone)]
pub struct StreamSource {
    pub url: String,
    pub kind: StreamKind,
    pub mime: String,
    pub protocol: String,
    pub license_token: Option<String>,
}

const FAST_LIKE_MAGIC: &[u8; 4] = b"SCFL";

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct FastLikeSession {
    query: Vec<(String, String)>,
    headers: Vec<(String, String)>,
    cookies: Vec<(String, String)>,
    datadome_client_id: String,
    #[serde(default)]
    updated_at: i64,
}

impl FastLikeSession {
    /// Builds a replayable session from a successful WebView2 like request.
    /// The OAuth token is deliberately not stored here; callers add it from
    /// the active `ApiClient` when replaying.
    pub(crate) fn capture(
        url: &str,
        request_headers: &[(String, String)],
        cookies: Vec<(String, String)>,
    ) -> Option<Self> {
        let parsed = Url::parse(url).ok()?;
        if parsed.host_str() != Some("api-v2.soundcloud.com")
            || !parsed.path().contains("/track_likes/")
        {
            return None;
        }
        if !cookies
            .iter()
            .any(|(name, value)| name == "datadome" && !value.is_empty())
        {
            return None;
        }
        let datadome_client_id = request_headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("x-datadome-clientid"))
            .map(|(_, value)| value.clone())
            .filter(|value| !value.is_empty())?;
        let headers: Vec<(String, String)> = request_headers
            .iter()
            .filter(|(name, value)| {
                !value.is_empty()
                    && matches!(
                        name.to_ascii_lowercase().as_str(),
                        "user-agent"
                            | "accept"
                            | "accept-language"
                            | "origin"
                            | "referer"
                            | "sec-fetch-dest"
                            | "sec-fetch-mode"
                            | "sec-fetch-site"
                            | "sec-ch-ua"
                            | "sec-ch-ua-mobile"
                            | "sec-ch-ua-platform"
                    )
            })
            .cloned()
            .collect();
        if headers.is_empty() {
            return None;
        }
        let query: Vec<(String, String)> = parsed
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        Some(Self {
            query,
            headers,
            cookies,
            datadome_client_id,
            updated_at: crate::auth::now_unix(),
        })
    }

    fn valid(&self) -> bool {
        !self.query.is_empty()
            && !self.headers.is_empty()
            && !self.datadome_client_id.is_empty()
            && self
                .cookies
                .iter()
                .any(|(name, value)| name == "datadome" && !value.is_empty())
    }

    fn save(&self, path: &Path) -> Result<()> {
        let plain = zeroize::Zeroizing::new(serde_json::to_vec(self)?);
        let cipher = crate::secure::protect(&plain)?;
        let mut out = Vec::with_capacity(4 + cipher.len());
        out.extend_from_slice(FAST_LIKE_MAGIC);
        out.extend_from_slice(&cipher);
        crate::paths::atomic_write(path, &out)
    }

    fn load(path: &Path) -> Option<Self> {
        let data = std::fs::read(path).ok()?;
        if data.len() < 5 || &data[..4] != FAST_LIKE_MAGIC {
            return None;
        }
        let plain = zeroize::Zeroizing::new(crate::secure::unprotect(&data[4..]).ok()?);
        let session: Self = serde_json::from_slice(&plain).ok()?;
        session.valid().then_some(session)
    }

    fn clear_file(path: &Path) {
        match std::fs::remove_file(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => {}
        }
    }

    fn url(&self, user: u64, track: u64, fallback_client_id: &str) -> String {
        let mut url = Url::parse(API_BASE).expect("valid API base");
        url.set_path(&format!("/users/{user}/track_likes/{track}"));
        {
            let mut pairs = url.query_pairs_mut();
            for (key, value) in &self.query {
                pairs.append_pair(key, value);
            }
            if !self.query.iter().any(|(key, _)| key == "client_id") {
                pairs.append_pair("client_id", fallback_client_id);
            }
        }
        url.to_string()
    }

    fn cookies_header(&self) -> String {
        self.cookies
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    fn update_datadome_cookie(&mut self, value: &str) {
        if let Some((_, existing)) = self.cookies.iter_mut().find(|(k, _)| k == "datadome") {
            *existing = value.to_owned();
        } else {
            self.cookies.push(("datadome".into(), value.to_owned()));
        }
    }
}

fn datadome_from_set_cookie(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    let rest = lower
        .split(';')
        .find_map(|part| part.trim().strip_prefix("datadome="))?;
    let value = rest.trim();
    if value.is_empty()
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'~' | b'-' | b'.' | b'='))
    {
        return None;
    }
    // Preserve the original casing from the header value.
    let start = raw.len() - raw.trim_start().len();
    let raw_rest = raw[start..].trim_start();
    let eq = raw_rest.find('=')?;
    let up_to = raw_rest[..eq].len();
    if !raw_rest[..up_to].eq_ignore_ascii_case("datadome") {
        return None;
    }
    let val = raw_rest[eq + 1..].split(';').next()?.trim();
    (!val.is_empty()).then(|| val.to_owned())
}

// Snapshots share only the profile for their own token. A token change
// atomically detaches both values, including any in-flight /me request.
#[derive(Clone, Default)]
struct Identity {
    token: Option<Arc<str>>,
    profile: Arc<tokio::sync::OnceCell<Me>>,
}

#[derive(Clone)]
pub struct ApiClient {
    http: Arc<RwLock<Client>>,
    route: tokio::sync::watch::Sender<u64>,
    rebuilt: Arc<tokio::sync::Mutex<Option<std::time::Instant>>>,
    client_id: Arc<RwLock<String>>,
    identity: Arc<RwLock<Identity>>,
    fast_like: Arc<RwLock<Option<FastLikeSession>>>,
    fast_like_file: Arc<RwLock<Option<PathBuf>>>,
    proxy_url: Option<String>,
    warp: Option<Arc<crate::warp::WarpManager>>,
}

impl ApiClient {
    pub fn new(
        client_id: String,
        bypass: bool,
        warp_file: Option<std::path::PathBuf>,
    ) -> Result<Self> {
        let mut warp = None;
        let mut proxy_url = None;
        if bypass {
            if let Some(path) = warp_file {
                warp = Some(crate::warp::WarpManager::start(path));
            }
            match crate::bypass::start(warp.clone()) {
                Ok(addr) => {
                    let url = format!("http://{addr}");
                    proxy_url = Some(url);
                }
                Err(e) => eprintln!("DPI bypass disabled: {e:#}"),
            }
        }
        let http = Self::build_http(proxy_url.as_deref())?;
        Ok(Self {
            http: Arc::new(RwLock::new(http)),
            rebuilt: Default::default(),
            route: tokio::sync::watch::channel(0).0,
            client_id: Arc::new(RwLock::new(normalize_client_id(client_id))),
            identity: Default::default(),
            fast_like: Arc::new(RwLock::new(None)),
            fast_like_file: Arc::new(RwLock::new(None)),
            proxy_url,
            warp,
        })
    }

    pub fn webview_proxy_arg(&self) -> Option<String> {
        self.proxy_url
            .as_ref()
            .map(|url| format!("--proxy-server={url}"))
    }

    pub(crate) fn update_warp(&self) -> Option<Arc<crate::warp::WarpManager>> {
        self.warp.clone()
    }
    pub fn warp_status(&self) -> Option<String> {
        self.warp.as_ref().map(|w| w.status_text())
    }

    fn build_http(proxy: Option<&str>) -> Result<Client> {
        let mut builder = Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(12))
            .timeout(Duration::from_secs(45))
            .pool_max_idle_per_host(2)
            .pool_idle_timeout(Duration::from_secs(12))
            .gzip(true);

        if let Some(url) = proxy {
            builder = builder.proxy(reqwest::Proxy::all(url).context("DPI bypass proxy")?);
        }
        builder.build().context("build HTTP client")
    }

    pub fn http(&self) -> Client {
        self.http.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    // Only failed reads initiate recovery. Keep identity, route and active streams intact.
    pub(crate) async fn route_changed(&self) {
        if let Some(w) = &self.warp {
            w.network_changed();
        }
        crate::routes::invalidate_addresses();
        self.replace_transport(true).await;
        self.route.send_modify(|n| *n = n.wrapping_add(1));
    }
    pub(crate) async fn recover_transport(&self) {
        self.replace_transport(false).await
    }
    async fn replace_transport(&self, force: bool) {
        let mut last = self.rebuilt.lock().await;
        if !force && last.is_some_and(|t| t.elapsed() < Duration::from_secs(8)) {
            return;
        }
        let proxy = self.proxy_url.clone();
        let fresh = tokio::task::spawn_blocking(move || Self::build_http(proxy.as_deref())).await;
        if let Ok(Ok(client)) = fresh {
            let old = std::mem::replace(
                &mut *self.http.write().unwrap_or_else(|e| e.into_inner()),
                client,
            );
            drop(old);
        }
        *last = Some(std::time::Instant::now());
    }

    pub fn client_id(&self) -> String {
        self.client_id.read().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn set_client_id(&self, id: impl Into<String>) {
        if let Ok(mut guard) = self.client_id.write() {
            *guard = normalize_client_id(id.into());
        }
    }

    pub fn token(&self) -> Option<String> {
        self.identity
            .read()
            .ok()?
            .token
            .as_deref()
            .map(str::to_owned)
    }

    pub fn session_snapshot(&self) -> Self {
        Self {
            identity: Arc::new(RwLock::new(
                self.identity.read().map(|g| g.clone()).unwrap_or_default(),
            )),
            ..self.clone()
        }
    }

    pub fn set_token(&self, token: Option<String>) {
        let cleared = token.is_none();
        if let Ok(mut identity) = self.identity.write() {
            *identity = Identity {
                token: token.map(Arc::from),
                ..Default::default()
            };
        }
        if cleared {
            self.clear_fast_like();
        }
    }

    pub(crate) fn configure_fast_like(&self, path: &Path) {
        if let Ok(mut guard) = self.fast_like_file.write() {
            *guard = Some(path.to_path_buf());
        }
        if self.token().is_some() {
            if let Some(session) = FastLikeSession::load(path) {
                if let Ok(mut guard) = self.fast_like.write() {
                    *guard = Some(session);
                }
            }
        } else {
            FastLikeSession::clear_file(path);
        }
    }

    fn persist_fast_like(&self, session: &FastLikeSession) {
        let path = self
            .fast_like_file
            .read()
            .ok()
            .and_then(|guard| guard.clone());
        if let Some(path) = path {
            let _ = session.save(&path);
        }
    }

    pub(crate) fn has_fast_like(&self) -> bool {
        self.fast_like.read().is_ok_and(|guard| guard.is_some())
    }

    pub(crate) fn set_fast_like(&self, mut session: FastLikeSession) {
        session.updated_at = crate::auth::now_unix();
        self.persist_fast_like(&session);
        if let Ok(mut guard) = self.fast_like.write() {
            *guard = Some(session);
        }
    }

    fn clear_fast_like(&self) {
        if let Ok(mut guard) = self.fast_like.write() {
            *guard = None;
        }
        let path = self
            .fast_like_file
            .read()
            .ok()
            .and_then(|guard| guard.clone());
        if let Some(path) = path {
            FastLikeSession::clear_file(&path);
        }
    }

    /// Replays a like/unlike with the browser's DataDome session/headers
    /// captured after a successful WebView2 request. Returns `Ok(true)` only
    /// when the direct request was accepted; `Ok(false)` asks for the WebView2
    /// fallback; `Err` reports an expired session without dropping the fast
    /// snapshot (the token update will make it usable again).
    pub(crate) async fn try_fast_like(&self, user: u64, track: u64, like: bool) -> Result<bool> {
        let Some(session) = self.fast_like.read().ok().and_then(|g| g.clone()) else {
            return Ok(false);
        };
        let Some(token) = self.token() else {
            return Ok(false);
        };
        if token.is_empty() || token.chars().any(char::is_control) {
            return Ok(false);
        }
        let mut headers = HeaderMap::new();
        for (name, value) in &session.headers {
            let Ok(name) = HeaderName::from_bytes(name.as_bytes()) else {
                continue;
            };
            let Ok(value) = HeaderValue::from_str(value) else {
                continue;
            };
            headers.insert(name, value);
        }
        let Ok(auth) = HeaderValue::from_str(&format!("OAuth {token}")) else {
            return Ok(false);
        };
        headers.insert("authorization", auth);
        let Ok(dd) = HeaderValue::from_str(&session.datadome_client_id) else {
            self.clear_fast_like();
            return Ok(false);
        };
        headers.insert("x-datadome-clientid", dd);
        let Ok(cookie) = HeaderValue::from_str(&session.cookies_header()) else {
            self.clear_fast_like();
            return Ok(false);
        };
        headers.insert("cookie", cookie);
        let url = session.url(user, track, &self.client_id());
        let method = if like {
            reqwest::Method::PUT
        } else {
            reqwest::Method::DELETE
        };
        let response = match self
            .http()
            .request(method, url)
            .headers(headers)
            .body(Vec::<u8>::new())
            .timeout(Duration::from_secs(15))
            .send()
            .await
        {
            Ok(response) => response,
            Err(_) => return Ok(false),
        };
        if response.status() == StatusCode::UNAUTHORIZED {
            return Err(anyhow!("Нужен вход в аккаунт SoundCloud."));
        }
        if !response.status().is_success() {
            if response.status() == StatusCode::FORBIDDEN {
                self.clear_fast_like();
            }
            return Ok(false);
        }
        let set_cookie = response
            .headers()
            .get_all("x-set-cookie")
            .iter()
            .chain(response.headers().get_all("set-cookie").iter())
            .filter_map(|value| value.to_str().ok())
            .find_map(datadome_from_set_cookie);
        if let Some(value) = set_cookie {
            let updated = if let Ok(mut guard) = self.fast_like.write()
                && let Some(current) = guard.as_mut()
            {
                current.update_datadome_cookie(&value);
                current.updated_at = crate::auth::now_unix();
                Some(current.clone())
            } else {
                None
            };
            if let Some(updated) = updated {
                self.persist_fast_like(&updated);
            }
        }
        Ok(true)
    }

    pub(crate) async fn shared_profile(&self) -> Result<Me> {
        // Freeze the token before awaiting so a concurrent logout cannot
        // put the next account's data into an older snapshot.
        let snapshot = self.session_snapshot();
        let profile = snapshot
            .identity
            .read()
            .map_err(|_| anyhow!("Profile unavailable"))?
            .profile
            .clone();
        profile.get_or_try_init(|| snapshot.me()).await.cloned()
    }
    pub(crate) async fn current_user_id(&self) -> Result<u64> {
        if let Some(id) = self
            .identity
            .read()
            .ok()
            .and_then(|g| g.profile.get().map(|me| me.id))
        {
            return Ok(id);
        }
        Ok(self.shared_profile().await?.id)
    }

    pub async fn search_tracks(
        &self,
        q: &str,
        limit: u32,
        next: Option<&str>,
    ) -> Result<Collection<Track>> {
        if let Some(next) = next {
            return self.get_json_url(next).await;
        }
        self.get_json(
            "/search/tracks",
            &[
                ("q", q.to_string()),
                ("limit", limit.to_string()),
                ("linked_partitioning", "1".into()),
                ("access", "playable".into()),
            ],
        )
        .await
    }

    pub async fn search_playlists(
        &self,
        q: &str,
        limit: u32,
        next: Option<&str>,
    ) -> Result<Collection<Playlist>> {
        if let Some(next) = next {
            return self.get_json_url(next).await;
        }
        self.get_json(
            "/search/playlists",
            &[
                ("q", q.to_string()),
                ("limit", limit.to_string()),
                ("linked_partitioning", "1".into()),
            ],
        )
        .await
    }

    pub async fn search_users(
        &self,
        q: &str,
        limit: u32,
        next: Option<&str>,
    ) -> Result<Collection<User>> {
        if let Some(next) = next {
            return self.get_json_url(next).await;
        }
        self.get_json(
            "/search/users",
            &[
                ("q", q.to_string()),
                ("limit", limit.to_string()),
                ("linked_partitioning", "1".into()),
            ],
        )
        .await
    }

    pub async fn verify_login(&self, session: &crate::auth::Session) -> Result<Me> {
        let me = match self.me().await {
            Err(e)
                if session.browser_client.is_some() && matches!(status_of(&e), Some(401 | 403)) =>
            {
                return Err(anyhow!(
                    "Профиль подтверждён через OAuth, но API плеера отказал в доступе ({}).",
                    status_of(&e).unwrap_or_default()
                ));
            }
            result => result?,
        };
        if me.id == 0 || session.user.as_ref().is_some_and(|user| user.id != me.id) {
            return Err(anyhow!("Не удалось подтвердить идентификатор профиля."));
        }
        Ok(me)
    }

    pub async fn me(&self) -> Result<Me> {
        self.get_json("/me", &[]).await
    }

    /// "Radio by track": SoundCloud's own related-tracks list, in order.
    pub async fn related_tracks(&self, id: u64, limit: u32) -> Result<Collection<Track>> {
        self.get_json(
            &format!("/tracks/{id}/related"),
            &[
                ("limit", limit.to_string()),
                ("linked_partitioning", "1".into()),
            ],
        )
        .await
    }

    pub async fn likes_tracks(&self, next: Option<&str>) -> Result<Collection<Track>> {
        let id = self.current_user_id().await?;
        let page: Collection<LikeItem> = if let Some(next) = next {
            self.get_json_url(next).await?
        } else {
            self.get_json(
                &format!("/users/{id}/likes"),
                &[("limit", "50".into()), ("linked_partitioning", "1".into())],
            )
            .await?
        };
        Ok(Collection {
            collection: page
                .collection
                .into_iter()
                .filter_map(|x| x.track)
                .collect(),
            next_href: page.next_href,
        })
    }

    pub async fn my_playlists(&self, next: Option<&str>) -> Result<Collection<Playlist>> {
        let id = self.current_user_id().await?;
        if let Some(next) = next {
            return self.get_json_url(next).await;
        }
        self.get_json(
            &format!("/users/{id}/playlists"),
            &[("limit", "50".into()), ("linked_partitioning", "1".into())],
        )
        .await
    }

    pub async fn my_tracks(&self, next: Option<&str>) -> Result<Collection<Track>> {
        let id = self.current_user_id().await?;
        if let Some(next) = next {
            return self.get_json_url(next).await;
        }
        self.get_json(
            &format!("/users/{id}/tracks"),
            &[("limit", "50".into()), ("linked_partitioning", "1".into())],
        )
        .await
    }

    pub async fn playlist_head(&self, id: u64) -> Result<Playlist> {
        let mut p: Playlist = self.get_json(&format!("/playlists/{id}"), &[]).await?;
        // Resolve only the leading missing entries needed to find a playable start.
        while let Some(i) = p
            .tracks
            .iter()
            .position(|t| t.is_playable() || t.is_placeholder())
        {
            if p.tracks[i].is_playable() {
                break;
            }
            let mut chunk: Vec<_> = p.tracks.drain(i..(i + 10).min(p.tracks.len())).collect();
            self.hydrate_tracks(&mut chunk).await?;
            p.tracks.splice(i..i, chunk);
        }
        Ok(p)
    }

    pub async fn playlist(&self, id: u64) -> Result<Playlist> {
        let mut playlist: Playlist = self.get_json(&format!("/playlists/{id}"), &[]).await?;
        self.hydrate_tracks(&mut playlist.tracks).await?;
        Ok(playlist)
    }

    /// SoundCloud returns large playlists with most entries reduced to bare ids
    /// (no title/media). Re-fetch those ids in batches to get full track data.
    pub(crate) async fn hydrate_tracks(&self, tracks: &mut Vec<Track>) -> Result<()> {
        use std::collections::HashMap;

        let missing: Vec<u64> = tracks
            .iter()
            .filter(|t| t.is_placeholder())
            .map(|t| t.id)
            .filter(|id| *id != 0)
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let mut found: HashMap<u64, Track> = HashMap::with_capacity(missing.len());
        for chunk in missing.chunks(50) {
            let ids = chunk
                .iter()
                .map(|id| id.to_string())
                .collect::<Vec<_>>()
                .join(",");
            for track in self
                .get_json::<Vec<Track>>("/tracks", &[("ids", ids)])
                .await?
            {
                found.insert(track.id, track);
            }
        }
        for track in tracks.iter_mut() {
            if track.is_placeholder() {
                if let Some(full) = found.remove(&track.id) {
                    *track = full;
                }
            }
        }
        tracks.retain(|t| !t.is_placeholder());
        Ok(())
    }

    pub async fn artist_links(&self, id: u64) -> Result<Vec<crate::model::ArtistLink>> {
        let path = format!("/users/soundcloud:users:{id}/web-profiles");
        Ok(crate::model::ArtistLink::parse(
            self.get_json(&path, &[]).await?,
        ))
    }

    pub async fn user(&self, id: u64) -> Result<User> {
        self.get_json(&format!("/users/{id}"), &[]).await
    }

    pub async fn artist_tracks(
        &self,
        id: u64,
        popular: bool,
        next: Option<&str>,
    ) -> Result<Collection<Track>> {
        if let Some(url) = next {
            return self.get_json_url(url).await;
        }
        if popular {
            self.get_json(
                &format!("/users/{id}/toptracks"),
                &[("limit", "50".into()), ("linked_partitioning", "1".into())],
            )
            .await
        } else {
            self.user_tracks_limit(id, 50).await
        }
    }
    pub async fn user_tracks_limit(&self, id: u64, limit: u32) -> Result<Collection<Track>> {
        self.get_json(
            &format!("/users/{id}/tracks"),
            &[
                ("limit", limit.to_string()),
                ("linked_partitioning", "1".into()),
            ],
        )
        .await
    }

    pub async fn user_playlists(&self, id: u64) -> Result<Collection<Playlist>> {
        self.user_playlist_page(id).await
    }

    pub async fn latest_album(&self, id: u64) -> Result<Option<Playlist>> {
        let page: Collection<crate::model::ReleaseAlbum> = self.user_playlist_page(id).await?;
        Ok(page
            .collection
            .into_iter()
            .filter_map(|a| a.into_album())
            .max_by_key(Playlist::release_timestamp))
    }

    async fn user_playlist_page<T: serde::de::DeserializeOwned + Default>(
        &self,
        id: u64,
    ) -> Result<Collection<T>> {
        self.get_json(
            &format!("/users/{id}/playlists"),
            &[("limit", "50".into()), ("linked_partitioning", "1".into())],
        )
        .await
    }

    pub async fn followings(&self) -> Result<Vec<User>> {
        let id = self.current_user_id().await?;
        let mut users = Vec::new();
        let mut next: Option<String> = None;
        let mut cursors = std::collections::HashSet::new();
        let mut seen = std::collections::HashSet::new();
        loop {
            let page: Collection<User> = if let Some(url) = next.take() {
                self.get_json_url(&url).await?
            } else {
                self.get_json(
                    &format!("/users/{id}/followings"),
                    &[("limit", "100".into()), ("linked_partitioning", "1".into())],
                )
                .await?
            };
            users.extend(
                page.collection
                    .into_iter()
                    .filter(|u| u.id != 0 && seen.insert(u.id)),
            );
            let Some(url) = page.next_href.filter(|url| !url.is_empty()) else {
                break;
            };
            if !cursors.insert(url.clone()) {
                return Err(anyhow!("Repeated followings cursor"));
            }
            next = Some(url);
        }
        Ok(users)
    }

    pub async fn track(&self, id: u64) -> Result<Track> {
        self.get_json(&format!("/tracks/{id}"), &[]).await
    }

    pub async fn confirm_like(&self, id: u64, want: bool) -> Result<()> {
        for attempt in 0..3 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(750)).await;
            }
            match tokio::time::timeout(Duration::from_secs(10), self.has_like(id)).await {
                Ok(Ok(actual)) if actual == want => return Ok(()),
                Ok(Err(e)) if status_of(&e) == Some(401) => return Err(e),
                _ => {}
            }
        }
        Err(anyhow!(
            "SoundCloud не подтвердил изменение. Обновите список лайков."
        ))
    }
    pub(crate) async fn has_like(&self, id: u64) -> Result<bool> {
        let mut page: serde_json::Value = self
            .get_json("/me/track_likes/ids", &[("limit", "1000".into())])
            .await?;
        for _ in 0..100 {
            let ids = page
                .as_array()
                .or_else(|| page["collection"].as_array())
                .context("Неверный список лайков")?;
            for item in ids {
                let track = liked_id(item).context("Неизвестный формат лайка")?;
                if track == id {
                    return Ok(true);
                }
            }
            if page["next_href"].is_null() {
                return Ok(false);
            }
            page = self
                .get_json_url(page["next_href"].as_str().context("Нет ссылки")?)
                .await?;
        }
        Err(anyhow!("Слишком много страниц лайков"))
    }

    pub async fn stream_source(&self, track: &Track) -> Result<StreamSource> {
        #[cfg(feature = "playback-bench")]
        if std::env::var_os("SC_BENCH_FORCE_WIDGET").is_some() {
            return Err(NoNativeStream.into());
        }
        let first = self.resolve_candidates(track).await;
        if !first.as_ref().is_err_and(|e| e.is::<NoNativeStream>()) {
            return first;
        }
        let metadata_client = self.client_id();
        let mut fresh = self.track_public(track.id).await?;
        anyhow::ensure!(
            fresh.id == track.id && fresh.is_playable(),
            "Трек недоступен"
        );
        let mut last = self.resolve_candidates(&fresh).await;
        if !last.as_ref().is_err_and(|e| e.is::<NoNativeStream>()) {
            return last;
        }
        // If the stored client id only exposes stale MP3 renditions, refresh it
        // from SoundCloud's hydration and fall back to the bundled web id.
        let target = crate::client_id::discover(&self.http())
            .await
            .unwrap_or_else(|_| crate::client_id::FALLBACK_CLIENT_ID.to_string());
        if let Ok(mut id) = self.client_id.write()
            && *id == metadata_client
        {
            *id = normalize_client_id(target);
        }
        if self.client_id() != metadata_client {
            fresh = self.track_public(track.id).await?;
            anyhow::ensure!(
                fresh.id == track.id && fresh.is_playable(),
                "Трек недоступен"
            );
            last = self.resolve_candidates(&fresh).await;
            if !last.as_ref().is_err_and(|e| e.is::<NoNativeStream>()) {
                return last;
            }
        }
        self.log_stream_failure(&fresh);
        last
    }

    fn log_stream_failure(&self, track: &Track) {
        if std::env::var("SC_STREAM_DIAGNOSTICS").as_deref() != Ok("1") {
            return;
        }
        let count = track.media.as_ref().map_or(0, |m| m.transcodings.len());
        let line = format!(
            "{} no_native_stream candidates={count}\n",
            crate::auth::now_unix()
        );
        let path = crate::paths::AppPaths::discover()
            .data
            .join("stream-error.log");
        Self::append_diagnostic(&path, &line);
    }

    fn append_diagnostic(path: &std::path::Path, line: &str) {
        use std::io::Write;
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let Ok(_guard) = LOCK.lock() else {
            return;
        };
        let reset = path
            .metadata()
            .is_ok_and(|m| m.len().saturating_add(line.len() as u64) > 512 * 1024);
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(!reset)
            .truncate(reset)
            .open(path)
        {
            let _ = file.write_all(line.as_bytes());
        }
    }
    async fn resolve_candidates(&self, track: &Track) -> Result<StreamSource> {
        let candidates = track.supported_transcodings();
        if candidates.is_empty() {
            return Err(NoNativeStream.into());
        }
        let mut last_err = None;
        for transcoding in candidates {
            if transcoding.format.protocol == "cbc-encrypted-hls" {
                continue;
            }
            match self
                .resolve_transcoding(transcoding, track.track_authorization.as_deref())
                .await
            {
                Ok(src) => return Ok(src),
                Err(e) if status_of(&e) == Some(404) => {}
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| NoNativeStream.into()))
    }

    async fn resolve_transcoding(
        &self,
        transcoding: &crate::model::Transcoding,
        track_authorization: Option<&str>,
    ) -> Result<StreamSource> {
        if transcoding.url.is_empty() {
            return Err(anyhow!("empty transcoding URL"));
        }
        let mut url = Url::parse(&transcoding.url).context("invalid transcoding URL")?;
        if url.scheme() != "https" || !is_trusted_host(url.host_str().unwrap_or_default()) {
            return Err(anyhow!("untrusted transcoding URL"));
        }
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("client_id", &self.client_id());
            if let Some(auth) = track_authorization {
                q.append_pair("track_authorization", auth);
            }
        }
        let resp = self
            .http()
            .get(url)
            .send()
            .await
            .context("resolve stream URL")?;
        if !resp.status().is_success() {
            return Err(self.api_error(resp).await.into());
        }
        let v: serde_json::Value = serde_json::from_slice(&bounded_body(resp, 1024 * 1024).await?)
            .context("stream response")?;
        let media_url = v
            .get("url")
            .and_then(|x| x.as_str())
            .or_else(|| v.get("hls_url").and_then(|x| x.as_str()))
            .ok_or_else(|| anyhow!("stream response has no url"))?;
        let parsed = Url::parse(media_url).context("invalid media URL")?;
        if parsed.scheme() != "https" || !is_trusted_host(parsed.host_str().unwrap_or_default()) {
            return Err(anyhow!("untrusted media URL"));
        }
        let kind = if transcoding.format.protocol == "progressive" {
            StreamKind::Progressive
        } else {
            StreamKind::Hls
        };
        let license_token = v
            .get("licenseAuthToken")
            .or_else(|| v.get("license_token"))
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        Ok(StreamSource {
            url: media_url.to_string(),
            kind,
            mime: transcoding.format.mime_type.clone(),
            protocol: transcoding.format.protocol.clone(),
            license_token,
        })
    }

    pub async fn fetch_bytes(&self, url: &str, max: usize) -> Result<Vec<u8>> {
        let parsed = Url::parse(url).context("invalid asset URL")?;
        if parsed.scheme() != "https" || !is_trusted_host(parsed.host_str().unwrap_or_default()) {
            return Err(anyhow!("untrusted asset URL"));
        }
        let resp = self.http().get(url).send().await.context("asset request")?;
        if !resp.status().is_success() {
            return Err(self.api_error(resp).await.into());
        }
        if !is_trusted_host(resp.url().host_str().unwrap_or_default()) {
            return Err(anyhow!("untrusted asset redirect"));
        }
        bounded_body(resp, max).await
    }

    pub(crate) fn url_with_client_id(&self, path: &str, query: &[(String, String)]) -> Result<Url> {
        let mut url = Url::parse(&format!("{API_BASE}{path}"))?;
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("client_id", &self.client_id());
            for (k, v) in query {
                q.append_pair(k, v);
            }
        }
        Ok(url)
    }

    pub(crate) async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T> {
        let owned: Vec<(String, String)> = query
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.clone()))
            .collect();
        let url = self.url_with_client_id(path, &owned)?;
        self.get_json_url(url.as_str()).await
    }

    pub(crate) async fn get_json_url<T: serde::de::DeserializeOwned>(
        &self,
        url: &str,
    ) -> Result<T> {
        self.read_json(url, true).await
    }

    async fn get_json_url_anonymous<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T> {
        self.read_json(url, false).await
    }

    async fn read_json<T: serde::de::DeserializeOwned>(
        &self,
        url: &str,
        authorized: bool,
    ) -> Result<T> {
        let mut route = self.route.subscribe();
        let initial = tokio::select! {
            result=self.get_json_once(url,authorized,Duration::from_secs(10))=>result,
            _=route.changed()=>return self.get_json_once(url,authorized,Duration::from_secs(20)).await,
        };
        match initial {
            Err(e) if retry_read(&e) => {
                if status_of(&e).is_none() {
                    self.recover_transport().await;
                    tokio::time::sleep(Duration::from_millis(200)).await;
                } else {
                    tokio::time::sleep(Duration::from_millis(650)).await;
                }
                self.get_json_once(url, authorized, Duration::from_secs(20))
                    .await
            }
            result => result,
        }
    }

    /// Public track metadata without the account OAuth header. SoundCloud
    /// serves legacy MP3-only transcodings when an OAuth token is attached,
    /// which hides the AAC CENC renditions and makes protected tracks appear
    /// unplayable.
    async fn track_public(&self, id: u64) -> Result<Track> {
        let url = self.url_with_client_id(&format!("/tracks/{id}"), &[])?;
        self.get_json_url_anonymous(url.as_str()).await
    }

    async fn get_json_once<T: serde::de::DeserializeOwned>(
        &self,
        url: &str,
        authorized: bool,
        timeout: Duration,
    ) -> Result<T> {
        let mut parsed = Url::parse(url).context("invalid API URL")?;
        if parsed.scheme() != "https" {
            return Err(anyhow!("insecure API URL"));
        }
        let host = parsed.host_str().unwrap_or_default();
        if !(host == "api-v2.soundcloud.com" || host == "api.soundcloud.com") {
            return Err(anyhow!("untrusted API host"));
        }
        update_page_client(&mut parsed, &self.client_id());
        let mut req = self.http().get(parsed).timeout(timeout);
        if authorized {
            if let Some(token) = self.token() {
                req = req.header("Authorization", format!("OAuth {token}"));
            }
        }
        let resp = req.send().await.context("API request")?;
        if !resp.status().is_success() {
            return Err(self.api_error(resp).await.into());
        }
        serde_json::from_slice(&bounded_body(resp, 16 * 1024 * 1024).await?)
            .context("decode API response")
    }

    pub(crate) async fn api_error(&self, resp: reqwest::Response) -> ApiError {
        let status = resp.status();
        let bytes = bounded_body(resp, 64 * 1024).await.unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        let short: String = text.chars().take(300).collect();
        ApiError {
            status: status.as_u16(),
            message: if short.is_empty() {
                status
                    .canonical_reason()
                    .unwrap_or("request failed")
                    .to_string()
            } else {
                short
            },
        }
    }
}

// A saved next_href can outlive the web id used for the previous page.
// Leave opaque cursors byte-for-byte unchanged on the common path.
fn update_page_client(url: &mut Url, current: &str) {
    let mut ids = url.query_pairs().filter(|(k, _)| k == "client_id");
    if ids.next().is_some_and(|(_, v)| v == current) && ids.next().is_none() {
        return;
    }
    let query = url
        .query()
        .unwrap_or_default()
        .split('&')
        .filter(|part| {
            !part.is_empty()
                && !url::form_urlencoded::parse(part.as_bytes()).any(|(k, _)| k == "client_id")
        })
        .collect::<Vec<_>>()
        .join("&");
    url.set_query(if query.is_empty() { None } else { Some(&query) });
    url.query_pairs_mut().append_pair("client_id", current);
}
#[test]
fn pagination_updates_only_client_id() {
    let mut url = Url::parse(
        "https://api-v2.soundcloud.com/tracks?client_id=old&cursor=a%2Bb%20c&client%5Fid=older",
    )
    .unwrap();
    update_page_client(&mut url, "fresh");
    update_page_client(&mut url, "fresh");
    assert_eq!(url.query(), Some("cursor=a%2Bb%20c&client_id=fresh"));
    url.set_query(None);
    update_page_client(&mut url, "first");
    assert_eq!(url.query(), Some("client_id=first"));
}

fn normalize_client_id(id: String) -> String {
    if id == crate::client_id::LEGACY_CLIENT_ID {
        crate::client_id::FALLBACK_CLIENT_ID.to_string()
    } else {
        id
    }
}

pub fn is_trusted_host(host: &str) -> bool {
    host == "sndcdn.com"
        || host.ends_with(".sndcdn.com")
        || host == "soundcloud.cloud"
        || host.ends_with(".soundcloud.cloud")
        || host == "soundcloud.com"
        || host.ends_with(".soundcloud.com")
        || host == "soundcloud.io"
        || host.ends_with(".soundcloud.io")
}

fn retry_read(error: &anyhow::Error) -> bool {
    matches!(status_of(error), Some(408 | 500 | 502..=504))
        || error.downcast_ref::<reqwest::Error>().is_some_and(|e| {
            e.is_timeout()
                || e.is_connect()
                || e.is_body()
                || (e.is_request() && !e.is_redirect() && !e.is_builder())
        })
}
#[derive(Debug)]
pub(crate) struct NoNativeStream;
impl std::fmt::Display for NoNativeStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Нет доступного аудиопотока для этого трека")
    }
}
impl std::error::Error for NoNativeStream {}
pub fn status_of(err: &anyhow::Error) -> Option<u16> {
    err.downcast_ref::<ApiError>().map(|e| e.status)
}

pub fn is_unauthorized(err: &anyhow::Error) -> bool {
    status_of(err) == Some(StatusCode::UNAUTHORIZED.as_u16())
}

#[cfg(test)]
pub(crate) fn like_target(user: u64, track: u64, like: bool) -> (reqwest::Method, String) {
    (
        if like {
            reqwest::Method::PUT
        } else {
            reqwest::Method::DELETE
        },
        format!("/users/{user}/track_likes/{track}"),
    )
}
#[test]
fn like_and_unlike_use_same_user_track_resource() {
    for (like, verb) in [(true, "PUT"), (false, "DELETE")] {
        let (method, path) = like_target(12, 345, like);
        assert_eq!(method.as_str(), verb);
        assert_eq!(path, "/users/12/track_likes/345");
    }
}

fn liked_id(item: &serde_json::Value) -> Option<u64> {
    item.as_u64().or_else(|| {
        item.as_str()?
            .trim_start_matches("soundcloud:tracks:")
            .parse()
            .ok()
    })
}
#[test]
fn liked_ids_support_both_api_formats() {
    for item in [
        serde_json::json!(42),
        serde_json::json!("42"),
        serde_json::json!("soundcloud:tracks:42"),
    ] {
        assert_eq!(liked_id(&item), Some(42));
    }
    assert_eq!(liked_id(&serde_json::json!("soundcloud:users:42")), None);
}

#[test]
fn fast_like_session_filters_headers_and_builds_url() {
    let headers = vec![
        ("Accept".to_string(), "application/json".to_string()),
        ("Authorization".to_string(), "OAuth secret".to_string()),
        ("Cookie".to_string(), "datadome=old".to_string()),
        ("User-Agent".to_string(), "Mozilla/5.0 test".to_string()),
        ("Origin".to_string(), "https://soundcloud.com".to_string()),
        ("x-datadome-clientid".to_string(), "dd-token".to_string()),
    ];
    let cookies = vec![
        ("datadome".to_string(), "cookie-value".to_string()),
        ("ja".to_string(), "1".to_string()),
    ];
    let mut session = FastLikeSession::capture(
        "https://api-v2.soundcloud.com/users/11/track_likes/22?client_id=webcid&app_version=123&app_locale=en",
        &headers,
        cookies,
    )
    .expect("valid capture");
    assert!(!session.headers.iter().any(|(k, _)| k == "Authorization"));
    assert!(!session.headers.iter().any(|(k, _)| k == "Cookie"));
    assert_eq!(
        session.url(11, 22, "fallback"),
        "https://api-v2.soundcloud.com/users/11/track_likes/22?client_id=webcid&app_version=123&app_locale=en"
    );
    session.update_datadome_cookie("fresh");
    assert!(session.cookies_header().contains("datadome=fresh"));
    assert!(!session.cookies_header().contains("datadome=cookie-value"));
    assert_eq!(session.datadome_client_id, "dd-token");
    assert!(
        FastLikeSession::capture(
            "https://api-v2.soundcloud.com/users/11/track_likes/22?client_id=x",
            &headers,
            vec![("ja".into(), "1".into())]
        )
        .is_none()
    );
}

#[test]
fn datadome_cookie_parsed_from_set_cookie() {
    assert_eq!(
        datadome_from_set_cookie("datadome=AbC_1~x.y; Max-Age=31536000; Path=/"),
        Some("AbC_1~x.y".into())
    );
    assert_eq!(datadome_from_set_cookie("other=1; Path=/"), None);
    assert_eq!(datadome_from_set_cookie("datadome=; Path=/"), None);
}

#[test]
fn fast_like_session_dpapi_roundtrip() {
    let headers = vec![
        ("Accept".to_string(), "application/json".to_string()),
        ("User-Agent".to_string(), "Mozilla/5.0 test".to_string()),
        ("x-datadome-clientid".to_string(), "dd-token".to_string()),
    ];
    let cookies = vec![("datadome".to_string(), "cookie-value".to_string())];
    let session = FastLikeSession::capture(
        "https://api-v2.soundcloud.com/users/11/track_likes/22?client_id=webcid",
        &headers,
        cookies,
    )
    .expect("valid capture");
    let path = std::env::temp_dir().join(format!(
        "sc_fast_like_test_{}_{}.bin",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    session.save(&path).expect("save encrypted session");
    let raw = std::fs::read(&path).expect("read encrypted session");
    assert!(raw.starts_with(b"SCFL"));
    assert!(!raw.windows(12).any(|w| w == b"cookie-value"));
    let loaded = FastLikeSession::load(&path).expect("load session");
    assert_eq!(loaded.datadome_client_id, "dd-token");
    assert_eq!(
        loaded.url(11, 22, "fallback"),
        session.url(11, 22, "fallback")
    );
    assert!(loaded.cookies_header().contains("datadome=cookie-value"));
    FastLikeSession::clear_file(&path);
    assert!(FastLikeSession::load(&path).is_none());
}

pub(crate) async fn bounded_body(mut response: reqwest::Response, max: usize) -> Result<Vec<u8>> {
    let len = response.content_length().unwrap_or_default();
    if len > max as u64 {
        return Err(anyhow!("response too large"));
    }
    let mut body = Vec::with_capacity((len as usize).min(256 * 1024));
    while let Some(chunk) = response.chunk().await? {
        if chunk.len() > max - body.len() {
            return Err(anyhow!("response too large"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
#[test]
fn response_limit_includes_chunked_bodies() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut peer, _) = listener.accept().unwrap();
            peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut req = [0; 1024];
            let _ = peer.read(&mut req).unwrap();
            peer.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n").unwrap();
        }
    });
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let client = reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(4))
                .build()
                .unwrap();
            for max in [4, 5] {
                let response = client.get(format!("http://{addr}/")).send().await.unwrap();
                let result = bounded_body(response, max).await;
                if max == 4 {
                    assert!(result.is_err())
                } else {
                    assert_eq!(result.unwrap(), b"abcde")
                }
            }
        });
    server.join().unwrap();
}

#[tokio::test]
async fn snapshots_share_profile_only_inside_one_login() {
    let api = ApiClient::new("test".into(), false, None).unwrap();
    api.set_token(Some("a".into()));
    let first = api.session_snapshot();
    let second = api.session_snapshot();
    let cache = first.identity.read().unwrap().profile.clone();
    cache
        .set(Me {
            id: 101,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(second.current_user_id().await.unwrap(), 101);
    assert_eq!(api.shared_profile().await.unwrap().id, 101);
    api.set_token(Some("b".into()));
    let next = api.identity.read().unwrap().profile.clone();
    assert!(next.get().is_none());
    next.set(Me {
        id: 202,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(first.shared_profile().await.unwrap().id, 101);
    assert_eq!(api.current_user_id().await.unwrap(), 202);
    api.set_token(None);
    assert!(api.identity.read().unwrap().profile.get().is_none());
    assert_eq!(first.token().as_deref(), Some("a"));
}

#[test]
fn legacy_api_client_id_is_upgraded() {
    assert_eq!(
        normalize_client_id(crate::client_id::LEGACY_CLIENT_ID.into()),
        crate::client_id::FALLBACK_CLIENT_ID
    );
    assert_eq!(normalize_client_id("webcid".into()), "webcid");
}

#[test]
fn transient_read_policy() {
    for n in [400, 401, 403, 404, 429, 500, 502, 503, 504] {
        let error: anyhow::Error = ApiError {
            status: n,
            message: String::new(),
        }
        .into();
        assert_eq!(retry_read(&error), n >= 500);
    }
}

#[test]
fn stream_diagnostic_restarts_at_size_limit() {
    let path = std::env::temp_dir().join(format!("sc-diag-{}.log", std::process::id()));
    std::fs::write(&path, vec![0; 512 * 1024 - 2]).unwrap();
    ApiClient::append_diagnostic(&path, "a\n");
    assert_eq!(path.metadata().unwrap().len(), 512 * 1024);
    ApiClient::append_diagnostic(&path, "b\n");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "b\n");
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn transport_reset_is_shared_and_keeps_session() {
    let api = ApiClient::new("web".into(), false, None).unwrap();
    api.set_token(Some("test".into()));
    let other = api.session_snapshot();
    tokio::join!(api.recover_transport(), other.recover_transport());
    let first = api.rebuilt.lock().await.unwrap();
    other.recover_transport().await;
    assert_eq!(api.rebuilt.lock().await.unwrap(), first);
    assert!(Arc::ptr_eq(&api.http, &other.http));
    assert_eq!(other.token().as_deref(), Some("test"));
    assert_eq!(api.client_id(), "web");
    assert!(api.proxy_url.is_none());
}

#[tokio::test]
async fn broken_connection_retries_once_on_same_local_proxy() {
    // Drop both CONNECTs without ever opening an upstream connection.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = format!("http://{}", listener.local_addr().unwrap());
    let mut api = ApiClient::new("test".into(), false, None).unwrap();
    api.proxy_url = Some(proxy.clone());
    *api.http.write().unwrap() = ApiClient::build_http(Some(&proxy)).unwrap();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let server = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tx.send(()).unwrap();
            drop(socket);
        }
    });
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        api.get_json_url_anonymous::<serde_json::Value>("https://api-v2.soundcloud.com/test"),
    )
    .await
    .unwrap();
    assert!(result.is_err());
    assert!(api.rebuilt.lock().await.is_some());
    server.abort();
    let _ = server.await;
    assert_eq!(rx.len(), 2);
}

#[tokio::test]
async fn route_change_interrupts_a_stalled_read() {
    use tokio::time::{Duration, timeout};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut api = ApiClient::new("test".into(), false, None).unwrap();
    api.proxy_url = Some(format!("http://{}", listener.local_addr().unwrap()));
    *api.http.write().unwrap() = ApiClient::build_http(api.proxy_url.as_deref()).unwrap();
    let other = api.clone();
    let task = tokio::spawn(async move {
        other
            .get_json_url_anonymous::<serde_json::Value>("https://api-v2.soundcloud.com/test")
            .await
    });
    let (_stalled, _) = timeout(Duration::from_secs(3), listener.accept())
        .await
        .unwrap()
        .unwrap();
    api.route_changed().await;
    let (fresh, _) = timeout(Duration::from_secs(3), listener.accept())
        .await
        .unwrap()
        .unwrap();
    drop(fresh);
    assert!(
        timeout(Duration::from_secs(3), task)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
}

#[tokio::test]
#[ignore = "reads public artist links only"]
async fn public_artist_links() {
    let api = ApiClient::new(crate::client_id::FALLBACK_CLIENT_ID.into(), false, None).unwrap();
    let links = api.artist_links(193).await.unwrap();
    assert!(!links.is_empty());
    assert!(links.iter().all(|l| !l.label.is_empty()));
}
