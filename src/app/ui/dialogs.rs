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
        let max_h = (ctx.input(|i| i.viewport_rect().height()) - 120.0).max(240.0);

        let modal = egui::Modal::new(Id::unique("settings-modal"))
            .area(
                egui::Modal::default_area(Id::unique("settings-modal"))
                    .default_size(Vec2::new(512.0, max_h + 48.0)),
            )
            .frame(theme::card())
            .show(ctx, |ui| {
                ui.set_width(480.0);
                egui::ScrollArea::vertical()
                    .max_height(max_h)
                    .auto_shrink(false)
                    .show(ui, |ui| {
                ui.set_width(466.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Настройки")
                            .font(theme::bold(22.0))
                            .color(theme::TEXT),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, icons::X, 16.0, theme::MUTED).clicked() {
                            close = true;
                        }
                    });
                });
                ui.add_space(4.0);

                if ui.button("Настроить высоту панелей").clicked() {
                    close = true;
                    self.navigate(Route::Home);
                    self.panel_draft = Some([self.settings.top_height, self.settings.player_height]);
                }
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

                ui.add_space(16.0);
                ui.label(
                    RichText::new("Кэш")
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
                                egui::Button::new(
                                    RichText::new("Обновить").size(11.5).color(theme::MUTED),
                                )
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
                        ui.label(
                            RichText::new(status)
                                .size(10.5)
                                .color(if ok { theme::OK } else { theme::MUTED }),
                        );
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
                        self.settings_open = false;
                    }
                    if self.net_check_running {
                        ui.add(egui::Spinner::new().size(14.0));
                        ui.label(
                            RichText::new("Проверка…")
                                .size(11.5)
                                .color(theme::MUTED),
                        );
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

ui.add_space(12.0);
                ui.label(
                    RichText::new("Горячие клавиши")
                        .font(theme::semibold(13.0))
                        .color(theme::MUTED),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Перезапуск").size(12.5));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Перезапустить").size(11.5).color(theme::MUTED),
                                )
                                .frame(false),
                            )
                            .clicked()
                        {
                            restart = true;
                        }
                        if self.hotkey_capture {
                            ui.label(
                                RichText::new("нажмите комбинацию… (Esc — отмена)")
                                    .size(11.5)
                                    .color(theme::ACCENT_SOFT),
                            );
                        } else {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Изменить").size(11.5).color(theme::MUTED),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                            {
                                self.hotkey_capture = true;
                            }
                            ui.label(
                                RichText::new(self.settings.restart_hotkey.clone())
                                    .size(11.5)
                                    .color(theme::TEXT),
                            );
                        }
                    });
                });
                ui.label(
                    RichText::new(
                        "Полный перезапуск процесса с сохранением настроек. Нажмите «Изменить» и введите комбинацию.",
                    )
                    .size(10.5)
                    .color(theme::MUTED),
                );

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let count = self.dislikes.len();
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

                ui.add_space(16.0);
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
                    ui.label(RichText::new(name).size(12.5).color(theme::TEXT));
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
                                close = true;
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
                            close = true;
                        }
                    });
                });

                ui.add_space(14.0);
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "SoundCloud RS {} ({}) · неофициальный клиент\nПапка данных: {}\nАудио и обложки загружаются напрямую с SoundCloud. Токены хранятся в DPAPI, телеметрии нет.",
                        env!("CARGO_PKG_VERSION"),
                        option_env!("SC_BUILD_ID").unwrap_or("local"),
                        self.paths.data.display()
                    ))
                    .size(10.5)
                    .color(theme::MUTED),
                );
                    });
            });
        if modal.backdrop_response.clicked() {
            close = true;
        }
        if close {
            self.settings_open = false;
            self.settings_dirty = true;
        }
        if restart {
            self.restart_app();
        }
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
