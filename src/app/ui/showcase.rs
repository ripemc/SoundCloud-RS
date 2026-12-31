use super::*;

pub(super) fn fade(ui: &mut Ui, start: Option<Instant>) {
    if let Some(t) = start {
        let progress = t.elapsed().as_secs_f32() / 0.18;
        if progress < 1. {
            ui.multiply_opacity(1. - 0.45 * (1. - progress).powi(2));
            ui.ctx().request_repaint();
        }
    }
}

pub(super) const SWEEP: f32 = 1.15;
fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn distance(x: f32, y: f32) -> f32 {
    0.65 * x + 0.35 * y
}
fn reveal(x: f32, y: f32, t: f32) -> f32 {
    smooth((1.85 * (0.7 * t + 0.3 * smooth(t)) - distance(x, y)) / 0.85)
}

// Store only samples across the diagonal, including a partially completed wave.
impl HeroTint {
    pub(super) fn at(&self, d: f32, t: f32) -> Color32 {
        if t >= 1. {
            return self.to;
        }
        let x = d.clamp(0., 1.) * 32.;
        let i = (x as usize).min(31);
        let old = self.from[i].lerp_to_gamma(self.from[i + 1], x - i as f32);
        old.lerp_to_gamma(self.to, reveal(d, d, t))
    }
    pub(super) fn change(&mut self, track: u64, to: Color32, now: Instant) {
        let t = now.duration_since(self.start).as_secs_f32() / SWEEP;
        self.from = std::array::from_fn(|i| self.at(i as f32 / 32., t));
        self.to = to;
        self.track = track;
        self.start = now;
    }
}
#[test]
fn interrupted_wave_keeps_visible_colors() {
    let start = Instant::now();
    let mut h = HeroTint {
        track: 1,
        start,
        from: [theme::ACCENT; 33],
        to: Color32::GRAY,
    };
    let old = h.at(0.5, 0.5);
    assert_ne!(old, theme::ACCENT);
    assert_ne!(old, Color32::GRAY);
    h.change(
        2,
        Color32::BLUE,
        start + std::time::Duration::from_secs_f32(SWEEP / 2.),
    );
    assert_eq!(h.at(0.5, 0.), old);
    assert_eq!(h.at(1., 1.), Color32::BLUE);
}

fn hero_count(len: usize) -> usize {
    len.div_ceil(2).min(8)
}

#[test]
fn short_feeds_keep_music_for_the_list() {
    assert_eq!(hero_count(0), 0);
    assert_eq!(hero_count(1), 1);
    assert_eq!(hero_count(4), 2);
    assert_eq!(hero_count(20), 8);
}

pub(super) fn hero_arrow(ui: &Ui, id: Id, center: egui::Pos2, left: bool) -> bool {
    let resp = ui
        .interact(
            Rect::from_center_size(center, egui::vec2(40., 68.)),
            id,
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui
        .ctx()
        .animate_bool_with_time(id.with("hover"), resp.hovered(), 0.22);
    if hover > 0. {
        let mut mesh = egui::Mesh::default();
        // Fade back to transparent on both sides to avoid a hard vertical seam.
        for i in 0..=8 {
            let y = i as f32 / 4. - 1.;
            for x in [-1_f32, -0.5, 0., 0.5, 1.] {
                let alpha = (1. - y * y).powi(2) * (1. - x * x).powi(2) * (115. * hover);
                mesh.colored_vertex(
                    center + egui::vec2(x * 20., y * 46.),
                    Color32::from_black_alpha(alpha as u8),
                );
            }
            if i > 0 {
                let a = 5 * (i - 1);
                for j in a..a + 4 {
                    mesh.add_triangle(j, j + 1, j + 5);
                    mesh.add_triangle(j + 1, j + 5, j + 6);
                }
            }
        }
        ui.painter().add(egui::Shape::mesh(mesh));
    }
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        if left {
            icons::CARET_LEFT
        } else {
            icons::CARET_RIGHT
        },
        FontId::proportional(21.),
        Color32::from_white_alpha((180. + 75. * hover) as u8),
    );
    resp.clicked()
}

#[test]
fn reveal_starts_at_top_left_and_reaches_every_corner() {
    assert_eq!(reveal(0., 0., 0.), 0.);
    assert!(reveal(0., 0., 0.2) > 0.);
    assert_eq!(reveal(0., 1., 0.2), 0.);
    assert_eq!(reveal(1., 0., 0.2), 0.);
    assert_eq!(reveal(1., 1., 1.), 1.);
}

// Vertical strips follow the rounded silhouette without an offscreen texture.
pub(super) fn gradient(ui: &Ui, r: Rect, wave: &HeroTint, t: f32) {
    let mut mesh = egui::Mesh::default();
    let radius = 17.;
    for i in 0..=64 {
        let dx = match i {
            0..=8 => radius * (i as f32 / 8.).powi(2),
            56..=64 => r.width() - radius * ((64 - i) as f32 / 8.).powi(2),
            _ => radius + (r.width() - 2. * radius) * (i - 8) as f32 / 48.,
        };
        let x = dx / r.width();
        let d = (radius - dx.min(r.width() - dx)).max(0.);
        let inset = radius - (radius * radius - d * d).max(0.).sqrt();
        for y in [inset, r.height() * 0.45, r.height() - inset] {
            let v = y / r.height();
            let d = distance(x, v);
            let c = wave.at(d, t);
            let light = 0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32;
            let color =
                theme::SURFACE.lerp_to_gamma(c, (107. / light.max(1.)).min(1.) * (1. - 0.94 * d));
            mesh.colored_vertex(r.min + egui::vec2(dx, y), color);
        }
        if i > 0 {
            let a = (i - 1) * 3;
            for j in [a, a + 1] {
                mesh.add_triangle(j, j + 1, j + 3);
                mesh.add_triangle(j + 1, j + 4, j + 3);
            }
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

fn arrows(ui: &Ui, id: Id, center: egui::Pos2, index: usize, n: usize) -> Option<usize> {
    if n < 2 {
        return None;
    }
    for (prev, icon, offset) in [
        (true, icons::CARET_LEFT, -18.),
        (false, icons::CARET_RIGHT, 18.),
    ] {
        let pos = center + egui::vec2(offset, 0.);
        let response = ui
            .interact(
                Rect::from_center_size(pos, Vec2::splat(32.)),
                id.with(("arrow", prev)),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.painter().circle_filled(
            pos,
            15.,
            if response.hovered() {
                theme::ACCENT
            } else {
                Color32::from_black_alpha(85)
            },
        );
        ui.painter().text(
            pos,
            Align2::CENTER_CENTER,
            icon,
            FontId::proportional(17.),
            Color32::WHITE,
        );
        if response.clicked() {
            return Some(if prev {
                (index + n - 1) % n
            } else {
                (index + 1) % n
            });
        }
    }
    None
}
impl App {
    fn featured_source(&self) -> (Rc<Vec<Track>>, HomeSection) {
        let (tracks, section) = if !self.for_you.items.is_empty() {
            (self.for_you.items.clone(), HomeSection::ForYou)
        } else if !self.recs.items.is_empty() {
            (self.recs.items.clone(), HomeSection::Recommendations)
        } else {
            (self.home.popular.items.clone(), HomeSection::Popular)
        };
        (tracks, section)
    }
    fn showcase(&mut self, ui: &mut Ui) {
        let (tracks, section) = self.featured_source();
        let n = hero_count(tracks.len());
        if n == 0 {
            return;
        }
        for cover in tracks.iter().take(n).filter_map(Track::cover_url) {
            self.images.get(ui.ctx(), cover, &self.backend);
        }
        let i = self.home.featured % n;
        let t = &tracks[i];
        let (r, id) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 214.), Sense::hover());
        if !ui.is_rect_visible(r) {
            return;
        }
        let size = (r.width() - 324.).clamp(94., 146.);
        let cover = Rect::from_center_size(
            egui::pos2(r.right() - 44. - size * 0.5, r.top() + 94.),
            Vec2::splat(size),
        );
        let now = Instant::now();
        let tint = match t.cover_url() {
            Some(u) => {
                self.images.get(ui.ctx(), u, &self.backend);
                self.images.tint(u)
            }
            None => Some(theme::ACCENT),
        };
        let wave = self.home.hero.get_or_insert_with(|| HeroTint {
            track: t.id,
            from: [theme::SURFACE; 33],
            to: tint.unwrap_or(theme::SURFACE),
            start: now,
        });
        if let Some(c) = tint
            && (wave.track != t.id || wave.to != c)
        {
            wave.change(t.id, c, now);
        }
        let progress = now.duration_since(wave.start).as_secs_f32() / SWEEP;
        gradient(ui, r, wave, progress);
        if progress < 1. {
            ui.ctx().request_repaint();
        }
        let turn = id.id.with("turn");
        {
            let motion = ui.ctx().data(|d| d.get_temp::<(Instant, usize, f32)>(turn));
            let (i, dx, opacity) = if let Some((start, old, dir)) = motion
                && start.elapsed().as_secs_f32() < 0.44
                && old < n
            {
                ui.ctx().request_repaint();
                page_turn(start.elapsed().as_secs_f32(), old, i, dir)
            } else {
                (i, 0., 1.)
            };
            let t = &tracks[i];
            let mut content = ui.new_child(egui::UiBuilder::new().max_rect(r));
            content.set_clip_rect(r.intersect(ui.clip_rect()));
            content.multiply_opacity(opacity);
            let ui = &mut content;
            let cover = cover.translate(egui::vec2(dx, 0.));
            self.draw_cover_at(ui, cover, t.cover_url(), 12);
            if ui
                .interact(cover, id.id.with("art"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                self.activate_row(t, &tracks, i);
            }
            let x = r.left() + 24. + dx;
            let y = r.top();
            let p = ui.painter();
            let label = match section {
                HomeSection::Popular => "ПОПУЛЯРНОЕ",
                HomeSection::Recommendations => "РЕКОМЕНДАЦИИ",
                _ => "ДЛЯ ТЕБЯ",
            };
            p.text(
                egui::pos2(x, y + 30.),
                Align2::LEFT_CENTER,
                icons::SPARKLE,
                FontId::proportional(17.),
                Color32::WHITE,
            );
            p.text(
                egui::pos2(x + 24., y + 30.),
                Align2::LEFT_CENTER,
                label,
                theme::semibold(12.),
                Color32::WHITE,
            );
            let max = cover.left() - x - 54.;
            for (key, text, offset, font, color, route) in [
                (
                    "title",
                    t.title(),
                    57.,
                    theme::bold(30.),
                    Color32::WHITE,
                    Some(Route::Track(t.id)),
                ),
                (
                    "artist",
                    t.artist(),
                    101.,
                    theme::semibold(14.),
                    Color32::from_gray(215),
                    t.user.clone().map(Route::User),
                ),
            ] {
                let pos = egui::pos2(x, y + offset);
                let galley = elided_galley(ui, text, font, color, max);
                let bounds = Rect::from_min_size(pos, galley.size());
                if galley.elided && key == "title" {
                    tracks::title_tip(
                        ui,
                        id.id.with(("hero-title", t.id)),
                        bounds,
                        text,
                        ui.rect_contains_pointer(bounds),
                    );
                }
                let mut tint = color;
                if let Some(route) = route {
                    let link = ui
                        .interact(bounds, id.id.with(key), Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if link.hovered() && key == "artist" {
                        tint = theme::ACCENT;
                    } else if link.hovered() {
                        p.line_segment(
                            [bounds.left_bottom(), bounds.right_bottom()],
                            Stroke::new(1., color),
                        );
                    }
                    if link.clicked() {
                        self.navigate(route);
                    }
                }
                p.galley_with_override_text_color(pos, galley, tint);
            }
            let mut area = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_min_size(
                        egui::pos2(x, y + 146.),
                        egui::vec2(260., 40.),
                    ))
                    .layout(Layout::left_to_right(Align::Center)),
            );
            let playing =
                self.current_is(t.id) && self.audio.is_active() && !self.audio.is_paused();
            if pill_button(
                &mut area,
                118.,
                38.,
                Some(if playing { icons::PAUSE } else { icons::PLAY }),
                if playing {
                    "Пауза"
                } else {
                    "Слушать"
                },
                theme::ACCENT,
                Color32::WHITE,
                None,
            )
            .clicked()
            {
                self.activate_row(t, &tracks, i)
            }
            if row_action(
                ui,
                id.id.with("like"),
                egui::pos2(x + 146., y + 166.),
                icons::HEART,
                self.is_liked(t.id),
                true,
            )
            .on_hover_text("Нравится")
            .clicked()
            {
                self.toggle_like(t)
            }
            if row_action(
                ui,
                id.id.with("radio"),
                egui::pos2(x + 184., y + 166.),
                icons::BROADCAST,
                false,
                true,
            )
            .on_hover_text("Радио")
            .clicked()
            {
                self.play_radio(t.clone())
            }
            if ui
                .interact(
                    Rect::from_min_size(egui::pos2(x, y + 14.), egui::vec2(160., 32.)),
                    id.id.with("open"),
                    Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Все треки")
                .clicked()
            {
                self.navigate(Route::HomeSection(section))
            }
        }
        if n > 1 {
            for (left, cx) in [(true, cover.left() - 24.), (false, cover.right() + 24.)] {
                if hero_arrow(
                    ui,
                    id.id.with(("arrow", left)),
                    egui::pos2(cx, cover.center().y),
                    left,
                ) {
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(turn, (Instant::now(), i, if left { -1_f32 } else { 1. }))
                    });
                    self.home.featured = if left { (i + n - 1) % n } else { (i + 1) % n };
                    ui.ctx().request_repaint();
                }
            }
        }
        for j in 0..n {
            let pos = egui::pos2(
                cover.center().x + (j as f32 - (n - 1) as f32 / 2.) * 14.,
                cover.bottom() + 18.,
            );
            let dot = ui
                .interact(
                    Rect::from_center_size(pos, egui::vec2(14., 24.)),
                    id.id.with(("dot", j)),
                    Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            ui.painter().circle_filled(
                pos,
                if i == j { 4. } else { 3. },
                if i == j || dot.hovered() {
                    Color32::WHITE
                } else {
                    Color32::from_white_alpha(105)
                },
            );
            if dot.clicked() && i != j {
                ui.ctx().data_mut(|d| {
                    d.insert_temp(turn, (Instant::now(), i, if j < i { -1_f32 } else { 1. }))
                });
                self.home.featured = j;
                ui.ctx().request_repaint();
            }
        }
    }
    pub(super) fn showcase_page(&mut self, ui: &mut Ui) {
        let w = ui.available_width() - 10.;
        let narrow = w < 770.;
        let side = if narrow {
            w
        } else {
            (w * 0.315).clamp(280., 385.)
        };
        let left = if narrow { w } else { w - side - 20. };
        ui.with_layout(
            Layout::left_to_right(Align::Min).with_main_wrap(true),
            |ui| {
                ui.spacing_mut().item_spacing.x = 20.;
                ui.vertical(|ui| {
                    ui.set_width(left);
                    self.showcase(ui);
                    ui.add_space(12.);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.;
                        for (name, selected) in [
                            ("Для тебя", HomeSection::ForYou),
                            ("Рекомендации", HomeSection::Recommendations),
                            ("Популярное", HomeSection::Popular),
                        ] {
                            let active = self.home.section == selected;
                            let resp = ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(name)
                                            .font(theme::semibold(16.))
                                            .color(if active { theme::TEXT } else { theme::MUTED }),
                                    )
                                    .sense(Sense::click()),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if active || resp.hovered() {
                                let line = resp.rect.translate(egui::vec2(0., 6.));
                                ui.painter().line_segment(
                                    [line.left_bottom(), line.right_bottom()],
                                    Stroke::new(2., theme::ACCENT),
                                );
                            }
                            ui.add_space(9.);
                            if resp.clicked() && !active {
                                self.home.changed = Some((Instant::now(), self.home.section));
                                self.home.section = selected;
                                ui.ctx().request_repaint();
                            }
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(ui, icons::ARROW_CLOCKWISE, 16., theme::MUTED)
                                .on_hover_text("Обновить")
                                .clicked()
                            {
                                self.images.retry_failed();
                                self.refresh_home();
                            }
                            if ui
                                .link(RichText::new("Все треки").size(12.).color(theme::MUTED))
                                .clicked()
                            {
                                self.navigate(Route::HomeSection(self.home.section));
                            }
                        });
                    });
                    ui.add_space(5.);
                    let target = self.home.section;
                    let (section, shift, opacity) = if let Some((start, from)) = self.home.changed {
                        let elapsed = start.elapsed().as_secs_f32();
                        if elapsed < 0.32 {
                            ui.ctx().request_repaint();
                        } else {
                            self.home.changed = None;
                        }
                        slide(from, target, elapsed)
                    } else {
                        (target, 0., 1.)
                    };
                    let viewport = ui.available_rect_before_wrap();
                    let mut list = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(("home-list", section as u8))
                            .max_rect(viewport.translate(egui::vec2(shift, 0.))),
                    );
                    list.set_clip_rect(list_clip(ui.clip_rect(), viewport));
                    list.multiply_opacity(opacity);
                    if section != target {
                        list.disable();
                    }
                    self.home_rows(&mut list, section);
                    ui.allocate_space(egui::vec2(left, list.min_rect().height()));
                });
                ui.vertical(|ui| {
                    ui.set_width(side);
                    if self.session.is_none()
                        && self.likes.items.is_empty()
                        && self.playlists.items.is_empty()
                    {
                        self.draw_home_track_card(
                            ui,
                            side,
                            "more-picks",
                            "Популярное",
                            "Все",
                            &self.home.popular.items.clone(),
                            self.home.popular.loading,
                            "Подбираем треки…",
                            Route::HomeSection(HomeSection::Popular),
                        );
                        ui.add_space(12.);
                        ui.label(RichText::new("Твоя библиотека").font(theme::semibold(17.)));
                        ui.label("Войди, чтобы увидеть лайки и плейлисты.");
                        if pill_button(
                            ui,
                            96.,
                            32.,
                            Some(icons::SIGN_IN),
                            "Войти",
                            theme::ACCENT,
                            Color32::WHITE,
                            None,
                        )
                        .clicked()
                        {
                            self.login.open = true;
                        }
                        return;
                    }
                    for likes in [false, true] {
                        Frame::NONE
                            .fill(theme::SURFACE)
                            .corner_radius(17.)
                            .stroke(Stroke::new(1., theme::BORDER))
                            .inner_margin(14)
                            .show(ui, |ui| {
                                ui.set_width(side - 30.);
                                ui.spacing_mut().item_spacing = egui::vec2(10., 5.);
                                if !likes {
                                    self.playlist_preview(ui);
                                    return;
                                }
                                if home_card_header(ui, "Мне нравится", "Все") {
                                    self.navigate(Route::Likes)
                                }
                                let items = self.likes.items.clone();
                                if items.is_empty() {
                                    ui.label("Понравившиеся треки появятся здесь");
                                    return;
                                }
                                ScrollArea::vertical()
                                    .id_salt("home-likes-list")
                                    .max_height(269.)
                                    .auto_shrink([false, true])
                                    .show_rows(ui, 50., items.len(), |ui, range| {
                                        if range.end == items.len() && self.likes.error.is_none() {
                                            self.load_more_likes();
                                        }
                                        for i in range {
                                            self.draw_artist_track_row(ui, &items[i], i, &items);
                                        }
                                    });
                            });
                        ui.add_space(10.);
                    }
                });
            },
        );
    }
    fn playlist_preview(&mut self, ui: &mut Ui) {
        let items = self.playlists.items.clone();
        let n = items.len();
        let (head, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width() - 76., 32.), Sense::click());
        ui.painter().text(
            head.left_center(),
            Align2::LEFT_CENTER,
            "Плейлисты",
            theme::semibold(17.),
            if response.hovered() {
                theme::ACCENT
            } else {
                theme::TEXT
            },
        );
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Все плейлисты")
            .clicked()
        {
            self.navigate(Route::Playlists);
            return;
        }
        if n == 0 {
            if self.playlists.loading {
                ui.spinner();
            } else {
                ui.label("Здесь будут твои плейлисты");
            }
            return;
        }
        let mut index = self.home.playlist_page.min(n - 1);
        if let Some(next) = arrows(
            ui,
            ui.scope_id().with("playlist-arrows"),
            head.right_center() + egui::vec2(42., 0.),
            self.home.playlist_pending.unwrap_or(index).min(n - 1),
            n,
        ) {
            if self.home.playlist_pending.is_none() {
                // Reverse an in-progress fade-in from its current opacity on rapid clicks.
                let phase = self.home.playlist_changed.map_or(1., |start| {
                    ((start.elapsed().as_secs_f32() - 0.19) / 0.38).clamp(0., 1.)
                });
                self.home.playlist_changed =
                    Some(Instant::now() - std::time::Duration::from_secs_f32((1. - phase) * 0.19));
            }
            self.home.playlist_pending = Some(next);
        }
        let mut opacity = 1.;
        if let Some(start) = self.home.playlist_changed {
            let t = start.elapsed().as_secs_f32();
            if let Some(next) = self.home.playlist_pending {
                if t >= 0.19 {
                    index = next.min(n - 1);
                    self.home.playlist_page = index;
                    self.home.playlist_pending = None;
                    self.backend.cancel_playlist();
                    self.playlist_view = None;
                } else {
                    opacity = 1. - smooth(t / 0.19);
                }
            }
            if self.home.playlist_pending.is_none() {
                opacity = smooth((t - 0.19) / 0.38);
            }
            if t < 0.57 {
                ui.ctx().request_repaint();
            } else {
                self.home.playlist_changed = None;
            }
        }
        ui.multiply_opacity(opacity);
        if index + 1 == n
            && !self.playlists.loading
            && self.playlists.error.is_none()
            && let Some(next) = self.playlists.next.clone()
        {
            self.playlists.begin();
            self.backend.my_playlists(true, Some(next));
        }

        let pl = &items[index];
        let partial = pl.tracks.is_empty() && pl.track_count != Some(0);
        if partial
            && self.home.playlist_pending.is_none()
            && self.playlist_view.as_ref().is_none_or(|v| v.id != pl.id)
        {
            self.playlist_view = Some(PlaylistView {
                id: pl.id,
                data: None,
                error: None,
                loading: true,
            });
            self.backend.playlist(pl.id);
        }
        let view = self.playlist_view.as_ref().filter(|v| v.id == pl.id);
        let failed = view.and_then(|v| v.error.clone());
        let full = view.and_then(|v| v.data.clone());
        let loading = partial && full.is_none();
        let playlist = full.as_deref().unwrap_or(pl);
        let width = ui.available_width();
        let size = (width * 0.34).min(110.);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(size);
                let (rect, cover) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
                self.draw_cover_at(
                    ui,
                    rect,
                    playlist
                        .cover_url()
                        .or_else(|| playlist.tracks.first()?.cover_url()),
                    10,
                );
                let g = elided_galley(
                    ui,
                    playlist.title(),
                    theme::semibold(13.),
                    theme::TEXT,
                    size,
                );
                let title = ui.add(egui::Label::new(g).sense(Sense::click()));
                if cover
                    .union(title)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(playlist.title())
                    .clicked()
                {
                    self.navigate(Route::Playlist(pl.id));
                }
            });
            ui.vertical(|ui| {
                ui.set_width(width - size - 10.);
                if let Some(error) = failed {
                    if ui.link("Повторить загрузку").on_hover_text(error).clicked()
                    {
                        self.backend.cancel_playlist();
                        self.playlist_view = None;
                    }
                    return;
                }
                if loading {
                    ui.label("Загрузка…");
                    return;
                }
                let tracks = &playlist.tracks;
                if tracks.is_empty() {
                    ui.label("Пока нет треков");
                    return;
                }
                ui.spacing_mut().item_spacing.y = 1.;
                ScrollArea::vertical()
                    .id_salt(("preview", pl.id))
                    .max_height(size + 21.)
                    .auto_shrink([false, true])
                    .show_rows(ui, 26., tracks.len(), |ui, range| {
                        for i in range {
                            let t = &tracks[i];
                            let (r, resp) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 26.),
                                Sense::click(),
                            );
                            let color = if resp.hovered() || self.current_is(t.id) {
                                theme::ACCENT
                            } else {
                                theme::TEXT
                            };
                            ui.painter().text(
                                r.left_center(),
                                Align2::LEFT_CENTER,
                                format!("{:02}", i + 1),
                                FontId::proportional(11.),
                                theme::MUTED,
                            );
                            let g = elided_galley(
                                ui,
                                t.title(),
                                theme::semibold(12.),
                                color,
                                r.width()
                                    - 33.
                                    - tracks::play_count(
                                        ui,
                                        t,
                                        r.right_center() - egui::vec2(3., 0.),
                                    ),
                            );
                            let pos = r.left_center() + egui::vec2(24., -g.size().y * 0.5);
                            let open = self.row_title(ui, t, resp.id, pos, &g);
                            ui.painter().galley(pos, g, color);
                            if open {
                                self.navigate(Route::Track(t.id));
                            } else if resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.activate_row(t, tracks, i);
                            }
                        }
                    });
            });
        });
    }
}

impl App {
    fn home_rows(&mut self, ui: &mut Ui, section: HomeSection) {
        let page = match section {
            HomeSection::Recommendations => &self.recs,
            HomeSection::Popular => &self.home.popular,
            HomeSection::ForYou => &self.for_you,
        };
        let items = page.items.clone();
        if items.is_empty() {
            if page.loading {
                self.skeleton_tracks(ui, 4);
            } else {
                if let Some(error) = &page.error {
                    ui.label(error);
                    if ui.link("Повторить").clicked() {
                        self.refresh_home();
                    }
                } else {
                    ui.label("Треков пока нет");
                }
            }
        }
        ui.spacing_mut().item_spacing.y = 2.;
        let (source, _) = self.featured_source();
        let reserved = &source[..hero_count(source.len())];
        if !items.is_empty()
            && items
                .iter()
                .all(|t| reserved.iter().any(|top| top.id == t.id))
        {
            ui.label(RichText::new("Все треки этой подборки уже в карусели").color(theme::MUTED));
        }
        for (row, (i, t)) in items
            .iter()
            .enumerate()
            .filter(|(_, t)| !reserved.iter().any(|top| top.id == t.id))
            .take(10)
            .enumerate()
        {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.;
                ui.add_sized(
                    [23., 58.],
                    egui::Label::new(
                        RichText::new(format!("{:02}", row + 1))
                            .size(11.)
                            .color(theme::MUTED),
                    ),
                );
                self.draw_track_row(ui, t, i, &items);
            });
        }
    }
}
// Render just one list per frame. The outgoing page is swapped at zero opacity.
fn slide(from: HomeSection, to: HomeSection, elapsed: f32) -> (HomeSection, f32, f32) {
    let rank = |section| match section {
        HomeSection::ForYou => 0,
        HomeSection::Recommendations => 1,
        HomeSection::Popular => 2,
    };
    let dir = if rank(to) > rank(from) { 1. } else { -1. };
    if elapsed < 0.12 {
        let t = smooth(elapsed / 0.12);
        (from, -dir * 24. * t, 1. - t)
    } else {
        let t = smooth((elapsed - 0.12) / 0.20);
        (to, dir * 32. * (1. - t), t)
    }
}
#[test]
fn home_slide_reverses_and_settles() {
    use HomeSection::*;
    assert!(slide(ForYou, Recommendations, 0.06).1 < 0.);
    assert!(slide(ForYou, Recommendations, 0.2).1 > 0.);
    assert!(slide(Popular, ForYou, 0.2).1 < 0.);
    assert_eq!(slide(ForYou, Popular, 0.12).2, 0.);
    assert_eq!(slide(ForYou, Popular, 0.4), (Popular, 0., 1.));
}

fn page_turn(seconds: f32, old: usize, new: usize, dir: f32) -> (usize, f32, f32) {
    if seconds < 0.15 {
        let t = smooth(seconds / 0.15);
        (old, -18. * dir * t, 1. - t)
    } else {
        let t = smooth((seconds - 0.15) / 0.29);
        (new, 22. * dir * (1. - t), t)
    }
}
#[test]
fn page_turn_reverses_across_wrap() {
    assert_eq!(page_turn(0., 4, 0, 1.), (4, 0., 1.));
    assert!(page_turn(0.1, 4, 0, 1.).1 < 0.);
    assert!(page_turn(0.2, 0, 4, -1.).1 < 0.);
    assert_eq!(page_turn(0.45, 0, 4, -1.), (4, 0., 1.));
}

// ScrollArea translates the content origin. Only the horizontal slide needs
// clipping to the column. Its layout height is not the scrollable extent.
fn list_clip(visible: Rect, column: Rect) -> Rect {
    visible.intersect(Rect::from_min_max(
        column.min,
        egui::pos2(column.right(), visible.bottom()),
    ))
}
#[test]
fn scrolled_home_list_keeps_lower_rows_visible() {
    let visible = Rect::from_min_size(egui::pos2(0., 0.), egui::vec2(920., 480.));
    let column = Rect::from_min_max(egui::pos2(20., -220.), egui::pos2(580., 30.));
    let clip = list_clip(visible, column);
    assert!(clip.contains(egui::pos2(200., 450.)));
    assert!(!clip.contains(egui::pos2(620., 450.)));
}
