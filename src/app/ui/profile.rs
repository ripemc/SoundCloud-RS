use super::*;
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
    pub(super) fn account_avatar(&mut self, ui: &mut Ui) {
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
        let (r, response) = ui.allocate_exact_size(Vec2::splat(30.), Sense::click());
        let ctx = &ui.ctx().clone();
        let id = response.id.with("profile");
        let hovered = ctx.data(|d| d.get_temp::<bool>(id).unwrap_or_default());
        let t = ctx.animate_bool_with_time(id, hovered, 0.22);
        let size = Vec2::new(36. + 206. * t, 38.);
        let rect = Rect::from_min_size(egui::pos2(r.right() + 3. - size.x, r.bottom() + 3.), size);
        let active = (response.hovered()
            || hovered
                && ctx
                    .pointer_hover_pos()
                    .is_some_and(|p| rect.expand(5.).contains(p)))
            && self.profile.is_none()
            && !self.settings_open
            && !self.login.open;
        ctx.data_mut(|d| d.insert_temp(id, active));
        if active != hovered {
            ctx.request_repaint();
        }
        let mut open = response.clicked();
        let mut edit = false;
        self.draw_cover_at(ui, r, user.avatar_url.as_deref(), 15);
        response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if t > 0.01 && self.profile.is_none() && !self.settings_open {
            egui::Area::new(id.with("expanded"))
                .order(egui::Order::Foreground)
                .fixed_pos(rect.min)
                .movable(false)
                .show(ctx, |ui| {
                    let (bar, _) = ui.allocate_exact_size(size, Sense::hover());
                    ui.painter().rect_filled(bar, 19., theme::SURFACE_2);
                    let avatar = Rect::from_center_size(
                        bar.left_center() + Vec2::new(19., 0.),
                        Vec2::splat(30.),
                    );
                    self.draw_cover_at(ui, avatar, user.avatar_url.as_deref(), 15);
                    let mut area = bar;
                    if t > 0.8 {
                        area.max.x -= 38.;
                        let p = Rect::from_center_size(
                            bar.right_center() - Vec2::new(19., 0.),
                            Vec2::splat(30.),
                        );
                        let b = ui
                            .interact(p, id.with("edit"), Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Изменить профиль");
                        ui.painter().circle_filled(
                            p.center(),
                            15.,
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
                            FontId::proportional(15.),
                            theme::TEXT,
                        );
                        edit = b.clicked();
                    }
                    let b = ui
                        .interact(area, id.with("open"), Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    open |= b.clicked();
                    if area.width() > 50. {
                        let g = elided_galley(
                            ui,
                            user.name(),
                            theme::semibold(13.),
                            if b.hovered() {
                                theme::ACCENT
                            } else {
                                theme::TEXT
                            },
                            area.width() - 48.,
                        );
                        ui.painter().galley(
                            area.left_center() + Vec2::new(42., -g.size().y * 0.5),
                            g,
                            theme::TEXT,
                        );
                    }
                });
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
