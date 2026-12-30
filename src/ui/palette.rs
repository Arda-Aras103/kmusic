use crate::controller::{AppCommand, SharedAppState};
use crate::models::SearchFilter;
use crate::theme::{ACCENT, ACTIVE, BORDER_STRONG, CARD, SURFACE, TEXT, TEXT_DIM, TEXT_MUTED};
use crate::ui::{ActivePage, NowPlayingTab};
use crossbeam_channel::Sender;
use eframe::egui::{self, RichText, Rounding, Vec2};

#[derive(Clone)]
enum PaletteAction {
    SearchYouTube(String),
    GoPage(ActivePage, Option<NowPlayingTab>),
    OpenPlaylist(String),
    PlayQueue(usize),
}

struct PaletteEntry {
    icon: &'static str,
    title: String,
    subtitle: String,
    action: PaletteAction,
}

#[allow(clippy::too_many_arguments)]
pub fn render_quick_palette(
    ctx: &egui::Context,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    page: &mut ActivePage,
    now_playing_tab: &mut NowPlayingTab,
    search_query: &mut String,
    search_filter: &mut SearchFilter,
    open: &mut bool,
    query: &mut String,
    selected: &mut usize,
    focus_next: &mut bool,
) {
    if !*open {
        return;
    }

    let entries = build_entries(snap, query);
    if entries.is_empty() {
        *selected = 0;
    } else if *selected >= entries.len() {
        *selected = entries.len() - 1;
    }

    let mut trigger_idx: Option<usize> = None;
    let mut close_now = false;

    ctx.input(|i| {
        if i.key_pressed(egui::Key::Escape) {
            close_now = true;
        } else if i.key_pressed(egui::Key::ArrowDown) && !entries.is_empty() {
            *selected = (*selected + 1) % entries.len();
        } else if i.key_pressed(egui::Key::ArrowUp) && !entries.is_empty() {
            *selected = if *selected == 0 {
                entries.len() - 1
            } else {
                *selected - 1
            };
        } else if i.key_pressed(egui::Key::Enter) && !entries.is_empty() {
            trigger_idx = Some(*selected);
        }
    });

    // Subtle dark backdrop; clicking outside closes the palette
    let screen = ctx.screen_rect();
    egui::Area::new(egui::Id::new("vesper_palette_backdrop"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let resp = ui.allocate_rect(screen, egui::Sense::click());
            ui.painter()
                .rect_filled(screen, 0.0, egui::Color32::from_black_alpha(145));
            if resp.clicked() {
                close_now = true;
            }
        });

    let modal_w = 540.0_f32.min(screen.width() - 48.0);
    let modal_pos = egui::pos2(
        screen.center().x - modal_w * 0.5,
        screen.top() + (screen.height() * 0.14).clamp(48.0, 120.0),
    );

    egui::Area::new(egui::Id::new("vesper_palette_modal"))
        .order(egui::Order::Tooltip)
        .fixed_pos(modal_pos)
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(SURFACE)
                .stroke(egui::Stroke::new(1.5_f32, BORDER_STRONG))
                .rounding(Rounding::same(10.0))
                .shadow(egui::epaint::Shadow {
                    offset: Vec2::new(0.0, 12.0),
                    blur: 28.0,
                    spread: 0.0,
                    color: egui::Color32::from_black_alpha(170),
                })
                .inner_margin(egui::Margin::same(12.0))
                .show(ui, |ui| {
                    ui.set_width(modal_w);

                    // Top input row
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("⌕").size(16.0).color(ACCENT));
                        let edit = egui::TextEdit::singleline(query)
                            .hint_text("Search pages, playlists, queue, or YouTube Music...")
                            .desired_width(modal_w - 64.0)
                            .frame(false)
                            .margin(egui::Margin::symmetric(4.0, 6.0));
                        let resp = ui.add(edit);
                        if *focus_next {
                            resp.request_focus();
                            *focus_next = false;
                        }
                        if resp.changed() {
                            *selected = 0;
                        }
                        ui.label(RichText::new("Esc").size(10.5).monospace().color(TEXT_DIM));
                    });

                    ui.separator();
                    ui.add_space(4.0);

                    if entries.is_empty() {
                        ui.label(
                            RichText::new("No matching results.")
                                .size(12.5)
                                .color(TEXT_DIM),
                        );
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt("palette_results")
                            .max_height(330.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for (i, item) in entries.iter().enumerate() {
                                    let is_sel = i == *selected;
                                    let row_h = 34.0;
                                    let (rect, resp) = ui.allocate_exact_size(
                                        Vec2::new(ui.available_width(), row_h),
                                        egui::Sense::click(),
                                    );
                                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                                    if resp.hovered() {
                                        *selected = i;
                                    }
                                    let bg = if is_sel {
                                        ACTIVE
                                    } else if resp.hovered() {
                                        CARD
                                    } else {
                                        egui::Color32::TRANSPARENT
                                    };
                                    if bg != egui::Color32::TRANSPARENT {
                                        ui.painter().rect_filled(rect, Rounding::same(6.0), bg);
                                    }

                                    let inner = rect.shrink2(Vec2::new(10.0, 0.0));
                                    let mut row_ui = ui.new_child(
                                        egui::UiBuilder::new()
                                            .max_rect(inner)
                                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                                    );
                                    row_ui.label(
                                        RichText::new(item.icon)
                                            .size(13.5)
                                            .color(if is_sel { ACCENT } else { TEXT_DIM }),
                                    );
                                    row_ui.add_space(6.0);
                                    row_ui.add(
                                        egui::Label::new(
                                            RichText::new(&item.title)
                                                .size(13.0)
                                                .strong()
                                                .color(if is_sel { TEXT } else { TEXT_MUTED }),
                                        )
                                        .truncate()
                                        .selectable(false),
                                    );
                                    row_ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(&item.subtitle)
                                                    .size(11.0)
                                                    .color(TEXT_DIM),
                                            );
                                        },
                                    );

                                    if resp.clicked() {
                                        trigger_idx = Some(i);
                                    }
                                }
                            });
                    }

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("↑/↓ select  •  Enter open  •  Esc close")
                                .size(10.5)
                                .color(TEXT_DIM),
                        );
                    });
                });
        });

    if let Some(idx) = trigger_idx {
        if let Some(entry) = entries.get(idx) {
            execute_action(
                &entry.action,
                snap,
                cmd_tx,
                page,
                now_playing_tab,
                search_query,
                search_filter,
            );
        }
        close_now = true;
    }

    if close_now {
        *open = false;
        query.clear();
        *selected = 0;
    }
}

fn build_entries(snap: &SharedAppState, raw_query: &str) -> Vec<PaletteEntry> {
    let q = raw_query.trim();
    let lower = q.to_lowercase();
    let mut out = Vec::new();

    // 1. Direct YouTube Music search if user typed anything
    if !q.is_empty() {
        out.push(PaletteEntry {
            icon: "⌕",
            title: format!("Search YouTube Music: \"{q}\""),
            subtitle: "Search".into(),
            action: PaletteAction::SearchYouTube(q.to_string()),
        });
    }

    // 2. Recent search history
    for hist in snap.config.search_history.iter().take(6) {
        if lower.is_empty() || hist.to_lowercase().contains(&lower) {
            if hist.to_lowercase() == lower {
                continue;
            }
            out.push(PaletteEntry {
                icon: "◷",
                title: hist.clone(),
                subtitle: "Recent".into(),
                action: PaletteAction::SearchYouTube(hist.clone()),
            });
        }
    }

    // 3. Playlists
    for pl in snap.library_playlists.iter() {
        if lower.is_empty() || pl.title.to_lowercase().contains(&lower) {
            out.push(PaletteEntry {
                icon: "♫",
                title: pl.title.clone(),
                subtitle: "Playlist".into(),
                action: PaletteAction::OpenPlaylist(pl.browse_id.clone()),
            });
        }
    }

    // 4. Queue tracks (when typing, or first few)
    let queue_limit = if lower.is_empty() { 4 } else { 8 };
    let mut added_q = 0;
    for (i, t) in snap.queue.iter().enumerate() {
        if added_q >= queue_limit {
            break;
        }
        if lower.is_empty()
            || t.title.to_lowercase().contains(&lower)
            || t.artist.to_lowercase().contains(&lower)
        {
            out.push(PaletteEntry {
                icon: "▶",
                title: format!("{} — {}", t.title, t.artist),
                subtitle: format!("Queue #{}", i + 1),
                action: PaletteAction::PlayQueue(i),
            });
            added_q += 1;
        }
    }

    // 5. Navigation pages
    let pages = [
        ("⌂", "Home", ActivePage::Home, None),
        ("♥", "Liked Songs", ActivePage::Liked, None),
        ("◷", "History", ActivePage::History, None),
        (
            "♫",
            "Now Playing (Up Next)",
            ActivePage::NowPlaying,
            Some(NowPlayingTab::UpNext),
        ),
        (
            "♫",
            "Lyrics",
            ActivePage::NowPlaying,
            Some(NowPlayingTab::Lyrics),
        ),
        (
            "◷",
            "Played Session History",
            ActivePage::NowPlaying,
            Some(NowPlayingTab::Played),
        ),
        #[cfg(feature = "offline-export")]
        ("↓", "Downloads & Cache", ActivePage::Offline, None),
        ("»", "Discovery Vault", ActivePage::Vault, None),
        ("♪", "Equalizer & Audio Engine", ActivePage::Equalizer, None),
        ("⚙", "Settings", ActivePage::Settings, None),
    ];
    for (icon, name, p, tab) in pages {
        if lower.is_empty() || name.to_lowercase().contains(&lower) {
            out.push(PaletteEntry {
                icon,
                title: name.into(),
                subtitle: "Page".into(),
                action: PaletteAction::GoPage(p, tab),
            });
        }
    }

    out.truncate(16);
    out
}

fn execute_action(
    action: &PaletteAction,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    page: &mut ActivePage,
    now_playing_tab: &mut NowPlayingTab,
    search_query: &mut String,
    search_filter: &mut SearchFilter,
) {
    match action {
        PaletteAction::SearchYouTube(q) => {
            *search_query = q.clone();
            *page = ActivePage::Search;
            let _ = cmd_tx.send(AppCommand::Search {
                query: q.clone(),
                filter: *search_filter,
            });
        }
        PaletteAction::GoPage(p, tab) => {
            *page = p.clone();
            if let Some(t) = tab {
                *now_playing_tab = *t;
            }
            match p {
                ActivePage::Home => {
                    if snap.home_shelves.is_empty() && !snap.home_loading {
                        let _ = cmd_tx.send(AppCommand::LoadHome);
                    }
                }
                ActivePage::Liked => {
                    let _ = cmd_tx.send(AppCommand::LoadLiked);
                }
                ActivePage::History => {
                    let _ = cmd_tx.send(AppCommand::LoadHistory);
                }
                ActivePage::NowPlaying => {
                    if *now_playing_tab == NowPlayingTab::Lyrics {
                        if let Some(ref ct) = snap.playback.current_track {
                            let _ = cmd_tx.send(AppCommand::LoadLyrics(ct.video_id.clone()));
                        }
                    }
                }
                ActivePage::Offline => {
                    let _ = cmd_tx.send(AppCommand::RefreshOfflineLibrary);
                }
                _ => {}
            }
        }
        PaletteAction::OpenPlaylist(bid) => {
            *page = ActivePage::Playlist(bid.clone());
            let _ = cmd_tx.send(AppCommand::LoadPlaylist(bid.clone()));
        }
        PaletteAction::PlayQueue(idx) => {
            let _ = cmd_tx.send(AppCommand::PlayQueueIndex(*idx));
        }
    }
}
