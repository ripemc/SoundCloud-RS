use super::*;

/// A wider hit target than the visible track, with a stable action ID across search filters.
fn shortcut_switch(ui: &mut Ui, index: usize, name: &str, enabled: &mut bool) {
    let (_, rect) = ui.allocate_space(Vec2::new(48., 34.));
    let id = Id::unique(("shortcut-enabled", index));
    let mut response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        *enabled = !*enabled;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), *enabled, name)
    });
    let t = ui.ctx().animate_bool_with_time(id, *enabled, 0.18);
    let track = Rect::from_center_size(rect.center(), Vec2::new(42., 23.));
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
    response.on_hover_text(if *enabled {
        "Отключить сочетание"
    } else {
        "Включить сочетание"
    });
}

/// A single list for the two interface destinations.
fn interface_rows(ui: &mut Ui) -> Option<usize> {
    let width = ui.available_width();
    let height = 68.;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height * 2.), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 16., theme::SURFACE_2);
    let mut selected = None;
    for (i, (title, detail)) in [
        ("Высота панелей", "Настроить верхнюю панель и плеер"),
        (
            "Горячие клавиши",
            "Назначить сочетания и выбрать активные команды",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let row = Rect::from_min_size(
            rect.min + Vec2::new(0., height * i as f32),
            Vec2::new(width, height),
        );
        let response = ui
            .interact(row, Id::unique(("interface-option", i)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(detail);
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), title));
        if response.clicked() {
            selected = Some(i);
        }
        let t = ui.ctx().animate_bool_with_time(
            response.id,
            response.hovered() || response.has_focus(),
            0.18,
        );
        let radius = if i == 0 {
            egui::CornerRadius {
                nw: 16,
                ne: 16,
                sw: 0,
                se: 0,
            }
        } else {
            egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: 16,
                se: 16,
            }
        };
        p.rect_filled(row, radius, Color32::from_white_alpha((11. * t) as u8));
        let center = row.left_center() + Vec2::new(29., 0.);
        let ink = theme::MUTED.lerp_to_gamma(theme::ACCENT_SOFT, t);
        let outline = Rect::from_center_size(center, Vec2::new(22., 16.));
        p.rect_stroke(outline, 4., Stroke::new(1.5, ink), egui::StrokeKind::Inside);
        if i == 0 {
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
        let x = row.left() + 54.;
        let max_width = (width - 94.).max(40.);
        let main = elided_galley(ui, title, theme::semibold(14.), theme::TEXT, max_width);
        let sub = elided_galley(
            ui,
            detail,
            FontId::proportional(12.),
            theme::MUTED,
            max_width,
        );
        p.galley(
            egui::pos2(x, center.y - 10. - main.size().y * 0.5),
            main,
            theme::TEXT,
        );
        p.galley(
            egui::pos2(x, center.y + 10. - sub.size().y * 0.5),
            sub,
            theme::MUTED,
        );
        p.text(
            row.right_center() - Vec2::new(24. - 3. * t, 0.),
            Align2::CENTER_CENTER,
            icons::CARET_RIGHT,
            FontId::proportional(16.),
            ink,
        );
    }
    p.line_segment(
        [
            rect.left_center() + Vec2::new(54., 0.),
            rect.right_center() - Vec2::new(18., 0.),
        ],
        Stroke::new(1., Color32::from_white_alpha(17)),
    );
    selected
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
impl App {
    pub(in crate::app) fn draw_login_window(&mut self, ctx: &egui::Context) {
        if !self.login.open {
            return;
        }
        let configured = crate::browser_login::configured();
        if configured && self.login.browsers.is_empty() {
            self.login.browsers = crate::shell::Browser::installed();
        }
        let mut close = false;
        let modal = egui::Modal::new(Id::unique("login-modal"))
            .frame(theme::card())
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Вход в SoundCloud")
                            .font(theme::bold(22.0))
                            .color(theme::TEXT),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, icons::X, 16.0, theme::MUTED).clicked()
                            && (!self.login.waiting || self.login.external)
                        {
                            close = true;
                        }
                    });
                });
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Войдите на странице SoundCloud. Пароль вводится только на сайте сервиса.",
                    )
                    .size(12.5)
                    .color(theme::MUTED),
                );
                ui.add_space(14.0);

                if !self.login.waiting && configured {
                    egui::ComboBox::from_id_salt("login-browser")
                        .width(ui.available_width())
                        .selected_text(self.login.browsers[self.login.browser].name)
                        .show_ui(ui,|ui|{
                            for (i, b) in self.login.browsers.iter().enumerate() {
                                ui.selectable_value(&mut self.login.browser, i, b.name);
                            }
                        });
                    ui.add_space(8.0);
                }
                if self.login.waiting {
                    ui.horizontal(|ui|{
                        ui.spinner();
                        ui.label("Ожидание входа в SoundCloud…");
                    });
                } else {
                    if configured {
                        if ui.add(egui::Button::new("Войти в браузере").fill(theme::ACCENT).corner_radius(10.0).min_size(Vec2::new(ui.available_width(),42.0))).clicked() {
                            self.login.error=None;
                            self.login.waiting=true;
                            self.login.external=true;
                            self.refreshing=false;
                            self.backend.browser_login(self.login.browsers[self.login.browser].clone());
                        }
                    } else {
                        ui.label(RichText::new("Вход во внешнем браузере требует настройки OAuth для SoundCloud RS.").size(12.0).color(theme::MUTED));
                    }
                    ui.add_space(8.0);
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Войти по почте в окне SoundCloud")
                                    .size(12.5)
                                    .color(theme::TEXT),
                            )
                            .fill(if configured {theme::SURFACE_2} else {theme::ACCENT})
                            .corner_radius(10.0)
                            .min_size(Vec2::new(ui.available_width(), 34.0)),
                        )
                        .clicked()
                    {
                        self.login.error = None;
                        self.login.waiting = true;
                        self.refreshing = false;
                        self.login.external = false;
                        self.backend.login(self.client_id());
                    }
                }
                if let Some(err) = &self.login.error {
                    ui.add_space(10.0);
                    Frame::NONE
                        .fill(Color32::from_rgb(50, 22, 22))
                        .corner_radius(8.0)
                        .inner_margin(10)
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(err)
                                    .size(12.0)
                                    .color(theme::DANGER),
                            );
                        });
                }

                ui.add_space(14.0);
                if !self.login.waiting {
                    ui.collapsing("Войти по токену (для продвинутых)", |ui| {
                        ui.label(
                            RichText::new(
                                "Используйте только собственный токен. Он будет зашифрован через Windows DPAPI.",
                            )
                            .size(11.0)
                            .color(theme::MUTED),
                        );
                        let mut token = self.login.token.clone();
                        let resp = ui.add(
                            egui::TextEdit::multiline(&mut token)
                                .desired_rows(2)
                                .hint_text("oauth_token")
                                .desired_width(ui.available_width()),
                        );
                        if resp.changed() {
                            self.login.token = token.clone();
                        }
                        if ui
                            .add(
                                egui::Button::new("Войти по токену")
                                    .min_size(Vec2::new(150.0, 34.0)),
                            )
                            .clicked()
                            && !token.trim().is_empty()
                        {
                            self.login.error = None;
                            self.login.waiting = true;
                            self.login.external = false;
                            self.pending_paste = true;
                            self.refreshing = false;
                            self.backend.paste_token(token.trim().to_string());
                        }
                    });
                }

                ui.add_space(10.0);
                ui.label(
                    RichText::new(
                        "Безопасность: приложение не запрашивает пароль, не пишет токены в логи и не отправляет телеметрию.",
                    )
                    .size(10.5)
                    .color(theme::DIM),
                );
            });
        if modal.backdrop_response.clicked() && !self.login.waiting {
            close = true;
        }
        if close {
            if self.login.waiting {
                self.backend.invalidate_session();
                self.login.waiting = false;
            }
            self.login.open = false;
            self.login.error = None;
        }
    }

    pub(in crate::app) fn draw_settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let mut close = false;
        let mut restart = false;
        let screen = ctx.content_rect().size();
        let w = (screen.x - 68.).clamp(390., 872.);
        let h = (screen.y - 68.).clamp(300., 532.);
        let modal = egui::Modal::new(Id::unique("settings-modal"))
            .frame(theme::card().inner_margin(20).corner_radius(18.))
            .show(ctx, |ui| {
                ui.set_width(w);
                ui.set_min_height(h);
                ui.spacing_mut().button_padding = Vec2::new(14., 8.);
                ui.spacing_mut().item_spacing = Vec2::new(10., 9.);
                let widgets = &mut ui.visuals_mut().widgets;
                for v in [
                    &mut widgets.inactive,
                    &mut widgets.hovered,
                    &mut widgets.active,
                ] {
                    v.corner_radius = 16.into();
                    v.weak_bg_fill = theme::SURFACE_2;
                    v.bg_stroke = Stroke::NONE;
                }
                widgets.hovered.weak_bg_fill = theme::SURFACE_2.lerp_to_gamma(Color32::WHITE, 0.05);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(if self.hotkey_draft.is_some() {
                            "Горячие клавиши"
                        } else {
                            "Настройки"
                        })
                        .font(theme::bold(21.))
                        .color(theme::TEXT),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = icon_button(ui, icons::X, 16., theme::MUTED).clicked();
                    });
                });
                ui.separator();
                if self.hotkey_draft.is_some() {
                    self.key_editor(ui, h);
                    return;
                }
                let nav = (w * 0.23).clamp(124., 176.);
                let body = h - if w < 660. { 168. } else { 140. };
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(nav, body),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ScrollArea::vertical()
                                .id_salt("setting-nav")
                                .max_height(body)
                                .show(ui, |ui| {
                                    for (i, label) in
                                        ["Интерфейс", "Звук", "Сеть", "Обновления", "Данные"]
                                            .iter()
                                            .enumerate()
                                    {
                                        let active = self.settings_tab == i;
                                        if pill_button(
                                            ui,
                                            nav - 8.,
                                            38.,
                                            None,
                                            label,
                                            if active {
                                                theme::ACCENT
                                            } else {
                                                theme::SURFACE_2
                                            },
                                            if active { Color32::WHITE } else { theme::TEXT },
                                            None,
                                        )
                                        .clicked()
                                            && !active
                                        {
                                            self.settings_tab = i;
                                            ui.ctx().data_mut(|d| {
                                                d.insert_temp(
                                                    Id::unique("tab-start"),
                                                    Instant::now(),
                                                )
                                            });
                                        }
                                    }
                                });
                        },
                    );
                    ui.add_space(8.);
                    let width = ui.available_width();
                    ui.allocate_ui_with_layout(
                        Vec2::new(width, body),
                        Layout::top_down(Align::Min),
                        |ui| {
                            if let Some(start) = ui
                                .ctx()
                                .data(|d| d.get_temp::<Instant>(Id::unique("tab-start")))
                            {
                                let f = (start.elapsed().as_secs_f32() / 0.24).min(1.);
                                if f < 1. {
                                    ui.multiply_opacity(0.18 + 0.82 * f * f * (3. - 2. * f));
                                    ui.ctx().request_repaint();
                                }
                            }
                            ScrollArea::vertical()
                                .id_salt(("setting-pane", self.settings_tab))
                                .max_height(body)
                                .auto_shrink(false)
                                .show(ui, |ui| match self.settings_tab {
                                    0 => match interface_rows(ui) {
                                        Some(0) => {
                                            close = true;
                                            self.navigate(Route::Home);
                                            self.panel_draft = Some([
                                                self.settings.top_height,
                                                self.settings.player_height,
                                            ]);
                                        }
                                        Some(1) => {
                                            self.open_keys();
                                        }
                                        _ => {}
                                    },
                                    1 => self.sound_settings(ui),
                                    2 => self.network_settings(ui),
                                    3 => self.update_settings(ui),
                                    _ => {
                                        self.cache_settings(ui);
                                        self.dislike_settings(ui);
                                    }
                                });
                        },
                    );
                });
                ui.separator();
                ui.horizontal_top(|ui| {
                    restart = ui.button("Перезапустить плеер").clicked();
                    if w >= 660. {
                        self.settings_info(ui, w - 390.);
                    }
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        self.account_settings(ui, &mut close);
                    });
                });
                if w < 660. {
                    self.settings_info(ui, w);
                }
            });
        if close || modal.backdrop_response.clicked() {
            if self.hotkey_draft.take().is_none() {
                self.settings_open = false;
                self.settings_dirty = true;
            }
        }
        if restart {
            self.restart_app();
        }
    }
    fn settings_info(&self, ui: &mut Ui, w: f32) {
        ui.vertical(|ui| {
            ui.set_width(w);
            ui.spacing_mut().item_spacing.y = 2.;
            ui.small(format!(
                "SoundCloud RS {} ({}) · неофициальный клиент",
                env!("CARGO_PKG_VERSION"),
                option_env!("SC_BUILD_ID").unwrap_or("local")
            ));
            let path = format!("Папка данных: {}", self.paths.data.display());
            ui.add(egui::Label::new(RichText::new(&path).small()).truncate())
                .on_hover_text(path);
            ui.small(
                "Токены защищены DPAPI. Телеметрии нет. Проверки обновлений обращаются к GitHub.",
            );
        });
    }
    fn key_editor(&mut self, ui: &mut Ui, h: f32) {
        let Some(mut d) = self.hotkey_draft.take() else {
            return;
        };
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut d.search)
                    .hint_text("Найти действие или клавишу")
                    .desired_width((ui.available_width() - 190.).max(120.)),
            );
            if ui
                .button(if d.find_key {
                    "Нажмите клавиши…"
                } else {
                    "Поиск по нажатию"
                })
                .clicked()
            {
                d.find_key = true;
                d.capture = None;
            }
        });
        let query = d.search.trim().to_lowercase();
        ScrollArea::vertical()
            .id_salt("key-editor")
            .auto_shrink(false)
            .max_height(h - 165.)
            .show(ui, |ui| {
                for (i, name) in ["Воспроизведение и пауза", "Перезапустить плеер"]
                    .iter()
                    .enumerate()
                {
                    if !name.to_lowercase().contains(&query)
                        && !d.bindings[i].to_lowercase().contains(&query)
                        && !(d.bindings[i] == "Space" && "пробел".contains(&query))
                    {
                        continue;
                    }
                    egui::Frame::NONE
                        .fill(theme::SURFACE_2)
                        .corner_radius(14)
                        .inner_margin(10)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let label = RichText::new(*name).font(theme::semibold(13.5)).color(
                                    if d.enabled[i] {
                                        theme::TEXT
                                    } else {
                                        theme::MUTED
                                    },
                                );
                                ui.add_sized(
                                    [(ui.available_width() - 222.).max(60.), 34.],
                                    egui::Label::new(label).truncate().halign(Align::Min),
                                )
                                .on_hover_text(*name);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    shortcut_switch(ui, i, name, &mut d.enabled[i]);
                                    if pill_button(
                                        ui,
                                        145.,
                                        32.,
                                        None,
                                        if d.capture == Some(i) {
                                            "Нажмите…"
                                        } else {
                                            &d.bindings[i]
                                        },
                                        theme::SURFACE,
                                        theme::TEXT,
                                        None,
                                    )
                                    .clicked()
                                    {
                                        d.capture = Some(i);
                                        d.find_key = false;
                                    }
                                });
                            });
                        });
                }
            });
        let conflict = d.conflict();
        if conflict {
            ui.colored_label(theme::DANGER, "Совпадают сочетания клавиш");
        } else {
            ui.small("Нажмите сочетание для замены. Esc отменяет назначение.");
        }
        let mut save = false;
        let mut cancel = false;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_enabled_ui(!conflict && d.capture.is_none() && !d.find_key, |ui| {
                save = pill_button(
                    ui,
                    124.,
                    34.,
                    None,
                    "Сохранить",
                    theme::ACCENT,
                    Color32::WHITE,
                    None,
                )
                .clicked();
            });
            cancel = ui.button("Отмена").clicked();
        });
        if save {
            [self.settings.space_hotkey, self.settings.restart_hotkey] = d.bindings;
            [self.settings.space_enabled, self.settings.restart_enabled] = d.enabled;
            self.settings_dirty = true;
        } else if !cancel {
            self.hotkey_draft = Some(d);
        }
    }
    fn sound_settings(&mut self, ui: &mut Ui) {
        ui.add_space(12.);
        ui.label(
            RichText::new("Звук")
                .font(theme::semibold(13.0))
                .color(theme::MUTED),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(96.0, 22.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(RichText::new("Громкость").size(12.5));
                },
            );
            let mut vol = self.audio.volume();
            if volume_slider(
                ui,
                Id::unique("settings-volume"),
                &mut vol,
                SETTINGS_VOLUME_BASE_W,
                SETTINGS_VOLUME_EXTRA_W,
            ) {
                self.audio.set_volume(vol);
                self.settings_dirty = true;
            }
            ui.label(
                RichText::new(format!("{} / 100", format_volume_units(vol * 100.0)))
                    .size(11.5)
                    .color(theme::MUTED),
            );
        });
    }
    fn network_settings(&mut self, ui: &mut Ui) {
        ui.add_space(16.0);
        ui.label(
            RichText::new("Сеть")
                .font(theme::semibold(13.0))
                .color(theme::MUTED),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let active = !self.api.client_id().is_empty();
            ui.label(
                RichText::new(if active {
                    "Ключ API активен"
                } else {
                    "Ключ API не найден"
                })
                .size(12.0)
                .color(if active { theme::OK } else { theme::DANGER }),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("Обновить").size(11.5).color(theme::MUTED))
                            .frame(false),
                    )
                    .clicked()
                {
                    self.backend.discover_client_id();
                    self.toast("Обновляю client_id…", ToastKind::Info);
                }
            });
        });

        ui.add_space(8.0);
        let mut bypass = self.settings.bypass;
        if ui
                    .checkbox(&mut bypass, "Обход DPI для SoundCloud")
                    .on_hover_text(
                        "Локальный прокси внутри приложения: только хосты SoundCloud, TLS не расшифровывается.",
                    )
                    .changed()
                {
                    self.settings.bypass = bypass;
                    self.settings_dirty = true;
                }
        ui.label(
            RichText::new("Применяется после перезапуска приложения.")
                .size(10.5)
                .color(theme::MUTED),
        );
        let mut warp = self.settings.warp;
        if ui
                    .checkbox(&mut warp, "Туннель WARP (Cloudflare)")
                    .on_hover_text(
                        "Встроенный userspace WARP: сам регистрируется в Cloudflare, выбирает рабочую точку входа и несёт трафик SoundCloud через туннель. Нужен включённый обход DPI; при недоступности WARP используется прямой путь.",
                    )
                    .changed()
                {
                    self.settings.warp = warp;
                    self.settings_dirty = true;
                }
        if self.settings.warp {
            if let Some(status) = self.api.warp_status() {
                let ok = status.contains("подключён");
                ui.label(RichText::new(status).size(10.5).color(if ok {
                    theme::OK
                } else {
                    theme::MUTED
                }));
            }
        }

        ui.add_space(10.0);
        ui.label(
            RichText::new("Проверка подключения")
                .font(theme::semibold(13.0))
                .color(theme::MUTED),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button("Проверить ключевые точки").clicked() {
                self.start_net_check(true);
                self.hotkey_draft = None;
                self.settings_open = false;
            }
            if self.net_check_running {
                ui.add(egui::Spinner::new().size(14.0));
                ui.label(RichText::new("Проверка…").size(11.5).color(theme::MUTED));
            } else if let Some(report) = &self.net_check {
                let failed = report.failures();
                if failed == 0 {
                    ui.label(
                        RichText::new("Все ключевые точки доступны")
                            .size(11.5)
                            .color(theme::OK),
                    );
                } else {
                    ui.label(
                        RichText::new(format!("Недоступно точек: {failed}"))
                            .size(11.5)
                            .color(theme::DANGER),
                    );
                }
            }
        });
        ui.label(
                    RichText::new(
                        "Проверяет API, OAuth, сайт SoundCloud, WebView2/DataDome и CDN с учётом WARP/DPI-прокси.",
                    )
                    .size(10.5)
                    .color(theme::MUTED),
                );
    }
    fn cache_settings(&mut self, ui: &mut Ui) {
        ui.add_space(16.0);
        ui.label(
            RichText::new("Данные")
                .font(theme::semibold(13.0))
                .color(theme::MUTED),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(96.0, 22.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(RichText::new("Лимит").size(12.5));
                },
            );
            let mut limit = self.settings.cache_limit_mb as f64;
            ui.spacing_mut().slider_width = 236.0;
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
        let used = self.cache_size.unwrap_or(0) as f64 / 1024.0 / 1024.0;
        ui.label(
            RichText::new(format!("Занято: {:.0} МБ", used))
                .size(12.0)
                .color(theme::MUTED),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("Очистить кэш").clicked() {
                self.backend.cache_size(true);
            }
            if ui.button("Пересчитать размер").clicked() {
                self.backend.cache_size(false);
            }
        });
    }
    fn account_settings(&mut self, ui: &mut Ui, close: &mut bool) {
        ui.label(
            RichText::new("Аккаунт")
                .font(theme::semibold(13.0))
                .color(theme::MUTED),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let name = self
                .me
                .as_ref()
                .map(|m| m.name().to_string())
                .or_else(|| {
                    self.session
                        .as_ref()
                        .and_then(|s| s.user.as_ref())
                        .map(|u| u.username.clone())
                })
                .unwrap_or_else(|| "не выполнен вход".into());
            ui.add_sized(
                [ui.available_width() - 72., 26.],
                egui::Label::new(RichText::new(&name).size(12.5).color(theme::TEXT)).truncate(),
            )
            .on_hover_text(name);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.session.is_some() {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Выйти").size(11.5).color(theme::DANGER),
                            )
                            .frame(false),
                        )
                        .clicked()
                    {
                        self.logout_local();
                        self.toast("Вы вышли из аккаунта", ToastKind::Info);
                        *close = true;
                    }
                } else if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Войти").size(11.5).color(theme::ACCENT_SOFT),
                        )
                        .frame(false),
                    )
                    .clicked()
                {
                    self.login.open = true;
                    *close = true;
                }
            });
        });
    }
    fn dislike_settings(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {let count = self.dislikes.len();
                    ui.label(
                        RichText::new(format!("Дизлайков: {count}"))
                            .size(11.5)
                            .color(theme::MUTED),
                    )
                    .on_hover_text(
                        "Дизлайки хранятся локально. Трек не попадает в рекомендации, а похожие на него треки звучат реже.",
                    );
                    if count > 0
                        && ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Очистить").size(11.5).color(theme::MUTED),
                                )
                                .frame(false),
                            )
                            .clicked()
                    {
                        self.clear_dislikes();
                        self.toast("Дизлайки очищены", ToastKind::Info);
                    }
                });
    }
    pub(in crate::app) fn draw_net_check_window(&mut self, ctx: &egui::Context) {
        if !self.net_check_open {
            return;
        }
        let mut close = false;
        let mut recheck = false;
        let viewport = ctx.input(|i| i.viewport_rect().size());
        let max_h = (viewport.y - 140.0).max(260.0);
        let modal_w = (viewport.x - 120.0).clamp(720.0, 1040.0);
        let content_w = (modal_w - 40.0).max(640.0);
        let modal = egui::Modal::new(Id::unique("net-check-modal"))
            .area(
                egui::Modal::default_area(Id::unique("net-check-modal"))
                    .default_size(Vec2::new(modal_w, max_h.min(640.0) + 48.0)),
            )
            .frame(theme::card())
            .show(ctx, |ui| {
                ui.set_width(content_w);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Проверка подключения")
                            .font(theme::bold(20.0))
                            .color(theme::TEXT),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, icons::X, 16.0, theme::MUTED).clicked() {
                            close = true;
                        }
                    });
                });
                ui.add_space(4.0);
                if let Some(report) = &self.net_check {
                    ui.label(
                        RichText::new(&report.mode)
                            .size(11.5)
                            .color(theme::MUTED),
                    );
                    if let Some(note) = &report.warp_note {
                        ui.label(
                            RichText::new(note)
                                .size(10.5)
                                .color(if note.contains("подключён") {
                                    theme::OK
                                } else {
                                    theme::MUTED
                                }),
                        );
                    }
                } else {
                    ui.label(
                        RichText::new("Проверяю доступность ключевых адресов…")
                            .size(11.5)
                            .color(theme::MUTED),
                    );
                }
                ui.add_space(6.0);
                if self.net_check_running {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(16.0));
                        ui.label(
                            RichText::new("Идёт проверка подключения…")
                                .size(12.0)
                                .color(theme::TEXT),
                        );
                    });
                    ui.add_space(6.0);
                }
                if let Some(report) = &self.net_check {
                    let failed = report.failures();
                    if failed > 0 {
                        ui.label(
                            RichText::new(format!(
                                "Недоступно ключевых точек: {failed}. Полный функционал может работать не полностью."
                            ))
                            .size(12.5)
                            .color(theme::DANGER),
                        );
                        ui.label(
                            RichText::new(
                                "Если адреса недоступны, включите системный VPN или измените WARP/DPI-прокси в настройках. Встроенный WARP/прокси применяется к API, медиа и WebView2 (лайки/подписки); системный VPN также влияет на все запросы.",
                            )
                            .size(10.5)
                            .color(theme::MUTED),
                        );
                    } else {
                        ui.label(
                            RichText::new("Все ключевые точки доступны.")
                                .size(12.5)
                                .color(theme::OK),
                        );
                    }
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical()
                        .max_height((max_h - 120.0).max(160.0))
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.columns(2, |columns| {
                                for (idx, r) in report.results.iter().enumerate() {
                                    let col = &mut columns[idx % 2];
                                    net_check_result_card(col, r);
                                }
                            });
                        });
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Проверить снова").clicked() {
                        recheck = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Закрыть").clicked() {
                            close = true;
                        }
                    });
                });
            });
        if modal.backdrop_response.clicked() {
            close = true;
        }
        if recheck {
            self.start_net_check(true);
        }
        if close {
            self.net_check_open = false;
        }
    }
}

fn net_check_result_card(ui: &mut Ui, r: &crate::netcheck::CheckResult) {
    let color = if r.ok { theme::OK } else { theme::DANGER };
    Frame::NONE
        .fill(theme::SURFACE_2)
        .corner_radius(8u8)
        .inner_margin(8)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if r.ok {
                        icons::CHECK_CIRCLE
                    } else {
                        icons::WARNING_CIRCLE
                    })
                    .size(16.0)
                    .color(color),
                );
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(&r.host)
                                .font(theme::semibold(12.5))
                                .color(theme::TEXT),
                        );
                        ui.label(
                            RichText::new(format!("· {}", r.route))
                                .size(10.5)
                                .color(theme::MUTED),
                        );
                    });
                    ui.label(RichText::new(&r.purpose).size(11.0).color(theme::MUTED));
                    ui.label(
                        RichText::new(format!("{} · {} мс", r.detail, r.latency_ms))
                            .size(10.5)
                            .color(if r.ok { theme::MUTED } else { theme::DANGER }),
                    );
                });
            });
        });
    ui.add_space(8.0);
}
