use super::*;
const PREVIEW_ROWS: usize = 5;
fn search_columns(hits: &[Hit]) -> [[Option<Hit>; PREVIEW_ROWS]; 3] {
    let mut columns = [[None; PREVIEW_ROWS]; 3];
    for &hit in hits {
        let col = match hit {
            Hit::Track(_) => 0,
            Hit::Artist(_) => 1,
            Hit::Playlist(_) => 2,
        };
        if let Some(slot) = columns[col].iter_mut().find(|h| h.is_none()) {
            *slot = Some(hit);
        }
    }
    columns
}

#[test]
fn columns_keep_rank_and_fixed_category_positions() {
    let columns = search_columns(&[Hit::Playlist(3), Hit::Track(4), Hit::Track(1)]);
    assert_eq!(columns[0][..2], [Some(Hit::Track(4)), Some(Hit::Track(1))]);
    assert_eq!(columns[1], [None; PREVIEW_ROWS]);
    assert_eq!(columns[2][0], Some(Hit::Playlist(3)));
    let full = search_columns(&[Hit::Artist(1); 8]);
    assert_eq!(full[1], [Some(Hit::Artist(1)); PREVIEW_ROWS]);
}

impl App {
    fn mixed_search(&mut self, ui: &mut Ui) {
        let loading = self.search.loading_any() || self.search.submitted.is_empty();
        let failed = self.search.tracks.error.is_some()
            || self.search.users.error.is_some()
            || self.search.playlists.error.is_some();
        if failed
            && ui
                .button("Часть результатов недоступна · Повторить")
                .clicked()
        {
            self.trigger_search();
        }
        if self.search.ranked.is_empty() {
            if loading {
                self.skeleton_tracks(ui, 5);
            } else if !failed {
                self.empty_state(
                    ui,
                    icons::MAGNIFYING_GLASS,
                    "Ничего не найдено",
                    "Попробуйте другой запрос.",
                );
            }
            return;
        }
        ScrollArea::vertical()
            .id_salt(("mixed", self.search.seq))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width() - 12.);
                ui.spacing_mut().item_spacing.y = 2.;
                let count = self.search.ranked.len();
                let top = count.min(4);
                Frame::NONE
                    .fill(theme::SURFACE)
                    .corner_radius(16.)
                    .inner_margin(8)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        for i in 0..top {
                            let hit = self.search.ranked[i];
                            self.draw_hit(ui, hit);
                        }
                    });
                if count > top {
                    let columns = search_columns(&self.search.ranked[top..]);
                    let rows = columns
                        .iter()
                        .map(|col| col.iter().flatten().count())
                        .max()
                        .unwrap_or(0);
                    let categories = [
                        (SearchTab::Tracks, "Треки"),
                        (SearchTab::Users, "Артисты"),
                        (SearchTab::Playlists, "Плейлисты"),
                    ];
                    ui.add_space(14.);
                    ui.spacing_mut().item_spacing.x = 14.;
                    ui.columns(3, |uis| {
                        for (i, (tab, label)) in categories.into_iter().enumerate() {
                            let ui = &mut uis[i];
                            Frame::NONE.inner_margin(10).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.set_min_height(34. + rows as f32 * 60.);
                                ui.spacing_mut().item_spacing = Vec2::new(4., 2.);
                                if home_card_header(ui, label, "Все") {
                                    self.select_search_tab(tab);
                                }
                                ui.add_space(4.);
                                if columns[i][0].is_none() {
                                    ui.label(
                                        RichText::new(if loading {
                                            "Поиск…"
                                        } else {
                                            "Других результатов нет"
                                        })
                                        .size(12.)
                                        .color(theme::MUTED),
                                    );
                                }
                                for hit in columns[i].into_iter().flatten() {
                                    self.column_hit(ui, hit);
                                }
                            });
                        }
                    });
                }
                if loading {
                    ui.label("Ищем ещё…");
                }
            });
    }
    fn column_hit(&mut self, ui: &mut Ui, hit: Hit) {
        if let Hit::Track(i) = hit {
            let tracks = self.search.tracks.items.clone();
            self.draw_track_row(ui, &tracks[i], i, &tracks);
            return;
        }
        let (r, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 58.), Sense::click());
        if !ui.is_rect_visible(r) {
            return;
        }
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.hovered() {
            ui.painter()
                .rect_filled(r.shrink2(Vec2::new(0., 2.)), 10., theme::SURFACE_2);
        }
        let users = self.search.users.items.clone();
        let playlists = self.search.playlists.items.clone();
        let (title, details, url, radius) = match hit {
            Hit::Artist(i) => {
                let u = &users[i];
                (
                    u.name(),
                    u.followers_count.map_or_else(
                        || "Артист".into(),
                        |n| format!("{} подписчиков", format_count(n)),
                    ),
                    u.avatar_url.as_deref(),
                    22,
                )
            }
            Hit::Playlist(i) => {
                let p = &playlists[i];
                let owner = p.user.as_ref().map(User::name).unwrap_or("SoundCloud");
                (
                    p.title(),
                    [p.stats(), owner.to_owned()]
                        .into_iter()
                        .filter(|x| !x.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · "),
                    p.cover_url(),
                    8,
                )
            }
            Hit::Track(_) => unreachable!(),
        };
        self.draw_cover_at(
            ui,
            Rect::from_min_size(r.min + Vec2::new(8., 7.), Vec2::splat(44.)),
            url,
            radius,
        );
        for (text, font, y, color) in [
            (title, theme::semibold(14.), 20., theme::TEXT),
            (
                details.as_str(),
                FontId::proportional(11.5),
                38.,
                theme::MUTED,
            ),
        ] {
            let g = elided_galley(ui, text, font, color, r.width() - 73.);
            ui.painter()
                .galley(r.min + Vec2::new(65., y - g.size().y * 0.5), g, color);
        }
        if resp.on_hover_text(title).clicked() {
            match hit {
                Hit::Artist(i) => self.navigate(Route::User(users[i].clone())),
                Hit::Playlist(i) => self.navigate(Route::Playlist(playlists[i].id)),
                _ => {}
            }
        }
    }
    fn draw_hit(&mut self, ui: &mut Ui, hit: Hit) {
        match hit {
            Hit::Artist(i) => self.draw_user_result_row(ui, &self.search.users.items.clone()[i]),
            Hit::Track(i) => {
                let tracks = self.search.tracks.items.clone();
                self.draw_track_row(ui, &tracks[i], i, &tracks);
            }
            Hit::Playlist(i) => self.playlist_hit(ui, &self.search.playlists.items.clone()[i]),
        }
    }
    fn playlist_hit(&mut self, ui: &mut Ui, p: &Playlist) {
        let (r, resp) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 64.), Sense::click());
        if !ui.is_rect_visible(r) {
            return;
        }
        if resp.hovered() {
            ui.painter().rect_filled(r, 10., theme::SURFACE_2);
        }
        self.draw_cover_at(
            ui,
            Rect::from_min_size(r.min + egui::vec2(8., 8.), Vec2::splat(48.)),
            p.cover_url(),
            8,
        );
        let g = elided_galley(
            ui,
            p.title(),
            theme::semibold(15.),
            theme::TEXT,
            r.width() - 86.,
        );
        ui.painter()
            .galley(r.min + egui::vec2(70., 12.), g, theme::TEXT);
        let sub = [
            "Плейлист".to_string(),
            p.stats(),
            p.user
                .as_ref()
                .map(User::name)
                .unwrap_or("SoundCloud")
                .to_string(),
        ]
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let g = elided_galley(
            ui,
            &sub,
            FontId::proportional(12.),
            theme::MUTED,
            r.width() - 86.,
        );
        ui.painter()
            .galley(r.min + egui::vec2(70., 35.), g, theme::MUTED);
        if resp.clicked() {
            self.navigate(Route::Playlist(p.id));
        }
    }

    fn select_search_tab(&mut self, tab: SearchTab) {
        if self.search.tab != tab {
            self.search.tab = tab;
            self.search.tab_changed = Some(Instant::now());
        }
        self.trigger_search();
    }

    pub(super) fn draw_search(&mut self, ui: &mut Ui) {
        #[cfg(feature = "playback-bench")]
        if crate::bench::scrolling() && self.search.query.is_empty() {
            self.search.tab = SearchTab::Tracks;
            self.search.query = "Scroll test".into();
            self.search.submitted = self.search.query.clone();
            self.search.tracks.loaded = true;
            self.search.tracks.items = Rc::new(
                (1..=1000)
                    .map(|id| Track {
                        id,
                        title: format!("Трек {id} — Music • 𝖅𝖆𝖒𝖊𝖈𝖍𝖐𝖆𝖆"),
                        duration: Some(120000 + id * 173),
                        user: Some(User {
                            id,
                            username: format!("Исполнитель {}", id % 27),
                            ..Default::default()
                        }),
                        ..Default::default()
                    })
                    .collect(),
            );
        }
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                self.page_title(ui, "Поиск", "Каталог SoundCloud");
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (name, tab) in [
                    ("Плейлисты", SearchTab::Playlists),
                    ("Артисты", SearchTab::Users),
                    ("Треки", SearchTab::Tracks),
                    ("Все", SearchTab::All),
                ] {
                    if tab_button(ui, name, self.search.tab == tab).clicked() {
                        self.select_search_tab(tab);
                    }
                }
            });
        });

        if self.search.query.trim().is_empty() {
            self.empty_state(
                ui,
                icons::MAGNIFYING_GLASS,
                "Найдите что-нибудь",
                "Треки, артисты и плейлисты SoundCloud. Введите запрос в строке поиска выше.",
            );
            ui.add_space(10.0);
            let labels = ["phonk", "lo-fi", "house", "ambient", "jazz", "hype"];
            let font = egui::FontId::proportional(12.0);
            let chip_pad = ui.spacing().button_padding.x * 2.0;
            let gap = ui.spacing().item_spacing.x;
            let widths: Vec<f32> = labels
                .iter()
                .map(|q| {
                    ui.fonts_mut(|f| {
                        f.layout_no_wrap((*q).to_owned(), font.clone(), theme::TEXT)
                            .size()
                            .x
                            + chip_pad
                    })
                })
                .collect();
            let total: f32 = widths.iter().sum::<f32>() + gap * (labels.len() - 1) as f32;
            ui.horizontal(|ui| {
                ui.add_space(((ui.available_width() - total) * 0.5 - gap).max(0.0));
                for (q, w) in labels.iter().zip(widths.iter()) {
                    if ui
                        .add(
                            egui::Button::new(RichText::new(*q).size(12.0))
                                .corner_radius(999.0)
                                .fill(theme::SURFACE)
                                .min_size(Vec2::new(*w, 30.0)),
                        )
                        .clicked()
                    {
                        self.search.query = q.to_string();
                        self.search.submitted = String::new();
                        self.trigger_search();
                    }
                }
            });
            return;
        }

        showcase::fade(ui, self.search.tab_changed);
        match self.search.tab {
            SearchTab::All => self.mixed_search(ui),
            SearchTab::Tracks => {
                if self.search.tracks.loading && self.search.tracks.items.is_empty() {
                    self.skeleton_tracks(ui, 7);
                    return;
                }
                if let Some(e) = self.search.tracks.error.clone() {
                    if self.search.tracks.items.is_empty() {
                        if self.error_state(ui, &e, Some("Повторить")) {
                            self.search.tracks.begin();
                            self.backend.search_tracks(
                                self.search.seq,
                                self.search.submitted.clone(),
                                false,
                                None,
                            );
                        }
                        return;
                    }
                }
                let tracks = self.search.tracks.items.clone();
                if tracks.is_empty() {
                    self.empty_state(
                        ui,
                        icons::MUSIC_NOTES,
                        "Ничего не найдено",
                        "Попробуйте другой запрос.",
                    );
                } else {
                    self.draw_track_page(ui, &tracks, TrackListKind::Search);
                }
            }
            SearchTab::Playlists => {
                if self.search.playlists.loading && self.search.playlists.items.is_empty() {
                    self.skeleton_cards(ui, 6);
                    return;
                }
                if self.search.playlists.error.is_some() && self.search.playlists.items.is_empty() {
                    if ui.button("Повторить поиск плейлистов").clicked() {
                        self.trigger_search();
                    }
                    return;
                }
                let playlists = self.search.playlists.items.clone();
                if playlists.is_empty() {
                    self.empty_state(
                        ui,
                        icons::PLAYLIST,
                        "Плейлистов не найдено",
                        "Попробуйте другой запрос.",
                    );
                } else {
                    ScrollArea::vertical().id_salt("search-pl").show(ui, |ui| {
                        self.draw_playlist_grid(ui, &playlists, playlists.len());
                        if self.search.playlists.next.is_some()
                            && ui.button("Показать ещё").clicked()
                        {
                            self.load_more_search();
                        }
                    });
                }
            }
            SearchTab::Users => {
                if self.search.users.loading && self.search.users.items.is_empty() {
                    self.skeleton_tracks(ui, 6);
                    return;
                }
                if let Some(e) = self.search.users.error.clone() {
                    if self.search.users.items.is_empty() {
                        if self.error_state(ui, &e, Some("Повторить")) {
                            self.search.users.begin();
                            self.backend.search_users(
                                self.search.seq,
                                self.search.submitted.clone(),
                                false,
                                None,
                            );
                        }
                        return;
                    }
                }
                let users = self.search.users.items.clone();
                if users.is_empty() {
                    self.empty_state(
                        ui,
                        icons::USER,
                        "Артистов не найдено",
                        "Попробуйте другой запрос.",
                    );
                } else {
                    ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width((ui.available_width() - 12.0).max(200.0));
                            for user in users.iter() {
                                self.draw_user_result_row(ui, user);
                            }
                            if self.search.users.next.is_some()
                                && ui.button("Показать ещё").clicked()
                            {
                                self.load_more_search();
                            }
                        });
                }
            }
        }
    }

    pub(super) fn draw_user_result_row(&mut self, ui: &mut Ui, user: &User) {
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 64.0), Sense::click());
        if !ui.is_rect_visible(rect) {
            return;
        }
        if resp.hovered() {
            ui.painter().rect_filled(rect, 10.0, theme::SURFACE);
        }
        let cover = Rect::from_min_size(rect.left_top() + Vec2::new(8.0, 8.0), Vec2::splat(48.0));
        self.draw_cover_at(ui, cover, user.avatar_url.as_deref(), 24);
        let text_left = cover.right() + 14.0;
        let max_w = (rect.right() - text_left - 14.0).max(40.0);
        let name = elided_galley(ui, user.name(), theme::semibold(14.5), theme::TEXT, max_w);
        ui.painter().galley(
            egui::pos2(text_left, rect.center().y - 9.0 - name.size().y * 0.5),
            name,
            theme::TEXT,
        );
        let mut bits = vec![String::from("Артист")];
        if let Some(f) = user.followers_count {
            bits.push(format!("{} подписчиков", format_count(f)));
        }
        if let Some(t) = user.track_count {
            bits.push(format!("{} треков", format_count(t)));
        }
        if !bits.is_empty() {
            let sub = elided_galley(
                ui,
                &bits.join(" · "),
                FontId::proportional(11.5),
                theme::MUTED,
                max_w,
            );
            ui.painter().galley(
                egui::pos2(text_left, rect.center().y + 10.0 - sub.size().y * 0.5),
                sub,
                theme::MUTED,
            );
        }
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            self.navigate(Route::User(user.clone()));
        }
    }
}
