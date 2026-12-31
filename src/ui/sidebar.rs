use crate::controller::{AppCommand, SharedAppState};
use crate::theme::{
    ACCENT, ACCENT_PURPLE, ACTIVE, BORDER, CARD, GREEN, HOVER, TEXT, TEXT_DIM, TEXT_MUTED, YELLOW,
};
use crate::ui::icons::draw_thumb_glyph;
use crate::ui::ActivePage;
use crossbeam_channel::Sender;
use eframe::egui::{self, RichText, Rounding, Vec2};

#[allow(clippy::too_many_arguments)]
pub fn render_sidebar(
    ui: &mut egui::Ui,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    page: &mut ActivePage,
    can_go_back: bool,
    can_go_forward: bool,
    want_back: &mut bool,
    want_forward: &mut bool,
    open_palette: &mut bool,
    open_new_playlist: &mut bool,
) {
    // Brand Header + Back/Forward nav + Ctrl+K
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("♪ Vesper")
                .size(19.0)
                .strong()
                .color(ACCENT),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let btn = egui::Button::new(
                RichText::new("Ctrl+K")
                    .size(10.0)
                    .monospace()
                    .color(TEXT_DIM),
            )
            .fill(CARD)
            .stroke(egui::Stroke::new(1.0_f32, BORDER))
            .rounding(Rounding::same(5.0));
            if ui
                .add(btn)
                .on_hover_text("Quick command & search palette (Ctrl+K)")
                .clicked()
            {
                *open_palette = true;
            }
            if ui
                .add_enabled(
                    can_go_forward,
                    egui::Button::new(
                        RichText::new("→")
                            .size(12.0)
                            .color(if can_go_forward { TEXT } else { TEXT_DIM }),
                    )
                    .fill(CARD)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER))
                    .rounding(Rounding::same(5.0))
                    .min_size(Vec2::new(22.0, 20.0)),
                )
                .on_hover_text("Forward (Alt+Right)")
                .clicked()
            {
                *want_forward = true;
            }
            if ui
                .add_enabled(
                    can_go_back,
                    egui::Button::new(
                        RichText::new("←")
                            .size(12.0)
                            .color(if can_go_back { TEXT } else { TEXT_DIM }),
                    )
                    .fill(CARD)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER))
                    .rounding(Rounding::same(5.0))
                    .min_size(Vec2::new(22.0, 20.0)),
                )
                .on_hover_text("Back (Alt+Left)")
                .clicked()
            {
                *want_back = true;
            }
        });
    });
    ui.add_space(4.0);

    // Account Status Badge + 1-click Track ID trigger
    let active_channel = snap
        .accounts
        .iter()
        .find(|a| a.page_id == snap.active_page_id)
        .map(|a| a.name.clone());
    let (dot_color, badge_text) = if snap.is_authenticated {
        (
            GREEN,
            active_channel.unwrap_or_else(|| snap.auth_label.clone()),
        )
    } else {
        (YELLOW, "Anonymous Mode".to_string())
    };
    ui.horizontal(|ui| {
        let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
        ui.painter().circle_filled(dot_rect.center(), 4.0, dot_color);
        ui.add(
            egui::Label::new(RichText::new(badge_text).size(11.5).color(TEXT_MUTED)).truncate(),
        );
        if cfg!(feature = "track-id") { ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if snap.track_id_listening {
                ui.spinner();
            } else if ui
                .add(
                    egui::Button::new(
                        RichText::new("Track ID")
                            .size(10.0)
                            .strong()
                            .color(ACCENT_PURPLE),
                    )
                    .fill(CARD)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER))
                    .rounding(Rounding::same(5.0)),
                )
                .on_hover_text("Identify song playing from system audio")
                .clicked()
            {
                *page = ActivePage::Search;
                let _ = cmd_tx.send(AppCommand::StartTrackId);
            }
        }); }
    });

    ui.add_space(8.0);
    ui.separator();
    ui.add_space(4.0);

    // Core Navigation
    if nav_button(ui, "⌂  Home", *page == ActivePage::Home) {
        *page = ActivePage::Home;
        if snap.home_shelves.is_empty() && !snap.home_loading {
            let _ = cmd_tx.send(AppCommand::LoadHome);
        }
    }
    if nav_button(ui, "⌕  Search", *page == ActivePage::Search) {
        *page = ActivePage::Search;
    }
    if liked_nav_button(ui, *page == ActivePage::Liked) {
        *page = ActivePage::Liked;
        let _ = cmd_tx.send(AppCommand::LoadLiked);
    }
    if nav_button(ui, "◷  History", *page == ActivePage::History) {
        *page = ActivePage::History;
        let _ = cmd_tx.send(AppCommand::LoadHistory);
    }

    let upcoming_count = snap
        .queue_index
        .map(|i| snap.queue.len().saturating_sub(i + 1))
        .unwrap_or(snap.queue.len());
    let now_playing_label = if upcoming_count == 0 {
        "♫  Now Playing".to_string()
    } else {
        format!("♫  Now Playing ({upcoming_count})")
    };
    if nav_button(ui, &now_playing_label, *page == ActivePage::NowPlaying) {
        *page = ActivePage::NowPlaying;
    }
    if cfg!(feature = "offline-export") && nav_button(ui, "↓  Downloads", *page == ActivePage::Offline) {
        *page = ActivePage::Offline;
        let _ = cmd_tx.send(AppCommand::RefreshOfflineLibrary);
    }
    let unrated_count = snap.vault.listened.len();
    let vault_lbl = match (unrated_count > 0, snap.config.discovery_mode) {
        (true, true) => format!("»  Discovery Vault ({unrated_count}) •"),
        (true, false) => format!("»  Discovery Vault ({unrated_count})"),
        (false, true) => "»  Discovery Vault •".to_string(),
        (false, false) => "»  Discovery Vault".to_string(),
    };
    if nav_button(ui, &vault_lbl, *page == ActivePage::Vault) {
        *page = ActivePage::Vault;
    }
    let eq_lbl = if snap.config.eq_enabled {
        "♪  Equalizer (On)"
    } else {
        "♪  Equalizer"
    };
    if nav_button(ui, eq_lbl, *page == ActivePage::Equalizer) {
        *page = ActivePage::Equalizer;
    }
    if nav_button(ui, "⚙  Settings", *page == ActivePage::Settings) {
        *page = ActivePage::Settings;
    }

    ui.add_space(8.0);
    ui.separator();
    ui.add_space(6.0);

    // User Playlists Section
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("PLAYLISTS")
                .size(11.0)
                .strong()
                .color(TEXT_DIM),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .small_button("↻")
                .on_hover_text("Refresh playlists")
                .clicked()
            {
                let _ = cmd_tx.send(AppCommand::LoadLibrary);
            }
            if snap.is_authenticated
                && ui
                    .small_button("+")
                    .on_hover_text("Create new playlist")
                    .clicked()
            {
                *open_new_playlist = true;
            }
        });
    });
    ui.add_space(4.0);

    if snap.library_loading {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new("Loading...").size(12.0).color(TEXT_DIM));
        });
    } else if !snap.is_authenticated {
        ui.label(
            RichText::new("Connect your Zen account in Settings for personal playlists.")
                .size(11.5)
                .color(TEXT_DIM),
        );
    } else if snap.library_playlists.is_empty() {
        ui.label(
            RichText::new("No playlists found.")
                .size(11.5)
                .color(TEXT_DIM),
        );
    } else {
        egui::ScrollArea::vertical()
            .id_salt("sidebar_playlists")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for pl in snap.library_playlists.iter() {
                    let is_active = *page == ActivePage::Playlist(pl.browse_id.clone());
                    if playlist_nav_row(ui, &pl.title, is_active) {
                        *page = ActivePage::Playlist(pl.browse_id.clone());
                        let _ = cmd_tx.send(AppCommand::LoadPlaylist(pl.browse_id.clone()));
                    }
                }
            });
    }
}

fn nav_button(ui: &mut egui::Ui, label: &str, active: bool) -> bool {
    let fill = if active {
        ACTIVE
    } else {
        egui::Color32::TRANSPARENT
    };
    let text_color = if active { TEXT } else { TEXT_MUTED };
    let stroke = if active {
        egui::Stroke::new(1.0_f32, BORDER)
    } else {
        egui::Stroke::NONE
    };

    let btn = egui::Button::new(RichText::new(label).size(13.0).color(text_color))
        .fill(fill)
        .stroke(stroke)
        .rounding(Rounding::same(6.0))
        .min_size(Vec2::new(ui.available_width(), 27.0));

    let resp = ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
        ui.add(btn)
    });
    resp.inner
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn liked_nav_button(ui: &mut egui::Ui, active: bool) -> bool {
    let desired = Vec2::new(ui.available_width(), 27.0);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let bg = if active {
        ACTIVE
    } else if resp.hovered() {
        HOVER.gamma_multiply(0.55)
    } else {
        egui::Color32::TRANSPARENT
    };
    if bg != egui::Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, Rounding::same(6.0), bg);
    }
    if active {
        ui.painter().rect_stroke(
            rect,
            Rounding::same(6.0),
            egui::Stroke::new(1.0_f32, BORDER),
        );
    }
    let col = if active { TEXT } else { TEXT_MUTED };
    draw_thumb_glyph(
        ui.painter(),
        egui::pos2(rect.left() + 17.0, rect.center().y),
        true,
        active,
        if active { ACCENT } else { col },
    );
    ui.painter().text(
        egui::pos2(rect.left() + 31.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        "Liked Songs",
        egui::FontId::proportional(13.0),
        col,
    );
    resp.clicked()
}

fn playlist_nav_row(ui: &mut egui::Ui, title: &str, active: bool) -> bool {
    let desired = Vec2::new(ui.available_width(), 27.0);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);

    let bg = if active {
        ACTIVE
    } else if resp.hovered() {
        HOVER.gamma_multiply(0.55)
    } else {
        egui::Color32::TRANSPARENT
    };
    if bg != egui::Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, Rounding::same(6.0), bg);
    }
    if active {
        ui.painter().rect_stroke(
            rect,
            Rounding::same(6.0),
            egui::Stroke::new(1.0_f32, BORDER),
        );
    }

    let inner = rect.shrink2(Vec2::new(9.0, 0.0));
    let mut child_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child_ui.add(
        egui::Label::new(
            RichText::new(title)
                .size(12.5)
                .color(if active { TEXT } else { TEXT_MUTED }),
        )
        .truncate()
        .selectable(false),
    );

    if title.chars().count() > 24 {
        resp.on_hover_text(title).clicked()
    } else {
        resp.clicked()
    }
}
