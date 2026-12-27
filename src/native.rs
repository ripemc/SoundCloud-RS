//! Single-window egui integration. All renderers use the same App.
use crate::{app::App, d3d, vulkan};
use anyhow::Result;
use egui::{Context, ViewportBuilder, ViewportCommand, ViewportId};
use std::{sync::Arc, time::Instant};
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

enum Painter {
    Suspended(egui::TexturesDelta),
    D3d(Box<d3d::Painter>),
    Vulkan(Box<vulkan::Painter>),
}

struct Player {
    app: App,
    painter: Painter,
    input: egui_winit::State,
    window: Arc<Window>,
    first: bool,
    minimized_since: Option<Instant>,
}
struct Host {
    player: Option<Player>,
    ctx: Context,
    viewport: ViewportBuilder,
    open_login: bool,
    vulkan: bool,
    route: Option<String>,
    deadline: Option<Instant>,
    frame_limit: Option<Instant>,
    last_draw: Option<Instant>,
    settle_until: Option<Instant>,
    error: Option<anyhow::Error>,
}

pub fn run(
    viewport: ViewportBuilder,
    open_login: bool,
    route: Option<String>,
    vulkan: bool,
) -> Result<()> {
    #[cfg(feature = "playback-bench")]
    if std::env::var_os("SC_TEST_RENDER_ERROR").is_some() {
        anyhow::bail!("injected renderer error");
    }
    let events = EventLoop::<Instant>::with_user_event().build()?;
    let proxy = events.create_proxy();
    let ctx = Context::default();
    ctx.set_request_repaint_callback(move |info| {
        if let Some(at) = Instant::now().checked_add(info.delay) {
            let _ = proxy.send_event(at);
        }
    });
    let mut host = Host {
        player: None,
        ctx,
        viewport,
        open_login,
        vulkan,
        route,
        deadline: None,
        frame_limit: None,
        last_draw: None,
        settle_until: None,
        error: None,
    };
    events.run_app(&mut host)?;
    if let Some(e) = host.error {
        return Err(e);
    }
    Ok(())
}

impl Host {
    fn start(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let ctx = &self.ctx;
        let window = Arc::new(egui_winit::create_window(
            ctx,
            events,
            &self.viewport.clone().with_visible(false),
        )?);
        if let Some(screen) = window.current_monitor() {
            let size = window.outer_size();
            let bounds = screen.size();
            let origin = screen.position();
            window.set_outer_position(winit::dpi::PhysicalPosition::new(
                origin.x + (bounds.width.saturating_sub(size.width) / 2) as i32,
                origin.y + (bounds.height.saturating_sub(size.height) / 2) as i32,
            ));
        }
        #[cfg(feature = "playback-bench")]
        crate::bench::sample("window");
        let painter = if self.vulkan {
            Painter::Vulkan(Box::new(vulkan::Painter::new(&window)?))
        } else {
            Painter::D3d(Box::new(d3d::Painter::new(&window)?))
        };
        #[cfg(feature = "playback-bench")]
        crate::bench::sample(if self.vulkan { "vulkan" } else { "d3d" });
        let input = egui_winit::State::new(
            ctx.clone(),
            ViewportId::ROOT,
            window.as_ref(),
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(4096),
        );
        let mut app = App::new(window.as_ref(), ctx);
        if self.open_login {
            app.open_login();
        }
        if let Some(route) = &self.route {
            app.open_route(route);
        }
        self.player = Some(Player {
            app,
            painter,
            input,
            window,
            first: true,
            minimized_since: None,
        });
        self.render(events)
    }

    fn render(&mut self, events: &ActiveEventLoop) -> Result<()> {
        self.deadline = None;
        let started = Instant::now();
        let Some(p) = &mut self.player else {
            return Ok(());
        };
        let ctx = &self.ctx;
        let window = &p.window;
        let root = ViewportId::ROOT;
        let mut raw = p.input.take_egui_input(window);
        let info = raw.viewports.entry(root).or_default();
        egui_winit::update_viewport_info(info, ctx, window, p.first);
        let mut info = info.clone();
        let hidden = window.is_minimized() == Some(true);
        if hidden && let Painter::D3d(renderer) = &p.painter {
            let since = *p.minimized_since.get_or_insert(started);
            let suspend_at = since + crate::app::BACKGROUND_DELAY;
            if started >= suspend_at {
                // On a failed readback keep the live device. Retry after the next grace period.
                if let Ok(saved) = renderer.snapshot(p.app.background_images()) {
                    p.painter = Painter::Suspended(saved);
                    #[cfg(feature = "playback-bench")]
                    crate::bench::sample("suspended");
                } else {
                    p.minimized_since = Some(started);
                    self.deadline = Some(started + crate::app::BACKGROUND_DELAY);
                }
            } else {
                self.deadline = Some(suspend_at);
            }
        } else if !hidden {
            p.minimized_since = None;
        }
        // Wheel inertia and hover need consecutive UI passes even without keyboard focus.
        if !hidden && raw.events.iter().any(pointer_activity) {
            self.settle_until = Some(started + std::time::Duration::from_millis(450));
        }
        // A logic-only pass can otherwise consume a one-shot repaint request.
        let background =
            !window.has_focus() && !self.settle_until.is_some_and(|until| started < until);
        #[cfg(feature = "playback-bench")]
        let background = if crate::bench::isolate() && crate::bench::scrolling() {
            std::env::var_os("SC_BENCH_BACKGROUND").is_some()
        } else {
            background
        };
        // Keep audio, media keys and end-of-track logic responsive even when
        // the expensive UI pass is deferred until the next background tick.
        let next = background_deadline(
            self.last_draw,
            started,
            background,
            p.app.background_interval(),
        );
        let (platform, commands) = if hidden || next.is_some() {
            if !hidden {
                self.deadline = next;
            }
            let mut out = ctx.run_logic(&raw, |ctx| {
                p.app.run_logic(ctx, window.as_ref(), Some(window))
            });
            (
                out.platform_output,
                out.viewport_commands.remove(&root).unwrap_or_default(),
            )
        } else {
            self.last_draw = Some(started);
            let resume = if let Painter::Suspended(saved) = &mut p.painter {
                let textures = std::mem::take(saved);
                p.painter = Painter::D3d(Box::new(d3d::Painter::new(window)?));
                Some(textures)
            } else {
                None
            };
            let mut out = ctx.run_ui(raw, |ui| {
                p.app.run_logic(ui.ctx(), window.as_ref(), Some(window));
                p.app.draw(ui, window.as_ref());
            });
            #[cfg(feature = "playback-bench")]
            let verify = resume.is_some()
                && crate::bench::isolate()
                && std::env::var_os("SC_BENCH_COVERS").is_some();
            if let Some(mut textures) = resume {
                textures.append(out.textures_delta);
                out.textures_delta = textures;
                let atlas = ctx.fonts(|f| f.image());
                out.textures_delta.set.insert(
                    egui::TextureId::default(),
                    vec![egui::epaint::ImageDelta::full(
                        atlas,
                        egui::TextureOptions::LINEAR,
                    )]
                    .into(),
                );
                #[cfg(feature = "playback-bench")]
                crate::bench::sample("resumed");
            }
            let jobs = ctx.tessellate(out.shapes, out.pixels_per_point);
            let size = window.inner_size().into();
            match &mut p.painter {
                Painter::Suspended(_) => anyhow::bail!("renderer suspended"),
                Painter::D3d(d) => {
                    d.draw(size, out.pixels_per_point, &jobs, out.textures_delta)?;
                    #[cfg(feature = "playback-bench")]
                    if verify {
                        crate::bench::verify_covers(&d.snapshot(p.app.background_images())?)?;
                    }
                }
                Painter::Vulkan(v) => {
                    if v.draw(size, out.pixels_per_point, &jobs, out.textures_delta)? {
                        ctx.request_repaint();
                    }
                    // MAILBOX doesn't block on vblank. Schedule only requested frames,
                    // never spin, and discard missed periods after idle or a stall.
                    self.frame_limit = v.mailbox.then(|| {
                        let mhz = window
                            .current_monitor()
                            .and_then(|m| m.refresh_rate_millihertz())
                            .unwrap_or(60000)
                            .clamp(24000, 360000);
                        let period =
                            std::time::Duration::from_nanos(1_000_000_000_000 / mhz as u64);
                        self.frame_limit
                            .filter(|&t| t <= started && started - t < period / 2)
                            .unwrap_or(started)
                            + period
                    });
                }
            }
            if p.first {
                #[cfg(feature = "playback-bench")]
                crate::bench::sample("present");
                window.set_visible(true);
                if p.app.take_start_minimized() {
                    window.set_minimized(true);
                }
                p.first = false;
            }
            let viewport = out
                .viewport_output
                .remove(&root)
                .ok_or_else(|| anyhow::anyhow!("missing root viewport"))?;
            self.deadline = Instant::now().checked_add(viewport.repaint_delay);
            (out.platform_output, viewport.commands)
        };
        p.input
            .handle_platform_output_with_event_loop(window, events, platform);
        if commands.contains(&ViewportCommand::Close) {
            events.exit();
        }
        egui_winit::process_viewport_commands(ctx, &mut info, commands, window, &mut vec![]);
        Ok(())
    }

    fn fail(&mut self, events: &ActiveEventLoop, e: anyhow::Error) {
        self.error = Some(e);
        events.exit();
    }
}

impl ApplicationHandler<Instant> for Host {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.player.is_none()
            && let Err(e) = self.start(events)
        {
            self.fail(events, e);
        }
    }
    fn user_event(&mut self, _: &ActiveEventLoop, at: Instant) {
        self.deadline = Some(self.deadline.map_or(at, |d| d.min(at)));
    }
    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(p) = &mut self.player else { return };
        if p.window.id() != id {
            return;
        }
        let response = p.input.on_window_event(&p.window, &event);
        match event {
            WindowEvent::Focused(true)
            | WindowEvent::Resized(_)
            | WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::CursorEntered { .. } => {
                if matches!(event, WindowEvent::Resized(_)) {
                    self.settle_until =
                        Some(Instant::now() + std::time::Duration::from_millis(350));
                }
                self.last_draw = None;
                self.frame_limit = None;
                self.deadline = Some(Instant::now());
            }
            WindowEvent::CloseRequested | WindowEvent::Destroyed => events.exit(),
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.render(events) {
                    self.fail(events, e);
                }
            }
            _ if response.repaint => self.deadline = Some(Instant::now()),
            _ => {}
        }
    }
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        if let (Some(limit), Some(deadline)) = (self.frame_limit, self.deadline) {
            self.deadline = Some(deadline.max(limit));
        }
        if self.deadline.is_some_and(|d| d <= Instant::now()) {
            self.deadline = None;
            if let Some(p) = &self.player {
                if p.window.is_minimized() == Some(true) {
                    if let Err(e) = self.render(events) {
                        self.fail(events, e);
                    }
                } else {
                    p.window.request_redraw();
                }
            }
        }
        events.set_control_flow(
            self.deadline
                .map_or(ControlFlow::Wait, ControlFlow::WaitUntil),
        );
    }
    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.player = None;
    }
}

fn pointer_activity(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::PointerMoved(_)
            | egui::Event::PointerButton { .. }
            | egui::Event::MouseWheel { .. }
            | egui::Event::PointerGone
            | egui::Event::Touch { .. }
    )
}

#[test]
fn unfocused_pointer_activity_requires_ui() {
    assert!(pointer_activity(&egui::Event::PointerMoved(
        egui::Pos2::ZERO
    )));
    assert!(pointer_activity(&egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        delta: egui::vec2(0., -50.),
        modifiers: Default::default()
    }));
    assert!(!pointer_activity(&egui::Event::WindowFocused(false)));
}

fn background_deadline(
    last: Option<Instant>,
    now: Instant,
    background: bool,
    interval: std::time::Duration,
) -> Option<Instant> {
    let next = last? + interval;
    (background && now < next).then_some(next)
}

#[test]
fn background_only_defers_draws_before_selected_deadline() {
    use std::time::Duration;
    let t = Instant::now();
    for ms in [33, 200, 1000] {
        let d = Duration::from_millis(ms);
        assert_eq!(background_deadline(None, t, true, d), None);
        assert_eq!(background_deadline(Some(t), t, false, d), None);
        assert_eq!(
            background_deadline(Some(t), t + d - Duration::from_millis(1), true, d),
            Some(t + d)
        );
        assert_eq!(background_deadline(Some(t), t + d, true, d), None);
    }
}
