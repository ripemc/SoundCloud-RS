use super::*;
const SEEK_HEIGHT: f32 = 14.;
const WAVE_EXTRA: f32 = 34.;

fn ease(t: f32) -> f32 {
    t * t * (3. - 2. * t)
}
fn progress_id() -> Id {
    Id::unique("player-progress")
}

impl App {
    pub(in crate::app) fn draw_player(&mut self, ui: &mut Ui) -> f32 {
        let base = self
            .panel_draft
            .map_or(self.settings.player_height, |v| v[1]);
        let editing = self.panel_draft.is_some();
        let dragging = self.player.seek_drag.is_some();
        let ctx = ui.ctx();
        let mut area = ui.available_rect_before_wrap();
        area.min.y = area.bottom() - base;
        let over = !editing
            && (dragging
                || ui.rect_contains_pointer(area)
                || ctx
                    .read_response(Id::unique("player-background"))
                    .is_some_and(|r| ui.rect_contains_pointer(r.rect)));
        let lift = ease(ctx.animate_bool_with_time(Id::unique("player-lift"), over, 0.22));
        // Use the previous hit area to keep the strip open as the pointer moves up.
        let seeking = !editing
            && (dragging
                || ctx
                    .read_response(progress_id())
                    .is_some_and(|r| r.hovered() || r.dragged()));
        let wave = ease(ctx.animate_bool_with_time(
            Id::unique("player-wave"),
            seeking && !self.now.samples().is_empty() && self.player.track.is_some(),
            0.26,
        ));
        let wave = if editing || self.now.samples().is_empty() {
            0.
        } else {
            wave
        };
        let height = if editing {
            base
        } else {
            base + 8. * lift + WAVE_EXTRA * wave
        };
        let panel = egui::Panel::bottom("playerbar")
            .resizable(false)
            .exact_size(height)
            .show_separator_line(false)
            .frame(
                Frame::NONE
                    .fill(theme::SIDEBAR)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .inner_margin(Margin {
                        left: 0,
                        right: 0,
                        top: 0,
                        bottom: 0,
                    }),
            )
            .show(ui, |panel_ui| {
                if self.panel_draft.is_some() {
                    panel_ui.disable();
                }
                let bounds = panel_ui.max_rect();
                let mut bar = bounds;
                bar.min.y += 10.;
                let mut ui = panel_ui.new_child(egui::UiBuilder::new().max_rect(bar));
                let h = bar.height() - WAVE_EXTRA * wave;
                let group_w = (bar.width() - 24.0).max(600.0);
                let gx = bar.center().x - group_w * 0.5;
                let top = bar.min.y - 5.0;
                let has_track = self.player.track.is_some();
                if has_track && player_background(panel_ui, bounds) {
                    self.now.open = !self.now.open;
                }
                let (side_w, center_x, caption) =
                    player_regions(group_w, self.settings.comments_left, has_track);
                let title_w = (side_w - 158.0).clamp(42.0, 200.0);
                let left_rect = Rect::from_min_size(egui::pos2(gx, top), Vec2::new(side_w, h));
                let center_rect = Rect::from_center_size(
                    egui::pos2(gx + center_x, top + h * 0.5),
                    Vec2::new(300., h),
                );
                let right_rect = Rect::from_min_size(
                    egui::pos2(gx + group_w - side_w, top),
                    Vec2::new(side_w, h),
                );

                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(left_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 5.;
                        // Left: current track
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(54.0), Sense::hover());
                        let current_track = self.player.track.clone();
                        if let Some(t) = &current_track {
                            self.draw_cover_at(ui, rect, t.cover_url(), 9);
                        } else {
                            ui.painter().rect_filled(rect, 9.0, theme::SURFACE_2);
                            ui.painter().text(
                                rect.center(),
                                Align2::CENTER_CENTER,
                                icons::MUSIC_NOTES,
                                FontId::new(20.0, egui::FontFamily::Proportional),
                                theme::DIM,
                            );
                        }
                        ui.add_space(12.0);

                        ui.allocate_ui_with_layout(
                            Vec2::new(title_w, 38.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.spacing_mut().item_spacing.y = 3.0;
                                if let Some(t) = &current_track {
                                    let (title_pos, title_galley, title_resp) = egui::Label::new(
                                        RichText::new(theme::display_text(t.title()))
                                            .font(theme::semibold(14.0)),
                                    )
                                    .truncate()
                                    .show_tooltip_when_elided(false)
                                    .sense(Sense::click())
                                    .layout_in_ui(ui);
                                    let title_resp =
                                        title_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                                    if title_galley.elided {
                                        tracks::title_tip(
                                            ui,
                                            title_resp.id.with(t.id),
                                            title_resp.rect,
                                            t.title(),
                                            title_resp.hovered(),
                                        );
                                    }
                                    let title_color = if title_resp.hovered() {
                                        theme::ACCENT_SOFT
                                    } else {
                                        theme::TEXT
                                    };
                                    ui.painter()
                                        .add(egui::Shape::galley_with_override_text_color(
                                            title_pos,
                                            title_galley,
                                            title_color,
                                        ));
                                    if title_resp.clicked() {
                                        self.navigate(Route::Track(t.id));
                                    }
                                    if let Some(user) = &t.user {
                                        let (artist_pos, artist_galley, artist_resp) =
                                            egui::Label::new(
                                                RichText::new(theme::display_text(t.artist()))
                                                    .size(11.5),
                                            )
                                            .truncate()
                                            .sense(Sense::click())
                                            .layout_in_ui(ui);
                                        let artist_resp = artist_resp
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text("Открыть артиста");
                                        let artist_color = if artist_resp.hovered() {
                                            theme::ACCENT_SOFT
                                        } else {
                                            theme::MUTED
                                        };
                                        ui.painter().add(
                                            egui::Shape::galley_with_override_text_color(
                                                artist_pos,
                                                artist_galley,
                                                artist_color,
                                            ),
                                        );
                                        if artist_resp.clicked() {
                                            self.navigate(Route::User(user.clone()));
                                        }
                                    } else {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(theme::display_text(t.artist()))
                                                    .size(11.5)
                                                    .color(theme::MUTED),
                                            )
                                            .truncate(),
                                        );
                                    }
                                } else {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new("Ничего не играет")
                                                .font(theme::semibold(13.5))
                                                .color(theme::MUTED),
                                        )
                                        .truncate(),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new("Выберите трек")
                                                .size(11.5)
                                                .color(theme::MUTED),
                                        )
                                        .truncate(),
                                    );
                                }
                            },
                        );
                        if let Some(t) = &self.player.track {
                            let id = t.id;
                            let liked = self.is_liked(id);
                            if icon_button(
                                ui,
                                icons::HEART,
                                16.0,
                                if liked { theme::ACCENT } else { theme::MUTED },
                            )
                            .on_hover_text(if liked {
                                "Убрать лайк"
                            } else {
                                "Нравится"
                            })
                            .clicked()
                            {
                                self.toggle_like(&t.clone());
                            }
                            let disliked = self.is_disliked(id);
                            if icon_button(
                                ui,
                                icons::THUMBS_DOWN,
                                16.0,
                                if disliked {
                                    theme::DANGER
                                } else {
                                    theme::MUTED
                                },
                            )
                            .on_hover_text(if disliked {
                                "Убрать дизлайк"
                            } else {
                                "Не рекомендовать"
                            })
                            .clicked()
                            {
                                if let Some(track) = self.player.track.clone() {
                                    self.toggle_dislike(&track);
                                }
                            }
                        }
                    },
                );

                // Center: everything (times and transport) sits exactly on the axis.
                // Fixed-width time columns mean changing digits never move anything.
                let axis = center_rect.center().y;

                let time_w = 42.0;
                let controls_w = 300.;
                let transport_rect = Rect::from_center_size(
                    egui::pos2(center_rect.center().x, axis),
                    Vec2::new(controls_w, 38.0),
                );
                let dur = self
                    .player
                    .track
                    .as_ref()
                    .map(|t| t.duration())
                    .unwrap_or_default();
                let shown = self.player.seek_drag.unwrap_or(self.player.position);
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(transport_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 8.;
                        ui.allocate_ui_with_layout(
                            Vec2::new(time_w, 20.0),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if has_track {
                                    ui.label(
                                        RichText::new(format_duration(Duration::from_secs_f64(
                                            shown,
                                        )))
                                        .size(10.5)
                                        .color(theme::MUTED),
                                    );
                                }
                            },
                        );
                        if icon_button(
                            ui,
                            icons::SHUFFLE,
                            15.0,
                            if !has_track {
                                theme::DIM
                            } else if self.shuffle {
                                theme::ACCENT
                            } else {
                                theme::MUTED
                            },
                        )
                        .clicked()
                        {
                            self.shuffle = !self.shuffle;
                            self.reset_prefetch();
                        }
                        if icon_button(
                            ui,
                            icons::SKIP_BACK,
                            18.0,
                            if has_track { theme::TEXT } else { theme::DIM },
                        )
                        .clicked()
                        {
                            self.prev_track();
                        }
                        let (rect, resp) =
                            ui.allocate_exact_size(Vec2::splat(38.0), Sense::click());
                        let play_fill = if has_track {
                            theme::ACCENT
                        } else {
                            theme::SURFACE_3
                        };
                        ui.painter().circle_filled(rect.center(), 19.0, play_fill);
                        let icon = if self.player.loading {
                            icons::MUSIC_NOTES
                        } else if self.audio.is_active() && !self.audio.is_paused() {
                            icons::PAUSE
                        } else {
                            icons::PLAY
                        };
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            icon,
                            FontId::new(18.0, egui::FontFamily::Proportional),
                            if has_track {
                                Color32::WHITE
                            } else {
                                theme::MUTED
                            },
                        );
                        if resp.clicked() && has_track && !self.player.loading {
                            self.toggle_play();
                        }
                        if icon_button(
                            ui,
                            icons::SKIP_FORWARD,
                            18.0,
                            if has_track { theme::TEXT } else { theme::DIM },
                        )
                        .clicked()
                        {
                            self.next_track(false);
                        }
                        let repeat_icon = if self.repeat == Repeat::One {
                            icons::REPEAT_ONCE
                        } else {
                            icons::REPEAT
                        };
                        if icon_button(
                            ui,
                            repeat_icon,
                            15.0,
                            if !has_track {
                                theme::DIM
                            } else if self.repeat == Repeat::Off {
                                theme::MUTED
                            } else {
                                theme::ACCENT
                            },
                        )
                        .clicked()
                        {
                            self.repeat = match self.repeat {
                                Repeat::Off => Repeat::All,
                                Repeat::All => Repeat::One,
                                Repeat::One => Repeat::Off,
                            };
                            self.reset_prefetch();
                        }
                        ui.allocate_ui_with_layout(
                            Vec2::new(time_w, 20.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                if has_track {
                                    ui.label(
                                        RichText::new(format_duration(dur))
                                            .size(10.5)
                                            .color(theme::MUTED),
                                    );
                                }
                            },
                        );
                    },
                );
                if has_track {
                    self.draw_caption(
                        &mut ui,
                        Rect::from_center_size(
                            egui::pos2(gx + caption.center().x, axis),
                            Vec2::new(caption.width(), 44.),
                        ),
                    );
                }
                self.draw_progress(&mut ui, bar, wave);

                // Right: volume
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(right_rect)
                        .layout(Layout::right_to_left(Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.;
                        let (base, extra) = volume_widths(
                            side_w
                                - if self.settings.show_player_button {
                                    34.
                                } else {
                                    0.
                                },
                        );
                        let mut vol = self.audio.volume();
                        if volume_slider(ui, Id::unique("player-volume"), &mut vol, base, extra) {
                            self.audio.set_volume(vol);
                            self.settings_dirty = true;
                        }
                        ui.label(
                            RichText::new(if vol <= crate::audio::VOLUME_MIN + 0.00005 {
                                icons::SPEAKER_SIMPLE_SLASH
                            } else {
                                icons::SPEAKER_HIGH
                            })
                            .size(17.0)
                            .color(theme::MUTED),
                        );
                        if self.settings.show_player_button
                            && icon_button(
                                ui,
                                icons::WAVE_SINE,
                                16.,
                                if self.now.open {
                                    theme::ACCENT
                                } else {
                                    theme::MUTED
                                },
                            )
                            .on_hover_text("Экран воспроизведения")
                            .clicked()
                            && has_track
                        {
                            self.now.open = !self.now.open;
                        }
                        let radio = icon_button(
                            ui,
                            icons::BROADCAST,
                            17.0,
                            if has_track { theme::MUTED } else { theme::DIM },
                        );
                        if radio.clicked() && has_track {
                            if let Some(seed) = self.player.track.clone() {
                                self.play_radio((*seed).clone());
                            }
                        }
                        radio.on_hover_text("Радио по треку");
                        if icon_button(
                            ui,
                            icons::QUEUE,
                            17.,
                            if self.queue_open {
                                theme::ACCENT
                            } else {
                                theme::MUTED
                            },
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Очередь")
                        .clicked()
                        {
                            self.queue_open = true;
                        }
                    },
                );
                panel_ui.take_available_space();
            });
        Self::panel_handle(&mut self.panel_draft, ui, panel.response.rect, 1);
        panel.response.rect.height()
    }

    fn draw_progress(&mut self, ui: &mut Ui, bar: Rect, wave: f32) {
        let id = progress_id();
        let mut hit = bar;
        hit.min.y = bar.bottom() - SEEK_HEIGHT - WAVE_EXTRA * wave;
        let resp = ui.interact(hit, id, Sense::click_and_drag());
        let has_track = self.player.track.is_some();
        let hovered = resp.hovered() || resp.dragged() || self.player.seek_drag.is_some();
        let t = ui
            .ctx()
            .animate_bool_with_time(id.with("grow"), hovered, 0.12);
        let line_h = egui::lerp(3.0 + 4.0 * t..=2., wave);
        let top = bar.bottom() - line_h;
        let rail = Rect::from_min_max(
            egui::pos2(bar.left(), top),
            egui::pos2(bar.right(), bar.bottom()),
        );
        ui.painter().rect_filled(rail, 0.0, theme::SURFACE_3);
        if !has_track {
            return;
        }
        let duration = self
            .player
            .track
            .as_ref()
            .map(|t| t.duration().as_secs_f64())
            .unwrap_or(0.0);
        // Use the high-resolution decoder position. No animation clock while paused or in the background.
        if self.playing()
            && !self.player.loading
            && self.player.seek_drag.is_none()
            && ui.input(|i| i.focused && i.viewport().minimized != Some(true))
        {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        let pos = self.player.seek_drag.unwrap_or(self.player.position);
        let frac = if duration > 0.0 {
            (pos / duration).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let x = bar.left() + bar.width() * frac as f32;
        // Blend the fractional end pixel instead of jumping between whole pixels.
        let scale = ui.ctx().pixels_per_point();
        let edge = (x * scale).floor() / scale;
        if edge > bar.left() {
            ui.painter().rect_filled(
                Rect::from_min_max(egui::pos2(bar.left(), top), egui::pos2(edge, bar.bottom())),
                0.0,
                theme::ACCENT,
            );
        }
        if x > edge && edge >= bar.left() {
            ui.painter().rect_filled(
                Rect::from_min_max(
                    egui::pos2(edge, top),
                    egui::pos2((edge + 1. / scale).min(bar.right()), bar.bottom()),
                ),
                0.,
                theme::ACCENT.gamma_multiply((x - edge) * scale),
            );
        }
        if wave > 0.01 {
            let cursor = ui
                .input(|i| i.pointer.latest_pos())
                .map_or(x, |p| p.x.clamp(hit.left(), hit.right()));
            super::waveform::paint(
                ui,
                hit,
                self.now.samples(),
                x,
                cursor,
                wave,
                Duration::from_secs_f64(duration),
            );
        }
        if t > 0.01 {
            ui.painter().circle_filled(
                egui::pos2(x, top + line_h * 0.5 - 3. * wave),
                (3.0 + 1.5 * t) * t,
                Color32::WHITE,
            );
        }
        if resp.dragged() || resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                let f = ((p.x - bar.left()) / bar.width()).clamp(0.0, 1.0) as f64;
                if resp.dragged() {
                    self.player.seek_drag = Some(f * duration);
                } else {
                    self.seek_to(f * duration);
                }
            }
        }
        if resp.drag_stopped() {
            if let Some(f) = self.player.seek_drag.take() {
                self.seek_to(f);
            }
        }
    }

    // ------------------------------------------------------------------
    // Content pages
    // ------------------------------------------------------------------
}

// Leave space for speaker, radio, queue and their gaps, even at low volume.
fn volume_widths(side: f32) -> (f32, f32) {
    let available = side - 104.;
    let base = PLAYER_VOLUME_BASE_W.min(available * 0.70);
    (base, PLAYER_VOLUME_EXTRA_W.min(available - base))
}
#[test]
fn volume_expansion_fits_beside_queue() {
    for width in 200..=300 {
        let (base, extra) = volume_widths(width as f32);
        assert!(
            base > 2. * VOLUME_RAIL_PAD && extra > 0. && base + extra + 104. <= width as f32 + 0.01
        );
    }
}

fn player_regions(w: f32, left: bool, active: bool) -> (f32, f32, Rect) {
    let side = (206. + (w - 894.).max(0.) * 0.21).min(300.);
    let gap = 8.;
    let width = (w - 2. * side - 300. - 3. * gap)
        .min(158. + (w - 894.).max(0.) * 0.26)
        .min(360.);
    let shift = if active {
        (side + width + 2. * gap + 150. - w * 0.5).max(0.)
    } else {
        0.
    };
    let center = w * 0.5 + if left { shift } else { -shift };
    let space = (if left { center } else { w - center }) - 150. - side - 2. * gap;
    let width = space.min(490.).max(0.);
    let x = if left {
        center - 150. - gap - width
    } else {
        center + 150. + gap
    };
    (
        side,
        center,
        Rect::from_min_size(egui::pos2(x, 0.), egui::vec2(width, 44.)),
    )
}
#[test]
fn comments_clear_both_controls_and_expand() {
    for w in [894., 1024., 1280., 1600., 2400.] {
        for left in [false, true] {
            let (side, c, r) = player_regions(w, left, true);
            assert!(r.width() > 120. && r.left() >= side && r.right() <= w - side);
            assert!(if left {
                r.right() < c - 150.
            } else {
                r.left() > c + 150.
            });
            assert!(c - 150. >= side && c + 150. <= w - side);
            assert!(volume_widths(side - 34.).1 > 0.);
        }
    }
}

// Register first so the transport, caption and seek rail win hit testing.
pub(super) fn player_background(ui: &mut Ui, area: Rect) -> bool {
    ui.interact(area, Id::unique("player-background"), Sense::click())
        .clicked()
}
