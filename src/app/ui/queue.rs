use super::*;
impl App {
    pub(in crate::app) fn draw_queue_window(&mut self, ctx: &egui::Context) {
        if !self.queue_open {
            return;
        }
        let mut close = false;
        let mut play_index = None;

        let current = self.queue_pos;
        let modal = egui::Modal::new(Id::unique("queue-modal"))
            .frame(theme::card())
            .show(ctx, |ui| {
                super::now::modal_progress(ui);
                ui.set_width(500.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Очередь")
                            .font(theme::bold(22.0))
                            .color(theme::TEXT),
                    );
                    ui.label(
                        RichText::new(format!("{} треков", self.queue.len()))
                            .size(12.0)
                            .color(theme::MUTED),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, icons::X, 16.0, theme::MUTED).clicked() {
                            close = true;
                        }
                        if !self.queue.is_empty() && ui.button("Очистить").clicked() {
                            self.radio_seq.advance();
                            self.cancel_card_play();
                            self.reset_queue_tail();
                            self.queue = Rc::default();
                            self.queue_pos = 0;
                            self.audio.release();
                            self.player = PlayerState::default();
                            close = true;
                        }
                    });
                });
                ui.add_space(8.0);
                if self.queue.is_empty() {
                    self.empty_state(
                        ui,
                        icons::QUEUE,
                        "Очередь пуста",
                        "Треки появятся здесь, когда вы начнёте слушать.",
                    );
                } else {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let rows = Rc::clone(&self.queue);
                    ScrollArea::vertical().max_height(420.0).show_rows(
                        ui,
                        46.0,
                        rows.len(),
                        |ui, range| {
                            for i in range {
                                let t = &rows[i];
                                let (rect, resp) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), 46.0),
                                    Sense::click(),
                                );
                                if !ui.is_rect_visible(rect) {
                                    continue;
                                }
                                if i == current || resp.hovered() {
                                    ui.painter().rect_filled(
                                        rect,
                                        8.0,
                                        if i == current {
                                            theme::SURFACE_2
                                        } else {
                                            theme::SURFACE
                                        },
                                    );
                                }
                                let (cover, _) = (
                                    Rect::from_min_size(
                                        rect.left_top() + Vec2::new(6.0, 6.0),
                                        Vec2::splat(34.0),
                                    ),
                                    (),
                                );
                                self.draw_cover_at(ui, cover, t.cover_url(), 6);
                                let right = rect.right_center() - egui::vec2(10., 0.);
                                let count = tracks::play_count(ui, t, right);
                                let width = right.x - count - cover.right() - 22.;
                                let color = if i == current {
                                    theme::ACCENT_SOFT
                                } else {
                                    theme::TEXT
                                };
                                let title = elided_galley(
                                    ui,
                                    t.title(),
                                    theme::semibold(12.5),
                                    color,
                                    width,
                                );
                                let pos = egui::pos2(cover.right() + 10., rect.top() + 7.);
                                let open = self.row_title(ui, t, resp.id, pos, &title);
                                ui.painter().galley(pos, title, color);
                                let artist = elided_galley(
                                    ui,
                                    t.artist(),
                                    FontId::proportional(10.5),
                                    theme::MUTED,
                                    width,
                                );
                                ui.painter().galley(
                                    pos + egui::vec2(0., 18.),
                                    artist,
                                    theme::MUTED,
                                );
                                if open {
                                    self.navigate(Route::Track(t.id));
                                    close = true;
                                } else if resp.clicked() {
                                    play_index = Some(i);
                                }
                            }
                        },
                    );
                }
            });
        if modal.backdrop_response.clicked() {
            close = true;
        }
        if let Some(i) = play_index {
            if i == self.queue_pos && self.queue.get(i).is_some_and(|t| self.current_is(t.id)) {
                self.toggle_play();
            } else {
                self.queue_pos = i;
                self.start_current();
            }
            close = true;
        }
        if close {
            self.queue_open = false;
        }
    }

    pub(in crate::app) fn draw_toasts(&mut self, ctx: &egui::Context, bar_height: f32) {
        if self.toasts.is_empty() {
            return;
        }

        egui::Area::new(Id::unique("toasts"))
            .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-20.0, -bar_height - 8.))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                super::now::modal_progress(ui);
                ui.set_max_width(380.0);
                for toast in &self.toasts {
                    let (fill, icon, color) = match toast.kind {
                        ToastKind::Info => (theme::SURFACE_2, icons::INFO, theme::MUTED),
                        ToastKind::Ok => (
                            Color32::from_rgb(20, 46, 30),
                            icons::CHECK_CIRCLE,
                            theme::OK,
                        ),
                        ToastKind::Error => (
                            Color32::from_rgb(52, 22, 22),
                            icons::WARNING_CIRCLE,
                            theme::DANGER,
                        ),
                    };
                    Frame::NONE
                        .fill(fill)
                        .stroke(Stroke::new(1.0, theme::BORDER))
                        .corner_radius(10.0)
                        .inner_margin(10)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(icon).size(15.0).color(color));
                                ui.label(RichText::new(&toast.text).size(12.0).color(theme::TEXT));
                            });
                            if let Some(link) = &toast.track_url
                                && ui.link("Открыть в SoundCloud").clicked()
                            {
                                crate::shell::open_track(link);
                            }
                        });
                }
            });
    }

    // ------------------------------------------------------------------
    // States and small helpers
    // ------------------------------------------------------------------
}
