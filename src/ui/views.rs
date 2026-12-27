use crate::controller::{AppCommand, SharedAppState};
use crate::covers::CoverCache;
use crate::models::{
    DownloadFormat, PlaybackStatus, PlaylistSummary, SearchFilter, ShelfItem, Track,
};
use crate::theme::{
    ACCENT, ACCENT_PURPLE, ACTIVE, BORDER, CARD, GREEN, RED, SURFACE, TEXT, TEXT_DIM, TEXT_MUTED,
};
use crate::ui::extra_views::render_shazam_box;
use crate::ui::icons::{thumb_down_button, thumb_up_button};
use crate::ui::{ActivePage, NowPlayingTab};
use crossbeam_channel::Sender;
use eframe::egui::{self, RichText, Rounding, Vec2};
use rand::seq::SliceRandom;

/// Debounces hover prefetching to 200ms of steady hover on the same track
/// so sweeping the mouse over a 100-track playlist fires ZERO spurious requests.
/// IMPORTANT: Never call `ctx.request_repaint_after(...)` inside `ctx.data_mut(...)`
/// because `egui::Context` uses a non-reentrant `RwLock` (calling both nested deadlocks!).
fn should_fire_hover_prefetch(ctx: &egui::Context, video_id: &str) -> bool {
    let key = egui::Id::new("kmusic_hover_prefetch_state");
    let now = ctx.input(|i| i.time);
    let (fire, schedule_repaint) = ctx.data_mut(|d| {
        let state = d.get_temp_mut_or_insert_with(key, || (String::new(), now, false));
        if state.0 != video_id {
            state.0.clear();
            state.0.push_str(video_id);
            state.1 = now;
            state.2 = false;
            return (false, true);
        }
        if !state.2 && now - state.1 >= 0.20 {
            state.2 = true;
            return (true, false);
        }
        (false, false)
    });
    if schedule_repaint {
        ctx.request_repaint_after(std::time::Duration::from_millis(210));
    }
    fire
}

// --- HOME VIEW ---

pub fn render_home(
    ui: &mut egui::Ui,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    covers: &mut CoverCache,
    page: &mut ActivePage,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Home").size(22.0).strong().color(TEXT));
        if snap.config.clean_home_shelves {
            ui.label(
                RichText::new("• Clean Feed On")
                    .size(12.0)
                    .color(GREEN),
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("↻ Refresh").clicked() {
                let _ = cmd_tx.send(AppCommand::LoadHome);
            }
            let disc = snap.config.discovery_mode;
            let disc_lbl = if disc {
                "✓ Fresh Discovery: ON"
            } else {
                "Fresh Discovery"
            };
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(disc_lbl)
                            .size(12.0)
                            .color(if disc { SURFACE } else { TEXT_MUTED }),
                    )
                    .fill(if disc { GREEN } else { CARD }),
                )
                .on_hover_text("Hide liked, disliked, and listened tracks so you discover fresh music")
                .clicked()
            {
                let _ = cmd_tx.send(AppCommand::ToggleDiscoveryMode);
            }
        });
    });
    ui.add_space(10.0);

    if snap.home_loading {
        ui.centered_and_justified(|ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Loading YouTube Music home feed...").color(TEXT_MUTED));
            });
        });
        return;
    }

    if snap.home_shelves.is_empty() {
        ui.label(
            RichText::new("No shelves to display. Try Refresh or check shelf filters in Settings.")
                .color(TEXT_MUTED),
        );
        return;
    }

    egui::ScrollArea::vertical()
        .id_salt("home_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut shown_shelves = 0usize;
            for (s_idx, shelf) in snap.home_shelves.iter().enumerate() {
                let visible_items: Vec<&ShelfItem> = shelf
                    .items
                    .iter()
                    .filter(|it| match it {
                        ShelfItem::Track(t) => !snap.is_hidden_by_discovery(&t.video_id),
                        ShelfItem::Playlist(_) => true,
                    })
                    .collect();
                if visible_items.is_empty() {
                    continue;
                }
                shown_shelves += 1;

                ui.label(
                    RichText::new(&shelf.title)
                        .size(16.5)
                        .strong()
                        .color(TEXT),
                );
                ui.add_space(6.0);

                let shelf_tracks: Vec<Track> = visible_items
                    .iter()
                    .filter_map(|it| match it {
                        ShelfItem::Track(t) => Some(t.clone()),
                        _ => None,
                    })
                    .collect();

                egui::ScrollArea::horizontal()
                    .id_salt(format!("shelf_h_{s_idx}"))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            for item in &visible_items {
                                match item {
                                    ShelfItem::Track(t) => {
                                        let (clicked, hovered) = render_card_interactive(
                                            ui,
                                            &t.title,
                                            &t.artist,
                                            t.thumbnail_url.as_deref(),
                                            false,
                                            covers,
                                        );
                                        if hovered && should_fire_hover_prefetch(ui.ctx(), &t.video_id) {
                                            let _ = cmd_tx.send(AppCommand::PrefetchTrack(
                                                t.video_id.clone(),
                                            ));
                                        }
                                        if clicked {
                                            let start_idx = shelf_tracks
                                                .iter()
                                                .position(|x| x.video_id == t.video_id);
                                            let _ = cmd_tx.send(AppCommand::PlayTrack {
                                                track: t.clone(),
                                                replace_queue: if shelf_tracks.len() > 1 {
                                                    Some(shelf_tracks.clone())
                                                } else {
                                                    None
                                                },
                                                start_index: start_idx,
                                            });
                                        }
                                    }
                                    ShelfItem::Playlist(p) => {
                                        if render_card(
                                            ui,
                                            &p.title,
                                            &p.subtitle,
                                            p.thumbnail_url.as_deref(),
                                            true,
                                            covers,
                                        ) {
                                            *page = ActivePage::Playlist(p.browse_id.clone());
                                            let _ = cmd_tx.send(AppCommand::LoadPlaylist(
                                                p.browse_id.clone(),
                                            ));
                                        }
                                    }
                                }
                            }
                        });
                    });

                ui.add_space(16.0);
            }
            if shown_shelves == 0 && snap.config.discovery_mode {
                section_card(ui, "Fresh Discovery Mode hid all items on Home", |ui| {
                    ui.label(
                        RichText::new(format!(
                            "All tracks currently shown on Home are already in your Discovery Vault ({} tracks). Turn off Fresh Discovery to see everything, or refresh for new recommendations.",
                            snap.vault.total_count()
                        ))
                        .color(TEXT_MUTED),
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Turn Off Fresh Discovery").clicked() {
                            let _ = cmd_tx.send(AppCommand::ToggleDiscoveryMode);
                        }
                        if ui.button("Open Discovery Vault").clicked() {
                            *page = ActivePage::Vault;
                        }
                        if ui.button("↻ Refresh Home").clicked() {
                            let _ = cmd_tx.send(AppCommand::LoadHome);
                        }
                    });
                });
            }
        });
}

pub fn render_card(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    thumb: Option<&str>,
    is_playlist: bool,
    covers: &mut CoverCache,
) -> bool {
    render_card_interactive(ui, title, subtitle, thumb, is_playlist, covers).0
}

pub fn render_card_interactive(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    thumb: Option<&str>,
    is_playlist: bool,
    covers: &mut CoverCache,
) -> (bool, bool) {
    let inner_w = 136.0;
    let frame_resp = egui::Frame::none()
        .fill(CARD)
        .stroke(egui::Stroke::new(1.0_f32, BORDER))
        .rounding(Rounding::same(8.0))
        .inner_margin(egui::Margin::same(8.0))
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.set_min_height(186.0);
            ui.vertical(|ui| {
                let img_sz = Vec2::splat(inner_w);
                let mut drew = false;
                if let Some(url) = thumb {
                    if let Some(tex) = covers.get(url) {
                        ui.add(
                            egui::Image::new(tex)
                                .fit_to_exact_size(img_sz)
                                .rounding(Rounding::same(6.0)),
                        );
                        drew = true;
                    }
                }
                if !drew {
                    let (img_rect, _) = ui.allocate_exact_size(img_sz, egui::Sense::hover());
                    ui.painter().rect_filled(img_rect, 6.0, SURFACE);
                    ui.painter().text(
                        img_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        if is_playlist { "☰" } else { "♪" },
                        egui::FontId::proportional(28.0),
                        if is_playlist { ACCENT_PURPLE } else { ACCENT },
                    );
                }

                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(RichText::new(title).size(12.5).strong().color(TEXT))
                        .truncate()
                        .selectable(false),
                );
                ui.add(
                    egui::Label::new(RichText::new(subtitle).size(11.0).color(TEXT_MUTED))
                        .truncate()
                        .selectable(false),
                );
            });
        });

    let rect = frame_resp.response.rect;
    let click_resp = ui
        .interact(
            rect,
            ui.id().with((title, subtitle, rect.min.x as i32, rect.min.y as i32)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);

    if click_resp.hovered() {
        ui.painter().rect_stroke(
            rect,
            Rounding::same(8.0),
            egui::Stroke::new(1.5_f32, ACCENT),
        );
        let badge_center = egui::pos2(rect.right() - 24.0, rect.top() + 128.0);
        let p = ui.painter();
        p.circle_filled(badge_center, 15.0, ACCENT);
        if is_playlist {
            p.text(
                badge_center,
                egui::Align2::CENTER_CENTER,
                "→",
                egui::FontId::proportional(14.0),
                SURFACE,
            );
        } else {
            let pts = vec![
                egui::pos2(badge_center.x - 3.5, badge_center.y - 5.5),
                egui::pos2(badge_center.x - 3.5, badge_center.y + 5.5),
                egui::pos2(badge_center.x + 6.0, badge_center.y),
            ];
            p.add(egui::Shape::convex_polygon(
                pts,
                SURFACE,
                egui::Stroke::NONE,
            ));
        }
    }

    (click_resp.clicked(), click_resp.hovered())
}

// --- SEARCH VIEW ---

#[allow(clippy::too_many_arguments)]
pub fn render_search(
    ui: &mut egui::Ui,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    covers: &mut CoverCache,
    page: &mut ActivePage,
    query: &mut String,
    filter: &mut SearchFilter,
    focus_next: &mut bool,
) {
    ui.label(RichText::new("Search").size(22.0).strong().color(TEXT));
    ui.add_space(6.0);

    // Shazam system-audio recognition bar
    render_shazam_box(ui, snap, cmd_tx, covers, query);
    ui.add_space(8.0);

    let mut trigger_search = false;
    ui.horizontal(|ui| {
        let edit = egui::TextEdit::singleline(query)
            .hint_text("Search songs, artists, albums, or playlists... (Ctrl+F)")
            .desired_width((ui.available_width() - 95.0).max(200.0))
            .margin(egui::Margin::symmetric(10.0, 7.0));
        let resp = ui.add(edit);
        if *focus_next {
            resp.request_focus();
            *focus_next = false;
        }
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            trigger_search = true;
        }
        if ui
            .add(
                egui::Button::new(RichText::new("Search").strong().color(SURFACE))
                    .fill(ACCENT)
                    .min_size(Vec2::new(76.0, 30.0)),
            )
            .clicked()
        {
            trigger_search = true;
        }
    });

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        for f in [
            SearchFilter::All,
            SearchFilter::Songs,
            SearchFilter::Videos,
            SearchFilter::Albums,
            SearchFilter::Playlists,
        ] {
            let selected = *filter == f;
            let btn = egui::Button::new(
                RichText::new(f.label())
                    .size(12.0)
                    .color(if selected { SURFACE } else { TEXT_MUTED }),
            )
            .fill(if selected { ACCENT } else { CARD })
            .rounding(Rounding::same(12.0));
            if ui.add(btn).clicked() {
                *filter = f;
                if !query.trim().is_empty() {
                    trigger_search = true;
                }
            }
        }
    });

    if trigger_search && !query.trim().is_empty() {
        let _ = cmd_tx.send(AppCommand::Search {
            query: query.trim().to_string(),
            filter: *filter,
        });
    }

    // Recent search history chips
    if !snap.config.search_history.is_empty() {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("◷ Recent:").size(11.5).color(TEXT_DIM));
            for hist_q in snap.config.search_history.iter().take(8) {
                egui::Frame::none()
                    .fill(CARD)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER))
                    .rounding(12.0)
                    .inner_margin(egui::Margin::symmetric(8.0, 2.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let lbl = ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(hist_q).size(11.5).color(TEXT_MUTED),
                                    )
                                    .sense(egui::Sense::click()),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if lbl.clicked() {
                                *query = hist_q.clone();
                                let _ = cmd_tx.send(AppCommand::Search {
                                    query: hist_q.clone(),
                                    filter: *filter,
                                });
                            }
                            if ui
                                .add(
                                    egui::Button::new(RichText::new("✕").size(10.0).color(TEXT_DIM))
                                        .frame(false),
                                )
                                .on_hover_text("Remove from history")
                                .clicked()
                            {
                                let _ = cmd_tx.send(AppCommand::RemoveSearchHistory(hist_q.clone()));
                            }
                        });
                    });
            }
            if ui
                .add(
                    egui::Button::new(RichText::new("Clear").size(11.0).color(TEXT_DIM))
                        .frame(false),
                )
                .clicked()
            {
                let _ = cmd_tx.send(AppCommand::ClearSearchHistory);
            }
        });
    }

    ui.add_space(10.0);

    if snap.search_loading {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new("Searching...").color(TEXT_MUTED));
        });
        return;
    }

    let Some(ref results) = snap.search_results else {
        ui.label(
            RichText::new("Type a query to search the YouTube Music catalog.")
                .color(TEXT_DIM),
        );
        return;
    };

    egui::ScrollArea::vertical()
        .id_salt("search_results_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if !results.tracks.is_empty() {
                ui.label(
                    RichText::new(format!("Songs ({})", results.tracks.len()))
                        .size(15.0)
                        .strong()
                        .color(TEXT),
                );
                ui.add_space(4.0);
                for (i, t) in results.tracks.iter().enumerate() {
                    render_track_row(
                        ui,
                        i,
                        t,
                        snap,
                        cmd_tx,
                        covers,
                        Some(&results.tracks),
                        None,
                        page,
                        query,
                    );
                }
                ui.add_space(14.0);
            }

            if !results.playlists.is_empty() {
                ui.label(
                    RichText::new(format!("Albums & Playlists ({})", results.playlists.len()))
                        .size(15.0)
                        .strong()
                        .color(TEXT),
                );
                ui.add_space(6.0);
                render_playlist_grid(ui, &results.playlists, cmd_tx, covers, page);
            }

            if results.tracks.is_empty() && results.playlists.is_empty() {
                ui.label(
                    RichText::new(format!("No results found for \"{}\".", results.query))
                        .color(TEXT_MUTED),
                );
            }
        });
}

fn render_playlist_grid(
    ui: &mut egui::Ui,
    playlists: &[PlaylistSummary],
    cmd_tx: &Sender<AppCommand>,
    covers: &mut CoverCache,
    page: &mut ActivePage,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
        for p in playlists {
            if render_card(
                ui,
                &p.title,
                &p.subtitle,
                p.thumbnail_url.as_deref(),
                true,
                covers,
            ) {
                *page = ActivePage::Playlist(p.browse_id.clone());
                let _ = cmd_tx.send(AppCommand::LoadPlaylist(p.browse_id.clone()));
            }
        }
    });
}

// --- PLAYLIST / LIKED / HISTORY VIEW ---

#[allow(clippy::too_many_arguments)]
pub fn render_playlist_detail(
    ui: &mut egui::Ui,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    covers: &mut CoverCache,
    playlist_filter: &mut String,
    page: &mut ActivePage,
    search_query: &mut String,
) {
    if snap.playlist_loading && snap.active_playlist.is_none() {
        ui.centered_and_justified(|ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Loading playlist...").color(TEXT_MUTED));
            });
        });
        return;
    }

    let Some(ref pl) = snap.active_playlist else {
        ui.label(RichText::new("Select a playlist.").color(TEXT_DIM));
        return;
    };

    let filter_lower = playlist_filter.trim().to_lowercase();
    let visible_tracks: Vec<Track> = if filter_lower.is_empty() {
        pl.tracks.clone()
    } else {
        pl.tracks
            .iter()
            .filter(|t| {
                t.title.to_lowercase().contains(&filter_lower)
                    || t.artist.to_lowercase().contains(&filter_lower)
                    || t.album.to_lowercase().contains(&filter_lower)
            })
            .cloned()
            .collect()
    };

    // Header
    ui.horizontal(|ui| {
        let cover_sz = Vec2::splat(88.0);
        let mut drew = false;
        if let Some(ref url) = pl.thumbnail_url {
            if let Some(tex) = covers.get(url) {
                ui.add(
                    egui::Image::new(tex)
                        .fit_to_exact_size(cover_sz)
                        .rounding(Rounding::same(8.0)),
                );
                drew = true;
            }
        }
        if !drew {
            let (rect, _) = ui.allocate_exact_size(cover_sz, egui::Sense::hover());
            ui.painter().rect_filled(rect, 8.0, CARD);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "♪",
                egui::FontId::proportional(32.0),
                ACCENT,
            );
        }

        ui.add_space(10.0);
        ui.vertical(|ui| {
            ui.label(
                RichText::new(if pl.title.is_empty() {
                    "Playlist"
                } else {
                    &pl.title
                })
                .size(21.0)
                .strong()
                .color(TEXT),
            );
            if !pl.subtitle.is_empty() {
                ui.label(RichText::new(&pl.subtitle).size(12.5).color(TEXT_MUTED));
            }
            let count_text = if filter_lower.is_empty() {
                format!("{} tracks", pl.tracks.len())
            } else {
                format!("{} / {} tracks matched", visible_tracks.len(), pl.tracks.len())
            };
            ui.label(RichText::new(count_text).size(12.0).color(TEXT_DIM));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !visible_tracks.is_empty(),
                        egui::Button::new(RichText::new("▶ Play All").strong().color(SURFACE))
                            .fill(ACCENT),
                    )
                    .clicked()
                {
                    let _ = cmd_tx.send(AppCommand::PlayTrack {
                        track: visible_tracks[0].clone(),
                        replace_queue: Some(visible_tracks.clone()),
                        start_index: Some(0),
                    });
                }

                if ui
                    .add_enabled(!visible_tracks.is_empty(), egui::Button::new("⇄ Shuffle & Play"))
                    .clicked()
                {
                    let mut shuffled = visible_tracks.clone();
                    shuffled.shuffle(&mut rand::thread_rng());
                    let _ = cmd_tx.send(AppCommand::PlayTrack {
                        track: shuffled[0].clone(),
                        replace_queue: Some(shuffled),
                        start_index: Some(0),
                    });
                }

                if ui.button("↻ Refresh").clicked() {
                    if pl.browse_id == "FEmusic_history" {
                        let _ = cmd_tx.send(AppCommand::LoadHistory);
                    } else {
                        let _ = cmd_tx.send(AppCommand::LoadPlaylist(pl.browse_id.clone()));
                    }
                }

                if let Some((done, total, _)) = snap.bulk_download_progress {
                    ui.label(
                        RichText::new(format!("↓ {done}/{total}..."))
                            .size(12.0)
                            .color(ACCENT),
                    );
                } else if !visible_tracks.is_empty() {
                    ui.menu_button("↓ Download All", |ui| {
                        ui.set_min_width(185.0);
                        for fmt in [
                            DownloadFormat::Opus,
                            DownloadFormat::Mp3,
                            DownloadFormat::M4a,
                        ] {
                            if ui.button(fmt.label()).clicked() {
                                let _ = cmd_tx.send(AppCommand::DownloadPlaylist {
                                    title: if pl.title.is_empty() {
                                        "Playlist".into()
                                    } else {
                                        pl.title.clone()
                                    },
                                    tracks: visible_tracks.clone(),
                                    format: fmt,
                                });
                                ui.close_menu();
                            }
                        }
                    });
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !playlist_filter.is_empty()
                        && ui
                            .small_button("✕")
                            .on_hover_text("Clear filter")
                            .clicked()
                    {
                        playlist_filter.clear();
                    }
                    ui.add(
                        egui::TextEdit::singleline(playlist_filter)
                            .hint_text("⌕ Filter playlist...")
                            .desired_width(210.0)
                            .margin(egui::Margin::symmetric(8.0, 5.0)),
                    );
                });
            });
        });
    });

    ui.add_space(10.0);
    ui.separator();
    ui.add_space(4.0);

    if visible_tracks.is_empty() && !filter_lower.is_empty() {
        ui.add_space(12.0);
        ui.label(
            RichText::new(format!(
                "No tracks matching \"{}\".",
                playlist_filter.trim()
            ))
            .color(TEXT_MUTED),
        );
        return;
    }

    let removable_playlist_id = if pl.browse_id != "VLLM" && pl.browse_id != "FEmusic_history" {
        Some(pl.browse_id.as_str())
    } else {
        None
    };

    let has_more = pl.continuation.is_some();
    let total_rows = visible_tracks.len() + usize::from(has_more);
    egui::ScrollArea::vertical()
        .id_salt("playlist_tracks_scroll")
        .auto_shrink([false, false])
        .show_rows(ui, 48.0, total_rows, |ui, row_range| {
            for i in row_range {
                if i < visible_tracks.len() {
                    render_track_row(
                        ui,
                        i,
                        &visible_tracks[i],
                        snap,
                        cmd_tx,
                        covers,
                        Some(&visible_tracks),
                        removable_playlist_id,
                        page,
                        search_query,
                    );
                } else if let Some(ref cont) = pl.continuation {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if snap.playlist_loading {
                            ui.spinner();
                            ui.label(RichText::new("Loading more tracks...").color(TEXT_MUTED));
                        } else if ui.button("Load More Tracks").clicked() {
                            let _ = cmd_tx.send(AppCommand::LoadMorePlaylist {
                                browse_id: pl.browse_id.clone(),
                                continuation: cont.clone(),
                            });
                        }
                    });
                }
            }
        });
}

#[allow(clippy::too_many_arguments)]
pub fn render_track_row(
    ui: &mut egui::Ui,
    idx: usize,
    track: &Track,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    covers: &mut CoverCache,
    queue_source: Option<&[Track]>,
    removable_playlist_id: Option<&str>,
    page: &mut ActivePage,
    search_query: &mut String,
) {
    let is_current = snap
        .playback
        .current_track
        .as_ref()
        .map(|c| c.video_id == track.video_id)
        .unwrap_or(false);

    let row_bg = if is_current {
        ACTIVE
    } else if idx % 2 == 1 {
        egui::Color32::from_rgb(29, 31, 44)
    } else {
        egui::Color32::TRANSPARENT
    };

    let frame = egui::Frame::none()
        .fill(row_bg)
        .rounding(6.0)
        .inner_margin(egui::Margin::symmetric(8.0, 5.0));

    frame.show(ui, |ui| {
        ui.horizontal(|ui| {
            let idx_text = if is_current {
                match snap.playback.status {
                    PlaybackStatus::Playing => "▶".to_string(),
                    PlaybackStatus::Loading => "…".to_string(),
                    _ => "❚❚".to_string(),
                }
            } else {
                format!("{:>2}", idx + 1)
            };
            ui.add_sized(
                Vec2::new(24.0, 36.0),
                egui::Label::new(
                    RichText::new(idx_text)
                        .size(12.0)
                        .monospace()
                        .color(if is_current { ACCENT } else { TEXT_DIM }),
                ),
            );

            let thumb_sz = Vec2::splat(36.0);
            let mut drew = false;
            if let Some(ref url) = track.thumbnail_url {
                if let Some(tex) = covers.get(url) {
                    ui.add(
                        egui::Image::new(tex)
                            .fit_to_exact_size(thumb_sz)
                            .rounding(Rounding::same(4.0)),
                    );
                    drew = true;
                }
            }
            if !drew {
                let (rect, _) = ui.allocate_exact_size(thumb_sz, egui::Sense::hover());
                ui.painter().rect_filled(rect, 4.0, CARD);
            }

            let info_w = (ui.available_width() - 210.0).max(140.0);
            let (clicked_row, hovered_row) = ui
                .allocate_ui_with_layout(
                    Vec2::new(info_w, 36.0),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        let title_lbl = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(&track.title)
                                        .size(13.5)
                                        .strong()
                                        .color(if is_current { ACCENT } else { TEXT }),
                                )
                                .truncate()
                                .sense(egui::Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        let sub_lbl = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(track.display_subtitle())
                                        .size(11.5)
                                        .color(TEXT_MUTED),
                                )
                                .truncate()
                                .sense(egui::Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        (
                            title_lbl.clicked() || sub_lbl.clicked(),
                            title_lbl.hovered() || sub_lbl.hovered(),
                        )
                    },
                )
                .inner;

            if hovered_row
                && !track.video_id.starts_with("local:")
                && should_fire_hover_prefetch(ui.ctx(), &track.video_id)
            {
                let _ = cmd_tx.send(AppCommand::PrefetchTrack(track.video_id.clone()));
            }
            if clicked_row {
                let _ = cmd_tx.send(AppCommand::PlayTrack {
                    track: track.clone(),
                    replace_queue: queue_source.map(|s| s.to_vec()),
                    start_index: queue_source.map(|_| idx),
                });
            }

            // Right actions: Duration, Actions menu (…), +Q, Thumbs Up, Thumbs Down
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;

                ui.add_sized(
                    Vec2::new(40.0, 20.0),
                    egui::Label::new(
                        RichText::new(&track.duration_text)
                            .size(11.5)
                            .monospace()
                            .color(TEXT_DIM),
                    ),
                );

                // Actions popup menu (`…`)
                ui.menu_button(RichText::new("…").size(14.5).color(TEXT_MUTED), |ui| {
                    ui.set_min_width(195.0);
                    if ui.button("▶ Play Next").clicked() {
                        let _ = cmd_tx.send(AppCommand::PlayNext(track.clone()));
                        ui.close_menu();
                    }
                    if ui.button("+ Add to Queue").clicked() {
                        let _ = cmd_tx.send(AppCommand::AddToQueue(track.clone()));
                        ui.close_menu();
                    }
                    if ui.button("» Start Radio").clicked() {
                        let _ = cmd_tx.send(AppCommand::StartRadio(track.clone()));
                        ui.close_menu();
                    }
                    ui.separator();
                    if !snap.library_playlists.is_empty() {
                        ui.menu_button("♫ Add to Playlist", |ui| {
                            for pl in snap.library_playlists.iter() {
                                if ui.button(&pl.title).clicked() {
                                    let _ = cmd_tx.send(AppCommand::AddTrackToPlaylist {
                                        playlist_id: pl.browse_id.clone(),
                                        playlist_title: pl.title.clone(),
                                        track: track.clone(),
                                    });
                                    ui.close_menu();
                                }
                            }
                        });
                    }
                    if let (Some(pid), Some(set_vid)) =
                        (removable_playlist_id, track.set_video_id.as_deref())
                    {
                        if ui
                            .button(RichText::new("✕ Remove from Playlist").color(RED))
                            .clicked()
                        {
                            let _ = cmd_tx.send(AppCommand::RemoveTrackFromPlaylist {
                                playlist_id: pid.to_string(),
                                video_id: track.video_id.clone(),
                                set_video_id: set_vid.to_string(),
                                track_title: track.title.clone(),
                            });
                            ui.close_menu();
                        }
                    }
                    if !track.artist.is_empty() && ui.button("→ Go to Artist").clicked() {
                        if let Some(ref aid) = track.artist_browse_id {
                            *page = ActivePage::Artist(aid.clone());
                            let _ = cmd_tx.send(AppCommand::LoadArtist(aid.clone()));
                        } else {
                            *search_query = track.artist.clone();
                            *page = ActivePage::Search;
                            let _ = cmd_tx.send(AppCommand::Search {
                                query: track.artist.clone(),
                                filter: SearchFilter::All,
                            });
                        }
                        ui.close_menu();
                    }
                    if (track.album_browse_id.is_some() || !track.album.is_empty())
                        && ui.button("→ Go to Album").clicked()
                    {
                        if let Some(ref albid) = track.album_browse_id {
                            *page = ActivePage::Playlist(albid.clone());
                            let _ = cmd_tx.send(AppCommand::LoadPlaylist(albid.clone()));
                        } else {
                            *search_query = track.album.clone();
                            *page = ActivePage::Search;
                            let _ = cmd_tx.send(AppCommand::Search {
                                query: track.album.clone(),
                                filter: SearchFilter::Albums,
                            });
                        }
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.menu_button("↓ Download", |ui| {
                        for fmt in [
                            DownloadFormat::Opus,
                            DownloadFormat::Mp3,
                            DownloadFormat::M4a,
                        ] {
                            if ui.button(fmt.label()).clicked() {
                                let _ = cmd_tx.send(AppCommand::DownloadTrack {
                                    track: track.clone(),
                                    format: fmt,
                                });
                                ui.close_menu();
                            }
                        }
                    });
                    if ui.button("↗ Share (Copy link)").clicked() {
                        ui.ctx().copy_text(format!(
                            "https://music.youtube.com/watch?v={}",
                            track.video_id
                        ));
                        let _ = cmd_tx.send(AppCommand::ShowToast("Track link copied".into()));
                        ui.close_menu();
                    }
                });

                if ui
                    .small_button("+Q")
                    .on_hover_text("Add to queue")
                    .clicked()
                {
                    let _ = cmd_tx.send(AppCommand::AddToQueue(track.clone()));
                }

                let liked = snap.liked_ids.contains(&track.video_id) || track.is_liked;
                let disliked = snap.disliked_ids.contains(&track.video_id);
                if thumb_up_button(ui, liked, if liked { "Remove like" } else { "Like" }) {
                    let _ = cmd_tx.send(AppCommand::ToggleLike(track.clone()));
                }
                if thumb_down_button(
                    ui,
                    disliked,
                    if disliked {
                        "Remove dislike"
                    } else {
                        "Dislike"
                    },
                ) {
                    let _ = cmd_tx.send(AppCommand::ToggleDislike(track.clone()));
                }
            });
        });
    });
}

// --- NOW PLAYING (FULL VIEW) & RIGHT DRAWER ---

#[allow(clippy::too_many_arguments)]
pub fn render_now_playing(
    ui: &mut egui::Ui,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    covers: &mut CoverCache,
    page: &mut ActivePage,
    tab: &mut NowPlayingTab,
    search_query: &mut String,
    queue_filter: &mut String,
    save_queue_open: &mut bool,
) {
    let total_w = ui.available_width();
    let total_h = ui.available_height();

    if total_w >= 720.0 {
        let left_w = (total_w * 0.41).clamp(270.0, 410.0);
        let right_w = (total_w - left_w - 20.0).max(280.0);

        ui.horizontal_top(|ui| {
            // Left: YouTube Music-style hero artwork + metadata + quick actions
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, total_h),
                egui::Layout::top_down(egui::Align::Center),
                |ui| {
                    ui.add_space(16.0);
                    render_now_playing_hero(ui, snap, cmd_tx, covers, page, search_query, left_w);
                },
            );

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);

            // Right: Up Next / Lyrics / Played tabs
            ui.allocate_ui_with_layout(
                Vec2::new(right_w, total_h),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    render_now_playing_tabs(
                        ui,
                        snap,
                        cmd_tx,
                        covers,
                        tab,
                        false,
                        queue_filter,
                        save_queue_open,
                    );
                },
            );
        });
    } else {
        // Narrow window fallback: compact banner + tabs
        render_compact_now_playing_card(ui, snap, covers);
        ui.add_space(8.0);
        render_now_playing_tabs(
            ui,
            snap,
            cmd_tx,
            covers,
            tab,
            false,
            queue_filter,
            save_queue_open,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_right_drawer(
    ui: &mut egui::Ui,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    covers: &mut CoverCache,
    page: &mut ActivePage,
    tab: &mut NowPlayingTab,
    drawer_open: &mut bool,
    queue_filter: &mut String,
    save_queue_open: &mut bool,
) {
    // Header
    ui.horizontal(|ui| {
        ui.label(RichText::new("Now Playing").size(15.5).strong().color(TEXT));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .small_button("✕")
                .on_hover_text("Close side panel")
                .clicked()
            {
                *drawer_open = false;
            }
            if ui
                .small_button("↗")
                .on_hover_text("Expand to full Now Playing view")
                .clicked()
            {
                *page = ActivePage::NowPlaying;
            }
        });
    });

    ui.add_space(6.0);
    render_compact_now_playing_card(ui, snap, covers);
    ui.add_space(8.0);
    render_now_playing_tabs(
        ui,
        snap,
        cmd_tx,
        covers,
        tab,
        true,
        queue_filter,
        save_queue_open,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_now_playing_hero(
    ui: &mut egui::Ui,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    covers: &mut CoverCache,
    page: &mut ActivePage,
    search_query: &mut String,
    col_w: f32,
) {
    let art_side = (col_w - 44.0).clamp(180.0, 296.0);
    let Some(ref ct) = snap.playback.current_track else {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(art_side), egui::Sense::hover());
        ui.painter().rect_filled(rect, Rounding::same(14.0), CARD);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "♪",
            egui::FontId::proportional(58.0),
            TEXT_DIM,
        );
        ui.add_space(14.0);
        ui.label(
            RichText::new("Nothing playing yet")
                .size(16.0)
                .strong()
                .color(TEXT_MUTED),
        );
        ui.label(
            RichText::new("Pick a track from Home, Search, or a playlist.")
                .size(12.5)
                .color(TEXT_DIM),
        );
        return;
    };

    // Large artwork card
    let mut drew = false;
    if let Some(ref url) = ct.thumbnail_url {
        if let Some(tex) = covers.get(url) {
            ui.add(
                egui::Image::new(tex)
                    .fit_to_exact_size(Vec2::splat(art_side))
                    .rounding(Rounding::same(14.0)),
            );
            drew = true;
        }
    }
    if !drew {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(art_side), egui::Sense::hover());
        ui.painter().rect_filled(rect, Rounding::same(14.0), CARD);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "♪",
            egui::FontId::proportional(58.0),
            ACCENT,
        );
    }

    ui.add_space(16.0);
    ui.add(
        egui::Label::new(
            RichText::new(&ct.title)
                .size(19.0)
                .strong()
                .color(TEXT),
        )
        .wrap(),
    );

    if !ct.artist.is_empty() {
        ui.add_space(3.0);
        let artist_resp = ui
            .add(
                egui::Label::new(RichText::new(&ct.artist).size(13.5).color(ACCENT))
                    .sense(egui::Sense::click()),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if artist_resp.clicked() {
            if let Some(ref aid) = ct.artist_browse_id {
                *page = ActivePage::Artist(aid.clone());
                let _ = cmd_tx.send(AppCommand::LoadArtist(aid.clone()));
            } else {
                *search_query = ct.artist.clone();
                *page = ActivePage::Search;
                let _ = cmd_tx.send(AppCommand::Search {
                    query: ct.artist.clone(),
                    filter: SearchFilter::All,
                });
            }
        }
    }

    if !ct.album.is_empty() {
        let album_resp = ui
            .add(
                egui::Label::new(RichText::new(&ct.album).size(12.0).color(TEXT_DIM))
                    .sense(egui::Sense::click()),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if album_resp.clicked() {
            if let Some(ref albid) = ct.album_browse_id {
                *page = ActivePage::Playlist(albid.clone());
                let _ = cmd_tx.send(AppCommand::LoadPlaylist(albid.clone()));
            } else {
                *search_query = ct.album.clone();
                *page = ActivePage::Search;
                let _ = cmd_tx.send(AppCommand::Search {
                    query: ct.album.clone(),
                    filter: SearchFilter::Albums,
                });
            }
        }
    }

    ui.add_space(10.0);
    let is_local = ct.video_id.starts_with("local:");
    if snap.playback.is_cached_playback {
        ui.label(
            RichText::new(if is_local {
                "● Offline File"
            } else {
                "● Local Audio Cache"
            })
            .size(11.0)
            .color(GREEN),
        );
        ui.add_space(6.0);
    }

    // Action chips
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        if !is_local {
            let liked = snap.liked_ids.contains(&ct.video_id) || ct.is_liked;
            let disliked = snap.disliked_ids.contains(&ct.video_id);
            if thumb_up_button(ui, liked, if liked { "Remove like" } else { "Like" }) {
                let _ = cmd_tx.send(AppCommand::ToggleLike(ct.clone()));
            }
            if thumb_down_button(
                ui,
                disliked,
                if disliked {
                    "Remove dislike"
                } else {
                    "Dislike (Vault & skip)"
                },
            ) {
                let _ = cmd_tx.send(AppCommand::ToggleDislike(ct.clone()));
            }
            if ui.button("» Similar Radio").clicked() {
                let _ = cmd_tx.send(AppCommand::StartRadio(ct.clone()));
            }
        }
        let shuf = snap.config.shuffle;
        if ui
            .add(
                egui::Button::new(
                    RichText::new(if shuf { "⇄ Shuffle On" } else { "⇄ Shuffle" })
                        .size(12.0)
                        .color(if shuf { SURFACE } else { TEXT_MUTED }),
                )
                .fill(if shuf { ACCENT } else { CARD }),
            )
            .clicked()
        {
            let _ = cmd_tx.send(AppCommand::ToggleShuffle);
        }
        let ap = snap.config.autoplay_radio;
        if ui
            .add(
                egui::Button::new(
                    RichText::new(if ap { "✓ Autoplay" } else { "Autoplay" })
                        .size(12.0)
                        .color(if ap { SURFACE } else { TEXT_MUTED }),
                )
                .fill(if ap { GREEN } else { CARD }),
            )
            .clicked()
        {
            let _ = cmd_tx.send(AppCommand::ToggleAutoplay);
        }
    });
}

fn render_compact_now_playing_card(
    ui: &mut egui::Ui,
    snap: &SharedAppState,
    covers: &mut CoverCache,
) {
    let Some(ref ct) = snap.playback.current_track else {
        return;
    };
    egui::Frame::none()
        .fill(CARD)
        .stroke(egui::Stroke::new(1.0_f32, BORDER))
        .rounding(Rounding::same(8.0))
        .inner_margin(egui::Margin::same(8.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let sz = Vec2::splat(42.0);
                let mut drew = false;
                if let Some(ref url) = ct.thumbnail_url {
                    if let Some(tex) = covers.get(url) {
                        ui.add(
                            egui::Image::new(tex)
                                .fit_to_exact_size(sz)
                                .rounding(Rounding::same(5.0)),
                        );
                        drew = true;
                    }
                }
                if !drew {
                    let (rect, _) = ui.allocate_exact_size(sz, egui::Sense::hover());
                    ui.painter().rect_filled(rect, 5.0, SURFACE);
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "♪",
                        egui::FontId::proportional(18.0),
                        ACCENT,
                    );
                }
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("NOW PLAYING")
                            .size(9.5)
                            .strong()
                            .color(ACCENT),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&ct.title).size(13.0).strong().color(TEXT),
                        )
                        .truncate(),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&ct.artist).size(11.5).color(TEXT_MUTED),
                        )
                        .truncate(),
                    );
                });
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn render_now_playing_tabs(
    ui: &mut egui::Ui,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    covers: &mut CoverCache,
    tab: &mut NowPlayingTab,
    is_drawer: bool,
    queue_filter: &mut String,
    save_queue_open: &mut bool,
) {
    let up_next_start = snap.queue_index.map(|i| i + 1).unwrap_or(0);
    let up_next_count = snap.queue.len().saturating_sub(up_next_start);
    let played_count = snap.played_history.len();

    // Segmented Tab Bar
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let tabs = [
            (NowPlayingTab::UpNext, format!("Up Next ({up_next_count})")),
            (NowPlayingTab::Lyrics, "Lyrics".to_string()),
            (NowPlayingTab::Played, format!("Played ({played_count})")),
        ];
        for (t_val, lbl) in tabs {
            let active = *tab == t_val;
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(lbl)
                            .size(12.5)
                            .strong()
                            .color(if active { SURFACE } else { TEXT_MUTED }),
                    )
                    .fill(if active { ACCENT } else { CARD })
                    .rounding(Rounding::same(6.0)),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                *tab = t_val;
                if t_val == NowPlayingTab::Lyrics {
                    if let Some(ref ct) = snap.playback.current_track {
                        let _ = cmd_tx.send(AppCommand::LoadLyrics(ct.video_id.clone()));
                    }
                }
            }
        }
    });

    ui.add_space(8.0);
    ui.separator();
    ui.add_space(6.0);

    match *tab {
        NowPlayingTab::UpNext => {
            // Toolbar
            ui.horizontal(|ui| {
                if snap.config.shuffle {
                    ui.label(
                        RichText::new("⇄ Shuffled order")
                            .size(11.5)
                            .color(ACCENT),
                    );
                } else {
                    ui.label(
                        RichText::new("Upcoming queue")
                            .size(11.5)
                            .color(TEXT_DIM),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if ui
                        .add_enabled(!snap.queue.is_empty(), egui::Button::new("Clear").small())
                        .clicked()
                    {
                        let _ = cmd_tx.send(AppCommand::ClearQueue);
                    }
                    if ui
                        .add_enabled(
                            snap.queue.len() > 1,
                            egui::Button::new("Dedup").small(),
                        )
                        .on_hover_text("Remove duplicate tracks from queue")
                        .clicked()
                    {
                        let _ = cmd_tx.send(AppCommand::DeduplicateQueue);
                    }
                    if snap.is_authenticated
                        && ui
                            .add_enabled(
                                !snap.queue.is_empty(),
                                egui::Button::new("Save").small(),
                            )
                            .on_hover_text("Save current queue as a YouTube Music playlist")
                            .clicked()
                    {
                        *save_queue_open = true;
                    }
                    if is_drawer {
                        let shuf = snap.config.shuffle;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("⇄")
                                        .size(12.0)
                                        .color(if shuf { SURFACE } else { TEXT_MUTED }),
                                )
                                .fill(if shuf { ACCENT } else { CARD })
                                .small(),
                            )
                            .on_hover_text(if shuf {
                                "Shuffle: ON"
                            } else {
                                "Shuffle: OFF"
                            })
                            .clicked()
                        {
                            let _ = cmd_tx.send(AppCommand::ToggleShuffle);
                        }
                    }
                    if let Some(ref ct) = snap.playback.current_track {
                        if !ct.video_id.starts_with("local:")
                            && ui
                                .small_button("» Radio")
                                .on_hover_text("Queue similar tracks")
                                .clicked()
                        {
                            let _ = cmd_tx.send(AppCommand::StartRadio(ct.clone()));
                        }
                    }
                });
            });
            ui.add_space(6.0);

            if up_next_count == 0 {
                ui.add_space(12.0);
                ui.label(
                    RichText::new("No upcoming tracks in queue.")
                        .size(13.0)
                        .color(TEXT_MUTED),
                );
                if snap.config.autoplay_radio {
                    ui.label(
                        RichText::new("Autoplay will queue similar songs when this track ends.")
                            .size(11.5)
                            .color(TEXT_DIM),
                    );
                }
                if let Some(ref ct) = snap.playback.current_track {
                    if !ct.video_id.starts_with("local:") {
                        ui.add_space(8.0);
                        if ui.button("» Load Similar Tracks (Radio)").clicked() {
                            let _ = cmd_tx.send(AppCommand::StartRadio(ct.clone()));
                        }
                    }
                }
                return;
            }

            if up_next_count > 5 || !queue_filter.is_empty() {
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - if queue_filter.is_empty() { 4.0 } else { 30.0 })
                        .max(120.0);
                    ui.add(
                        egui::TextEdit::singleline(queue_filter)
                            .hint_text("⌕ Filter queue...")
                            .desired_width(w)
                            .margin(egui::Margin::symmetric(8.0, 4.0)),
                    );
                    if !queue_filter.is_empty()
                        && ui.small_button("✕").on_hover_text("Clear filter").clicked()
                    {
                        queue_filter.clear();
                    }
                });
                ui.add_space(4.0);
            }

            let filter_lower = queue_filter.trim().to_lowercase();
            let is_filtered = !filter_lower.is_empty();
            let visible_indices: Vec<usize> = if is_filtered {
                (up_next_start..snap.queue.len())
                    .filter(|&qi| {
                        let t = &snap.queue[qi];
                        t.title.to_lowercase().contains(&filter_lower)
                            || t.artist.to_lowercase().contains(&filter_lower)
                            || t.album.to_lowercase().contains(&filter_lower)
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let display_count = if is_filtered {
                visible_indices.len()
            } else {
                up_next_count
            };

            if is_filtered {
                ui.label(
                    RichText::new(format!(
                        "{display_count} / {up_next_count} tracks matched"
                    ))
                    .size(11.0)
                    .color(TEXT_DIM),
                );
                ui.add_space(2.0);
                if display_count == 0 {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("No queued tracks match your filter.")
                            .size(12.5)
                            .color(TEXT_MUTED),
                    );
                    return;
                }
            }

            let scroll_id = if is_drawer {
                "drawer_up_next_scroll"
            } else {
                "now_playing_up_next_scroll"
            };
            let drag_key = egui::Id::new(scroll_id).with("drag_from_idx");
            let mut drag_from: Option<usize> = if is_filtered {
                None
            } else {
                ui.ctx().data(|d| d.get_temp(drag_key)).flatten()
            };
            let pointer_pos = ui.input(|i| i.pointer.hover_pos());
            let primary_down = ui.input(|i| i.pointer.primary_down());
            let mut drop_target: Option<usize> = None;

            let queue_len = snap.queue.len();
            // Virtualized row rendering: prevents GPU cover LRU thrashing & jitter on 500+ track queues
            egui::ScrollArea::vertical()
                .id_salt(scroll_id)
                .auto_shrink([false, false])
                .show_rows(ui, 46.0, display_count, |ui, row_range| {
                    for disp_idx in row_range {
                        let queue_idx = if is_filtered {
                            visible_indices[disp_idx]
                        } else {
                            up_next_start + disp_idx
                        };
                        let rel_idx = queue_idx.saturating_sub(up_next_start);
                        let t = &snap.queue[queue_idx];
                        let is_dragging_this = drag_from == Some(queue_idx);
                        let bg = if is_dragging_this {
                            ACTIVE
                        } else if disp_idx % 2 == 1 {
                            egui::Color32::from_rgb(29, 31, 44)
                        } else {
                            egui::Color32::TRANSPARENT
                        };
                        let frame_resp = egui::Frame::none()
                            .fill(bg)
                            .rounding(6.0)
                            .inner_margin(egui::Margin::symmetric(6.0, 5.0))
                            .show(ui, |ui| {
                                ui.set_height(34.0);
                                ui.horizontal(|ui| {
                                    // Vector 6-dot drag handle for reordering (disabled while filtered)
                                    if !is_filtered {
                                        let (grip_rect, grip_resp) = ui.allocate_exact_size(
                                            Vec2::new(16.0, 32.0),
                                            egui::Sense::drag(),
                                        );
                                        let grip_resp = grip_resp
                                            .on_hover_cursor(if is_dragging_this {
                                                egui::CursorIcon::Grabbing
                                            } else {
                                                egui::CursorIcon::Grab
                                            })
                                            .on_hover_text("Drag to reorder");
                                        let dot_col = if grip_resp.hovered() || is_dragging_this {
                                            ACCENT
                                        } else {
                                            TEXT_DIM
                                        };
                                        let gc = grip_rect.center();
                                        for dx in [-2.5_f32, 2.5] {
                                            for dy in [-4.5_f32, 0.0, 4.5] {
                                                ui.painter().circle_filled(
                                                    egui::pos2(gc.x + dx, gc.y + dy),
                                                    1.25,
                                                    dot_col,
                                                );
                                            }
                                        }
                                        if grip_resp.drag_started() {
                                            drag_from = Some(queue_idx);
                                        }
                                    }

                                    if !is_drawer {
                                        ui.add_sized(
                                            Vec2::new(20.0, 32.0),
                                            egui::Label::new(
                                                RichText::new(format!("{:>2}", rel_idx + 1))
                                                    .size(11.5)
                                                    .color(TEXT_DIM),
                                            ),
                                        );
                                    }

                                    let thumb_sz = Vec2::splat(34.0);
                                    let mut drew_thumb = false;
                                    if let Some(ref url) = t.thumbnail_url {
                                        if let Some(tex) = covers.get(url) {
                                            ui.add(
                                                egui::Image::new(tex)
                                                    .fit_to_exact_size(thumb_sz)
                                                    .rounding(Rounding::same(4.0)),
                                            );
                                            drew_thumb = true;
                                        }
                                    }
                                    if !drew_thumb {
                                        let (r, _) =
                                            ui.allocate_exact_size(thumb_sz, egui::Sense::hover());
                                        ui.painter().rect_filled(r, Rounding::same(4.0), CARD);
                                    }

                                    let controls_reserve = if is_drawer { 86.0 } else { 136.0 };
                                    let info_w =
                                        (ui.available_width() - controls_reserve).max(80.0);
                                    let clicked = ui
                                        .allocate_ui_with_layout(
                                            Vec2::new(info_w, 34.0),
                                            egui::Layout::top_down(egui::Align::LEFT),
                                            |ui| {
                                                let a = ui
                                                    .add(
                                                        egui::Label::new(
                                                            RichText::new(&t.title)
                                                                .size(13.0)
                                                                .strong()
                                                                .color(TEXT),
                                                        )
                                                        .truncate()
                                                        .sense(egui::Sense::click()),
                                                    )
                                                    .on_hover_cursor(
                                                        egui::CursorIcon::PointingHand,
                                                    );
                                                let b = ui
                                                    .add(
                                                        egui::Label::new(
                                                            RichText::new(&t.artist)
                                                                .size(11.0)
                                                                .color(TEXT_MUTED),
                                                        )
                                                        .truncate()
                                                        .sense(egui::Sense::click()),
                                                    )
                                                    .on_hover_cursor(
                                                        egui::CursorIcon::PointingHand,
                                                    );
                                                a.clicked() || b.clicked()
                                            },
                                        )
                                        .inner;

                                    if clicked {
                                        let _ = cmd_tx.send(AppCommand::PlayQueueIndex(queue_idx));
                                    }

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 3.0;
                                            if ui
                                                .small_button("✕")
                                                .on_hover_text("Remove")
                                                .clicked()
                                            {
                                                let _ = cmd_tx
                                                    .send(AppCommand::RemoveFromQueue(queue_idx));
                                            }
                                            if ui
                                                .add_enabled(
                                                    queue_idx + 1 < queue_len,
                                                    egui::Button::new(
                                                        RichText::new("↓").size(11.5),
                                                    )
                                                    .small(),
                                                )
                                                .on_hover_text("Move down")
                                                .clicked()
                                            {
                                                let _ = cmd_tx.send(AppCommand::MoveQueueItem {
                                                    from: queue_idx,
                                                    to: queue_idx + 1,
                                                });
                                            }
                                            if ui
                                                .add_enabled(
                                                    queue_idx > up_next_start,
                                                    egui::Button::new(
                                                        RichText::new("↑").size(11.5),
                                                    )
                                                    .small(),
                                                )
                                                .on_hover_text("Move up")
                                                .clicked()
                                            {
                                                let _ = cmd_tx.send(AppCommand::MoveQueueItem {
                                                    from: queue_idx,
                                                    to: queue_idx - 1,
                                                });
                                            }
                                            if !is_drawer {
                                                ui.label(
                                                    RichText::new(&t.duration_text)
                                                        .size(11.0)
                                                        .monospace()
                                                        .color(TEXT_DIM),
                                                );
                                            }
                                        },
                                    );
                                });
                            })
                            .response;

                        // Drop indicator line while dragging over another row
                        if let (Some(from), Some(pos)) = (drag_from, pointer_pos) {
                            if frame_resp.rect.contains(pos) && from != queue_idx {
                                drop_target = Some(queue_idx);
                                let y = if queue_idx < from {
                                    frame_resp.rect.top()
                                } else {
                                    frame_resp.rect.bottom()
                                };
                                ui.painter().line_segment(
                                    [
                                        egui::pos2(frame_resp.rect.left() + 4.0, y),
                                        egui::pos2(frame_resp.rect.right() - 4.0, y),
                                    ],
                                    egui::Stroke::new(2.0_f32, ACCENT),
                                );
                            }
                        }
                    }
                });

            if !primary_down {
                if let (Some(from), Some(to)) = (drag_from, drop_target) {
                    if from != to {
                        let _ = cmd_tx.send(AppCommand::MoveQueueItem { from, to });
                    }
                }
                drag_from = None;
            }
            ui.ctx().data_mut(|d| d.insert_temp(drag_key, drag_from));
        }
        NowPlayingTab::Lyrics => {
            let Some(ref ct) = snap.playback.current_track else {
                ui.label(RichText::new("No track is currently playing.").color(TEXT_DIM));
                return;
            };

            // Auto-fetch lyrics when track changes while Lyrics tab is open
            if !snap.lyrics_loading
                && snap.lyrics_video_id.as_deref() != Some(ct.video_id.as_str())
            {
                let _ = cmd_tx.send(AppCommand::LoadLyrics(ct.video_id.clone()));
            }

            let scroll_id = if is_drawer {
                "drawer_lyrics_scroll"
            } else {
                "now_playing_lyrics_scroll"
            };
            let follow_key = egui::Id::new(scroll_id).with("auto_follow");
            let mut auto_follow: bool = ui
                .ctx()
                .data(|d| d.get_temp(follow_key))
                .unwrap_or(true);
            let has_synced = !snap.lyrics.synced.is_empty();

            ui.horizontal(|ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("{} — {}", ct.title, ct.artist))
                            .size(12.5)
                            .color(ACCENT),
                    )
                    .truncate(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    if ui
                        .small_button("↻")
                        .on_hover_text("Refresh lyrics")
                        .clicked()
                    {
                        let _ = cmd_tx.send(AppCommand::RefreshLyrics(ct.video_id.clone()));
                    }
                    if has_synced
                        && ui
                            .add(
                                egui::Button::new(
                                    RichText::new(if auto_follow { "● Sync" } else { "Sync" })
                                        .size(11.0)
                                        .color(if auto_follow { SURFACE } else { TEXT_MUTED }),
                                )
                                .fill(if auto_follow { ACCENT } else { CARD })
                                .small(),
                            )
                            .on_hover_text("Auto-scroll to active lyric line")
                            .clicked()
                    {
                        auto_follow = !auto_follow;
                        ui.ctx().data_mut(|d| d.insert_temp(follow_key, auto_follow));
                    }
                    if let Some(ref src) = snap.lyrics.source {
                        let badge = if has_synced {
                            format!("{src} · Synced")
                        } else {
                            src.clone()
                        };
                        ui.label(RichText::new(badge).size(10.5).color(TEXT_DIM));
                    }
                });
            });
            ui.add_space(8.0);

            if snap.lyrics_loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Fetching lyrics (LRCLIB / YT Music)...").color(TEXT_MUTED));
                });
                return;
            }

            if has_synced {
                let active_idx = crate::lyrics::active_lyric_index(
                    &snap.lyrics.synced,
                    snap.playback.position_secs,
                );
                let last_line_key = egui::Id::new(scroll_id).with("last_active_line");
                let prev_marker: Option<(String, Option<usize>)> =
                    ui.ctx().data(|d| d.get_temp(last_line_key)).flatten();
                let cur_marker = (ct.video_id.clone(), active_idx);
                let should_scroll = auto_follow && prev_marker.as_ref() != Some(&cur_marker);
                if should_scroll {
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(last_line_key, Some(cur_marker)));
                }

                let base_sz = if is_drawer { 13.5 } else { 15.5 };
                egui::ScrollArea::vertical()
                    .id_salt(scroll_id)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        for (i, line) in snap.lyrics.synced.iter().enumerate() {
                            let is_active = active_idx == Some(i);
                            let is_past = active_idx.map(|a| i < a).unwrap_or(false);
                            let text_col = if is_active {
                                TEXT
                            } else if is_past {
                                TEXT_DIM
                            } else {
                                TEXT_MUTED
                            };
                            let frame_bg = if is_active {
                                ACTIVE
                            } else {
                                egui::Color32::TRANSPARENT
                            };
                            let resp = egui::Frame::none()
                                .fill(frame_bg)
                                .rounding(6.0)
                                .inner_margin(egui::Margin::symmetric(8.0, 5.0))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    let mut rt = RichText::new(&line.text)
                                        .size(if is_active { base_sz + 1.5 } else { base_sz })
                                        .color(text_col);
                                    if is_active {
                                        rt = rt.strong();
                                    }
                                    ui.add(
                                        egui::Label::new(rt)
                                            .wrap()
                                            .sense(egui::Sense::click()),
                                    )
                                })
                                .inner;

                            let secs = line.time_secs.round() as u64;
                            let tip = format!("Jump to {}:{:02}", secs / 60, secs % 60);
                            let resp = resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(tip);
                            if resp.clicked() {
                                let _ = cmd_tx.send(AppCommand::Seek(line.time_secs));
                            }
                            if is_active && should_scroll {
                                resp.scroll_to_me(Some(egui::Align::Center));
                            }
                        }
                    });
            } else if let Some(ref text) = snap.lyrics.plain {
                egui::ScrollArea::vertical()
                    .id_salt(scroll_id)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(text)
                                .size(if is_drawer { 13.5 } else { 15.0 })
                                .color(TEXT),
                        );
                    });
            } else {
                ui.label(
                    RichText::new("No lyrics found on LRCLIB or YouTube Music for this track.")
                        .color(TEXT_DIM),
                );
            }
        }
        NowPlayingTab::Played => {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Previous steps back through this list")
                        .size(11.5)
                        .color(TEXT_DIM),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            !snap.played_history.is_empty(),
                            egui::Button::new("Clear").small(),
                        )
                        .clicked()
                    {
                        let _ = cmd_tx.send(AppCommand::ClearPlayedHistory);
                    }
                });
            });
            ui.add_space(6.0);

            if snap.played_history.is_empty() {
                ui.add_space(12.0);
                ui.label(
                    RichText::new("No tracks played yet in this session.")
                        .size(13.0)
                        .color(TEXT_MUTED),
                );
                return;
            }

            let scroll_id = if is_drawer {
                "drawer_played_scroll"
            } else {
                "now_playing_played_scroll"
            };
            let hist_len = snap.played_history.len();
            egui::ScrollArea::vertical()
                .id_salt(scroll_id)
                .auto_shrink([false, false])
                .show_rows(ui, 46.0, hist_len, |ui, row_range| {
                    for disp_idx in row_range {
                        let orig_idx = hist_len - 1 - disp_idx;
                        let t = &snap.played_history[orig_idx];
                        let bg = if disp_idx % 2 == 1 {
                            egui::Color32::from_rgb(29, 31, 44)
                        } else {
                            egui::Color32::TRANSPARENT
                        };
                        egui::Frame::none()
                            .fill(bg)
                            .rounding(6.0)
                            .inner_margin(egui::Margin::symmetric(6.0, 5.0))
                            .show(ui, |ui| {
                                ui.set_height(34.0);
                                ui.horizontal(|ui| {
                                    let thumb_sz = Vec2::splat(34.0);
                                    let mut drew_thumb = false;
                                    if let Some(ref url) = t.thumbnail_url {
                                        if let Some(tex) = covers.get(url) {
                                            ui.add(
                                                egui::Image::new(tex)
                                                    .fit_to_exact_size(thumb_sz)
                                                    .rounding(Rounding::same(4.0)),
                                            );
                                            drew_thumb = true;
                                        }
                                    }
                                    if !drew_thumb {
                                        let (r, _) =
                                            ui.allocate_exact_size(thumb_sz, egui::Sense::hover());
                                        ui.painter().rect_filled(r, Rounding::same(4.0), CARD);
                                    }

                                    let info_w = (ui.available_width() - 56.0).max(90.0);
                                    let clicked = ui
                                        .allocate_ui_with_layout(
                                            Vec2::new(info_w, 34.0),
                                            egui::Layout::top_down(egui::Align::LEFT),
                                            |ui| {
                                                let a = ui
                                                    .add(
                                                        egui::Label::new(
                                                            RichText::new(&t.title)
                                                                .size(13.0)
                                                                .strong()
                                                                .color(TEXT),
                                                        )
                                                        .truncate()
                                                        .sense(egui::Sense::click()),
                                                    )
                                                    .on_hover_cursor(
                                                        egui::CursorIcon::PointingHand,
                                                    );
                                                let b = ui
                                                    .add(
                                                        egui::Label::new(
                                                            RichText::new(&t.artist)
                                                                .size(11.0)
                                                                .color(TEXT_MUTED),
                                                        )
                                                        .truncate()
                                                        .sense(egui::Sense::click()),
                                                    )
                                                    .on_hover_cursor(
                                                        egui::CursorIcon::PointingHand,
                                                    );
                                                a.clicked() || b.clicked()
                                            },
                                        )
                                        .inner;

                                    if clicked {
                                        let _ = cmd_tx.send(AppCommand::PlayFromHistory(orig_idx));
                                    }

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(&t.duration_text)
                                                    .size(11.0)
                                                    .monospace()
                                                    .color(TEXT_DIM),
                                            );
                                        },
                                    );
                                });
                            });
                    }
                });
        }
    }
}

// --- SETTINGS VIEW ---

pub fn render_settings(
    ui: &mut egui::Ui,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    new_blocked_shelf: &mut String,
    manual_cookie_input: &mut String,
) {
    ui.label(RichText::new("Settings").size(22.0).strong().color(TEXT));
    ui.add_space(10.0);

    egui::ScrollArea::vertical()
        .id_salt("settings_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // 1. Account & Browser Cookie Sync
            section_card(ui, "YouTube Music Account (Zen / Firefox Cookies)", |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Status:").color(TEXT_MUTED));
                    ui.label(
                        RichText::new(&snap.auth_label)
                            .strong()
                            .color(if snap.is_authenticated { GREEN } else { RED }),
                    );
                });
                ui.add_space(6.0);

                ui.label(
                    RichText::new("Detected browser profiles (read via read-only copy, never locks Zen):")
                        .size(12.0)
                        .color(TEXT_DIM),
                );
                ui.add_space(4.0);

                for prof in &snap.browser_profiles {
                    let is_active = snap.auth_label == prof.label;
                    ui.horizontal(|ui| {
                        let btn_text = if is_active {
                            format!("✓ {}", prof.label)
                        } else {
                            prof.label.clone()
                        };
                        if ui
                            .add(
                                egui::Button::new(btn_text)
                                    .fill(if is_active { ACTIVE } else { CARD }),
                            )
                            .clicked()
                        {
                            manual_cookie_input.clear();
                            let _ = cmd_tx.send(AppCommand::ReloadAuth {
                                preferred_profile: Some(prof.label.clone()),
                                manual_cookie: None,
                            });
                        }
                    });
                }

                if !snap.accounts.is_empty() {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("YouTube Channel / Brand Account:")
                            .size(12.5)
                            .strong()
                            .color(TEXT),
                    );
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        for acc in &snap.accounts {
                            let is_sel = snap.active_page_id == acc.page_id;
                            let lbl = if is_sel {
                                format!("✓ {}", acc.display_label())
                            } else {
                                acc.display_label()
                            };
                            if ui
                                .add(
                                    egui::Button::new(lbl)
                                        .fill(if is_sel { ACTIVE } else { CARD }),
                                )
                                .clicked()
                            {
                                let _ =
                                    cmd_tx.send(AppCommand::SelectAccount(acc.page_id.clone()));
                            }
                        }
                    });
                }

                ui.add_space(8.0);
                ui.collapsing("Manual Cookie Header (optional fallback)", |ui| {
                    ui.add(
                        egui::TextEdit::singleline(manual_cookie_input)
                            .password(true)
                            .hint_text("SAPISID=...; SID=...; HSID=..."),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("Connect with Manual Cookie").clicked() {
                            let _ = cmd_tx.send(AppCommand::ReloadAuth {
                                preferred_profile: snap.config.preferred_zen_profile.clone(),
                                manual_cookie: Some(manual_cookie_input.clone()),
                            });
                        }
                        if ui.button("Clear & Use Auto").clicked() {
                            manual_cookie_input.clear();
                            let _ = cmd_tx.send(AppCommand::ReloadAuth {
                                preferred_profile: None,
                                manual_cookie: None,
                            });
                        }
                    });
                });
            });

            ui.add_space(12.0);

            // 2. Desktop & Playback
            let mut cfg = snap.config.clone();
            let mut cfg_changed = false;

            section_card(ui, "Desktop & Playback (KDE Plasma)", |ui| {
                if ui
                    .checkbox(
                        &mut cfg.close_to_tray,
                        "Keep playing in system tray when window is closed",
                    )
                    .changed()
                {
                    cfg_changed = true;
                }
                if ui
                    .checkbox(
                        &mut cfg.autoplay_radio,
                        "Auto-queue similar tracks via YouTube Music Radio when queue ends (Autoplay)",
                    )
                    .changed()
                {
                    cfg_changed = true;
                }
                if ui
                    .checkbox(
                        &mut cfg.normalize_loudness,
                        "Loudness normalization (loudnessDb — evens out volume across tracks)",
                    )
                    .changed()
                {
                    cfg_changed = true;
                }
                if ui
                    .checkbox(
                        &mut cfg.sponsorblock_enabled,
                        "SponsorBlock (music_offtopic — auto-skip non-music intros/skits in music videos)",
                    )
                    .changed()
                {
                    cfg_changed = true;
                }
                if ui
                    .checkbox(
                        &mut cfg.discovery_mode,
                        "Fresh Discovery Mode (hide rated/listened tracks from Discovery Vault)",
                    )
                    .changed()
                {
                    cfg_changed = true;
                }
                if ui
                    .checkbox(
                        &mut cfg.vault_hide_listened_70,
                        "Auto-add unrated tracks listened >= 70% to Discovery Vault",
                    )
                    .changed()
                {
                    cfg_changed = true;
                }
                if ui
                    .checkbox(
                        &mut cfg.auto_pause_on_sink_change,
                        "Auto-pause when Bluetooth/headphones disconnect to laptop speakers",
                    )
                    .changed()
                {
                    cfg_changed = true;
                }
                if ui
                    .checkbox(
                        &mut cfg.auto_easyeffects_preset,
                        "Auto-select matching EasyEffects headphone preset on playback",
                    )
                    .changed()
                {
                    cfg_changed = true;
                }
                if cfg.auto_easyeffects_preset {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Headphone → EasyEffects preset rules (substring match on PipeWire sink name):")
                            .size(11.5)
                            .color(TEXT_MUTED),
                    );
                    let mut remove_rule_idx: Option<usize> = None;
                    for (idx, rule) in cfg.easyeffects_sink_rules.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "\"{}\"  →  {}",
                                    rule.sink_match, rule.preset_name
                                ))
                                .size(12.0)
                                .monospace()
                                .color(TEXT),
                            );
                            if ui
                                .small_button("✕")
                                .on_hover_text("Remove rule")
                                .clicked()
                            {
                                remove_rule_idx = Some(idx);
                            }
                        });
                    }
                    if let Some(i) = remove_rule_idx {
                        cfg.easyeffects_sink_rules.remove(i);
                        cfg_changed = true;
                    }

                    let sink_key = egui::Id::new("settings_new_ee_sink");
                    let preset_key = egui::Id::new("settings_new_ee_preset");
                    let mut new_sink: String = ui
                        .ctx()
                        .data(|d| d.get_temp(sink_key))
                        .unwrap_or_default();
                    let mut new_preset: String = ui
                        .ctx()
                        .data(|d| d.get_temp(preset_key))
                        .unwrap_or_default();

                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut new_sink)
                                .hint_text("Device keyword (e.g. wh-1000)")
                                .desired_width(180.0),
                        );
                        ui.label(RichText::new("→").color(TEXT_DIM));
                        if snap.easyeffects_presets.is_empty() {
                            ui.add(
                                egui::TextEdit::singleline(&mut new_preset)
                                    .hint_text("EasyEffects preset name")
                                    .desired_width(170.0),
                            );
                        } else {
                            let selected_lbl = if new_preset.is_empty() {
                                "Select preset...".to_string()
                            } else {
                                new_preset.clone()
                            };
                            egui::ComboBox::from_id_salt("settings_ee_preset_combo")
                                .selected_text(selected_lbl)
                                .width(175.0)
                                .show_ui(ui, |ui| {
                                    for p in &snap.easyeffects_presets {
                                        ui.selectable_value(&mut new_preset, p.clone(), p);
                                    }
                                });
                        }
                        let can_add = !new_sink.trim().is_empty() && !new_preset.trim().is_empty();
                        if ui
                            .add_enabled(can_add, egui::Button::new("+ Add").small())
                            .clicked()
                        {
                            cfg.easyeffects_sink_rules.push(crate::models::SinkPresetRule {
                                sink_match: new_sink.trim().to_string(),
                                preset_name: new_preset.trim().to_string(),
                            });
                            new_sink.clear();
                            new_preset.clear();
                            cfg_changed = true;
                        }
                    });
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(sink_key, new_sink);
                        d.insert_temp(preset_key, new_preset);
                    });
                }
                ui.add_space(4.0);
                ui.label(
                    RichText::new("MPRIS2 service (org.mpris.MediaPlayer2.kmusic) and direct PipeWire audio output are active (never triggers game-mode mpv rule).")
                        .size(11.5)
                        .color(TEXT_DIM),
                );
            });

            ui.add_space(12.0);

            // 2b. Local Audio LRU Cache
            section_card(ui, "Local Audio Cache & Instant Seek (~/.cache/kmusic/audio)", |ui| {
                if ui
                    .checkbox(
                        &mut cfg.audio_cache_enabled,
                        "Cache played tracks locally (instant seek + offline replay)",
                    )
                    .changed()
                {
                    cfg_changed = true;
                }
                let mb = snap.audio_cache_bytes as f64 / (1024.0 * 1024.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Used: {:.1} MB / {} MB ({} tracks)",
                            mb, cfg.audio_cache_max_mb, snap.audio_cache_count
                        ))
                        .size(12.5)
                        .color(TEXT_MUTED),
                    );
                    if ui.button("Clear Cache").clicked() {
                        let _ = cmd_tx.send(AppCommand::ClearAudioCache);
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Max size:").size(12.0).color(TEXT_DIM));
                    for preset_mb in [256u64, 512, 1024, 2048] {
                        let selected = cfg.audio_cache_max_mb == preset_mb;
                        let lbl = if preset_mb >= 1024 {
                            format!("{} GB", preset_mb / 1024)
                        } else {
                            format!("{preset_mb} MB")
                        };
                        if ui
                            .add(
                                egui::Button::new(lbl)
                                    .fill(if selected { ACTIVE } else { CARD }),
                            )
                            .clicked()
                        {
                            cfg.audio_cache_max_mb = preset_mb;
                            cfg_changed = true;
                        }
                    }
                });
            });

            ui.add_space(12.0);

            // 3. Home Shelf Cleaner (ytmusic-cleaner native integration!)
            section_card(ui, "Home Shelf Filter (ytmusic-cleaner)", |ui| {
                if ui
                    .checkbox(
                        &mut cfg.clean_home_shelves,
                        "Hide noisy YouTube Music home shelves",
                    )
                    .changed()
                {
                    cfg_changed = true;
                }
                ui.add_space(6.0);

                let mut remove_idx = None;
                ui.horizontal_wrapped(|ui| {
                    for (i, pat) in cfg.blocked_shelf_titles.iter().enumerate() {
                        egui::Frame::none()
                            .fill(SURFACE)
                            .stroke(egui::Stroke::new(1.0_f32, BORDER))
                            .rounding(12.0)
                            .inner_margin(egui::Margin::symmetric(8.0, 3.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(pat).size(11.5).color(TEXT_MUTED));
                                    if ui.small_button("✕").clicked() {
                                        remove_idx = Some(i);
                                    }
                                });
                            });
                    }
                });
                if let Some(i) = remove_idx {
                    cfg.blocked_shelf_titles.remove(i);
                    cfg_changed = true;
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(new_blocked_shelf)
                            .hint_text("Add shelf title to hide..."),
                    );
                    if ui.button("Add").clicked() && !new_blocked_shelf.trim().is_empty() {
                        cfg.blocked_shelf_titles
                            .push(new_blocked_shelf.trim().to_lowercase());
                        new_blocked_shelf.clear();
                        cfg_changed = true;
                    }
                });
            });

            if cfg_changed {
                let _ = cmd_tx.send(AppCommand::UpdateConfig(cfg));
            }

            ui.add_space(12.0);

            // 4. Shortcuts reference
            section_card(ui, "Keyboard Shortcuts", |ui| {
                let rows = [
                    ("Space", "Play / Pause"),
                    ("N / P", "Next / Previous track"),
                    ("← / →", "Seek back / forward 5 seconds"),
                    ("Alt+← / Alt+→", "Previous / Next page (or mouse back/forward)"),
                    ("↑ / ↓", "Volume +5% / -5%"),
                    ("M", "Mute / Unmute"),
                    ("Q / L", "Toggle Up Next / Lyrics side panel"),
                    ("Ctrl+K", "Quick command & search palette"),
                    ("Ctrl+F or /", "Focus search input"),
                    ("Ctrl+Q", "Quit application completely"),
                    ("Meta+Shift+M", "Global: Show / hide KMusic window"),
                    ("Meta+Alt+L", "Global: Like / unlike current track (+ OSD)"),
                    ("Meta+Alt+D", "Global: Dislike, vault & skip track (+ OSD)"),
                    ("Meta+Alt+S", "Global: Shazam system audio (+ notification)"),
                ];
                for (k, desc) in rows {
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            Vec2::new(128.0, 18.0),
                            egui::Label::new(
                                RichText::new(k).monospace().strong().color(ACCENT),
                            ),
                        );
                        ui.label(RichText::new(desc).color(TEXT_MUTED));
                    });
                }
            });
        });
}

fn section_card(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::none()
        .fill(CARD)
        .stroke(egui::Stroke::new(1.0_f32, BORDER))
        .rounding(8.0)
        .inner_margin(egui::Margin::same(12.0))
        .show(ui, |ui| {
            ui.label(RichText::new(title).size(15.0).strong().color(TEXT));
            ui.add_space(6.0);
            body(ui);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_should_fire_hover_prefetch_does_not_deadlock() {
        let ctx = egui::Context::default();
        // Regression test: previously calling ctx.request_repaint_after inside ctx.data_mut deadlocked!
        assert!(!should_fire_hover_prefetch(&ctx, "vid_a"));
        assert!(!should_fire_hover_prefetch(&ctx, "vid_b"));
    }
}
