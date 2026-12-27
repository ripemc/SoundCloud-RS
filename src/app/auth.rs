//! Session state and local sign-out. The OAuth implementation is in crate::auth.
use super::*;

impl App {
    pub fn open_login(&mut self) {
        self.login.open = true;
    }

    pub(super) fn client_id(&self) -> String {
        // OAuth authorize/token uses its own registered client id; the web API
        // client id used for metadata is not valid for this redirect flow.
        client_id::OAUTH_CLIENT_ID.to_string()
    }

    pub(super) fn logout_local(&mut self) {
        self.editor = None;
        self.profile = None;
        self.now = Default::default();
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
        self.last_refresh_attempt = None;
        self.refreshing = false;
    }

    pub(super) fn begin_refresh(&mut self) {
        if let Some(session) = self
            .session
            .as_ref()
            .filter(|s| s.refresh_token.is_some() && !s.paired)
        {
            self.refreshing = true;
            self.last_refresh_attempt = Some(Instant::now());
            self.backend.refresh(session.clone());
        }
    }

    pub(super) fn handle_auth_error(&mut self, msg: &str) {
        if self.refreshing
            || self.login.waiting
            || self
                .last_refresh_attempt
                .is_some_and(|t| t.elapsed() < Duration::from_secs(20))
        {
            return;
        }
        self.begin_refresh();
        if self.refreshing {
            return;
        }
        self.logout_local();
        self.login.open = true;
        self.login.waiting = false;
        self.login.error = Some(msg.to_string());
    }

    pub(super) fn handle_list_error(&mut self, e: String) {
        if e.contains("Нужен вход") {
            self.handle_auth_error(&e);
        }
    }

    pub(super) fn social_line(&self) -> String {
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
