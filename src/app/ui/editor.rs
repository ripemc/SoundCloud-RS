use super::*;
use crate::playlist::Change;

#[derive(Default)]
pub(in crate::app) struct Editor {
    pub(in crate::app) busy: bool,
    pub(in crate::app) error: Option<String>,
    add: Option<u64>,
    pick: bool,
    confirm_delete: bool,
    existing: Option<Rc<Playlist>>,
    order: Vec<usize>,
    title: String,
    public: bool,
    cover: Option<std::path::PathBuf>,
}
fn row_control(
    ui: &mut Ui,
    id: Id,
    center: egui::Pos2,
    icon: &str,
    tip: &str,
    enabled: bool,
) -> bool {
    let rect = Rect::from_center_size(center, Vec2::splat(30.));
    let resp = ui.interact(
        rect,
        id,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let hot = enabled && resp.hovered();
    ui.painter().circle_filled(
        center,
        15.,
        if hot {
            theme::SURFACE_3
        } else {
            theme::SURFACE_2
        },
    );
    let color = if !enabled {
        theme::DIM
    } else if hot {
        if icon == icons::X {
            theme::DANGER
        } else {
            theme::ACCENT
        }
    } else {
        theme::TEXT
    };
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        icon,
        FontId::proportional(15.),
        color,
    );
    enabled
        && resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tip)
            .clicked()
}

fn secondary(ui: &mut Ui, width: f32, text: &str) -> Response {
    pill_button(
        ui,
        width,
        34.,
        None,
        text,
        theme::SURFACE_2,
        theme::TEXT,
        Some(theme::BORDER),
    )
}

impl App {
    pub(super) fn add_to_playlist(&mut self, track: u64) {
        if self.session.is_none() {
            self.login.open = true;
            return;
        }
        if !self.playlists.loaded && !self.playlists.loading {
            self.playlists.begin();
            self.backend.my_playlists(false, None);
        }
        self.editor = Some(Editor {
            add: Some(track),
            pick: true,
            ..Default::default()
        });
    }
    pub(super) fn edit_playlist(&mut self, existing: Option<Rc<Playlist>>) {
        let mut e = Editor::default();
        if let Some(pl) = existing {
            e.title = pl.title.clone();
            e.public = pl.sharing.as_deref() == Some("public");
            e.order = (0..pl.tracks.len()).collect();
            e.existing = Some(pl);
        }
        self.editor = Some(e);
    }
    fn editor_tracks(
        &mut self,
        ui: &mut Ui,
        pl: &Playlist,
        order: &mut Vec<usize>,
        max_height: f32,
    ) {
        let mut remove = None;
        let mut swap = None;
        ui.add_space(3.);
        ui.label(
            RichText::new(format!("Треки · {}", order.len()))
                .font(theme::semibold(15.))
                .color(theme::TEXT),
        );
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            ScrollArea::vertical()
                .id_salt(("editor-tracks", pl.id))
                .max_height(max_height.clamp(62., 360.))
                .show_rows(ui, 54., order.len(), |ui, range| {
                    for i in range {
                        let track = &pl.tracks[order[i]];
                        let (r, resp) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width() - 12., 54.),
                            Sense::hover(),
                        );
                        if ui.rect_contains_pointer(r) {
                            ui.painter().rect_filled(r, 10., theme::BG);
                        }
                        let art = Rect::from_min_size(r.min + Vec2::new(5., 7.), Vec2::splat(40.));
                        self.draw_cover_at(ui, art, track.cover_url(), 8);
                        let x = r.right() - 18.;
                        let y = r.center().y;
                        let id = resp.id.with(order[i]);
                        if row_control(
                            ui,
                            id.with("up"),
                            egui::pos2(x - 74., y),
                            icons::UP,
                            "Переместить выше",
                            i > 0,
                        ) {
                            swap = Some((i, i - 1));
                        }
                        if row_control(
                            ui,
                            id.with("down"),
                            egui::pos2(x - 37., y),
                            icons::DOWN,
                            "Переместить ниже",
                            i + 1 < order.len(),
                        ) {
                            swap = Some((i, i + 1));
                        }
                        if row_control(
                            ui,
                            id.with("remove"),
                            egui::pos2(x, y),
                            icons::X,
                            "Убрать из плейлиста",
                            true,
                        ) {
                            remove = Some(i);
                        }
                        let duration = if track.duration.is_some() {
                            format_duration(track.duration())
                        } else {
                            "—".to_owned()
                        };
                        ui.painter().text(
                            egui::pos2(x - 108., y),
                            Align2::RIGHT_CENTER,
                            duration,
                            FontId::proportional(12.),
                            theme::MUTED,
                        );
                        let left = art.right() + 11.;
                        let width = (x - 168. - left).max(0.);
                        for (text, font, color, offset) in [
                            (track.title(), theme::semibold(14.), theme::TEXT, -9.),
                            (track.artist(), FontId::proportional(12.), theme::MUTED, 10.),
                        ] {
                            let g = elided_galley(ui, text, font, color, width);
                            ui.painter().galley(
                                egui::pos2(left, y + offset - g.size().y * 0.5),
                                g,
                                color,
                            );
                        }
                    }
                });
        });
        if let Some(i) = remove {
            order.remove(i);
        }
        if let Some((a, b)) = swap {
            order.swap(a, b);
        }
    }

    pub(in crate::app) fn draw_editor(&mut self, ctx: &egui::Context) {
        let Some(mut e) = self.editor.take() else {
            return;
        };
        let mut cancel = false;
        let mut change = None;
        let modal = egui::Modal::new(Id::unique("playlist-editor"))
            .frame(
                Frame::NONE
                    .fill(theme::SURFACE)
                    .stroke(Stroke::new(1., theme::BORDER))
                    .corner_radius(18.)
                    .inner_margin(20),
            )
            .show(ctx, |ui| {
                super::now::modal_progress(ui);
                let bounds = ctx.content_rect();
                ui.set_width((bounds.width() - 72.).clamp(300., 560.));
                ui.visuals_mut().widgets.inactive.corner_radius = egui::CornerRadius::same(10);
                ui.visuals_mut().widgets.hovered.corner_radius = egui::CornerRadius::same(10);
                ui.visuals_mut().widgets.active.corner_radius = egui::CornerRadius::same(10);
                ui.spacing_mut().item_spacing.y = 9.;
                ui.label(
                    RichText::new(if e.pick {
                        "Добавить в плейлист"
                    } else if e.existing.is_some() {
                        "Изменить плейлист"
                    } else {
                        "Новый плейлист"
                    })
                    .font(theme::bold(21.))
                    .color(theme::TEXT),
                );
                if e.busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(if e.confirm_delete {
                            "Удаляем плейлист…"
                        } else {
                            "Сохраняем в SoundCloud…"
                        });
                    });
                    return;
                }
                if let Some(msg) = &e.error {
                    ui.colored_label(theme::DANGER, msg);
                }
                if e.confirm_delete
                    && let Some(p) = &e.existing
                {
                    ui.label(format!(
                        "Удалить «{}» из SoundCloud? Это действие нельзя отменить.",
                        p.title()
                    ));
                    ui.add_space(12.);
                    ui.horizontal(|ui| {
                        if secondary(ui, 110., "Назад").clicked() {
                            e.confirm_delete = false;
                            e.error = None;
                        }
                        if pill_button(
                            ui,
                            132.,
                            34.,
                            None,
                            "Удалить",
                            theme::DANGER,
                            Color32::WHITE,
                            None,
                        )
                        .clicked()
                        {
                            e.busy = true;
                            e.error = None;
                            self.backend.delete_playlist(p.id, p.title.clone());
                        }
                    });
                    return;
                }
                if e.pick {
                    if secondary(ui, 224., "+ Создать новый плейлист").clicked()
                    {
                        e.pick = false;
                        e.error = None;
                    }
                    ScrollArea::vertical().max_height(280.).show(ui, |ui| {
                        let items = self.playlists.items.clone();
                        for pl in items.iter() {
                            let (r, resp) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 48.),
                                Sense::click(),
                            );
                            if !ui.is_rect_visible(r) {
                                continue;
                            }
                            if resp.hovered() {
                                ui.painter().rect_filled(r, 9., theme::SURFACE_2);
                            }
                            self.draw_cover_at(
                                ui,
                                Rect::from_min_size(r.min + Vec2::splat(4.), Vec2::splat(40.)),
                                pl.cover_url(),
                                7,
                            );
                            let g = elided_galley(
                                ui,
                                pl.title(),
                                theme::semibold(14.),
                                theme::TEXT,
                                r.width() - 70.,
                            );
                            ui.painter()
                                .galley(r.min + Vec2::new(54., 14.), g, theme::TEXT);
                            if resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                change = Some(Change::Add {
                                    id: pl.id,
                                    track: e.add.unwrap(),
                                });
                            }
                        }
                        if self.playlists.loading {
                            ui.spinner();
                        } else if self.playlists.error.is_some()
                            && secondary(ui, 120., "Повторить").clicked()
                        {
                            self.playlists.begin();
                            self.backend.my_playlists(false, None);
                        } else if let Some(next) = self.playlists.next.clone()
                            && secondary(ui, 146., "Показать ещё").clicked()
                        {
                            self.playlists.begin();
                            self.backend.my_playlists(true, Some(next));
                        }
                    });
                } else {
                    ui.horizontal(|ui| {
                        if let Some(pl) = &e.existing {
                            let (cover, _) =
                                ui.allocate_exact_size(Vec2::splat(88.), Sense::hover());
                            self.draw_cover_at(ui, cover, pl.cover_url(), 12);
                            ui.add_space(6.);
                        }
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width());
                            Frame::NONE
                                .corner_radius(10.)
                                .fill(theme::BG)
                                .inner_margin(9)
                                .stroke(Stroke::new(1., theme::BORDER))
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut e.title)
                                            .font(theme::semibold(15.))
                                            .frame(Frame::NONE)
                                            .hint_text("Название плейлиста")
                                            .char_limit(100)
                                            .desired_width(f32::INFINITY),
                                    );
                                });
                            ui.horizontal_wrapped(|ui| {
                                if secondary(ui, 158., "Выбрать обложку").clicked()
                                    && let Some(file) = rfd::FileDialog::new()
                                        .add_filter("JPEG, PNG", &["jpg", "jpeg", "png"])
                                        .pick_file()
                                {
                                    e.cover = Some(file);
                                }
                                ui.checkbox(&mut e.public, "Публичный плейлист");
                            });
                        });
                    });
                    if e.cover.is_some() {
                        ui.horizontal(|ui| {
                            if let Some(path) = &e.cover {
                                let name = path
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into_owned();
                                if secondary(ui, 86., "Сбросить")
                                    .on_hover_text("Отменить выбор")
                                    .clicked()
                                {
                                    e.cover = None;
                                } else {
                                    ui.add(egui::Label::new(name).truncate());
                                }
                            }
                        });
                        ui.small("Изображение будет обрезано до квадрата по центру.");
                    }
                    if let Some(pl) = &e.existing {
                        let max_height =
                            bounds.height() - if e.cover.is_some() { 385. } else { 312. };
                        self.editor_tracks(ui, pl, &mut e.order, max_height);
                    }
                }
                ui.add_space(4.);
                ui.separator();
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !e.pick
                            && ui
                                .add_enabled_ui(!e.title.trim().is_empty(), |ui| {
                                    pill_button(
                                        ui,
                                        126.,
                                        34.,
                                        None,
                                        if e.existing.is_some() {
                                            "Сохранить"
                                        } else {
                                            "Создать"
                                        },
                                        theme::ACCENT,
                                        Color32::WHITE,
                                        None,
                                    )
                                })
                                .inner
                                .clicked()
                        {
                            change = Some(if let Some(p) = &e.existing {
                                Change::Edit {
                                    id: p.id,
                                    title: e.title.clone(),
                                    public: e.public,
                                    original: p.tracks.iter().map(|t| t.id).collect(),
                                    tracks: e.order.iter().map(|&i| p.tracks[i].id).collect(),
                                }
                            } else {
                                Change::New {
                                    title: e.title.clone(),
                                    public: e.public,
                                    track: e.add,
                                }
                            });
                        }
                        if secondary(ui, 100., "Отмена").clicked() {
                            cancel = true;
                        }
                        if e.existing.is_some()
                            && pill_button(
                                ui,
                                96.,
                                34.,
                                None,
                                "Удалить",
                                theme::SURFACE_2,
                                theme::DANGER,
                                Some(theme::BORDER),
                            )
                            .clicked()
                        {
                            e.confirm_delete = true;
                            e.error = None;
                        }
                    })
                });
            });
        if let Some(op) = change {
            e.busy = true;
            e.error = None;
            self.backend.save_playlist(op, e.cover.clone());
        }
        if e.busy || (!cancel && !modal.should_close()) {
            self.editor = Some(e);
        }
    }
}
