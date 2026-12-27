use super::*;
impl App {
    pub(super) fn draw_playlists(&mut self, ui: &mut Ui) {
        if self.session.is_none() {
            self.login_prompt(ui);
            return;
        }
        ui.horizontal(|ui| {
            ui.vertical(|ui| self.page_title(ui, "Плейлисты", "Ваши плейлисты SoundCloud"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if pill_button(
                    ui,
                    175.,
                    34.,
                    None,
                    "Создать плейлист",
                    theme::ACCENT,
                    Color32::WHITE,
                    None,
                )
                .clicked()
                {
                    self.edit_playlist(None);
                }
            });
        });
        if self.playlists.loading && self.playlists.items.is_empty() {
            self.skeleton_cards(ui, 6);
            return;
        }
        if let Some(e) = self.playlists.error.clone() {
            if self.playlists.items.is_empty() {
                if self.error_state(ui, &e, Some("Повторить")) {
                    self.playlists.begin();
                    self.backend.my_playlists(false, None);
                }
                return;
            }
        }
        let playlists = self.playlists.items.clone();
        if playlists.is_empty() {
            self.empty_state(
                ui,
                icons::PLAYLIST,
                "Плейлистов нет",
                "Создайте плейлист или добавьте трек через меню «Другое».",
            );
        } else {
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width((ui.available_width() - 12.0).max(200.0));
                    self.draw_playlist_grid(ui, &playlists, playlists.len());
                    if self.playlists.next.is_some() {
                        ui.add_space(12.0);
                        if ui
                            .add(egui::Button::new("Показать ещё").min_size(Vec2::new(150.0, 36.0)))
                            .clicked()
                        {
                            self.playlists.begin();
                            if let Some(next) = self.playlists.next.clone() {
                                self.backend.my_playlists(true, Some(next));
                            }
                        }
                    }
                });
        }
    }

    pub(super) fn draw_playlist(&mut self, ui: &mut Ui, id: u64) {
        let (loading, error, data) = match &self.playlist_view {
            Some(v) if v.id == id => (v.loading, v.error.clone(), v.data.clone()),
            _ => {
                self.backend.playlist(id);
                self.playlist_view = Some(PlaylistView {
                    id,
                    data: None,
                    loading: true,
                    error: None,
                });
                return;
            }
        };
        if loading && data.is_none() {
            self.skeleton_tracks(ui, 8);
            return;
        }
        if let Some(e) = error {
            if self.error_state(ui, &e, Some("Повторить")) {
                self.playlist_view = Some(PlaylistView {
                    id,
                    data: None,
                    loading: true,
                    error: None,
                });
                self.backend.playlist(id);
            }
            return;
        }
        let Some(p) = data else {
            return;
        };

        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(154.0), Sense::hover());
            self.draw_cover_at(ui, rect, p.cover_url(), 16);
            if ui
                .interact(rect, ui.scope_id().with("album-zoom"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                self.now.zoom = p.cover_url().map(upgrade_art_url);
            }
            ui.add_space(16.0);
            ui.vertical(|ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(theme::display_text(p.title()))
                            .font(theme::bold(26.0))
                            .color(theme::TEXT),
                    )
                    .truncate(),
                );
                ui.label(
                    RichText::new(theme::display_text(
                        p.user.as_ref().map(|u| u.name()).unwrap_or("SoundCloud"),
                    ))
                    .font(theme::semibold(14.0))
                    .color(theme::MUTED),
                );
                let total = p.track_count.unwrap_or(p.tracks.len() as u64);
                let shown = p.tracks.len() as u64;
                let count = if shown == total {
                    format!("{total} треков")
                } else {
                    format!("{shown} из {total} треков")
                };
                ui.label(
                    RichText::new(format!("{} · {}", count, format_duration(p.duration())))
                        .size(12.0)
                        .color(theme::MUTED),
                );
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    if pill_button(
                        ui,
                        120.,
                        38.,
                        Some(icons::PLAY),
                        "Слушать",
                        theme::ACCENT,
                        Color32::WHITE,
                        None,
                    )
                    .clicked()
                    {
                        self.play_collection(p.tracks.clone(), false);
                    }
                    if !p.tracks.is_empty()
                        && pill_button(
                            ui,
                            146.,
                            38.,
                            Some(icons::SHUFFLE),
                            "Перемешать",
                            theme::SURFACE_2,
                            theme::TEXT,
                            None,
                        )
                        .clicked()
                    {
                        self.play_collection(p.tracks.clone(), true);
                    }
                    if self.me.as_ref().is_some_and(|me| {
                        me.id != 0 && p.user.as_ref().is_some_and(|u| u.id == me.id)
                    }) && pill_button(
                        ui,
                        124.,
                        38.,
                        Some(icons::PENCIL),
                        "Изменить",
                        theme::SURFACE_2,
                        theme::TEXT,
                        None,
                    )
                    .clicked()
                    {
                        self.edit_playlist(Some(p.clone()));
                    }
                });
            });
        });
        ui.add_space(12.0);
        if p.tracks.is_empty() {
            self.empty_state(
                ui,
                icons::MUSIC_NOTES,
                "Плейлист пуст",
                "В нём пока нет доступных треков.",
            );
        } else {
            self.draw_track_page(ui, &p.tracks, TrackListKind::None);
        }
    }
}
