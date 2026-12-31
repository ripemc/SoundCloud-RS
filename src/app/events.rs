use super::*;
impl App {
    pub(super) fn poll_events(
        &mut self,
        ctx: &egui::Context,
        frame: &impl raw_window_handle::HasWindowHandle,
    ) {
        while let Ok((epoch, ev)) = self.rx.try_recv() {
            if !accept_event(self.backend.epoch(), epoch, &ev) {
                continue;
            }
            match ev {
                AppEvent::RouteChanged => {
                    self.images.retry_failed();
                    self.now.recover();
                    if self.net_check.as_ref().is_some_and(|r| r.failures() > 0)
                        && !self.net_check_running
                    {
                        self.start_net_check(false);
                    }
                    if matches!(self.route, Route::Home)
                        && self.home.popular.error.is_some()
                        && !self.home.popular.loading
                    {
                        self.refresh_home();
                    }
                    if matches!(self.route, Route::Search)
                        && !self.search.loading_any()
                        && (self.search.tracks.error.is_some()
                            || self.search.users.error.is_some()
                            || self.search.playlists.error.is_some())
                    {
                        self.trigger_search();
                    }
                }
                event @ (AppEvent::Popular { .. } | AppEvent::SearchTracks { .. }) => {
                    if let Some(error) =
                        apply_tracks(event, self.home_seq, &mut self.home, &mut self.search)
                    {
                        self.handle_list_error(error);
                    }
                }
                AppEvent::SearchPlaylists {
                    seq,
                    append,
                    result,
                } => {
                    if seq == self.search.seq {
                        self.search.playlists.apply(append, result);
                        self.search.rank();
                        if self.search.playlists.error.is_some() {
                            let e = self.search.playlists.error.clone().unwrap();
                            self.handle_list_error(e);
                        }
                    }
                }
                AppEvent::SearchUsers {
                    seq,
                    append,
                    result,
                } => {
                    if seq == self.search.seq {
                        self.search.users.apply(append, result);
                        self.search.rank();
                        if self.search.users.error.is_some() {
                            let e = self.search.users.error.clone().unwrap();
                            self.handle_list_error(e);
                        }
                    }
                }
                AppEvent::Me(result) => match result {
                    Ok(me) => {
                        if let Some(s) = &mut self.session {
                            s.user = Some(UserLite::from(&me.to_user()));
                            if let Err(e) = s.save(&self.paths.session_file()) {
                                self.toast(
                                    format!("Ошибка сохранения сессии: {e}"),
                                    ToastKind::Error,
                                );
                            }
                        }
                        self.me = Some(me);
                        self.pending_paste = false;
                    }
                    Err(e) => {
                        if self.pending_paste {
                            self.api.set_token(None);
                            self.pending_paste = false;
                            self.login.waiting = false;
                            self.login.error = Some(e.clone());
                        }
                        if e.contains("Нужен вход") {
                            self.handle_auth_error(&e);
                        }
                    }
                },
                AppEvent::Likes { append, result } => {
                    if append {
                        let before = self.likes.items.len();
                        self.likes.apply(true, result);
                        self.liked
                            .extend(self.likes.items[before..].iter().map(|t| t.id));
                    } else {
                        self.likes.apply(false, result);
                        self.liked = self.likes.items.iter().map(|t| t.id).collect();
                        if self.likes.error.is_none() {
                            self.recs_seed = None;
                            self.recs = Page::default();
                        }
                    }
                    if let Some(e) = &self.likes.error {
                        let e = e.clone();
                        self.handle_list_error(e);
                    }
                }
                AppEvent::ProfileChange(id, save, result) => {
                    if let Some(p) = self.profile.as_mut().filter(|p| p.id == id) {
                        p.busy = false;
                        match result {
                            Ok(u) if save => {
                                self.profile = None;
                                if let Some(me) = &mut self.me {
                                    me.username = u.username.clone();
                                    me.avatar_url = u.avatar_url.clone();
                                }
                                if let Some(session) = &mut self.session {
                                    session.user = Some(UserLite::from(&u));
                                    if let Err(e) = session.save(&self.paths.session_file()) {
                                        self.toast(
                                            format!("Ошибка сохранения сессии: {e}"),
                                            ToastKind::Error,
                                        );
                                    }
                                }
                                if let Some(view) =
                                    self.user_view.as_mut().filter(|v| v.user.id == id)
                                {
                                    view.user = u.clone();
                                    if let Some(data) = &mut view.data {
                                        std::rc::Rc::make_mut(data).user = u.clone();
                                    }
                                }
                                if matches!(&self.route,Route::User(v) if v.id==id) {
                                    self.route = Route::User(u);
                                }
                                self.toast("Профиль обновлён", ToastKind::Info);
                            }
                            Ok(u) => {
                                p.name = u.username.clone();
                                p.description = u.description.clone().unwrap_or_default();
                                p.original = Some(u);
                            }
                            Err(e) => {
                                p.error = Some(e);
                                if save {
                                    self.backend.me(false);
                                }
                            }
                        }
                    }
                }
                AppEvent::PlaylistDeleted(id, result) => match result {
                    Ok(()) => {
                        self.editor = None;
                        self.backend.cancel_playlist();
                        self.playlist_view = None;
                        self.home.playlist_pending = None;
                        self.home.playlist_page = 0;
                        self.home.expanded_playlist = None;
                        self.nav
                            .retain(|route| !matches!(route,Route::Playlist(p) if *p==id));
                        self.playlists.reset();
                        self.backend.my_playlists(false, None);
                        if matches!(self.route,Route::Playlist(p) if p==id) {
                            self.route = Route::Playlists;
                            self.ensure_route();
                        }
                        self.toast("Плейлист удалён", ToastKind::Ok);
                    }
                    Err(msg) => {
                        if let Some(e) = &mut self.editor {
                            e.error = Some(msg);
                            e.busy = false;
                        } else {
                            self.toast(msg, ToastKind::Error);
                        }
                    }
                },
                AppEvent::PlaylistSaved(result) => match result {
                    Err(msg) => {
                        if let Some(e) = &mut self.editor {
                            e.error = Some(msg);
                            e.busy = false;
                        } else {
                            self.toast(msg, ToastKind::Error);
                        }
                    }
                    Ok((id, warning)) => {
                        self.editor = None;
                        self.playlists.reset();
                        self.home.playlist_page = 0;
                        self.backend.my_playlists(false, None);
                        self.images.retry_failed();
                        if let Route::Playlist(open) = self.route
                            && open == id
                        {
                            self.ensure_route();
                        } else if matches!(self.route, Route::Home) {
                            self.playlist_view = None;
                            self.backend.cancel_playlist();
                        }
                        if let Some(err) = warning {
                            self.toast(
                                format!("Плейлист сохранён, но обложка не загружена: {err}"),
                                ToastKind::Error,
                            );
                        } else {
                            self.toast("Плейлист сохранён", ToastKind::Ok);
                        }
                    }
                },
                AppEvent::Playlists { append, result } => {
                    self.playlists.apply(append, result);
                    if let Some(e) = &self.playlists.error {
                        let e = e.clone();
                        self.handle_list_error(e);
                    }
                }
                AppEvent::MyTracks { append, result } => {
                    self.my_tracks.apply(append, result);
                    if let Some(e) = &self.my_tracks.error {
                        let e = e.clone();
                        self.handle_list_error(e);
                    }
                }
                AppEvent::ArtistTracks {
                    seq,
                    append,
                    result,
                } => {
                    if seq == self.artist_seq && matches!(self.route, Route::ArtistTracks(..)) {
                        self.artist_tracks.apply(append, result);
                    }
                }
                AppEvent::ArtistLinks(id, links) => {
                    if let Some(view) = self.user_view.as_mut().filter(|v| v.user.id == id) {
                        view.links = links;
                    }
                }
                AppEvent::UserProfile { user_id, result } => {
                    let current = matches!(&self.route, Route::User(u) if u.id == user_id);
                    if current {
                        if let Some(view) = &mut self.user_view {
                            if view.user.id == user_id {
                                view.loading = false;
                                match result {
                                    Ok(data) => {
                                        view.user = data.user.clone();
                                        view.data = Some(Rc::new(data));
                                        view.error = None;
                                    }
                                    Err(e) => {
                                        view.error = Some(e);
                                    }
                                }
                            }
                        }
                    }
                }
                AppEvent::TrackPage(requested, result) => {
                    let current = matches!(self.route, Route::Track(id) if id==requested && {
                        self.track_view.as_ref().is_some_and(|v| v.id == id)
                    });
                    if current {
                        if let Some(view) = &mut self.track_view {
                            view.loading = false;
                            match result {
                                Ok(track) => {
                                    view.data = Some(Rc::new(track));
                                    view.error = None;
                                }
                                Err(e) => view.error = Some(e),
                            }
                        }
                    }
                }
                AppEvent::Followings(result) => {
                    self.subscriptions.loading = false;
                    match result {
                        Ok(users) => {
                            self.following_ids = users.iter().map(|u| u.id).collect();
                            self.subscriptions
                                .failed
                                .retain(|id| self.following_ids.contains(id));
                            self.subscriptions
                                .checked
                                .retain(|id, _| self.following_ids.contains(id));
                            self.subscriptions
                                .latest
                                .retain(|id, _| self.following_ids.contains(id));
                            self.subscriptions.users = users;
                            self.subscriptions.loaded = true;
                            self.subscriptions.error = None;
                            self.sort_subscriptions();
                        }
                        Err(e) => {
                            self.subscriptions.error = Some(e.clone());
                            if matches!(self.route, Route::Likes) {
                                self.handle_list_error(e);
                            }
                        }
                    }
                }
                AppEvent::ReleaseLimited => {
                    self.subscriptions.rate_limited_until =
                        Some(Instant::now() + Duration::from_secs(60))
                }
                AppEvent::SubscriptionReleases(updates) => {
                    self.subscriptions
                        .apply_releases(updates, &self.following_ids, Instant::now());
                }
                AppEvent::Radio { seq, seed, result } => match result {
                    _ if !self.radio_seq.current(seq) => continue,
                    Ok(page) => {
                        let mut seen = HashSet::new();
                        seen.insert(seed.id);
                        let mut queue = Vec::new();
                        if seed.is_playable() {
                            queue.push(seed.clone());
                        }
                        let candidates: Vec<crate::model::Track> = page
                            .collection
                            .into_iter()
                            .filter(|t| t.is_playable() && t.id != seed.id)
                            .collect();
                        let ranked =
                            dislikes::rank_related(candidates, &self.dislikes, Some(seed.id));
                        for t in ranked {
                            if seen.insert(t.id) {
                                queue.push(t);
                            }
                        }
                        if queue.len() <= 1 {
                            self.toast("Похожих треков не нашлось", ToastKind::Error);
                        } else {
                            self.reset_queue_tail();
                            self.queue = Rc::new(queue);
                            self.queue_pos = 0;
                            self.shuffle = false;
                            self.start_current();
                            self.toast(format!("Радио: {}", seed.title()), ToastKind::Info);
                        }
                    }
                    Err(e) => self.toast(e, ToastKind::Error),
                },
                AppEvent::Recommendations {
                    seed_id,
                    personal,
                    seq,
                    result,
                } => {
                    if seq != self.home_seq
                        || Some(seed_id)
                            != if personal {
                                self.for_you_seed
                            } else {
                                self.recs_seed
                            }
                    {
                        continue;
                    }
                    let result = result.map(|mut page| {
                        if !personal {
                            page.collection.retain(|t| !self.liked.contains(&t.id));
                        }
                        page.collection =
                            dislikes::rank_related(page.collection, &self.dislikes, Some(seed_id));
                        page
                    });
                    if personal {
                        self.for_you.apply(false, result);
                    } else {
                        self.recs.apply(false, result);
                    }
                }
                AppEvent::DislikeRelated { id, ids } => {
                    self.dislike_pending.remove(&id);
                    if let Some(ids) = ids {
                        if self.is_disliked(id) {
                            self.dislikes.set_related(id, ids);
                            self.save_dislikes();
                            self.rerank_recs();
                        }
                    } else {
                        self.dislike_failed.insert(id);
                    }
                }
                AppEvent::TailFailed(seq) => {
                    if self.queue_seq.current(seq) {
                        self.toast(
                            "Не удалось загрузить продолжение плейлиста",
                            ToastKind::Error,
                        );
                    }
                }
                AppEvent::QueueTail(seq, tracks) => {
                    if self.queue_seq.current(seq) && !self.queue.is_empty() {
                        Rc::make_mut(&mut self.queue).extend(tracks);
                    }
                }
                AppEvent::Playlist(requested, true, result) => {
                    if matches!(self.route, Route::Playlists | Route::Search)
                        && self
                            .playlist_view
                            .as_ref()
                            .is_some_and(|v| v.loading && v.id == requested)
                    {
                        self.playlist_view = None;
                        match result {
                            Ok(p) if p.id == requested => self.play_collection(p.tracks, false),
                            Ok(_) => self.toast("Получен другой плейлист", ToastKind::Error),
                            Err(e) => self.toast(e, ToastKind::Error),
                        }
                    }
                }
                AppEvent::Playlist(requested, false, result) => {
                    let id = match &self.route {
                        Route::Playlist(id) => Some(*id),
                        Route::Home => self.playlist_view.as_ref().map(|v| v.id),
                        _ => None,
                    };
                    if let Some(id) = id {
                        if let Some(view) = &mut self.playlist_view {
                            if view.id == id && requested == id {
                                view.loading = false;
                                match result {
                                    Ok(p) => {
                                        view.data = Some(Rc::new(p));
                                        view.error = None;
                                    }
                                    Err(e) => {
                                        view.error = Some(e);
                                    }
                                }
                            }
                        }
                    }
                }
                AppEvent::DrmPreparing { id, seq } => {
                    if seq == self.backend.download_seq() {
                        self.player.drm_request = Some((seq, id));
                    }
                }
                AppEvent::TrackDownloading { id } => {
                    if self.player.accepts_download(id) {
                        self.player.loading = true;
                        self.player.downloading_id = Some(id);
                        self.player.received = 0;
                        self.player.total = None;
                    }
                }
                AppEvent::DownloadProgress {
                    id,
                    received,
                    total,
                } => {
                    if self.player.accepts_download(id) {
                        self.player.received = received;
                        self.player.total = total;
                    }
                }
                AppEvent::TrackReady {
                    seq,
                    id,
                    path,
                    duration_ms,
                    protected,
                } => {
                    if seq != self.backend.download_seq() {
                        continue;
                    }
                    if self.player.accepts_download(id) {
                        self.finish_download(&path, duration_ms, protected);
                    } else if self.prefetch_target == Some(id) {
                        self.prefetch_target = None;
                        self.prepared = Some((
                            id,
                            PreparedTrack {
                                path,
                                duration_ms,
                                protected,
                            },
                        ));
                    }
                }
                AppEvent::TrackError { seq, id, message } => {
                    if seq != self.backend.download_seq() {
                        continue;
                    }
                    if self.player.accepts_download(id) {
                        self.player.loading = false;
                        self.player.downloading_id = None;
                        self.toast(message, ToastKind::Error);
                        if let Some(toast) = self.toasts.last_mut() {
                            toast.track_url = self
                                .player
                                .track
                                .as_ref()
                                .filter(|t| t.id == id)
                                .and_then(|t| t.permalink_url.clone())
                                .filter(|url| crate::shell::track_link(url));
                        }
                    } else if self.prefetch_target == Some(id) {
                        self.prefetch_target = None;
                    }
                }
                AppEvent::ImageReady { url, image } => {
                    self.images.insert(ctx, url, image);
                }
                AppEvent::ImageFailed { url } => {
                    self.images.failed(&url);
                }
                AppEvent::CoverArt { url, bytes } => {
                    if let Some(smtc) = self.smtc.as_mut() {
                        smtc.set_cover(&url, &bytes);
                    }
                }
                AppEvent::CacheSize(size) => self.cache_size = Some(size),
                AppEvent::NetCheck(report) => {
                    self.net_check_running = false;
                    if report.failures() > 0 {
                        self.net_check_open = true;
                    }
                    self.net_check = Some(report);
                }
                AppEvent::LoginFinished { session, me } => {
                    if let Err(e) = session.save(&self.paths.session_file()) {
                        self.login.waiting = false;
                        self.login.error = Some(format!("Не удалось сохранить вход: {e}"));
                        continue;
                    }
                    self.editor = None;
                    self.profile = None;
                    self.backend.invalidate_session();
                    self.me = me;
                    self.session = Some(session);
                    self.api
                        .set_token(self.session.as_ref().map(|s| s.access_token.clone()));

                    self.login.waiting = false;
                    self.login.open = false;
                    self.login.error = None;
                    self.login.token.clear();
                    self.pending_paste = false;
                    self.refreshing = false;
                    self.last_refresh_attempt = None;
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
                    self.playlist_view = None;
                    self.release_popup = None;
                    self.subscriptions = SubscriptionsState::default();
                    self.following_ids.clear();
                    self.follow_pending.clear();
                    self.pending_follow = None;
                    self.follow_view = None;
                    self.user_view = None;
                    self.track_view = None;
                    if self.me.is_none() {
                        self.backend.me(false);
                    }
                    self.toast("Вы вошли в SoundCloud", ToastKind::Ok);
                    self.route = Route::Home;
                    self.load_home(true);
                }
                AppEvent::LoginFailed(e) => {
                    self.login.waiting = false;
                    self.subscriptions.in_flight.clear();
                    self.subscriptions.loading = false;
                    self.login.error = Some(e);
                }
                AppEvent::RefreshUnavailable(e) => {
                    self.refreshing = false;
                    self.ensure_followings();
                    self.ensure_likes();
                    self.toast(format!("Не удалось обновить вход: {e}"), ToastKind::Error);
                }
                AppEvent::Refreshed(result) => {
                    self.refreshing = false;
                    match result {
                        Ok(mut s) => {
                            self.api.set_token(Some(s.access_token.clone()));
                            if s.user.is_none() {
                                s.user = self.session.as_ref().and_then(|o| o.user.clone());
                            }
                            if let Err(e) = s.save(&self.paths.session_file()) {
                                self.toast(
                                    format!("Ошибка сохранения сессии: {e}"),
                                    ToastKind::Error,
                                );
                            }
                            self.session = Some(s);
                            self.backend.me(false);
                            self.subscriptions = SubscriptionsState::default();
                            self.ensure_followings();
                            match self.route.clone() {
                                Route::Home | Route::HomeSection(_) => self.load_home(true),
                                Route::Likes => {
                                    self.likes = Page::default();
                                    self.likes.begin();
                                    self.backend.likes(false, None);
                                }
                                Route::Playlists => {
                                    self.playlists = Page::default();
                                    self.playlists.begin();
                                    self.backend.my_playlists(false, None);
                                }
                                Route::MyTracks => {
                                    self.my_tracks = Page::default();
                                    self.my_tracks.begin();
                                    self.backend.my_tracks(false, None);
                                }
                                _ => {}
                            }
                            self.ensure_likes();
                        }
                        Err(e) => {
                            self.logout_local();
                            self.toast(format!("Сессия истекла: {e}"), ToastKind::Error);
                            self.login.open = true;
                        }
                    }
                }
                AppEvent::LikeReady {
                    user,
                    id,
                    like,
                    actual_liked,
                } => {
                    if self.pending_likes.contains_key(&id) {
                        match crate::like_window::LikeView::start(
                            frame,
                            &self.api,
                            epoch,
                            user,
                            id,
                            like,
                            actual_liked,
                            self.pending_likes
                                .get(&id)
                                .and_then(|(_, t)| t.permalink_url.as_deref()),
                        ) {
                            Ok(view) => self.like_view = Some(view),
                            Err(_) => self.backend.finish_like(
                                id,
                                like,
                                Err(anyhow::anyhow!("Не удалось открыть WebView2.")),
                            ),
                        }
                    }
                }
                AppEvent::Liked { id, like, result } => {
                    let pending = self.pending_likes.remove(&id).map(|(_, track)| track);
                    if result.is_ok() {
                        self.recs_seed = None;
                        self.recs = Page::default();
                    }
                    match result {
                        Ok(()) => {
                            if like {
                                if self.dislikes.contains(id) {
                                    self.dislikes.remove(id);
                                    self.dislike_pending.remove(&id);
                                    self.dislike_failed.remove(&id);
                                    self.save_dislikes();
                                    self.rerank_recs();
                                }
                                if let Some(track) = pending
                                    && !self.likes.items.iter().any(|t| t.id == id)
                                {
                                    Rc::make_mut(&mut self.likes.items).insert(0, track);
                                }
                                self.liked.insert(id);
                            } else {
                                self.liked.remove(&id);
                                Rc::make_mut(&mut self.likes.items).retain(|t| t.id != id);
                            }
                        }
                        Err(e) => {
                            if like {
                                self.liked.remove(&id);
                            } else {
                                self.liked.insert(id);
                            }
                            if e.contains("Нужен вход") {
                                self.handle_auth_error(&e);
                            }

                            self.toast(
                                format!(
                                    "{}: {e}",
                                    if like {
                                        "Не удалось поставить лайк"
                                    } else {
                                        "Не удалось снять лайк"
                                    }
                                ),
                                ToastKind::Error,
                            );
                        }
                    }
                }
                AppEvent::ClientIdDiscovered(id) => {
                    self.settings.client_id = Some(id.clone());
                    self.settings.client_id_at = crate::auth::now_unix();
                    self.settings_dirty = true;
                    if id != self.api.client_id() {
                        self.api.set_client_id(id);
                    }
                }
                AppEvent::Toast(text) => self.toast(text, ToastKind::Info),
            }
            ctx.request_repaint();
        }
    }
}

// Separate event types keep independently numbered home and search requests apart.
fn apply_tracks(
    event: AppEvent,
    home_seq: u64,
    home: &mut HomeState,
    search: &mut SearchState,
) -> Option<String> {
    match event {
        AppEvent::Popular { seq, result } if seq == home_seq => home.popular.apply(false, result),
        AppEvent::SearchTracks {
            seq,
            append,
            result,
        } if seq == search.seq => {
            search.tracks.apply(append, result);
            search.rank();
            return search.tracks.error.clone();
        }
        _ => {}
    }
    None
}

#[test]
fn first_search_cannot_overwrite_popular() {
    let mut home = HomeState::default();
    let mut search = SearchState {
        seq: 1,
        ..Default::default()
    };
    home.popular.begin();
    search.tracks.begin();
    let result = |id| {
        Ok(Collection {
            collection: vec![Track {
                id,
                ..Default::default()
            }],
            next_href: None,
        })
    };
    apply_tracks(
        AppEvent::SearchTracks {
            seq: 1,
            append: false,
            result: result(100),
        },
        1,
        &mut home,
        &mut search,
    );
    assert!(!search.tracks.loading && home.popular.loading);
    apply_tracks(
        AppEvent::Popular {
            seq: 1,
            result: result(200),
        },
        1,
        &mut home,
        &mut search,
    );
    apply_tracks(
        AppEvent::SearchTracks {
            seq: 0,
            append: false,
            result: result(300),
        },
        1,
        &mut home,
        &mut search,
    );
    assert_eq!(home.popular.items[0].id, 200);
    assert_eq!(search.tracks.items[0].id, 100);
    assert!(!home.popular.loading);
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
                | AppEvent::ArtistLinks(..)
                | AppEvent::UserProfile { .. }
                | AppEvent::TailFailed(..)
                | AppEvent::QueueTail(..)
                | AppEvent::Playlist(..)
                | AppEvent::TrackPage(..)
                | AppEvent::Likes { .. }
                | AppEvent::LikeReady { .. }
                | AppEvent::Liked { .. }
                | AppEvent::ProfileChange(..)
                | AppEvent::PlaylistDeleted(..)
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
