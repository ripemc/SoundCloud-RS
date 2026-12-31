use super::*;

#[derive(Default)]
pub(in crate::app) struct Surprise {
    matched: usize,
    enabled: bool,
    image: Option<egui::TextureHandle>,
    success: Option<Instant>,
}

impl App {
    pub(in crate::app) fn surprise_input(&mut self, ctx: &egui::Context) {
        let allowed = self.settings_open
            && self.hotkey_draft.is_none()
            && !self.net_check_open
            && !self.login.open
            && self.editor.is_none()
            && self.profile.is_none()
            && !self.now.show
            && self.now.zoom.is_none()
            && !ctx.text_edit_focused();
        let trigger = ctx.input(|i| self.surprise.input(allowed && i.focused, &i.events));
        if trigger {
            self.surprise.enabled = !self.surprise.enabled;
            self.surprise.success = Some(Instant::now());
            if !self.surprise.enabled {
                self.surprise.release();
            }
            ctx.request_repaint();
        }
    }
}

impl Surprise {
    fn input(&mut self, allowed: bool, events: &[egui::Event]) -> bool {
        use egui::Key::*;
        let keys = [R, E, D, F, K, L, F];
        if !allowed {
            self.matched = 0;
            return false;
        }
        for event in events {
            match event {
                egui::Event::Key {
                    key,
                    physical_key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } => {
                    if modifiers.ctrl || modifiers.alt || modifiers.command {
                        self.matched = 0;
                        continue;
                    }
                    let k = physical_key.unwrap_or(*key);
                    self.matched = if k == keys[self.matched] {
                        self.matched + 1
                    } else {
                        usize::from(k == R)
                    };
                    if self.matched == keys.len() {
                        self.matched = 0;
                        return true;
                    }
                }
                egui::Event::WindowFocused(false) | egui::Event::Paste(_) => self.matched = 0,
                _ => {}
            }
        }
        false
    }

    pub(in crate::app) fn release(&mut self) {
        self.image = None;
    }

    pub(super) fn background(&mut self, ui: &Ui) {
        if !self.enabled {
            return;
        }
        if self.image.is_none() {
            let Ok(photo) = image::load_from_memory(include_bytes!("../../../assets/friend.jpg"))
            else {
                self.enabled = false;
                return;
            };
            let rgba = photo.to_rgba8();
            let pixels = egui::ColorImage::from_rgba_unmultiplied(
                [rgba.width() as usize, rgba.height() as usize],
                rgba.as_raw(),
            );
            self.image = Some(ui.ctx().load_texture(
                "wallpaper",
                pixels,
                egui::TextureOptions::LINEAR,
            ));
        }
        let Some(texture) = &self.image else { return };
        let rect = ui
            .max_rect()
            .expand2(egui::vec2(28., 16.))
            .intersect(ui.clip_rect());
        if !rect.is_positive() {
            return;
        }
        let size = texture.size_vec2();
        let scaled = size * (rect.width() / size.x).max(rect.height() / size.y);
        let fraction = rect.size() / scaled;
        let origin = egui::pos2((1. - fraction.x) * 0.5, (1. - fraction.y) * 0.25);
        ui.painter().image(
            texture.id(),
            rect,
            Rect::from_min_size(origin, fraction),
            Color32::WHITE,
        );
        ui.painter()
            .rect_filled(rect, 0., Color32::from_black_alpha(112));
    }

    pub(in crate::app) fn notice(&mut self, ctx: &egui::Context, top: f32) {
        let Some(start) = self.success else { return };
        let age = start.elapsed().as_secs_f32();
        if age >= 2.4 {
            self.success = None;
            return;
        }
        let t = (age / 0.18).min((2.4 - age) / 0.24).clamp(0., 1.);
        let t = t * t * (3. - 2. * t);
        let paint = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            Id::unique("friend-notice"),
        ));
        let mut paint = paint;
        paint.set_opacity(t);
        let pos =
            ctx.content_rect().right_top() + egui::vec2(-208., top.max(52.) + 6. + 22. * (1. - t));
        let rect = Rect::from_min_size(pos, egui::vec2(190., 34.));
        paint.rect_filled(rect, 10., theme::SURFACE_2);
        paint.text(
            rect.left_center() + egui::vec2(18., 0.),
            Align2::CENTER_CENTER,
            icons::CHECK_CIRCLE,
            FontId::proportional(17.),
            theme::ACCENT,
        );
        paint.text(
            rect.left_center() + egui::vec2(34., 0.),
            Align2::LEFT_CENTER,
            "Успешно",
            theme::semibold(12.5),
            theme::TEXT,
        );
        ctx.request_repaint_after(if age > 0.18 && age < 2.16 {
            Duration::from_secs_f32(2.16 - age)
        } else {
            Duration::from_millis(16)
        });
    }
}
