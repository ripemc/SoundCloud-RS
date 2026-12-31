//! Application construction, persistence, network diagnostics and shutdown.
use super::*;

impl App {
    // Build state separately from window integration and remote startup requests.
    fn initial_state(ctx: &egui::Context, paths: AppPaths) -> Self {
        theme::install(ctx);

        let mut settings = Settings::load(&paths.settings_file());
        let fresh = crate::auth::now_unix() - settings.client_id_at < 7 * 24 * 3600;
        let stored_client_id = settings
            .client_id
            .clone()
            .filter(|id| id.len() >= 20 && id != client_id::LEGACY_CLIENT_ID);
        let client_id = stored_client_id
            .clone()
            .filter(|_| fresh)
            .unwrap_or_else(|| client_id::FALLBACK_CLIENT_ID.to_string());
        if stored_client_id.is_none() {
            settings.client_id = None;
        }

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

        Self {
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
            profile: None,
            home: HomeState::default(),
            now: Default::default(),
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
            prepared: None,
            prefetch_target: None,
            prefetch_pending: false,
            login: LoginUi::default(),
            updates: Default::default(),
            settings_tab: 0,
            settings_open: false,
            surprise: Default::default(),
            net_check: None,
            net_check_running: false,
            net_check_open: false,
            panel_draft: None,
            like_view: None,
            pending_likes: HashMap::new(),
            queue_open: false,
            hotkey_draft: None,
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
            tail: None,
            radio_seq: PlaybackGeneration::default(),
            window_style_applied: false,
            logic_frames: 0,
            taskbar: None,
            smtc: None,
            synced_playing: false,
            synced_track: None,
            synced_pos_ms: 0,
        }
    }
    pub fn new(cc: &impl raw_window_handle::HasWindowHandle, ctx: &egui::Context) -> Self {
        #[cfg(feature = "playback-bench")]
        crate::bench::sample("renderer");
        let mut app = Self::initial_state(ctx, AppPaths::discover());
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
        if let Some(session) = &app.session {
            if session.needs_refresh() {
                app.begin_refresh();
            } else {
                app.backend.me(false);
                app.ensure_likes();
            }
        }

        // Always refresh the web API client id in the background; a stored id
        // may be an old SoundCloud value that only exposes MP3 transcodings
        // which answer 404 for protected tracks.
        app.backend.discover_client_id();

        // Library sections are requested once the initial route is known.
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

    pub(super) fn save_settings(&mut self) {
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

    pub(super) fn start_net_check(&mut self, open: bool) {
        self.net_check_running = true;
        if open {
            self.net_check_open = true;
        }
        self.backend
            .net_check(self.settings.bypass, self.settings.warp);
    }

    pub(super) fn restart_app(&mut self) {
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

#[cfg(test)]
pub(super) fn ui_fixture() -> (PathBuf, egui::Context, App) {
    let root = std::env::temp_dir().join(format!(
        "sc-ui-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let paths = AppPaths::with_root(root.clone());
    Settings {
        warp: false,
        bypass: false,
        ..Settings::default()
    }
    .save(&paths.settings_file())
    .unwrap();
    let ctx = egui::Context::default();
    let app = App::initial_state(&ctx, paths);
    (root, ctx, app)
}

#[test]
fn track_art_opens_large_preview_without_starting_playback() {
    let (root, ctx, mut app) = ui_fixture();
    app.route = Route::Track(42);
    let url = "https://example.invalid/art-large.jpg";
    app.images.insert(
        &ctx,
        url.to_string(),
        egui::ColorImage::filled([8, 8], Color32::WHITE),
    );
    for artwork in [None, Some(url)] {
        app.track_view = Some(TrackView {
            id: 42,
            loading: false,
            error: None,
            data: Some(Rc::new(Track {
                id: 42,
                title: "Example".into(),
                artwork_url: artwork.map(str::to_owned),
                ..Default::default()
            })),
        });
        let pos = egui::pos2(105., 95.);
        for pressed in [None, Some(true), Some(false)] {
            let mut events = vec![egui::Event::PointerMoved(pos)];
            if let Some(pressed) = pressed {
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                });
            }
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1100., 600.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.draw_content(ui),
            );
        }
        assert_eq!(
            app.now.zoom.as_deref(),
            artwork.map(|_| "https://example.invalid/art-t500x500.jpg")
        );
        assert!(app.player.track.is_none());
    }
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn home_scroll_and_player_overlay_preserve_visible_tracks() {
    let (root, ctx, mut app) = ui_fixture();
    let tracks = |base: u64| {
        Rc::new(
            (1..=18)
                .map(|id| Track {
                    id: id + base,
                    title: format!("Row{}", id + base),
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        )
    };
    app.for_you.items = tracks(0);
    app.recs.items = tracks(100);
    app.player.track = Some(Rc::new(Track {
        id: 201,
        title: "Overlay".into(),
        ..Default::default()
    }));
    let mut frame = |section, open, scroll: f32| {
        app.home.section = section;
        app.now.open = open;
        let mut events = vec![egui::Event::PointerMoved(egui::pos2(230., 330.))];
        if scroll != 0. {
            events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                delta: egui::vec2(0., scroll),
                modifiers: Default::default(),
            });
        }
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100., 480.),
                )),
                events,
                predicted_dt: 1. / 30.,
                ..Default::default()
            },
            |ui| app.draw_content(ui),
        );
        out.shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::Shape::Text(t) if s.clip_rect.contains(t.pos) => {
                    Some(t.galley.text().to_owned())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    use HomeSection::*;
    frame(ForYou, false, 0.);
    for _ in 0..15 {
        frame(ForYou, false, -48.);
    }
    for _ in 0..15 {
        frame(ForYou, false, 0.);
    }
    let bottom = frame(ForYou, false, 0.);
    assert!(bottom.iter().any(|t| t == "Row18"), "{bottom:?}");
    let other = frame(Recommendations, false, 0.);
    assert!(other.iter().any(|t| t == "Row110"), "{other:?}");
    let opening = frame(Recommendations, true, 0.);
    assert!(opening.iter().any(|t| t == "Row110"));
    for _ in 0..20 {
        frame(Recommendations, true, 0.);
    }
    let open = frame(Recommendations, true, 0.);
    assert!(
        open.iter().any(|t| t == "Overlay") && !open.iter().any(|t| t == "Row110"),
        "{open:?}"
    );
    for _ in 0..20 {
        frame(Recommendations, false, 0.);
    }
    let restored = frame(Recommendations, false, 0.);
    assert!(restored.iter().any(|t| t == "Row110"), "{restored:?}");
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn play_circle_stays_at_window_center() {
    let (root, ctx, mut app) = ui_fixture();
    for width in [920., 1101., 1280., 1920.] {
        for active in [false, true] {
            app.player.track = active.then(|| {
                Rc::new(Track {
                    id: 42,
                    duration: Some(40_000_000),
                    ..Default::default()
                })
            });
            app.player.position = 39_999.;
            for left in [false, true] {
                app.settings.comments_left = left;
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 600.),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        app.draw_player(ui);
                    },
                );
                output.textures_delta.clear();
                let x = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Circle(c) if c.radius == 19. => Some(c.center.x),
                        _ => None,
                    })
                    .unwrap();
                assert!(
                    (x - width * 0.5).abs() <= 0.5,
                    "{width} {x} {active} {left}"
                );
            }
        }
    }
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn waveform_lifts_controls_and_keeps_seek_linear() {
    let (root, ctx, mut app) = ui_fixture();
    app.settings.player_height = 80.;
    app.player.track = Some(Rc::new(Track {
        id: 42,
        title: "Example".into(),
        duration: Some(200_000),
        ..Default::default()
    }));
    let frame = |app: &mut App, x: f32, y: f32, pressed: Option<bool>| {
        let pos = egui::pos2(x, y);
        let mut events = vec![egui::Event::PointerMoved(pos)];
        if let Some(pressed) = pressed {
            events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
        }
        let mut height = 0.;
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(920., 600.),
                )),
                events,
                predicted_dt: 1. / 30.,
                ..Default::default()
            },
            |ui| height = app.draw_player(ui),
        );
        let text = out
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>();
        (height, text)
    };
    let settle = |app: &mut App, x, y| {
        for _ in 0..15 {
            frame(app, x, y, None);
        }
        frame(app, x, y, None)
    };
    let base = settle(&mut app, 460., 200.).0;
    let raised = settle(&mut app, 460., 565.).0;
    assert!((raised - base - 8.).abs() < 1.);
    assert_eq!(settle(&mut app, 460., 597.).0, raised);
    app.now.set_test_samples(vec![32, 192, 50, 255]);
    let (expanded, labels) = settle(&mut app, 460., 597.);
    assert!((expanded - raised - 34.).abs() < 1., "{expanded} {raised}");
    assert!(labels.iter().any(|t| t == "1:40"), "{labels:?}");
    assert_eq!(settle(&mut app, 460., 565.).0, expanded);
    let wave = ctx
        .read_response(Id::unique("player-progress"))
        .unwrap()
        .rect;
    let caption = ctx.read_response(Id::unique("now-caption")).unwrap().rect;
    assert!(caption.bottom() < wave.top());
    assert!(caption.center().y + 27. < wave.top());
    frame(&mut app, 460., 565., Some(true));
    frame(&mut app, 690., 540., None);
    let preview = app.player.seek_drag.unwrap();
    assert!((preview - 150.).abs() < 0.25, "{preview}");
    frame(&mut app, 690., 540., Some(false));
    assert!(app.player.seek_drag.is_none() && !app.now.open);
    assert_eq!(settle(&mut app, 460., 200.).0, base);
    app.panel_draft = Some([64., 80.]);
    assert_eq!(settle(&mut app, 460., 597.).0, base);
    assert_eq!(app.settings.player_height, 80.);
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn local_settings_surprise() {
    use egui::Key::*;
    let (root, ctx, mut app) = ui_fixture();
    let run = |app: &mut App, keys: &[egui::Key]| {
        let events = keys
            .iter()
            .flat_map(|&key| {
                [true, false].map(move |pressed| egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed,
                    repeat: false,
                    modifiers: Default::default(),
                })
            })
            .collect();
        ctx.run_ui(
            egui::RawInput {
                focused: true,
                events,
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100., 640.),
                )),
                ..Default::default()
            },
            |ui| {
                app.surprise_input(ui.ctx());
                app.draw_content(ui);
                app.draw_settings_window(ui.ctx());
                app.surprise.notice(ui.ctx(), 64.);
            },
        )
    };
    let code = [R, E, D, F, K, L, F];
    let shown = |out: &egui::FullOutput| {
        out.shapes
            .iter()
            .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="Успешно"))
    };
    assert!(!shown(&run(&mut app, &code)));
    app.settings_open = true;
    assert!(!shown(&run(&mut app, &code[..3])));
    app.settings_open = false;
    run(&mut app, &[]);
    app.settings_open = true;
    assert!(!shown(&run(&mut app, &code[3..])));
    let on = run(&mut app, &code);
    std::thread::sleep(Duration::from_millis(55));
    assert!(shown(&run(&mut app, &[])));
    assert!(
        on.textures_delta
            .set
            .iter()
            .any(|(_, delta)| delta.iter().any(|change| change.image.size() == [736, 920]))
    );
    app.surprise.release();
    assert!(
        run(&mut app, &[])
            .textures_delta
            .set
            .iter()
            .any(|(_, d)| d.iter().any(|change| change.image.size() == [736, 920]))
    );
    let off = run(&mut app, &code);
    assert!(!off.textures_delta.free.is_empty());
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}
