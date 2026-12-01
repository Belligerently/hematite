// SPDX-License-Identifier: GPL-3.0-or-later
//! Colors, fonts and egui style for Hematite.
//!
//! The accent is the red-brown streak color of the mineral hematite.

use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontData, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle};

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    /// Window / page background.
    pub bg: Color32,
    /// Sidebar background.
    pub sidebar: Color32,
    /// Cards and raised surfaces.
    pub card: Color32,
    /// Hovered / pressed surfaces, input fields.
    pub raised: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub text_faint: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_soft: Color32,
    pub on_accent: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub error: Color32,
    /// Background of the console text area.
    pub terminal: Color32,
}

pub const DARK: Palette = Palette {
    dark: true,
    bg: Color32::from_rgb(0x12, 0x13, 0x17),
    sidebar: Color32::from_rgb(0x0c, 0x0d, 0x10),
    card: Color32::from_rgb(0x1b, 0x1c, 0x22),
    raised: Color32::from_rgb(0x25, 0x27, 0x2f),
    border: Color32::from_rgb(0x2b, 0x2d, 0x36),
    text: Color32::from_rgb(0xec, 0xea, 0xe7),
    text_dim: Color32::from_rgb(0xa2, 0xa3, 0xab),
    text_faint: Color32::from_rgb(0x6c, 0x6e, 0x78),
    accent: Color32::from_rgb(0xc8, 0x4b, 0x3c),
    accent_hover: Color32::from_rgb(0xdc, 0x5d, 0x4c),
    accent_soft: Color32::from_rgba_premultiplied(0x3a, 0x17, 0x13, 0xff),
    on_accent: Color32::WHITE,
    success: Color32::from_rgb(0x58, 0xc0, 0x86),
    warning: Color32::from_rgb(0xe6, 0xaa, 0x45),
    error: Color32::from_rgb(0xec, 0x5f, 0x57),
    terminal: Color32::from_rgb(0x0b, 0x0c, 0x0f),
};

pub const LIGHT: Palette = Palette {
    dark: false,
    bg: Color32::from_rgb(0xf4, 0xf3, 0xf1),
    sidebar: Color32::from_rgb(0xe9, 0xe7, 0xe4),
    card: Color32::from_rgb(0xff, 0xff, 0xff),
    raised: Color32::from_rgb(0xec, 0xea, 0xe7),
    border: Color32::from_rgb(0xdc, 0xd9, 0xd4),
    text: Color32::from_rgb(0x1d, 0x1c, 0x1b),
    text_dim: Color32::from_rgb(0x5d, 0x5b, 0x58),
    text_faint: Color32::from_rgb(0x8e, 0x8b, 0x86),
    accent: Color32::from_rgb(0xb3, 0x3a, 0x2c),
    accent_hover: Color32::from_rgb(0xc5, 0x48, 0x39),
    accent_soft: Color32::from_rgb(0xf6, 0xe1, 0xdd),
    on_accent: Color32::WHITE,
    success: Color32::from_rgb(0x1f, 0x8a, 0x4c),
    warning: Color32::from_rgb(0xa8, 0x6b, 0x0a),
    error: Color32::from_rgb(0xc4, 0x2b, 0x22),
    terminal: Color32::from_rgb(0xfa, 0xf9, 0xf7),
};

fn palette_id() -> egui::Id {
    egui::Id::unique("hematite-palette")
}

/// The palette for the current frame (stored in egui memory by [`apply`]).
pub fn palette(ctx: &egui::Context) -> Palette {
    ctx.data(|d| d.get_temp::<Palette>(palette_id()))
        .unwrap_or(if ctx.global_style().visuals.dark_mode {
            DARK
        } else {
            LIGHT
        })
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// Build the dark or light palette around an accent color.
pub fn build(dark: bool, accent_rgb: [u8; 3]) -> Palette {
    let mut p = if dark { DARK } else { LIGHT };
    let base = Color32::from_rgb(accent_rgb[0], accent_rgb[1], accent_rgb[2]);
    // Light backgrounds need a slightly deeper accent for contrast.
    p.accent = if dark { base } else { mix(base, Color32::BLACK, 0.12) };
    p.accent_hover = if dark {
        mix(base, Color32::WHITE, 0.14)
    } else {
        mix(base, Color32::BLACK, 0.02)
    };
    p.accent_soft = if dark {
        mix(p.sidebar, base, 0.24)
    } else {
        mix(Color32::WHITE, base, 0.16)
    };
    let luminance = 0.2126 * p.accent.r() as f32 + 0.7152 * p.accent.g() as f32 + 0.0722 * p.accent.b() as f32;
    p.on_accent = if luminance > 160.0 {
        Color32::from_rgb(0x14, 0x14, 0x16)
    } else {
        Color32::WHITE
    };
    p
}

pub const SEMIBOLD: &str = "semibold";
pub const DISPLAY: &str = "display";

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(DISPLAY.into()))
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let add = |fonts: &mut egui::FontDefinitions, name: &str, bytes: &'static [u8]| {
        fonts
            .font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    };
    add(&mut fonts, "inter", include_bytes!("../assets/fonts/Inter-Regular.ttf"));
    add(
        &mut fonts,
        "inter-semibold",
        include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    );
    add(
        &mut fonts,
        "inter-display",
        include_bytes!("../assets/fonts/InterDisplay-Bold.ttf"),
    );

    // Keep egui's bundled fonts as fallbacks (emoji, symbols).
    let fallbacks = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let with = |first: &str| {
        let mut v = vec![first.to_owned()];
        v.extend(fallbacks.iter().cloned());
        v
    };
    fonts.families.insert(FontFamily::Proportional, with("inter"));
    fonts
        .families
        .insert(FontFamily::Name(SEMIBOLD.into()), with("inter-semibold"));
    fonts
        .families
        .insert(FontFamily::Name(DISPLAY.into()), with("inter-display"));
    ctx.set_fonts(fonts);
}

/// Apply the palette (and motion preference) to egui's global style.
pub fn apply(ctx: &egui::Context, p: &Palette, animations: bool) {
    let theme = if p.dark { egui::Theme::Dark } else { egui::Theme::Light };
    ctx.data_mut(|d| d.insert_temp(palette_id(), *p));
    ctx.set_theme(theme);
    ctx.style_mut_of(theme, |style| {
        style.animation_time = if animations { 1.0 / 8.0 } else { 0.0 };
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(11.5)),
            (TextStyle::Body, FontId::proportional(14.0)),
            (TextStyle::Button, FontId::proportional(14.0)),
            (TextStyle::Heading, display(24.0)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
        ]
        .into();

        let s = &mut style.spacing;
        s.item_spacing = egui::vec2(8.0, 8.0);
        s.button_padding = egui::vec2(12.0, 6.0);
        s.interact_size.y = 30.0;
        s.window_margin = Margin::same(16);
        s.menu_margin = Margin::same(8);
        s.scroll.bar_width = 8.0;
        s.scroll.floating = true;

        let v = &mut style.visuals;
        v.dark_mode = p.dark;
        v.override_text_color = None;
        v.panel_fill = p.bg;
        v.window_fill = p.card;
        v.window_stroke = Stroke::new(1.0, p.border);
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(10);
        v.window_shadow = Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: Color32::from_black_alpha(90),
        };
        v.popup_shadow = Shadow {
            offset: [0, 6],
            blur: 16,
            spread: 0,
            color: Color32::from_black_alpha(70),
        };
        v.extreme_bg_color = p.raised;
        v.text_edit_bg_color = Some(p.raised);
        v.faint_bg_color = if p.dark {
            Color32::from_white_alpha(6)
        } else {
            Color32::from_black_alpha(8)
        };
        v.hyperlink_color = p.accent_hover;
        v.warn_fg_color = p.warning;
        v.error_fg_color = p.error;
        v.selection.bg_fill = p.accent;
        v.selection.stroke = Stroke::new(1.0, p.on_accent);
        v.collapsing_header_frame = false;

        let radius = CornerRadius::same(8);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = p.card;
        w.noninteractive.weak_bg_fill = p.card;
        w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
        w.noninteractive.fg_stroke = Stroke::new(1.0, p.text_dim);
        w.noninteractive.corner_radius = radius;

        w.inactive.bg_fill = p.raised;
        w.inactive.weak_bg_fill = p.raised;
        w.inactive.bg_stroke = Stroke::NONE;
        w.inactive.fg_stroke = Stroke::new(1.0, p.text);
        w.inactive.corner_radius = radius;

        let hover = if p.dark {
            Color32::from_rgb(0x2f, 0x31, 0x3a)
        } else {
            Color32::from_rgb(0xe2, 0xdf, 0xdb)
        };
        w.hovered.bg_fill = hover;
        w.hovered.weak_bg_fill = hover;
        w.hovered.bg_stroke = Stroke::new(1.0, p.border);
        w.hovered.fg_stroke = Stroke::new(1.5, p.text);
        w.hovered.corner_radius = radius;
        w.hovered.expansion = 0.0;

        w.active.bg_fill = p.accent_soft;
        w.active.weak_bg_fill = p.accent_soft;
        w.active.bg_stroke = Stroke::new(1.0, p.accent);
        w.active.fg_stroke = Stroke::new(1.5, p.text);
        w.active.corner_radius = radius;
        w.active.expansion = 0.0;

        w.open = w.active;
    });
}
