mod artist;
mod dialogs;
pub(super) mod editor;
mod home;
pub(super) mod now;
mod player;
mod player_view;
mod playlists;
pub(super) mod profile;
mod queue;
mod search;
pub(in crate::app) mod settings;
mod showcase;
mod subscriptions;
mod surprise;
mod tracks;
pub(super) use surprise::Surprise;
mod waveform;
use super::*;
use crate::icons;

#[derive(Clone, Copy)]
enum TrackListKind {
    Search,
    Likes,
    MyTracks,
    Artist,
    None,
}

impl App {
    fn panel_handle(draft: &mut Option<[f32; 2]>, ui: &mut Ui, rect: Rect, index: usize) {
        let Some(values) = draft.as_mut() else {
            return;
        };
        let ctx = ui.ctx();
        let alpha = ctx.input(|i| (30. + 13. * (i.time * 3.).sin()) as u8);
        let orange = theme::ACCENT;
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            Id::unique(("tint", index)),
        ));
        painter.rect_filled(
            rect,
            0.,
            Color32::from_rgba_unmultiplied(orange.r(), orange.g(), orange.b(), alpha),
        );
        let y = if index == 0 {
            rect.bottom()
        } else {
            rect.top()
        };
        let center = egui::pos2(rect.center().x, y);
        painter.rect_filled(
            Rect::from_center_size(center, Vec2::new(72., 4.)),
            2.,
            orange,
        );
        let handle = ui
            .interact(
                Rect::from_center_size(center, Vec2::new(rect.width(), 16.)),
                Id::unique(("resize-panel", index)),
                Sense::drag(),
            )
            .on_hover_cursor(egui::CursorIcon::ResizeVertical);
        if handle.dragged() {
            let delta = handle.drag_delta().y;
            values[index] = if index == 0 {
                (values[index] + delta).clamp(56., 180.)
            } else {
                (values[index] - delta).clamp(80., 240.)
            };
        }
        ctx.request_repaint_after(Duration::from_millis(32));
    }
    pub(super) fn draw_panel_editor(&mut self, ctx: &egui::Context) {
        let Some([top, bottom]) = self.panel_draft else {
            return;
        };
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut save = false;
        egui::Area::new(Id::unique("panel-editor"))
            .anchor(Align2::CENTER_CENTER, Vec2::new(0., (top - bottom) * 0.5))
            .order(egui::Order::Foreground)
            .movable(false)
            .show(ctx, |ui| {
                theme::card().show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.set_width(310.);
                        ui.label(
                            RichText::new("Потяните за оранжевые границы")
                                .font(theme::semibold(15.)),
                        );
                        ui.label(format!(
                            "Верхняя панель  {top:.0}    ·    Плеер  {bottom:.0}"
                        ));
                        ui.add_space(6.);
                        ui.horizontal(|ui| {
                            if ui.button("По умолчанию").clicked() {
                                self.panel_draft = Some([64., 96.]);
                            }
                            cancel |= ui.button("Отмена").clicked();
                            save = ui
                                .button(RichText::new("Готово").color(theme::ACCENT))
                                .clicked();
                        });
                    });
                });
            });
        if save {
            self.settings.top_height = top;
            self.settings.player_height = bottom;
            self.save_settings();
        }
        if save || cancel {
            self.panel_draft = None;
        }
    }

    // ------------------------------------------------------------------
    // Shell
    // ------------------------------------------------------------------

    fn nav_icon(&mut self, ui: &mut Ui, icon: &str, label: &str, selected: bool) -> Response {
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
        let fill = if selected {
            theme::SURFACE_2
        } else if resp.hovered() {
            theme::SURFACE
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 10.0, fill);
        let color = if selected {
            theme::ACCENT_SOFT
        } else if resp.hovered() {
            theme::TEXT
        } else {
            theme::MUTED
        };
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            icon,
            FontId::new(18.0, egui::FontFamily::Proportional),
            color,
        );
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(label)
    }

    pub(super) fn draw_like_status_overlay(&mut self, ctx: &egui::Context) {
        let pending = self.pending_likes.values().next().map(|(like, _)| *like);
        let preparing = pending.is_some() && !self.api.has_fast_like();
        let attention = self.like_view.as_ref().is_some_and(|v| v.needs_attention());
        let top = self
            .panel_draft
            .map_or(self.settings.top_height, |v| v[0])
            .max(52.0)
            + 6.0;
        let drm = self.player.preparing_drm(self.backend.download_seq());
        let mut clicked = false;
        egui::Area::new(Id::unique("like-status-overlay"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_TOP, Vec2::new(-18.0, top))
            .show(ctx, |ui| {
                ui.set_width(if preparing { 258.0 } else { 190.0 });
                clicked = like_progress(ui, false, pending, attention, preparing);
                drm_progress(ui, drm);
            });
        if clicked && let Some(view) = self.like_view.as_mut() {
            view.open_verification();
        }
    }

    pub(super) fn draw_window_chrome(&self, ctx: &egui::Context) {
        let rect = ctx.content_rect();
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if !maximized {
            egui::Area::new(Id::unique("window-resize-handles"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_clip_rect(rect);
                    let edge = 4.0;
                    let corner = 10.0;
                    let inner_w = (rect.width() - 2.0 * corner).max(0.0);
                    let inner_h = (rect.height() - 2.0 * corner).max(0.0);
                    let handles = [
                        (
                            Rect::from_min_size(
                                egui::pos2(rect.left() + corner, rect.top()),
                                Vec2::new(inner_w, edge),
                            ),
                            egui::ResizeDirection::North,
                            egui::CursorIcon::ResizeVertical,
                        ),
                        (
                            Rect::from_min_size(
                                egui::pos2(rect.left() + corner, rect.bottom() - edge),
                                Vec2::new(inner_w, edge),
                            ),
                            egui::ResizeDirection::South,
                            egui::CursorIcon::ResizeVertical,
                        ),
                        (
                            Rect::from_min_size(
                                egui::pos2(rect.left(), rect.top() + corner),
                                Vec2::new(edge, inner_h),
                            ),
                            egui::ResizeDirection::West,
                            egui::CursorIcon::ResizeHorizontal,
                        ),
                        (
                            Rect::from_min_size(
                                egui::pos2(rect.right() - edge, rect.top() + corner),
                                Vec2::new(edge, inner_h),
                            ),
                            egui::ResizeDirection::East,
                            egui::CursorIcon::ResizeHorizontal,
                        ),
                        (
                            Rect::from_min_size(rect.left_top(), Vec2::splat(corner)),
                            egui::ResizeDirection::NorthWest,
                            egui::CursorIcon::ResizeNwSe,
                        ),
                        (
                            Rect::from_min_size(
                                egui::pos2(rect.right() - corner, rect.top()),
                                Vec2::splat(corner),
                            ),
                            egui::ResizeDirection::NorthEast,
                            egui::CursorIcon::ResizeNeSw,
                        ),
                        (
                            Rect::from_min_size(
                                egui::pos2(rect.left(), rect.bottom() - corner),
                                Vec2::splat(corner),
                            ),
                            egui::ResizeDirection::SouthWest,
                            egui::CursorIcon::ResizeNeSw,
                        ),
                        (
                            Rect::from_min_size(
                                egui::pos2(rect.right() - corner, rect.bottom() - corner),
                                Vec2::splat(corner),
                            ),
                            egui::ResizeDirection::SouthEast,
                            egui::CursorIcon::ResizeNwSe,
                        ),
                    ];
                    for (i, (r, dir, cursor)) in handles.into_iter().enumerate() {
                        if r.width() <= 0.0 || r.height() <= 0.0 {
                            continue;
                        }
                        let resp = ui.interact(r, Id::unique(("window-resize", i)), Sense::drag());
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(cursor);
                            if ui.input(|i| i.pointer.primary_pressed()) {
                                ui.ctx()
                                    .send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
                            }
                        }
                    }
                });
        }
    }

    pub(super) fn draw_top(&mut self, ui: &mut Ui) {
        let base = self
            .panel_draft
            .map_or(self.settings.top_height, |v| v[0])
            .max(52.0);
        let ctx = ui.ctx().clone();
        let font = FontId::proportional(13.0);
        let left_w = 260.0;
        let profile_hover_id = Id::unique("account-profile-hover");
        let profile_hovered =
            ctx.data(|d| d.get_temp::<bool>(profile_hover_id).unwrap_or_default());
        let profile_t = if self.session.is_some() {
            profile::ease(ctx.animate_bool_with_time(
                profile_hover_id.with("anim"),
                profile_hovered,
                0.32,
            ))
        } else {
            0.0
        };
        let profile_w = if self.session.is_some() {
            30.0 + profile::PROFILE_EXPAND * profile_t
        } else {
            76.0
        };
        let right_w = 152.0 + profile_w;
        let window_w = ui.available_width();
        let bar_width = (window_w - 20.0).max(300.0);
        let max_field = (bar_width - left_w - right_w - 20.0).clamp(140.0, 620.0);
        let text_w = ui
            .painter()
            .layout_no_wrap(self.search.query.clone(), font.clone(), theme::TEXT)
            .size()
            .x;
        let field_w = ctx
            .animate_value_with_time(
                Id::unique("search-width"),
                search_field_width(max_field, text_w),
                0.18,
            )
            .min(max_field);
        let wrap =
            self.panel_draft.is_none() && text_w > max_field - 80.0 && field_w >= max_field - 1.0;
        let text_height = if wrap {
            ui.painter()
                .layout(
                    self.search.query.clone(),
                    font.clone(),
                    theme::TEXT,
                    field_w - 80.0,
                )
                .size()
                .y
        } else {
            0.0
        };
        let line_h = ui.fonts_mut(|f| f.row_height(&font));
        let extra = ctx.animate_value_with_time(
            Id::unique("search-height"),
            (text_height - line_h).clamp(0.0, line_h * 4.0),
            0.12,
        );
        let panel = egui::Panel::top("topbar")
            .resizable(false)
            .exact_size(base + extra)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(theme::BG).inner_margin(Margin {
                left: 12,
                right: 8,
                top: 8,
                bottom: 8,
            }))
            .show(ui, |panel_ui| {
                if self.panel_draft.is_some() {
                    panel_ui.disable();
                }
                let bar = panel_ui.max_rect();
                let drag = panel_ui.interact(
                    bar,
                    Id::unique("window-titlebar-drag"),
                    Sense::click_and_drag(),
                );
                if drag.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                if drag.double_clicked_by(egui::PointerButton::Primary) {
                    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                }
                let mut ui = panel_ui.new_child(egui::UiBuilder::new().max_rect(bar));
                let bars_h = (base - 16.0).max(34.0);
                let field_h = (bars_h - 6.0).clamp(26.0, 36.0) + extra;
                let left_rect = Rect::from_min_size(bar.min, Vec2::new(left_w, bars_h));
                let right_rect = Rect::from_min_size(
                    egui::pos2(bar.right() - right_w, bar.top()),
                    Vec2::new(right_w, bars_h),
                );
                let zone_left = left_rect.right() + 10.0;
                let zone_right = right_rect.left() - 10.0;
                let max_field = (zone_right - zone_left).clamp(140.0, 620.0);
                let field_w = field_w.min(max_field);
                let min_x = zone_left + field_w * 0.5;
                let max_x = zone_right - field_w * 0.5;
                let center_x = if min_x <= max_x {
                    bar.center().x.clamp(min_x, max_x)
                } else {
                    bar.center().x
                };
                let search_rect = Rect::from_center_size(
                    egui::pos2(center_x, bar.top() + bars_h * 0.5 + extra * 0.5),
                    Vec2::new(field_w, field_h),
                );

                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(left_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let (logo, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                        ui.painter().rect_filled(logo, 10.0, theme::ACCENT);
                        ui.painter().text(
                            logo.center(),
                            Align2::CENTER_CENTER,
                            icons::WAVE_SINE,
                            FontId::new(18.0, egui::FontFamily::Proportional),
                            Color32::WHITE,
                        );
                        if !self.nav.is_empty() {
                            if self
                                .nav_icon(ui, icons::ARROW_LEFT, "Назад", false)
                                .clicked()
                            {
                                self.back();
                            }
                        } else {
                            ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                        }
                        if self
                            .nav_icon(
                                ui,
                                icons::HOUSE,
                                "Главная",
                                matches!(self.route, Route::Home | Route::HomeSection(_)),
                            )
                            .clicked()
                        {
                            self.navigate(Route::Home);
                        }
                        if self
                            .nav_icon(
                                ui,
                                icons::MAGNIFYING_GLASS,
                                "Поиск",
                                matches!(self.route, Route::Search),
                            )
                            .clicked()
                        {
                            self.navigate(Route::Search);
                        }
                        if self
                            .nav_icon(
                                ui,
                                icons::HEART,
                                "Лайки",
                                matches!(self.route, Route::Likes),
                            )
                            .clicked()
                        {
                            self.navigate(Route::Likes);
                        }
                        if self
                            .nav_icon(
                                ui,
                                icons::PLAYLIST,
                                "Плейлисты",
                                matches!(self.route, Route::Playlists),
                            )
                            .clicked()
                        {
                            self.navigate(Route::Playlists);
                        }
                        if self
                            .nav_icon(
                                ui,
                                icons::MUSIC_NOTES,
                                "Мои треки",
                                matches!(self.route, Route::MyTracks),
                            )
                            .clicked()
                        {
                            self.navigate(Route::MyTracks);
                        }
                    },
                );

                let mut query = self.search.query.clone();
                let mut submitted = false;
                let search_area = ui
                    .interact(search_rect, Id::unique("search-input-area"), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::Text);
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(search_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        Frame::NONE
                            .fill(theme::SURFACE)
                            .stroke(Stroke::new(1.0, theme::BORDER))
                            .corner_radius((field_h - extra) * 0.5)
                            .inner_margin(Margin::symmetric(16, 0))
                            .show(ui, |ui| {
                                let icon_center = egui::pos2(
                                    ui.max_rect().left() + 7.5,
                                    ui.max_rect().center().y,
                                );
                                let icon_rect = Rect::from_center_size(
                                    icon_center,
                                    Vec2::new(30.0, (field_h - extra).max(24.0)),
                                );
                                let icon_resp = ui.interact(
                                    icon_rect,
                                    Id::unique("search-submit"),
                                    Sense::click(),
                                );
                                ui.painter().text(
                                    icon_center,
                                    Align2::CENTER_CENTER,
                                    icons::MAGNIFYING_GLASS,
                                    FontId::proportional(15.0),
                                    if icon_resp.hovered() {
                                        theme::TEXT
                                    } else {
                                        theme::MUTED
                                    },
                                );
                                let icon_clicked = icon_resp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text("Искать")
                                    .clicked();
                                if icon_clicked {
                                    submitted = true;
                                }
                                let focus_search = icon_clicked || search_area.clicked();
                                ui.allocate_ui_with_layout(
                                    Vec2::new(field_w - 34.0, field_h),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 0.0;
                                        ui.add_space(23.0);
                                        let prev_interact = ui.spacing().interact_size.y;
                                        ui.spacing_mut().interact_size.y = 20.0;
                                        let (resp, enter) = search_editor(
                                            ui,
                                            &mut query,
                                            field_w - 80.0,
                                            (line_h + extra).min(field_h),
                                            wrap,
                                        );
                                        if focus_search {
                                            resp.request_focus();
                                        }
                                        submitted |= enter;
                                        if query.is_empty() && !resp.has_focus() {
                                            ui.painter().text(
                                                resp.rect.center(),
                                                Align2::CENTER_CENTER,
                                                "Поиск",
                                                FontId::proportional(13.0),
                                                theme::MUTED,
                                            );
                                        }
                                        ui.spacing_mut().interact_size.y = prev_interact;
                                        ui.add_space(23.0);
                                        if resp.changed() {
                                            self.search.query = query.replace(['\r', '\n'], " ");
                                            if self.search.query.trim() != self.search.submitted {
                                                self.backend.cancel_search();
                                                self.search.seq += 1;
                                                self.search.submitted.clear();
                                                self.search.ranked.clear();
                                                self.search.tab = SearchTab::All;
                                                self.search.tracks = Page::default();
                                                self.search.users = Page::default();
                                                self.search.playlists = Page::default();
                                            }
                                            self.search.last_edit = Some(Instant::now());
                                            self.enter_search();
                                        }
                                    },
                                );
                            });
                    },
                );
                if !submitted
                    && matches!(self.route, Route::Search)
                    && !self.search.query.trim().is_empty()
                    && !self.settings_open
                    && !self.login.open
                    && !self.net_check_open
                    && self.panel_draft.is_none()
                    && !ctx.text_edit_focused()
                    && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
                {
                    submitted = true;
                }
                if submitted {
                    self.trigger_search();
                }

                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(right_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if self.session.is_some() {
                            self.account_avatar(ui, profile_t);
                        } else if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Войти")
                                        .font(theme::semibold(13.0))
                                        .color(Color32::WHITE),
                                )
                                .fill(theme::ACCENT)
                                .corner_radius(999.0)
                                .min_size(Vec2::new(76.0, 32.0)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.login.open = true;
                        }
                        if self.nav_icon(ui, icons::GEAR, "Настройки", false).clicked() {
                            self.settings_open = true;
                            self.backend.cache_size(false);
                        }
                        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                        if window_control(ui, WindowControl::Minimize)
                            .on_hover_text("Свернуть")
                            .clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                        if window_control(
                            ui,
                            if maximized {
                                WindowControl::Restore
                            } else {
                                WindowControl::Maximize
                            },
                        )
                        .on_hover_text(if maximized {
                            "Восстановить"
                        } else {
                            "Развернуть"
                        })
                        .clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                        }
                        if window_control(ui, WindowControl::Close)
                            .on_hover_text("Закрыть")
                            .clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    },
                );
                panel_ui.take_available_space();
            });
        Self::panel_handle(&mut self.panel_draft, ui, panel.response.rect, 0);
    }

    pub(super) fn draw_content(&mut self, ui: &mut Ui) {
        let panel_edge = ui
            .available_rect_before_wrap()
            .bottom()
            .min(ui.clip_rect().bottom());
        egui::CentralPanel::default()
            .frame(
                Frame::NONE
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(28, 16)),
            )
            .show(ui, |ui| {
                if self.panel_draft.is_some() {
                    ui.disable();
                }
                self.surprise.background(ui);
                let reveal = self.now_reveal(ui);
                // Keep the original route underneath during both directions of the slide.
                if reveal < 1. {
                    let mut page = ui.new_child(
                        egui::UiBuilder::new().max_rect(ui.max_rect().intersect(ui.clip_rect())),
                    );
                    if reveal > 0. || self.now.open {
                        let opacity = page.opacity();
                        page.disable();
                        page.set_opacity(opacity);
                    }
                    let ui = &mut page;
                    showcase::fade(ui, self.route_changed);
                    match self.route.clone() {
                        Route::Home => self.draw_home(ui),
                        Route::HomeSection(section) => self.draw_home_section(ui, section),
                        Route::Search => self.draw_search(ui),
                        Route::Likes => self.draw_likes(ui),
                        Route::Playlists => self.draw_playlists(ui),
                        Route::Playlist(id) => self.draw_playlist(ui, id),
                        Route::User(user) => self.draw_user(ui, user),
                        Route::ArtistTracks(user, popular) => {
                            self.draw_artist_list(ui, user, popular)
                        }
                        Route::MyTracks => self.draw_my_tracks(ui),
                        Route::Track(id) => self.draw_track_detail(ui, id),
                    }
                }
                if reveal > 0. {
                    self.now_panel(ui, reveal, panel_edge);
                }
            });
    }

    fn page_title(&self, ui: &mut Ui, title: &str, subtitle: &str) {
        ui.label(
            RichText::new(title)
                .font(theme::bold(26.0))
                .color(theme::TEXT),
        );
        if !subtitle.is_empty() {
            ui.add_space(2.0);
            ui.label(RichText::new(subtitle).size(12.5).color(theme::MUTED));
        }
        ui.add_space(14.0);
    }

    fn draw_cover_at(&mut self, ui: &mut Ui, rect: Rect, url: Option<&str>, radius: u8) {
        if !ui.is_rect_visible(rect) {
            return;
        }
        if let Some(url) = url {
            if let Some(tex) = self.images.get(ui.ctx(), url, &self.backend) {
                egui::Image::new(egui::load::SizedTexture::new(tex.id(), rect.size()))
                    .corner_radius(radius)
                    .paint_at(ui, rect);
                return;
            }
        }
        let color = placeholder_color(url.unwrap_or(""));
        ui.painter().rect_filled(rect, radius, color);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            icons::MUSIC_NOTES,
            FontId::new(
                (rect.width() * 0.3).clamp(12.0, 48.0),
                egui::FontFamily::Proportional,
            ),
            Color32::from_white_alpha(120),
        );
    }

    fn section_header(&mut self, ui: &mut Ui, title: &str, action: Option<&str>) -> bool {
        let mut clicked = false;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(title)
                    .font(theme::semibold(18.0))
                    .color(theme::TEXT),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(a) = action {
                    if ui
                        .add(
                            egui::Button::new(RichText::new(a).size(11.5).color(theme::MUTED))
                                .frame(false),
                        )
                        .clicked()
                    {
                        clicked = true;
                    }
                }
            });
        });
        ui.add_space(6.0);
        clicked
    }

    fn skeleton_tracks(&mut self, ui: &mut Ui, rows: usize) {
        let t = ui.ctx().input(|i| i.time) as f32;
        let a = 0.045 + 0.025 * ((t * 2.2).sin() * 0.5 + 0.5);
        let color = Color32::from_white_alpha((a * 255.0) as u8);
        for _ in 0..rows {
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 58.0), Sense::hover());
            ui.painter()
                .rect_filled(rect.shrink2(Vec2::new(0.0, 2.0)), 10.0, theme::SURFACE);
            let cover =
                Rect::from_min_size(rect.left_top() + Vec2::new(8.0, 7.0), Vec2::splat(44.0));
            ui.painter().rect_filled(cover, 8.0, color);
            ui.painter().rect_filled(
                Rect::from_min_size(
                    egui::pos2(cover.right() + 13.0, rect.top() + 15.0),
                    Vec2::new(190.0, 9.0),
                ),
                4.0,
                color,
            );
            ui.painter().rect_filled(
                Rect::from_min_size(
                    egui::pos2(cover.right() + 13.0, rect.top() + 33.0),
                    Vec2::new(120.0, 7.0),
                ),
                3.0,
                color,
            );
        }
    }

    fn skeleton_cards(&mut self, ui: &mut Ui, n: usize) {
        let t = ui.ctx().input(|i| i.time) as f32;
        let a = 0.045 + 0.025 * ((t * 2.2).sin() * 0.5 + 0.5);
        let color = Color32::from_white_alpha((a * 255.0) as u8);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(14.0, 14.0);
            let w = ((ui.available_width() - 28.0) / 3.0).clamp(150.0, 270.0);
            for _ in 0..n {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(w, w + 52.0), Sense::hover());
                ui.painter().rect_filled(
                    Rect::from_min_size(rect.min, Vec2::splat(w)),
                    12.0,
                    color,
                );
                ui.painter().rect_filled(
                    Rect::from_min_size(
                        egui::pos2(rect.left(), rect.top() + w + 12.0),
                        Vec2::new(w * 0.7, 9.0),
                    ),
                    4.0,
                    color,
                );
            }
        });
    }

    fn empty_state(&mut self, ui: &mut Ui, icon: &str, title: &str, text: &str) {
        ui.vertical_centered(|ui| {
            ui.add_space(38.0);
            ui.label(RichText::new(icon).size(30.0).color(theme::DIM));
            ui.add_space(8.0);
            ui.label(
                RichText::new(title)
                    .font(theme::semibold(17.0))
                    .color(theme::TEXT),
            );
            ui.add_space(2.0);
            ui.label(RichText::new(text).size(12.0).color(theme::MUTED));
            ui.add_space(16.0);
        });
    }

    fn error_state(&mut self, ui: &mut Ui, text: &str, retry: Option<&str>) -> bool {
        let mut retry_clicked = false;
        ui.vertical_centered(|ui| {
            ui.add_space(38.0);
            ui.label(
                RichText::new(icons::WARNING_CIRCLE)
                    .size(32.0)
                    .color(theme::DANGER),
            );
            ui.add_space(8.0);
            ui.label(RichText::new(text).size(12.5).color(theme::MUTED));
            ui.add_space(12.0);
            if let Some(label) = retry {
                if ui
                    .add(egui::Button::new(label).min_size(Vec2::new(120.0, 34.0)))
                    .clicked()
                {
                    retry_clicked = true;
                }
            }
        });
        retry_clicked
    }

    fn login_prompt(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(42.0);
            ui.label(
                RichText::new(icons::SIGN_IN)
                    .size(38.0)
                    .color(theme::ACCENT),
            );
            ui.add_space(10.0);
            ui.label(
                RichText::new("Нужен вход в SoundCloud")
                    .font(theme::semibold(18.0))
                    .color(theme::TEXT),
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new("Войдите, чтобы видеть лайки, плейлисты и свои треки.")
                    .size(12.0)
                    .color(theme::MUTED),
            );
            ui.add_space(16.0);
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(format!("{}  Войти", icons::SIGN_IN))
                            .font(theme::semibold(13.0))
                            .color(Color32::WHITE),
                    )
                    .fill(theme::ACCENT)
                    .corner_radius(999.0)
                    .min_size(Vec2::new(140.0, 38.0)),
                )
                .clicked()
            {
                self.login.open = true;
            }
        });
    }
}

const PLAYER_VOLUME_BASE_W: f32 = 110.0;
const PLAYER_VOLUME_EXTRA_W: f32 = 80.0;

const SETTINGS_VOLUME_EXTRA_W: f32 = 85.0;
const VOLUME_RAIL_PAD: f32 = 8.0;
const VOLUME_LOW_UNITS: f32 = 5.0;

fn trim_volume_text(text: String) -> String {
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub(super) fn format_volume_units(units: f32) -> String {
    let units = units.clamp(crate::audio::VOLUME_MIN * 100.0, 100.0);
    if units < 0.1 {
        let rounded = (units * 100.0).round() / 100.0;
        trim_volume_text(format!("{rounded:.2}"))
    } else if units < VOLUME_LOW_UNITS {
        let rounded = (units * 10.0).round() / 10.0;
        trim_volume_text(format!("{rounded:.1}"))
    } else {
        format!("{:.0}", units.round())
    }
}

pub(super) fn volume_from_x(x: f32, junction: f32, right: f32, extra_width: f32) -> f32 {
    let low = crate::audio::VOLUME_MIN;
    let high = crate::audio::VOLUME_MAX;
    let threshold = VOLUME_LOW_UNITS / 100.0;
    let v = if x >= junction {
        let f = ((x - junction) / (right - junction).max(1.0)).clamp(0.0, 1.0);
        threshold + f * (high - threshold)
    } else {
        let f = ((junction - x) / extra_width.max(1.0)).clamp(0.0, 1.0);
        threshold - f * (threshold - low)
    };
    ((v.clamp(low, high)) * 10000.0).round() / 10000.0
}

/// Custom volume slider. The right/base part covers 5..100 units linearly.
/// At or below 5 units the rail expands to the left into a precision zone for
/// 0..0.05 (0..5 units), letting quiet levels be tuned smoothly; the far-left
/// position is 0 = full mute.
fn volume_slider(
    ui: &mut Ui,
    id: egui::Id,
    volume: &mut f32,
    base_width: f32,
    extra_width: f32,
) -> bool {
    let v = volume.clamp(crate::audio::VOLUME_MIN, crate::audio::VOLUME_MAX);
    let units = v * 100.0;
    let expanded = units <= VOLUME_LOW_UNITS;
    let t = ui
        .ctx()
        .animate_bool_with_time(id.with("low-grow"), expanded, 0.14);

    let base_usable = base_width - 2.0 * VOLUME_RAIL_PAD;
    let width = base_usable + extra_width * t + 2.0 * VOLUME_RAIL_PAD;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 30.0), Sense::click_and_drag());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);

    let cy = rect.center().y;
    let right = rect.right() - VOLUME_RAIL_PAD;
    let junction = right - base_usable;
    let low_left = junction - extra_width * t;

    let handle_x = if units >= VOLUME_LOW_UNITS {
        let frac = ((v - 0.05) / 0.95).clamp(0.0, 1.0);
        junction + frac * base_usable
    } else {
        let frac = ((0.05 - v) / (0.05 - crate::audio::VOLUME_MIN)).clamp(0.0, 1.0);
        low_left + (1.0 - frac) * extra_width * t
    };

    let painter = ui.painter();
    let rail_h = 6.0;
    let rail = Rect::from_min_max(
        egui::pos2(low_left, cy - rail_h * 0.5),
        egui::pos2(right, cy + rail_h * 0.5),
    );
    painter.rect_filled(rail, rail_h * 0.5, theme::SURFACE_3);

    if t > 0.01 {
        let low_zone = Rect::from_min_max(
            egui::pos2(low_left, cy - rail_h * 0.5),
            egui::pos2(junction, cy + rail_h * 0.5),
        );
        painter.rect_filled(low_zone, rail_h * 0.5, theme::SURFACE_2);
        painter.line_segment(
            [
                egui::pos2(junction, cy - 6.0),
                egui::pos2(junction, cy + 6.0),
            ],
            egui::Stroke::new(1.0, theme::BORDER),
        );
    }

    let fill_range = if units >= VOLUME_LOW_UNITS {
        Some((junction, handle_x))
    } else if t > 0.01 && handle_x > low_left + 0.5 {
        Some((low_left, handle_x))
    } else {
        None
    };
    if let Some((from, to)) = fill_range {
        if to > from + 0.5 {
            let fill = Rect::from_min_max(
                egui::pos2(from, cy - rail_h * 0.5),
                egui::pos2(to, cy + rail_h * 0.5),
            );
            painter.rect_filled(fill, rail_h * 0.5, theme::ACCENT);
        }
    }

    let active = resp.hovered() || resp.dragged();
    let radius = if active { 8.0 } else { 6.5 };
    let center = egui::pos2(handle_x, cy);
    painter.circle_filled(center, radius, Color32::WHITE);
    painter.circle_stroke(
        center,
        radius,
        egui::Stroke::new(1.5, if active { theme::ACCENT } else { theme::BORDER }),
    );

    let mut changed = false;
    if resp.clicked() || resp.dragged() {
        if let Some(p) = resp.interact_pointer_pos() {
            let next = volume_from_x(p.x, junction, right, extra_width);
            if (next - *volume).abs() > 1e-6 {
                *volume = next;
                changed = true;
            }
        }
    }

    let _ = resp.on_hover_text(format!(
        "Громкость: {} / 100",
        format_volume_units(
            volume.clamp(crate::audio::VOLUME_MIN, crate::audio::VOLUME_MAX) * 100.0
        )
    ));
    changed
}

fn row_action(
    ui: &mut Ui,
    id: Id,
    center: egui::Pos2,
    icon: &str,
    active: bool,
    row_hover: bool,
) -> Response {
    let rect = Rect::from_center_size(center, Vec2::splat(28.));
    let resp = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if active || row_hover || resp.hovered() {
        let color = if resp.hovered() || active && icon == icons::HEART {
            theme::ACCENT
        } else if active {
            theme::DANGER
        } else {
            theme::MUTED
        };
        if resp.hovered() {
            ui.painter().rect_filled(rect, 8., theme::SURFACE_2);
        }
        if icon == icons::DOTS_THREE {
            for dx in [-5., 0., 5.] {
                ui.painter()
                    .circle_filled(center + Vec2::new(dx, 0.), 1.55, color);
            }
        } else {
            let filled = icon == icons::HEART && active;
            ui.painter().text(
                center,
                Align2::CENTER_CENTER,
                if filled { "♥" } else { icon },
                FontId::proportional(if filled { 18. } else { 15. }),
                color,
            );
        }
    }
    resp
}

fn icon_button(ui: &mut Ui, icon: &str, size: f32, color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size + 14.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 9.0, theme::SURFACE_2);
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        if icon == icons::HEART && color == theme::ACCENT {
            "♥"
        } else {
            icon
        },
        FontId::new(size, egui::FontFamily::Proportional),
        if resp.hovered() {
            if [icons::HEART, icons::THUMBS_DOWN, icons::BROADCAST].contains(&icon) {
                theme::ACCENT
            } else {
                theme::TEXT
            }
        } else {
            color
        },
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn home_uses_wide_layout(avail_w: f32, avail_h: f32) -> bool {
    avail_w >= 1040.0 && avail_w >= avail_h * 1.2
}

fn home_card_header(ui: &mut Ui, title: &str, action: &str) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
    let hovered = resp.hovered();
    let clicked = resp.clicked();
    let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let action_color = if hovered {
        theme::ACCENT_SOFT
    } else {
        theme::MUTED
    };
    let action_galley = elided_galley(ui, action, FontId::proportional(11.5), action_color, 64.0);
    let action_w = action_galley.size().x;
    ui.painter().galley(
        egui::pos2(
            rect.right() - action_w,
            rect.center().y - action_galley.size().y * 0.5,
        ),
        action_galley,
        action_color,
    );
    let title_color = if hovered {
        theme::ACCENT_SOFT
    } else {
        theme::TEXT
    };
    let title_galley = elided_galley(
        ui,
        title,
        theme::semibold(16.0),
        title_color,
        (rect.width() - action_w - 12.0).max(20.0),
    );
    ui.painter().galley(
        egui::pos2(rect.left(), rect.center().y - title_galley.size().y * 0.5),
        title_galley,
        title_color,
    );
    clicked
}

fn home_card_padding(ui: &mut Ui, id_salt: &str, rect: Rect, open_clicked: &mut bool) -> bool {
    let inner = rect.shrink2(Vec2::new(14.0, 12.0));
    let strips = [
        (
            "pad-top",
            Rect::from_min_max(rect.min, egui::pos2(rect.right(), inner.top())),
        ),
        (
            "pad-bottom",
            Rect::from_min_max(egui::pos2(rect.left(), inner.bottom()), rect.max),
        ),
        (
            "pad-left",
            Rect::from_min_max(
                egui::pos2(rect.left(), inner.top()),
                egui::pos2(inner.left(), inner.bottom()),
            ),
        ),
        (
            "pad-right",
            Rect::from_min_max(
                egui::pos2(inner.right(), inner.top()),
                egui::pos2(rect.right(), inner.bottom()),
            ),
        ),
    ];
    let mut hovered = false;
    for (suffix, strip) in strips {
        if strip.width() <= 0.5 || strip.height() <= 0.5 {
            continue;
        }
        let resp = ui
            .interact(
                strip,
                ui.scope_id().with(("home-card-open", id_salt, suffix)),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        hovered |= resp.hovered();
        if resp.clicked() {
            *open_clicked = true;
        }
    }
    hovered
}

fn elided_galley(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(theme::display_text(text), font, color);
    job.wrap = egui::text::TextWrapping {
        max_width: max_width.max(0.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    ui.fonts_mut(|f| f.layout_job(job))
}

fn tab_button(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(104.0, 34.0), Sense::click());
    let t = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("tab"), selected, 0.22);
    let base = if resp.hovered() {
        theme::SURFACE
    } else {
        Color32::TRANSPARENT
    };
    ui.painter()
        .rect_filled(rect, 999., base.lerp_to_gamma(theme::SURFACE_2, t));
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        theme::semibold(12.5),
        theme::MUTED.lerp_to_gamma(theme::TEXT, t),
    );
    resp
}

fn placeholder_color(seed: &str) -> Color32 {
    const PALETTE: [Color32; 8] = [
        Color32::from_rgb(55, 30, 25),
        Color32::from_rgb(25, 42, 48),
        Color32::from_rgb(40, 32, 52),
        Color32::from_rgb(30, 45, 35),
        Color32::from_rgb(48, 40, 24),
        Color32::from_rgb(35, 35, 52),
        Color32::from_rgb(52, 26, 40),
        Color32::from_rgb(28, 40, 44),
    ];
    let mut h: u64 = 1469598103934665603;
    for b in seed.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    PALETTE[(h as usize) % PALETTE.len()]
}

#[cfg(test)]
mod home_layout_tests {
    use super::home_uses_wide_layout;

    #[test]
    fn home_layout_adapts_to_narrow_and_vertical_windows() {
        assert!(home_uses_wide_layout(1124.0, 568.0));
        assert!(!home_uses_wide_layout(864.0, 808.0));
        assert!(!home_uses_wide_layout(1124.0, 1000.0));
    }
}

#[cfg(test)]
mod volume_tests {
    use super::{format_volume_units, volume_from_x};

    #[test]
    fn volume_units_are_capped_at_100() {
        assert_eq!(format_volume_units(100.0), "100");
        assert_eq!(format_volume_units(150.0), "100");
        assert_eq!(format_volume_units(5.0), "5");
        assert_eq!(format_volume_units(4.75), "4.8");
        assert_eq!(format_volume_units(0.5), "0.5");
        assert_eq!(format_volume_units(0.05), "0.05");
        assert_eq!(format_volume_units(0.01), "0.01");
        assert_eq!(format_volume_units(0.0), "0");
    }

    #[test]
    fn volume_mapping_covers_low_precision_zone_and_full_range() {
        let (junction, right, extra) = (200.0_f32, 400.0_f32, 100.0_f32);
        assert_eq!(volume_from_x(200.0, junction, right, extra), 0.05);
        assert_eq!(volume_from_x(400.0, junction, right, extra), 1.0);
        assert_eq!(volume_from_x(100.0, junction, right, extra), 0.0);
        assert_eq!(volume_from_x(300.0, junction, right, extra), 0.525);
        assert!((volume_from_x(150.0, junction, right, extra) - 0.025).abs() < 1e-6);
        assert!((volume_from_x(110.0, junction, right, extra) - 0.005).abs() < 1e-6);
        // Out-of-range pointers clamp to the supported limits (far left = mute).
        assert_eq!(volume_from_x(50.0, junction, right, extra), 0.0);
        assert_eq!(volume_from_x(500.0, junction, right, extra), 1.0);
    }
}

fn pill_button(
    ui: &mut Ui,
    width: f32,
    height: f32,
    icon: Option<&str>,
    text: &str,
    fill: Color32,
    color: Color32,
    border: Option<Color32>,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let p = ui.painter().clone();
    let radius = height * 0.5;
    p.rect_filled(rect, radius, fill);
    if resp.hovered() {
        p.rect_filled(rect, radius, Color32::from_white_alpha(12));
    }
    if let Some(border) = border {
        p.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, border),
            egui::StrokeKind::Inside,
        );
    }
    let font = theme::semibold(13.0);
    let text_galley = ui.fonts_mut(|f| f.layout_no_wrap(theme::display_text(text), font, color));
    let icon_galley = icon.map(|ic| {
        ui.fonts_mut(|f| f.layout_no_wrap(ic.to_owned(), FontId::proportional(15.0), color))
    });
    let icon_w = icon_galley.as_ref().map(|g| g.size().x).unwrap_or(0.0);
    let gap = if icon.is_some() { 7.0 } else { 0.0 };
    let total_w = icon_w + gap + text_galley.size().x;
    let start_x = rect.center().x - total_w * 0.5;
    if let Some(g) = icon_galley {
        p.galley(
            egui::pos2(start_x, rect.center().y - g.size().y * 0.5),
            g,
            color,
        );
    }
    p.galley(
        egui::pos2(
            start_x + icon_w + gap,
            rect.center().y - text_galley.size().y * 0.5,
        ),
        text_galley,
        color,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn upgrade_art_url(url: &str) -> String {
    url.strip_suffix("-large.jpg")
        .map(|base| format!("{base}-t500x500.jpg"))
        .unwrap_or_else(|| url.to_owned())
}

fn search_edit_id() -> Id {
    Id::unique("search-input")
}

fn search_editor(
    ui: &mut Ui,
    query: &mut String,
    width: f32,
    height: f32,
    wrap: bool,
) -> (Response, bool) {
    let edit_id = search_edit_id();
    let font = FontId::proportional(13.);
    let mut submitted = false;
    let enter = ui.memory(|m| m.has_focus(edit_id))
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    if enter {
        submitted = true;
    }
    let resp = if wrap {
        let space = Vec2::new(width, height);
        ui.allocate_ui_with_layout(space, Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            egui::ScrollArea::vertical()
                .id_salt("wrapped-search")
                .max_height(space.y)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(query)
                            .id(edit_id)
                            .return_key(None)
                            .desired_rows(1)
                            .font(font.clone())
                            .desired_width(width)
                            .align(Align2::LEFT_TOP)
                            .margin(0)
                            .frame(Frame::NONE)
                            .text_color(theme::TEXT),
                    )
                })
                .inner
        })
        .inner
    } else {
        ui.add(
            egui::TextEdit::singleline(query)
                .id(edit_id)
                .font(font.clone())
                .desired_width(width)
                .align(Align2::CENTER_TOP)
                .margin(0)
                .frame(Frame::NONE)
                .text_color(theme::TEXT),
        )
    };
    (resp, submitted)
}

#[test]
fn wrapped_query_keeps_text_and_submits_on_enter() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let original = "один длинный запрос ".repeat(9);
    let mut query = original.clone();
    for step in 0..3 {
        let mut input = egui::RawInput::default();
        if step == 2 {
            input.events.push(egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            });
        }
        let mut sent = false;
        let _ = ctx.run_ui(input, |ui| {
            let (resp, enter) = search_editor(ui, &mut query, 204., 86., true);
            if step == 0 {
                resp.request_focus();
            }
            assert!(resp.rect.height() > 30.);
            sent |= enter;
        });
        assert_eq!(sent, step == 2);
        assert_eq!(sent, step == 2);
        assert_eq!(query, original);
    }
}

#[test]
fn singleline_query_repeats_search_on_enter_without_edits() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let original = "Onda Andar";
    let mut query = original.to_string();
    for step in 0..4 {
        let mut input = egui::RawInput::default();
        if step == 1 || step == 3 {
            input.events.push(egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            });
        }
        let mut sent = false;
        let mut out = ctx.run_ui(input, |ui| {
            let (resp, enter) = search_editor(ui, &mut query, 300., 28., false);
            if step == 0 {
                resp.request_focus();
            }
            sent |= enter;
        });
        out.textures_delta.clear();
        assert_eq!(sent, step == 1 || step == 3, "step {step}");
        assert_eq!(query, original);
    }
}

#[test]
fn search_area_click_focuses_editor_outside_text_rect() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let mut query = "Onda Andar".to_string();
    let screen = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800., 200.));
    let search_rect = Rect::from_min_size(egui::pos2(100., 20.), Vec2::new(400., 32.));
    let click_pos = egui::pos2(search_rect.right() - 8.0, search_rect.center().y);
    let mut clicked_area = false;
    for step in 0..3 {
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(screen);
        input.events.push(egui::Event::PointerMoved(click_pos));
        if step >= 1 {
            input.events.push(egui::Event::PointerButton {
                pos: click_pos,
                button: egui::PointerButton::Primary,
                pressed: step == 1,
                modifiers: Default::default(),
            });
        }
        let mut out = ctx.run_ui(input, |ui| {
            let area = ui.interact(search_rect, Id::unique("search-area-test"), Sense::click());
            ui.scope_builder(egui::UiBuilder::new().max_rect(search_rect), |ui| {
                Frame::NONE
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .inner_margin(Margin::symmetric(16, 0))
                    .show(ui, |ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(366.0, 32.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.add_space(23.0);
                                let (resp, _) = search_editor(ui, &mut query, 320.0, 24.0, false);
                                if area.clicked() {
                                    resp.request_focus();
                                    clicked_area = true;
                                }
                                ui.add_space(23.0);
                            },
                        );
                    });
            });
        });
        out.textures_delta.clear();
    }
    assert!(clicked_area);
    assert!(ctx.memory(|m| m.has_focus(search_edit_id())));
    assert_eq!(query, "Onda Andar");
}

#[test]
fn topbar_buttons_win_over_drag_background() {
    let ctx = egui::Context::default();
    let mut clicked = false;
    for pressed in [None, Some(true), Some(false)] {
        let pos = egui::pos2(100.0, 28.0);
        let mut events = vec![egui::Event::PointerMoved(pos)];
        if let Some(pressed) = pressed {
            events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
        }
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(920., 600.))),
                events,
                ..Default::default()
            },
            |ui| {
                let bar = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(920., 56.));
                let _drag = ui.interact(
                    bar,
                    Id::unique("test-titlebar-drag"),
                    Sense::click_and_drag(),
                );
                let child = ui.new_child(egui::UiBuilder::new().max_rect(bar));
                let rect = Rect::from_min_size(egui::pos2(83.0, 11.0), Vec2::splat(34.0));
                let resp = child.interact(rect, Id::unique("test-nav"), Sense::click());
                clicked |= resp.clicked();
            },
        );
    }
    assert!(clicked);
}
fn search_field_width(available: f32, text: f32) -> f32 {
    let limit = available.clamp(140., 620.);
    (text + 92.).max(212.).min(limit)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowControl {
    Minimize,
    Maximize,
    Restore,
    Close,
}

fn window_control(ui: &mut Ui, kind: WindowControl) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(34.0, 30.0), Sense::click());
    let hovered = resp.hovered();
    let fill = if kind == WindowControl::Close && hovered {
        Color32::from_rgb(196, 52, 52)
    } else if hovered {
        theme::SURFACE_2
    } else {
        Color32::TRANSPARENT
    };
    let p = ui.painter();
    p.rect_filled(rect, 9.0, fill);
    let color = if kind == WindowControl::Close && hovered {
        Color32::WHITE
    } else if hovered {
        theme::TEXT
    } else {
        theme::MUTED
    };
    let stroke = Stroke::new(1.3, color);
    let c = rect.center();
    match kind {
        WindowControl::Minimize => {
            p.line_segment(
                [egui::pos2(c.x - 4.5, c.y), egui::pos2(c.x + 4.5, c.y)],
                stroke,
            );
        }
        WindowControl::Maximize => {
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::splat(8.5)),
                1.5,
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        WindowControl::Restore => {
            p.rect_stroke(
                Rect::from_min_size(egui::pos2(c.x - 4.5, c.y - 3.0), Vec2::new(7.5, 6.5)),
                1.2,
                stroke,
                egui::StrokeKind::Inside,
            );
            p.rect_stroke(
                Rect::from_min_size(egui::pos2(c.x - 2.5, c.y - 4.5), Vec2::new(7.5, 6.5)),
                1.2,
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        WindowControl::Close => {
            p.line_segment(
                [
                    egui::pos2(c.x - 4.2, c.y - 4.2),
                    egui::pos2(c.x + 4.2, c.y + 4.2),
                ],
                stroke,
            );
            p.line_segment(
                [
                    egui::pos2(c.x + 4.2, c.y - 4.2),
                    egui::pos2(c.x - 4.2, c.y + 4.2),
                ],
                stroke,
            );
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[test]
fn adaptive_search() {
    for w in [124.0_f32, 180., 340., 520., 900.] {
        let max = w.clamp(140., 620.);
        let small = search_field_width(max, 0.);
        assert!(small <= max);
        assert!(search_field_width(max, 120.) >= small);
        assert!(search_field_width(max, 180.) >= small);
        assert_eq!(search_field_width(max, 4000.), max);
    }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    fn frame(
        ctx: &egui::Context,
        x: f32,
        y: f32,
        pressed: Option<bool>,
        mut draw: impl FnMut(&mut Ui),
    ) {
        let pos = egui::pos2(x, y);
        let mut events = vec![egui::Event::PointerMoved(pos)];
        if let Some(pressed) = pressed {
            events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
        }
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(920., 600.))),
                events,
                ..Default::default()
            },
            |ui| draw(ui),
        );
    }
    #[test]
    fn drag_only_in_panel_editor() {
        for (index, y, delta) in [(0, 64., 24.), (1, 504., -24.)] {
            for edit in [false, true] {
                let ctx = egui::Context::default();
                let mut draft = edit.then_some([64., 96.]);
                for (mouse, pressed) in [
                    (y, None),
                    (y, Some(true)),
                    (y + delta, None),
                    (y + delta, Some(false)),
                ] {
                    frame(&ctx, 400., mouse, pressed, |ui| {
                        let panel = if index == 0 {
                            egui::Panel::top("top")
                        } else {
                            egui::Panel::bottom("bottom")
                        };
                        let r = panel
                            .resizable(false)
                            .exact_size(draft.unwrap_or([64., 96.])[index])
                            .show(ui, |ui| ui.take_available_space());
                        App::panel_handle(&mut draft, ui, r.response.rect, index);
                        egui::CentralPanel::default().show(ui, |_| {});
                    });
                }
                assert_eq!(
                    draft,
                    edit.then_some(if index == 0 { [88., 96.] } else { [64., 120.] })
                );
            }
        }
    }
    #[test]
    fn player_empty_area_and_controls_have_separate_hits() {
        for (x, y, expected) in [
            (25., 550., 0),
            (400., 550., 1),
            (400., 595., 2),
            (500., 512., 0),
        ] {
            let ctx = egui::Context::default();
            let mut clicks = Vec::new();
            for press in [None, Some(true), Some(false)] {
                frame(&ctx, x, y, press, |ui| {
                    egui::Panel::bottom("playerbar")
                        .resizable(false)
                        .exact_size(96.)
                        .frame(Frame::NONE)
                        .show(ui, |ui| {
                            let bounds = ui.max_rect();
                            let controls = ui.new_child(egui::UiBuilder::new().max_rect(bounds));
                            if player::player_background(ui, bounds) {
                                clicks.push(0)
                            }
                            for (id, pos, size, sense) in [
                                (1, [400., 550.], [100., 44.], Sense::click()),
                                (2, [460., 593.], [920., 14.], Sense::click_and_drag()),
                                (3, [25., 550.], [48., 48.], Sense::hover()),
                            ] {
                                let rect = Rect::from_center_size(pos.into(), size.into());
                                if controls.interact(rect, Id::unique(id), sense).clicked() {
                                    clicks.push(id)
                                }
                            }
                            ui.take_available_space();
                        });
                });
            }
            assert_eq!(clicks, vec![expected]);
        }
    }
    #[test]
    fn actions_get_clicks_without_starting_playback() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        for (i, icon) in [
            icons::HEART,
            icons::THUMBS_DOWN,
            icons::BROADCAST,
            icons::DOTS_THREE,
        ]
        .iter()
        .enumerate()
        {
            let mut hit = false;
            for pressed in [None, Some(true), Some(false)] {
                frame(&ctx, 300., 30., pressed, |ui| {
                    let (_, row) = ui.allocate_exact_size(Vec2::new(500., 58.), Sense::click());
                    let action = row_action(
                        ui,
                        row.id.with(i),
                        egui::pos2(300., 30.),
                        icon,
                        false,
                        row.contains_pointer(),
                    );
                    if action.clicked() {
                        assert!(row.contains_pointer());
                        hit = true;
                    }
                    assert!(!row.clicked());
                });
            }
            assert!(hit, "action {i}");
        }
    }
}

fn like_progress(
    ui: &mut Ui,
    compact: bool,
    pending: Option<bool>,
    attention: bool,
    preparing: bool,
) -> bool {
    let id = Id::unique("profile-like-status");
    let t = ui.ctx().animate_bool_with_time(id, pending.is_some(), 0.18);
    if t <= 0. {
        return false;
    }
    let like = ui.ctx().data_mut(|data| {
        if let Some(value) = pending {
            data.insert_temp(id, value);
        }
        data.get_temp::<bool>(id).unwrap_or(true)
    });
    let two_line = preparing && !attention && !compact;
    let label = if attention {
        "Открыть проверку"
    } else if two_line {
        "Подготовка системы лайков,"
    } else if like {
        "Ставим лайк…"
    } else {
        "Снимаем лайк…"
    };
    progress_card(
        ui,
        t,
        compact,
        attention,
        label,
        two_line.then_some("выполняется один раз."),
    )
}

fn drm_progress(ui: &mut Ui, active: bool) {
    let t = ui
        .ctx()
        .animate_bool_with_time(Id::unique("drm-status"), active, 0.18);
    if t > 0.0 {
        progress_card(
            ui,
            t,
            false,
            false,
            "Предзагрузка DRM,",
            Some("может занять время..."),
        );
    }
}

fn progress_card(
    ui: &mut Ui,
    t: f32,
    compact: bool,
    attention: bool,
    label: &str,
    subtitle: Option<&str>,
) -> bool {
    let two_line = subtitle.is_some();
    let w = if compact { 34. } else { ui.available_width() };
    let (slot, response) = ui.allocate_exact_size(
        Vec2::new(w, if two_line { 52. } else { 34. }),
        if attention {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let rect = slot.translate(Vec2::new(0., (1. - t) * 22.));
    let mut paint = ui.painter().with_clip_rect(slot.intersect(ui.clip_rect()));
    paint.set_opacity(t);
    paint.rect_filled(
        rect,
        10.,
        if attention && response.hovered() {
            theme::SURFACE_3
        } else {
            theme::SURFACE_2
        },
    );
    let center = if compact {
        rect.center()
    } else {
        rect.left_center() + Vec2::new(18., 0.)
    };
    if attention {
        paint.text(
            center,
            Align2::CENTER_CENTER,
            icons::WARNING_CIRCLE,
            FontId::proportional(17.),
            theme::ACCENT,
        );
    } else {
        let angle = ui.input(|i| (i.time % 1.0) as f32) * std::f32::consts::TAU;
        paint.circle_stroke(center, 6.5, Stroke::new(2., theme::BORDER));
        let arc = (0..=18)
            .map(|i| center + Vec2::angled(angle + i as f32 * 0.215) * 6.5)
            .collect();
        paint.add(egui::Shape::line(arc, Stroke::new(2., theme::ACCENT)));
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
    if !compact {
        let label_y = if two_line { -8. } else { 0. };
        paint.text(
            rect.left_center() + Vec2::new(34., label_y),
            Align2::LEFT_CENTER,
            label,
            theme::semibold(12.5),
            if attention {
                theme::ACCENT_SOFT
            } else {
                theme::TEXT
            },
        );
        if let Some(subtitle) = subtitle {
            paint.text(
                rect.left_center() + Vec2::new(34., 9.),
                Align2::LEFT_CENTER,
                subtitle,
                FontId::proportional(11.5),
                theme::MUTED,
            );
        }
    }
    let clicked = attention && response.clicked();
    let response = if attention {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    if compact {
        response.on_hover_text(label);
    }
    clicked
}

#[test]
fn status_stays_above_profile_and_does_not_move_it() {
    for compact in [false, true] {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut baseline = None;
        for (frame, pending) in [(0, None), (1, Some(true)), (2, Some(false)), (3, None)] {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(if compact { 40. } else { 194. }, 360.),
                )),
                time: Some(frame as f64),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                    let avatar = ui.allocate_exact_size(Vec2::splat(30.), Sense::click()).0;
                    assert_eq!(*baseline.get_or_insert(avatar), avatar);
                    assert!(!like_progress(ui, compact, pending, false, false));
                    if pending.is_some() {
                        assert!(ui.min_rect().height() >= 64.);
                    }
                });
            });
        }
    }
}

#[test]
fn first_like_preparation_status_is_two_lines() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    for frame in 0..3 {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(280., 200.))),
            time: Some(frame as f64),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            like_progress(ui, false, Some(true), false, true);
            if frame == 2 {
                assert!(ui.min_rect().height() >= 50.);
            }
        });
    }
}

#[test]
fn drm_card_stacks_below_like_status() {
    let ctx = egui::Context::default();
    for frame in 0..3 {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(280., 200.))),
            time: Some(frame as f64),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            ui.set_width(190.);
            like_progress(ui, false, Some(true), false, false);
            let bottom = ui.min_rect().bottom();
            drm_progress(ui, frame > 0);
            if frame == 0 {
                assert_eq!(ui.min_rect().bottom(), bottom);
            }
            if frame == 2 {
                assert!(ui.min_rect().bottom() >= bottom + 52.);
            }
        });
    }
}
