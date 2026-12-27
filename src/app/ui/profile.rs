use super::*;

pub(super) const PROFILE_EXPAND: f32 = 206.0;

pub(super) fn ease(t: f32) -> f32 {
    let x = t.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

fn field(ui: &mut Ui, label: &str, value: &mut String, multi: bool) {
    ui.add_space(10.);
    ui.label(
        RichText::new(label)
            .font(theme::semibold(13.))
            .color(theme::MUTED),
    );
    ui.add_space(2.);
    let frame = egui::Frame::NONE
        .fill(theme::SURFACE_2)
        .corner_radius(12)
        .inner_margin(12)
        .show(ui, |ui| {
            let edit = if multi {
                egui::TextEdit::multiline(value)
                    .desired_rows(4)
                    .hint_text("Расскажите о себе")
            } else {
                egui::TextEdit::singleline(value).hint_text("Ваше имя")
            };
            let edit = edit
                .frame(egui::Frame::NONE)
                .desired_width(f32::INFINITY)
                .font(FontId::proportional(14.));
            if multi {
                egui::ScrollArea::vertical()
                    .id_salt("profile-bio")
                    .max_height(102.)
                    .show(ui, |ui| ui.add(edit))
                    .inner
            } else {
                ui.add(edit)
            }
        });
    let focus = ui.ctx().animate_bool_with_time(
        frame.inner.id.with("focus"),
        frame.inner.has_focus(),
        0.15,
    );
    ui.painter().rect_stroke(
        frame.response.rect,
        12.,
        Stroke::new(1., theme::ACCENT.gamma_multiply(focus)),
        egui::StrokeKind::Inside,
    );
}

#[derive(Default)]
pub(in crate::app) struct Profile {
    pub id: u64,
    pub busy: bool,
    pub error: Option<String>,
    pub original: Option<User>,
    pub name: String,
    pub description: String,
    avatar: Option<(std::sync::Arc<Vec<u8>>, egui::TextureHandle)>,
    pending: Option<std::sync::mpsc::Receiver<anyhow::Result<crate::profile::Avatar>>>,
}
impl App {
    pub(super) fn account_avatar(&mut self, ui: &mut Ui, t: f32) {
        let Some(user) = self.me.as_ref().map(Me::to_user).or_else(|| {
            self.session.as_ref()?.user.as_ref().map(|u| User {
                id: u.id,
                username: u.username.clone(),
                avatar_url: u.avatar_url.clone(),
                permalink_url: u.permalink_url.clone(),
                ..Default::default()
            })
        }) else {
            ui.spinner();
            return;
        };
        let width = 30.0 + PROFILE_EXPAND * t;
        let (slot, response) = ui.allocate_exact_size(Vec2::new(width, 38.0), Sense::hover());
        let ctx = ui.ctx().clone();
        let id = response.id.with("profile");
        let expanded = self.profile.is_none() && !self.settings_open && !self.login.open;
        let hover_id = Id::unique("account-profile-hover");
        let was_hovered = ctx.data(|d| d.get_temp::<bool>(hover_id).unwrap_or_default());
        let active = expanded
            && ctx
                .pointer_hover_pos()
                .is_some_and(|p| slot.expand(1.0).contains(p));
        let until = hover_id.with("until");
        let now = ctx.input(|i| i.time);
        if active {
            ctx.data_mut(|d| d.insert_temp(until, now + 0.10));
        }
        let remaining = ctx.data(|d| d.get_temp::<f64>(until).unwrap_or_default()) - now;
        if !active && was_hovered && expanded && remaining > 0. {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(remaining));
        }
        let active = active || (expanded && was_hovered && remaining > 0.);
        ctx.data_mut(|d| d.insert_temp(hover_id, active));
        if active != was_hovered {
            ctx.request_repaint();
        }

        let painter = ui.painter().clone();
        painter.rect_filled(slot, 19., theme::SURFACE_2.gamma_multiply(t));
        painter.rect_stroke(
            slot,
            19.,
            Stroke::new(1., theme::ACCENT.gamma_multiply(t * 0.52)),
            egui::StrokeKind::Inside,
        );
        let avatar = Rect::from_center_size(
            egui::pos2(slot.left() + 15. + 4. * t, slot.center().y),
            Vec2::splat(30.),
        );
        self.draw_cover_at(ui, avatar, user.avatar_url.as_deref(), 15);
        let fade = ease((t - 0.60) / 0.38);
        let mut area = slot;
        if fade > 0. {
            area.max.x -= 38.;
        }
        let name = ui
            .interact(area, id.with("open"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let open = expanded && name.clicked();
        let mut edit = false;
        if t > 0.05 {
            let left = avatar.right() + 10.;
            let color = if name.hovered() {
                theme::ACCENT
            } else {
                theme::TEXT
            };
            let text = elided_galley(
                ui,
                user.name(),
                theme::semibold(13.),
                color,
                PROFILE_EXPAND - 56.,
            );
            let mut clip = slot;
            clip.max.x -= 38.;
            if clip.right() > left {
                painter
                    .with_clip_rect(clip)
                    .galley_with_override_text_color(
                        egui::pos2(left, slot.center().y - text.size().y * 0.5),
                        text,
                        color.gamma_multiply(ease((t - 0.2) / 0.6)),
                    );
            }
        }
        if fade > 0. {
            let center = slot.right_center() - Vec2::new(19., 0.);
            let b = ui
                .interact(
                    Rect::from_center_size(center, Vec2::splat(34.)),
                    id.with("edit"),
                    Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Изменить профиль");
            let h = ctx.animate_bool_with_time(id.with("pencil"), b.hovered(), 0.14);
            let r = 12. + 3. * fade + h;
            painter.circle_filled(center, r, theme::SURFACE.gamma_multiply(fade));
            painter.circle_filled(center, r, theme::ACCENT.gamma_multiply(h * fade));
            painter.text(
                center,
                Align2::CENTER_CENTER,
                icons::PENCIL,
                FontId::proportional(15.),
                theme::TEXT.gamma_multiply(fade),
            );
            edit = expanded && b.clicked();
        }
        if edit {
            self.profile = Some(Profile {
                id: user.id,
                busy: true,
                ..Default::default()
            });
            self.backend.profile(user.id, None);
        } else if open {
            self.navigate(Route::User(user));
        }
    }
    pub(in crate::app) fn draw_profile_editor(&mut self, ctx: &egui::Context) {
        let Some(mut p) = self.profile.take() else {
            return;
        };

        use std::sync::mpsc::{TryRecvError, channel};
        if let Some(rx) = &p.pending {
            match rx.try_recv() {
                Ok(Ok(photo)) => {
                    p.avatar = Some((
                        photo.jpeg,
                        ctx.load_texture(
                            "avatar-preview",
                            photo.preview,
                            egui::TextureOptions::LINEAR,
                        ),
                    ));
                    p.pending = None;
                }
                Err(TryRecvError::Empty) => {}
                result => {
                    p.pending = None;
                    p.error = Some(match result {
                        Ok(Err(e)) => e.to_string(),
                        _ => "Не удалось подготовить фото".into(),
                    });
                }
            }
        }
        let mut close = false;
        let modal = egui::Modal::new(Id::unique("profile-editor"))
            .frame(theme::card().inner_margin(20).corner_radius(18))
            .show(ctx, |ui| {
                super::now::modal_progress(ui);
                ui.set_width(460f32.min(ctx.content_rect().width() - 72.));
                if p.busy {
                    ui.disable();
                }
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Изменить профиль")
                            .font(theme::bold(21.))
                            .color(theme::TEXT),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = icon_button(ui, icons::X, 16., theme::MUTED).clicked();
                    });
                });
                ui.add_space(12.);
                if let Some(error) = &p.error {
                    ui.colored_label(theme::DANGER, error);
                }
                let Some(original) = &p.original else {
                    if p.busy {
                        ui.spinner();
                    }
                    return;
                };
                egui::ScrollArea::vertical()
                    .id_salt("profile-form")
                    .max_height((ctx.content_rect().height() - 190.).max(130.))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(72.), Sense::hover());
                            if let Some((_, tex)) = &p.avatar {
                                egui::Image::new(egui::load::SizedTexture::new(tex.id(), r.size()))
                                    .corner_radius(36)
                                    .paint_at(ui, r);
                            } else {
                                self.draw_cover_at(ui, r, original.avatar_url.as_deref(), 36);
                            }
                            ui.add_space(6.);
                            ui.vertical(|ui| {
                                ui.add_space(6.);
                                ui.horizontal(|ui| {
                                    if p.pending.is_some() {
                                        ui.spinner();
                                        ui.label("Подготовка фото…");
                                        return;
                                    }
                                    if pill_button(
                                        ui,
                                        146.,
                                        34.,
                                        Some(icons::PENCIL),
                                        "Выбрать фото",
                                        theme::SURFACE_2,
                                        theme::TEXT,
                                        None,
                                    )
                                    .clicked()
                                        && let Some(path) = rfd::FileDialog::new()
                                            .add_filter("Фото", &["jpg", "jpeg", "png"])
                                            .pick_file()
                                    {
                                        let (tx, rx) = channel();
                                        p.pending = Some(rx);
                                        p.error = None;
                                        let ctx = ctx.clone();
                                        self.backend.update_runtime().spawn_blocking(move || {
                                            let _ = tx.send(crate::profile::prepare_avatar(&path));
                                            ctx.request_repaint();
                                        });
                                    }
                                    if p.avatar.is_some()
                                        && pill_button(
                                            ui,
                                            100.,
                                            34.,
                                            None,
                                            "Сбросить",
                                            theme::SURFACE_2,
                                            theme::TEXT,
                                            None,
                                        )
                                        .clicked()
                                    {
                                        p.avatar = None;
                                        p.error = None;
                                    }
                                });
                                ui.label(
                                    RichText::new("JPG или PNG до 10 МБ")
                                        .size(12.)
                                        .color(theme::MUTED),
                                );
                            });
                        });
                        field(ui, "Имя", &mut p.name, false);
                        field(ui, "Описание", &mut p.description, true);
                    });
                ui.add_space(16.);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let can_save = p.pending.is_none() && !p.name.trim().is_empty();
                    ui.add_enabled_ui(can_save, |ui| {
                        if pill_button(
                            ui,
                            138.,
                            36.,
                            Some(icons::CHECK),
                            if p.busy {
                                "Сохраняем…"
                            } else {
                                "Сохранить"
                            },
                            theme::ACCENT,
                            Color32::WHITE,
                            None,
                        )
                        .clicked()
                        {
                            p.busy = true;
                            p.error = None;
                            self.backend.profile(
                                p.id,
                                Some(crate::profile::Edit {
                                    original: original.clone(),
                                    name: p.name.clone(),
                                    description: p.description.clone(),
                                    avatar: p.avatar.as_ref().map(|(jpeg, _)| jpeg.clone()),
                                }),
                            );
                        }
                    });
                    close |= pill_button(
                        ui,
                        102.,
                        36.,
                        None,
                        "Отмена",
                        theme::SURFACE_2,
                        theme::TEXT,
                        None,
                    )
                    .clicked();
                });
            });
        if p.busy || (!close && !modal.should_close()) {
            self.profile = Some(p);
        }
    }
}

#[test]
fn profile_transition_is_bounded_and_monotone() {
    assert_eq!(ease(-0.2), 0.);
    assert_eq!(ease(1.2), 1.);
    assert_eq!(ease(0.5), 0.5);
    assert!((1..=100).all(|n| ease(n as f32 / 100.) >= ease((n - 1) as f32 / 100.)));
}
