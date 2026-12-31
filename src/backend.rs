use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use crossbeam_channel::Sender;
use tokio::io::AsyncWriteExt;
use tokio::sync::Semaphore;

use crate::api::{ApiClient, ApiError, StreamKind, StreamSource};
use crate::auth::{self, Session};
use crate::client_id;
use crate::fmp4;
use crate::hls;
use crate::model::{
    Collection, LatestRelease, Me, Playlist, Track, User, UserLite, UserProfileData,
};
use crate::paths::AppPaths;
use crate::playready::ProtectedAudio;

#[derive(Clone)]
pub struct EventSink {
    epoch: u64,
    tx: Sender<(u64, AppEvent)>,
    ctx: egui::Context,
}

impl EventSink {
    pub fn send(&self, event: AppEvent) {
        let _ = self.tx.send((self.epoch, event));
        self.ctx.request_repaint();
    }
}

// Home uses the first entry immediately. Reuse a complete list without a second HTTP call.
fn complete_preview(p: &Playlist) -> bool {
    !p.tracks.is_empty()
        && p.tracks.len() <= 64
        && p.track_count == Some(p.tracks.len() as u64)
        && !p.tracks.iter().any(Track::is_placeholder)
}
#[test]
fn preview_requires_all_rows_and_has_a_budget() {
    let mut p = Playlist {
        tracks: vec![
            Track {
                title: "a".into(),
                ..Default::default()
            };
            64
        ],
        track_count: Some(64),
        ..Default::default()
    };
    assert!(complete_preview(&p));
    p.tracks[0] = Track::default();
    assert!(!complete_preview(&p));
    p.tracks[0] = p.tracks[1].clone();
    p.track_count = Some(65);
    assert!(!complete_preview(&p));
    p.tracks.push(p.tracks[0].clone());
    assert!(!complete_preview(&p));
}
// Library tiles only need metadata. Keep small, complete inline lists for instant previews.
fn compact_library_item(p: &mut Playlist) {
    if p.tracks.is_empty() {
        return;
    }
    if p.tracks.len() > 12
        || p.tracks.iter().any(Track::is_placeholder)
        || p.track_count.is_some_and(|n| n > p.tracks.len() as u64)
    {
        p.track_count.get_or_insert(p.tracks.len() as u64);
        if p.artwork_url.is_none() {
            p.artwork_url = p
                .tracks
                .iter()
                .find_map(Track::cover_url)
                .map(str::to_owned);
        }
        p.tracks = Vec::new();
    }
}

#[test]
fn library_rows_release_large_lists_and_keep_metadata() {
    let t = Track {
        title: "test".into(),
        artwork_url: Some("https://example.invalid/art".into()),
        ..Default::default()
    };
    let mut p = Playlist {
        tracks: vec![t.clone(); 13],
        ..Default::default()
    };
    compact_library_item(&mut p);
    assert_eq!(p.tracks.capacity(), 0);
    assert_eq!(p.track_count, Some(13));
    assert_eq!(p.cover_url(), t.cover_url());
    let mut p = Playlist {
        tracks: vec![t],
        ..Default::default()
    };
    compact_library_item(&mut p);
    assert_eq!(p.tracks.len(), 1);
    p.tracks.push(Track::default());
    compact_library_item(&mut p);
    assert!(p.tracks.is_empty());
}

pub enum AppEvent {
    RouteChanged,
    ArtistTracks {
        seq: u64,
        append: bool,
        result: Result<Collection<Track>, String>,
    },
    ProfileChange(u64, bool, Result<User, String>),
    PlaylistDeleted(u64, Result<(), String>),
    PlaylistSaved(Result<(u64, Option<String>), String>),
    Popular {
        seq: u64,
        result: Result<Collection<Track>, String>,
    },
    SearchTracks {
        seq: u64,
        append: bool,
        result: Result<Collection<Track>, String>,
    },
    SearchPlaylists {
        seq: u64,
        append: bool,
        result: Result<Collection<Playlist>, String>,
    },
    SearchUsers {
        seq: u64,
        append: bool,
        result: Result<Collection<User>, String>,
    },
    Me(Result<Me, String>),
    Likes {
        append: bool,
        result: Result<Collection<Track>, String>,
    },
    Playlists {
        append: bool,
        result: Result<Collection<Playlist>, String>,
    },
    MyTracks {
        append: bool,
        result: Result<Collection<Track>, String>,
    },
    ArtistLinks(u64, Vec<crate::model::ArtistLink>),
    UserProfile {
        user_id: u64,
        result: Result<UserProfileData, String>,
    },
    Followings(Result<Vec<User>, String>),
    ReleaseLimited,
    SubscriptionReleases(Vec<(u64, Option<LatestRelease>, bool)>),
    TrackPage(u64, Result<Track, String>),
    Radio {
        seq: u64,
        seed: Track,
        result: Result<Collection<Track>, String>,
    },
    Recommendations {
        seed_id: u64,
        personal: bool,
        seq: u64,
        result: Result<Collection<Track>, String>,
    },
    DislikeRelated {
        id: u64,
        ids: Option<Vec<u64>>,
    },
    Playlist(u64, bool, Result<Playlist, String>),
    TailFailed(u64),
    QueueTail(u64, Vec<Track>, bool),
    TrackReady {
        seq: u64,
        id: u64,
        path: PathBuf,
        duration_ms: u64,
        protected: Option<ProtectedAudio>,
    },
    DrmPreparing {
        id: u64,
        seq: u64,
    },
    TrackDownloading {
        id: u64,
    },
    TrackError {
        seq: u64,
        id: u64,
        message: String,
    },
    DownloadProgress {
        id: u64,
        received: u64,
        total: Option<u64>,
    },
    ImageReady {
        url: String,
        image: egui::ColorImage,
    },
    ImageFailed {
        url: String,
    },
    CoverArt {
        url: String,
        bytes: Vec<u8>,
    },
    LoginFinished {
        session: Session,
        me: Option<Me>,
    },
    LoginFailed(String),
    Refreshed(Result<Session, String>),
    RefreshUnavailable(String),
    LikeReady {
        user: u64,
        id: u64,
        like: bool,
        actual_liked: Option<bool>,
    },
    Liked {
        id: u64,
        like: bool,
        result: Result<(), String>,
    },
    ClientIdDiscovered(String),
    Toast(String),
    CacheSize(u64),
    NetCheck(crate::netcheck::NetReport),
}

pub struct Backend {
    search_tasks: [Option<tokio::task::AbortHandle>; 3],
    tail_task: Option<tokio::task::AbortHandle>,
    playlist_task: Option<tokio::task::AbortHandle>,
    release_tasks: Vec<tokio::task::AbortHandle>,
    rt: tokio::runtime::Runtime,
    api: ApiClient,
    browser_task: Option<tokio::task::AbortHandle>,
    sink: EventSink,
    paths: AppPaths,
    download_sem: Arc<Semaphore>,
    image_sem: Arc<Semaphore>,
    download_task: Option<(String, tokio::task::AbortHandle)>,
    download_seq: u64,
}

impl Backend {
    pub(crate) fn update_runtime(&self) -> tokio::runtime::Handle {
        self.rt.handle().clone()
    }
    pub fn invalidate_session(&mut self) {
        if let Some(task) = self.browser_task.take() {
            task.abort();
        }
        self.cancel_tail();
        self.cancel_playlist();
        for task in self.release_tasks.drain(..) {
            task.abort();
        }
        self.sink.epoch += 1;
    }
    pub fn epoch(&self) -> u64 {
        self.sink.epoch
    }
    pub fn net_check(&self, bypass: bool, warp_requested: bool) {
        let api = self.api.clone();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            let report = crate::netcheck::check(&api, bypass, warp_requested).await;
            let _ = tx.send(AppEvent::NetCheck(report));
        });
    }
    pub fn cache_size(&self, clear: bool) {
        let dir = self.paths.audio.clone();
        let tx = self.sink.clone();
        self.rt.spawn_blocking(move || {
            if clear {
                crate::paths::trim_audio_cache(&dir, 0);
            }
            let size = crate::paths::dir_size(&dir);
            tx.send(AppEvent::CacheSize(size));
            if clear {
                tx.send(AppEvent::Toast(
                    if size == 0 {
                        "Аудиокэш очищен"
                    } else {
                        "Часть файлов осталась в кэше"
                    }
                    .into(),
                ));
            }
        });
    }
    pub fn new(
        api: ApiClient,
        tx: Sender<(u64, AppEvent)>,
        ctx: egui::Context,
        paths: AppPaths,
    ) -> Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_keep_alive(Duration::from_secs(3))
            .thread_name("sc-net")
            .enable_all()
            .build()
            .context("start network runtime")?;
        let events = EventSink { tx, ctx, epoch: 0 };
        let sink = events.clone();
        rt.spawn(crate::routes::monitor(api.clone(), move || {
            sink.send(AppEvent::RouteChanged);
        }));
        Ok(Self {
            rt,
            api,
            playlist_task: None,
            tail_task: None,
            release_tasks: Vec::new(),
            search_tasks: Default::default(),
            browser_task: None,
            sink: events,
            paths,
            download_sem: Arc::new(Semaphore::new(1)),
            image_sem: Arc::new(Semaphore::new(3)),
            download_task: None,
            download_seq: 0,
        })
    }

    pub fn popular(&self, seq: u64) {
        let api = self.api.clone();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            let result = api
                .search_tracks("trending music", 30, None)
                .await
                .map_err(|e| human_error(&e));
            tx.send(AppEvent::Popular { seq, result });
        });
    }
    pub fn cancel_search(&mut self) {
        for task in self.search_tasks.iter_mut().filter_map(Option::take) {
            task.abort();
        }
    }
    pub fn search_tracks(&mut self, seq: u64, q: String, append: bool, next: Option<String>) {
        let api = self.api.clone();
        let tx = self.sink.clone();
        if let Some(prev) = self.search_tasks[0].take() {
            prev.abort();
        }
        let task = self.rt.spawn(async move {
            let next_ref = next.as_deref();
            let result = api
                .search_tracks(&q, 16, next_ref)
                .await
                .map_err(|e| human_error(&e));
            tx.send(AppEvent::SearchTracks {
                seq,
                append,
                result,
            });
        });
        self.search_tasks[0] = Some(task.abort_handle());
    }

    pub fn search_playlists(&mut self, seq: u64, q: String, append: bool, next: Option<String>) {
        let api = self.api.clone();
        let tx = self.sink.clone();
        if let Some(prev) = self.search_tasks[1].take() {
            prev.abort();
        }
        let task = self.rt.spawn(async move {
            let next_ref = next.as_deref();
            let result = api
                .search_playlists(&q, 8, next_ref)
                .await
                .map(|mut page| {
                    for (i, p) in page.collection.iter_mut().enumerate() {
                        if !append && i == 0 && complete_preview(p) {
                            continue;
                        }
                        compact_library_item(p);
                    }
                    page
                })
                .map_err(|e| human_error(&e));
            tx.send(AppEvent::SearchPlaylists {
                seq,
                append,
                result,
            });
        });
        self.search_tasks[1] = Some(task.abort_handle());
    }

    pub fn search_users(&mut self, seq: u64, q: String, append: bool, next: Option<String>) {
        let api = self.api.clone();
        let tx = self.sink.clone();
        if let Some(prev) = self.search_tasks[2].take() {
            prev.abort();
        }
        let task = self.rt.spawn(async move {
            let next_ref = next.as_deref();
            let result = api
                .search_users(&q, 10, next_ref)
                .await
                .map_err(|e| human_error(&e));
            tx.send(AppEvent::SearchUsers {
                seq,
                append,
                result,
            });
        });
        self.search_tasks[2] = Some(task.abort_handle());
    }

    pub fn me(&self, refresh: bool) {
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            let result = if refresh {
                api.me().await
            } else {
                api.shared_profile().await
            }
            .map_err(|e| human_error(&e));
            tx.send(AppEvent::Me(result));
        });
    }

    pub fn likes(&self, append: bool, next: Option<String>) {
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            let result = api
                .likes_tracks(next.as_deref())
                .await
                .map_err(|e| human_error(&e));
            tx.send(AppEvent::Likes { append, result });
        });
    }

    pub fn profile(&self, id: u64, change: Option<crate::profile::Edit>) {
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            let save = change.is_some();
            let result = match change {
                Some(edit) => api.save_profile(id, edit).await,
                None => api.own_profile(id).await,
            };
            tx.send(AppEvent::ProfileChange(
                id,
                save,
                result.map_err(|e| human_error(&e)),
            ));
        });
    }
    pub fn delete_playlist(&self, id: u64, title: String) {
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            let result = api
                .delete_playlist(id, &title)
                .await
                .map_err(|e| human_error(&e));
            tx.send(AppEvent::PlaylistDeleted(id, result));
        });
    }
    pub fn save_playlist(&self, op: crate::playlist::Change, cover: Option<std::path::PathBuf>) {
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            let save: Result<_> = async {
                let jpeg = if let Some(path) = cover {
                    Some(
                        tokio::task::spawn_blocking(move || crate::playlist::cover_bytes(&path))
                            .await??,
                    )
                } else {
                    None
                };
                let id = api.write_playlist(op).await?;
                let failed = if let Some(jpeg) = jpeg {
                    api.set_playlist_art(id, &jpeg)
                        .await
                        .err()
                        .map(|e| human_error(&e))
                } else {
                    None
                };
                Ok((id, failed))
            }
            .await;
            tx.send(AppEvent::PlaylistSaved(save.map_err(|e| human_error(&e))));
        });
    }
    pub fn my_playlists(&self, append: bool, next: Option<String>) {
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            let mut result = api
                .my_playlists(next.as_deref())
                .await
                .map_err(|e| human_error(&e));
            if let Ok(page) = &mut result {
                page.collection.iter_mut().for_each(compact_library_item);
            }
            tx.send(AppEvent::Playlists { append, result });
        });
    }

    pub fn my_tracks(&self, append: bool, next: Option<String>) {
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            let result = api
                .my_tracks(next.as_deref())
                .await
                .map_err(|e| human_error(&e));
            tx.send(AppEvent::MyTracks { append, result });
        });
    }

    pub fn cancel_playlist(&mut self) {
        if let Some(task) = self.playlist_task.take() {
            task.abort();
        }
    }
    pub fn cancel_tail(&mut self) {
        if let Some(task) = self.tail_task.take() {
            task.abort();
        }
    }

    pub fn queue_tail(&mut self, seq: u64, tracks: Vec<Track>) {
        self.cancel_tail();
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();
        let task = self.rt.spawn(async move {
            let mut remaining = tracks.into_iter();
            while !remaining.as_slice().is_empty() {
                let mut chunk: Vec<_> = remaining.by_ref().take(50).collect();
                if api.hydrate_tracks(&mut chunk).await.is_err() {
                    tx.send(AppEvent::TailFailed(seq));
                    break;
                }
                chunk.retain(Track::is_playable);
                // An unavailable final batch still terminates a pending Next.
                let done = remaining.as_slice().is_empty();
                if done || !chunk.is_empty() {
                    tx.send(AppEvent::QueueTail(seq, chunk, done));
                }
            }
        });
        self.tail_task = Some(task.abort_handle());
    }

    pub fn playlist(&mut self, id: u64) {
        self.request_playlist(id, false);
    }
    pub fn playlist_for_play(&mut self, id: u64) {
        self.request_playlist(id, true);
    }
    fn request_playlist(&mut self, id: u64, for_play: bool) {
        self.cancel_playlist();
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();
        let task = self.rt.spawn(async move {
            let result = if for_play {
                api.playlist_head(id).await
            } else {
                api.playlist(id).await
            }
            .map_err(|e| human_error(&e));
            tx.send(AppEvent::Playlist(id, for_play, result));
        });
        self.playlist_task = Some(task.abort_handle());
    }

    pub fn track_page(&self, id: u64) {
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            let result = api.track(id).await.map_err(|e| human_error(&e));
            tx.send(AppEvent::TrackPage(id, result));
        });
    }

    pub fn artist_tracks(&self, id: u64, popular: bool, seq: u64, next: Option<String>) {
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            let result = api
                .artist_tracks(id, popular, next.as_deref())
                .await
                .map_err(|e| human_error(&e));
            tx.send(AppEvent::ArtistTracks {
                seq,
                append: next.is_some(),
                result,
            });
        });
    }
    pub fn user_profile(&self, user: User) {
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();
        let user_id = user.id;
        // Links are optional. Never delay the profile on a missing or slow response.
        let links_api = api.clone();
        let links_tx = tx.clone();
        self.rt.spawn(async move {
            if let Ok(links) = links_api.artist_links(user_id).await {
                links_tx.send(AppEvent::ArtistLinks(user_id, links));
            }
        });
        self.rt.spawn(async move {
            let result: Result<UserProfileData> = async {
                let fresh = api.user(user_id).await.unwrap_or(user);
                let (latest, top) = tokio::join!(
                    api.user_tracks_limit(fresh.id, 50),
                    api.artist_tracks(fresh.id, true, None)
                );
                let mut latest = latest.context("load artist tracks")?.collection;
                latest.sort_by_key(|t| std::cmp::Reverse(t.release_timestamp()));
                let popular = if let Ok(page) = top
                    && !page.collection.is_empty()
                {
                    page.collection.into_iter().take(6).collect()
                } else {
                    let mut order: Vec<_> = latest.iter().collect();
                    order.sort_by_key(|t| std::cmp::Reverse(t.playback_count.unwrap_or(0)));
                    order.into_iter().take(6).cloned().collect()
                };
                let all_playlists = api
                    .user_playlists(fresh.id)
                    .await
                    .map(|c| c.collection)
                    .unwrap_or_default();
                let mut albums: Vec<Playlist> = all_playlists
                    .iter()
                    .filter(|p| {
                        matches!(p.is_album, Some(true)) && !matches!(p.track_count, Some(0))
                    })
                    .cloned()
                    .collect();
                albums.sort_by_key(|p| std::cmp::Reverse(p.release_timestamp()));
                albums.truncate(12);
                for album in albums.iter_mut() {
                    let missing = album.track_count.unwrap_or(0) > album.tracks.len() as u64;
                    let placeholders = album.tracks.iter().any(|t| t.is_placeholder());
                    if album.tracks.is_empty() || missing || placeholders {
                        if let Ok(full) = api.playlist(album.id).await {
                            *album = full;
                        }
                    }
                }
                Ok(UserProfileData {
                    user: fresh,
                    latest: latest.into_iter().take(50).collect(),
                    popular,
                    albums,
                })
            }
            .await;
            tx.send(AppEvent::UserProfile {
                user_id,
                result: result.map_err(|e| human_error(&e)),
            });
        });
    }

    pub fn followings(&self) {
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            let result = api.followings().await.map_err(|e| human_error(&e));
            tx.send(AppEvent::Followings(result));
        });
    }

    pub fn subscription_releases(&mut self, ids: Vec<u64>) {
        self.release_tasks.retain(|t| !t.is_finished());
        for id in ids {
            let api = self.api.session_snapshot();
            let tx = self.sink.clone();
            let task = self.rt.spawn(async move {
                let started = Instant::now();
                let (tracks, albums) =
                    tokio::join!(api.user_tracks_limit(id, 1), api.latest_album(id));
                let complete = tracks.is_ok() && albums.is_ok();
                if [tracks.as_ref().err(), albums.as_ref().err()]
                    .into_iter()
                    .flatten()
                    .any(|e| crate::api::status_of(e) == Some(429))
                {
                    tx.send(AppEvent::ReleaseLimited);
                }
                let track = tracks.ok().and_then(|t| t.collection.into_iter().next());
                let album = albums.ok().flatten();
                let delay = if complete { 250 } else { 1500 };
                tokio::time::sleep(Duration::from_millis(delay).saturating_sub(started.elapsed()))
                    .await;
                tx.send(AppEvent::SubscriptionReleases(vec![(
                    id,
                    choose_latest_release(track, album),
                    complete,
                )]));
            });
            self.release_tasks.push(task.abort_handle());
        }
    }

    pub fn radio(&self, seed: Track, seq: u64) {
        let api = self.api.clone();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            let result = api
                .related_tracks(seed.id, 40)
                .await
                .map_err(|e| human_error(&e));
            tx.send(AppEvent::Radio { seq, seed, result });
        });
    }

    pub fn recommendations(&self, seeds: Vec<u64>, personal: bool, seq: u64) {
        let Some(&seed_id) = seeds.first() else {
            return;
        };
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            let mut jobs = tokio::task::JoinSet::new();
            for (i, &seed) in seeds.iter().enumerate() {
                let api = api.clone();
                let limit = if seeds.len() == 1 { 20 } else { 12 };
                jobs.spawn(async move { (i, api.related_tracks(seed, limit).await) });
            }
            let mut lists: [Vec<Track>; 3] = Default::default();
            let mut err = None;
            let mut success = false;
            while let Some(done) = jobs.join_next().await {
                if let Ok((i, result)) = done {
                    match result {
                        Ok(p) => {
                            lists[i] = p.collection;
                            success = true;
                        }
                        Err(e) => err = Some(human_error(&e)),
                    }
                }
            }
            let mut seen: HashSet<_> = seeds.into_iter().collect();
            let collection = lists
                .into_iter()
                .flatten()
                .filter(|t| t.id != 0 && t.is_playable() && seen.insert(t.id))
                .collect();
            let result = if success {
                Ok(Collection {
                    collection,
                    next_href: None,
                })
            } else {
                Err(err.unwrap_or_else(|| "Не удалось получить рекомендации".into()))
            };
            tx.send(AppEvent::Recommendations {
                seed_id,
                personal,
                seq,
                result,
            });
        });
    }

    pub fn like(&self, id: u64, like: bool) {
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            match api.current_user_id().await {
                Ok(user) => match api.try_fast_like(user, id, like).await {
                    Ok(true) => {
                        let result = api
                            .confirm_like(id, like)
                            .await
                            .map_err(|e| human_error(&e));
                        tx.send(AppEvent::Liked { id, like, result })
                    }
                    Ok(false) => {
                        match tokio::time::timeout(
                            std::time::Duration::from_secs(12),
                            api.has_like(id),
                        )
                        .await
                        {
                            Ok(Ok(actual)) if actual == like => tx.send(AppEvent::Liked {
                                id,
                                like,
                                result: Ok(()),
                            }),
                            Ok(Ok(actual)) => tx.send(AppEvent::LikeReady {
                                user,
                                id,
                                like,
                                actual_liked: Some(actual),
                            }),
                            Ok(Err(e)) if crate::api::is_unauthorized(&e) => {
                                tx.send(AppEvent::Liked {
                                    id,
                                    like,
                                    result: Err(human_error(&e)),
                                })
                            }
                            _ => tx.send(AppEvent::LikeReady {
                                user,
                                id,
                                like,
                                actual_liked: None,
                            }),
                        }
                    }
                    Err(e) => tx.send(AppEvent::Liked {
                        id,
                        like,
                        result: Err(human_error(&e)),
                    }),
                },
                Err(e) => tx.send(AppEvent::Liked {
                    id,
                    like,
                    result: Err(human_error(&e)),
                }),
            }
        });
    }
    pub fn finish_like(&self, id: u64, like: bool, result: Result<()>) {
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            let result = match result {
                Ok(()) => api.confirm_like(id, like).await,
                Err(e) => Err(e),
            };
            tx.send(AppEvent::Liked {
                id,
                like,
                result: result.map_err(|e| human_error(&e)),
            });
        });
    }

    /// Fetch related tracks for a disliked seed to build a negative similarity
    /// signal for radio and recommendations.
    pub fn dislike_related(&self, id: u64) {
        let api = self.api.clone();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            let ids = match api.related_tracks(id, 40).await {
                Ok(page) => Some(page.collection.into_iter().map(|t| t.id).collect()),
                Err(_) => None,
            };
            tx.send(AppEvent::DislikeRelated { id, ids });
        });
    }

    pub fn discover_client_id(&self) {
        let api = self.api.clone();
        let tx = self.sink.clone();
        self.rt.spawn(async move {
            match client_id::discover(&api.http()).await {
                Ok(id) => {
                    tx.send(AppEvent::ClientIdDiscovered(id));
                }
                Err(_) => {}
            }
        });
    }

    pub fn trim_cache(&self, max_mb: u64) {
        let dir = self.paths.audio.clone();
        self.rt.spawn_blocking(move || {
            crate::paths::trim_audio_cache(&dir, max_mb.saturating_mul(1024 * 1024));
        });
    }

    pub fn image(&self, url: String) {
        let api = self.api.clone();
        let tx = self.sink.clone();
        let sem = self.image_sem.clone();
        self.rt.spawn(async move {
            let _permit = sem.acquire().await.ok();
            match load_image(&api, &url).await {
                Ok(image) => {
                    tx.send(AppEvent::ImageReady { url, image });
                }
                Err(_) => {
                    tx.send(AppEvent::ImageFailed { url });
                }
            }
        });
    }

    pub fn cover_art(&self, url: String) {
        let api = self.api.clone();
        let tx = self.sink.clone();
        let sem = self.image_sem.clone();
        self.rt.spawn(async move {
            let _permit = sem.acquire().await.ok();
            if let Ok(bytes) = fetch_image_bytes(&api, &url).await {
                tx.send(AppEvent::CoverArt { url, bytes });
            }
        });
    }

    pub fn download_seq(&self) -> u64 {
        self.download_seq
    }

    pub fn cancel_download(&mut self) {
        self.download_seq = self.download_seq.wrapping_add(1);
        if let Some((_, task)) = self.download_task.take() {
            task.abort();
        }
    }

    pub fn download(&mut self, track: Track) {
        let id = track.id;
        let key = track.cache_key();
        if self
            .download_task
            .as_ref()
            .is_some_and(|(active, task)| active == &key && !task.is_finished())
        {
            return;
        }
        self.cancel_download();
        let seq = self.download_seq;
        let api = self.api.clone();
        let tx = self.sink.clone();
        let paths = self.paths.clone();
        let sem = self.download_sem.clone();
        let task = self.rt.spawn(async move {
            let base = paths.audio.join(track.cache_key());
            let mp4_dest = base.with_extension("mp4");
            let protected_hint = track
                .supported_transcodings()
                .first()
                .is_some_and(|t| t.format.protocol == "ctr-encrypted-hls");
            let mp4_cached = mp4_dest.is_file() && file_len(&mp4_dest) > 1024;
            let mp3_cached = base.is_file() && file_len(&base) > 1024;
            let mp3_encrypted = mp3_cached && fmp4::playready_pssh_file(&base).is_some();
            let store_path = paths.data.join("playready");
            let result = if mp3_cached && !mp3_encrypted && !protected_hint && !mp4_cached {
                // A cached clear play/repeat must not wait on a stalled prefetch.
                Ok((base, None))
            } else {
                let _permit = sem.acquire().await.ok();
                tx.send(AppEvent::TrackDownloading { id });
                let first = download_track(&api, &track, &paths.audio, &tx, &store_path, seq).await;
                // Retry a transient transport failure once. Never replay
                // account operations, HTTP denials, local I/O or size errors.
                if first.as_ref().is_err_and(transient_audio_error) {
                    api.recover_transport().await;
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    tx.send(AppEvent::TrackDownloading { id });
                    download_track(&api, &track, &paths.audio, &tx, &store_path, seq).await
                } else {
                    first
                }
            };
            match result {
                Ok((path, protected)) => {
                    tx.send(AppEvent::TrackReady {
                        seq,
                        duration_ms: track.duration_ms(),
                        id,
                        path,
                        protected,
                    });
                }
                Err(e) => {
                    tx.send(AppEvent::TrackError {
                        seq,
                        id,
                        message: human_error(&e),
                    });
                }
            }
        });
        self.download_task = Some((key, task.abort_handle()));
    }

    pub fn browser_login(&mut self, browser: crate::shell::Browser) {
        self.invalidate_session();
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();
        let task = self.rt.spawn(async move {
            match crate::browser_login::login(&api.http(), browser).await {
                Ok(session) => finish_login(&api, &tx, session).await,
                Err(e) => tx.send(AppEvent::LoginFailed(human_error(&e))),
            }
        });
        self.browser_task = Some(task.abort_handle());
    }

    pub fn login(&mut self, client_id: String) {
        self.invalidate_session();
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();

        let out_file = self.paths.login_result_file();
        self.rt.spawn(async move {
            let attempt = match auth::begin_login(&client_id) {
                Ok(a) => a,
                Err(e) => {
                    tx.send(AppEvent::LoginFailed(human_error(&e)));
                    return;
                }
            };
            let url = attempt.auth_url.clone();
            let wait_file = out_file;
            let proxy = api.webview_proxy_arg();
            let waited = tokio::task::spawn_blocking(move || {
                auth::run_login_helper(&url, &wait_file, proxy)
            })
            .await;
            let result = match waited {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => {
                    tx.send(AppEvent::LoginFailed(human_error(&e)));
                    return;
                }
                Err(e) => {
                    tx.send(AppEvent::LoginFailed(format!("окно входа: {e}")));
                    return;
                }
            };
            if result.state.as_deref() != Some(attempt.state.as_str()) {
                tx.send(AppEvent::LoginFailed(
                    "проверка state не пройдена, вход отменён".into(),
                ));
                return;
            }
            let Some(code) = result.code else {
                tx.send(AppEvent::LoginFailed("пустой код авторизации".into()));
                return;
            };
            let session = match auth::exchange_code(&api.http(), &client_id, &attempt, &code).await
            {
                Ok(s) => s,
                Err(e) => {
                    tx.send(AppEvent::LoginFailed(human_error(&e)));
                    return;
                }
            };
            finish_login(&api, &tx, session).await;
        });
    }

    pub fn paste_token(&mut self, token: String) {
        self.invalidate_session();
        let api = self.api.session_snapshot();
        let tx = self.sink.clone();

        self.rt.spawn(async move {
            let mut session = match auth::session_from_input(&token, None) {
                Ok(s) => s,
                Err(e) => {
                    tx.send(AppEvent::LoginFailed(human_error(&e)));
                    return;
                }
            };
            api.set_token(Some(session.access_token.clone()));
            let me = match api.me().await {
                Ok(m) => m,
                Err(e) => {
                    api.set_token(None);
                    tx.send(AppEvent::LoginFailed(human_error(&e)));
                    return;
                }
            };
            session.user = Some(UserLite::from(&me.to_user()));

            tx.send(AppEvent::LoginFinished {
                session,
                me: Some(me),
            });
        });
    }

    pub fn refresh(&self, session: Session) {
        let api = self.api.clone();
        let tx = self.sink.clone();

        self.rt.spawn(async move {
            match auth::refresh_session(&api.http(), &session).await {
                Ok(mut new_session) => {
                    if new_session.user.is_none() {
                        new_session.user = session.user.clone();
                    }

                    tx.send(AppEvent::Refreshed(Ok(new_session)));
                }
                Err(e) => {
                    tx.send(refresh_failure(&e));
                }
            }
        });
    }
}

async fn fetch_image_bytes(api: &ApiClient, url: &str) -> Result<Vec<u8>> {
    let mut last = match api.fetch_bytes(url, 8 * 1024 * 1024).await {
        Ok(bytes) => return Ok(bytes),
        Err(e) => e,
    };
    if let Some(mut mirror) = mirror_source(url) {
        for host in ["i2.sndcdn.com", "i3.sndcdn.com", "i4.sndcdn.com"] {
            if mirror.set_host(Some(host)).is_err() {
                break;
            }
            match api.fetch_bytes(mirror.as_str(), 8 * 1024 * 1024).await {
                Ok(bytes) => return Ok(bytes),
                Err(e) => last = e,
            }
        }
    }
    Err(last)
}

async fn load_image(api: &ApiClient, url: &str) -> Result<egui::ColorImage> {
    let bytes = fetch_image_bytes(api, url).await?;
    tokio::task::spawn_blocking(move || decode_image(bytes))
        .await
        .context("image worker")?
}

/// SoundCloud serves the same artwork paths on i1..i4. When i1 is blocked by
/// DPI (typical in RU), the identical image is available from i2/i3/i4.
fn mirror_source(url: &str) -> Option<url::Url> {
    url::Url::parse(url)
        .ok()
        .filter(|u| u.host_str() == Some("i1.sndcdn.com"))
}
#[test]
fn mirror_only_for_primary_artwork() {
    assert!(mirror_source("https://i1.sndcdn.com/art.jpg").is_some());
    assert!(mirror_source("https://i1.sndcdn.com.example/art.jpg").is_none());
}

fn decode_image(bytes: Vec<u8>) -> Result<egui::ColorImage> {
    decode_sized(bytes, 160)
}
pub(crate) async fn player_art(api: &ApiClient, url: &str) -> Result<egui::ColorImage> {
    let bytes = fetch_image_bytes(api, url).await?;
    tokio::task::spawn_blocking(move || decode_sized(bytes, 500)).await?
}
fn decode_sized(bytes: Vec<u8>, limit: u32) -> Result<egui::ColorImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(24 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().context("decode image")?;
    // SoundCloud often returns 100px covers. Let linear GPU sampling scale
    // them at draw time instead of allocating an upscaled CPU bitmap.
    let thumb = if img.width() > limit || img.height() > limit {
        img.thumbnail(limit, limit)
    } else {
        img
    };
    if let Some(rgb) = thumb.as_rgb8() {
        return Ok(egui::ColorImage::from_rgb(
            [rgb.width() as usize, rgb.height() as usize],
            rgb.as_raw(),
        ));
    }
    let rgba = thumb.into_rgba8();
    let (w, h) = rgba.dimensions();
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        rgba.as_raw(),
    ))
}

// The exclusive download permit outlives this guard, including task cancellation.
struct PartialDownload<'a>(Option<&'a Path>);
impl Drop for PartialDownload<'_> {
    fn drop(&mut self) {
        if let Some(path) = self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[test]
fn cancelled_download_removes_partial_file() {
    let path = std::env::temp_dir().join(format!("sc-part-{}.part", std::process::id()));
    std::fs::write(&path, b"partial").unwrap();
    drop(PartialDownload(Some(&path)));
    assert!(!path.exists());
}

async fn download_track(
    api: &ApiClient,
    track: &Track,
    cache_dir: &Path,
    tx: &EventSink,
    store_path: &Path,
    seq: u64,
) -> Result<(PathBuf, Option<ProtectedAudio>)> {
    let dest = cache_dir.join(track.cache_key());
    let mp4 = dest.with_extension("mp4");
    let hint = track
        .supported_transcodings()
        .first()
        .is_some_and(|t| t.format.protocol == "ctr-encrypted-hls");
    let cached = if hint { cached_protected(&mp4) } else { None };
    #[cfg(test)]
    let tm = std::time::Instant::now();
    // Resolve the fresh authorization concurrently with local CDM preparation.
    // The response still decides which stream is actually used.
    let (src, prepared) = if let Some(pssh) = cached {
        tx.send(AppEvent::DrmPreparing { id: track.id, seq });
        let (source, ready) = tokio::join!(
            api.stream_source(track),
            prepare_cached(pssh, &mp4, tx, store_path)
        );
        (source?, Some(ready))
    } else {
        (api.stream_source(track).await?, None)
    };
    #[cfg(test)]
    println!("SC timing resolve and cached prepare {:?}", tm.elapsed());
    if src.kind == StreamKind::Hls && src.protocol == "ctr-encrypted-hls" {
        let player = if let Some(ready) = prepared {
            license_player(api, &src, &mp4, ready?).await?
        } else {
            tx.send(AppEvent::DrmPreparing { id: track.id, seq });
            let pssh = cached_protected(&mp4);
            download_playready_hls(api, track, &src, &mp4, tx, store_path, pssh).await?
        };
        return Ok((mp4, Some(player)));
    }
    drop(prepared);
    let cached = file_len(&dest) > 1024 && fmp4::playready_pssh_file(&dest).is_none();
    if src.kind == StreamKind::Hls && src.protocol.ends_with("encrypted-hls") {
        return Err(anyhow!(
            "защищённый поток SoundCloud (FairPlay) не поддерживается на Windows"
        ));
    }
    if cached {
        return Ok((dest, None));
    }
    #[cfg(feature = "playback-bench")]
    if std::env::var_os("SC_BENCH_CACHE_ONLY").is_some() {
        anyhow::bail!("missing local audio file");
    }
    let part = dest.with_extension("part");
    let _ = tokio::fs::remove_file(&part).await;
    let mut cleanup = PartialDownload(Some(&part));
    let result = match src.kind {
        StreamKind::Progressive => download_http(api, &src.url, &part, track.id, tx).await,
        StreamKind::Hls => download_hls(api, &src.url, &part, track.id, tx).await,
    };
    result?;
    if dest.exists() {
        let _ = tokio::fs::remove_file(&dest).await;
    }
    tokio::fs::rename(&part, &dest)
        .await
        .context("finish download")?;
    cleanup.0 = None;
    Ok((dest, None))
}

async fn download_http(
    api: &ApiClient,
    url: &str,
    part: &Path,
    id: u64,
    tx: &EventSink,
) -> Result<()> {
    if !crate::api::is_trusted_host(url::Url::parse(url)?.host_str().unwrap_or_default()) {
        return Err(anyhow!("untrusted media host"));
    }
    let resp = api.http().get(url).send().await.context("start download")?;
    if !resp.status().is_success() {
        return Err(anyhow!("media HTTP {}", resp.status()));
    }
    if !crate::api::is_trusted_host(resp.url().host_str().unwrap_or_default()) {
        return Err(anyhow!("untrusted redirect host"));
    }
    let total = resp.content_length();
    let mut file = tokio::fs::File::create(part).await?;
    let mut resp = resp;
    let mut received = 0u64;
    let mut last = Instant::now();
    while let Some(chunk) = resp.chunk().await.context("download stream")? {
        file.write_all(&chunk).await?;
        received += chunk.len() as u64;
        if received > 512 * 1024 * 1024 {
            return Err(anyhow!("audio file too large"));
        }
        if last.elapsed() > Duration::from_millis(200) {
            tx.send(AppEvent::DownloadProgress {
                id,
                received,
                total,
            });
            last = Instant::now();
        }
    }
    file.flush().await?;
    tx.send(AppEvent::DownloadProgress {
        id,
        received,
        total,
    });
    Ok(())
}

const PLAYREADY_LICENSE_URL: &str =
    "https://license.media-streaming.soundcloud.cloud/playback/playready";

async fn fetch_media(api: &ApiClient, url: &url::Url, max: usize) -> Result<Vec<u8>> {
    if !crate::api::is_trusted_host(url.host_str().unwrap_or_default()) {
        return Err(anyhow!("untrusted HLS host"));
    }
    let mut last = None;
    for attempt in 0..3 {
        match api.fetch_bytes(url.as_str(), max).await {
            Ok(bytes) => return Ok(bytes),
            Err(e) => {
                last = Some(e);
                if attempt < 2 {
                    tokio::time::sleep(Duration::from_millis(250 * (attempt + 1))).await;
                }
            }
        }
    }
    Err(last.unwrap_or_else(|| anyhow!("HLS request failed")))
}

async fn post_license(
    api: &ApiClient,
    url: &url::Url,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<Vec<u8>> {
    if !crate::api::is_trusted_host(url.host_str().unwrap_or_default()) {
        return Err(anyhow!("untrusted license host"));
    }
    let mut request = api
        .http()
        .post(url.clone())
        .header("Origin", "https://soundcloud.com")
        .header("Referer", "https://soundcloud.com/");
    let mut has_content_type = false;
    let mut has_soap_action = false;
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("content-type") {
            has_content_type = true;
        }
        if name.eq_ignore_ascii_case("soapaction") {
            has_soap_action = true;
        }
        let header_name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
            .with_context(|| format!("invalid license header name {name}"))?;
        let header_value = reqwest::header::HeaderValue::from_str(value)
            .with_context(|| format!("invalid license header value for {name}"))?;
        request = request.header(header_name, header_value);
    }
    if !has_content_type {
        request = request.header("Content-Type", "text/xml; charset=utf-8");
    }
    if !has_soap_action {
        request = request.header(
            "SOAPAction",
            "\"http://schemas.microsoft.com/DRM/2007/03/protocols/AcquireLicense\"",
        );
    }
    let resp = request
        .body(body.to_vec())
        .send()
        .await
        .context("license request")?;
    if !resp.status().is_success() {
        let status = resp.status();
        return Err(anyhow!("лицензия SoundCloud: HTTP {status}"));
    }
    crate::api::bounded_body(resp, 2 * 1024 * 1024)
        .await
        .context("license response")
}

async fn prepare_cached(
    pssh: Vec<u8>,
    dest: &Path,
    tx: &EventSink,
    store_path: &Path,
) -> Result<(ProtectedAudio, Vec<u8>)> {
    let path = dest.to_owned();
    let check = async {
        tokio::task::spawn_blocking(move || fmp4::ensure_read_ahead(&path))
            .await
            .context("prepare cached MP4")??;
        Ok::<(), anyhow::Error>(())
    };
    let prepare = ProtectedAudio::prepare(
        pssh,
        store_path,
        crate::playready::PLAYREADY_ORIGIN,
        tx.ctx.clone(),
    );
    let ((), player) = tokio::try_join!(check, prepare)?;
    Ok(player)
}

async fn download_playready_hls(
    api: &ApiClient,
    track: &Track,
    src: &StreamSource,
    dest: &Path,
    tx: &EventSink,
    store_path: &Path,
    cached_pssh: Option<Vec<u8>>,
) -> Result<ProtectedAudio> {
    if let Some(pssh) = cached_pssh {
        let ready = prepare_cached(pssh, dest, tx, store_path).await?;
        return license_player(api, src, dest, ready).await;
    }
    #[cfg(feature = "playback-bench")]
    if std::env::var_os("SC_BENCH_CACHE_ONLY").is_some() {
        anyhow::bail!("missing local protected file");
    }
    let (init_bytes, segments, pssh) = {
        let mut playlist_url = url::Url::parse(&src.url)?;
        let mut playlist = fetch_playlist(api, &playlist_url).await?;
        if playlist.segments.is_empty() && !playlist.variants.is_empty() {
            playlist_url = playlist.variants.remove(0);
            playlist = fetch_playlist(api, &playlist_url).await?;
        }
        if playlist.segments.is_empty() {
            return Err(anyhow!("HLS playlist is empty"));
        }
        let init_url = playlist
            .init
            .clone()
            .ok_or_else(|| anyhow!("HLS DRM playlist has no init segment"))?;
        let init_bytes = fetch_media(api, &init_url, 16 * 1024 * 1024).await?;
        let pssh = fmp4::playready_pssh(&init_bytes)
            .ok_or_else(|| anyhow!("в потоке нет PlayReady PSSH"))?;
        (init_bytes, playlist.segments, pssh)
    };

    let download_fut =
        async { download_protected_fmp4(api, track.id, &init_bytes, segments, dest, tx).await };
    let prepare_fut = ProtectedAudio::prepare(
        pssh,
        store_path,
        crate::playready::PLAYREADY_ORIGIN,
        tx.ctx.clone(),
    );
    #[cfg(test)]
    let tm = std::time::Instant::now();
    let ((), ready) = tokio::try_join!(download_fut, prepare_fut)?;
    #[cfg(test)]
    println!("SC timing prepare {:?}", tm.elapsed());
    license_player(api, src, dest, ready).await
}

async fn license_player(
    api: &ApiClient,
    src: &StreamSource,
    dest: &Path,
    (mut protected, challenge): (ProtectedAudio, Vec<u8>),
) -> Result<ProtectedAudio> {
    let token = src
        .license_token
        .as_deref()
        .ok_or_else(|| anyhow!("DRM-поток без licenseAuthToken"))?;
    let request = crate::playready::parse_license_request(&challenge)?;
    let mut license_url = url::Url::parse(PLAYREADY_LICENSE_URL)?;
    license_url
        .query_pairs_mut()
        .append_pair("license_token", token);
    #[cfg(test)]
    let tm = std::time::Instant::now();
    let license = post_license(api, &license_url, &request.headers, &request.challenge).await?;
    #[cfg(test)]
    println!("SC timing license {:?}", tm.elapsed());
    #[cfg(test)]
    let tm = std::time::Instant::now();
    protected.update_license(license).await?;
    #[cfg(test)]
    println!("SC timing update {:?}", tm.elapsed());
    #[cfg(test)]
    let tm = std::time::Instant::now();
    protected.preload(dest).await?;
    #[cfg(test)]
    println!("SC timing preload {:?}", tm.elapsed());
    Ok(protected)
}

async fn download_protected_fmp4(
    api: &ApiClient,
    id: u64,
    init_bytes: &[u8],
    segments: Vec<url::Url>,
    dest: &Path,
    tx: &EventSink,
) -> Result<()> {
    let part = dest.with_extension("part");
    let _ = tokio::fs::remove_file(&part).await;
    let mut cleanup = PartialDownload(Some(&part));
    let result = async {
        let mut file = tokio::fs::File::create(&part).await?;
        file.write_all(init_bytes).await?;
        let mut received = init_bytes.len() as u64;
        tx.send(AppEvent::DownloadProgress {
            id,
            received,
            total: None,
        });
        for segment in segments {
            if !crate::api::is_trusted_host(segment.host_str().unwrap_or_default()) {
                return Err(anyhow!("untrusted HLS host"));
            }
            let buf = fetch_media(api, &segment, 32 * 1024 * 1024).await?;
            received = received.saturating_add(buf.len() as u64);
            if received > 512 * 1024 * 1024 {
                return Err(anyhow!("audio file too large"));
            }
            file.write_all(&buf).await?;
            tx.send(AppEvent::DownloadProgress {
                id,
                received,
                total: None,
            });
        }
        file.flush().await?;
        drop(file);
        let path = part.clone();
        tokio::task::spawn_blocking(move || fmp4::ensure_read_ahead(&path))
            .await
            .context("prepare MP4")??;
        if dest.exists() {
            let _ = tokio::fs::remove_file(dest).await;
        }
        tokio::fs::rename(&part, dest)
            .await
            .context("finish download")?;
        tx.send(AppEvent::DownloadProgress {
            id,
            received,
            total: None,
        });
        Ok::<(), anyhow::Error>(())
    }
    .await;
    result?;
    cleanup.0 = None;
    Ok(())
}

async fn download_hls(
    api: &ApiClient,
    url: &str,
    part: &Path,
    id: u64,
    tx: &EventSink,
) -> Result<()> {
    let mut playlist_url = url::Url::parse(url)?;
    let mut playlist = fetch_playlist(api, &playlist_url).await?;
    if playlist.segments.is_empty() && !playlist.variants.is_empty() {
        playlist_url = playlist.variants.remove(0);
        playlist = fetch_playlist(api, &playlist_url).await?;
    }
    if playlist.segments.is_empty() {
        return Err(anyhow!("HLS playlist is empty"));
    }
    let mut file = tokio::fs::File::create(part).await?;
    let mut received = 0u64;
    for segment in playlist.init.into_iter().chain(playlist.segments) {
        if !crate::api::is_trusted_host(segment.host_str().unwrap_or_default()) {
            return Err(anyhow!("untrusted HLS host"));
        }
        let mut retries = 0;
        loop {
            match fetch_segment(api, &segment, &mut file, received).await {
                Ok(len) => {
                    received += len;
                    break;
                }
                Err(e) if retries >= 2 || e.is::<std::io::Error>() => return Err(e),
                Err(_) => {
                    rollback_segment(&mut file, received).await?;
                    retries += 1;
                    tokio::time::sleep(Duration::from_millis(250 * retries)).await;
                }
            }
        }
        tx.send(AppEvent::DownloadProgress {
            id,
            received,
            total: None,
        });
    }
    file.flush().await?;
    tx.send(AppEvent::DownloadProgress {
        id,
        received,
        total: None,
    });
    Ok(())
}

// Commit one segment only after EOF. A failed transfer must not leave
// a duplicated prefix or a stale tail when the next response is shorter.
async fn rollback_segment(file: &mut tokio::fs::File, offset: u64) -> std::io::Result<()> {
    use tokio::io::AsyncSeekExt;
    file.flush().await?;
    file.set_len(offset).await?;
    file.seek(std::io::SeekFrom::Start(offset)).await?;
    Ok(())
}

fn segment_size(offset: u64, len: u64, extra: u64) -> Result<u64> {
    let next = len.checked_add(extra).context("segment overflow")?;
    anyhow::ensure!(
        next <= 32 * 1024 * 1024 && offset <= 512 * 1024 * 1024 - next,
        "HLS size limit"
    );
    Ok(next)
}

async fn fetch_segment(
    api: &ApiClient,
    url: &url::Url,
    file: &mut tokio::fs::File,
    offset: u64,
) -> Result<u64> {
    let resp = api
        .http()
        .get(url.clone())
        .send()
        .await
        .context("HLS segment")?;
    if !resp.status().is_success() {
        return Err(anyhow!("HLS segment HTTP {}", resp.status()));
    }
    if !crate::api::is_trusted_host(resp.url().host_str().unwrap_or_default()) {
        return Err(anyhow!("untrusted HLS redirect host"));
    }
    if let Some(length) = resp.content_length() {
        segment_size(offset, 0, length)?;
    }
    let mut resp = resp;
    let mut size = 0;
    while let Some(chunk) = resp.chunk().await.context("HLS segment body")? {
        size = segment_size(offset, size, chunk.len() as u64)?;
        file.write_all(&chunk).await?;
    }
    anyhow::ensure!(size > 0, "empty HLS segment");
    file.flush().await?;
    Ok(size)
}

async fn fetch_playlist(api: &ApiClient, url: &url::Url) -> Result<hls::Playlist> {
    if !crate::api::is_trusted_host(url.host_str().unwrap_or_default()) {
        return Err(anyhow!("untrusted playlist host"));
    }
    let resp = api
        .http()
        .get(url.clone())
        .send()
        .await
        .context("fetch playlist")?;
    if !resp.status().is_success() {
        return Err(anyhow!("playlist HTTP {}", resp.status()));
    }
    if !crate::api::is_trusted_host(resp.url().host_str().unwrap_or_default()) {
        return Err(anyhow!("untrusted playlist redirect host"));
    }
    let text = String::from_utf8(crate::api::bounded_body(resp, 2 * 1024 * 1024).await?)?;
    hls::parse(&text, url)
}

fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

// Only migrate the historical extension for this exact server revision.
fn cached_protected(dest: &Path) -> Option<Vec<u8>> {
    if file_len(dest) > 1024 {
        return fmp4::playready_pssh_file(dest);
    }
    let legacy = dest.with_extension("mp3");
    if file_len(&legacy) <= 1024 {
        return None;
    }
    let pssh = fmp4::playready_pssh_file(&legacy)?;
    std::fs::rename(legacy, dest).ok()?;
    Some(pssh)
}

fn refresh_failure(e: &anyhow::Error) -> AppEvent {
    if e.is::<auth::InvalidGrant>() {
        AppEvent::Refreshed(Err(human_error(e)))
    } else {
        AppEvent::RefreshUnavailable(human_error(e))
    }
}

#[test]
fn migrates_only_matching_protected_revision() {
    let root = std::env::temp_dir().join(format!("sc-rev-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let dest = root.join("10-new.mp4");
    let old = root.join("10-old.mp3");
    let legacy = dest.with_extension("mp3");
    let mut fixture = b"\0\0\0\x08ftyp\0\0\0\x24moov\0\0\0\x1cpssh\0\0\0\0".to_vec();
    fixture.extend([
        0x9a, 4, 0xf0, 0x79, 0x98, 0x40, 0x42, 0x86, 0xab, 0x92, 0xe6, 0x5b, 0xe0, 0x88, 0x5f, 0x95,
    ]);
    fixture.resize(2048, 0);
    std::fs::write(&old, &fixture).unwrap();
    assert!(cached_protected(&dest).is_none());
    std::fs::write(&legacy, b"not media").unwrap();
    assert!(cached_protected(&dest).is_none());
    std::fs::write(&legacy, &fixture).unwrap();
    assert_eq!(cached_protected(&dest).unwrap().len(), 28);
    assert!(old.is_file() && dest.is_file() && !legacy.exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn offline_refresh_preserves_session() {
    let err = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::NetworkUnreachable))
        .context("token endpoint");
    assert!(matches!(
        refresh_failure(&err),
        AppEvent::RefreshUnavailable(_)
    ));
    assert!(matches!(
        refresh_failure(&auth::InvalidGrant.into()),
        AppEvent::Refreshed(Err(_))
    ));
}

#[test]
fn latest_release_prefers_newest_album_or_track() {
    let old_track: Track = serde_json::from_str(
        r#"{"id":1,"title":"Old single","created_at":"2026-11-01T10:00:00Z"}"#,
    )
    .unwrap();
    let new_album: Playlist = serde_json::from_str(
        r#"{"id":2,"title":"New album","is_album":true,"display_date":"2026-12-07T21:00:00Z"}"#,
    )
    .unwrap();
    let album = choose_latest_release(Some(old_track.clone()), Some(new_album.clone())).unwrap();
    assert!(album.is_album);
    assert_eq!(album.title, "New album");
    assert_eq!(album.playlist_id, Some(2));
    let track = choose_latest_release(Some(old_track), None).unwrap();
    assert!(!track.is_album);
    assert_eq!(track.title, "Old single");
    assert_eq!(track.track_id, Some(1));
}

fn choose_latest_release(track: Option<Track>, album: Option<Playlist>) -> Option<LatestRelease> {
    let track = track.map(|t| LatestRelease {
        title: t.title().to_string(),
        is_album: false,
        playlist_id: None,
        track_id: Some(t.id),
        timestamp: t.release_timestamp(),
    });
    let album = album.map(|p| LatestRelease {
        title: p.title().to_string(),
        is_album: true,
        playlist_id: Some(p.id),
        track_id: None,
        timestamp: p.release_timestamp(),
    });
    match (track, album) {
        (Some(t), Some(a)) if a.timestamp >= t.timestamp => Some(a),
        (Some(t), Some(_)) => Some(t),
        (Some(t), None) => Some(t),
        (None, Some(a)) => Some(a),
        (None, None) => None,
    }
}

fn transient_audio_error(err: &anyhow::Error) -> bool {
    err.downcast_ref::<reqwest::Error>()
        .is_some_and(|e| e.is_timeout() || e.is_connect() || e.is_body())
}

pub fn human_error(err: &anyhow::Error) -> String {
    if let Some(api) = err.downcast_ref::<ApiError>() {
        return match api.status {
            401 => "Нужен вход в аккаунт SoundCloud.".into(),
            403 => "SoundCloud отклонил запрос (403).".into(),
            404 => "Не найдено.".into(),
            429 => "Слишком много запросов. Подождите немного.".into(),
            500..=599 => "SoundCloud временно недоступен. Попробуйте позже.".into(),
            _ => format!("Ошибка SoundCloud ({})", api.status),
        };
    }
    if let Some(http) = err.downcast_ref::<reqwest::Error>() {
        if http.is_timeout() {
            return "SoundCloud не ответил вовремя. Попробуйте ещё раз.".into();
        }
        if http.is_decode() || http.is_body() {
            return "Не удалось получить полный ответ SoundCloud. Повторите попытку.".into();
        }
        return "Не удалось связаться с SoundCloud. Проверьте подключение.".into();
    }
    if err.is::<serde_json::Error>() {
        return "Не удалось прочитать ответ SoundCloud.".into();
    }
    let text = err.to_string();
    let lower = text.to_ascii_lowercase();
    if lower.contains("error sending request")
        || lower.contains("connect")
        || lower.contains("timed out")
        || lower.contains("dns")
    {
        "Не удалось связаться с SoundCloud. Проверьте интернет.".into()
    } else if text.chars().count() > 240 {
        let short: String = text.chars().take(240).collect();
        format!("{short}…")
    } else {
        text
    }
}

/// Used by `--smoke` to verify the network path without the UI.
pub async fn smoke(api: &ApiClient) -> Result<()> {
    let started = Instant::now();
    let page = api.search_tracks("test", 6, None).await?;
    println!(
        "client_id={} search={} items in {:?}",
        api.client_id(),
        page.collection.len(),
        started.elapsed()
    );
    let mut playable = 0;
    let mut received = false;
    for track in page.collection.iter().filter(|t| t.is_playable()) {
        playable += 1;
        let transcode = track.choose_transcoding();
        println!(
            "track: {} — {} id={} auth={} transcode={:?}",
            track.artist(),
            track.title(),
            track.id,
            track.track_authorization.is_some(),
            transcode.map(|t| t.format.protocol.as_str())
        );
        if let Some(media) = &track.media {
            for t in &media.transcodings {
                println!(
                    "  tc protocol={} mime={} preset={:?}",
                    t.format.protocol, t.format.mime_type, t.preset
                );
            }
        }
        match api.stream_source(track).await {
            Ok(src) => {
                println!("  stream: {:?} {}", src.kind, src.mime);
                let started = Instant::now();
                let resp = api
                    .http()
                    .get(&src.url)
                    .header("Range", "bytes=0-65535")
                    .send()
                    .await?;
                let status = resp.status();
                let bytes = crate::api::bounded_body(resp, 32 * 1024 * 1024).await?;
                received |= status.is_success() && !bytes.is_empty();
                println!(
                    "  range HTTP {status}, bytes={} in {:?} header={:02X?}",
                    bytes.len(),
                    started.elapsed(),
                    &bytes[..4.min(bytes.len())]
                );
            }
            Err(e) => println!("  stream failed: {}", human_error(&e)),
        }
        if playable >= 4 {
            break;
        }
    }
    anyhow::ensure!(received, "Нет успешного ответа с данными потока");
    Ok(())
}

#[test]
fn reject_oversize_cover_before_thumbnail() {
    let mut bytes = Vec::new();
    image::DynamicImage::new_rgba8(4097, 1)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
    assert!(decode_image(bytes).is_err());
    assert!(decode_image(include_bytes!("../assets/icon.png").to_vec()).is_ok());
}

#[test]
fn hls_stream_limits() {
    const M: u64 = 1024 * 1024;
    assert_eq!(segment_size(480 * M, 31 * M, M).unwrap(), 32 * M);
    assert!(segment_size(480 * M + 1, 31 * M, M).is_err());
    assert!(segment_size(0, 32 * M, 1).is_err());
    assert!(segment_size(0, u64::MAX, 1).is_err());
}
#[tokio::test]
async fn hls_partial_retry_truncates_and_seeks() {
    let path = std::env::temp_dir().join(format!(
        "sc-retry-{}-{}.part",
        std::process::id(),
        crate::auth::now_unix()
    ));
    let mut file = tokio::fs::File::create_new(&path).await.unwrap();
    file.write_all(b"first-badsegment").await.unwrap();
    rollback_segment(&mut file, 6).await.unwrap();
    file.write_all(b"good").await.unwrap();
    file.flush().await.unwrap();
    drop(file);
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(bytes, b"first-good");
}
#[test]
fn small_covers_keep_native_size() {
    let img = image::RgbaImage::new(100, 80);
    let mut bytes = std::io::Cursor::new(Vec::new());
    img.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    assert_eq!(decode_image(bytes.into_inner()).unwrap().size, [100, 80]);
}

#[tokio::test]
async fn network_error_keeps_context_private() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let error = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .get(format!("http://{addr}/?secret=hidden"))
        .send()
        .await
        .context("API request")
        .unwrap_err();
    assert!(transient_audio_error(&error));
    let msg = human_error(&error);
    assert!(msg.contains("SoundCloud"));
    assert!(!msg.contains("hidden") && !msg.contains("API request"));
    let forbidden = anyhow::Error::new(ApiError {
        status: 403,
        message: "private".into(),
    });
    assert!(!transient_audio_error(&forbidden));
    assert_eq!(human_error(&forbidden), "SoundCloud отклонил запрос (403).");
    assert!(!transient_audio_error(&anyhow!("disk full")));
}

// Synthetic catalogue for comparing the two parsers in separate processes.
#[test]
#[ignore = "manual memory comparison"]
fn measure_catalogue_allocations() {
    let track = r#"{"id":7,"title":"Track name","artwork_url":"https://example.invalid/art.jpg","user":{"id":1,"username":"Example artist"}}"#;
    let tracks = vec![track; 100].join(",");
    let album = format!(
        r#"{{"id":1,"title":"Example","is_album":true,"tracks":[{}]}}"#,
        tracks
    );
    let bytes = format!(
        r#"{{"collection":[{}]}}"#,
        vec![album.as_str(); 50].join(",")
    );
    let mode = std::env::var("SC_MEMORY_CASE").unwrap();
    let data: Box<dyn std::any::Any> = if mode == "slim" {
        Box::new(serde_json::from_str::<Collection<crate::model::ReleaseAlbum>>(&bytes).unwrap())
    } else {
        let mut page = serde_json::from_str::<Collection<Playlist>>(&bytes).unwrap();
        if mode == "compact" {
            page.collection.iter_mut().for_each(compact_library_item);
        }

        Box::new(page)
    };
    println!("ready");
    std::thread::sleep(Duration::from_millis(1200));
    std::hint::black_box(data);
}

async fn finish_login(api: &ApiClient, tx: &EventSink, mut session: Session) {
    api.set_token(Some(session.access_token.clone()));
    match api.verify_login(&session).await {
        Ok(me) => {
            session.user = Some(UserLite::from(&me.to_user()));
            tx.send(AppEvent::LoginFinished {
                session,
                me: Some(me),
            });
        }
        Err(e) => tx.send(AppEvent::LoginFailed(format!(
            "Не удалось проверить профиль. {}",
            human_error(&e)
        ))),
    }
}

#[cfg(test)]
mod playready_live_tests {
    use super::*;

    #[test]
    #[ignore = "uses a local copy of Coraline and the online PlayReady service"]
    fn live_playready_coraline_cache() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let api =
                ApiClient::new(crate::client_id::FALLBACK_CLIENT_ID.into(), false, None).unwrap();
            let track = api.track(1955170327).await.unwrap();
            let dir = std::env::temp_dir().join("sc_coraline_cache_bench");
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join(track.cache_key()).with_extension("mp4");
            std::fs::copy(std::env::var_os("SC_TEST_CACHE").unwrap(), &file).unwrap();
            let (tx, rx) = crossbeam_channel::unbounded();
            let sink = EventSink {
                epoch: 0,
                tx,
                ctx: egui::Context::default(),
            };
            for _ in 0..2 {
                let started = std::time::Instant::now();
                let (_, p) = download_track(&api, &track, &dir, &sink, &dir.join("playready"), 0)
                    .await
                    .unwrap();
                let events: Vec<_> = rx.try_iter().collect();
                assert!(events.iter().any(
                    |(_, ev)| matches!(ev, AppEvent::DrmPreparing { id, seq: 0 } if *id == track.id)
                ));
                assert!(
                    events
                        .iter()
                        .all(|(_, ev)| !matches!(ev, AppEvent::DownloadProgress { .. }))
                );
                let mut engine = crate::audio::AudioEngine::new(0.0);
                engine
                    .play_protected(p.unwrap(), Duration::from_secs(108))
                    .unwrap();
                while engine.position() < Duration::from_millis(100) {
                    assert!(started.elapsed() < Duration::from_secs(35));
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                println!("SC timing total {:?}", started.elapsed());
                engine.seek(Duration::from_secs(106)).unwrap();
                for _ in 0..100 {
                    if engine.is_finished() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                let repeat = std::time::Instant::now();
                assert!(engine.replay_finished());
                loop {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    let pos = engine.position();
                    if pos >= Duration::from_millis(100) && pos < Duration::from_secs(2) {
                        break;
                    }
                    assert!(repeat.elapsed() < Duration::from_secs(4));
                }
                println!("SC timing replay {:?}", repeat.elapsed());
                engine.stop();
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            std::fs::remove_file(file).unwrap();
        });
    }

    #[test]
    #[ignore = "network + Windows PlayReady playback; uses a temporary data dir"]
    fn live_playready_coraline_playback() {
        check_coraline(false);
    }

    #[test]
    #[ignore = "network + Windows PlayReady, complete track without seeking"]
    fn live_playready_coraline_complete() {
        check_coraline(true);
    }

    fn check_coraline(complete: bool) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let api =
                ApiClient::new("QhVEWrrJKvW4uSU5u5EoI0FTXYUGzy5k".into(), false, None).unwrap();
            let track = api.track(1955170327).await.unwrap();
            let src = api.stream_source(&track).await.unwrap();
            assert_eq!(src.protocol, "ctr-encrypted-hls");
            assert!(src.license_token.is_some());
            let dir = std::env::temp_dir().join(format!(
                "sc_playready_test_{}_{complete}",
                std::process::id()
            ));
            let store = dir.join("playready");
            std::fs::create_dir_all(&dir).unwrap();
            let (tx, _rx) = crossbeam_channel::unbounded();
            let sink = EventSink {
                epoch: 0,
                tx,
                ctx: egui::Context::default(),
            };
            let (dest, protected) = download_track(&api, &track, &dir, &sink, &store, 0)
                .await
                .unwrap();
            let protected = protected.expect("protected player");
            let bytes = std::fs::read(&dest).unwrap();
            assert!(bytes.len() > 100_000);
            assert!(bytes.windows(4).any(|w| w == b"moof"));
            let mut engine = crate::audio::AudioEngine::new(0.0);
            engine
                .play_protected(protected, Duration::from_secs(108))
                .unwrap();
            let mut advanced = false;
            for _ in 0..80 {
                tokio::time::sleep(Duration::from_millis(100)).await;
                if engine.position() >= Duration::from_millis(500) {
                    advanced = true;
                    break;
                }
                if let Some(err) = engine.take_error() {
                    panic!("PlayReady playback error: {err}");
                }
            }
            assert!(advanced, "PlayReady playback did not advance");
            assert!(
                engine.duration() >= Duration::from_secs(100),
                "unexpected protected duration {:?}",
                engine.duration()
            );

            if complete {
                let started = std::time::Instant::now();
                let mut last = engine.position();
                while !engine.is_finished() && started.elapsed() < Duration::from_secs(125) {
                    if let Some(err) = engine.take_error() {
                        panic!("PlayReady playback error: {err}");
                    }
                    last = last.max(engine.position());
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                let ended = engine.is_finished();
                let duration = engine.duration();
                engine.stop();
                let _ = std::fs::remove_dir_all(&dir);
                println!("Completed={ended} last={last:?} duration={duration:?}");
                assert!(
                    ended && last + Duration::from_secs(1) >= duration,
                    "Early or missing end event: {last:?}/{duration:?}"
                );
                return;
            }

            engine.pause();
            tokio::time::sleep(Duration::from_millis(150)).await;
            let paused_at = engine.position();
            tokio::time::sleep(Duration::from_millis(250)).await;
            assert!(engine.is_paused(), "pause state was not observed");
            assert!(
                engine.position() <= paused_at + Duration::from_millis(150),
                "position advanced while paused"
            );
            engine.resume();
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert!(
                !engine.is_paused() && engine.position() > paused_at,
                "resume did not continue playback"
            );

            engine.seek(Duration::from_secs(30)).unwrap();
            let mut seeked = false;
            for _ in 0..80 {
                tokio::time::sleep(Duration::from_millis(100)).await;
                if engine.position() >= Duration::from_secs(29) {
                    seeked = true;
                    break;
                }
                if let Some(err) = engine.take_error() {
                    panic!("PlayReady seek error: {err}");
                }
            }
            assert!(seeked, "PlayReady seek did not move playback");
            engine.seek(Duration::from_secs(106)).unwrap();
            let mut finished = false;
            for _ in 0..100 {
                tokio::time::sleep(Duration::from_millis(100)).await;
                if engine.is_finished() {
                    finished = true;
                    break;
                }
                if let Some(err) = engine.take_error() {
                    panic!("PlayReady end error: {err}");
                }
            }
            assert!(finished, "PlayReady playback did not reach the end");
            engine.stop();
            assert!(!engine.is_active());
            let _ = std::fs::remove_dir_all(&dir);
        });
    }
}
