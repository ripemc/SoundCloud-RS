//! Shared controls for the right pane of Settings.
use super::*;

/// A wider hit target than the visible track, with a stable action ID across search filters.
pub(super) fn shortcut_switch(ui: &mut Ui, index: usize, name: &str, enabled: &mut bool) {
    let (_, rect) = ui.allocate_space(Vec2::new(48., 34.));
    let id = Id::unique(("shortcut-enabled", index));
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    switch(ui, response, rect.center(), name, enabled);
}
fn switch(
    ui: &Ui,
    mut response: Response,
    center: egui::Pos2,
    name: &str,
    enabled: &mut bool,
) -> bool {
    let id = response.id.with("enabled");
    if response.clicked() {
        *enabled = !*enabled;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), *enabled, name)
    });
    let t = ui.ctx().animate_bool_with_time(id, *enabled, 0.18);
    let track = Rect::from_center_size(center, Vec2::new(42., 23.));
    let color = Color32::from_rgb(70, 70, 78).lerp_to_gamma(theme::ACCENT, t);
    let hover = response.hovered() || response.has_focus();
    ui.painter().rect_filled(
        track,
        11.5,
        color.lerp_to_gamma(Color32::WHITE, if hover { 0.12 } else { 0. }),
    );
    let x = track.left() + 11.5 + t * (track.width() - 23.);
    ui.painter().circle_filled(
        egui::pos2(x, track.center().y),
        if response.is_pointer_button_down_on() {
            9.5
        } else {
            8.5
        },
        Color32::WHITE,
    );
    let changed = response.changed();
    response.on_hover_text(if *enabled {
        "Отключить сочетание"
    } else {
        "Включить сочетание"
    });
    changed
}

pub(in crate::app) fn group(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    Frame::NONE
        .fill(theme::SURFACE_2)
        .corner_radius(16)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.;
            content(ui);
        });
}

#[derive(Clone, Copy)]
pub(in crate::app) enum Icon {
    Panels,
    Keys,
    Glyph(&'static str),
    Storage,
    Trash,
}
impl Icon {
    fn draw(self, p: &egui::Painter, center: egui::Pos2, ink: Color32) {
        let stroke = Stroke::new(1.5, ink);
        let line = |x1, y1, x2, y2| {
            p.line_segment(
                [center + Vec2::new(x1, y1), center + Vec2::new(x2, y2)],
                stroke,
            );
        };
        match self {
            Self::Glyph(g) => {
                p.text(
                    center,
                    Align2::CENTER_CENTER,
                    g,
                    FontId::proportional(22.),
                    ink,
                );
            }
            Self::Storage => {
                for y in [-4.5, 4.5] {
                    p.rect_stroke(
                        Rect::from_center_size(center + Vec2::new(0., y), Vec2::new(21., 8.)),
                        2.5,
                        stroke,
                        egui::StrokeKind::Inside,
                    );
                    p.circle_filled(center + Vec2::new(6., y), 1., ink);
                }
            }
            Self::Trash => {
                p.rect_stroke(
                    Rect::from_center_size(center + Vec2::new(0., 2.), Vec2::new(14., 15.)),
                    2.,
                    stroke,
                    egui::StrokeKind::Inside,
                );
                line(-9., -5., 9., -5.);
                line(-3., -8., 3., -8.);
                for x in [-2., 2.] {
                    line(x, -2., x, 6.);
                }
            }
            Self::Panels | Self::Keys => {
                let outline = Rect::from_center_size(center, Vec2::new(22., 16.));
                p.rect_stroke(outline, 4., Stroke::new(1.5, ink), egui::StrokeKind::Inside);
                if matches!(self, Self::Panels) {
                    for y in [-3.5, 3.5] {
                        p.line_segment(
                            [center + Vec2::new(-10., y), center + Vec2::new(10., y)],
                            Stroke::new(1.4, ink),
                        );
                    }
                } else {
                    for y in [-3.5, 0.] {
                        for x in [-6., -2., 2., 6.] {
                            p.circle_filled(center + Vec2::new(x, y), 1., ink);
                        }
                    }
                    p.rect_filled(
                        Rect::from_center_size(center + Vec2::new(0., 3.5), Vec2::new(10., 1.5)),
                        1.,
                        ink,
                    );
                }
            }
        }
    }
}
pub(in crate::app) struct Row<'a> {
    icon: Icon,
    title: &'a str,
    detail: &'a str,
}
impl<'a> Row<'a> {
    pub(in crate::app) fn new(icon: Icon, title: &'a str, detail: &'a str) -> Self {
        Self {
            icon,
            title,
            detail,
        }
    }
    fn paint(&self, ui: &Ui, r: Rect, space: f32, t: f32) {
        let p = ui.painter();
        if r.top() > ui.min_rect().top() + 1. {
            p.line_segment(
                [
                    r.left_top() + Vec2::new(54., 0.),
                    r.right_top() - Vec2::new(18., 0.),
                ],
                Stroke::new(1., Color32::from_white_alpha(17)),
            );
        }
        let ink = theme::MUTED.lerp_to_gamma(theme::ACCENT_SOFT, t);
        self.icon.draw(p, r.left_center() + Vec2::new(29., 0.), ink);
        for (text, y, font, col) in [
            (self.title, -10., theme::semibold(14.), theme::TEXT),
            (self.detail, 10., FontId::proportional(12.), theme::MUTED),
        ] {
            let g = elided_galley(ui, text, font, col, (r.width() - 54. - space).max(24.));
            p.galley(
                egui::pos2(r.left() + 54., r.center().y + y - g.size().y * 0.5),
                g,
                col,
            );
        }
    }
    fn interactive(&self, ui: &mut Ui, space: f32) -> (Response, f32) {
        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 68.), Sense::hover());
        let resp = ui
            .interact(r, ui.make_persistent_id(self.title), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(self.detail);
        let t = ui.ctx().animate_bool_with_time(
            resp.id.with("hover"),
            resp.hovered() || resp.has_focus(),
            0.18,
        );
        ui.painter().rect_filled(
            r.shrink(2.),
            14.,
            Color32::from_white_alpha((11. * t) as u8),
        );
        self.paint(ui, r, space, t);
        (resp, t)
    }
    pub(in crate::app) fn action(&self, ui: &mut Ui) -> bool {
        let (r, t) = self.interactive(ui, 44.);
        r.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), self.title)
        });
        ui.painter().text(
            r.rect.right_center() - Vec2::new(24. - 3. * t, 0.),
            Align2::CENTER_CENTER,
            icons::CARET_RIGHT,
            FontId::proportional(16.),
            theme::MUTED.lerp_to_gamma(theme::ACCENT_SOFT, t),
        );
        r.clicked()
    }
    pub(in crate::app) fn toggle(&self, ui: &mut Ui, value: &mut bool) -> bool {
        let (resp, _) = self.interactive(ui, 74.);
        let center = resp.rect.right_center() - Vec2::new(39., 0.);
        switch(ui, resp, center, self.title, value)
    }
    fn clear(&self, ui: &mut Ui, enabled: bool) -> bool {
        let (r, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 68.), Sense::hover());
        self.paint(ui, r, 112., 0.);
        resp.on_hover_text(self.detail);
        let b = Rect::from_center_size(r.right_center() - Vec2::new(59., 0.), Vec2::new(90., 32.));
        ui.scope_builder(egui::UiBuilder::new().max_rect(b), |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                pill_button(
                    ui,
                    90.,
                    32.,
                    None,
                    "Очистить",
                    theme::SURFACE,
                    if enabled { theme::DANGER } else { theme::DIM },
                    None,
                )
                .clicked()
            })
            .inner
        })
        .inner
    }
    fn slider(&self, ui: &mut Ui, control: impl FnOnce(&mut Ui)) {
        let (r, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 104.), Sense::hover());
        self.paint(
            ui,
            Rect::from_min_size(r.min, Vec2::new(r.width(), 64.)),
            16.,
            0.,
        );
        resp.on_hover_text(self.detail);
        let b = Rect::from_min_max(r.min + Vec2::new(46., 60.), r.max - Vec2::new(16., 10.));
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(b)
                .layout(Layout::left_to_right(Align::Center)),
            control,
        );
    }
}
pub(super) fn interface_rows(ui: &mut Ui) -> Option<usize> {
    let mut selected = None;
    group(ui, |ui| {
        if Row::new(
            Icon::Panels,
            "Высота панелей",
            "Настроить верхнюю панель и плеер",
        )
        .action(ui)
        {
            selected = Some(0);
        }
        if Row::new(
            Icon::Keys,
            "Горячие клавиши",
            "Назначить сочетания и выбрать активные команды",
        )
        .action(ui)
        {
            selected = Some(1);
        }
    });
    selected
}
impl App {
    pub(super) fn player_settings(&mut self, ui: &mut Ui) {
        ui.add_space(10.);
        group(ui, |ui| {
            self.settings_dirty |= Row::new(
                Icon::Glyph(icons::WAVE_SINE),
                "Кнопка плеера",
                "Показывать перед регулятором громкости",
            )
            .toggle(ui, &mut self.settings.show_player_button);
            self.settings_dirty |= Row::new(
                Icon::Glyph(icons::ARROW_LEFT),
                "Комментарии слева",
                "Перенести блок влево от кнопок воспроизведения",
            )
            .toggle(ui, &mut self.settings.comments_left);
            let detail = format!(
                "{} FPS при потере фокуса · свёрнутое окно не отрисовывается",
                self.settings.background_fps
            );
            Row::new(
                Icon::Glyph(icons::WAVE_SINE),
                "Частота кадров в фоне",
                &detail,
            )
            .slider(ui, |ui| {
                ui.spacing_mut().slider_width = ui.available_width();
                ui.visuals_mut().selection.bg_fill = theme::ACCENT;
                self.settings_dirty |= ui
                    .add(
                        egui::Slider::new(&mut self.settings.background_fps, 1..=30)
                            .show_value(false)
                            .trailing_fill(true),
                    )
                    .changed();
            });
            let mut seconds = self.settings.comment_interval_ms as f32 / 1000.;
            let hint = if seconds == 0. {
                "Сразу при достижении отметки".to_owned()
            } else {
                format!("Не чаще одного раза в {seconds:.1} с").replace('.', ",")
            };
            Row::new(
                Icon::Glyph(icons::ARROW_CLOCKWISE),
                "Интервал комментариев",
                &hint,
            )
            .slider(ui, |ui| {
                ui.spacing_mut().slider_width = ui.available_width();
                ui.visuals_mut().selection.bg_fill = theme::ACCENT;
                if ui
                    .add(
                        egui::Slider::new(&mut seconds, 0.0..=10.)
                            .step_by(0.5)
                            .show_value(false)
                            .trailing_fill(true),
                    )
                    .changed()
                {
                    self.settings.comment_interval_ms = (seconds * 1000.).round() as u32;
                    self.settings_dirty = true;
                }
            });
        });
    }
    pub(super) fn sound_settings(&mut self, ui: &mut Ui) {
        let mut vol = self.audio.volume();
        group(ui, |ui| {
            Row::new(
                Icon::Glyph(if vol == 0. {
                    icons::SPEAKER_SIMPLE_SLASH
                } else {
                    icons::SPEAKER_HIGH
                }),
                "Громкость",
                &format!("{} из 100", format_volume_units(vol * 100.)),
            )
            .slider(ui, |ui| {
                let width = ui.available_width();
                let extra = SETTINGS_VOLUME_EXTRA_W.min(width * 0.25);
                let base = width - extra;
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if volume_slider(ui, Id::unique("settings-volume"), &mut vol, base, extra) {
                        self.audio.set_volume(vol);
                        self.settings_dirty = true;
                    }
                });
            });
        });
    }
    pub(super) fn network_settings(&mut self, ui: &mut Ui) {
        group(ui, |ui| {
            self.settings_dirty |= Row::new(
                Icon::Glyph(icons::WAVE_SINE),
                "Обход DPI",
                "Только для SoundCloud. Применяется после перезапуска.",
            )
            .toggle(ui, &mut self.settings.bypass);
            let status = self.settings.warp.then(|| self.api.warp_status()).flatten();
            let hint = if !self.settings.bypass {
                "Для туннеля нужен включённый обход DPI"
            } else {
                status
                    .as_deref()
                    .unwrap_or("Трафик SoundCloud через Cloudflare после перезапуска")
            };
            self.settings_dirty |= Row::new(Icon::Glyph(icons::BROADCAST), "Туннель WARP", hint)
                .toggle(ui, &mut self.settings.warp);
        });
        group(ui, |ui| {
            let api = if self.api.client_id().is_empty() {
                "Ключ не найден"
            } else {
                "Ключ активен"
            };
            if Row::new(
                Icon::Glyph(icons::ARROW_CLOCKWISE),
                "Обновить ключ API",
                api,
            )
            .action(ui)
            {
                self.backend.discover_client_id();
                self.toast("Обновляю ключ API…", ToastKind::Info);
            }
            let status = if self.net_check_running {
                "Проверка…".to_owned()
            } else if let Some(report) = &self.net_check {
                match report.failures() {
                    0 => "Все точки доступны".to_owned(),
                    n => format!("Недоступно точек: {n}"),
                }
            } else {
                "Проверить API, вход, сайт и серверы аудио".to_owned()
            };
            if Row::new(
                Icon::Glyph(icons::MAGNIFYING_GLASS),
                "Проверка подключения",
                &status,
            )
            .action(ui)
            {
                self.start_net_check(true);
                self.hotkey_draft = None;
                self.settings_open = false;
            }
        });
    }
    pub(super) fn cache_settings(&mut self, ui: &mut Ui) {
        let usage = self.cache_size.map_or_else(
            || "Подсчитываем размер…".to_owned(),
            |n| format!("Занято {:.0} МБ", n as f64 / 1048576.),
        );
        group(ui, |ui| {
            Row::new(Icon::Storage, "Лимит кэша", &usage).slider(ui, |ui| {
                let mut limit = self.settings.cache_limit_mb as f64;
                ui.spacing_mut().slider_width = (ui.available_width() - 100.).max(60.);
                if ui
                    .add(
                        egui::Slider::new(&mut limit, 128.0..=8192.0)
                            .logarithmic(true)
                            .suffix(" МБ"),
                    )
                    .changed()
                {
                    self.settings.cache_limit_mb = limit as u64;
                    self.settings_dirty = true;
                    self.backend.trim_cache(self.settings.cache_limit_mb);
                }
            });
            if Row::new(
                Icon::Glyph(icons::ARROW_CLOCKWISE),
                "Пересчитать размер",
                "Обновить сведения о занятом месте",
            )
            .action(ui)
            {
                self.backend.cache_size(false);
            }
            if Row::new(
                Icon::Trash,
                "Очистить кэш",
                "Удалить локальные копии треков",
            )
            .clear(ui, true)
            {
                self.backend.cache_size(true);
            }
        });
        let n = self.dislikes.len();
        group(ui, |ui| {
            if Row::new(
                Icon::Glyph(icons::THUMBS_DOWN),
                "Дизлайки",
                &format!("Скрыто треков: {n}. Список хранится на этом устройстве."),
            )
            .clear(ui, n > 0)
            {
                self.clear_dislikes();
                self.toast("Дизлайки очищены", ToastKind::Info);
            }
        });
    }
}
#[test]
fn shortcut_switch_toggles_only_clicked_action() {
    let ctx = egui::Context::default();
    let mut enabled = [true, false];
    let pos = egui::pos2(24., 17.);
    for (index, expected) in [(1, [true, true]), (0, [false, true])] {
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
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(300., 140.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    shortcut_switch(ui, index, "action", &mut enabled[index]);
                    shortcut_switch(ui, 1 - index, "other", &mut enabled[1 - index]);
                },
            );
        }
        assert_eq!(enabled, expected);
    }
}

#[test]
fn interface_rows_open_independent_destinations() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    for (index, pos) in [egui::pos2(24., 30.), egui::pos2(430., 105.)]
        .into_iter()
        .enumerate()
    {
        let mut clicked = None;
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
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(480., 210.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    clicked = interface_rows(ui).or(clicked);
                },
            );
        }
        assert_eq!(clicked, Some(index));
    }
}

#[cfg(test)]
mod settings_tests {
    use super::*;
    fn click(ctx: &egui::Context, pos: egui::Pos2, mut draw: impl FnMut(&mut Ui)) {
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
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(480., 280.))),
                    events,
                    ..Default::default()
                },
                |ui| draw(ui),
            );
        }
    }
    #[test]
    fn label_and_switch_toggle_one_setting_once() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut flags = [false, false];
        let mut changes = 0;
        for (pos, expected) in [
            (egui::pos2(80., 30.), [true, false]),
            (egui::pos2(441., 102.), [true, true]),
        ] {
            click(&ctx, pos, |ui| {
                group(ui, |ui| {
                    for (i, label) in ["Автообновление", "Обновления через WARP"]
                        .iter()
                        .enumerate()
                    {
                        if Row::new(Icon::Glyph(icons::REPEAT), label, "Описание")
                            .toggle(ui, &mut flags[i])
                        {
                            changes += 1;
                        }
                    }
                })
            });
            assert_eq!(flags, expected);
        }
        assert_eq!(changes, 2);
    }
    #[test]
    fn clear_requires_a_click_on_enabled_button() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        for (x, enabled, expected) in [(76., true, false), (420., false, false), (420., true, true)]
        {
            let mut clear = false;
            click(&ctx, egui::pos2(x, 34.), |ui| {
                group(ui, |ui| {
                    clear |= Row::new(Icon::Trash, "Кэш", "Загруженные треки").clear(ui, enabled);
                })
            });
            assert_eq!(clear, expected);
        }
    }
}
