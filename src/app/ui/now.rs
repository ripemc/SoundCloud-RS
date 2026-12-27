use super::*;
use serde::Deserialize;

#[derive(Default, Deserialize)]
struct Comment {
    id: u64,
    body: String,
    #[serde(default)]
    timestamp: Option<u64>,
    created_at: String,
    #[serde(default)]
    likes_count: Option<u64>,
    user: Option<Author>,
}
#[derive(Deserialize)]
struct Author {
    #[serde(default)]
    id: u64,
    #[serde(default)]
    avatar_url: Option<String>,
    username: String,
}
impl Comment {
    fn profile(&self) -> Option<User> {
        let a = self.user.as_ref().filter(|a| a.id != 0)?;
        Some(User {
            id: a.id,
            username: a.username.clone(),
            avatar_url: a.avatar_url.clone(),
            ..Default::default()
        })
    }
    fn author_link(&self, ui: &mut Ui, open: &mut Option<User>) {
        let name = RichText::new(theme::display_text(self.author())).font(theme::semibold(14.));
        if self.user.as_ref().is_some_and(|a| a.id != 0) {
            if ui
                .add(
                    egui::Label::new(name.color(theme::ACCENT))
                        .truncate()
                        .sense(Sense::click()),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                *open = self.profile();
            }
        } else {
            ui.label(name);
        }
    }
    fn author(&self) -> &str {
        self.user.as_ref().map_or("SoundCloud", |u| &u.username)
    }
}
#[derive(Deserialize)]
struct Wave {
    height: f32,
    samples: Vec<f32>,
}
impl Wave {
    fn normalize(mut self) -> anyhow::Result<Vec<u8>> {
        anyhow::ensure!(
            self.height > 0. && !self.samples.is_empty() && self.samples.len() <= 16384
        );
        Ok(self
            .samples
            .drain(..)
            .map(|v| ((v / self.height).clamp(0., 1.) * 255.) as u8)
            .collect())
    }
}
async fn load_wave(api: &ApiClient, id: u64, url: Option<String>) -> anyhow::Result<Vec<u8>> {
    let url = match url {
        Some(url) => url,
        None => api
            .track(id)
            .await?
            .waveform_url
            .ok_or_else(|| anyhow::anyhow!("no waveform"))?
            .into_string(),
    };
    let parsed = url::Url::parse(&url)?;
    anyhow::ensure!(parsed.host_str() == Some("wave.sndcdn.com") && parsed.scheme() == "https");
    serde_json::from_slice::<Wave>(&api.fetch_bytes(&url, 256 * 1024).await?)?.normalize()
}
async fn comment_page(
    api: &ApiClient,
    id: u64,
    next: Option<String>,
) -> anyhow::Result<Collection<Comment>> {
    if let Some(url) = next {
        api.get_json_url(&url).await
    } else {
        api.get_json(
            &format!("/tracks/{id}/comments"),
            &[
                ("limit", "100".into()),
                ("threaded", "0".into()),
                ("linked_partitioning", "1".into()),
            ],
        )
        .await
    }
}
enum Reply {
    Wave(Vec<u8>),
    Page(Result<Collection<Comment>, String>),
}
#[derive(Default, Copy, Clone, PartialEq)]
enum Order {
    #[default]
    Time,
    Early,
    Popular,
}
#[derive(Default)]
pub(in crate::app) struct Now {
    pub(in crate::app) open: bool,
    pub(in crate::app) zoom: Option<String>,
    art: Option<Art>,
    id: u64,
    wave: Vec<u8>,
    rows: Vec<Comment>,
    pub(in crate::app) caption: Caption,
    tint: Option<HeroTint>,
    switched: Option<Instant>,
    order: Order,
    indices: Vec<usize>,
    next: Option<String>,
    error: Option<String>,
    pub(in crate::app) show: bool,
    tx: Option<crossbeam_channel::Sender<Reply>>,
    rx: Option<Receiver<Reply>>,
    tasks: Vec<tokio::task::AbortHandle>,
    loading: bool,
}
struct Art {
    url: String,
    texture: Option<egui::TextureHandle>,
    rx: Receiver<egui::ColorImage>,
    job: tokio::task::AbortHandle,
}
impl Drop for Art {
    fn drop(&mut self) {
        self.job.abort();
    }
}
impl Drop for Now {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}
impl Now {
    fn switch_track(&mut self, id: u64) {
        if self.id == id {
            return;
        }
        let open = self.open && id != 0;
        let mut next = Self::default();
        next.id = id;
        next.open = open;
        next.show = self.show;
        next.order = self.order;
        next.zoom = self.zoom.take();
        next.tint = self.tint.take();
        next.switched = open.then(Instant::now);
        *self = next;
    }
    fn shown_comment(&self) -> Option<&Comment> {
        let id = self.caption.shown?;
        self.rows.iter().find(|c| c.id == id)
    }
    pub(in crate::app) fn release_art(&mut self) {
        self.art = None;
    }
    pub(in crate::app) fn recover(&mut self) {
        if self.error.is_some() || self.wave.is_empty() {
            for task in self.tasks.drain(..) {
                task.abort();
            }
            self.tx = None;
            self.rx = None;
            self.loading = false;
        }
    }
    fn sort(&mut self) {
        if self.order == Order::Popular && !self.popularity() {
            self.order = Order::Time;
        }
        self.indices.clear();
        self.indices.extend(0..self.rows.len());
        self.indices.sort_unstable_by(|&a, &b| {
            let (a, b) = (&self.rows[a], &self.rows[b]);
            match self.order {
                Order::Time => a
                    .timestamp
                    .unwrap_or(u64::MAX)
                    .cmp(&b.timestamp.unwrap_or(u64::MAX)),
                Order::Early => a.created_at.cmp(&b.created_at),
                Order::Popular => b.likes_count.cmp(&a.likes_count),
            }
            .then(a.id.cmp(&b.id))
        });
    }
    fn popularity(&self) -> bool {
        !self.rows.is_empty() && self.rows.iter().all(|v| v.likes_count.is_some())
    }
    fn current(&self, ms: u64) -> Option<&Comment> {
        let i = self
            .rows
            .partition_point(|v| v.timestamp.is_some_and(|t| t <= ms));
        self.rows
            .get(i.checked_sub(1)?)
            .filter(|v| ms - v.timestamp.unwrap_or(0) < 5500)
    }
}
fn envelope(samples: &[u8], x: f32) -> f32 {
    if samples.is_empty() {
        return 0.;
    }
    let p = x.clamp(0., 1.) * (samples.len() - 1) as f32;
    let i = p as usize;
    egui::lerp(
        samples[i] as f32..=samples[(i + 1).min(samples.len() - 1)] as f32,
        p.fract(),
    ) / 255.
}
impl App {
    fn load_comments(&mut self, ctx: &egui::Context, tx: crossbeam_channel::Sender<Reply>) {
        let api = self.api.session_snapshot();
        let id = self.now.id;
        self.now.loading = true;
        self.now.error = None;
        let next = self.now.next.clone();
        let ctx = ctx.clone();
        self.now.tasks.retain(|t| !t.is_finished());
        self.now.tasks.push(
            self.backend
                .update_runtime()
                .spawn(async move {
                    let result = comment_page(&api, id, next).await;
                    let _ = tx.send(Reply::Page(
                        result.map_err(|e| crate::backend::human_error(&e)),
                    ));
                    ctx.request_repaint();
                })
                .abort_handle(),
        );
    }
    pub(in crate::app) fn sync_now(&mut self, ctx: &egui::Context) {
        let id = self.player.track.as_ref().map_or(0, |t| t.id);
        self.now.switch_track(id);
        if id == 0 {
            return;
        }
        if ctx.input(|i| i.viewport().minimized == Some(true)) {
            return;
        }
        if self.now.rx.is_none() && !self.player.loading && self.audio.is_active() {
            let (tx, rx) = crossbeam_channel::unbounded();
            self.now.rx = Some(rx);
            self.now.tx = Some(tx.clone());
            if self.now.rows.is_empty() || self.now.error.is_some() {
                self.load_comments(ctx, tx.clone());
            }
            if !self.now.wave.is_empty() {
                return;
            }
            let api = self.api.session_snapshot();
            let url = self
                .player
                .track
                .as_ref()
                .and_then(|t| t.waveform_url.as_deref())
                .map(str::to_owned);
            let ctx = ctx.clone();
            self.now.tasks.push(
                self.backend
                    .update_runtime()
                    .spawn(async move {
                        if let Ok(wave) = load_wave(&api, id, url).await {
                            let _ = tx.send(Reply::Wave(wave));
                            ctx.request_repaint();
                        }
                    })
                    .abort_handle(),
            );
        }
        while let Some(msg) = self.now.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            match msg {
                Reply::Wave(wave) => self.now.wave = wave,
                Reply::Page(page) => {
                    self.now.loading = false;
                    match page {
                        Err(e) => self.now.error = Some(e),
                        Ok(page) => {
                            let mut seen: HashSet<_> = self.now.rows.iter().map(|r| r.id).collect();
                            let before = self.now.rows.len();
                            self.now
                                .rows
                                .extend(page.collection.into_iter().filter(|r| seen.insert(r.id)));
                            self.now.next = page.next_href.filter(|url| {
                                Some(url) != self.now.next.as_ref() && self.now.rows.len() > before
                            });
                            self.now
                                .rows
                                .sort_unstable_by_key(|r| r.timestamp.unwrap_or(u64::MAX));
                            self.now.sort();
                        }
                    }
                }
            }
        }
    }
    pub(super) fn hover_wave(&self, ui: &Ui, bar: Rect, t: f32, x: f32) {
        let wave = &self.now.wave;
        if wave.is_empty() {
            return;
        }
        let painter = ui.painter();
        let count = (bar.width() / 3.).clamp(1., 800.) as usize;
        let y = bar.bottom() - 10.;
        for i in 0..count {
            let f = (i as f32 + 0.5) / count as f32;
            let px = bar.left() + bar.width() * f;
            let lo = i * wave.len() / count;
            let hi = ((i + 1) * wave.len() / count).max(lo + 1);
            let peak = wave[lo..hi].iter().copied().max().unwrap_or_default() as f32 / 255.;
            let height = (2. + peak * (bar.height() * 0.22).clamp(8., 24.)) * t;
            let color = if px <= x { theme::ACCENT } else { theme::TEXT };
            painter.line_segment(
                [egui::pos2(px, y), egui::pos2(px, y - height)],
                Stroke::new(2., color.gamma_multiply(0.82 * t)),
            );
        }
    }
    fn large_art(&mut self, ui: &Ui, url: &str) -> Option<egui::TextureHandle> {
        if self.now.art.as_ref().is_none_or(|a| a.url != url) {
            let ctx = ui.ctx().clone();
            let api = self.api.clone();
            let link = url.to_string();
            let (tx, rx) = crossbeam_channel::bounded(1);
            let job = self
                .backend
                .update_runtime()
                .spawn(async move {
                    if let Ok(image) = crate::backend::player_art(&api, &link).await {
                        let _ = tx.send(image);
                        ctx.request_repaint();
                    }
                })
                .abort_handle();
            self.now.art = Some(Art {
                url: url.into(),
                texture: None,
                rx,
                job,
            });
        }
        let art = self.now.art.as_mut()?;
        if let Ok(image) = art.rx.try_recv() {
            art.texture = Some(ui.ctx().load_texture(
                "player-art",
                image,
                egui::TextureOptions::LINEAR,
            ));
        }
        art.texture.clone()
    }
    pub(super) fn draw_caption(&mut self, ui: &mut Ui, row: Rect) {
        let ms = (self.player.position * 1000.) as u64;
        let candidate = self.now.current(ms).map(|c| c.id);
        self.now
            .caption
            .select(ms, candidate, self.settings.comment_interval_ms);
        let comment = self.now.shown_comment();
        let hit = ui
            .interact(row, Id::unique("now-caption"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let label = comment.map_or_else(
            || "Комментарии".to_string(),
            |c| format!("{}  ·  {}", c.author(), c.body.replace(['\r', '\n'], " ")),
        );
        let p = ui.painter();
        p.rect_filled(
            row,
            14.,
            if hit.hovered() {
                theme::SURFACE_3
            } else {
                theme::SURFACE_2
            },
        );
        let mut job = egui::text::LayoutJob::simple(
            theme::display_text(&label),
            theme::semibold(12.),
            if comment.is_some() {
                theme::TEXT
            } else {
                theme::MUTED
            },
            (row.width() - 36.).max(1.),
        );
        job.wrap.max_rows = 2;
        job.wrap.overflow_character = Some('…');
        let g = ui.fonts_mut(|f| f.layout_job(job));
        let origin = row.left_center() + egui::vec2(11., -g.size().y * 0.5);
        let over_name = comment.is_some_and(|c| {
            c.user.as_ref().is_some_and(|a| a.id != 0)
                && ui.input(|i| i.pointer.hover_pos()).is_some_and(|pos| {
                    Rect::from_min_size(origin, g.size()).contains(pos)
                        && g.cursor_from_pos(pos - origin).index.0
                            < theme::display_text(c.author()).chars().count()
                })
        });
        p.with_clip_rect(row.intersect(ui.clip_rect()))
            .galley(origin, g, theme::TEXT);
        p.text(
            row.right_center() - egui::vec2(13., 0.),
            Align2::CENTER_CENTER,
            icons::CARET_RIGHT,
            FontId::proportional(14.),
            theme::ACCENT,
        );
        if over_name {
            if hit.clicked()
                && let Some(user) = comment.and_then(Comment::profile)
            {
                self.navigate(Route::User(user));
            }
            hit.on_hover_text("Открыть профиль");
        } else {
            let clicked = hit.clicked();
            if comment.is_some() {
                hit.on_hover_text(label);
            }
            self.now.show |= clicked;
        }
    }
    pub(super) fn now_reveal(&mut self, ui: &Ui) -> f32 {
        if self.now.open
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
            && !self.now.show
            && self.now.zoom.is_none()
            && !self.settings_open
            && !self.queue_open
        {
            self.now.open = false;
        }
        let reveal = ui
            .ctx()
            .animate_bool_with_time(Id::unique("now-panel"), self.now.open, 0.36);
        if reveal <= 0. && self.now.zoom.is_none() {
            self.now.art = None;
        }
        if self.player.track.is_some() {
            reveal
        } else {
            0.
        }
    }
    pub(super) fn now_panel(&mut self, ui: &mut Ui, reveal: f32, panel_edge: f32) {
        let Some(track) = self.player.track.clone() else {
            return;
        };
        let (panel, clip) =
            player_view::slide_bounds(ui.max_rect(), ui.clip_rect(), panel_edge, reveal);
        let mut layer = ui.new_child(egui::UiBuilder::new().id_salt("now-layer").max_rect(panel));
        layer.set_clip_rect(clip);
        let ui = &mut layer;
        let pos = self.player.seek_drag.unwrap_or(self.player.position) as f32
            / track.duration().as_secs_f32().max(1.);
        let wave = &self.now.wave;
        let tint = track
            .cover_url()
            .and_then(|url| self.images.tint(url))
            .unwrap_or_else(|| self.now.tint.as_ref().map_or(theme::ACCENT, |v| v.to));
        let now = Instant::now();
        let sweep = self.now.tint.get_or_insert_with(|| HeroTint {
            track: track.id,
            from: [theme::SURFACE; 33],
            to: tint,
            start: now,
        });
        if sweep.track != track.id || sweep.to != tint {
            sweep.change(track.id, tint, now);
        }
        let progress = now.duration_since(sweep.start).as_secs_f32() / showcase::SWEEP;
        showcase::gradient(ui, panel, sweep, progress);
        let tint = sweep.at(0.5, progress);
        let enter = self
            .now
            .switched
            .map_or(1., |start| (start.elapsed().as_secs_f32() / 0.46).min(1.));
        if progress < 1. || enter < 1. {
            ui.ctx().request_repaint();
        }
        let p = ui.painter().clone();
        let intensity = envelope(wave, pos);
        let bass = self.audio.bass().unwrap_or(intensity);
        let pulse = ui
            .ctx()
            .animate_value_with_time(Id::unique("bass-pulse"), bass, 0.085);
        // A radial glow uses a single small mesh, independent of resolution.
        let mut glow = egui::Mesh::default();
        glow.colored_vertex(panel.center(), tint.gamma_multiply(0.18 + pulse * 0.50));
        for i in 0..=48 {
            let angle = i as f32 * std::f32::consts::TAU / 48.;
            glow.colored_vertex(
                panel.center()
                    + egui::vec2(
                        angle.cos() * panel.width() * 0.49,
                        angle.sin() * panel.height() * 0.49,
                    ),
                Color32::TRANSPARENT,
            );
            if i > 0 {
                glow.add_triangle(0, i, i + 1);
            }
        }
        p.add(egui::Shape::mesh(glow));
        for n in 0..72 {
            let f = (n as f32 + 0.5) / 72.;
            let level = envelope(wave, pos + (f - 0.5) * 0.032);
            let h = level * panel.height() * (0.40 + intensity * 0.19 + pulse * 0.19);
            let rect = Rect::from_center_size(
                egui::pos2(panel.left() + panel.width() * f, panel.center().y),
                egui::vec2(panel.width() / 105., h),
            );
            if h > 2. {
                p.rect_filled(rect, 6., tint.gamma_multiply(0.32));
            }
        }
        let offset = (1. - enter).powi(3);
        let layout = player_view::Layout::new(panel);
        let cover = layout.artwork(pulse, offset);
        let mut content = ui.new_child(egui::UiBuilder::new().max_rect(panel));
        content.multiply_opacity(1. - offset);
        let ui = &mut content;
        let p = ui.painter().clone();
        p.rect_filled(
            cover.expand(3. + pulse * 9.),
            25.,
            tint.gamma_multiply(0.08 + 0.17 * pulse),
        );
        let url = track.cover_url().map(upgrade_art_url);
        if let Some(texture) = url.as_deref().and_then(|u| self.large_art(ui, u)) {
            egui::Image::new(egui::load::SizedTexture::new(texture.id(), cover.size()))
                .corner_radius(18)
                .paint_at(ui, cover);
        } else {
            self.draw_cover_at(ui, cover, track.cover_url(), 18);
        }
        if ui
            .interact(cover, Id::unique("zoom-track"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            self.now.zoom = url;
        }
        layout.metadata(ui, track.title(), track.artist(), offset);
        let ui = &mut layer;
        let p = ui.painter().clone();
        let close =
            Rect::from_center_size(panel.right_top() + egui::vec2(-30., 30.), Vec2::splat(38.));
        p.text(
            close.center(),
            Align2::CENTER_CENTER,
            icons::X,
            FontId::proportional(20.),
            theme::TEXT,
        );
        if ui
            .interact(close, Id::unique("close-now"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            self.now.open = false;
        }
    }
}

impl App {
    pub(in crate::app) fn draw_now_windows(&mut self, ctx: &egui::Context) {
        if let Some(url) = self.now.zoom.clone() {
            let size = (ctx.content_rect().height() - 110.)
                .min(ctx.content_rect().width() - 110.)
                .clamp(120., 640.);
            let modal = egui::Modal::new(Id::unique("zoom-art"))
                .frame(Frame::NONE)
                .show(ctx, |ui| {
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
                    let t = modal_progress(ui);
                    let area = Rect::from_center_size(r.center(), r.size() * (0.78 + 0.22 * t));
                    if let Some(tex) = self.large_art(ui, &url) {
                        egui::Image::new(egui::load::SizedTexture::new(tex.id(), area.size()))
                            .rotate((1. - t) * -0.085, egui::vec2(0.5, 0.5))
                            .paint_at(ui, area);
                    } else {
                        self.draw_cover_at(ui, area, Some(&url), 14);
                    }
                    resp.clicked()
                });
            if modal.inner || modal.should_close() {
                self.now.zoom = None;
            }
        }
        if !self.now.show {
            return;
        }
        let mut close = false;
        let mut seek = None;
        let mut more = false;
        let mut profile = None;
        let modal = egui::Modal::new(Id::unique("timed-comments"))
            .frame(theme::card().inner_margin(20).corner_radius(18))
            .show(ctx, |ui| {
                modal_progress(ui);
                ui.set_width((ctx.content_rect().width() - 90.).clamp(260., 640.));
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Комментарии")
                            .font(theme::bold(21.))
                            .color(theme::TEXT),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = icon_button(ui, icons::X, 16., theme::MUTED).clicked();
                    });
                });
                ui.add_space(10.);
                ui.horizontal(|ui| {
                    for (sort, name) in [
                        (Order::Time, "По времени трека"),
                        (Order::Early, "Самые ранние"),
                        (Order::Popular, "Популярные"),
                    ] {
                        if sort == Order::Popular && !self.now.popularity() {
                            continue;
                        }
                        if pill_button(
                            ui,
                            150.,
                            32.,
                            None,
                            name,
                            if self.now.order == sort {
                                theme::ACCENT
                            } else {
                                theme::SURFACE_2
                            },
                            theme::TEXT,
                            None,
                        )
                        .clicked()
                        {
                            self.now.order = sort;
                            self.now.sort();
                        }
                    }
                });
                ui.add_space(10.);
                if let Some(c) = self.now.shown_comment() {
                    Frame::NONE
                        .fill(theme::SURFACE_2)
                        .corner_radius(12)
                        .inner_margin(10)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.colored_label(theme::MUTED, "Сейчас");
                                if let Some(ms) = c.timestamp {
                                    ui.colored_label(
                                        theme::ACCENT,
                                        format_duration(Duration::from_millis(ms)),
                                    );
                                }
                                c.author_link(ui, &mut profile);
                            });
                            let mut body = egui::text::LayoutJob::simple(
                                theme::display_text(&c.body),
                                theme::semibold(14.),
                                theme::TEXT,
                                ui.available_width(),
                            );
                            body.wrap.max_rows = 2;
                            body.wrap.overflow_character = Some('…');
                            ui.label(body).on_hover_text(&c.body);
                        });
                    ui.add_space(10.);
                }
                ScrollArea::vertical()
                    .id_salt(("comments", self.now.id, self.now.order as u8))
                    .max_height(
                        (ctx.content_rect().height() * 0.55)
                            .min((ctx.content_rect().height() - 270.).max(80.)),
                    )
                    .show(ui, |ui| {
                        for &i in &self.now.indices {
                            let c = &self.now.rows[i];
                            ui.horizontal(|ui| {
                                if let Some(ms) = c.timestamp
                                    && ui
                                        .link(
                                            RichText::new(format_duration(Duration::from_millis(
                                                ms,
                                            )))
                                            .color(theme::ACCENT),
                                        )
                                        .clicked()
                                {
                                    seek = Some(ms);
                                }
                                c.author_link(ui, &mut profile);
                                ui.colored_label(
                                    theme::MUTED,
                                    c.created_at.get(..10).unwrap_or_default(),
                                );
                                if let Some(n) = c.likes_count {
                                    ui.colored_label(
                                        theme::MUTED,
                                        format!("{} {}", icons::HEART, n),
                                    );
                                }
                            });
                            ui.label(
                                egui::RichText::new(theme::display_text(&c.body))
                                    .color(theme::TEXT),
                            );
                            ui.add_space(10.);
                        }
                        if self.now.loading {
                            ui.spinner();
                        } else if let Some(e) = &self.now.error {
                            ui.colored_label(theme::MUTED, e);
                            more = ui.link("Повторить").clicked();
                        } else if self.now.next.is_some() {
                            more = ui.link("Загрузить ещё").clicked();
                        } else if self.now.rows.is_empty() {
                            ui.label("Комментариев пока нет");
                        }
                    });
            });
        if more && let Some(tx) = self.now.tx.clone() {
            self.load_comments(ctx, tx);
        }
        if let Some(ms) = seek {
            self.seek_to(Duration::from_millis(ms).as_secs_f64());
            close = true;
        }
        if let Some(user) = profile {
            self.navigate(Route::User(user));
            close = true;
        }
        if close || modal.should_close() {
            self.now.show = false;
        }
    }
}

// Restart only after a frame in which this window was absent.
pub(super) fn modal_progress(ui: &mut Ui) -> f32 {
    let id = ui.scope_id().with("modal-motion");
    let frame = ui.ctx().cumulative_frame_nr();
    let now = ui.input(|i| i.time);
    let start = ui.ctx().data_mut(|d| {
        let start = d
            .get_temp::<(u64, f64)>(id)
            .filter(|(f, _)| frame <= f + 1)
            .map_or(now, |(_, start)| start);
        d.insert_temp(id, (frame, start));
        start
    });
    let t = 1. - (1. - ((now - start) as f32 / 0.22).clamp(0., 1.)).powi(3);
    if t < 1. {
        ui.multiply_opacity(0.15 + 0.85 * t);
        ui.ctx().request_repaint();
    }
    t
}
#[test]
fn wave_uses_samples_without_synthetic_fallback() {
    let wave = Wave {
        height: 140.,
        samples: vec![0., 140., 0.],
    }
    .normalize()
    .unwrap();
    assert_eq!(envelope(&wave, 0.5), 1.);
    assert_eq!(envelope(&wave, 0.25), 0.5);
    assert_eq!(envelope(&[], 0.1), 0.);
}
#[test]
fn timed_comments_hide_missing_popularity() {
    let mut n = Now::default();
    n.rows = vec![
        Comment {
            timestamp: Some(500),
            created_at: "2026".into(),
            ..Default::default()
        },
        Comment {
            timestamp: Some(800),
            created_at: "2025".into(),
            ..Default::default()
        },
    ];
    assert!(n.current(499).is_none());
    assert_eq!(n.current(810).unwrap().timestamp, Some(800));
    assert!(n.current(8000).is_none());
    n.order = Order::Popular;
    n.sort();
    assert!(n.order == Order::Time);
    n.order = Order::Early;
    n.sort();
    assert_eq!(n.indices, [1, 0]);
    n.rows[0].likes_count = Some(1);
    n.rows[1].likes_count = Some(2);
    n.order = Order::Popular;
    n.sort();
    assert_eq!(n.indices, [1, 0]);
}

#[tokio::test]
#[ignore = "reads only public waveform and comment metadata"]
async fn public_player_metadata() {
    let api = ApiClient::new(crate::client_id::FALLBACK_CLIENT_ID.into(), false, None).unwrap();
    let id = 1955170327;
    let (wave, page) = tokio::join!(load_wave(&api, id, None), comment_page(&api, id, None));
    let wave = wave.expect("wave");
    let comments = page.expect("comments").collection;
    assert!(wave.len() > 10 && wave.iter().any(|&v| v > 0));
    assert!(comments.iter().any(|c| c.timestamp.is_some()));
    println!(
        "samples={}, comments={}, rated={}",
        wave.len(),
        comments.len(),
        comments.iter().filter(|v| v.likes_count.is_some()).count()
    );
}

#[derive(Default)]
pub(in crate::app) struct Caption {
    shown: Option<u64>,
    since: u64,
    last: u64,
}
impl Caption {
    fn select(&mut self, ms: u64, candidate: Option<u64>, interval: u32) -> Option<u64> {
        if ms < self.last || ms.saturating_sub(self.last) > 1500 {
            self.shown = None;
        }
        self.last = ms;
        if candidate != self.shown
            && (self.shown.is_none() || ms.saturating_sub(self.since) >= u64::from(interval))
        {
            self.since = ms;
            self.shown = candidate;
        }
        self.shown
    }
}
#[test]
fn captions_follow_playback_and_seek() {
    let mut c = Caption::default();
    assert_eq!(c.select(100, Some(1), 3000), Some(1));
    assert_eq!(c.select(1200, Some(2), 3000), Some(1));
    assert_eq!(c.select(2400, Some(3), 3000), Some(1));
    assert_eq!(c.select(3100, Some(4), 3000), Some(4));
    assert_eq!(c.select(3101, Some(5), 0), Some(5));
    assert_eq!(c.select(200, Some(1), 3000), Some(1));
    assert_eq!(c.select(60000, None, 3000), None);
}

#[test]
fn comment_window_tracks_song_without_stale_caption() {
    let mut now = Now::default();
    now.switch_track(1);
    now.show = true;
    now.order = Order::Early;
    now.rows.push(
        serde_json::from_str(
            r#"{"id":42,"created_at":"2026","body":"ok","user":{"id":7,"username":"artist"}}"#,
        )
        .unwrap(),
    );
    now.caption.select(20, Some(42), 3000);
    assert_eq!(now.shown_comment().unwrap().profile().unwrap().id, 7);
    now.switch_track(2);
    assert!(
        now.show
            && now.order == Order::Early
            && now.rows.is_empty()
            && now.shown_comment().is_none()
    );
}
