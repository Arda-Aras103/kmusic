use crate::theme::{ACCENT, HOVER, RED, TEXT, TEXT_DIM};
use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2};

/// Draws a crisp vector Thumbs-Up button (YouTube Music style).
pub fn thumb_up_button(ui: &mut egui::Ui, active: bool, tooltip: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(26.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.hovered() {
        ui.painter()
            .circle_filled(rect.center(), 12.0, HOVER.gamma_multiply(0.5));
    }
    let col = if active {
        ACCENT
    } else if resp.hovered() {
        TEXT
    } else {
        TEXT_DIM
    };
    draw_thumb_glyph(ui.painter(), rect.center(), true, active, col);
    resp.on_hover_text(tooltip).clicked()
}

/// Draws a crisp vector Thumbs-Down button (YouTube Music style).
pub fn thumb_down_button(ui: &mut egui::Ui, active: bool, tooltip: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(26.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.hovered() {
        ui.painter()
            .circle_filled(rect.center(), 12.0, HOVER.gamma_multiply(0.5));
    }
    let col = if active {
        RED
    } else if resp.hovered() {
        TEXT
    } else {
        TEXT_DIM
    };
    draw_thumb_glyph(ui.painter(), rect.center(), false, active, col);
    resp.on_hover_text(tooltip).clicked()
}

pub fn draw_thumb_glyph(
    p: &egui::Painter,
    c: Pos2,
    up: bool,
    filled: bool,
    color: Color32,
) {
    let s = if up { 1.0_f32 } else { -1.0_f32 };
    // Wrist cuff on the left
    let cuff = Rect::from_min_max(
        Pos2::new(c.x - 6.5, c.y - 1.5 * s).min(Pos2::new(c.x - 4.0, c.y + 5.5 * s)),
        Pos2::new(c.x - 6.5, c.y - 1.5 * s).max(Pos2::new(c.x - 4.0, c.y + 5.5 * s)),
    );
    if filled {
        p.rect_filled(cuff, 1.0, color);
    } else {
        p.rect_stroke(cuff, 1.0, Stroke::new(1.3_f32, color));
    }

    // Hand + raised thumb silhouette
    let pts = vec![
        Pos2::new(c.x - 2.6, c.y - 1.5 * s),
        Pos2::new(c.x + 0.2, c.y - 6.2 * s),
        Pos2::new(c.x + 1.8, c.y - 5.5 * s),
        Pos2::new(c.x + 1.1, c.y - 1.8 * s),
        Pos2::new(c.x + 5.8, c.y - 1.8 * s),
        Pos2::new(c.x + 5.0, c.y + 4.8 * s),
        Pos2::new(c.x - 2.6, c.y + 4.8 * s),
    ];

    if filled {
        // Fill palm box + thumb triangle separately so polygon is strictly convex
        let palm = Rect::from_min_max(
            Pos2::new(c.x - 2.6, c.y - 1.8 * s).min(Pos2::new(c.x + 5.4, c.y + 5.0 * s)),
            Pos2::new(c.x - 2.6, c.y - 1.8 * s).max(Pos2::new(c.x + 5.4, c.y + 5.0 * s)),
        );
        p.rect_filled(palm, 1.6, color);
        let thumb = vec![
            Pos2::new(c.x - 2.2, c.y - 1.4 * s),
            Pos2::new(c.x + 0.4, c.y - 6.2 * s),
            Pos2::new(c.x + 2.0, c.y - 5.4 * s),
            Pos2::new(c.x + 1.3, c.y - 1.4 * s),
        ];
        p.add(egui::Shape::convex_polygon(thumb, color, Stroke::NONE));
    } else {
        p.add(egui::Shape::closed_line(pts, Stroke::new(1.3_f32, color)));
    }
}
