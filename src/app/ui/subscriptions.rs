use super::*;
impl App {
    pub(super) fn draw_likes(&mut self, ui: &mut Ui) {
        if self.session.is_none() {
            self.login_prompt(ui);
            return;
        }
        self.page_title(ui, "Любимое", "Любимые треки и новые релизы ваших подписок");
        self.draw_subscriptions_panel(ui);
        ui.add_space(12.0);
        if self.likes.loading && self.likes.items.is_empty() {
            self.section_header(ui, "Любимые треки", None);
            self.skeleton_tracks(ui, 5);
            return;
        }
        if let Some(e) = self.likes.error.clone() {
            if self.likes.items.is_empty() {
                if self.error_state(ui, &e, Some("Повторить")) {
                    self.likes.begin();
                    self.backend.likes(false, None);
                }
                return;
            }
        }
        let tracks = self.likes.items.clone();
        if tracks.is_empty() {
            self.section_header(ui, "Любимые треки", None);
            self.empty_state(
                ui,
                icons::HEART,
                "Пока пусто",
                "Лайкните трек — он появится в этом списке.",
            );
        } else {
            self.section_header(ui, "Любимые треки", None);
            self.draw_track_page(ui, &tracks, TrackListKind::Likes);
        }
    }

    pub(super) fn draw_subscriptions_panel(&mut self, ui: &mut Ui) {
        let batch = self.subscriptions.next_batch(Instant::now());
        if !batch.is_empty() {
            self.backend.subscription_releases(batch);
        }
        let now = Instant::now();
        if let Some(deadline) = self
            .subscriptions
            .rate_limited_until
            .filter(|t| *t > now)
            .or(self.subscriptions.next_scan.filter(|t| *t > now))
        {
            ui.ctx().request_repaint_after(deadline - now);
        }
        let loading_users = self.subscriptions.loading;
        let loading_rel = !self.subscriptions.in_flight.is_empty();
        let limited = self
            .subscriptions
            .rate_limited_until
            .is_some_and(|t| t > Instant::now());
        let now = crate::auth::now_unix();
        let mut badge_hovered = None;
        let mut badge_clicked = None;
        let mut popup_anchor = None;
        Frame::NONE
            .fill(theme::SURFACE)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(16.0)
            .inner_margin(Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.set_width((ui.available_width() - 2.0).max(240.0));
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Подписки")
                            .font(theme::semibold(15.0))
                            .color(theme::TEXT),
                    );
                    ui.label(
                        RichText::new(self.subscriptions.users.len().to_string())
                            .size(11.5)
                            .color(theme::DIM),
                    );
                    if let Some(error) = &self.subscriptions.error {
                        ui.label(RichText::new(error).size(11.0).color(theme::MUTED));
                    }
                    if limited {
                        ui.label(
                            RichText::new("Пауза по лимиту SoundCloud")
                                .size(11.)
                                .color(theme::MUTED),
                        );
                    } else if !self.subscriptions.failed.is_empty() {
                        ui.label(
                            RichText::new(format!(
                                "Повторим проверку · {}",
                                self.subscriptions.failed.len()
                            ))
                            .size(11.)
                            .color(theme::MUTED),
                        );
                    }
                    if loading_users || loading_rel {
                        ui.label(RichText::new("обновляем…").size(11.0).color(theme::DIM));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{}  NEW TRACKS", icons::SPARKLE))
                                .font(theme::semibold(10.5))
                                .color(theme::ACCENT_SOFT),
                        );
                    });
                });
                ui.add_space(8.0);
                if self.subscriptions.users.is_empty() {
                    if loading_users {
                        ui.label(
                            RichText::new("Загружаем подписки…")
                                .size(12.0)
                                .color(theme::MUTED),
                        );
                    } else if self.subscriptions.error.is_some() {
                        if ui.button("Повторить").clicked() {
                            self.load_followings();
                        }
                    } else {
                        ui.label(
                            RichText::new(
                                "Пока нет подписок — подпишитесь на артиста в его карточке.",
                            )
                            .size(12.0)
                            .color(theme::MUTED),
                        );
                    }
                    return;
                }
                ScrollArea::horizontal()
                    .id_salt("subscriptions-scroll")
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let count = self.subscriptions.display.len();
                            if count == 0 {
                                return;
                            }
                            let (strip, response) = ui.allocate_exact_size(
                                Vec2::new(88. * count as f32 - 14., 102.),
                                Sense::hover(),
                            );
                            let visible = strip.intersect(ui.clip_rect());
                            let first = ((visible.left() - strip.left()) / 88.).floor() as usize;
                            let end = ((visible.right() - strip.left()) / 88.).ceil() as usize;
                            for slot in first..end.min(count) {
                                let index = self.subscriptions.display[slot];
                                let cell = Rect::from_min_size(
                                    strip.min + Vec2::new(slot as f32 * 88., 0.),
                                    Vec2::new(74., 102.),
                                );
                                let cell_resp = ui.interact(
                                    cell,
                                    response.id.with(self.subscriptions.users[index].id),
                                    Sense::click(),
                                );
                                let avatar_rect = Rect::from_center_size(
                                    egui::pos2(cell.center().x, cell.top() + 31.0),
                                    Vec2::splat(58.0),
                                );
                                let user = &self.subscriptions.users[index];
                                let user_id = user.id;
                                let is_new = self
                                    .subscriptions
                                    .latest
                                    .get(&user_id)
                                    .and_then(Option::as_ref)
                                    .is_some_and(|r| SubscriptionsState::recent(r.timestamp, now));
                                let avatar_url = user.avatar_url.as_deref().map(upgrade_art_url);
                                self.draw_cover_at(ui, avatar_rect, avatar_url.as_deref(), 29);
                                let ring_color = if cell_resp.hovered() {
                                    theme::ACCENT_SOFT
                                } else {
                                    theme::BORDER
                                };
                                ui.painter().circle_stroke(
                                    avatar_rect.center(),
                                    30.0,
                                    Stroke::new(1.2, ring_color),
                                );
                                let name_galley = elided_galley(
                                    ui,
                                    self.subscriptions.users[index].name(),
                                    FontId::proportional(11.5),
                                    if cell_resp.hovered() {
                                        theme::TEXT
                                    } else {
                                        theme::MUTED
                                    },
                                    74.0,
                                );
                                ui.painter().galley(
                                    egui::pos2(
                                        cell.center().x - name_galley.size().x * 0.5,
                                        cell.top() + 67.0,
                                    ),
                                    name_galley,
                                    theme::MUTED,
                                );
                                let mut clicked_badge = false;
                                if is_new {
                                    let badge_center =
                                        avatar_rect.right_bottom() - Vec2::new(10.0, 10.0);
                                    let badge_rect =
                                        Rect::from_center_size(badge_center, Vec2::splat(22.0));
                                    let badge_resp = ui.interact(
                                        badge_rect,
                                        cell_resp.id.with("new-release"),
                                        Sense::click(),
                                    );
                                    ui.painter().circle_filled(badge_center, 10.5, theme::BG);
                                    ui.painter().circle_filled(badge_center, 8.5, theme::ACCENT);
                                    ui.painter().text(
                                        badge_center,
                                        Align2::CENTER_CENTER,
                                        icons::MUSIC_NOTES,
                                        FontId::proportional(10.0),
                                        Color32::WHITE,
                                    );
                                    if badge_resp.hovered() {
                                        badge_hovered = Some(user_id);
                                        popup_anchor = Some((badge_rect, user_id));
                                    }
                                    if badge_resp.clicked() {
                                        clicked_badge = true;
                                        badge_clicked = Some(user_id);
                                        popup_anchor = Some((badge_rect, user_id));
                                    }
                                    if self.release_popup == Some(user_id) && popup_anchor.is_none()
                                    {
                                        popup_anchor = Some((badge_rect, user_id));
                                    }
                                }
                                if cell_resp.clicked() && !clicked_badge {
                                    self.navigate(Route::User(
                                        self.subscriptions.users[index].clone(),
                                    ));
                                }
                            }
                        });
                    });
            });
        if let Some(id) = badge_hovered {
            self.release_popup = Some(id);
        }
        if let Some(id) = badge_clicked {
            self.release_popup = Some(id);
        }
        if self.release_popup.is_some() && popup_anchor.is_none() {
            self.release_popup = None;
        }
        if let Some((badge_rect, id)) = popup_anchor {
            let Some(release) = self
                .subscriptions
                .latest
                .get(&id)
                .and_then(|x| x.as_ref())
                .cloned()
            else {
                self.release_popup = None;
                return;
            };
            let screen = ui.ctx().content_rect();
            let width = 236.0;
            let mut x = badge_rect.right() + 8.0;
            if x + width > screen.right() - 12.0 {
                x = (badge_rect.left() - width - 8.0).max(screen.left() + 12.0);
            }
            let pos = egui::pos2(x, badge_rect.top() - 6.0);
            let mut popup_rect = Rect::NOTHING;
            let mut click_release = false;
            egui::Area::new(Id::unique("subscription-release-popup"))
                .order(egui::Order::Foreground)
                .fixed_pos(pos)
                .show(ui.ctx(), |ui| {
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(width, 68.0), Sense::click());
                    popup_rect = rect;
                    let p = ui.painter();
                    p.rect(
                        rect,
                        12.0,
                        theme::SURFACE_2,
                        Stroke::new(
                            1.0,
                            if resp.hovered() {
                                theme::ACCENT_SOFT
                            } else {
                                theme::BORDER
                            },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    p.text(
                        rect.left_top() + Vec2::new(12.0, 11.0),
                        Align2::LEFT_TOP,
                        if release.is_album {
                            "НОВЫЙ АЛЬБОМ"
                        } else {
                            "НОВЫЙ ТРЕК"
                        },
                        FontId::new(9.5, egui::FontFamily::Proportional),
                        theme::ACCENT_SOFT,
                    );
                    let title = elided_galley(
                        ui,
                        &release.title,
                        theme::semibold(13.0),
                        theme::TEXT,
                        width - 24.0,
                    );
                    p.galley(rect.left_top() + Vec2::new(12.0, 27.0), title, theme::TEXT);
                    p.text(
                        rect.left_bottom() + Vec2::new(12.0, -10.0),
                        Align2::LEFT_BOTTOM,
                        if release.is_album {
                            "Открыть альбом"
                        } else {
                            "Открыть трек"
                        },
                        FontId::proportional(10.5),
                        theme::MUTED,
                    );
                    if resp.hovered() {
                        p.text(
                            rect.right_bottom() + Vec2::new(-12.0, -10.0),
                            Align2::RIGHT_BOTTOM,
                            icons::CARET_RIGHT,
                            FontId::proportional(11.0),
                            theme::ACCENT_SOFT,
                        );
                    }
                    if resp.clicked() {
                        click_release = true;
                    }
                });
            let pointer = ui.ctx().input(|i| i.pointer.hover_pos());
            let over_popup = pointer.is_some_and(|p| popup_rect.expand(4.0).contains(p));
            let over_badge = pointer.is_some_and(|p| badge_rect.expand(12.0).contains(p));
            if click_release {
                self.release_popup = None;
                if release.is_album {
                    if let Some(pid) = release.playlist_id {
                        self.navigate(Route::Playlist(pid));
                    }
                } else if let Some(tid) = release.track_id {
                    self.navigate(Route::Track(tid));
                }
            } else if !over_popup && !over_badge && badge_hovered.is_none() {
                self.release_popup = None;
            }
        }
    }
}
