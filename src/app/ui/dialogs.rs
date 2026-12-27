use super::settings::{interface_rows, shortcut_switch};
use super::*;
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
                super::now::modal_progress(ui);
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
        let fade =
            ctx.animate_bool_with_time(Id::unique("settings-appearance"), self.settings_open, 0.20);
        if fade <= 0. && !self.settings_open {
            return;
        }
        if !self.settings_open && self.panel_draft.is_some() {
            return;
        }
        let mut close = false;
        let mut restart = false;
        let screen = ctx.content_rect().size();
        let w = (screen.x - 68.).clamp(390., 872.);
        let h = (screen.y - 68.).clamp(300., 532.);
        let modal = egui::Modal::new(Id::unique("settings-modal"))
            .backdrop_color(Color32::from_black_alpha((105. * fade) as u8))
            .frame(
                theme::card()
                    .inner_margin(20)
                    .corner_radius(18.)
                    .multiply_with_opacity(fade),
            )
            .show(ctx, |ui| {
                ui.multiply_opacity(fade);
                if !self.settings_open {
                    ui.disable();
                }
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
                                    0 => {
                                        let action = interface_rows(ui);
                                        self.player_settings(ui);
                                        match action {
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
                                        }
                                    }
                                    1 => self.sound_settings(ui),
                                    2 => self.network_settings(ui),
                                    3 => self.update_settings(ui),
                                    _ => {
                                        self.cache_settings(ui);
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
        if self.settings_open && (close || modal.backdrop_response.clicked()) {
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
                super::now::modal_progress(ui);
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
