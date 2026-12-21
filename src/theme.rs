use std::sync::Arc;

use egui::{
    Color32, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke, TextStyle, Visuals,
};

pub const BG: Color32 = Color32::from_rgb(14, 14, 16);
pub const SIDEBAR: Color32 = Color32::from_rgb(10, 10, 12);
pub const SURFACE: Color32 = Color32::from_rgb(22, 22, 24);
pub const SURFACE_2: Color32 = Color32::from_rgb(30, 30, 33);
pub const SURFACE_3: Color32 = Color32::from_rgb(40, 40, 44);
pub const BORDER: Color32 = Color32::from_rgb(46, 46, 51);
pub const TEXT: Color32 = Color32::from_rgb(244, 244, 245);
pub const MUTED: Color32 = Color32::from_rgb(161, 161, 170);
pub const DIM: Color32 = Color32::from_rgb(140, 140, 150);
pub const ACCENT: Color32 = Color32::from_rgb(255, 85, 0);
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(255, 122, 51);
pub const DANGER: Color32 = Color32::from_rgb(255, 107, 107);
pub const OK: Color32 = Color32::from_rgb(74, 222, 128);

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

mod system_fonts;

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::empty();

    fonts.font_data.insert(
        "golos".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/GolosText-Regular.ttf"
        ))),
    );
    fonts.font_data.insert(
        "golos-medium".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/GolosText-Medium.ttf"
        ))),
    );
    fonts.font_data.insert(
        "golos-semibold".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/GolosText-SemiBold.ttf"
        ))),
    );
    fonts.font_data.insert(
        "golos-bold".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/GolosText-Bold.ttf"
        ))),
    );
    fonts.font_data.insert(
        "phosphor".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/Phosphor.ttf"
        ))),
    );
    fonts.font_data.insert(
        "inter".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/Inter-Regular.ttf"
        ))),
    );

    fonts.families.insert(
        FontFamily::Proportional,
        vec![
            "golos".to_string(),
            "phosphor".to_string(),
            "inter".to_string(),
        ],
    );
    fonts.families.insert(
        FontFamily::Monospace,
        vec![
            "golos-medium".to_string(),
            "phosphor".to_string(),
            "inter".to_string(),
        ],
    );
    fonts.families.insert(
        FontFamily::Name("medium".into()),
        vec![
            "golos-medium".to_string(),
            "phosphor".to_string(),
            "golos".to_string(),
            "inter".to_string(),
        ],
    );
    fonts.families.insert(
        FontFamily::Name("semibold".into()),
        vec![
            "golos-semibold".to_string(),
            "phosphor".to_string(),
            "golos".to_string(),
            "inter".to_string(),
        ],
    );
    fonts.families.insert(
        FontFamily::Name("bold".into()),
        vec![
            "golos-bold".to_string(),
            "phosphor".to_string(),
            "golos".to_string(),
            "inter".to_string(),
        ],
    );

    ctx.set_fonts(fonts);
    ctx.add_font_provider(Arc::new(system_fonts::WindowsFonts::default()));

    let mut style = (*ctx.global_style()).clone();
    style.text_styles = [
        (TextStyle::Heading, semibold(25.0)),
        (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
        (
            TextStyle::Button,
            FontId::new(13.5, FontFamily::Proportional),
        ),
        (
            TextStyle::Small,
            FontId::new(12.0, FontFamily::Proportional),
        ),
        (
            TextStyle::Monospace,
            FontId::new(12.5, FontFamily::Monospace),
        ),
    ]
    .into();

    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 7.0);
    style.spacing.interact_size = egui::vec2(34.0, 34.0);
    style.spacing.window_margin = Margin::same(14);
    style.spacing.menu_margin = Margin::same(8);
    style.spacing.indent = 18.0;
    style.spacing.scroll.floating = false;
    style.spacing.scroll.bar_width = 8.0;
    style.spacing.scroll.foreground_color = false;

    let mut visuals = Visuals::dark();
    visuals.dark_mode = true;
    visuals.override_text_color = Some(TEXT);
    visuals.weak_text_color = Some(MUTED);
    visuals.panel_fill = BG;
    visuals.window_fill = SURFACE;
    visuals.extreme_bg_color = Color32::from_rgb(8, 8, 10);
    visuals.faint_bg_color = Color32::from_rgb(18, 18, 20);
    visuals.code_bg_color = SURFACE_2;
    visuals.window_stroke = Stroke::new(1.0, BORDER);
    visuals.window_corner_radius = 12.into();
    visuals.menu_corner_radius = 10.into();
    visuals.hyperlink_color = ACCENT_SOFT;
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(255, 85, 0, 200);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);

    visuals.widgets.noninteractive.bg_fill = SURFACE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.noninteractive.corner_radius = 8.into();

    visuals.widgets.inactive.bg_fill = Color32::from_rgb(64, 64, 70);
    visuals.widgets.inactive.weak_bg_fill = SURFACE_2;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.inactive.corner_radius = 8.into();

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(94, 94, 102);
    visuals.widgets.hovered.weak_bg_fill = SURFACE_3;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(72, 72, 78));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.25, Color32::WHITE);
    visuals.widgets.hovered.corner_radius = 8.into();

    visuals.widgets.active.bg_fill = ACCENT;
    visuals.widgets.active.weak_bg_fill = ACCENT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT_SOFT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.25, Color32::WHITE);
    visuals.widgets.active.corner_radius = 8.into();

    visuals.widgets.open.bg_fill = SURFACE_3;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.open.corner_radius = 8.into();

    style.visuals = visuals;
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_global_style(style);
}

pub fn card() -> egui::Frame {
    egui::Frame::NONE
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(12u8)
        .inner_margin(16)
}

#[cfg(all(test, windows))]
#[test]
fn symbols_in_track_titles() {
    let ctx = egui::Context::default();
    install(&ctx);
    let _ = ctx.run_pass(Default::default(), |ctx| {
        ctx.fonts_mut(|f| {
            for font in [semibold(14.), FontId::proportional(13.)] {
                for c in format!(" .・゜-: ✧ :-𝕎ℍ𝕀𝕃𝔼 -: ✧ :-゜・．🔱♆†✦♥☯𝖅𝖆𝖒𝖊𝖈𝖍𝖐𝖆𝖆 | ᴛɢᴄ ɪɴ ᴛʜᴇ ᴘʀᴏꜰɪʟᴇ {}",display_text("محمد رمضان و عصام صاصا - أخوك واجهة ياكيف كفايه الخال محمد سيد مهرجان عاملين ايه من غيرنا - روحو للي شبهكو - الخال ابو العيال - توزيع اسلام فتحي مهرجانات")).chars() {
                    assert!(f.has_glyph(&font, c), "missing {c}");
                }
            }
        });
    });
}

pub fn display_text(text: &str) -> String {
    if text.chars().any(|c| matches!(c, '\u{590}'..='\u{8ff}')) {
        if let Some(shaped) = visual_order(text) {
            return shaped;
        }
    }
    text.to_owned()
}

// egui draws glyphs in input order. Shape only the display copy, preserving original metadata.
fn visual_order(text: &str) -> Option<String> {
    use std::ffi::c_void;
    #[link(name = "icu")]
    unsafe extern "C" {
        fn u_shapeArabic(
            src: *const u16,
            len: i32,
            dst: *mut u16,
            cap: i32,
            flags: u32,
            err: *mut i32,
        ) -> i32;
        fn ubidi_open() -> *mut c_void;
        fn ubidi_close(p: *mut c_void);
        fn ubidi_setPara(
            p: *mut c_void,
            src: *const u16,
            len: i32,
            level: u8,
            levels: *mut u8,
            err: *mut i32,
        );
        fn ubidi_writeReordered(
            p: *mut c_void,
            dst: *mut u16,
            cap: i32,
            flags: u16,
            err: *mut i32,
        ) -> i32;
    }
    let input: Vec<u16> = text.encode_utf16().collect();
    let cap = i32::try_from(input.len().checked_mul(2)?.checked_add(8)?).ok()?;
    let mut shaped = vec![0u16; cap as usize];
    let mut output = vec![0u16; cap as usize];
    let mut err = 0;
    // SAFETY: disjoint UTF-16 buffers, checked capacities. ICU borrows shaped until close.
    unsafe {
        let len = u_shapeArabic(
            input.as_ptr(),
            input.len() as i32,
            shaped.as_mut_ptr(),
            cap,
            8,
            &mut err,
        );
        if err > 0 || len <= 0 || len > cap {
            return None;
        }
        let bidi = ubidi_open();
        if bidi.is_null() {
            return None;
        }
        ubidi_setPara(
            bidi,
            shaped.as_ptr(),
            len,
            0xfe,
            std::ptr::null_mut(),
            &mut err,
        );
        let n = ubidi_writeReordered(bidi, output.as_mut_ptr(), cap, 1 | 2 | 8, &mut err);
        ubidi_close(bidi);
        if err > 0 || n <= 0 || n > cap {
            return None;
        }
        String::from_utf16(&output[..n as usize]).ok()
    }
}
#[test]
fn mixed_arabic_title() {
    let title = display_text(
        "Mohamed Ramadan & Essam Sasa - Akhok Wagha | محمد رمضان و عصام صاصا - أخوك واجهة",
    );
    assert!(title.starts_with("Mohamed Ramadan & Essam Sasa - Akhok Wagha | "));
    assert_eq!(display_text("محمد"), "ﺪﻤﺤﻣ");
    assert_eq!(
        display_text("ياكيف كفايه الخال").split_whitespace().next(),
        Some(display_text("الخال").as_str())
    );
}
