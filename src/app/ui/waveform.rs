//! Peak envelope in a dedicated strip. The lens changes only height, never time.
use super::*;

fn peak(samples: &[u8], index: usize, count: usize) -> f32 {
    let start = index * samples.len() / count;
    let end = ((index + 1) * samples.len() / count).max(start + 1);
    samples[start..end]
        .iter()
        .copied()
        .max()
        .unwrap_or_default() as f32
        / 255.
}
fn lens(distance: f32, radius: f32) -> f32 {
    let t = (1. - distance.abs() / radius).max(0.);
    t * t * (3. - 2. * t)
}

// One mesh for all peaks. Narrow the ends and fade the outer pixel for soft caps.
fn column(
    mesh: &mut egui::Mesh,
    x: f32,
    base: f32,
    height: f32,
    tip: Color32,
    root: Color32,
    aa: f32,
) {
    let r = 1.35_f32.min(height * 0.5);
    let first = mesh.vertices.len() as u32;
    for (row, (y, half, color)) in [
        (base - height - aa * 0.5, r * 0.45, Color32::TRANSPARENT),
        (base - height + aa * 0.45, r * 0.78, tip),
        (base - height + r, r, tip),
        (base - r, r, root),
        (base - aa * 0.45, r * 0.78, root),
        (base + aa * 0.5, r * 0.45, Color32::TRANSPARENT),
    ]
    .into_iter()
    .enumerate()
    {
        let fringe = aa * 0.5;
        for (dx, c) in [
            (-half - fringe, Color32::TRANSPARENT),
            (-half + fringe, color),
            (half - fringe, color),
            (half + fringe, Color32::TRANSPARENT),
        ] {
            mesh.colored_vertex(egui::pos2(x + dx, y), c);
        }
        if row > 0 {
            for col in 0..3 {
                let a = first + (row as u32 - 1) * 4 + col;
                mesh.add_triangle(a, a + 1, a + 4);
                mesh.add_triangle(a + 1, a + 5, a + 4);
            }
        }
    }
}

pub(super) fn paint(
    ui: &Ui,
    strip: Rect,
    samples: &[u8],
    played: f32,
    cursor: f32,
    t: f32,
    duration: Duration,
) {
    if samples.is_empty() || strip.width() < 1. {
        return;
    }
    let painter = ui.painter().with_clip_rect(strip.intersect(ui.clip_rect()));
    let n = (strip.width() / 4.3).clamp(1., 800.) as usize;
    let mut mesh = egui::Mesh::default();
    mesh.vertices.reserve(n * 24);
    mesh.indices.reserve(n * 90);
    let radius = (strip.width() * 0.13).clamp(90., 190.);
    let floor = strip.bottom() - 5.;
    let aa = (1. / ui.ctx().pixels_per_point()).min(1.);
    for i in 0..n {
        let x = strip.left() + (i as f32 + 0.5) * strip.width() / n as f32;
        let focus = lens(x - cursor, radius);
        let height = 2.8 + peak(samples, i, n) * (10. + 13. * focus) * t;
        let (root, tip) = if x <= played {
            (theme::ACCENT, Color32::from_rgb(255, 154, 70))
        } else {
            (Color32::from_gray(79), Color32::from_gray(162))
        };
        column(
            &mut mesh,
            x,
            floor,
            height,
            tip.lerp_to_gamma(Color32::WHITE, 0.24 * focus)
                .gamma_multiply(t),
            root.gamma_multiply(t),
            aa,
        );
    }
    painter.add(egui::Shape::mesh(mesh));
    let alpha = ((t - 0.7) / 0.3).clamp(0., 1.);
    if alpha > 0. && !duration.is_zero() {
        let f = ((cursor - strip.left()) / strip.width()).clamp(0., 1.);
        let time = format_duration(duration.mul_f32(f));
        let text = painter.layout_no_wrap(time, theme::semibold(11.), theme::TEXT);
        let half = text.size().x * 0.5 + 7.;
        if strip.width() < 2. * half {
            return;
        }
        let center = egui::pos2(
            cursor.clamp(strip.left() + half, strip.right() - half),
            strip.top() + 8.,
        );
        let mut tag = painter.clone();
        tag.multiply_opacity(alpha);
        tag.line_segment(
            [
                egui::pos2(cursor, strip.top() + 16.),
                egui::pos2(cursor, floor),
            ],
            Stroke::new(1., Color32::from_white_alpha(150)),
        );
        tag.rect_filled(
            Rect::from_center_size(center, egui::vec2(half * 2., 16.)),
            6.,
            theme::SURFACE_3,
        );
        tag.galley(center - text.size() * 0.5, text, theme::TEXT);
    }
}
#[test]
fn lens_is_symmetric_and_preserves_peak_positions() {
    assert_eq!(lens(0., 100.), 1.);
    assert_eq!(lens(-45., 100.), lens(45., 100.));
    assert_eq!(lens(125., 100.), 0.);
    assert_eq!(peak(&[0, 255, 0, 0], 0, 2), 1.);
    assert_eq!(peak(&[0, 255, 0, 0], 1, 2), 0.);
    assert_eq!(peak(&[255], 799, 800), 1.);
}
