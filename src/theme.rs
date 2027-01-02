use eframe::egui::{self, Color32, Rounding, Stroke, Style, Visuals};

// Canonical Tokyo Night Palette (matches projects/AGENTS.md)
pub const CANVAS: Color32 = Color32::from_rgb(26, 27, 38); // #1a1b26
pub const SURFACE: Color32 = Color32::from_rgb(22, 22, 30); // #16161e
pub const CARD: Color32 = Color32::from_rgb(36, 40, 59); // #24283b
pub const ACTIVE: Color32 = Color32::from_rgb(40, 52, 87); // #283457
pub const HOVER: Color32 = Color32::from_rgb(51, 70, 124); // #33467c
pub const BORDER: Color32 = Color32::from_rgb(47, 53, 73); // #2f3549
pub const BORDER_STRONG: Color32 = Color32::from_rgb(59, 66, 97); // #3b4261
pub const TEXT: Color32 = Color32::from_rgb(192, 202, 245); // #c0caf5
pub const TEXT_MUTED: Color32 = Color32::from_rgb(169, 177, 214); // #a9b1d6
pub const TEXT_DIM: Color32 = Color32::from_rgb(130, 139, 184); // #828bb8 (WCAG AA >= 4.5:1)
pub const ACCENT: Color32 = Color32::from_rgb(122, 162, 247); // #7aa2f7
pub const ACCENT_PURPLE: Color32 = Color32::from_rgb(187, 154, 247); // #bb9af7
pub const GREEN: Color32 = Color32::from_rgb(158, 206, 106); // #9ece6a
pub const RED: Color32 = Color32::from_rgb(247, 118, 142); // #f7768e
pub const YELLOW: Color32 = Color32::from_rgb(224, 175, 104); // #e0af68
pub const CYAN: Color32 = Color32::from_rgb(125, 207, 255); // #7dcfff

pub fn apply_tokyo_night(ctx: &egui::Context) {
    let mut style = Style::default();
    let mut visuals = Visuals::dark();

    visuals.window_fill = CANVAS;
    visuals.panel_fill = CANVAS;
    visuals.faint_bg_color = SURFACE;
    visuals.extreme_bg_color = SURFACE;
    visuals.code_bg_color = CARD;

    visuals.selection.bg_fill = ACTIVE;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.hyperlink_color = ACCENT;
    visuals.warn_fg_color = YELLOW;
    visuals.error_fg_color = RED;

    visuals.widgets.noninteractive.bg_fill = SURFACE;
    visuals.widgets.noninteractive.weak_bg_fill = SURFACE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    visuals.widgets.noninteractive.rounding = Rounding::same(6.0);

    visuals.widgets.inactive.bg_fill = CARD;
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(30, 33, 48);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_MUTED);
    visuals.widgets.inactive.rounding = Rounding::same(6.0);

    visuals.widgets.hovered.bg_fill = HOVER;
    visuals.widgets.hovered.weak_bg_fill = ACTIVE;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT);
    visuals.widgets.hovered.rounding = Rounding::same(6.0);

    visuals.widgets.active.bg_fill = ACCENT;
    visuals.widgets.active.weak_bg_fill = ACTIVE;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, CYAN);
    // Keep fg_stroke bright because egui uses widgets.active.fg_stroke.color for strong_text_color() and Spinner!
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT);
    visuals.widgets.active.rounding = Rounding::same(6.0);

    visuals.widgets.open.bg_fill = ACTIVE;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, TEXT);
    visuals.widgets.open.rounding = Rounding::same(6.0);

    visuals.window_rounding = Rounding::same(10.0);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER);

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.scroll.bar_width = 6.0;
    style.spacing.scroll.bar_inner_margin = 4.0;
    style.spacing.scroll.floating = true;

    ctx.set_style(style);
}
