use super::*;
impl App {
    pub(super) fn draw_artist_list(&mut self, ui: &mut Ui, user: User, popular: bool) {
        self.page_title(
            ui,
            if popular {
                "Популярные треки"
            } else {
                "Последние треки"
            },
            user.name(),
        );
        if let Some(msg) = self.artist_tracks.error.clone() {
            ui.label(msg);
            if ui.button("Повторить").clicked() {
                self.more_artist_tracks();
            }
        }
        let tracks = self.artist_tracks.items.clone();
        if !tracks.is_empty() {
            self.draw_track_page(ui, &tracks, TrackListKind::Artist);
        } else if self.artist_tracks.loading {
            self.skeleton_tracks(ui, 6);
        } else if self.artist_tracks.error.is_none() {
            ui.label("Треков пока нет");
        }
    }
    fn artist_section(&mut self, ui: &mut Ui, profile: &UserProfileData, popular: bool) {
        if home_card_header(
            ui,
            if popular {
                "Популярные треки"
            } else {
                "Последние треки"
            },
            "Все",
        ) {
            self.navigate(Route::ArtistTracks(profile.user.clone(), popular));
        }
        ui.add_space(6.);
    }

    pub(super) fn draw_user(&mut self, ui: &mut Ui, user: User) {
        let (loading, error, data, mut expanded, mut show_all, mut album_page) =
            match &self.user_view {
                Some(v) if v.user.id == user.id => (
                    v.loading,
                    v.error.clone(),
                    v.data.clone(),
                    v.expanded_album,
                    v.show_all_tracks,
                    v.album_page,
                ),
                _ => {
                    self.user_view = Some(UserView {
                        links: Vec::new(),
                        user: user.clone(),
                        data: None,
                        loading: true,
                        error: None,
                        expanded_album: None,
                        show_all_tracks: false,
                        album_page: 0,
                    });
                    self.backend.user_profile(user);
                    return;
                }
            };
        if loading && data.is_none() {
            self.skeleton_tracks(ui, 6);
            return;
        }
        if let Some(e) = error {
            if data.is_none() {
                if self.error_state(ui, &e, Some("Повторить")) {
                    self.user_view = Some(UserView {
                        links: Vec::new(),
                        user: user.clone(),
                        data: None,
                        loading: true,
                        error: None,
                        expanded_album: None,
                        show_all_tracks: false,
                        album_page: 0,
                    });
                    self.backend.user_profile(user);
                }
                return;
            }
        }
        let Some(profile) = data else {
            return;
        };
        let avail_w = ui.available_width();
        let avail_h = ui.available_height();
        let wide = avail_w >= 1040.0 && avail_w >= avail_h * 1.2;

        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width((ui.available_width() - 12.0).max(300.0));
                self.draw_artist_header(ui, &profile, wide);
                ui.add_space(if wide { 8.0 } else { 18.0 });
                if wide {
                    self.draw_artist_wide_columns(
                        ui,
                        &profile,
                        &mut expanded,
                        &mut show_all,
                        &mut album_page,
                    );
                } else {
                    if !profile.popular.is_empty() {
                        self.artist_section(ui, &profile, true);
                        let tracks = &profile.popular;
                        for (i, track) in tracks.iter().enumerate() {
                            self.draw_track_row(ui, track, i, tracks);
                        }
                        ui.add_space(14.0);
                    }
                    if !profile.latest.is_empty() {
                        self.artist_section(ui, &profile, false);
                        let limit = if show_all {
                            profile.latest.len()
                        } else {
                            profile.latest.len().min(6)
                        };
                        let tracks = &profile.latest[..limit];
                        for (i, track) in tracks.iter().enumerate() {
                            self.draw_track_row(ui, track, i, tracks);
                        }
                        if profile.latest.len() > 6 {
                            ui.add_space(6.0);
                            let label = if show_all {
                                "Свернуть"
                            } else {
                                "Показать все треки"
                            };
                            if pill_button(
                                ui,
                                186.0,
                                32.0,
                                None,
                                label,
                                theme::SURFACE_2,
                                theme::TEXT,
                                Some(theme::BORDER),
                            )
                            .clicked()
                            {
                                show_all = !show_all;
                            }
                        }
                        ui.add_space(14.0);
                    }
                    if !profile.albums.is_empty() {
                        self.section_header(ui, "Альбомы", None);
                        self.draw_artist_albums(
                            ui,
                            &profile.albums,
                            &mut album_page,
                            &mut expanded,
                        );
                    }
                }
                if profile.popular.is_empty()
                    && profile.latest.is_empty()
                    && profile.albums.is_empty()
                {
                    self.empty_state(
                        ui,
                        icons::MUSIC_NOTES,
                        "Пока тихо",
                        "У этого артиста пока нет опубликованных треков.",
                    );
                }
            });

        if let Some(view) = &mut self.user_view {
            if view.user.id == user.id {
                view.loading = false;
                view.expanded_album = expanded;
                view.show_all_tracks = show_all;
                view.album_page = album_page;
            }
        }
    }

    pub(super) fn draw_artist_wide_columns(
        &mut self,
        ui: &mut Ui,
        profile: &UserProfileData,
        expanded: &mut Option<u64>,
        show_all: &mut bool,
        album_page: &mut usize,
    ) {
        let total_w = ui.available_width();
        let gap = 22.0;
        let album_w = (total_w * 0.37).clamp(350.0, 480.0);
        let remain = (total_w - album_w - gap * 2.0).max(420.0);
        let popular_w = (remain * 0.55).floor();
        let latest_w = (remain - popular_w).max(180.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.vertical(|ui| {
                ui.set_width(popular_w);
                ui.spacing_mut().item_spacing.y = 4.0;
                if !profile.popular.is_empty() {
                    self.artist_section(ui, &profile, true);
                    let tracks = &profile.popular[..profile.popular.len().min(6)];
                    for (i, track) in tracks.iter().enumerate() {
                        self.draw_artist_track_row(ui, track, i, tracks);
                    }
                }
            });
            ui.vertical(|ui| {
                ui.set_width(latest_w);
                ui.spacing_mut().item_spacing.y = 4.0;
                if !profile.latest.is_empty() {
                    self.artist_section(ui, &profile, false);
                    let limit = if *show_all {
                        profile.latest.len()
                    } else {
                        profile.latest.len().min(5)
                    };
                    let tracks = &profile.latest[..limit];
                    for (i, track) in tracks.iter().enumerate() {
                        self.draw_artist_track_row(ui, track, i, tracks);
                    }
                    if profile.latest.len() > 5 {
                        ui.add_space(6.0);
                        let label = if *show_all {
                            "Свернуть"
                        } else {
                            "Показать все треки"
                        };
                        if pill_button(
                            ui,
                            176.0,
                            28.0,
                            None,
                            label,
                            theme::SURFACE_2,
                            theme::TEXT,
                            Some(theme::BORDER),
                        )
                        .clicked()
                        {
                            *show_all = !*show_all;
                        }
                    }
                }
            });
            ui.vertical(|ui| {
                ui.set_width(album_w);
                if !profile.albums.is_empty() {
                    self.section_header(ui, "Альбомы", None);
                    let total = profile.albums.len();
                    let cols = total.min(2).max(1);
                    let inner_gap = 12.0;
                    let card_w =
                        ((album_w - inner_gap * (cols - 1) as f32) / cols as f32 - 0.5).max(150.0);
                    self.draw_artist_albums_carousel(
                        ui,
                        &profile.albums,
                        cols,
                        card_w,
                        inner_gap,
                        album_page,
                        expanded,
                    );
                }
            });
        });
    }

    pub(super) fn draw_artist_header(
        &mut self,
        ui: &mut Ui,
        profile: &UserProfileData,
        compact: bool,
    ) {
        let user = &profile.user;
        let width = ui.available_width().max(300.0);
        let (height, avatar_size, avatar_left, avatar_bottom, text_top) = if compact {
            (154.0, 82.0, 20.0, 9.0, 28.0)
        } else {
            (232.0, 116.0, 24.0, 18.0, 72.0)
        };
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
        let bg_url = user
            .cover_url()
            .or_else(|| profile.albums.first().and_then(|p| p.cover_url()))
            .or_else(|| profile.latest.first().and_then(|t| t.cover_url()))
            .map(upgrade_art_url);
        ui.painter().rect_filled(rect, 18.0, theme::SURFACE);
        if let Some(url) = bg_url
            && let Some(tex) = self.images.get(ui.ctx(), &url, &self.backend)
        {
            egui::Image::new(egui::load::SizedTexture::new(tex.id(), rect.size()))
                .corner_radius(18)
                .tint(Color32::from_white_alpha(155))
                .paint_at(ui, rect);
        }
        // Smooth vertical fade from the cover into the page background.
        let top_color = Color32::from_rgba_unmultiplied(14, 14, 16, 28);
        let bottom_color = Color32::from_rgba_unmultiplied(14, 14, 16, 248);
        let mut mesh = egui::Mesh::default();
        mesh.vertices = vec![
            egui::epaint::Vertex {
                pos: rect.left_top(),
                uv: egui::epaint::WHITE_UV,
                color: top_color,
            },
            egui::epaint::Vertex {
                pos: rect.right_top(),
                uv: egui::epaint::WHITE_UV,
                color: top_color,
            },
            egui::epaint::Vertex {
                pos: rect.left_bottom(),
                uv: egui::epaint::WHITE_UV,
                color: bottom_color,
            },
            egui::epaint::Vertex {
                pos: rect.right_bottom(),
                uv: egui::epaint::WHITE_UV,
                color: bottom_color,
            },
        ];
        mesh.indices = vec![0, 1, 2, 1, 3, 2];
        ui.painter().add(egui::Shape::mesh(mesh));
        ui.painter().rect_stroke(
            rect,
            18.0,
            Stroke::new(1.0, theme::BORDER),
            egui::StrokeKind::Inside,
        );

        let avatar_rect = Rect::from_min_size(
            egui::pos2(
                rect.left() + avatar_left,
                rect.bottom() - avatar_size - avatar_bottom,
            ),
            Vec2::splat(avatar_size),
        );
        let avatar_url = user.avatar_url.as_deref().map(upgrade_art_url);
        self.draw_cover_at(ui, avatar_rect, avatar_url.as_deref(), 58);
        if ui
            .interact(
                avatar_rect,
                ui.scope_id().with("zoom-avatar"),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            self.now.zoom = avatar_url.clone();
        }
        let center = avatar_rect.center();
        ui.painter()
            .circle_stroke(center, avatar_size * 0.5 + 1.5, Stroke::new(3.0, theme::BG));
        ui.painter().circle_stroke(
            center,
            avatar_size * 0.5 + 3.0,
            Stroke::new(1.0, theme::BORDER),
        );

        let links = self
            .user_view
            .as_ref()
            .filter(|v| v.user.id == user.id)
            .map_or(&[][..], |v| v.links.as_slice());
        let link_width = if links.is_empty() {
            0.
        } else {
            (width * 0.22).clamp(110., 200.).min((width - 535.).max(0.))
        };
        if link_width > 0. {
            let area = Rect::from_min_max(
                egui::pos2(rect.right() - link_width - 18., rect.top() + text_top),
                rect.right_bottom() - egui::vec2(16., 12.),
            );
            if artist_links(ui, area, links, user.id) {
                self.toast("Не удалось открыть ссылку", ToastKind::Error);
            }
        }
        let text_rect = Rect::from_min_max(
            egui::pos2(avatar_rect.right() + 22.0, rect.top() + text_top),
            egui::pos2(rect.right() - 24.0 - link_width, rect.bottom() - 12.0),
        );
        let first_track = profile.latest.first().or(profile.popular.first());
        let context_tracks = if profile.latest.is_empty() {
            &profile.popular
        } else {
            &profile.latest
        };
        let following = self.following_ids.contains(&user.id);
        let pending =
            self.follow_pending.contains(&user.id) || self.subscriptions.loading || self.refreshing;
        let unknown = !self.subscriptions.loaded;
        let can_follow = self.session.is_some() && self.me.as_ref().map(|m| m.id) != Some(user.id);
        let target_user = user;
        let mut child_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(text_rect)
                .layout(Layout::top_down(Align::Min)),
        );
        let ui = &mut child_ui;
        {
            ui.spacing_mut().item_spacing.y = if compact { 3.0 } else { 4.0 };
            ui.add(
                egui::Label::new(
                    RichText::new(theme::display_text(user.name()))
                        .font(theme::bold(28.0))
                        .color(theme::TEXT),
                )
                .truncate(),
            );
            let mut bits = vec![format!(
                "{} подписчиков",
                format_count(user.followers_count.unwrap_or(0))
            )];
            if let Some(count) = user.track_count {
                bits.push(format!("{} треков", format_count(count)));
            }
            if !profile.albums.is_empty() {
                bits.push(format!("{} релизов", profile.albums.len()));
            }
            ui.label(
                RichText::new(bits.join(" · "))
                    .size(12.0)
                    .color(theme::MUTED),
            );
            if let Some(desc) = user
                .description
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty())
            {
                let id = Id::unique(("artist-description", user.id));
                if ui
                    .add(
                        egui::Label::new(
                            RichText::new(theme::display_text(desc))
                                .size(11.5)
                                .color(theme::MUTED),
                        )
                        .truncate()
                        .sense(Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Прочитать полностью")
                    .clicked()
                {
                    ui.ctx().data_mut(|d| d.insert_temp(id, true));
                }
                if ui
                    .ctx()
                    .data(|d| d.get_temp::<bool>(id).unwrap_or_default())
                {
                    let modal = egui::Modal::new(id)
                        .frame(theme::card().inner_margin(18))
                        .show(ui.ctx(), |ui| {
                            ui.set_width(500f32.min(ui.ctx().content_rect().width() - 60.));
                            ui.heading(theme::display_text(user.name()));
                            ui.add_space(10.);
                            ScrollArea::vertical()
                                .max_height(ui.ctx().content_rect().height() * 0.55)
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(theme::display_text(desc))
                                            .wrap()
                                            .selectable(true),
                                    );
                                });
                            ui.button("Закрыть").clicked()
                        });
                    if modal.inner || modal.should_close() {
                        ui.ctx().data_mut(|d| d.remove::<bool>(id));
                    }
                }
            } else {
                ui.add_space(if compact { 1.0 } else { 2.0 });
            }
            ui.add_space(if compact { 4.0 } else { 6.0 });
            let button_h = if compact { 36.0 } else { 38.0 };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if let Some(track) = first_track {
                    if pill_button(
                        ui,
                        132.0,
                        button_h,
                        Some(icons::PLAY),
                        "Слушать",
                        theme::ACCENT,
                        Color32::WHITE,
                        None,
                    )
                    .clicked()
                    {
                        self.play_track(track.clone(), context_tracks.clone(), 0);
                    }
                } else if pill_button(
                    ui,
                    132.0,
                    button_h,
                    Some(icons::PLAY),
                    "Слушать",
                    theme::SURFACE_2,
                    theme::DIM,
                    Some(theme::BORDER),
                )
                .clicked()
                {
                }
                if can_follow {
                    let (fill, color, border) = if following {
                        (theme::SURFACE_2, theme::TEXT, theme::BORDER)
                    } else {
                        (theme::SURFACE_2, theme::ACCENT_SOFT, theme::ACCENT_SOFT)
                    };
                    let label = if pending {
                        "…"
                    } else if unknown {
                        "Проверить статус"
                    } else if following {
                        "Вы подписаны"
                    } else {
                        "Подписаться"
                    };
                    if pill_button(
                        ui,
                        156.0,
                        button_h,
                        Some(if following { icons::CHECK } else { icons::USER }),
                        label,
                        fill,
                        color,
                        Some(border),
                    )
                    .clicked()
                        && !pending
                    {
                        if unknown {
                            self.load_followings();
                        } else {
                            self.follow_pending.insert(target_user.id);
                            self.pending_follow = Some((target_user.clone(), !following));
                        }
                    }
                }
            });
        }
    }

    pub(super) fn draw_artist_albums(
        &mut self,
        ui: &mut Ui,
        albums: &[Playlist],
        page: &mut usize,
        expanded: &mut Option<u64>,
    ) {
        let gap = 16.0;
        let avail = ui.available_width();
        let total = albums.len();
        if total == 0 {
            return;
        }
        let cols = (((avail + gap) / (280.0 + gap)).floor().clamp(1.0, 4.0) as usize)
            .min(total)
            .max(1);
        let width = ((avail - gap * (cols - 1) as f32) / cols as f32 - 0.5).clamp(220.0, 420.0);
        self.draw_artist_albums_carousel(ui, albums, cols, width, gap, page, expanded);
    }

    pub(super) fn draw_artist_albums_carousel(
        &mut self,
        ui: &mut Ui,
        albums: &[Playlist],
        cols: usize,
        card_w: f32,
        gap: f32,
        page: &mut usize,
        expanded: &mut Option<u64>,
    ) {
        let total = albums.len();
        if total == 0 {
            return;
        }
        let cols = cols.min(total).max(1);
        let pages = total.div_ceil(cols);
        if *page >= pages {
            *page = pages - 1;
        }

        let row_start = ui.cursor().min;
        let animation = ui.scope_id().with(("album-motion", albums[0].id));
        let motion = ui
            .ctx()
            .data(|d| d.get_temp::<(Instant, f32, usize)>(animation));
        let mut shift = 0.;
        let mut opacity = 1.;
        if let Some((start, dir, old_page)) = motion {
            let t = (start.elapsed().as_secs_f32() / 0.38).min(1.);
            if t < 0.35 && old_page < pages {
                let u = t / 0.35;
                shift = -dir * 28. * u * u;
                opacity = 1. - u * u;
            } else {
                let tail = ((1. - t) / 0.65).clamp(0., 1.).powi(3);
                shift = dir * 30. * tail;
                opacity = 1. - tail;
            }
            if t < 1. {
                ui.ctx().request_repaint();
            }
        }
        let visible_page = motion
            .filter(|(at, _, old)| at.elapsed().as_secs_f32() < 0.133 && *old < pages)
            .map_or(*page, |(_, _, old)| old);
        let start = visible_page * cols;
        let end = (start + cols).min(total);
        let available = ui.available_width();
        let gutter = if pages > 1 { 33. } else { 0. };
        let width = ((available - 2. * gutter - gap * (cols - 1) as f32) / cols as f32).min(card_w);
        let occupied = width * (end - start) as f32 + gap * (end - start - 1) as f32;
        let inset = (available - occupied) * 0.5;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(gap, 0.);
            ui.multiply_opacity(opacity);
            if visible_page != *page {
                ui.disable();
            }
            ui.add_space(inset + shift);
            for p in &albums[start..end] {
                self.draw_album_card(ui, p, width, expanded);
            }
        });

        if pages > 1 {
            for (left, cx) in [
                (true, row_start.x + inset - gutter * 0.5),
                (false, row_start.x + available - inset + gutter * 0.5),
            ] {
                if (left && *page == 0) || (!left && *page + 1 >= pages) {
                    continue;
                }
                let center = egui::pos2(cx, row_start.y + width * 0.5);
                if showcase::hero_arrow(ui, animation.with(left), center, left) {
                    let old_page = *page;
                    *page = if left { *page - 1 } else { *page + 1 };
                    *expanded = None;
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(
                            animation,
                            (Instant::now(), if left { -1_f32 } else { 1. }, old_page),
                        )
                    });
                    ui.ctx().request_repaint();
                }
            }
        }
    }

    pub(super) fn draw_album_card(
        &mut self,
        ui: &mut Ui,
        p: &Playlist,
        width: f32,
        expanded: &mut Option<u64>,
    ) {
        let inner_w = (width - 18.0).max(1.0);
        Frame::NONE
            .fill(theme::SURFACE)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(16.0)
            .inner_margin(8)
            .show(ui, |ui| {
                ui.set_width(inner_w);
                ui.vertical(|ui| {
                    ui.set_width(inner_w);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let (cover_rect, cover_resp) =
                        ui.allocate_exact_size(Vec2::splat(inner_w), Sense::click());
                    self.draw_cover_at(ui, cover_rect, p.cover_url(), 12);
                    let cover_hovered =
                        cover_resp.hovered() || ui.rect_contains_pointer(cover_rect);
                    if cover_hovered {
                        ui.painter()
                            .rect_filled(cover_rect, 12.0, Color32::from_black_alpha(90));
                        let center = cover_rect.center();
                        ui.painter().circle_filled(center, 22.0, theme::SURFACE_2);
                        ui.painter().text(
                            center,
                            Align2::CENTER_CENTER,
                            icons::ARROW_SQUARE_OUT,
                            FontId::proportional(18.0),
                            Color32::WHITE,
                        );
                        ui.painter().rect_stroke(
                            cover_rect,
                            12.0,
                            Stroke::new(1.5, theme::ACCENT_SOFT),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if cover_resp.secondary_clicked() {
                        self.now.zoom = p.cover_url().map(upgrade_art_url);
                    }
                    cover_resp
                        .clone()
                        .on_hover_text("Открыть альбом · ПКМ — увеличить обложку");
                    if cover_resp.clicked() {
                        self.navigate(Route::Playlist(p.id));
                    }
                    ui.add_space(1.0);
                    let title_galley =
                        elided_galley(ui, p.title(), theme::semibold(15.0), theme::TEXT, inner_w);
                    let (title_rect, title_resp) = ui.allocate_exact_size(
                        Vec2::new(inner_w, title_galley.size().y.max(20.0)),
                        Sense::click(),
                    );
                    let title_color = if title_resp.hovered() {
                        theme::ACCENT_SOFT
                    } else {
                        theme::TEXT
                    };
                    ui.painter().galley(
                        egui::pos2(
                            title_rect.left(),
                            title_rect.center().y - title_galley.size().y * 0.5,
                        ),
                        title_galley,
                        title_color,
                    );
                    if title_resp.clicked() {
                        self.navigate(Route::Playlist(p.id));
                    }
                    let kind = if matches!(p.set_type.as_deref(), Some("album" | "ep" | "single"))
                        || p.is_album == Some(true)
                    {
                        "Альбом"
                    } else {
                        "Плейлист"
                    };
                    let tracks_count = p.track_count.unwrap_or(p.tracks.len() as u64);
                    ui.label(
                        RichText::new(format!("{} · {} треков", kind, tracks_count))
                            .size(12.0)
                            .color(theme::MUTED),
                    );
                    let show_all = *expanded == Some(p.id);
                    if p.tracks.is_empty() {
                        ui.label(
                            RichText::new("Список треков недоступен")
                                .size(12.5)
                                .color(theme::DIM),
                        );
                    } else {
                        let reveal = ui.ctx().animate_bool_with_time(
                            ui.scope_id().with(("album-list", p.id)),
                            show_all,
                            0.32,
                        );
                        let count = p.tracks.len();
                        let rows = count.min(3) as f32 + count.saturating_sub(3) as f32 * reveal;
                        let (list, _) = ui.allocate_exact_size(
                            Vec2::new(inner_w, rows * 27. - 2.),
                            Sense::hover(),
                        );
                        let mut body = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(list)
                                .id_salt(("album-rows", p.id)),
                        );
                        let clip = list.intersect(ui.clip_rect());
                        body.set_clip_rect(clip);
                        let first = ((clip.top() - list.top()) / 27.).floor() as usize;
                        let last = ((clip.bottom() - list.top()) / 27.).ceil() as usize;
                        for index in first..last.min(count) {
                            let ui = &mut body;
                            let track = &p.tracks[index];
                            let row_rect = Rect::from_min_size(
                                list.min + Vec2::new(0., index as f32 * 27.),
                                Vec2::new(inner_w, 25.),
                            );
                            let row_resp =
                                ui.interact(row_rect, ui.scope_id().with(index), Sense::click());
                            if row_resp.hovered() {
                                ui.painter().rect_filled(row_rect, 7.0, theme::SURFACE_2);
                            }
                            let color = if row_resp.hovered() {
                                theme::TEXT
                            } else {
                                theme::MUTED
                            };
                            ui.painter().text(
                                row_rect.left_center() + Vec2::new(7.0, 0.0),
                                Align2::LEFT_CENTER,
                                icons::PLAY,
                                FontId::proportional(11.0),
                                if row_resp.hovered() {
                                    theme::ACCENT_SOFT
                                } else {
                                    theme::DIM
                                },
                            );
                            let title_galley = elided_galley(
                                ui,
                                track.title(),
                                FontId::proportional(13.0),
                                color,
                                inner_w
                                    - 30.0
                                    - tracks::play_count(
                                        ui,
                                        track,
                                        row_rect.right_center() - egui::vec2(4., 0.),
                                    ),
                            );
                            let pos = row_rect.left_center()
                                + egui::vec2(25., -title_galley.size().y * 0.5);
                            let open = self.row_title(ui, track, row_resp.id, pos, &title_galley);
                            ui.painter().galley(pos, title_galley, color);
                            if open {
                                self.navigate(Route::Track(track.id));
                            } else if row_resp.clicked() {
                                self.activate_row(track, &p.tracks, index);
                            }
                        }
                        if p.tracks.len() > 3 {
                            ui.add_space(1.0);
                            let label = if show_all {
                                "Свернуть"
                            } else {
                                "Все треки"
                            };
                            if pill_button(
                                ui,
                                inner_w,
                                26.0,
                                None,
                                label,
                                theme::SURFACE_2,
                                theme::TEXT,
                                Some(theme::BORDER),
                            )
                            .clicked()
                            {
                                *expanded = if show_all { None } else { Some(p.id) };
                            }
                        }
                    }
                });
            });
    }
}

fn link_icon(url: &url::Url) -> &'static str {
    match url
        .host_str()
        .unwrap_or_default()
        .trim_start_matches("www.")
    {
        "vk.com" | "vk.ru" | "m.vk.com" => "ᴠᴋ",
        "instagram.com" => "\u{e2d0}",
        "t.me" | "telegram.me" => "\u{e5bc}",
        "youtube.com" | "youtu.be" => "\u{e4fc}",
        "twitter.com" | "x.com" => "\u{e4ba}",
        "facebook.com" => "\u{e226}",
        "open.spotify.com" | "spotify.com" => "\u{e66e}",
        "tiktok.com" => "\u{eaf2}",
        "discord.com" | "discord.gg" => "\u{e61a}",
        "twitch.tv" => "\u{e5ce}",
        "soundcloud.com" => "\u{e8de}",
        _ => "\u{e288}",
    }
}
fn artist_links(ui: &mut Ui, area: Rect, links: &[crate::model::ArtistLink], id: u64) -> bool {
    let mut failed = false;
    let mut list = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(Layout::top_down(Align::Min)),
    );
    list.set_clip_rect(area.intersect(ui.clip_rect()));
    ScrollArea::vertical()
        .id_salt(("artist-links", id))
        .max_height(area.height())
        .show(&mut list, |ui| {
            ui.spacing_mut().item_spacing.y = 1.;
            for link in links {
                let (r, resp) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 23.), Sense::click());
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let color = if resp.hovered() {
                    theme::ACCENT_SOFT
                } else {
                    theme::TEXT
                };
                let icon = link_icon(&link.url);
                let font = if icon == "ᴠᴋ" {
                    theme::bold(12.)
                } else {
                    FontId::proportional(17.)
                };
                ui.painter().text(
                    r.left_center() + egui::vec2(10., 0.),
                    Align2::CENTER_CENTER,
                    icon,
                    font,
                    if resp.hovered() { color } else { theme::MUTED },
                );
                let g = elided_galley(
                    ui,
                    &link.label,
                    theme::semibold(12.),
                    color,
                    r.width() - 30.,
                );
                ui.painter().galley(
                    r.left_center() + egui::vec2(29., -g.size().y * 0.5),
                    g,
                    color,
                );
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(link.url.as_str())
                    .clicked()
                {
                    failed = !crate::shell::open_artist_link(link);
                }
            }
        });
    failed
}
