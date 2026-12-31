use super::*;

// A paged list can lend the entire immutable snapshot to the playback queue.
// Only non-shared sources (artist slices and playlist details) need a copy.
pub(super) trait QueueSource {
    fn rows(&self) -> &[Track];
    fn snapshot(&self) -> Rc<Vec<Track>> {
        Rc::new(self.rows().to_vec())
    }
}
impl QueueSource for Rc<Vec<Track>> {
    fn rows(&self) -> &[Track] {
        self
    }
    fn snapshot(&self) -> Rc<Vec<Track>> {
        Rc::clone(self)
    }
}
impl QueueSource for Vec<Track> {
    fn rows(&self) -> &[Track] {
        self
    }
}
impl QueueSource for [Track] {
    fn rows(&self) -> &[Track] {
        self
    }
}

#[test]
fn shared_queue_detaches_only_on_edit() {
    let source = Rc::new(vec![Track::default(); 500]);
    let mut queue = source.snapshot();
    assert!(Rc::ptr_eq(&source, &queue));
    Rc::make_mut(&mut queue).pop();
    assert_eq!(source.len(), 500);
    assert_eq!(queue.len(), 499);
    assert_eq!(source[..10].snapshot().len(), 10);
}

impl App {
    pub(super) fn draw_track_detail(&mut self, ui: &mut Ui, id: u64) {
        let (loading, error, data) = match &self.track_view {
            Some(v) if v.id == id => (v.loading, v.error.clone(), v.data.clone()),
            _ => {
                self.track_view = Some(TrackView {
                    id,
                    data: None,
                    loading: true,
                    error: None,
                });
                self.backend.track_page(id);
                return;
            }
        };
        if loading && data.is_none() {
            self.skeleton_tracks(ui, 5);
            return;
        }
        if let Some(e) = error {
            if data.is_none() {
                if self.error_state(ui, &e, Some("Повторить")) {
                    self.track_view = Some(TrackView {
                        id,
                        data: None,
                        loading: true,
                        error: None,
                    });
                    self.backend.track_page(id);
                }
                return;
            }
        }
        let Some(track) = data.as_deref() else {
            return;
        };
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width((ui.available_width() - 12.0).max(300.0));
                ui.horizontal(|ui| {
                    let artwork = track.cover_url();
                    let sense = if artwork.is_some() {
                        Sense::click()
                    } else {
                        Sense::hover()
                    };
                    let (cover, response) = ui.allocate_exact_size(Vec2::splat(176.0), sense);
                    self.draw_cover_at(ui, cover, artwork, 16);
                    if let Some(url) = artwork
                        && response
                            .on_hover_cursor(egui::CursorIcon::ZoomIn)
                            .on_hover_text("Увеличить обложку")
                            .clicked()
                    {
                        self.now.zoom = Some(upgrade_art_url(url));
                    }
                    ui.add_space(18.0);
                    ui.vertical(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(theme::display_text(track.title()))
                                    .font(theme::bold(26.0))
                                    .color(theme::TEXT),
                            )
                            .truncate(),
                        );
                        if let Some(user) = &track.user {
                            let artist = user.clone();
                            let resp = ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(theme::display_text(artist.name()))
                                            .font(theme::semibold(15.0))
                                            .color(theme::ACCENT_SOFT),
                                    )
                                    .sense(Sense::click()),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if resp.clicked() {
                                self.navigate(Route::User(artist));
                            }
                        }
                        let mut bits = vec![format_duration(track.duration())];
                        if let Some(plays) = track.playback_count {
                            bits.push(format!("{} прослушиваний", format_count(plays)));
                        }
                        if let Some(likes) = track.likes_count {
                            bits.push(format!("{} лайков", format_count(likes)));
                        }
                        ui.label(
                            RichText::new(bits.join(" · "))
                                .size(12.0)
                                .color(theme::MUTED),
                        );
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if pill_button(
                                ui,
                                132.0,
                                38.0,
                                Some(icons::PLAY),
                                "Слушать",
                                theme::ACCENT,
                                Color32::WHITE,
                                None,
                            )
                            .clicked()
                                && track.is_playable()
                            {
                                self.play_track(track.clone(), vec![track.clone()], 0);
                            }
                            let liked = self.is_liked(track.id);
                            if pill_button(
                                ui,
                                132.0,
                                38.0,
                                Some(icons::HEART),
                                if liked {
                                    "В любимом"
                                } else {
                                    "В любимое"
                                },
                                theme::SURFACE_2,
                                if liked {
                                    theme::ACCENT_SOFT
                                } else {
                                    theme::TEXT
                                },
                                Some(if liked {
                                    theme::ACCENT_SOFT
                                } else {
                                    theme::BORDER
                                }),
                            )
                            .clicked()
                            {
                                self.toggle_like(&track);
                            }
                        });
                    });
                });
                if let Some(desc) = track
                    .description
                    .as_deref()
                    .map(str::trim)
                    .filter(|d| !d.is_empty())
                {
                    ui.add_space(18.0);
                    ui.label(
                        RichText::new(theme::display_text(desc))
                            .size(12.5)
                            .color(theme::MUTED),
                    );
                }
                ui.add_space(18.0);
                if let Some(user) = track.user.clone() {
                    if pill_button(
                        ui,
                        190.0,
                        36.0,
                        Some(icons::USER),
                        "Открыть артиста",
                        theme::SURFACE_2,
                        theme::TEXT,
                        Some(theme::BORDER),
                    )
                    .clicked()
                    {
                        self.navigate(Route::User(user));
                    }
                }
            });
    }

    pub(super) fn draw_my_tracks(&mut self, ui: &mut Ui) {
        if self.session.is_none() {
            self.login_prompt(ui);
            return;
        }
        self.page_title(ui, "Мои треки", "Загруженные вами треки");
        if self.my_tracks.loading && self.my_tracks.items.is_empty() {
            self.skeleton_tracks(ui, 6);
            return;
        }
        let tracks = self.my_tracks.items.clone();
        if tracks.is_empty() {
            self.empty_state(
                ui,
                icons::MUSIC_NOTES,
                "Треков нет",
                "Загрузите трек на SoundCloud — он появится здесь.",
            );
        } else {
            self.draw_track_page(ui, &tracks, TrackListKind::MyTracks);
        }
    }

    // ------------------------------------------------------------------
    // Lists and cards
    // ------------------------------------------------------------------

    pub(super) fn draw_artist_track_row(
        &mut self,
        ui: &mut Ui,
        track: &Track,
        index: usize,
        context: &(impl QueueSource + ?Sized),
    ) {
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 50.0), Sense::click());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let current = self.current_is(track.id);
        let row_hover = resp.contains_pointer();
        if row_hover || current {
            ui.painter().rect_filled(
                rect.shrink2(Vec2::new(0.0, 1.0)),
                10.0,
                if current {
                    theme::SURFACE_2
                } else {
                    theme::SURFACE
                },
            );
        }
        let cover = Rect::from_min_size(rect.left_top() + Vec2::new(8.0, 5.0), Vec2::splat(40.0));
        self.draw_cover_at(ui, cover, track.cover_url(), 8);
        let play_resp = ui.interact(cover, resp.id.with("play"), Sense::click());
        let cover_hovered = play_resp.hovered() || ui.rect_contains_pointer(cover);
        if cover_hovered || current {
            ui.painter().rect_filled(
                cover,
                8.0,
                Color32::from_black_alpha(if cover_hovered { 120 } else { 70 }),
            );
            let icon = if current && self.audio.is_active() && !self.audio.is_paused() {
                icons::PAUSE
            } else {
                icons::PLAY
            };
            ui.painter().text(
                cover.center(),
                Align2::CENTER_CENTER,
                icon,
                FontId::new(16.0, egui::FontFamily::Proportional),
                Color32::WHITE,
            );
        }

        let dur_text = format_duration(track.duration());
        let dur_font = FontId::new(11.5, egui::FontFamily::Proportional);
        ui.painter().text(
            egui::pos2(rect.right() - 10.0, rect.center().y),
            Align2::RIGHT_CENTER,
            dur_text,
            dur_font,
            theme::MUTED,
        );

        let text_left = cover.right() + 12.0;
        let text_right = rect.right() - 52.0;
        let artist_width = text_right
            - text_left
            - play_count(ui, track, egui::pos2(text_right, rect.top() + 33.5));
        let clip = Rect::from_min_max(
            egui::pos2(text_left, rect.top() + 4.0),
            egui::pos2(text_right, rect.bottom() - 3.0),
        );
        let painter = ui.painter().with_clip_rect(clip);
        let title_galley = elided_galley(
            ui,
            track.title(),
            theme::semibold(14.0),
            if current {
                theme::ACCENT_SOFT
            } else {
                theme::TEXT
            },
            text_right - text_left,
        );
        let title_pos = egui::pos2(text_left, rect.top() + 16.5 - title_galley.size().y * 0.5);
        if self.row_title(ui, track, resp.id, title_pos, &title_galley) {
            self.navigate(Route::Track(track.id));
            return;
        }
        painter.galley(title_pos, title_galley, theme::TEXT);
        let artist_galley = elided_galley(
            ui,
            track.artist(),
            FontId::new(11.5, egui::FontFamily::Proportional),
            theme::MUTED,
            artist_width,
        );
        let artist_rect = Rect::from_min_size(
            egui::pos2(text_left, rect.top() + 33.5 - artist_galley.size().y * 0.5),
            Vec2::new(artist_galley.size().x.max(1.0), artist_galley.size().y),
        );
        let mut artist_resp = ui.interact(
            artist_rect.expand2(Vec2::new(2.0, 3.0)),
            resp.id.with("artist"),
            Sense::click(),
        );
        if track.user.is_some() {
            artist_resp = artist_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        let artist_hover = artist_resp.hovered() && track.user.is_some();
        if artist_hover {
            let hovered = elided_galley(
                ui,
                track.artist(),
                FontId::new(11.5, egui::FontFamily::Proportional),
                theme::ACCENT_SOFT,
                artist_width,
            );
            painter.galley(
                egui::pos2(text_left, rect.top() + 33.5 - artist_galley.size().y * 0.5),
                hovered,
                theme::ACCENT_SOFT,
            );
        } else {
            painter.galley(
                egui::pos2(text_left, rect.top() + 33.5 - artist_galley.size().y * 0.5),
                artist_galley,
                theme::MUTED,
            );
        }
        if artist_resp.clicked() {
            if let Some(user) = track.user.clone() {
                self.navigate(Route::User(user));
                return;
            }
        }
        resp.context_menu(|ui| {
            if ui.button("Добавить в плейлист…").clicked() {
                self.add_to_playlist(track.id);
                ui.close();
            }
        });
        if resp.clicked() || play_resp.clicked() {
            self.activate_row(track, context, index);
        }
    }

    pub(super) fn draw_track_page(
        &mut self,
        ui: &mut Ui,
        tracks: &impl QueueSource,
        kind: TrackListKind,
    ) {
        let mut need_more = false;
        let len = tracks.rows().len();
        let scroll = ScrollArea::vertical().auto_shrink([false, false]);
        #[cfg(feature = "playback-bench")]
        let scroll = if crate::bench::scrolling() {
            scroll.vertical_scroll_offset(crate::bench::scroll_offset(ui.ctx()))
        } else {
            scroll
        };
        scroll.show_rows(ui, 58.0, len, |ui, range| {
            ui.set_width((ui.available_width() - 12.0).max(160.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            for i in range.clone() {
                self.draw_track_row(ui, &tracks.rows()[i], i, tracks);
            }
            if range.end + 3 >= len {
                need_more = true;
            }
        });
        if need_more {
            match kind {
                TrackListKind::Search => self.load_more_search(),
                TrackListKind::Likes => self.load_more_likes(),
                TrackListKind::MyTracks => self.load_more_my_tracks(),
                TrackListKind::Artist => {
                    if self.artist_tracks.error.is_none() {
                        self.more_artist_tracks();
                    }
                }
                TrackListKind::None => {}
            }
        }
    }

    pub(super) fn draw_track_row(
        &mut self,
        ui: &mut Ui,
        track: &Track,
        index: usize,
        context: &(impl QueueSource + ?Sized),
    ) {
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 58.0), Sense::click());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let current = self.current_is(track.id);
        let row_hover = resp.contains_pointer();
        let compact = rect.width() < 430.;
        if row_hover || current {
            ui.painter().rect_filled(
                rect.shrink2(Vec2::new(0.0, 2.0)),
                10.0,
                if current || compact {
                    theme::SURFACE_2
                } else {
                    theme::SURFACE
                },
            );
        }
        let cover = Rect::from_min_size(rect.left_top() + Vec2::new(8.0, 7.0), Vec2::splat(44.0));
        self.draw_cover_at(ui, cover, track.cover_url(), 8);

        let play_resp = ui.interact(cover, resp.id.with("play"), Sense::click());
        let cover_hovered = play_resp.hovered() || ui.rect_contains_pointer(cover);
        if cover_hovered || current {
            ui.painter().rect_filled(
                cover,
                8.0,
                Color32::from_black_alpha(if cover_hovered { 120 } else { 70 }),
            );
            let icon = if current && self.audio.is_active() && !self.audio.is_paused() {
                icons::PAUSE
            } else {
                icons::PLAY
            };
            ui.painter().text(
                cover.center(),
                Align2::CENTER_CENTER,
                icon,
                FontId::new(18.0, egui::FontFamily::Proportional),
                Color32::WHITE,
            );
        }

        let liked = self.is_liked(track.id);
        let disliked = self.is_disliked(track.id);
        let right = rect.right() - 48.0;
        // Durations are aligned on a shared colon column: minutes to the left of
        // the axis, seconds to the right, so all rows line up.
        let colon_x = if compact {
            rect.right() - 30.
        } else {
            right - 22.0
        };
        {
            let dur_text = format_duration(track.duration());
            let dur_font = FontId::new(11.0, egui::FontFamily::Proportional);
            let (mins, secs) = dur_text
                .rsplit_once(':')
                .map(|(m, s)| (m.to_string(), s.to_string()))
                .unwrap_or((dur_text.clone(), String::new()));
            ui.painter().text(
                egui::pos2(colon_x - 3.0, rect.center().y),
                Align2::RIGHT_CENTER,
                mins,
                dur_font.clone(),
                theme::MUTED,
            );
            ui.painter().text(
                egui::pos2(colon_x, rect.center().y),
                Align2::CENTER_CENTER,
                ":",
                dur_font.clone(),
                theme::MUTED,
            );
            ui.painter().text(
                egui::pos2(colon_x + 3.0, rect.center().y),
                Align2::LEFT_CENTER,
                secs,
                dur_font,
                theme::MUTED,
            );
        }
        let more_x = if compact {
            colon_x - 35.
        } else {
            rect.right() - 19.
        };
        let step = if compact { 30. } else { 34. };
        let like_x = if compact {
            more_x - step
        } else {
            colon_x - 48.
        };
        let dislike_x = like_x - step;
        let radio_x = dislike_x - step;
        let text_left = cover.right() + 13.0;
        let text_right = if compact && !row_hover {
            if disliked {
                dislike_x - 16.
            } else if liked {
                like_x - 16.
            } else {
                colon_x - 26.
            }
        } else {
            radio_x - 16.
        };
        let clip = Rect::from_min_max(
            egui::pos2(text_left, rect.top() + 7.0),
            egui::pos2(text_right, rect.bottom() - 5.0),
        );
        let painter = ui.painter().with_clip_rect(clip);
        let mut stats = track
            .playback_count
            .map(|n| format!("▶ {}", format_count(n)))
            .unwrap_or_default();
        if matches!(self.route, Route::MyTracks)
            && let Some(n) = track.likes_count
        {
            stats.push_str(&format!("   ♥ {}", format_count(n)));
        }
        let offset = if stats.is_empty() {
            0.
        } else {
            painter.text(
                egui::pos2(text_left, rect.top() + 45.),
                Align2::LEFT_CENTER,
                stats,
                FontId::proportional(10.5),
                theme::MUTED,
            );
            6.
        };
        let title_galley = elided_galley(
            ui,
            track.title(),
            theme::semibold(14.0),
            if current {
                theme::ACCENT_SOFT
            } else {
                theme::TEXT
            },
            text_right - text_left,
        );
        let title_pos = egui::pos2(
            text_left,
            rect.top() + 20.0 - offset - title_galley.size().y * 0.5,
        );
        if self.row_title(ui, track, resp.id, title_pos, &title_galley) {
            self.navigate(Route::Track(track.id));
            return;
        }
        painter.galley(title_pos, title_galley, theme::TEXT);
        let artist_galley = elided_galley(
            ui,
            track.artist(),
            FontId::new(11.5, egui::FontFamily::Proportional),
            theme::MUTED,
            text_right - text_left,
        );
        let artist_rect = Rect::from_min_size(
            egui::pos2(
                text_left,
                rect.top() + 38.0 - offset * 1.35 - artist_galley.size().y * 0.5,
            ),
            Vec2::new(artist_galley.size().x.max(1.0), artist_galley.size().y),
        );
        let mut artist_resp = ui.interact(
            artist_rect.expand2(Vec2::new(2.0, 3.0)),
            resp.id.with("artist"),
            Sense::click(),
        );
        if track.user.is_some() {
            artist_resp = artist_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        let artist_hover = artist_resp.hovered() && track.user.is_some();
        if artist_hover {
            let hovered = elided_galley(
                ui,
                track.artist(),
                FontId::new(11.5, egui::FontFamily::Proportional),
                theme::ACCENT_SOFT,
                text_right - text_left,
            );
            painter.galley(artist_rect.min, hovered, theme::ACCENT_SOFT);
        } else {
            painter.galley(artist_rect.min, artist_galley, theme::MUTED);
        }

        let action = |ui: &mut Ui, x: f32, key: &str, icon: &str, active: bool, tip: &str| {
            row_action(
                ui,
                resp.id.with(key),
                egui::pos2(x, rect.center().y),
                icon,
                active,
                row_hover,
            )
            .on_hover_text(tip)
        };
        let like_resp = action(
            ui,
            like_x,
            "like",
            icons::HEART,
            liked,
            if liked {
                "Убрать лайк"
            } else {
                "Нравится"
            },
        );
        let dislike_resp = action(
            ui,
            dislike_x,
            "dislike",
            icons::THUMBS_DOWN,
            disliked,
            if disliked {
                "Убрать дизлайк"
            } else {
                "Дизлайк — не рекомендовать"
            },
        );
        let radio_resp = action(
            ui,
            radio_x,
            "radio",
            icons::BROADCAST,
            false,
            "Радио по треку",
        );
        let more = action(ui, more_x, "more", icons::DOTS_THREE, false, "Другое");

        if artist_resp.clicked() {
            if let Some(user) = track.user.clone() {
                self.navigate(Route::User(user));
                return;
            }
        }
        if resp.clicked()
            && !play_resp.clicked()
            && !like_resp.clicked()
            && !dislike_resp.clicked()
            && !artist_resp.clicked()
            && !radio_resp.clicked()
            && !more.clicked()
        {
            self.activate_row(track, context, index);
        }
        if play_resp.clicked() {
            self.activate_row(track, context, index);
        }
        if like_resp.clicked() {
            self.toggle_like(track);
        }
        if dislike_resp.clicked() {
            self.toggle_dislike(track);
        }
        if radio_resp.clicked() {
            self.play_radio(track.clone());
        }
        if !track.is_playable() {
            ui.painter().text(
                egui::pos2(rect.right() - 8.0, rect.top() + 8.0),
                Align2::RIGHT_TOP,
                "недоступен",
                FontId::new(9.0, egui::FontFamily::Proportional),
                theme::DIM,
            );
        }

        let mut menu = |ui: &mut Ui| {
            if ui.button("Слушать").clicked() {
                self.play_track(track.clone(), context.snapshot(), index);
                ui.close();
            }
            if ui.button("Радио по треку").clicked() {
                self.play_radio(track.clone());
                ui.close();
            }
            if ui
                .button(if disliked {
                    "Убрать дизлайк"
                } else {
                    "Дизлайк (не рекомендовать)"
                })
                .clicked()
            {
                self.toggle_dislike(track);
                ui.close();
            }
            if ui.button("Скопировать название").clicked() {
                ui.ctx().copy_text(track.title().to_string());
                ui.close();
            }
            if ui.button("Скопировать название и автора").clicked() {
                ui.ctx()
                    .copy_text(format!("{} — {}", track.title(), track.artist()));
                ui.close();
            }
            if ui.button("Играть следующим").clicked() {
                let pos = (self.queue_pos + 1).min(self.queue.len());
                Rc::make_mut(&mut self.queue).insert(pos, track.clone());
                ui.close();
            }
            if ui.button("Добавить в плейлист…").clicked() {
                self.add_to_playlist(track.id);
                ui.close();
            }
            if ui.button("В очередь").clicked() {
                Rc::make_mut(&mut self.queue).push(track.clone());
                ui.close();
            }
            if let Some(url) = &track.permalink_url {
                if ui.button("Скопировать ссылку").clicked() {
                    ui.ctx().copy_text(url.clone());
                    ui.close();
                }
            }
            ui.separator();
            if let Some(user) = &track.user {
                if ui
                    .button(format!("Открыть {}", theme::display_text(user.name())))
                    .clicked()
                {
                    let u = user.clone();
                    self.navigate(Route::User(u));
                    ui.close();
                }
            }
        };
        resp.context_menu(&mut menu);
        egui::Popup::menu(&more).show(menu);
    }

    pub(super) fn draw_playlist_grid(&mut self, ui: &mut Ui, playlists: &[Playlist], limit: usize) {
        let gap = 14.0;
        let avail = ui.available_width();
        let cols = ((avail + gap) / (210.0 + gap)).floor().clamp(2.0, 6.0);
        let width = ((avail - gap * (cols - 1.0)) / cols - 0.5).clamp(140.0, 260.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
            for p in playlists.iter().take(limit) {
                self.draw_playlist_card(ui, p, width);
            }
        });
    }

    pub(super) fn draw_playlist_card(&mut self, ui: &mut Ui, p: &Playlist, width: f32) {
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, width + 52.0), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let cover_rect = Rect::from_min_size(rect.min, Vec2::splat(width));
        self.draw_cover_at(ui, cover_rect, p.cover_url(), 12);
        let cover = ui
            .interact(cover_rect, resp.id.with("cover"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let center = cover_rect.center();
        let pending = self
            .playlist_view
            .as_ref()
            .is_some_and(|v| v.id == p.id && v.loading);
        let over_play = cover
            .interact_pointer_pos()
            .or_else(|| cover.hover_pos())
            .is_some_and(|pos| pos.distance(center) <= 22.);
        if cover.hovered() || pending {
            ui.painter()
                .rect_filled(cover_rect, 12.0, Color32::from_black_alpha(95));
            let t = ui
                .ctx()
                .animate_bool_with_time(resp.id.with("play"), over_play, 0.14);
            ui.painter().circle_filled(
                center,
                22. + 2. * t,
                theme::ACCENT.lerp_to_gamma(theme::ACCENT_SOFT, t),
            );
            if pending {
                egui::Spinner::new()
                    .color(Color32::WHITE)
                    .paint_at(ui, Rect::from_center_size(center, Vec2::splat(22.)));
            } else {
                ui.painter().text(
                    center,
                    Align2::CENTER_CENTER,
                    icons::PLAY,
                    FontId::new(20.0, egui::FontFamily::Proportional),
                    Color32::WHITE,
                );
            }
            ui.painter().rect_stroke(
                cover_rect,
                12.0,
                Stroke::new(1.5, theme::ACCENT_SOFT),
                egui::StrokeKind::Inside,
            );
        }
        let text_clip = Rect::from_min_max(
            egui::pos2(rect.left(), cover_rect.bottom() + 8.0),
            egui::pos2(rect.right(), rect.bottom()),
        );
        let painter = ui.painter().with_clip_rect(text_clip);
        let title_galley = elided_galley(ui, p.title(), theme::semibold(13.0), theme::TEXT, width);
        let title = ui
            .interact(
                Rect::from_min_size(text_clip.min, title_galley.size()),
                resp.id.with("title"),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        painter.galley_with_override_text_color(
            text_clip.min,
            title_galley,
            if title.hovered() {
                theme::ACCENT
            } else {
                theme::TEXT
            },
        );
        let artist = p.user.as_ref().map(|u| u.name()).unwrap_or("SoundCloud");
        let stats = p.stats();
        let sub = if stats.is_empty() {
            artist.to_string()
        } else {
            format!("{stats} · {artist}")
        };
        let artist_galley = elided_galley(
            ui,
            &sub,
            FontId::new(11.0, egui::FontFamily::Proportional),
            theme::MUTED,
            width,
        );
        painter.galley(
            egui::pos2(rect.left(), cover_rect.bottom() + 29.0),
            artist_galley,
            theme::MUTED,
        );
        if cover.clicked() && over_play {
            if !p.tracks.is_empty()
                && p.track_count == Some(p.tracks.len() as u64)
                && p.tracks.iter().all(Track::is_playable)
            {
                self.play_collection(p.tracks.clone(), false);
            } else if !pending {
                self.radio_seq.advance();
                self.playlist_view = Some(PlaylistView {
                    id: p.id,
                    loading: true,
                    data: None,
                    error: None,
                });
                self.backend.playlist_for_play(p.id);
            }
        } else if title.clicked() || cover.clicked() {
            self.navigate(Route::Playlist(p.id));
        }
    }

    // ------------------------------------------------------------------
    // Modals
    // ------------------------------------------------------------------
}

impl App {
    pub(super) fn activate_row(
        &mut self,
        track: &Track,
        context: &(impl QueueSource + ?Sized),
        index: usize,
    ) {
        if reuse_playback(
            self.current_is(track.id),
            self.audio.is_active(),
            self.player.loading,
        ) {
            self.toggle_play();
        } else {
            self.play_track(track.clone(), context.snapshot(), index);
        }
    }
}

fn reuse_playback(current: bool, active: bool, loading: bool) -> bool {
    current && (active || loading)
}
#[test]
fn same_row_keeps_queue_until_playback_stops() {
    assert!(reuse_playback(true, true, false));
    assert!(reuse_playback(true, false, true));
    assert!(!reuse_playback(true, false, false));
    assert!(!reuse_playback(false, true, false));
}

pub(super) fn play_count(ui: &Ui, track: &Track, right: egui::Pos2) -> f32 {
    let Some(n) = track.playback_count else {
        return 0.;
    };
    let label = format!("▶ {}", format_count(n));
    ui.painter()
        .text(
            right,
            Align2::RIGHT_CENTER,
            label,
            FontId::proportional(10.5),
            theme::MUTED,
        )
        .width()
        + 9.
}

impl App {
    pub(super) fn row_title(
        &self,
        ui: &Ui,
        track: &Track,
        id: Id,
        pos: egui::Pos2,
        g: &egui::Galley,
    ) -> bool {
        let rect = Rect::from_min_size(pos, g.size());
        let active = self.current_is(track.id) && self.playing() && !self.player.loading;
        title_hit(
            ui,
            id.with(("title", track.id)),
            rect,
            track.title(),
            g.elided,
            active,
        )
    }
}
fn title_hit(ui: &Ui, id: Id, rect: Rect, title: &str, elided: bool, active: bool) -> bool {
    if elided {
        title_tip(ui, id, rect, title, ui.rect_contains_pointer(rect));
    }
    if !active {
        return false;
    }
    let link = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if link.hovered() {
        ui.painter().line_segment(
            [rect.left_bottom(), rect.right_bottom()],
            Stroke::new(1., theme::ACCENT_SOFT),
        );
    }
    link.clicked()
}

pub(super) fn title_tip(ui: &Ui, id: Id, rect: Rect, title: &str, hover: bool) {
    let ctx = ui.ctx();
    let t = ctx.animate_bool_with_time(id.with("full-title"), hover, 0.19);
    if t <= 0. {
        return;
    }
    let t = t * t * (3. - 2. * t);
    let bounds = ctx.content_rect().shrink(10.);
    let mut p = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        id.with("full-text"),
    ));
    p.set_opacity(t);
    let g = p.layout(
        theme::display_text(title),
        theme::semibold(14.),
        theme::TEXT,
        (bounds.width() - 24.).clamp(1., 520.),
    );
    let size = g.size() + egui::vec2(24., 16.);
    let x = rect
        .left()
        .clamp(bounds.left(), (bounds.right() - size.x).max(bounds.left()));
    let gap = 4. + 5. * t;
    let y = if rect.top() - size.y - gap >= bounds.top() {
        rect.top() - size.y - gap
    } else {
        rect.bottom() + gap
    };
    let card = Rect::from_min_size(egui::pos2(x, y), size);
    p.rect_filled(card, 10., theme::SURFACE_2);
    p.rect_stroke(
        card,
        10.,
        Stroke::new(1., theme::BORDER),
        egui::StrokeKind::Inside,
    );
    p.galley(card.min + egui::vec2(12., 8.), g, theme::TEXT);
}

#[test]
fn title_hover_preserves_row_click_unless_playing() {
    for active in [true, false] {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let full = "Long title ".repeat(18);
        let mut clicked = (false, false);
        let mut shown = false;
        for pressed in [None, None, Some(true), Some(false)] {
            let pos = egui::pos2(150., 115.);
            let mut events = vec![egui::Event::PointerMoved(pos)];
            if let Some(pressed) = pressed {
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                });
            }
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(920., 500.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let r = Rect::from_min_size(egui::pos2(100., 100.), egui::vec2(640., 58.));
                    let row = ui.interact(r, Id::unique("row"), Sense::click());
                    clicked.0 |= row.clicked();
                    clicked.1 |= title_hit(
                        ui,
                        row.id.with("name"),
                        Rect::from_min_size(r.min, egui::vec2(180., 22.)),
                        &full,
                        true,
                        active,
                    );
                },
            );
            shown |= out
                .shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==full));
        }
        assert!(shown);
        assert_eq!(clicked, (!active, active));
    }
}
