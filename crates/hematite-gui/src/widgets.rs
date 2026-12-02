// SPDX-License-Identifier: GPL-3.0-or-later
//! Custom-drawn widgets: vector icons, buttons, navigation items, toggles,
//! cards, chips and the procedural cover art used for titles without artwork.

use std::f32::consts::{PI, TAU};

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Mesh, Pos2, Rect, Response, Sense, Shape, Stroke,
    StrokeKind, Ui, Vec2,
};

use crate::theme::{self, Palette};

// ------------------------------------------------------------------ icons

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Library,
    Console,
    Settings,
    Play,
    Stop,
    Plus,
    Folder,
    File,
    Refresh,
    Search,
    Back,
    Check,
    Cross,
    Warning,
    Trash,
    Copy,
    List,
    Save,
    Download,
}

/// Draw `icon` inside `rect` (should be square) with stroke color `c`.
pub fn paint_icon(p: &egui::Painter, rect: Rect, icon: Icon, c: Color32) {
    let r = rect.shrink(rect.width() * 0.12);
    let s = r.width();
    let w = (s * 0.11).max(1.4);
    let st = Stroke::new(w, c);
    let at = |x: f32, y: f32| pos2(r.left() + x * s, r.top() + y * s);
    match icon {
        Icon::Library => {
            for (x, y) in [(0.0, 0.0), (0.56, 0.0), (0.0, 0.56), (0.56, 0.56)] {
                let q = Rect::from_min_size(at(x + 0.02, y + 0.02), vec2(s * 0.40, s * 0.40));
                p.rect_stroke(q, CornerRadius::same((s * 0.08) as u8), st, StrokeKind::Middle);
            }
        }
        Icon::Console => {
            let q = Rect::from_min_max(at(0.0, 0.08), at(1.0, 0.92));
            p.rect_stroke(q, CornerRadius::same((s * 0.12) as u8), st, StrokeKind::Middle);
            p.add(Shape::line(vec![at(0.2, 0.34), at(0.38, 0.5), at(0.2, 0.66)], st));
            p.line_segment([at(0.48, 0.68), at(0.78, 0.68)], st);
        }
        Icon::Settings => {
            let c0 = r.center();
            for i in 0..8 {
                let a = i as f32 / 8.0 * TAU;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([c0 + d * s * 0.34, c0 + d * s * 0.5], Stroke::new(w * 1.6, c));
            }
            p.circle_stroke(c0, s * 0.33, st);
            p.circle_stroke(c0, s * 0.13, st);
        }
        Icon::Play => {
            p.add(Shape::convex_polygon(
                vec![at(0.22, 0.1), at(0.9, 0.5), at(0.22, 0.9)],
                c,
                Stroke::NONE,
            ));
        }
        Icon::Stop => {
            let q = Rect::from_min_max(at(0.16, 0.16), at(0.84, 0.84));
            p.rect_filled(q, CornerRadius::same((s * 0.12) as u8), c);
        }
        Icon::Plus => {
            p.line_segment([at(0.5, 0.1), at(0.5, 0.9)], st);
            p.line_segment([at(0.1, 0.5), at(0.9, 0.5)], st);
        }
        Icon::Folder => {
            p.add(Shape::closed_line(
                vec![
                    at(0.02, 0.18),
                    at(0.38, 0.18),
                    at(0.48, 0.3),
                    at(0.98, 0.3),
                    at(0.98, 0.86),
                    at(0.02, 0.86),
                ],
                st,
            ));
        }
        Icon::File => {
            p.add(Shape::closed_line(
                vec![
                    at(0.18, 0.02),
                    at(0.6, 0.02),
                    at(0.84, 0.26),
                    at(0.84, 0.98),
                    at(0.18, 0.98),
                ],
                st,
            ));
            p.add(Shape::line(vec![at(0.6, 0.02), at(0.6, 0.26), at(0.84, 0.26)], st));
        }
        Icon::Refresh => {
            let c0 = r.center();
            let pts: Vec<Pos2> = (0..=20)
                .map(|i| {
                    let a = -PI * 0.25 + i as f32 / 20.0 * PI * 1.6;
                    c0 + vec2(a.cos(), a.sin()) * s * 0.4
                })
                .collect();
            let end = *pts.last().unwrap();
            p.add(Shape::line(pts, st));
            let a = -PI * 0.25 + PI * 1.6;
            let tangent = vec2(-a.sin(), a.cos());
            let normal = vec2(a.cos(), a.sin());
            p.add(Shape::convex_polygon(
                vec![
                    end + tangent * s * 0.18,
                    end + normal * s * 0.14,
                    end - normal * s * 0.14,
                ],
                c,
                Stroke::NONE,
            ));
        }
        Icon::Search => {
            p.circle_stroke(at(0.42, 0.42), s * 0.3, st);
            p.line_segment([at(0.64, 0.64), at(0.92, 0.92)], st);
        }
        Icon::Back => {
            p.add(Shape::line(vec![at(0.62, 0.14), at(0.28, 0.5), at(0.62, 0.86)], st));
        }
        Icon::Check => {
            p.add(Shape::line(vec![at(0.12, 0.52), at(0.4, 0.8), at(0.9, 0.22)], st));
        }
        Icon::Cross => {
            p.line_segment([at(0.18, 0.18), at(0.82, 0.82)], st);
            p.line_segment([at(0.82, 0.18), at(0.18, 0.82)], st);
        }
        Icon::Warning => {
            p.add(Shape::closed_line(
                vec![at(0.5, 0.06), at(0.96, 0.9), at(0.04, 0.9)],
                st,
            ));
            p.line_segment([at(0.5, 0.36), at(0.5, 0.6)], st);
            p.circle_filled(at(0.5, 0.74), w * 0.75, c);
        }
        Icon::Trash => {
            p.line_segment([at(0.06, 0.2), at(0.94, 0.2)], st);
            p.add(Shape::line(
                vec![at(0.36, 0.2), at(0.4, 0.06), at(0.6, 0.06), at(0.64, 0.2)],
                st,
            ));
            p.add(Shape::closed_line(
                vec![at(0.16, 0.2), at(0.84, 0.2), at(0.76, 0.96), at(0.24, 0.96)],
                st,
            ));
        }
        Icon::List => {
            for y in [0.2, 0.5, 0.8] {
                p.circle_filled(at(0.08, y), w * 0.9, c);
                p.line_segment([at(0.28, y), at(0.96, y)], st);
            }
        }
        Icon::Save => {
            p.line_segment([at(0.5, 0.06), at(0.5, 0.64)], st);
            p.add(Shape::line(vec![at(0.26, 0.42), at(0.5, 0.66), at(0.74, 0.42)], st));
            p.add(Shape::line(
                vec![at(0.06, 0.66), at(0.06, 0.94), at(0.94, 0.94), at(0.94, 0.66)],
                st,
            ));
        }
        Icon::Download => {
            // Arrow into a tray, inside a circle.
            p.circle_stroke(at(0.5, 0.5), s * 0.47, st);
            p.line_segment([at(0.5, 0.22), at(0.5, 0.62)], st);
            p.add(Shape::line(vec![at(0.33, 0.47), at(0.5, 0.64), at(0.67, 0.47)], st));
            p.line_segment([at(0.3, 0.76), at(0.7, 0.76)], st);
        }
        Icon::Copy => {
            let a = Rect::from_min_max(at(0.3, 0.3), at(0.96, 0.96));
            p.rect_stroke(a, CornerRadius::same((s * 0.1) as u8), st, StrokeKind::Middle);
            p.add(Shape::line(
                vec![
                    at(0.12, 0.7),
                    at(0.04, 0.7),
                    at(0.04, 0.04),
                    at(0.7, 0.04),
                    at(0.7, 0.12),
                ],
                st,
            ));
        }
    }
}

pub fn icon(ui: &mut Ui, icon: Icon, size: f32, c: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_icon(ui.painter(), rect, icon, c);
    resp
}

// ------------------------------------------------------------------ logo

/// Grayscale shading of the logo (alpha = shape). Tinted with the accent at
/// draw time, so the logo follows the chosen accent color.
const LOGO_MASK: &[u8] = include_bytes!("../assets/logo-mask.png");
/// Full-color logo for the window icon.
const LOGO_ICON: &[u8] = include_bytes!("../assets/logo-icon.png");

fn decode_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some((w, h, img.into_raw()))
}

/// The logo mask texture, uploaded once per context.
fn logo_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let id = egui::Id::unique("hematite-logo-texture");
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(t);
    }
    let (w, h, rgba) = decode_png(LOGO_MASK)?;
    let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
    let tex = ctx.load_texture("hematite-logo", image, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    Some(tex)
}

/// Draw the logo into `rect` (kept square and centered), tinted by `accent`.
pub fn paint_logo(p: &egui::Painter, rect: Rect, accent: Color32) {
    let Some(tex) = logo_texture(p.ctx()) else { return };
    let side = rect.width().min(rect.height());
    let r = Rect::from_center_size(rect.center(), Vec2::splat(side));
    // Brighten the accent so its strongest channel reaches the mask's
    // highlights; with the default accent this matches the original artwork.
    let peak = accent.r().max(accent.g()).max(accent.b()).max(1) as f32;
    let k = 235.0 / peak;
    let tint = Color32::from_rgb(
        (accent.r() as f32 * k).min(255.0) as u8,
        (accent.g() as f32 * k).min(255.0) as u8,
        (accent.b() as f32 * k).min(255.0) as u8,
    );
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    p.image(tex.id(), r, uv, tint);
}

/// Window icon: the full-color logo.
pub fn app_icon() -> egui::IconData {
    match decode_png(LOGO_ICON) {
        Some((width, height, rgba)) => egui::IconData { rgba, width, height },
        None => egui::IconData::default(),
    }
}

// ------------------------------------------------------------------ cover art

fn hash(s: &str) -> u64 {
    // FNV-1a (stable across runs and platforms), then a splitmix64 finalizer
    // so the low bits are well mixed too.
    let mut h = s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)
    });
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

fn hsv(h: f32, s: f32, v: f32) -> Color32 {
    egui::ecolor::Hsva::new(h.rem_euclid(1.0), s, v, 1.0).into()
}

/// Filled rounded rectangle whose color is bilinearly interpolated between
/// the four corner colors `[top-left, top-right, bottom-left, bottom-right]`.
pub fn gradient_rect(p: &egui::Painter, rect: Rect, radius: f32, corners: [Color32; 4]) {
    let lerp = |a: Color32, b: Color32, t: f32| -> Color32 {
        let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
        Color32::from_rgba_premultiplied(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()), f(a.a(), b.a()))
    };
    let color_at = |q: Pos2| {
        let tx = ((q.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        let ty = ((q.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        lerp(lerp(corners[0], corners[1], tx), lerp(corners[2], corners[3], tx), ty)
    };
    let r = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let mut outline = Vec::new();
    let arcs = [
        (pos2(rect.right() - r, rect.top() + r), -PI / 2.0),
        (pos2(rect.right() - r, rect.bottom() - r), 0.0),
        (pos2(rect.left() + r, rect.bottom() - r), PI / 2.0),
        (pos2(rect.left() + r, rect.top() + r), PI),
    ];
    for (c, start) in arcs {
        for i in 0..=6 {
            let a = start + i as f32 / 6.0 * PI / 2.0;
            outline.push(c + vec2(a.cos(), a.sin()) * r);
        }
    }
    let mut mesh = Mesh::default();
    let center = rect.center();
    mesh.colored_vertex(center, color_at(center));
    for &q in &outline {
        mesh.colored_vertex(q, color_at(q));
    }
    let n = outline.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    p.add(Shape::mesh(mesh));
}

/// Procedural cover: a gradient with crystal shards and the title's initials.
pub fn paint_cover(p: &egui::Painter, rect: Rect, radius: f32, name: &str, show_initials: bool, patterns: bool) {
    let h = hash(name);
    // Curated (hue, hue shift) pairs read better than arbitrary hues.
    const PAIRS: [(f32, f32); 8] = [
        (0.99, -0.10), // crimson -> plum
        (0.52, 0.10),  // teal -> navy
        (0.08, -0.06), // amber -> rust
        (0.75, -0.06), // violet -> indigo
        (0.40, 0.06),  // emerald -> pine
        (0.58, 0.04),  // azure -> slate
        (0.88, -0.05), // magenta -> wine
        (0.04, 0.02),  // copper -> umber
    ];
    let (hue, shift) = PAIRS[(h % PAIRS.len() as u64) as usize];
    let hue = hue + ((h >> 8) % 20) as f32 / 1000.0;
    let tl = hsv(hue, 0.70, 0.62);
    let tr = hsv(hue + shift * 0.5, 0.72, 0.48);
    let bl = hsv(hue + shift, 0.75, 0.32);
    let br = hsv(hue + shift, 0.80, 0.16);
    gradient_rect(p, rect, radius, [tl, tr, bl, br]);

    // Shards: deterministic triangles inside the cover.
    let inner = rect.shrink(radius * 0.6);
    let mut seed = h;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f32 / (1u64 << 53) as f32
    };
    let p_clip = p.with_clip_rect(rect.shrink(1.0));
    for i in 0..if patterns { 7 } else { 0 } {
        let cx = inner.left() + rnd() * inner.width();
        let cy = inner.top() + rnd() * inner.height();
        let size = inner.height() * (0.25 + rnd() * 0.55);
        let a0 = rnd() * TAU;
        let pts: Vec<Pos2> = (0..3)
            .map(|k| {
                let a = a0 + k as f32 * TAU / 3.0 + rnd() * 0.6;
                pos2(cx + a.cos() * size * 0.6, cy + a.sin() * size * 0.6)
            })
            .collect();
        let alpha = if i % 2 == 0 { 18 } else { 10 };
        let fill = if i % 3 == 0 {
            Color32::from_black_alpha(alpha * 2)
        } else {
            Color32::from_white_alpha(alpha)
        };
        p_clip.add(Shape::convex_polygon(pts, fill, Stroke::NONE));
    }

    if show_initials {
        let initials: String = name
            .split(|c: char| c.is_whitespace() || c == '.' || c == '_' || c == '-')
            .filter(|w| !w.is_empty())
            .take(2)
            .filter_map(|w| w.chars().next())
            .flat_map(char::to_uppercase)
            .collect();
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            initials,
            theme::display(rect.height() * 0.36),
            Color32::from_white_alpha(225),
        );
    }
}

// ------------------------------------------------------------------ buttons

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

pub struct Button<'a> {
    icon: Option<Icon>,
    text: &'a str,
    kind: Kind,
    large: bool,
    enabled: bool,
    min_width: f32,
}

impl<'a> Button<'a> {
    pub fn new(kind: Kind, text: &'a str) -> Self {
        Button {
            icon: None,
            text,
            kind,
            large: false,
            enabled: true,
            min_width: 0.0,
        }
    }
    pub fn primary(text: &'a str) -> Self {
        Self::new(Kind::Primary, text)
    }
    pub fn secondary(text: &'a str) -> Self {
        Self::new(Kind::Secondary, text)
    }
    pub fn ghost(text: &'a str) -> Self {
        Self::new(Kind::Ghost, text)
    }
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    pub fn large(mut self) -> Self {
        self.large = true;
        self
    }
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    pub fn min_width(mut self, w: f32) -> Self {
        self.min_width = w;
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let p = theme::palette(ui.ctx());
        let (font, height, icon_size, pad) = if self.large {
            (theme::semibold(16.0), 44.0, 16.0, 22.0)
        } else {
            (theme::semibold(13.5), 32.0, 13.0, 12.0)
        };
        let galley = ui
            .painter()
            .layout_no_wrap(self.text.to_owned(), font, Color32::PLACEHOLDER);
        let gap = if self.text.is_empty() || self.icon.is_none() {
            0.0
        } else {
            8.0
        };
        let icon_w = if self.icon.is_some() { icon_size } else { 0.0 };
        let pad = if self.text.is_empty() {
            (height - icon_size) / 2.0
        } else {
            pad
        };
        let width = (pad * 2.0 + icon_w + gap + galley.size().x).max(self.min_width);
        let sense = if self.enabled { Sense::click() } else { Sense::hover() };
        let (rect, resp) = ui.allocate_exact_size(vec2(width, height), sense);
        let resp = if self.enabled {
            resp.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            resp
        };

        if ui.is_rect_visible(rect) {
            let hovered = resp.hovered() && self.enabled;
            let pressed = resp.is_pointer_button_down_on() && self.enabled;
            let (mut fill, mut fg, stroke) = match self.kind {
                Kind::Primary => (
                    if hovered { p.accent_hover } else { p.accent },
                    p.on_accent,
                    Stroke::NONE,
                ),
                Kind::Secondary => (
                    if hovered { mix(p.raised, p.text, 0.06) } else { p.raised },
                    p.text,
                    Stroke::new(1.0, p.border),
                ),
                Kind::Ghost => (
                    if hovered { p.raised } else { Color32::TRANSPARENT },
                    if hovered { p.text } else { p.text_dim },
                    Stroke::NONE,
                ),
                Kind::Danger => (
                    if hovered { p.error } else { mix(p.raised, p.error, 0.18) },
                    if hovered { Color32::WHITE } else { p.error },
                    Stroke::NONE,
                ),
            };
            if pressed {
                fill = mix(fill, Color32::BLACK, 0.12);
            }
            if !self.enabled {
                fill = fill.gamma_multiply(0.45);
                fg = fg.gamma_multiply(0.45);
            }
            let rr = CornerRadius::same(if self.large { 10 } else { 8 });
            ui.painter().rect(rect, rr, fill, stroke, StrokeKind::Inside);
            let content_w = icon_w + gap + galley.size().x;
            let mut x = rect.center().x - content_w / 2.0;
            if let Some(i) = self.icon {
                let ir = Rect::from_center_size(pos2(x + icon_w / 2.0, rect.center().y), Vec2::splat(icon_size));
                paint_icon(ui.painter(), ir, i, fg);
                x += icon_w + gap;
            }
            let pos = pos2(x, rect.center().y - galley.size().y / 2.0);
            ui.painter().galley(pos, galley, fg);
        }
        resp
    }
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// Square icon-only button with a tooltip.
pub fn icon_button(ui: &mut Ui, icon: Icon, tip: &str) -> Response {
    Button::ghost("").icon(icon).show(ui).on_hover_text(tip)
}

// ------------------------------------------------------------------ navigation

pub fn nav_item(ui: &mut Ui, icon: Icon, label: &str, selected: bool, badge: Option<(String, Color32)>) -> Response {
    let p = theme::palette(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, CornerRadius::same(8), p.accent_soft);
        let bar = Rect::from_min_size(pos2(rect.left(), rect.top() + 10.0), vec2(3.0, rect.height() - 20.0));
        painter.rect_filled(bar, CornerRadius::same(2), p.accent);
    } else if hovered {
        painter.rect_filled(rect, CornerRadius::same(8), p.raised);
    }
    let fg = if selected || hovered { p.text } else { p.text_dim };
    let ir = Rect::from_center_size(pos2(rect.left() + 26.0, rect.center().y), Vec2::splat(17.0));
    paint_icon(painter, ir, icon, if selected { p.accent_hover } else { fg });
    painter.text(
        pos2(rect.left() + 46.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        theme::semibold(14.0),
        fg,
    );
    if let Some((text, color)) = badge {
        let galley = painter.layout_no_wrap(text, theme::semibold(11.0), color);
        let w = galley.size().x + 12.0;
        let br = Rect::from_center_size(pos2(rect.right() - 12.0 - w / 2.0, rect.center().y), vec2(w, 20.0));
        painter.rect_filled(br, CornerRadius::same(10), color.gamma_multiply(0.16));
        painter.galley(br.center() - galley.size() / 2.0, galley, color);
    }
    resp
}

// ------------------------------------------------------------------ inputs

/// Round color swatch. `None` draws the multicolor "custom" swatch.
pub fn swatch(ui: &mut Ui, color: Option<Color32>, selected: bool, tip: &str) -> Response {
    let p = theme::palette(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip);
    let c = rect.center();
    let painter = ui.painter();
    if selected {
        painter.circle_stroke(c, 17.0, Stroke::new(2.0, p.text));
    } else if resp.hovered() {
        painter.circle_stroke(c, 17.0, Stroke::new(1.5, p.text_faint));
    }
    match color {
        Some(col) => {
            painter.circle_filled(c, 13.0, col);
        }
        None => {
            let n = 36;
            let mut mesh = Mesh::default();
            mesh.colored_vertex(c, Color32::WHITE);
            for i in 0..=n {
                let a = i as f32 / n as f32 * TAU;
                mesh.colored_vertex(c + vec2(a.cos(), a.sin()) * 13.0, hsv(a / TAU, 0.75, 0.9));
            }
            for i in 0..n as u32 {
                mesh.add_triangle(0, 1 + i, 2 + i);
            }
            painter.add(Shape::mesh(mesh));
        }
    }
    if selected {
        let fg = match color {
            Some(col) if 0.2126 * col.r() as f32 + 0.7152 * col.g() as f32 + 0.0722 * col.b() as f32 > 160.0 => {
                Color32::from_rgb(0x14, 0x14, 0x16)
            }
            _ => Color32::WHITE,
        };
        let ir = Rect::from_center_size(c, vec2(13.0, 13.0));
        paint_icon(
            painter,
            ir,
            Icon::Check,
            if color.is_none() { Color32::BLACK } else { fg },
        );
    }
    resp
}

pub fn toggle(ui: &mut Ui, on: &mut bool) -> Response {
    let p = theme::palette(ui.ctx());
    let size = vec2(40.0, 22.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let track = mix(p.raised, p.accent, t);
    ui.painter().rect(
        rect,
        CornerRadius::same(11),
        track,
        Stroke::new(1.0, mix(p.border, p.accent, t)),
        StrokeKind::Inside,
    );
    let x = egui::lerp((rect.left() + 11.0)..=(rect.right() - 11.0), t);
    ui.painter()
        .circle_filled(pos2(x, rect.center().y), 8.0, Color32::WHITE);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> Response {
    let p = theme::palette(ui.ctx());
    let font = theme::semibold(13.0);
    let widths: Vec<f32> = options
        .iter()
        .map(|(_, l)| {
            ui.painter()
                .layout_no_wrap(l.to_string(), font.clone(), p.text)
                .size()
                .x
                + 28.0
        })
        .collect();
    let total = vec2(widths.iter().sum::<f32>() + 8.0, 36.0);
    let (rect, mut resp) = ui.allocate_exact_size(total, Sense::hover());
    ui.painter().rect(
        rect,
        CornerRadius::same(10),
        p.raised,
        Stroke::new(1.0, p.border),
        StrokeKind::Inside,
    );
    let mut x = rect.left() + 4.0;
    for ((v, label), w) in options.iter().zip(widths) {
        let r = Rect::from_min_size(pos2(x, rect.top() + 4.0), vec2(w, rect.height() - 8.0));
        let item = ui
            .interact(r, resp.id.with(label), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let selected = *value == *v;
        if selected {
            ui.painter().rect_filled(r, CornerRadius::same(7), p.accent);
        } else if item.hovered() {
            ui.painter()
                .rect_filled(r, CornerRadius::same(7), mix(p.raised, p.text, 0.06));
        }
        let fg = if selected { p.on_accent } else { p.text_dim };
        ui.painter()
            .text(r.center(), Align2::CENTER_CENTER, *label, font.clone(), fg);
        if item.clicked() && !selected {
            *value = *v;
            resp.mark_changed();
        }
        x += w;
    }
    resp
}

/// Text field with a leading search icon.
pub fn search_field(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    let p = theme::palette(ui.ctx());
    let frame = egui::Frame::new()
        .fill(p.raised)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 2));
    frame
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(
                vec2(width - 22.0, 28.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    icon(ui, Icon::Search, 14.0, p.text_faint);
                    ui.add(
                        egui::TextEdit::singleline(text)
                            .hint_text(egui::RichText::new(hint).color(p.text_faint))
                            .frame(egui::Frame::NONE)
                            .margin(egui::Margin::ZERO)
                            .align(egui::Align2::LEFT_CENTER)
                            .min_size(vec2(0.0, 28.0))
                            .desired_width(f32::INFINITY),
                    )
                },
            )
            .inner
        })
        .inner
}

// ------------------------------------------------------------------ surfaces

pub fn card_frame(p: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(18))
}

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = theme::palette(ui.ctx());
    card_frame(&p)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

pub fn card_title(ui: &mut Ui, title: &str, subtitle: Option<&str>) {
    let p = theme::palette(ui.ctx());
    ui.label(egui::RichText::new(title).font(theme::semibold(16.0)).color(p.text));
    if let Some(s) = subtitle {
        ui.label(egui::RichText::new(s).color(p.text_dim));
    }
    ui.add_space(6.0);
}

pub fn chip(ui: &mut Ui, text: &str, fg: Color32) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), theme::semibold(11.5), fg);
    let size = galley.size() + vec2(16.0, 8.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(11), fg.gamma_multiply(0.16));
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, fg);
    resp
}

/// A small stat card: label on top, big value, optional caption.
pub fn stat_tile(ui: &mut Ui, width: f32, label: &str, value: &str, caption: &str, color: Color32) {
    let p = theme::palette(ui.ctx());
    card_frame(&p).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
        ui.set_width(width - 30.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(
                egui::Label::new(
                    egui::RichText::new(label.to_uppercase())
                        .font(theme::semibold(11.0))
                        .color(p.text_faint),
                )
                .truncate(),
            );
            ui.label(egui::RichText::new(value).font(theme::display(26.0)).color(color));
            ui.add(egui::Label::new(egui::RichText::new(caption).small().color(p.text_dim)).truncate());
        });
    });
}

/// Thin rounded progress bar.
pub fn meter(ui: &mut Ui, width: f32, height: f32, fraction: f32, color: Color32) -> Response {
    let p = theme::palette(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let r = CornerRadius::same((height / 2.0) as u8);
    ui.painter().rect_filled(rect, r, p.raised);
    let f = fraction.clamp(0.0, 1.0);
    if f > 0.0 {
        let fill = Rect::from_min_size(rect.min, vec2((rect.width() * f).max(height), height));
        ui.painter().rect_filled(fill, r, color);
    }
    resp
}

/// Color for a compatibility fraction: red → amber → green.
pub fn coverage_color(p: &Palette, f: f32) -> Color32 {
    if f >= 0.999 {
        p.success
    } else if f >= 0.6 {
        p.warning
    } else {
        p.error
    }
}

/// Page heading with an optional subtitle.
pub fn page_header(ui: &mut Ui, title: &str, subtitle: &str) {
    let p = theme::palette(ui.ctx());
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(egui::RichText::new(title).font(theme::display(28.0)).color(p.text));
        if !subtitle.is_empty() {
            ui.label(egui::RichText::new(subtitle).color(p.text_dim));
        }
    });
}

pub fn empty_state(ui: &mut Ui, icon_kind: Icon, title: &str, body: &str) {
    let p = theme::palette(ui.ctx());
    ui.vertical_centered(|ui| {
        ui.add_space(24.0);
        let (rect, _) = ui.allocate_exact_size(vec2(72.0, 72.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 36.0, p.raised);
        paint_icon(
            ui.painter(),
            Rect::from_center_size(rect.center(), Vec2::splat(30.0)),
            icon_kind,
            p.text_dim,
        );
        ui.add_space(12.0);
        ui.label(egui::RichText::new(title).font(theme::semibold(18.0)).color(p.text));
        ui.label(egui::RichText::new(body).color(p.text_dim));
        ui.add_space(12.0);
    });
}
