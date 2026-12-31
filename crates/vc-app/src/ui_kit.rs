//! Visual kit for the friendly home screen: theme colors, Segoe UI fonts and
//! small custom widgets painted with egui's painter (pills, tabs, cards, the
//! big primary button) so the app follows the design mockup without any
//! external image assets.

use std::sync::Arc;

use eframe::egui::epaint::Shadow;
use eframe::egui::text::{LayoutJob, TextFormat};
use crate::i18n::Lang;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Margin, Pos2, Rect,
    Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

// ----- palette (matches the mockup) ----------------------------------------

pub const BG: Color32 = Color32::from_rgb(11, 14, 18);
pub const CARD_BG: Color32 = Color32::from_rgb(22, 27, 34);
pub const TAB_BG: Color32 = Color32::from_rgb(15, 19, 24);
pub const PANEL_BG: Color32 = Color32::from_rgb(25, 31, 39);
pub const FIELD_BG: Color32 = Color32::from_rgb(31, 38, 48);
pub const FIELD_BG_HOVER: Color32 = Color32::from_rgb(38, 47, 59);
pub const LINE: Color32 = Color32::from_rgb(36, 43, 52);
pub const LINE_STRONG: Color32 = Color32::from_rgb(54, 64, 76);
pub const TEXT: Color32 = Color32::from_rgb(238, 242, 246);
pub const TEXT_SOFT: Color32 = Color32::from_rgb(221, 229, 237);
pub const TEXT_2: Color32 = Color32::from_rgb(167, 179, 191);
pub const MUTED: Color32 = Color32::from_rgb(111, 124, 137);
pub const ACCENT: Color32 = Color32::from_rgb(56, 216, 134);
pub const ACCENT_TEXT: Color32 = Color32::from_rgb(134, 233, 178);
pub const AMBER: Color32 = Color32::from_rgb(240, 182, 74);
pub const DANGER: Color32 = Color32::from_rgb(214, 90, 90);

pub fn accent_alpha(a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(56, 216, 134, a)
}

pub fn white_alpha(a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, a)
}

// ----- fonts and theme ------------------------------------------------------

const SEMIBOLD: &str = "vc-semibold";

/// Semibold font (Segoe UI Semibold with the proportional chain as fallback).
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

/// Text format helper for [`LayoutJob`] sections.
pub fn fmt(font: FontId, color: Color32) -> TextFormat {
    TextFormat {
        font_id: font,
        color,
        ..Default::default()
    }
}

/// Installs the Segoe UI fonts (when available on Windows), the dark palette
/// and the spacing used by the whole app.
pub fn install(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("vc-segoe".to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "vc-segoe".to_owned());
    }
    // Segoe UI Symbol supplies symbols missing from Segoe UI (✓, ⚠, ♥, ...).
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\seguisym.ttf") {
        fonts.font_data.insert(
            "vc-segoe-symbol".to_owned(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .push("vc-segoe-symbol".to_owned());
    }
    let mut semibold_chain: Vec<String> = Vec::new();
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\seguisb.ttf") {
        fonts.font_data.insert(
            "vc-segoe-semibold".to_owned(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        semibold_chain.push("vc-segoe-semibold".to_owned());
    }
    if let Some(proportional) = fonts.families.get(&FontFamily::Proportional) {
        semibold_chain.extend(proportional.iter().cloned());
    }
    fonts
        .families
        .insert(FontFamily::Name(SEMIBOLD.into()), semibold_chain);
    ctx.set_fonts(fonts);

    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = CARD_BG;
    visuals.window_stroke = Stroke::new(1.0, LINE_STRONG);
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.extreme_bg_color = Color32::from_rgb(16, 20, 26);
    visuals.faint_bg_color = PANEL_BG;
    visuals.hyperlink_color = Color32::from_rgb(110, 224, 166);
    visuals.selection.bg_fill = accent_alpha(78);
    visuals.selection.stroke = Stroke::new(1.0, accent_alpha(200));

    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = CARD_BG;
    widgets.noninteractive.weak_bg_fill = CARD_BG;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    widgets.noninteractive.corner_radius = CornerRadius::same(8);
    widgets.noninteractive.expansion = 0.0;

    widgets.inactive.bg_fill = FIELD_BG;
    widgets.inactive.weak_bg_fill = FIELD_BG;
    widgets.inactive.bg_stroke = Stroke::new(1.0, LINE_STRONG);
    widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_SOFT);
    widgets.inactive.corner_radius = CornerRadius::same(10);
    widgets.inactive.expansion = 0.0;

    widgets.hovered.bg_fill = FIELD_BG_HOVER;
    widgets.hovered.weak_bg_fill = FIELD_BG_HOVER;
    widgets.hovered.bg_stroke = Stroke::new(1.0, accent_alpha(150));
    widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    widgets.hovered.corner_radius = CornerRadius::same(10);
    widgets.hovered.expansion = 0.0;

    widgets.active.bg_fill = Color32::from_rgb(46, 57, 71);
    widgets.active.weak_bg_fill = Color32::from_rgb(46, 57, 71);
    widgets.active.bg_stroke = Stroke::new(1.0, accent_alpha(190));
    widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    widgets.active.corner_radius = CornerRadius::same(10);
    widgets.active.expansion = 0.0;

    widgets.open.bg_fill = FIELD_BG_HOVER;
    widgets.open.weak_bg_fill = FIELD_BG_HOVER;
    widgets.open.bg_stroke = Stroke::new(1.0, accent_alpha(150));
    widgets.open.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    widgets.open.corner_radius = CornerRadius::same(10);
    widgets.open.expansion = 0.0;

    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.all_styles_mut(|style| {
        style.visuals = visuals.clone();
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 6.0);
        style.spacing.interact_size.y = 30.0;
    });
}

// ----- frames ---------------------------------------------------------------

/// Rounded dark card used by both steps.
pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(CARD_BG)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(18))
        .inner_margin(Margin::same(0))
        .shadow(Shadow {
            offset: [0, 12],
            blur: 32,
            spread: 0,
            color: Color32::from_black_alpha(110),
        })
}

/// Subtle inner panel (inline options, hints).
pub fn soft_panel() -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL_BG)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(13))
        .inner_margin(Margin::symmetric(12, 10))
}

/// Green-tinted status strip (AI voice active, virtual mic ready...).
pub fn accent_panel() -> egui::Frame {
    egui::Frame::new()
        .fill(accent_alpha(22))
        .stroke(Stroke::new(1.0, accent_alpha(70)))
        .corner_radius(CornerRadius::same(13))
        .inner_margin(Margin::symmetric(12, 10))
}

/// Amber-tinted warning strip.
pub fn warn_panel() -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(240, 182, 74, 22))
        .stroke(Stroke::new(1.0, Color32::from_rgba_unmultiplied(240, 182, 74, 70)))
        .corner_radius(CornerRadius::same(13))
        .inner_margin(Margin::symmetric(12, 10))
}

// ----- small labels / pills -------------------------------------------------

pub fn micro_label(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .font(semibold(11.0))
            .color(MUTED),
    );
}

/// Non-interactive pill label.
pub fn pill(ui: &mut Ui, text: &str, fg: Color32, bg: Color32, border: Color32) -> Response {
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(12, 6))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(RichText::new(text).font(semibold(12.0)).color(fg))
                    .selectable(false)
                    .wrap_mode(egui::TextWrapMode::Extend),
            );
        })
        .response
}

/// Small green value pill, e.g. `0 st`.
pub fn value_pill(ui: &mut Ui, text: &str) -> Response {
    pill(ui, text, ACCENT_TEXT, accent_alpha(30), accent_alpha(70))
}

/// Green "✓ text" / neutral status pill.
pub fn status_pill(ui: &mut Ui, text: &str, active: bool) -> Response {
    if active {
        pill(ui, text, ACCENT_TEXT, accent_alpha(26), accent_alpha(80))
    } else {
        pill(
            ui,
            text,
            Color32::from_rgb(203, 213, 222),
            Color32::from_rgb(27, 33, 41),
            LINE,
        )
    }
}

// ----- step header ----------------------------------------------------------

pub fn step_header(ui: &mut Ui, number: &str, title: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(25.0, 25.0), Sense::hover());
        let painter = ui.painter();
        painter.circle_filled(rect.center(), 12.5, Color32::from_rgb(58, 214, 136));
        painter.circle_filled(
            rect.center() - vec2(2.0, 3.0),
            9.0,
            Color32::from_rgba_unmultiplied(110, 240, 170, 70),
        );
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            number,
            semibold(12.5),
            Color32::from_rgb(5, 33, 15),
        );
        ui.add_space(3.0);
        ui.label(
            RichText::new(title)
                .font(semibold(15.5))
                .color(Color32::from_rgb(233, 239, 245)),
        );
    });
}

// ----- painter helpers ------------------------------------------------------

fn arc_points(center: Pos2, radius: f32, start: f32, end: f32, segments: usize) -> Vec<Pos2> {
    (0..=segments)
        .map(|i| {
            let t = start + (end - start) * i as f32 / segments as f32;
            pos2(center.x + radius * t.cos(), center.y + radius * t.sin())
        })
        .collect()
}

fn chevron(painter: &egui::Painter, center: Pos2, half_w: f32, half_h: f32, up: bool, stroke: Stroke) {
    let s = if up { -1.0 } else { 1.0 };
    painter.add(egui::Shape::line(
        vec![
            pos2(center.x - half_w, center.y - half_h * s),
            pos2(center.x, center.y + half_h * s),
            pos2(center.x + half_w, center.y - half_h * s),
        ],
        stroke,
    ));
}

pub fn draw_bolt(painter: &egui::Painter, left: f32, center_y: f32, color: Color32) {
    // Classic lightning bolt built from two overlapping triangles (a single
    // non-convex polygon would not tessellate reliably).
    let top = center_y - 6.4;
    let tri = |pts: [Pos2; 3]| egui::Shape::convex_polygon(pts.to_vec(), color, Stroke::NONE);
    let p = |x: f32, y: f32| pos2(left + x, top + y);
    painter.add(tri([p(5.5, 0.0), p(0.0, 7.4), p(4.2, 7.4)]));
    painter.add(tri([p(3.5, 12.8), p(9.0, 5.4), p(4.8, 5.4)]));
}

pub fn draw_check(painter: &egui::Painter, center: Pos2, color: Color32) {
    painter.add(egui::Shape::line(
        vec![
            pos2(center.x - 4.2, center.y + 0.2),
            pos2(center.x - 1.2, center.y + 3.0),
            pos2(center.x + 4.4, center.y - 3.0),
        ],
        Stroke::new(2.4, color),
    ));
}

pub fn draw_power(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(2.6, color);
    let gap = 0.62_f32;
    let start = -std::f32::consts::FRAC_PI_2 + gap;
    let pts = arc_points(
        center,
        7.4,
        start,
        start + 2.0 * std::f32::consts::PI - 2.0 * gap,
        28,
    );
    painter.add(egui::Shape::line(pts, stroke));
    painter.line_segment(
        [pos2(center.x, center.y - 11.0), pos2(center.x, center.y - 1.0)],
        stroke,
    );
}

fn shade(c: Color32, delta: i16) -> Color32 {
    let f = |v: u8| (v as i16 + delta).clamp(0, 255) as u8;
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// Vertical gradient inside a rounded rectangle, built from thin overlapping
/// bands so it works with the painter alone (no shader/gradient primitive).
fn vertical_gradient(
    painter: &egui::Painter,
    rect: Rect,
    radius: u8,
    top: Color32,
    bottom: Color32,
    steps: usize,
) {
    let steps = steps.max(2);
    let band_h = rect.height() / steps as f32;
    for i in 0..steps {
        let t = i as f32 / (steps - 1) as f32;
        let color = lerp_color(top, bottom, t);
        let y0 = rect.top() + band_h * i as f32;
        let is_last = i == steps - 1;
        // Overlap 1 px into the next band so anti-aliasing leaves no seams.
        let y1 = if is_last {
            rect.bottom()
        } else {
            (y0 + band_h + 1.0).min(rect.bottom())
        };
        let band = Rect::from_min_max(pos2(rect.left(), y0), pos2(rect.right(), y1));
        let cr = CornerRadius {
            nw: if i == 0 { radius } else { 0 },
            ne: if i == 0 { radius } else { 0 },
            sw: if is_last { radius } else { 0 },
            se: if is_last { radius } else { 0 },
        };
        painter.rect_filled(band, cr, color);
    }
}

// ----- buttons --------------------------------------------------------------

/// Ghost button with an amber bolt icon (e.g. "Latência mínima").
pub fn ghost_button(ui: &mut Ui, label: &str) -> Response {
    let font = semibold(12.5);
    let color = Color32::from_rgb(219, 227, 235);
    let text_galley = ui.painter().layout_no_wrap(label.to_owned(), font, color);
    let icon_w = 9.5;
    let gap = 7.0;
    let size = vec2(
        26.0 + icon_w + gap + text_galley.size().x,
        (text_galley.size().y + 15.0).max(34.0),
    );
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();
    let bg = if hovered {
        Color32::from_rgb(40, 49, 61)
    } else {
        Color32::from_rgb(29, 36, 45)
    };
    let border = if hovered { accent_alpha(120) } else { LINE_STRONG };
    painter.rect(
        rect,
        CornerRadius::same(11),
        bg,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    draw_bolt(painter, rect.left() + 13.0, rect.center().y, AMBER);
    painter.galley(
        pos2(
            rect.left() + 13.0 + icon_w + gap,
            rect.center().y - text_galley.size().y / 2.0,
        ),
        text_galley,
        color,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Preset / option chip (toggle style).
pub fn chip_button(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let font = semibold(13.5);
    let (fill, fill_hover, stroke, stroke_hover, color) = if selected {
        (
            Color32::from_rgb(30, 52, 43),
            Color32::from_rgb(36, 62, 51),
            accent_alpha(140),
            accent_alpha(190),
            ACCENT_TEXT,
        )
    } else {
        (
            Color32::from_rgb(29, 36, 45),
            Color32::from_rgb(37, 46, 57),
            LINE,
            LINE_STRONG,
            Color32::from_rgb(203, 212, 222),
        )
    };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, color);
    let size = vec2(galley.size().x + 28.0, 34.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(11),
        if hovered { fill_hover } else { fill },
        Stroke::new(1.0, if hovered { stroke_hover } else { stroke }),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        color,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Segmented tab with a small badge pill (`Efeitos de voz [rápido]`).
pub fn tab_button(ui: &mut Ui, width: f32, title: &str, badge: &str, active: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 42.0), Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();
    let cr = CornerRadius::same(11);
    if active {
        painter.rect(
            rect,
            cr,
            Color32::from_rgb(31, 46, 40),
            Stroke::new(1.0, accent_alpha(120)),
            StrokeKind::Inside,
        );
        let bar = Rect::from_min_size(
            pos2(rect.left() + 10.0, rect.bottom() - 3.2),
            vec2(rect.width() - 20.0, 2.6),
        );
        painter.rect_filled(bar, CornerRadius::same(2), ACCENT);
    } else if hovered {
        painter.rect(
            rect,
            cr,
            Color32::from_rgb(27, 33, 42),
            Stroke::new(1.0, LINE),
            StrokeKind::Inside,
        );
    }

    let title_color = if active {
        Color32::from_rgb(234, 255, 243)
    } else if hovered {
        TEXT
    } else {
        Color32::from_rgb(147, 160, 173)
    };
    let badge_color = if active {
        ACCENT_TEXT
    } else {
        Color32::from_rgb(155, 168, 181)
    };
    let title_galley = painter.layout_no_wrap(title.to_owned(), semibold(13.5), title_color);
    let badge_galley = painter.layout_no_wrap(badge.to_owned(), semibold(11.0), badge_color);
    let badge_size = vec2(badge_galley.size().x + 16.0, badge_galley.size().y + 3.0);
    let gap = 8.0;
    let total_w = title_galley.size().x + gap + badge_size.x;
    let start_x = rect.center().x - total_w / 2.0;
    let cy = rect.center().y - 0.5;
    let badge_rect = Rect::from_min_size(
        pos2(
            start_x + title_galley.size().x + gap,
            cy - badge_size.y / 2.0,
        ),
        badge_size,
    );
    painter.rect_filled(
        badge_rect,
        CornerRadius::same(9),
        if active {
            accent_alpha(44)
        } else {
            Color32::from_rgb(38, 45, 55)
        },
    );
    painter.galley(
        pos2(start_x, cy - title_galley.size().y / 2.0),
        title_galley,
        title_color,
    );
    painter.galley(
        pos2(
            badge_rect.center().x - badge_galley.size().x / 2.0,
            cy - badge_galley.size().y / 2.0,
        ),
        badge_galley,
        badge_color,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Select-looking field (used for the processing block dropdown).
pub fn select_field(ui: &mut Ui, width: f32, text: &str, open: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 40.0), Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();
    let bg = if hovered || open { FIELD_BG_HOVER } else { FIELD_BG };
    let border = if open || hovered {
        accent_alpha(130)
    } else {
        LINE_STRONG
    };
    painter.rect(
        rect,
        CornerRadius::same(11),
        bg,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    painter.text(
        pos2(rect.left() + 14.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        semibold(13.5),
        TEXT,
    );
    chevron(
        painter,
        pos2(rect.right() - 21.0, rect.center().y),
        4.5,
        2.2,
        open,
        Stroke::new(2.2, TEXT_2),
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Rich voice selector row: avatar initial, name + AI tag, meta line, chevron.
pub fn voice_field(
    ui: &mut Ui,
    width: f32,
    name: &str,
    meta: &str,
    tag: &str,
    open: bool,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 64.0), Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();
    let bg = if hovered || open {
        Color32::from_rgb(33, 42, 53)
    } else {
        Color32::from_rgb(29, 36, 46)
    };
    let border = if hovered || open {
        accent_alpha(120)
    } else {
        LINE_STRONG
    };
    painter.rect(
        rect,
        CornerRadius::same(14),
        bg,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );

    // Avatar with the initial of the voice id (after "—" when present).
    let avatar = pos2(rect.left() + 16.0 + 20.0, rect.center().y);
    painter.circle_filled(avatar, 20.0, Color32::from_rgb(43, 55, 66));
    painter.circle_stroke(avatar, 20.0, Stroke::new(1.0, white_alpha(30)));
    let initial: String = name
        .split('—')
        .nth(1)
        .unwrap_or(name)
        .trim()
        .chars()
        .find(|c| c.is_alphanumeric())
        .unwrap_or('?')
        .to_uppercase()
        .collect();
    painter.text(
        avatar,
        Align2::CENTER_CENTER,
        initial,
        semibold(15.0),
        Color32::from_rgb(214, 245, 229),
    );

    let tx = rect.left() + 16.0 + 40.0 + 13.0;
    let name_cy = rect.center().y - 9.5;
    let name_galley = painter.layout_no_wrap(name.to_owned(), semibold(14.5), TEXT);
    let name_w = name_galley.size().x;
    painter.galley(
        pos2(tx, name_cy - name_galley.size().y / 2.0),
        name_galley,
        TEXT,
    );
    if !tag.is_empty() {
        let tag_galley = painter.layout_no_wrap(tag.to_owned(), semibold(10.5), ACCENT_TEXT);
        let tag_size = vec2(tag_galley.size().x + 12.0, tag_galley.size().y + 3.0);
        let tag_rect =
            Rect::from_min_size(pos2(tx + name_w + 8.0, name_cy - tag_size.y / 2.0), tag_size);
        painter.rect(
            tag_rect,
            CornerRadius::same(6),
            accent_alpha(36),
            Stroke::new(1.0, accent_alpha(66)),
            StrokeKind::Inside,
        );
        painter.galley(
            pos2(
                tag_rect.center().x - tag_galley.size().x / 2.0,
                tag_rect.center().y - tag_galley.size().y / 2.0,
            ),
            tag_galley,
            ACCENT_TEXT,
        );
    }
    let meta_galley = painter.layout_no_wrap(meta.to_owned(), regular(12.0), TEXT_2);
    painter.galley(
        pos2(tx, rect.center().y + 11.0 - meta_galley.size().y / 2.0),
        meta_galley,
        TEXT_2,
    );
    chevron(
        painter,
        pos2(rect.right() - 23.0, rect.center().y),
        4.5,
        2.2,
        open,
        Stroke::new(2.2, Color32::from_rgb(139, 152, 165)),
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

// ----- output cards ---------------------------------------------------------

#[derive(Clone, Copy)]
pub enum CardIcon {
    Headphones,
    Mic,
}

pub struct OutputCard<'a> {
    pub icon: CardIcon,
    pub title: &'a str,
    /// Pre-wrapped rich text for the description (see [`fmt`]).
    pub desc: LayoutJob,
    pub selected: bool,
    pub enabled: bool,
}

fn draw_card_icon(painter: &egui::Painter, icon: CardIcon, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.8, color);
    match icon {
        CardIcon::Headphones => {
            let pts = arc_points(
                pos2(c.x, c.y - 1.0),
                8.2,
                std::f32::consts::PI,
                2.0 * std::f32::consts::PI,
                20,
            );
            painter.add(egui::Shape::line(pts, stroke));
            let left = Rect::from_min_size(pos2(c.x - 10.5, c.y - 2.0), vec2(5.0, 8.6));
            let right = Rect::from_min_size(pos2(c.x + 5.5, c.y - 2.0), vec2(5.0, 8.6));
            painter.rect(left, CornerRadius::same(2), Color32::TRANSPARENT, stroke, StrokeKind::Inside);
            painter.rect(right, CornerRadius::same(2), Color32::TRANSPARENT, stroke, StrokeKind::Inside);
        }
        CardIcon::Mic => {
            let capsule = Rect::from_center_size(pos2(c.x, c.y - 3.5), vec2(6.2, 11.0));
            painter.rect(
                capsule,
                CornerRadius::same(3),
                Color32::TRANSPARENT,
                stroke,
                StrokeKind::Inside,
            );
            let pts = arc_points(pos2(c.x, c.y - 2.0), 6.6, 0.0, std::f32::consts::PI, 16);
            painter.add(egui::Shape::line(pts, stroke));
            painter.line_segment([pos2(c.x, c.y + 4.6), pos2(c.x, c.y + 8.2)], stroke);
            painter.line_segment([pos2(c.x - 3.6, c.y + 8.2), pos2(c.x + 3.6, c.y + 8.2)], stroke);
        }
    }
}

/// Radio-style output card used in step 2.
pub fn output_card(ui: &mut Ui, size: Vec2, card: OutputCard<'_>) -> Response {
    let sense = if card.enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let hovered = card.enabled && resp.hovered();
    let painter = ui.painter();
    let cr = CornerRadius::same(18);

    let (bg, border, title_color, icon_fg, icon_bg, icon_border) = if card.selected {
        (
            Color32::from_rgb(21, 36, 30),
            accent_alpha(140),
            TEXT,
            ACCENT_TEXT,
            accent_alpha(36),
            accent_alpha(88),
        )
    } else if !card.enabled {
        (
            Color32::from_rgb(21, 25, 31),
            LINE,
            MUTED,
            MUTED,
            white_alpha(8),
            LINE,
        )
    } else if hovered {
        (
            Color32::from_rgb(26, 33, 42),
            LINE_STRONG,
            TEXT,
            TEXT_SOFT,
            white_alpha(14),
            LINE_STRONG,
        )
    } else {
        (CARD_BG, LINE, TEXT, TEXT_SOFT, white_alpha(12), LINE)
    };

    if card.selected {
        painter.rect_stroke(
            rect.expand(1.5),
            CornerRadius::same(19),
            Stroke::new(1.0, accent_alpha(38)),
            StrokeKind::Outside,
        );
    }
    painter.rect(rect, cr, bg, Stroke::new(1.0, border), StrokeKind::Inside);

    // Icon tile.
    let tile = Rect::from_min_size(pos2(rect.left() + 16.0, rect.top() + 15.0), vec2(38.0, 38.0));
    painter.rect(
        tile,
        CornerRadius::same(11),
        icon_bg,
        Stroke::new(1.0, icon_border),
        StrokeKind::Inside,
    );
    draw_card_icon(painter, card.icon, tile.center(), icon_fg);

    // Radio button.
    let rc = pos2(rect.right() - 25.5, rect.top() + 34.0);
    if card.selected {
        painter.circle_filled(rc, 12.0, accent_alpha(30));
        painter.circle_stroke(rc, 8.5, Stroke::new(2.0, ACCENT));
        painter.circle_filled(rc, 4.2, ACCENT);
    } else {
        painter.circle_stroke(
            rc,
            8.5,
            Stroke::new(2.0, Color32::from_rgb(76, 88, 102)),
        );
    }

    // Title and description.
    let pad = 16.0;
    let inner_w = (rect.width() - pad * 2.0).max(40.0);
    let title_galley = painter.layout(card.title.to_owned(), semibold(14.0), title_color, inner_w);
    let title_pos = pos2(rect.left() + pad, rect.top() + 15.0 + 38.0 + 12.0);
    let title_h = title_galley.size().y;
    painter.galley(title_pos, title_galley, title_color);

    let desc_galley = painter.layout_job(card.desc);
    let desc_y = (rect.bottom() - 15.0 - desc_galley.size().y)
        .max(title_pos.y + title_h + 4.0);
    painter.galley(pos2(rect.left() + pad, desc_y), desc_galley, TEXT_2);

    if card.enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

// ----- primary action -------------------------------------------------------

/// Big rounded gradient button: green to start, red to stop.
pub fn primary_button(ui: &mut Ui, label: &str, running: bool, enabled: bool) -> Response {
    let width = ui.available_width();
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 58.0), sense);
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let delta = if pressed {
        -10
    } else if hovered {
        9
    } else {
        0
    };
    let (top, bottom, glow) = if running {
        (
            Color32::from_rgb(226, 108, 108),
            Color32::from_rgb(166, 60, 60),
            Color32::from_rgba_unmultiplied(214, 90, 90, 22),
        )
    } else {
        (
            Color32::from_rgb(64, 221, 140),
            Color32::from_rgb(30, 156, 90),
            Color32::from_rgba_unmultiplied(56, 216, 134, 26),
        )
    };
    let painter = ui.painter();
    let cr = CornerRadius::same(16);
    painter.rect_filled(rect.expand(3.0), CornerRadius::same(19), glow);
    vertical_gradient(painter, rect, 16, shade(top, delta), shade(bottom, delta), 10);
    painter.rect_stroke(
        rect,
        cr,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 46)),
        StrokeKind::Inside,
    );

    let text_color = if enabled {
        Color32::WHITE
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 150)
    };
    let galley = painter.layout_no_wrap(label.to_owned(), semibold(19.0), text_color);
    let icon_w = 22.0;
    let gap = 12.0;
    let total = icon_w + gap + galley.size().x;
    let start_x = rect.center().x - total / 2.0;
    draw_power(
        painter,
        pos2(start_x + icon_w / 2.0, rect.center().y - 0.5),
        text_color,
    );
    painter.galley(
        pos2(
            start_x + icon_w + gap,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        text_color,
    );
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

// ----- aligned rows ---------------------------------------------------------

/// Horizontal gap between the columns of an aligned row.
pub const ROW_GAP: f32 = 12.0;
/// Width of the right-aligned value column.
pub const ROW_VALUE_W: f32 = 74.0;
/// Fixed height of a standard aligned slider row (label, rail and value pill
/// all share the row's centre y).
pub const ROW_H: f32 = 32.0;
/// Fixed height of the row that holds the processing block selector.
pub const ROW_H_BLOCK: f32 = 40.0;
const ROW_LABEL_MIN: f32 = 210.0;
const ROW_LABEL_MAX: f32 = 240.0;

/// Column widths of the shared label / control / value row grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowColumns {
    pub label: f32,
    pub control: f32,
    pub value: f32,
}

/// Rects of one aligned row: the whole row and its three column rects.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowRects {
    pub row: Rect,
    pub label: Rect,
    pub control: Rect,
    pub value: Rect,
}

/// Computes the shared row grid for the available `total` width so every row
/// keeps the same column x positions and widths in both languages.
pub fn row_columns(total: f32) -> RowColumns {
    let label = (total * 0.38)
        .clamp(ROW_LABEL_MIN, ROW_LABEL_MAX)
        .min(total * 0.5);
    let value = ROW_VALUE_W.min(total * 0.2);
    let control = (total - label - value - ROW_GAP * 2.0).max(40.0);
    RowColumns {
        label,
        control,
        value,
    }
}

/// Computes the aligned row rects for a row of `height` placed at the top of
/// `available`. All three columns have the same height and centre y, and the
/// column x positions depend only on `available`, never on the row's content.
pub fn row_rects(available: Rect, height: f32) -> RowRects {
    let cols = row_columns(available.width());
    let top = available.top();
    let row = Rect::from_min_size(available.min, vec2(available.width(), height));
    let label = Rect::from_min_size(available.min, vec2(cols.label, height));
    let control = Rect::from_min_size(
        pos2(label.right() + ROW_GAP, top),
        vec2(cols.control, height),
    );
    let value = Rect::from_min_size(
        pos2(control.right() + ROW_GAP, top),
        vec2(cols.value, height),
    );
    RowRects {
        row,
        label,
        control,
        value,
    }
}

/// Plain left-aligned label used in the label column of an aligned row.
pub fn row_label(ui: &mut Ui, text: &str) -> Response {
    ui.add(
        egui::Label::new(RichText::new(text).font(regular(12.5)).color(TEXT_SOFT))
            .selectable(false)
            .wrap_mode(egui::TextWrapMode::Extend),
    )
}

/// Shared implementation of an aligned row: allocates a fixed-height row and
/// lays out separate child UIs for the label, control and value columns at the
/// prepended rects, so all three are centred on the same y and the columns keep
/// the same x positions and widths in every row.
fn column_row<R>(
    ui: &mut Ui,
    height: f32,
    add_label: impl FnOnce(&mut Ui),
    add_control: impl FnOnce(&mut Ui, f32) -> R,
    add_value: impl FnOnce(&mut Ui),
) -> R {
    let width = ui.available_width();
    let (row_rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let rects = row_rects(row_rect, height);

    let mut label_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rects.label)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    add_label(&mut label_ui);

    let control_w = rects.control.width();
    let mut control_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rects.control)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    control_ui.spacing_mut().slider_width = control_w;
    let out = add_control(&mut control_ui, control_w);

    let mut value_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rects.value)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    add_value(&mut value_ui);

    out
}

/// One row in the shared three-column grid at the standard [`ROW_H`] height:
/// label column, control column (receives its width) and a right-aligned value
/// column.
pub fn three_column_row<R>(
    ui: &mut Ui,
    add_label: impl FnOnce(&mut Ui),
    add_control: impl FnOnce(&mut Ui, f32) -> R,
    add_value: impl FnOnce(&mut Ui),
) -> R {
    column_row(ui, ROW_H, add_label, add_control, add_value)
}

/// Like [`three_column_row`], with a custom fixed row height (e.g.
/// [`ROW_H_BLOCK`] for the taller processing block selector).
pub fn three_column_row_sized<R>(
    ui: &mut Ui,
    height: f32,
    add_label: impl FnOnce(&mut Ui),
    add_control: impl FnOnce(&mut Ui, f32) -> R,
    add_value: impl FnOnce(&mut Ui),
) -> R {
    column_row(ui, height, add_label, add_control, add_value)
}

/// Shared slider row: label column, slider column and a right-aligned value
/// pill, with identical column positions and one centre y in every row.
pub fn slider_row(
    ui: &mut Ui,
    label: &str,
    value: &str,
    add_slider: impl FnOnce(&mut Ui, f32) -> Response,
) -> Response {
    three_column_row(
        ui,
        |ui| {
            row_label(ui, label);
        },
        add_slider,
        |ui| {
            value_pill(ui, value);
        },
    )
}

/// Full-width collapsible section header with a muted summary on the right
/// (e.g. the current processing block size).
pub fn collapsible_header(ui: &mut Ui, title: &str, summary: &str, open: bool) -> Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 38.0), Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();
    let bg = if hovered {
        Color32::from_rgb(21, 27, 34)
    } else {
        TAB_BG
    };
    let border = if hovered { LINE_STRONG } else { LINE };
    painter.rect(
        rect,
        CornerRadius::same(11),
        bg,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    let cy = rect.center().y;
    let cx = rect.left() + 15.0;
    let stroke = Stroke::new(2.0, Color32::from_rgb(139, 152, 165));
    if open {
        painter.add(egui::Shape::line(
            vec![
                pos2(cx - 4.0, cy - 1.8),
                pos2(cx, cy + 2.2),
                pos2(cx + 4.0, cy - 1.8),
            ],
            stroke,
        ));
    } else {
        painter.add(egui::Shape::line(
            vec![
                pos2(cx - 1.8, cy - 4.0),
                pos2(cx + 2.2, cy),
                pos2(cx - 1.8, cy + 4.0),
            ],
            stroke,
        ));
    }
    let title_color = if hovered { TEXT } else { TEXT_SOFT };
    let title_galley = painter.layout_no_wrap(title.to_owned(), semibold(13.0), title_color);
    painter.galley(
        pos2(rect.left() + 28.0, cy - title_galley.size().y / 2.0),
        title_galley,
        title_color,
    );
    if !summary.is_empty() {
        let summary_galley = painter.layout_no_wrap(summary.to_owned(), regular(12.0), MUTED);
        painter.galley(
            pos2(
                rect.right() - 14.0 - summary_galley.size().x,
                cy - summary_galley.size().y / 2.0,
            ),
            summary_galley,
            MUTED,
        );
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

// ----- footer ---------------------------------------------------------------

/// Collapsible "Avançado e diagnóstico" toggle row.
pub fn advanced_toggle(ui: &mut Ui, lang: Lang, open: bool) -> Response {
    let main_galley = ui.painter().layout_no_wrap(
        lang.t("Advanced & diagnostics", "Avançado e diagnóstico")
            .to_owned(),
        semibold(12.5),
        Color32::from_rgb(195, 205, 215),
    );
    let sub_galley = ui.painter().layout_no_wrap(
        lang.t(
            "  — devices, latency, tests",
            "  — dispositivos, latência, testes",
        )
        .to_owned(),
        regular(12.5),
        MUTED,
    );
    let size = vec2(
        14.0 + main_galley.size().x + sub_galley.size().x,
        main_galley.size().y.max(sub_galley.size().y),
    );
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter();
    let color = if resp.hovered() { TEXT } else { Color32::from_rgb(195, 205, 215) };
    let cy = rect.center().y;
    let c = pos2(rect.left() + 4.0, cy);
    if open {
        painter.add(egui::Shape::line(
            vec![pos2(c.x - 4.0, cy - 1.5), pos2(c.x, cy + 2.5), pos2(c.x + 4.0, cy - 1.5)],
            Stroke::new(2.0, Color32::from_rgb(139, 152, 165)),
        ));
    } else {
        painter.add(egui::Shape::line(
            vec![pos2(c.x - 1.5, cy - 4.0), pos2(c.x + 2.5, cy), pos2(c.x - 1.5, cy + 4.0)],
            Stroke::new(2.0, Color32::from_rgb(139, 152, 165)),
        ));
    }
    let main_w = main_galley.size().x;
    let text_x = rect.left() + 14.0;
    painter.galley(pos2(text_x, cy - main_galley.size().y / 2.0), main_galley, color);
    painter.galley(
        pos2(text_x + main_w, cy - sub_galley.size().y / 2.0),
        sub_galley,
        MUTED,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Right-aligned global shortcut hint with key caps.
pub fn shortcuts_job(lang: Lang) -> LayoutJob {
    let mut job = LayoutJob::default();
    let kbd = TextFormat {
        font_id: semibold(10.5),
        color: Color32::from_rgb(170, 182, 195),
        background: Color32::from_rgb(37, 45, 56),
        ..Default::default()
    };
    let plain = fmt(regular(11.5), MUTED);
    job.append(" Ctrl+Alt+1…8 ", 0.0, kbd.clone());
    job.append(" presets  ", 5.0, plain.clone());
    job.append(" Ctrl+Alt+V ", 0.0, kbd.clone());
    job.append(lang.t(" on/off  ", " ligar/desligar  "), 5.0, plain.clone());
    job.append(" Ctrl+Alt+M ", 0.0, kbd);
    job.append(lang.t(" mute", " mudo"), 5.0, plain);
    job
}

/// Compact `EN | PT` language toggle. Returns the newly selected language code
/// (`"en"` or `"pt"`) when the user clicks the inactive segment.
pub fn lang_toggle(ui: &mut Ui, current: &str) -> Option<&'static str> {
    let mut clicked = None;
    egui::Frame::new()
        .fill(Color32::from_rgb(23, 29, 37))
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.horizontal(|ui| {
                for (code, label) in [("en", "EN"), ("pt", "PT")] {
                    let active = current == code;
                    let (rect, resp) = ui.allocate_exact_size(vec2(32.0, 24.0), Sense::click());
                    let painter = ui.painter();
                    if active {
                        painter.rect(
                            rect,
                            CornerRadius::same(8),
                            accent_alpha(44),
                            Stroke::new(1.0, accent_alpha(120)),
                            StrokeKind::Inside,
                        );
                    } else if resp.hovered() {
                        painter.rect_filled(rect, CornerRadius::same(8), white_alpha(16));
                    }
                    painter.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        label,
                        semibold(11.0),
                        if active { ACCENT_TEXT } else { TEXT_2 },
                    );
                    if resp.clicked() && !active {
                        clicked = Some(code);
                    }
                    resp.on_hover_cursor(CursorIcon::PointingHand);
                }
            });
        });
    clicked
}

/// Helper to keep the rich-text layout building terse in `main.rs`.
pub fn desc_job(max_width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = max_width;
    job
}

/// Paints a one-line icon (check mark) followed by text, e.g. status lines.
pub fn check_line(ui: &mut Ui, text: &str, color: Color32) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(14.0, 18.0), Sense::hover());
        draw_check(ui.painter(), rect.center(), color);
        ui.add_space(-2.0);
        ui.add(
            egui::Label::new(RichText::new(text).font(semibold(12.0)).color(color))
                .selectable(false)
                .wrap_mode(egui::TextWrapMode::Extend),
        );
    });
}

/// Thin horizontal divider (1 px) spanning the available width.
pub fn divider(ui: &mut Ui) {
    ui.add_space(2.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, LINE);
    ui.add_space(2.0);
}

/// Small grey helper text (explicit color so it matches the palette).
pub fn hint_text(ui: &mut Ui, text: &str) {
    ui.add(
        egui::Label::new(RichText::new(text).font(regular(12.0)).color(TEXT_2))
            .selectable(false)
            .wrap_mode(egui::TextWrapMode::Wrap),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligned_rows_share_center_y_and_column_x() {
        for width in [540.0_f32, 566.0, 786.0] {
            let left = 57.0;
            let rows = [
                row_rects(
                    Rect::from_min_size(pos2(left, 100.0), vec2(width, ROW_H)),
                    ROW_H,
                ),
                row_rects(
                    Rect::from_min_size(pos2(left, 140.0), vec2(width, ROW_H)),
                    ROW_H,
                ),
                row_rects(
                    Rect::from_min_size(pos2(left, 180.0), vec2(width, ROW_H_BLOCK)),
                    ROW_H_BLOCK,
                ),
            ];
            for row in rows {
                // Label, control and value all sit on the row's centre line.
                let center_y = row.row.center().y;
                assert!((row.label.center().y - center_y).abs() < 1e-4);
                assert!((row.control.center().y - center_y).abs() < 1e-4);
                assert!((row.value.center().y - center_y).abs() < 1e-4);
                assert!((row.label.center().y - row.control.center().y).abs() < 1e-4);
                assert!((row.control.center().y - row.value.center().y).abs() < 1e-4);
                // Columns are separated by the shared gap and stay inside the row.
                assert!((row.label.right() + ROW_GAP - row.control.left()).abs() < 1e-4);
                assert!((row.control.right() + ROW_GAP - row.value.left()).abs() < 1e-4);
                assert!(row.value.right() <= row.row.right() + 1e-4);
            }
            // Every row (slider or block selector) has the same column x and width.
            for row in &rows[1..] {
                assert!((row.label.left() - rows[0].label.left()).abs() < 1e-4);
                assert!((row.label.width() - rows[0].label.width()).abs() < 1e-4);
                assert!((row.control.left() - rows[0].control.left()).abs() < 1e-4);
                assert!((row.control.width() - rows[0].control.width()).abs() < 1e-4);
                assert!((row.value.left() - rows[0].value.left()).abs() < 1e-4);
                assert!((row.value.width() - rows[0].value.width()).abs() < 1e-4);
            }
        }
    }
}
