//! Application state, native/eframe entry points and coordination of each frame.
mod auth;
mod clipboard;
mod events;
mod hotkeys;
mod library;
mod lifecycle;
mod navigation;
mod notifications;
mod playback;
mod rank;
mod reactions;
mod recommendations;
mod scheduler;
mod search;
mod state;
mod subscriptions;
mod ui;
mod updates;

use navigation::{HomeSection, Route};
use notifications::{Toast, ToastKind};
use playback::PlaybackGeneration;
use rank::Hit;
pub(crate) use scheduler::BACKGROUND_DELAY;
use scheduler::frame_delay;
use state::*;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Frame, Id, Layout, Margin, Rect, Response, RichText,
    ScrollArea, Sense, Stroke, Ui, Vec2,
};

use crate::api::ApiClient;
use crate::audio::AudioEngine;
use crate::auth::Session;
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

        self.ensure_visible_library(&ctx);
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
