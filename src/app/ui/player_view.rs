//! Presentation only. Keep layout and typography independent of transport and decoding.
use super::*;

// The final inset belongs to the card position, not the moving layer's clip.
pub(super) fn slide_bounds(view: Rect, parent_clip: Rect, bar_top: f32, t: f32) -> (Rect, Rect) {
    let mut clip = view.intersect(parent_clip);
    clip.max.y = bar_top;
    (slide_panel(view, bar_top, t), clip)
}
fn slide_panel(view: Rect, bar_top: f32, t: f32) -> Rect {
    let t = t.clamp(0., 1.);
    let eased = t * t * (3. - 2. * t);
    view.translate(egui::vec2(0., (bar_top - view.top()) * (1. - eased)))
}

pub(super) struct Layout {
    art: Rect,
    text: Rect,
}

impl Layout {
    pub fn new(panel: Rect) -> Self {
        let width = (panel.width() * 0.88).min(980.);
        let gap = (width * 0.07).clamp(18., 62.);
        let side = (width * 0.47).min(panel.height() * 0.79).min(410.);
        let start = panel.center().x - width * 0.5;
        let art = Rect::from_center_size(
            egui::pos2(start + side * 0.5, panel.center().y),
            Vec2::splat(side),
        );
        let text = Rect::from_min_max(
            egui::pos2(art.right() + gap, art.top()),
            egui::pos2(start + width, art.bottom()),
        );
        Self { art, text }
    }
    pub fn artwork(&self, pulse: f32, offset: f32) -> Rect {
        Rect::from_center_size(
            self.art.center() + egui::vec2(offset * 24., 0.),
            self.art.size() * (0.976 + 0.024 * pulse - 0.055 * offset),
        )
    }
    pub fn metadata(&self, ui: &Ui, title: &str, artist: &str, offset: f32) {
        let width = self.text.width().max(1.);
        let size = (width * 0.094).clamp(21., 36.);
        let mut job = egui::text::LayoutJob::simple(
            theme::display_text(title),
            theme::bold(size),
            theme::TEXT,
            width,
        );
        job.wrap.max_rows = 3;
        job.wrap.overflow_character = Some('…');
        let full = title;
        let title = ui.fonts_mut(|f| f.layout_job(job));
        let artist = elided_galley(
            ui,
            artist,
            theme::semibold(size * 0.62),
            Color32::from_gray(211),
            width,
        );
        let height = title.size().y + 14. + artist.size().y;
        let pos = self.text.left_center() + egui::vec2(offset * 34., -height * 0.5);
        let byline = pos + egui::vec2(0., title.size().y + 14.);
        if title.elided {
            let rect = Rect::from_min_size(pos, title.size());
            tracks::title_tip(
                ui,
                Id::unique("now-full-title"),
                rect,
                full,
                ui.rect_contains_pointer(rect),
            );
        }
        ui.painter().galley(pos, title, theme::TEXT);
        ui.painter().galley(byline, artist, theme::MUTED);
    }
}
#[test]
fn overlay_stays_over_page_and_metadata_clears_cover() {
    for size in [[540., 210.], [760., 440.], [1450., 820.]] {
        let view = Rect::from_min_size(egui::pos2(50., 110.), size.into());
        assert_eq!(slide_panel(view, view.bottom(), 0.).top(), view.bottom());
        assert_eq!(slide_panel(view, view.bottom(), 0.5).top(), view.center().y);
        assert_eq!(slide_panel(view, view.bottom(), 1.), view);
        let layout = Layout::new(view);
        assert!(layout.art.center().x < view.center().x);
        assert!(layout.artwork(1., 0.).expand(12.).right() < layout.text.left());
        assert!(layout.text.right() <= view.right() && layout.text.width() > 160.);
    }
}

#[test]
fn card_crosses_bottom_margin_only_during_reveal() {
    let view = Rect::from_min_max(egui::pos2(28., 16.), egui::pos2(1120., 559.));
    let edge = 575.;
    let (closed, _) = slide_bounds(view, view, edge, 0.);
    assert_eq!(closed.top(), edge);
    for t in [0.1, 0.5, 0.8] {
        let (card, clip) = slide_bounds(view, view, edge, t);
        assert_eq!(card.intersect(clip).bottom(), edge);
    }
    let (open, clip) = slide_bounds(view, view, edge, 1.);
    assert_eq!(open.intersect(clip).bottom(), edge - 16.);
}
