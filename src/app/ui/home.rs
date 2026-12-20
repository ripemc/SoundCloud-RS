use super::*;
impl App {
    pub(super) fn draw_home(&mut self, ui: &mut Ui) {
        #[cfg(feature = "playback-bench")]
        if crate::bench::isolate()
            && std::env::var_os("SC_HOME_SAMPLE").is_some()
            && self.home.popular.items.is_empty()
        {
            let items: Vec<_> = (0..8)
                .map(|i| {
                    let url = format!("https://example.invalid/{i}");
                    self.images.insert(
                        ui.ctx(),
                        url.clone(),
                        egui::ColorImage::filled(
                            [80, 80],
                            Color32::from_rgb(25 + i as u8 * 30, 155, 220 - i as u8 * 29),
                        ),
                    );
                    Track {
                        id: i as u64 + 1,
                        title: format!("Трек {}", i + 1),
                        artwork_url: Some(url),
                        duration: Some(152000),
                        user: Some(User {
                            username: "Исполнитель".into(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }
                })
                .collect();
            self.home.popular.items = Rc::new(items);
            self.for_you.items = self.home.popular.items.clone();
            self.likes.items = self.for_you.items.clone();
            self.playlists.items = Rc::new(
                (1..=2)
                    .map(|id| Playlist {
                        id,
                        title: format!("Плейлист {id}"),
                        tracks: self
                            .likes
                            .items
                            .iter()
                            .cycle()
                            .skip(id as usize - 1)
                            .take(8)
                            .cloned()
                            .collect(),
                        track_count: Some(8),
                        artwork_url: Some(format!("https://example.invalid/{id}")),
                        ..Default::default()
                    })
                    .collect(),
            );
        }
        if ui.available_width() >= 400.
            && (!self.home.popular.items.is_empty()
                || !self.for_you.items.is_empty()
                || !self.recs.items.is_empty())
        {
            ScrollArea::vertical()
                .id_salt("showcase")
                .auto_shrink([false, false])
                .show(ui, |ui| self.showcase_page(ui));
            return;
        }
        let wide = home_uses_wide_layout(ui.available_width(), ui.available_height());
        ScrollArea::vertical()
            .id_salt("home-page-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width((ui.available_width() - 12.0).max(200.0));
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        let greeting = self
                            .me
                            .as_ref()
                            .map(|m| theme::display_text(m.name()))
                            .filter(|n| !n.is_empty())
                            .map(|n| format!("Привет, {n}"))
                            .unwrap_or_else(|| "Привет".into());
                        ui.label(
                            RichText::new(greeting)
                                .font(theme::bold(26.0))
                                .color(theme::TEXT),
                        );
                        ui.label(
                            RichText::new(self.social_line())
                                .size(12.0)
                                .color(theme::MUTED),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if pill_button(
                            ui,
                            128.0,
                            32.0,
                            Some(icons::ARROW_CLOCKWISE),
                            "Обновить",
                            theme::SURFACE,
                            theme::TEXT,
                            Some(theme::BORDER),
                        )
                        .on_hover_text("Обновить ленту")
                        .clicked()
                        {
                            self.likes = Page::default();
                            self.playlists = Page::default();
                            self.home = HomeState::default();
                            self.images.retry_failed();
                            self.load_home(true);
                        }
                    });
                });
                ui.add_space(14.0);

                let full_w = ui.available_width();
                let gap = 14.0;
                let popular = self.home.popular.items.clone();
                let popular_loading = self.home.popular.loading;
                let recs = self.recs.items.clone();
                let recs_loading = self.recs.loading;
                let for_you = self.for_you.items.clone();
                let for_you_loading = self.for_you.loading;

                if wide {
                    let card_w = ((full_w - gap * 2.0) / 3.0).floor();
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        self.draw_home_track_card(
                            ui,
                            card_w,
                            "home-popular",
                            "Популярное",
                            "Все",
                            &popular,
                            popular_loading,
                            "Пока нет треков.",
                            Route::HomeSection(HomeSection::Popular),
                        );
                        self.draw_home_track_card(
                            ui,
                            card_w,
                            "home-recs",
                            "Рекомендации",
                            "Все",
                            &recs,
                            recs_loading,
                            "Рекомендаций пока нет.",
                            Route::HomeSection(HomeSection::Recommendations),
                        );
                        self.draw_home_track_card(
                            ui,
                            card_w,
                            "home-for-you",
                            "Для тебя",
                            "Все",
                            &for_you,
                            for_you_loading,
                            "Подбираем треки…",
                            Route::HomeSection(HomeSection::ForYou),
                        );
                    });
                } else {
                    self.draw_home_track_card(
                        ui,
                        full_w,
                        "home-popular",
                        "Популярное",
                        "Все",
                        &popular,
                        popular_loading,
                        "Пока нет треков.",
                        Route::HomeSection(HomeSection::Popular),
                    );
                    ui.add_space(gap);
                    self.draw_home_track_card(
                        ui,
                        full_w,
                        "home-recs",
                        "Рекомендации",
                        "Все",
                        &recs,
                        recs_loading,
                        "Рекомендаций пока нет.",
                        Route::HomeSection(HomeSection::Recommendations),
                    );
                    ui.add_space(gap);
                    self.draw_home_track_card(
                        ui,
                        full_w,
                        "home-for-you",
                        "Для тебя",
                        "Все",
                        &for_you,
                        for_you_loading,
                        "Подбираем треки…",
                        Route::HomeSection(HomeSection::ForYou),
                    );
                }
                ui.add_space(14.0);

                if self.session.is_some() {
                    if wide {
                        let likes_w = ((full_w - gap) * 0.70).floor().max(360.0);
                        let playlists_w = (full_w - gap - likes_w).max(260.0);
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            self.draw_home_likes_card(ui, likes_w);
                            self.draw_home_playlists_card(ui, playlists_w);
                        });
                    } else {
                        self.draw_home_likes_card(ui, full_w);
                        ui.add_space(gap);
                        self.draw_home_playlists_card(ui, full_w);
                    }
                } else {
                    Frame::NONE
                        .fill(theme::SURFACE)
                        .stroke(Stroke::new(1.0, theme::BORDER))
                        .corner_radius(14u8)
                        .inner_margin(18)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.painter().text(
                                    egui::pos2(ui.cursor().left() + 16.0, ui.cursor().top() + 20.0),
                                    Align2::CENTER_CENTER,
                                    icons::SIGN_IN,
                                    FontId::new(24.0, egui::FontFamily::Proportional),
                                    theme::ACCENT,
                                );
                                ui.add_space(42.0);
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new("Войдите в SoundCloud")
                                            .font(theme::semibold(16.0))
                                            .color(theme::TEXT),
                                    );
                                    ui.label(
                                        RichText::new(
                                            "Лайки, плейлисты и рекомендации — в одном окне. Пароль вводится только на сайте SoundCloud.",
                                        )
                                        .size(12.0)
                                        .color(theme::MUTED),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Войти")
                                                    .font(theme::semibold(13.0))
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(theme::ACCENT)
                                            .corner_radius(999.0)
                                            .min_size(Vec2::new(84.0, 34.0)),
                                        )
                                        .clicked()
                                    {
                                        self.login.open = true;
                                    }
                                });
                            });
                        });
                }
                ui.add_space(24.0);
            });
    }

    pub(super) fn draw_home_track_card(
        &mut self,
        ui: &mut Ui,
        width: f32,
        id_salt: &str,
        title: &str,
        action: &str,
        tracks: &Rc<Vec<Track>>,
        loading: bool,
        empty_text: &str,
        open_route: Route,
    ) {
        let inner_w = (width - 28.0).max(100.0);
        let min_inner_h = 244.0;
        let mut open_clicked = false;
        let mut hovered_open = false;
        let card = Frame::NONE
            .fill(theme::SURFACE)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(18.0)
            .inner_margin(Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(inner_w);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    if home_card_header(ui, title, action) {
                        open_clicked = true;
                    }
                    if loading && tracks.is_empty() {
                        self.skeleton_tracks(ui, 4);
                    } else if tracks.is_empty() {
                        ui.add_space(10.0);
                        ui.label(RichText::new(empty_text).size(12.0).color(theme::MUTED));
                    } else {
                        let limit = tracks.len().min(4);
                        for (i, track) in tracks.iter().take(limit).enumerate() {
                            self.draw_artist_track_row(ui, track, i, tracks);
                        }
                    }
                    let used = ui.min_rect().height();
                    let remaining = (min_inner_h - used).max(0.0);
                    if remaining > 1.0 {
                        let (_, resp) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), remaining),
                            Sense::click(),
                        );
                        hovered_open |= resp.hovered();
                        if resp.clicked() {
                            open_clicked = true;
                        }
                        let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    }
                });
            });
        let rect = card.response.rect;
        hovered_open |= home_card_padding(ui, id_salt, rect, &mut open_clicked);
        if hovered_open || ui.rect_contains_pointer(rect) {
            ui.painter().rect_stroke(
                rect,
                18.0,
                Stroke::new(1.0, theme::ACCENT_SOFT),
                egui::StrokeKind::Inside,
            );
        }
        if open_clicked {
            self.navigate(open_route);
        }
    }

    pub(super) fn draw_home_likes_card(&mut self, ui: &mut Ui, width: f32) {
        let inner_w = (width - 28.0).max(100.0);
        let min_inner_h = 280.0;
        let likes = self.likes.items.clone();
        let loading = self.likes.loading;
        let has_next = self.likes.next.is_some();
        let visible = self.home.likes_visible;
        let mut open_clicked = false;
        let mut hovered_open = false;
        let mut show_more = false;
        let card = Frame::NONE
            .fill(theme::SURFACE)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(18.0)
            .inner_margin(Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(inner_w);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    if home_card_header(ui, "Мне нравится", "Все") {
                        open_clicked = true;
                    }
                    if likes.is_empty() {
                        if loading {
                            self.skeleton_tracks(ui, 3);
                        } else {
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new("Понравившиеся треки появятся здесь.")
                                    .size(12.0)
                                    .color(theme::MUTED),
                            );
                        }
                    } else {
                        let limit = visible.min(likes.len());
                        let gap = 10.0;
                        let cols = if inner_w < 560.0 { 1 } else { 2 };
                        let col_w = ((inner_w - gap * (cols - 1) as f32) / cols as f32)
                            .floor()
                            .max(120.0);
                        ScrollArea::vertical()
                            .id_salt("home-likes-scroll")
                            .max_height(212.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_width(inner_w);
                                ui.spacing_mut().item_spacing.y = 4.0;
                                for (row_idx, chunk) in likes[..limit].chunks(cols).enumerate() {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = gap;
                                        for (col_idx, track) in chunk.iter().enumerate() {
                                            let index = row_idx * cols + col_idx;
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(col_w, 50.0),
                                                Layout::left_to_right(Align::Min),
                                                |ui| {
                                                    ui.set_width(col_w);
                                                    self.draw_artist_track_row(
                                                        ui, track, index, &likes,
                                                    );
                                                },
                                            );
                                        }
                                    });
                                }
                            });
                        if visible < likes.len() || has_next || loading {
                            ui.add_space(2.0);
                            let label = if loading {
                                "Загрузка…"
                            } else {
                                "Показать более"
                            };
                            let resp = pill_button(
                                ui,
                                164.0,
                                30.0,
                                None,
                                label,
                                theme::SURFACE_2,
                                if loading { theme::MUTED } else { theme::TEXT },
                                Some(theme::BORDER),
                            );
                            if resp.clicked() && !loading {
                                show_more = true;
                            }
                        }
                    }
                    let used = ui.min_rect().height();
                    let remaining = (min_inner_h - used).max(0.0);
                    if remaining > 1.0 {
                        let (_, resp) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), remaining),
                            Sense::click(),
                        );
                        hovered_open |= resp.hovered();
                        if resp.clicked() {
                            open_clicked = true;
                        }
                        let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    }
                });
            });
        let rect = card.response.rect;
        hovered_open |= home_card_padding(ui, "home-likes", rect, &mut open_clicked);
        if hovered_open || ui.rect_contains_pointer(rect) {
            ui.painter().rect_stroke(
                rect,
                18.0,
                Stroke::new(1.0, theme::ACCENT_SOFT),
                egui::StrokeKind::Inside,
            );
        }
        if show_more {
            self.show_more_home_likes();
        }
        if open_clicked {
            self.navigate(Route::Likes);
        }
    }

    pub(super) fn draw_home_playlists_card(&mut self, ui: &mut Ui, width: f32) {
        let inner_w = (width - 28.0).max(100.0);
        let min_inner_h = 280.0;
        let playlists = self.playlists.items.clone();
        let loading = self.playlists.loading;
        let mut page = self.home.playlist_page;
        let mut expanded = self.home.expanded_playlist;
        let mut open_clicked = false;
        let mut hovered_open = false;
        let card = Frame::NONE
            .fill(theme::SURFACE)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(18.0)
            .inner_margin(Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(inner_w);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    if home_card_header(ui, "Плейлисты", "Все") {
                        open_clicked = true;
                    }
                    if playlists.is_empty() {
                        if loading {
                            self.skeleton_cards(ui, 2);
                        } else {
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new("Плейлисты появятся здесь.")
                                    .size(12.0)
                                    .color(theme::MUTED),
                            );
                        }
                    } else {
                        let inner_gap = 12.0;
                        let desired_cols =
                            (((inner_w + inner_gap) / 202.0).floor() as usize).clamp(2, 4);
                        let cols = desired_cols.min(playlists.len()).max(1);
                        let card_w = ((inner_w - inner_gap * (desired_cols - 1) as f32)
                            / desired_cols as f32
                            - 0.5)
                            .max(120.0);
                        self.draw_artist_albums_carousel(
                            ui,
                            &playlists,
                            cols,
                            card_w,
                            inner_gap,
                            &mut page,
                            &mut expanded,
                        );
                    }
                    let used = ui.min_rect().height();
                    let remaining = (min_inner_h - used).max(0.0);
                    if remaining > 1.0 {
                        let (_, resp) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), remaining),
                            Sense::click(),
                        );
                        hovered_open |= resp.hovered();
                        if resp.clicked() {
                            open_clicked = true;
                        }
                        let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    }
                });
            });
        self.home.playlist_page = page;
        self.home.expanded_playlist = expanded;
        let rect = card.response.rect;
        hovered_open |= home_card_padding(ui, "home-playlists", rect, &mut open_clicked);
        if hovered_open || ui.rect_contains_pointer(rect) {
            ui.painter().rect_stroke(
                rect,
                18.0,
                Stroke::new(1.0, theme::ACCENT_SOFT),
                egui::StrokeKind::Inside,
            );
        }
        if open_clicked {
            self.navigate(Route::Playlists);
        }
    }

    pub(super) fn draw_home_section(&mut self, ui: &mut Ui, section: HomeSection) {
        let (title, subtitle) = match section {
            HomeSection::Popular => ("Популярное", "Треки, которые сейчас набирают популярность"),
            HomeSection::Recommendations => ("Рекомендации", "Подборка треков по вашему вкусу"),
            HomeSection::ForYou => ("Для тебя", "Персональная подборка треков"),
        };
        let (tracks, loading, error) = match section {
            HomeSection::Popular => (
                self.home.popular.items.clone(),
                self.home.popular.loading,
                self.home.popular.error.clone(),
            ),
            HomeSection::Recommendations => (
                self.recs.items.clone(),
                self.recs.loading,
                self.recs.error.clone(),
            ),
            HomeSection::ForYou => (
                self.for_you.items.clone(),
                self.for_you.loading,
                self.for_you.error.clone(),
            ),
        };
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width((ui.available_width() - 12.0).max(200.0));
                self.page_title(ui, title, subtitle);
                if loading && tracks.is_empty() {
                    self.skeleton_tracks(ui, 8);
                    return;
                }
                if let Some(e) = error
                    && tracks.is_empty()
                {
                    if self.error_state(ui, &e, Some("Повторить")) {
                        if self.session.is_some() && self.likes.error.is_some() {
                            self.load_home(true);
                            return;
                        }
                        match section {
                            HomeSection::Popular => {
                                self.home.popular.reset();
                                let seq = self.home_seq;
                                self.backend.popular(seq);
                            }
                            HomeSection::Recommendations => {
                                self.recs = Page::default();
                                self.recs_seed = None;
                            }
                            HomeSection::ForYou => {
                                self.for_you = Page::default();
                                self.for_you_seed = None;
                            }
                        }
                    }
                    return;
                }
                if tracks.is_empty() {
                    self.empty_state(
                        ui,
                        icons::MUSIC_NOTES,
                        "Пока пусто",
                        "Треки появятся здесь позже.",
                    );
                    return;
                }
                for (i, track) in tracks.iter().enumerate() {
                    self.draw_track_row(ui, track, i, &tracks);
                }
            });
    }
}
