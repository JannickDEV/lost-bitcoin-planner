//! Visual theme: an industrial "scrapyard blueprint" look - gunmetal panels, Bitcoin-orange
//! accents, hazard stripes and a blueprint deck. Also small reusable widgets.

use eframe::egui::{
    self, epaint::Mesh, Color32, CornerRadius, FontFamily, FontId, Margin, Pos2, Rect, Response,
    RichText, Sense, Shadow, Stroke, Ui, Vec2,
};
use std::sync::Arc;

// Surfaces
pub const BG: Color32 = Color32::from_rgb(13, 16, 20);
pub const PANEL: Color32 = Color32::from_rgb(20, 24, 30);
pub const CARD: Color32 = Color32::from_rgb(27, 32, 40);
pub const CARD_HI: Color32 = Color32::from_rgb(36, 43, 53);
pub const BORDER: Color32 = Color32::from_rgb(48, 57, 70);
pub const INPUT: Color32 = Color32::from_rgb(14, 17, 22);
// Text
pub const TEXT: Color32 = Color32::from_rgb(230, 234, 240);
pub const MUTED: Color32 = Color32::from_rgb(150, 160, 175);
pub const FAINT: Color32 = Color32::from_rgb(100, 110, 125);
// Accents
pub const BTC: Color32 = Color32::from_rgb(247, 147, 26);
pub const AMBER: Color32 = Color32::from_rgb(255, 196, 60);
pub const RUST: Color32 = Color32::from_rgb(214, 96, 52);
pub const OK: Color32 = Color32::from_rgb(52, 199, 150);
pub const BAD: Color32 = Color32::from_rgb(240, 80, 80);
pub const STEEL: Color32 = Color32::from_rgb(120, 150, 180);
// Blueprint deck
pub const BP_BG: Color32 = Color32::from_rgb(12, 28, 44);
pub const BP_OPEN: Color32 = Color32::from_rgb(16, 38, 60);
pub const BP_LINE: Color32 = Color32::from_rgb(28, 58, 88);
pub const BP_LINE_HI: Color32 = Color32::from_rgb(40, 80, 118);

pub fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

pub fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// Utilisation colour: teal (idle) -> amber -> red (saturated).
pub fn heat(u: f32) -> Color32 {
    if u < 0.75 {
        lerp(OK, AMBER, u / 0.75)
    } else {
        lerp(AMBER, BAD, (u - 0.75) / 0.25)
    }
}

/// Load system UI fonts when available (Segoe UI on Windows), else keep egui's defaults.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut ok = |name: &str, path: &str| -> bool {
        match std::fs::read(path) {
            Ok(b) => {
                fonts
                    .font_data
                    .insert(name.to_owned(), Arc::new(egui::FontData::from_owned(b)));
                true
            }
            Err(_) => false,
        }
    };
    let ui = ok("ui", "C:/Windows/Fonts/segoeui.ttf");
    let sb = ok("ui-bold", "C:/Windows/Fonts/seguisb.ttf");
    let mono = ok("mono", "C:/Windows/Fonts/consola.ttf");
    if ui {
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "ui".to_owned());
    }
    if mono {
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "mono".to_owned());
    }
    let prop = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let b = fonts
        .families
        .entry(FontFamily::Name("bold".into()))
        .or_default();
    if sb {
        b.push("ui-bold".to_owned());
    }
    b.extend(prop);
    ctx.set_fonts(fonts);
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);
    let mut style = (*ctx.style()).clone();
    use egui::TextStyle::*;
    style.text_styles = [
        (Heading, bold(19.0)),
        (Body, FontId::proportional(14.0)),
        (Button, FontId::proportional(13.5)),
        (Small, FontId::proportional(11.5)),
        (Monospace, FontId::monospace(13.0)),
    ]
    .into();
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(10.0, 4.0);
    style.spacing.interact_size.y = 24.0;
    style.spacing.slider_width = 140.0;
    style.spacing.scroll.bar_width = 6.0;
    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = CARD;
    v.extreme_bg_color = INPUT;
    v.faint_bg_color = CARD_HI;
    v.code_bg_color = INPUT;
    v.override_text_color = Some(TEXT);
    v.hyperlink_color = BTC;
    v.selection.bg_fill = alpha(BTC, 120);
    v.selection.stroke = Stroke::new(1.0_f32, BTC);
    v.window_corner_radius = CornerRadius::same(6);
    v.menu_corner_radius = CornerRadius::same(6);
    v.window_stroke = Stroke::new(1.0_f32, BORDER);
    v.window_shadow = Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_black_alpha(140),
    };
    v.popup_shadow = v.window_shadow;
    let r = CornerRadius::same(4);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = CARD;
    w.noninteractive.weak_bg_fill = CARD;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    w.noninteractive.corner_radius = r;
    w.inactive.bg_fill = CARD_HI;
    w.inactive.weak_bg_fill = CARD_HI;
    w.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    w.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    w.inactive.corner_radius = r;
    w.hovered.bg_fill = Color32::from_rgb(46, 55, 68);
    w.hovered.weak_bg_fill = Color32::from_rgb(46, 55, 68);
    w.hovered.bg_stroke = Stroke::new(1.0_f32, alpha(BTC, 170));
    w.hovered.fg_stroke = Stroke::new(1.5_f32, TEXT);
    w.hovered.corner_radius = r;
    w.active.bg_fill = Color32::from_rgb(70, 52, 30);
    w.active.weak_bg_fill = Color32::from_rgb(70, 52, 30);
    w.active.bg_stroke = Stroke::new(1.0_f32, BTC);
    w.active.fg_stroke = Stroke::new(1.5_f32, TEXT);
    w.active.corner_radius = r;
    w.open = w.active;
    ctx.set_style(style);
}

/// Card container with a thin steel border.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::NONE
        .fill(CARD)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Section header: orange tick + spaced uppercase label.
pub fn section(ui: &mut Ui, title: &str) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::new(4.0, 14.0), Sense::hover());
        ui.painter().rect_filled(r, 1.0, BTC);
        let spaced: String = title
            .to_uppercase()
            .chars()
            .flat_map(|c| [c, '\u{200A}'])
            .collect();
        ui.label(RichText::new(spaced).font(bold(12.0)).color(MUTED));
    });
    ui.add_space(4.0);
}

/// Diagonal hazard stripes inside `r`.
pub fn hazard(p: &egui::Painter, r: Rect, a: Color32, b: Color32, w: f32) {
    p.rect_filled(r, 0.0, b);
    let clip = p.with_clip_rect(r.intersect(p.clip_rect()));
    let h = r.height();
    let mut x = r.min.x - h;
    while x < r.max.x {
        let pts = vec![
            Pos2::new(x, r.max.y),
            Pos2::new(x + w, r.max.y),
            Pos2::new(x + w + h, r.min.y),
            Pos2::new(x + h, r.min.y),
        ];
        clip.add(egui::Shape::convex_polygon(pts, a, Stroke::NONE));
        x += w * 2.0;
    }
}

/// Horizontal gradient fill of a rect (no rounding).
pub fn gradient_rect(p: &egui::Painter, r: Rect, left: Color32, right: Color32) {
    let mut m = Mesh::default();
    m.colored_vertex(r.left_top(), left);
    m.colored_vertex(r.right_top(), right);
    m.colored_vertex(r.right_bottom(), right);
    m.colored_vertex(r.left_bottom(), left);
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(egui::Shape::mesh(m));
}

/// App logo: an orange hex nut with a 3x3 factory grid.
pub fn logo(ui: &mut Ui, size: f32) -> Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    let c = r.center();
    let hex = |rad: f32| -> Vec<Pos2> {
        (0..6)
            .map(|i| {
                let a = std::f32::consts::PI / 3.0 * i as f32 + std::f32::consts::PI / 6.0;
                Pos2::new(c.x + rad * a.cos(), c.y + rad * a.sin())
            })
            .collect()
    };
    p.add(egui::Shape::convex_polygon(
        hex(size * 0.5),
        BTC,
        Stroke::NONE,
    ));
    p.add(egui::Shape::convex_polygon(
        hex(size * 0.42),
        lerp(BTC, AMBER, 0.35),
        Stroke::NONE,
    ));
    let cell = size * 0.15;
    for y in -1..=1 {
        for x in -1..=1 {
            let q = Rect::from_center_size(
                Pos2::new(c.x + x as f32 * cell * 1.15, c.y + y as f32 * cell * 1.15),
                Vec2::splat(cell * 0.9),
            );
            p.rect_filled(q, 1.5, if (x, y) == (0, 0) { Color32::WHITE } else { BG });
        }
    }
    resp
}

/// KPI tile: label, big value, optional sub line; coloured left edge.
pub fn tile(ui: &mut Ui, label: &str, value: &str, sub: &str, accent: Color32, width: f32) {
    let resp = egui::Frame::NONE
        .fill(CARD)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin {
            left: 14,
            right: 10,
            top: 9,
            bottom: 9,
        })
        .show(ui, |ui| {
            ui.set_width(width - 24.0);
            ui.set_min_height(56.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(label.to_uppercase()).size(10.5).color(MUTED));
                ui.label(RichText::new(value).font(bold(21.0)).color(TEXT));
                if !sub.is_empty() {
                    ui.add(egui::Label::new(RichText::new(sub).size(11.0).color(FAINT)).truncate());
                }
            });
        })
        .response;
    let r = resp.rect;
    ui.painter().rect_filled(
        Rect::from_min_max(
            Pos2::new(r.min.x + 1.0, r.min.y + 8.0),
            Pos2::new(r.min.x + 4.0, r.max.y - 8.0),
        ),
        CornerRadius::same(1),
        accent,
    );
}

/// Horizontal meter bar (0..1) coloured by `heat`.
pub fn meter(ui: &mut Ui, v: f32, width: f32) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(width, 8.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(3), INPUT);
    let v = v.clamp(0.0, 1.0);
    if v > 0.0 {
        let f = Rect::from_min_size(r.min, Vec2::new(r.width() * v, r.height()));
        p.rect_filled(f, CornerRadius::same(3), heat(v));
    }
}

/// Secondary (outlined) button.
pub fn secondary(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let b =
        egui::Button::new(
            RichText::new(text)
                .size(13.5)
                .color(if enabled { TEXT } else { FAINT }),
        )
        .fill(CARD_HI)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(CornerRadius::same(4))
        .min_size(Vec2::new(0.0, 32.0));
    ui.add_enabled(enabled, b)
}

/// Small status pill.
pub fn pill(ui: &mut Ui, text: &str, fg: Color32) -> Response {
    egui::Frame::NONE
        .fill(alpha(fg, 28))
        .stroke(Stroke::new(1.0_f32, alpha(fg, 90)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin {
            left: 8,
            right: 8,
            top: 1,
            bottom: 1,
        })
        .show(ui, |ui| ui.label(RichText::new(text).size(11.5).color(fg)))
        .response
}

/// Primary action button (solid Bitcoin orange).
pub fn primary(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let b = egui::Button::new(RichText::new(text).font(bold(14.0)).color(if enabled {
        Color32::from_rgb(25, 18, 8)
    } else {
        FAINT
    }))
    .fill(if enabled { BTC } else { CARD_HI })
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(4))
    .min_size(Vec2::new(110.0, 32.0));
    let r = ui.add_enabled(enabled, b);
    if enabled {
        r.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        r
    }
}

/// Segmented control (tabs).
pub fn segmented<T: PartialEq + Copy>(
    ui: &mut Ui,
    value: &mut T,
    options: &[(T, &str, bool)],
) -> bool {
    let mut changed = false;
    egui::Frame::NONE
        .fill(INPUT)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (v, label, enabled) in options {
                    let sel = *value == *v;
                    let txt = RichText::new(*label).size(12.5).color(if sel {
                        Color32::from_rgb(25, 18, 8)
                    } else {
                        MUTED
                    });
                    let b = egui::Button::new(txt)
                        .fill(if sel { BTC } else { Color32::TRANSPARENT })
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(4));
                    if ui.add_enabled(*enabled, b).clicked() && !sel {
                        *value = *v;
                        changed = true;
                    }
                }
            });
        });
    changed
}
