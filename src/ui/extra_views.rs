use crate::controller::{AppCommand, SharedAppState, VaultBucket};
use crate::covers::CoverCache;
use crate::downloads::downloads_dir;
use crate::models::{DownloadFormat, EqPreset, SearchFilter, Track, EQ_FREQS};
use crate::theme::{
    ACCENT, ACCENT_PURPLE, ACTIVE, BORDER, CARD, CYAN, GREEN, RED, SURFACE, TEXT, TEXT_DIM,
    TEXT_MUTED, YELLOW,
};
use crate::ui::icons::{thumb_down_button, thumb_up_button};
use crate::ui::views::{render_card, render_track_row};
use crate::ui::ActivePage;
use crossbeam_channel::Sender;
use eframe::egui::{self, RichText, Rounding, Vec2};
use rand::seq::SliceRandom;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OfflineTab {
    #[default]
    Downloads,
    Cache,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VaultTab {
    #[default]
    Liked,
    Disliked,
    Listened,
}

// --- ARTIST VIEW ---

pub fn render_artist(
    ui: &mut egui::Ui,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    covers: &mut CoverCache,
    page: &mut ActivePage,
    search_query: &mut String,
) {
    if snap.artist_loading {
        ui.centered_and_justified(|ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Loading artist page...").color(TEXT_MUTED));
            });
        });
        return;
    }

    let Some(ref artist) = snap.active_artist else {
        ui.label(RichText::new("Failed to load artist info.").color(TEXT_DIM));
        return;
    };

    egui::ScrollArea::vertical()
        .id_salt("artist_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Header
            ui.horizontal(|ui| {
                let sz = Vec2::splat(96.0);
                let mut drew = false;
                if let Some(ref url) = artist.thumbnail_url {
                    if let Some(tex) = covers.get(url) {
                        ui.add(
                            egui::Image::new(tex)
                                .fit_to_exact_size(sz)
                                .rounding(Rounding::same(48.0)),
                        );
                        drew = true;
                    }
                }
                if !drew {
                    let (rect, _) = ui.allocate_exact_size(sz, egui::Sense::hover());
                    ui.painter().circle_filled(rect.center(), 46.0, CARD);
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "♪",
                        egui::FontId::proportional(34.0),
                        ACCENT,
                    );
                }

                ui.add_space(12.0);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(&artist.name)
                            .size(24.0)
                            .strong()
                            .color(TEXT),
                    );
                    if !artist.subscribers.is_empty() {
                        ui.label(
                            RichText::new(&artist.subscribers)
                                .size(12.0)
                                .color(TEXT_MUTED),
                        );
                    }
                    if !artist.description.is_empty() {
                        let short: String = artist.description.chars().take(180).collect();
                        ui.label(RichText::new(short).size(11.5).color(TEXT_DIM));
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                !artist.top_songs.is_empty(),
                                egui::Button::new(
                                    RichText::new("▶").size(14.0).strong().color(SURFACE),
                                )
                                .fill(ACCENT)
                                .min_size(Vec2::new(34.0, 26.0)),
                            )
                            .on_hover_text("Play Top Songs")
                            .clicked()
                        {
                            let _ = cmd_tx.send(AppCommand::PlayTrack {
                                track: artist.top_songs[0].clone(),
                                replace_queue: Some(artist.top_songs.clone()),
                                start_index: Some(0),
                            });
                        }
                        if ui
                            .add_enabled(
                                !artist.top_songs.is_empty(),
                                egui::Button::new(RichText::new("⇄").size(14.0))
                                    .min_size(Vec2::new(30.0, 26.0)),
                            )
                            .on_hover_text("Shuffle")
                            .clicked()
                        {
                            let mut sh = artist.top_songs.clone();
                            sh.shuffle(&mut rand::thread_rng());
                            let _ = cmd_tx.send(AppCommand::PlayTrack {
                                track: sh[0].clone(),
                                replace_queue: Some(sh),
                                start_index: Some(0),
                            });
                        }
                        if ui
                            .add(
                                egui::Button::new(RichText::new("↗").size(14.0))
                                    .min_size(Vec2::new(30.0, 26.0)),
                            )
                            .on_hover_text("Copy artist link")
                            .clicked()
                        {
                            let url = format!("https://music.youtube.com/channel/{}", artist.browse_id);
                            ui.ctx().copy_text(url);
                            let _ = cmd_tx.send(AppCommand::ShowToast("Artist link copied".into()));
                        }
                    });
                });
            });

            ui.add_space(14.0);
            ui.separator();
            ui.add_space(8.0);

            if !artist.top_songs.is_empty() {
                ui.label(
                    RichText::new(format!("Top Songs ({})", artist.top_songs.len()))
                        .size(16.0)
                        .strong()
                        .color(TEXT),
                );
                ui.add_space(6.0);
                for (i, t) in artist.top_songs.iter().enumerate() {
                    render_track_row(
                        ui,
                        i,
                        t,
                        snap,
                        cmd_tx,
                        covers,
                        Some(&artist.top_songs),
                        None,
                        page,
                        search_query,
                    );
                }
                ui.add_space(16.0);
            }

            if !artist.albums.is_empty() {
                ui.label(RichText::new("Albums").size(16.0).strong().color(TEXT));
                ui.add_space(6.0);
                egui::ScrollArea::horizontal()
                    .id_salt("artist_albums")
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            for p in &artist.albums {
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
                    });
                ui.add_space(16.0);
            }

            if !artist.singles.is_empty() {
                ui.label(RichText::new("Singles").size(16.0).strong().color(TEXT));
                ui.add_space(6.0);
                egui::ScrollArea::horizontal()
                    .id_salt("artist_singles")
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            for p in &artist.singles {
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
                    });
                ui.add_space(16.0);
            }

            if !artist.related_artists.is_empty() {
                ui.label(
                    RichText::new("Related Artists")
                        .size(16.0)
                        .strong()
                        .color(TEXT),
                );
                ui.add_space(6.0);
                egui::ScrollArea::horizontal()
                    .id_salt("artist_related")
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            for a in &artist.related_artists {
                                if render_card(
                                    ui,
                                    &a.name,
                                    &a.subtitle,
                                    a.thumbnail_url.as_deref(),
                                    true,
                                    covers,
                                ) {
                                    *page = ActivePage::Artist(a.browse_id.clone());
                                    let _ = cmd_tx.send(AppCommand::LoadArtist(a.browse_id.clone()));
                                }
                            }
                        });
                    });
            }
        });
}

// --- OFFLINE: DOWNLOADS + CACHE VIEW ---

pub fn render_offline(
    ui: &mut egui::Ui,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    covers: &mut CoverCache,
    tab: &mut OfflineTab,
) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Downloads & Local Cache")
                .size(22.0)
                .strong()
                .color(TEXT),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(
                    egui::Button::new(RichText::new("↻").size(14.0))
                        .min_size(Vec2::new(28.0, 26.0)),
                )
                .on_hover_text("Refresh")
                .clicked()
            {
                let _ = cmd_tx.send(AppCommand::RefreshOfflineLibrary);
            }
            if ui
                .add(
                    egui::Button::new(RichText::new("↗").size(14.0))
                        .min_size(Vec2::new(28.0, 26.0)),
                )
                .on_hover_text("Open downloads folder")
                .clicked()
            {
                let dir = downloads_dir();
                let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
            }
        });
    });
    ui.add_space(6.0);

    // Tab bar + default download format
    ui.horizontal(|ui| {
        for (t, lbl) in [
            (
                OfflineTab::Downloads,
                format!("Downloads ({})", snap.downloaded_files.len()),
            ),
            (
                OfflineTab::Cache,
                format!(
                    "Local Cache ({} • {:.1} MB)",
                    snap.cached_tracks.len(),
                    snap.audio_cache_bytes as f64 / (1024.0 * 1024.0)
                ),
            ),
        ] {
            let active = *tab == t;
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(lbl)
                            .size(13.0)
                            .color(if active { SURFACE } else { TEXT_MUTED }),
                    )
                    .fill(if active { ACCENT } else { CARD })
                    .rounding(Rounding::same(8.0)),
                )
                .clicked()
            {
                *tab = t;
            }
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let cur_fmt = snap.config.download_format;
            for fmt in [DownloadFormat::M4a, DownloadFormat::Mp3, DownloadFormat::Opus] {
                let sel = cur_fmt == fmt;
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(fmt.short_label())
                                .size(11.5)
                                .color(if sel { SURFACE } else { TEXT_MUTED }),
                        )
                        .fill(if sel { GREEN } else { CARD })
                        .rounding(Rounding::same(6.0)),
                    )
                    .on_hover_text(fmt.label())
                    .clicked()
                {
                    let mut cfg = snap.config.clone();
                    cfg.download_format = fmt;
                    let _ = cmd_tx.send(AppCommand::UpdateConfig(cfg));
                }
            }
        });
    });

    ui.add_space(8.0);
    ui.separator();
    ui.add_space(6.0);

    match *tab {
        OfflineTab::Downloads => {
            if !snap.downloading_ids.is_empty() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new(format!(
                            "Downloading / converting {} track(s)...",
                            snap.downloading_ids.len()
                        ))
                        .color(ACCENT),
                    );
                });
                ui.add_space(6.0);
            }

            if snap.downloaded_files.is_empty() {
                ui.label(RichText::new("No downloads yet.").color(TEXT_DIM));
                return;
            }

            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("▶").size(14.0).strong().color(SURFACE))
                            .fill(ACCENT)
                            .min_size(Vec2::new(34.0, 26.0)),
                    )
                    .on_hover_text("Play All")
                    .clicked()
                {
                    let tracks: Vec<Track> = snap
                        .downloaded_files
                        .iter()
                        .map(|d| d.to_local_track())
                        .collect();
                    if let Some(first) = tracks.first().cloned() {
                        let _ = cmd_tx.send(AppCommand::PlayTrack {
                            track: first,
                            replace_queue: Some(tracks),
                            start_index: Some(0),
                        });
                    }
                }
            });
            ui.add_space(8.0);

            egui::ScrollArea::vertical()
                .id_salt("offline_downloads_scroll")
                .auto_shrink([false, false])
                .show_rows(ui, 54.0, snap.downloaded_files.len(), |ui, row_range| {
                    for idx in row_range {
                        let item = &snap.downloaded_files[idx];
                        egui::Frame::none()
                            .fill(CARD)
                            .stroke(egui::Stroke::new(1.0_f32, BORDER))
                            .rounding(6.0)
                            .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                            .show(ui, |ui| {
                                ui.set_height(38.0);
                                ui.horizontal(|ui| {
                                    let thumb_sz = Vec2::splat(36.0);
                                    let mut drew = false;
                                    if let Some(ref url) = item.thumbnail_url {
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
                                        let (r, _) =
                                            ui.allocate_exact_size(thumb_sz, egui::Sense::hover());
                                        ui.painter().rect_filled(r, Rounding::same(4.0), SURFACE);
                                    }
                                    let text_w = (ui.available_width() - 120.0).max(120.0);
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(text_w, 36.0),
                                        egui::Layout::top_down(egui::Align::LEFT),
                                        |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&item.title)
                                                        .size(13.5)
                                                        .strong()
                                                        .color(TEXT),
                                                )
                                                .truncate(),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(format!(
                                                        "{}  •  {}  •  {:.1} MB",
                                                        item.artist,
                                                        item.format,
                                                        item.size_bytes as f64 / (1024.0 * 1024.0)
                                                    ))
                                                    .size(11.5)
                                                    .color(TEXT_MUTED),
                                                )
                                                .truncate(),
                                            );
                                        },
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .small_button("✕")
                                                .on_hover_text("Delete file from disk")
                                                .clicked()
                                            {
                                                let _ = cmd_tx.send(
                                                    AppCommand::DeleteDownloadedFile(
                                                        item.path.clone(),
                                                    ),
                                                );
                                            }
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new("▶").color(SURFACE),
                                                    )
                                                    .fill(ACCENT)
                                                    .small(),
                                                )
                                                .on_hover_text("Play")
                                                .clicked()
                                            {
                                                let _ = cmd_tx
                                                    .send(AppCommand::PlayLocalFile(item.clone()));
                                            }
                                        },
                                    );
                                });
                            });
                    }
                });
        }
        OfflineTab::Cache => {
            if snap.cached_tracks.is_empty() {
                ui.label(RichText::new("Cache is empty.").color(TEXT_DIM));
                return;
            }

            ui.horizontal(|ui| {
                let all_tracks: Vec<Track> =
                    snap.cached_tracks.iter().map(|c| c.track.clone()).collect();
                if ui
                    .add(
                        egui::Button::new(RichText::new("▶").size(14.0).strong().color(SURFACE))
                            .fill(ACCENT)
                            .min_size(Vec2::new(34.0, 26.0)),
                    )
                    .on_hover_text("Play All")
                    .clicked()
                {
                    let _ = cmd_tx.send(AppCommand::PlayTrack {
                        track: all_tracks[0].clone(),
                        replace_queue: Some(all_tracks.clone()),
                        start_index: Some(0),
                    });
                }
                if ui
                    .add(
                        egui::Button::new(RichText::new("⇄").size(14.0))
                            .min_size(Vec2::new(30.0, 26.0)),
                    )
                    .on_hover_text("Shuffle")
                    .clicked()
                {
                    let mut sh = all_tracks;
                    sh.shuffle(&mut rand::thread_rng());
                    let _ = cmd_tx.send(AppCommand::PlayTrack {
                        track: sh[0].clone(),
                        replace_queue: Some(sh),
                        start_index: Some(0),
                    });
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("✕").size(13.0))
                                .min_size(Vec2::new(28.0, 26.0)),
                        )
                        .on_hover_text("Clear local cache")
                        .clicked()
                    {
                        let _ = cmd_tx.send(AppCommand::ClearAudioCache);
                    }
                });
            });
            ui.add_space(8.0);

            let fmt = snap.config.download_format;
            egui::ScrollArea::vertical()
                .id_salt("offline_cache_scroll")
                .auto_shrink([false, false])
                .show_rows(ui, 54.0, snap.cached_tracks.len(), |ui, row_range| {
                    for i in row_range {
                        let entry = &snap.cached_tracks[i];
                        egui::Frame::none()
                            .fill(CARD)
                            .stroke(egui::Stroke::new(1.0_f32, BORDER))
                            .rounding(6.0)
                            .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                            .show(ui, |ui| {
                                ui.set_height(38.0);
                                ui.horizontal(|ui| {
                                    let thumb_sz = Vec2::splat(36.0);
                                    let mut drew = false;
                                    if let Some(ref url) = entry.track.thumbnail_url {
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
                                        let (r, _) =
                                            ui.allocate_exact_size(thumb_sz, egui::Sense::hover());
                                        ui.painter().rect_filled(r, Rounding::same(4.0), SURFACE);
                                    }
                                    let text_w = (ui.available_width() - 180.0).max(120.0);
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(text_w, 36.0),
                                        egui::Layout::top_down(egui::Align::LEFT),
                                        |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&entry.track.title)
                                                        .size(13.5)
                                                        .strong()
                                                        .color(TEXT),
                                                )
                                                .truncate(),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(format!(
                                                        "{}  •  {:.1} MB",
                                                        entry.track.artist,
                                                        entry.size_bytes as f64 / (1024.0 * 1024.0)
                                                    ))
                                                    .size(11.5)
                                                    .color(TEXT_MUTED),
                                                )
                                                .truncate(),
                                            );
                                        },
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .small_button("✕")
                                                .on_hover_text("Remove from cache")
                                                .clicked()
                                            {
                                                let _ = cmd_tx.send(
                                                    AppCommand::RemoveCachedTrack(
                                                        entry.track.video_id.clone(),
                                                    ),
                                                );
                                            }
                                            if ui
                                                .small_button(format!("↓ {}", fmt.short_label()))
                                                .on_hover_text(format!(
                                                    "Save to ~/Downloads/Vesper as {}",
                                                    fmt.short_label()
                                                ))
                                                .clicked()
                                            {
                                                let _ = cmd_tx.send(AppCommand::DownloadTrack {
                                                    track: entry.track.clone(),
                                                    format: fmt,
                                                });
                                            }
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new("▶").color(SURFACE),
                                                    )
                                                    .fill(ACCENT)
                                                    .small(),
                                                )
                                                .on_hover_text("Play")
                                                .clicked()
                                            {
                                                let queue_tracks: Vec<Track> = snap
                                                    .cached_tracks
                                                    .iter()
                                                    .map(|c| c.track.clone())
                                                    .collect();
                                                let _ = cmd_tx.send(AppCommand::PlayTrack {
                                                    track: entry.track.clone(),
                                                    replace_queue: Some(queue_tracks),
                                                    start_index: Some(i),
                                                });
                                            }
                                        },
                                    );
                                });
                            });
                    }
                });
        }
    }
}

// --- DISCOVERY VAULT (KEŞİF KASASI) VIEW ---

pub fn render_vault(
    ui: &mut egui::Ui,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    covers: &mut CoverCache,
    tab: &mut VaultTab,
    vault_filter: &mut String,
) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Discovery Vault")
                .size(22.0)
                .strong()
                .color(TEXT),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let on = snap.config.discovery_mode;
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(if on { "✓ Fresh" } else { "Fresh" })
                            .strong()
                            .color(if on { SURFACE } else { TEXT_MUTED }),
                    )
                    .fill(if on { GREEN } else { CARD }),
                )
                .on_hover_text("Fresh Discovery Mode — hide seen tracks from Home & Radio")
                .clicked()
            {
                let _ = cmd_tx.send(AppCommand::ToggleDiscoveryMode);
            }

            if snap.vault_syncing {
                ui.spinner();
            } else if snap.is_authenticated
                && ui
                    .add(
                        egui::Button::new(RichText::new("↻").size(14.0))
                            .min_size(Vec2::new(28.0, 26.0)),
                    )
                    .on_hover_text("Sync liked & disliked tracks from YouTube Music")
                    .clicked()
            {
                let _ = cmd_tx.send(AppCommand::SyncVaultFromAccount);
            }
        });
    });

    ui.add_space(4.0);
    let mut hide_70 = snap.config.vault_hide_listened_70;
    if ui
        .checkbox(&mut hide_70, "Auto-add >= 70% listened")
        .changed()
    {
        let mut cfg = snap.config.clone();
        cfg.vault_hide_listened_70 = hide_70;
        let _ = cmd_tx.send(AppCommand::UpdateConfig(cfg));
    }

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        for (t, lbl, col) in [
            (
                VaultTab::Liked,
                format!("Liked ({})", snap.vault.liked.len()),
                ACCENT,
            ),
            (
                VaultTab::Disliked,
                format!("Disliked ({})", snap.vault.disliked.len()),
                RED,
            ),
            (
                VaultTab::Listened,
                format!("Listened 70%+ ({})", snap.vault.listened.len()),
                ACCENT_PURPLE,
            ),
        ] {
            let active = *tab == t;
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(lbl)
                            .size(12.5)
                            .color(if active { SURFACE } else { TEXT_MUTED }),
                    )
                    .fill(if active { col } else { CARD })
                    .rounding(Rounding::same(8.0)),
                )
                .clicked()
            {
                *tab = t;
            }
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !vault_filter.is_empty() && ui.small_button("✕").clicked() {
                vault_filter.clear();
            }
            ui.add(
                egui::TextEdit::singleline(vault_filter)
                    .hint_text("⌕ Search vault...")
                    .desired_width(200.0)
                    .margin(egui::Margin::symmetric(8.0, 4.0)),
            );
        });
    });

    ui.add_space(8.0);
    ui.separator();
    ui.add_space(6.0);

    let (entries, bucket) = match *tab {
        VaultTab::Liked => (&snap.vault.liked, VaultBucket::Liked),
        VaultTab::Disliked => (&snap.vault.disliked, VaultBucket::Disliked),
        VaultTab::Listened => (&snap.vault.listened, VaultBucket::Listened),
    };

    if entries.is_empty() {
        ui.label(
            RichText::new("No tracks collected in this bucket yet.")
                .color(TEXT_DIM),
        );
        return;
    }

    let flt = vault_filter.trim().to_lowercase();
    let visible: Vec<&crate::models::VaultEntry> = if flt.is_empty() {
        entries.iter().collect()
    } else {
        entries
            .iter()
            .filter(|e| {
                e.track.title.to_lowercase().contains(&flt)
                    || e.track.artist.to_lowercase().contains(&flt)
                    || e.track.album.to_lowercase().contains(&flt)
            })
            .collect()
    };

    let tracks: Vec<Track> = visible.iter().map(|e| e.track.clone()).collect();
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                !tracks.is_empty(),
                egui::Button::new(RichText::new("▶").size(14.0).strong().color(SURFACE))
                    .fill(ACCENT)
                    .min_size(Vec2::new(34.0, 26.0)),
            )
            .on_hover_text("Play All")
            .clicked()
        {
            let _ = cmd_tx.send(AppCommand::PlayTrack {
                track: tracks[0].clone(),
                replace_queue: Some(tracks.clone()),
                start_index: Some(0),
            });
        }
        if ui
            .add_enabled(
                !tracks.is_empty(),
                egui::Button::new(RichText::new("⇄").size(14.0))
                    .min_size(Vec2::new(30.0, 26.0)),
            )
            .on_hover_text("Shuffle")
            .clicked()
        {
            let mut sh = tracks.clone();
            sh.shuffle(&mut rand::thread_rng());
            let _ = cmd_tx.send(AppCommand::PlayTrack {
                track: sh[0].clone(),
                replace_queue: Some(sh),
                start_index: Some(0),
            });
        }
        if !flt.is_empty() {
            ui.label(
                RichText::new(format!("{} / {}", visible.len(), entries.len()))
                    .size(11.5)
                    .color(TEXT_DIM),
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(
                    egui::Button::new(RichText::new("✕").size(13.0))
                        .min_size(Vec2::new(28.0, 26.0)),
                )
                .on_hover_text("Clear bucket")
                .clicked()
            {
                let _ = cmd_tx.send(AppCommand::VaultClearBucket(bucket));
            }
        });
    });

    ui.add_space(6.0);
    // Virtualized row rendering keeps scrolling 60 FPS even with 1000+ liked songs
    egui::ScrollArea::vertical()
        .id_salt("vault_entries_scroll")
        .auto_shrink([false, false])
        .show_rows(ui, 52.0, visible.len(), |ui, row_range| {
            for i in row_range {
                let t = &visible[i].track;
                egui::Frame::none()
                    .fill(CARD)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER))
                    .rounding(6.0)
                    .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                    .show(ui, |ui| {
                        ui.set_height(38.0);
                        ui.horizontal(|ui| {
                            let thumb_sz = Vec2::splat(36.0);
                            let mut drew = false;
                            if let Some(ref url) = t.thumbnail_url {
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
                                let (r, _) = ui.allocate_exact_size(thumb_sz, egui::Sense::hover());
                                ui.painter().rect_filled(r, 4.0, SURFACE);
                            }
                            let is_unrated_tab = *tab == VaultTab::Listened;
                            let reserve = if is_unrated_tab { 164.0 } else { 112.0 };
                            let text_w = (ui.available_width() - reserve).max(120.0);
                            let clicked_info = ui
                                .allocate_ui_with_layout(
                                    Vec2::new(text_w, 36.0),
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
                                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                                        let b = ui
                                            .add(
                                                egui::Label::new(
                                                    RichText::new(t.display_subtitle())
                                                        .size(11.0)
                                                        .color(TEXT_MUTED),
                                                )
                                                .truncate()
                                                .sense(egui::Sense::click()),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                                        a.clicked() || b.clicked()
                                    },
                                )
                                .inner;
                            if clicked_info {
                                let _ = cmd_tx.send(AppCommand::PlayTrack {
                                    track: t.clone(),
                                    replace_queue: Some(tracks.clone()),
                                    start_index: Some(i),
                                });
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    if ui
                                        .small_button("✕")
                                        .on_hover_text("Remove from vault")
                                        .clicked()
                                    {
                                        let _ = cmd_tx
                                            .send(AppCommand::VaultRemove(t.video_id.clone()));
                                    }
                                    if is_unrated_tab && !t.video_id.starts_with("local:") {
                                        let disliked = snap.disliked_ids.contains(&t.video_id);
                                        let liked =
                                            snap.liked_ids.contains(&t.video_id) || t.is_liked;
                                        if thumb_down_button(
                                            ui,
                                            disliked,
                                            "Dislike & move to Disliked",
                                        ) {
                                            let _ =
                                                cmd_tx.send(AppCommand::ToggleDislike(t.clone()));
                                        }
                                        if thumb_up_button(ui, liked, "Like & move to Liked") {
                                            let _ = cmd_tx.send(AppCommand::ToggleLike(t.clone()));
                                        }
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(RichText::new("▶").color(SURFACE))
                                                .fill(ACCENT)
                                                .small(),
                                        )
                                        .on_hover_text("Play")
                                        .clicked()
                                    {
                                        let _ = cmd_tx.send(AppCommand::PlayTrack {
                                            track: t.clone(),
                                            replace_queue: Some(tracks.clone()),
                                            start_index: Some(i),
                                        });
                                    }
                                },
                            );
                        });
                    });
            }
        });
}

// --- EQUALIZER & AUDIO DSP VIEW ---

pub fn render_equalizer(
    ui: &mut egui::Ui,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
) {
    ui.label(
        RichText::new("Equalizer & Audio Engine")
            .size(22.0)
            .strong()
            .color(TEXT),
    );
    ui.add_space(8.0);

    egui::ScrollArea::vertical()
        .id_salt("eq_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // 1. Built-in 10-band live DSP EQ
            let mut enabled = snap.config.eq_enabled;
            let mut preset = snap.config.eq_preset;
            let mut bands = snap.config.eq_bands_db;
            let mut eq_changed = false;

            egui::Frame::none()
                .fill(CARD)
                .stroke(egui::Stroke::new(1.0_f32, BORDER))
                .rounding(8.0)
                .inner_margin(egui::Margin::same(14.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Built-in 10-Band Equalizer (Live PipeWire DSP)")
                                .size(15.5)
                                .strong()
                                .color(TEXT),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let eq_lbl = if enabled { "On" } else { "Off" };
                            if ui.checkbox(&mut enabled, eq_lbl).changed() {
                                eq_changed = true;
                            }
                        });
                    });
                    ui.label(
                        RichText::new("Applies only to Vesper output without affecting game-mode or system audio. Sliders update in real time.")
                            .size(11.5)
                            .color(TEXT_DIM),
                    );
                    ui.add_space(10.0);

                    // Presets row
                    ui.horizontal_wrapped(|ui| {
                        for p in [
                            EqPreset::Flat,
                            EqPreset::BassBoost,
                            EqPreset::Vocal,
                            EqPreset::Rock,
                            EqPreset::Electronic,
                            EqPreset::LateNight,
                        ] {
                            let sel = preset == p;
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(p.label())
                                            .size(12.0)
                                            .color(if sel { SURFACE } else { TEXT_MUTED }),
                                    )
                                    .fill(if sel { ACCENT } else { SURFACE })
                                    .rounding(Rounding::same(6.0)),
                                )
                                .clicked()
                            {
                                preset = p;
                                bands = p.bands_db();
                                enabled = p != EqPreset::Flat;
                                eq_changed = true;
                            }
                        }
                    });

                    ui.add_space(14.0);

                    // 10 vertical sliders
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        for (i, &freq) in EQ_FREQS.iter().enumerate() {
                            ui.vertical(|ui| {
                                ui.set_width(48.0);
                                ui.label(
                                    RichText::new(format!("{:+.1}", bands[i]))
                                        .size(10.5)
                                        .monospace()
                                        .color(if bands[i].abs() > 0.1 {
                                            CYAN
                                        } else {
                                            TEXT_DIM
                                        }),
                                );
                                let slider = egui::Slider::new(&mut bands[i], -12.0..=12.0)
                                    .vertical()
                                    .show_value(false)
                                    .step_by(0.5);
                                if ui.add_sized(Vec2::new(36.0, 150.0), slider).changed() {
                                    preset = EqPreset::Custom;
                                    enabled = true;
                                    eq_changed = true;
                                }
                                let flbl = if freq >= 1000.0 {
                                    format!("{}k", (freq / 1000.0) as u32)
                                } else {
                                    format!("{}Hz", freq as u32)
                                };
                                ui.label(
                                    RichText::new(flbl)
                                        .size(10.5)
                                        .monospace()
                                        .color(TEXT_MUTED),
                                );
                            });
                        }
                    });
                });

            if eq_changed {
                let _ = cmd_tx.send(AppCommand::SetEq {
                    enabled,
                    preset,
                    bands_db: bands,
                });
            }

            ui.add_space(12.0);

            // 2. Loudness Normalization & SponsorBlock
            let mut cfg = snap.config.clone();
            let mut cfg_changed = false;
            egui::Frame::none()
                .fill(CARD)
                .stroke(egui::Stroke::new(1.0_f32, BORDER))
                .rounding(8.0)
                .inner_margin(egui::Margin::same(14.0))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("Smart Playback & Loudness")
                            .size(15.5)
                            .strong()
                            .color(TEXT),
                    );
                    ui.add_space(6.0);
                    if ui
                        .checkbox(
                            &mut cfg.normalize_loudness,
                            "Loudness Normalization (YouTube loudnessDb — levels volume differences across tracks)",
                        )
                        .changed()
                    {
                        cfg_changed = true;
                    }
                    if ui
                        .checkbox(
                            &mut cfg.sponsorblock_enabled,
                            "SponsorBlock (music_offtopic — auto-skip non-music intros/outros in music videos)",
                        )
                        .changed()
                    {
                        cfg_changed = true;
                    }
                });
            if cfg_changed {
                let _ = cmd_tx.send(AppCommand::UpdateConfig(cfg));
            }

            ui.add_space(12.0);

            // 3. EasyEffects System Presets
            egui::Frame::none()
                .fill(CARD)
                .stroke(egui::Stroke::new(1.0_f32, BORDER))
                .rounding(8.0)
                .inner_margin(egui::Margin::same(14.0))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("EasyEffects System Presets")
                            .size(15.5)
                            .strong()
                            .color(TEXT),
                    );
                    ui.label(
                        RichText::new("Switch active EasyEffects output profiles in one click (easyeffects -l).")
                            .size(11.5)
                            .color(TEXT_DIM),
                    );
                    ui.add_space(8.0);
                    if snap.easyeffects_presets.is_empty() {
                        ui.label(
                            RichText::new("No presets found under ~/.config/easyeffects/output.")
                                .size(12.0)
                                .color(TEXT_DIM),
                        );
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            for name in &snap.easyeffects_presets {
                                let active = snap
                                    .config
                                    .selected_easyeffects_preset
                                    .as_deref()
                                    == Some(name.as_str());
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(if active {
                                                format!("✓ {name}")
                                            } else {
                                                name.clone()
                                            })
                                            .size(12.5),
                                        )
                                        .fill(if active { ACTIVE } else { SURFACE }),
                                    )
                                    .clicked()
                                {
                                    let _ = cmd_tx
                                        .send(AppCommand::ApplyEasyEffectsPreset(name.clone()));
                                }
                            }
                        });
                    }
                });
        });
}

// --- TRACK ID BANNER (shown inside Search view) ---

pub fn render_track_id_box(
    ui: &mut egui::Ui,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    covers: &mut CoverCache,
    search_query: &mut String,
) {
    egui::Frame::none()
        .fill(CARD)
        .stroke(egui::Stroke::new(1.0_f32, BORDER))
        .rounding(8.0)
        .inner_margin(egui::Margin::symmetric(12.0, 8.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if snap.track_id_listening {
                    ui.spinner();
                    ui.label(
                        RichText::new("Listening to system audio (~6.5s)... Keep the music playing.")
                            .size(12.5)
                            .color(CYAN),
                    );
                } else {
                    let btn = egui::Button::new(
                        RichText::new("♪ Identify System Audio")
                            .size(12.5)
                            .strong()
                            .color(SURFACE),
                    )
                    .fill(ACCENT_PURPLE);
                    if ui
                        .add(btn)
                        .on_hover_text("Recognize audio playing on your PipeWire output and search it on YouTube Music")
                        .clicked()
                    {
                        let _ = cmd_tx.send(AppCommand::StartTrackId);
                    }
                    if !snap.track_id_available {
                        ui.label(
                            RichText::new("(recognizer unavailable)")
                                .size(11.0)
                                .color(YELLOW),
                        );
                    }
                }

                if let Some(ref m) = snap.track_id_result {
                    ui.add_space(10.0);
                    if let Some(ref url) = m.cover_url {
                        if let Some(tex) = covers.get(url) {
                            ui.add(
                                egui::Image::new(tex)
                                    .fit_to_exact_size(Vec2::splat(30.0))
                                    .rounding(Rounding::same(4.0)),
                            );
                        }
                    }
                    ui.label(
                        RichText::new(format!("Match: {} — {}", m.title, m.artist))
                            .size(12.5)
                            .strong()
                            .color(GREEN),
                    );
                    if ui.small_button("Search Again").clicked() {
                        let q = m.search_query();
                        *search_query = q.clone();
                        let _ = cmd_tx.send(AppCommand::Search {
                            query: q,
                            filter: SearchFilter::Songs,
                        });
                    }
                    if ui.small_button("✕").clicked() {
                        let _ = cmd_tx.send(AppCommand::ClearTrackId);
                    }
                }
            });
        });
}
