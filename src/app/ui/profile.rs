use super::*;

pub(super) const PROFILE_EXPAND: f32 = 206.0;

#[derive(Default)]
pub(in crate::app) struct Profile {
    pub id: u64,
    pub busy: bool,
    pub error: Option<String>,
    pub original: Option<User>,
    pub name: String,
    pub description: String,
    avatar: Option<std::path::PathBuf>,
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
        let (slot, response) = ui.allocate_exact_size(Vec2::new(width, 38.0), Sense::click());
        let ctx = ui.ctx().clone();
        let id = response.id.with("profile");
        let expanded = self.profile.is_none() && !self.settings_open && !self.login.open;
        let hover_id = Id::unique("account-profile-hover");
        let was_hovered = ctx.data(|d| d.get_temp::<bool>(hover_id).unwrap_or_default());
        let active = expanded
            && ctx
                .pointer_hover_pos()
                .is_some_and(|p| slot.expand(1.0).contains(p));
        ctx.data_mut(|d| d.insert_temp(hover_id, active));
        if active != was_hovered {
            ctx.request_repaint();
        }

        let mut open = response.clicked();
        let mut edit = false;
        let painter = ui.painter();
        if t > 0.01 {
            let alpha = (t * 255.0).round().clamp(0.0, 255.0) as u8;
            painter.rect_filled(
                slot,
                19.0,
                Color32::from_rgba_unmultiplied(30, 30, 33, alpha),
            );
        }
        let avatar = Rect::from_center_size(
            egui::pos2(slot.left() + 15.0 + 4.0 * t, slot.center().y),
            Vec2::splat(30.0),
        );
        self.draw_cover_at(ui, avatar, user.avatar_url.as_deref(), 15);

        if expanded && t > 0.01 {
            let edit_visible = t > 0.8;
            let mut area = slot;
            if edit_visible {
                area.max.x -= 38.0;
            }
            let open_resp = ui
                .interact(area, id.with("open"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            open |= open_resp.clicked();
            let text_left = avatar.right() + 8.0;
            let max_w = area.max.x - text_left - 4.0;
            if max_w > 12.0 {
                let color = if open_resp.hovered() {
                    theme::ACCENT
                } else {
                    theme::TEXT
                };
                let g = elided_galley(ui, user.name(), theme::semibold(13.0), color, max_w);
                ui.painter().galley(
                    egui::pos2(text_left, slot.center().y - g.size().y * 0.5),
                    g,
                    color,
                );
            }
            if edit_visible {
                let p = Rect::from_center_size(
                    slot.right_center() - Vec2::new(19.0, 0.0),
                    Vec2::splat(30.0),
                );
                let b = ui
                    .interact(p, id.with("edit"), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Изменить профиль");
                ui.painter().circle_filled(
                    p.center(),
                    15.0,
                    if b.hovered() {
                        theme::ACCENT
                    } else {
                        theme::SURFACE
                    },
                );
                ui.painter().text(
                    p.center(),
                    Align2::CENTER_CENTER,
                    icons::PENCIL,
                    FontId::proportional(15.0),
                    theme::TEXT,
                );
                edit = b.clicked();
            }
        }
        if active {
            let stroke = Stroke::new(1.5, theme::ACCENT);
            if t > 0.05 {
                ui.painter()
                    .rect_stroke(slot, 19.0, stroke, egui::StrokeKind::Inside);
            } else {
                ui.painter().circle_stroke(avatar.center(), 15.5, stroke);
            }
        }
        response.on_hover_cursor(egui::CursorIcon::PointingHand);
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
        let mut close = false;
        let modal = egui::Modal::new(Id::unique("profile-editor"))
            .frame(theme::card().inner_margin(20))
            .show(ctx, |ui| {
                ui.set_width(460f32.min(ctx.content_rect().width() - 72.));
                ui.heading("Изменить профиль");
                if p.busy {
                    ui.spinner();
                    return;
                }
                if let Some(error) = &p.error {
                    ui.colored_label(theme::DANGER, error);
                }
                let Some(original) = &p.original else {
                    close = ui.button("Закрыть").clicked();
                    return;
                };
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(54.), Sense::hover());
                    self.draw_cover_at(ui, r, original.avatar_url.as_deref(), 27);
                    if ui.button("Выбрать аватар").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .add_filter("Фото", &["jpg", "jpeg", "png"])
                            .pick_file()
                    {
                        p.avatar = Some(path);
                    }
                    if p.avatar.is_some() && ui.button("Сбросить").clicked() {
                        p.avatar = None;
                    }
                });
                ui.label("Имя");
                ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(f32::INFINITY));
                ui.label("Описание");
                ui.add(
                    egui::TextEdit::multiline(&mut p.description)
                        .desired_rows(5)
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal(|ui| {
                    close = pill_button(
                        ui,
                        110.,
                        34.,
                        None,
                        "Отмена",
                        theme::SURFACE_2,
                        theme::TEXT,
                        None,
                    )
                    .clicked();
                    if pill_button(
                        ui,
                        128.,
                        34.,
                        None,
                        "Сохранить",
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
                                avatar: p.avatar.clone(),
                            }),
                        );
                    }
                });
            });
        if p.busy || (!close && !modal.should_close()) {
            self.profile = Some(p);
        }
    }
}
