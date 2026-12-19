//! The design system: colour, type, spacing, radii. Every screen draws from these and nothing else, so the
//! installer reads as one piece. The palette comes from the project emblem: black, white, one red.

use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId};
use std::sync::Arc;

// ---- colour ----------------------------------------------------------------------------------------------
pub const BG: Color32 = Color32::from_rgb(0x0b, 0x0b, 0x0d);
pub const SIDEBAR: Color32 = Color32::from_rgb(0x10, 0x10, 0x13);
pub const SURFACE: Color32 = Color32::from_rgb(0x17, 0x17, 0x1b);
pub const SURFACE_HI: Color32 = Color32::from_rgb(0x1f, 0x1f, 0x25);
pub const SURFACE_TOP: Color32 = Color32::from_rgb(0x2a, 0x2a, 0x31);
pub const BORDER: Color32 = Color32::from_rgb(0x2a, 0x2a, 0x31);
pub const BORDER_HI: Color32 = Color32::from_rgb(0x44, 0x44, 0x4e);
pub const TEXT: Color32 = Color32::from_rgb(0xf3, 0xf3, 0xf5);
pub const TEXT_2: Color32 = Color32::from_rgb(0xab, 0xab, 0xb5);
pub const TEXT_3: Color32 = Color32::from_rgb(0x74, 0x74, 0x7e);
/// The emblem's red, a touch calmer so large fills do not glare.
pub const ACCENT: Color32 = Color32::from_rgb(0xea, 0x2a, 0x30);
pub const ACCENT_HI: Color32 = Color32::from_rgb(0xf4, 0x45, 0x4a);
pub const ACCENT_LO: Color32 = Color32::from_rgb(0xc2, 0x1f, 0x25);
pub const OK: Color32 = Color32::from_rgb(0x4a, 0xc2, 0x7d);
pub const WARN: Color32 = Color32::from_rgb(0xee, 0xab, 0x3e);
pub const INFO: Color32 = Color32::from_rgb(0x6a, 0xa8, 0xf5);
pub const FOCUS: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);
/// Colours for the parts of a disk in the disk map. Chosen to be told apart without relying on hue alone:
/// each also gets a label.
pub const PARTS: [Color32; 6] = [
    Color32::from_rgb(0x6a, 0xa8, 0xf5),
    Color32::from_rgb(0xb4, 0x8c, 0xf2),
    Color32::from_rgb(0x4a, 0xc2, 0x7d),
    Color32::from_rgb(0xee, 0xab, 0x3e),
    Color32::from_rgb(0xf0, 0x7f, 0xa8),
    Color32::from_rgb(0x5f, 0xc9, 0xc9),
];

pub fn tint(c: Color32, alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (alpha * 255.0) as u8)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

// ---- spacing: a 4-point grid ---------------------------------------------------------------------------------
pub const S1: f32 = 4.0;
pub const S2: f32 = 8.0;
pub const S3: f32 = 12.0;
pub const S4: f32 = 16.0;
pub const S5: f32 = 24.0;
pub const S6: f32 = 32.0;
pub const S7: f32 = 48.0;

pub const R_CTRL: u8 = 9;
pub const R_CARD: u8 = 12;
pub const CTRL_H: f32 = 40.0;
pub const FIELD_H: f32 = 42.0;
pub const SIDEBAR_W: f32 = 256.0;
/// Text is never set wider than this: long lines are hard to read.
pub const CONTENT_W: f32 = 680.0;

// ---- type ------------------------------------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Type {
    Display,
    Title,
    Heading,
    Body,
    BodyStrong,
    Small,
    SmallStrong,
    Caption,
    Mono,
}

pub fn font(t: Type) -> FontId {
    let fam = |n: &str| FontFamily::Name(n.into());
    match t {
        Type::Display => FontId::new(34.0, fam("display")),
        Type::Title => FontId::new(27.0, fam("display")),
        Type::Heading => FontId::new(17.0, fam("semibold")),
        Type::Body => FontId::new(15.0, FontFamily::Proportional),
        Type::BodyStrong => FontId::new(15.0, fam("medium")),
        Type::Small => FontId::new(13.0, FontFamily::Proportional),
        Type::SmallStrong => FontId::new(13.0, fam("medium")),
        Type::Caption => FontId::new(11.5, fam("semibold")),
        Type::Mono => FontId::new(12.5, FontFamily::Monospace),
    }
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}
pub fn icon_fill_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons-fill".into()))
}

/// Line height that suits running text at each size.
pub fn leading(t: Type) -> f32 {
    match t {
        Type::Display => 40.0,
        Type::Title => 34.0,
        Type::Heading => 24.0,
        Type::Body | Type::BodyStrong => 22.0,
        Type::Small | Type::SmallStrong => 19.0,
        Type::Caption => 16.0,
        Type::Mono => 18.0,
    }
}

pub fn install(ctx: &egui::Context) {
    let mut f = FontDefinitions::default();
    let mut add = |name: &str, bytes: &'static [u8]| {
        f.font_data.insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    };
    add("inter", include_bytes!("../assets/fonts/Inter-Regular.ttf"));
    add("inter-medium", include_bytes!("../assets/fonts/Inter-Medium.ttf"));
    add("inter-semibold", include_bytes!("../assets/fonts/Inter-SemiBold.ttf"));
    add("inter-display", include_bytes!("../assets/fonts/InterDisplay-SemiBold.ttf"));
    f.font_data.insert("phosphor".into(), Arc::new(egui_phosphor::Variant::Regular.font_data()));
    f.font_data.insert("phosphor-fill".into(), Arc::new(egui_phosphor::Variant::Fill.font_data()));
    // what egui ships (its own Latin face and the emoji sets) stays as the fallback for anything Inter lacks,
    // such as a Wi-Fi network named with symbols
    let fallback = f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let with = |first: &str| {
        let mut v = vec![first.to_owned()];
        if first != "inter" {
            v.push("inter".to_owned());
        }
        v.extend(fallback.iter().cloned());
        v
    };
    f.families.insert(FontFamily::Proportional, with("inter"));
    f.families.insert(FontFamily::Name("medium".into()), with("inter-medium"));
    f.families.insert(FontFamily::Name("semibold".into()), with("inter-semibold"));
    f.families.insert(FontFamily::Name("display".into()), with("inter-display"));
    f.families.insert(FontFamily::Name("icons".into()), vec!["phosphor".into()]);
    f.families.insert(FontFamily::Name("icons-fill".into()), vec!["phosphor-fill".into()]);
    ctx.set_fonts(f);

    let mut st = (*ctx.global_style()).clone();
    st.visuals = egui::Visuals::dark();
    st.visuals.panel_fill = BG;
    st.visuals.window_fill = SURFACE;
    st.visuals.extreme_bg_color = SURFACE;
    st.visuals.override_text_color = Some(TEXT);
    st.visuals.selection.bg_fill = tint(ACCENT, 0.45);
    st.visuals.selection.stroke = egui::Stroke::new(1.0_f32, TEXT);
    st.visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, BORDER);
    st.visuals.text_cursor.stroke = egui::Stroke::new(1.5_f32, TEXT);
    st.visuals.handle_shape = egui::style::HandleShape::Circle;
    st.spacing.item_spacing = egui::vec2(S2, S2);
    st.spacing.scroll = egui::style::ScrollStyle::solid();
    st.spacing.scroll.bar_width = 8.0;
    st.spacing.scroll.floating = true;
    st.interaction.selectable_labels = false;
    st.animation_time = 0.14;
    for (style, t) in [
        (egui::TextStyle::Body, Type::Body),
        (egui::TextStyle::Button, Type::BodyStrong),
        (egui::TextStyle::Heading, Type::Title),
        (egui::TextStyle::Small, Type::Small),
        (egui::TextStyle::Monospace, Type::Mono),
    ] {
        st.text_styles.insert(style, font(t));
    }
    ctx.set_global_style(st);
}

/// How many pixels one layout point takes. The layout is designed for 1024x768 points; larger screens get a
/// larger scale, but less than proportionally, so a 4K monitor shows a little more room rather than a giant UI.
pub fn scale_for(width: u32, height: u32) -> f32 {
    let s = (width as f32 / 1024.0).min(height as f32 / 768.0);
    let ppp = 1.0 + (s - 1.0).max(0.0) * 0.75;
    (ppp * 20.0).round() / 20.0
}
