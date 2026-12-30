use crate::controller::{AppCommand, SharedAppState};
use crate::covers::CoverCache;
use crate::models::{format_duration, DownloadFormat, PlaybackStatus, RepeatMode, SearchFilter};
use crate::theme::{
    ACCENT, ACTIVE, BORDER, CARD, GREEN, HOVER, SURFACE, TEXT, TEXT_DIM, TEXT_MUTED,
};
use crate::ui::icons::{thumb_down_button, thumb_up_button};
use crate::ui::{ActivePage, NowPlayingTab};
use crossbeam_channel::Sender;
use eframe::egui::{self, RichText, Rounding, Vec2};

/// YouTube Music-style bottom player bar:
/// - Full-width slim interactive seek bar along the top edge
/// - Left: Transport controls (`⏮  ▶/⏸  ⏭`) + `0:42 / 3:41`
/// - Center: Album art + Title / Artist + Thumbs Down / Up + `…` menu
/// - Right: Volume, Repeat, Shuffle, Autoplay, Lyrics, and `▲/▼` Now Playing toggle
#[allow(clippy::too_many_arguments)]
pub fn render_player_bar(
    ui: &mut egui::Ui,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    covers: &mut CoverCache,
    page: &mut ActivePage,
    now_playing_tab: &mut NowPlayingTab,
    want_back: &mut bool,
    search_query: &mut String,
    seeking_preview: &mut Option<f64>,
) {
    let pb = &snap.playback;
    let total_w = ui.available_width();

    // --- TOP EDGE: Full-width YouTube Music slim seek bar ---
    let dur = pb.duration_secs.max(1.0);
    let shown_pos = seeking_preview.unwrap_or(pb.position_secs).clamp(0.0, dur);
    render_top_seek_bar(
        ui,
        total_w,
        shown_pos,
        dur,
        pb.current_track.is_some(),
        cmd_tx,
        seeking_preview,
    );

    ui.add_space(2.0);

    // --- MAIN CONTROLS ROW ---
    let side_pad = 14.0;
    let inner_w = (total_w - side_pad * 2.0).max(520.0);
    let left_w = (inner_w * 0.25).clamp(185.0, 250.0);
    let right_w = (inner_w * 0.27).clamp(220.0, 290.0);
    let center_w = (inner_w - left_w - right_w - 12.0).max(200.0);

    ui.horizontal_centered(|ui| {
        ui.add_space(side_pad);

        // --- LEFT: Transport (`⏮  ▶/⏸  ⏭`) + Time (`0:42 / 3:41`) ---
        ui.allocate_ui_with_layout(
            Vec2::new(left_w, 56.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                if icon_button(ui, "⏮", 15.5, TEXT, "Previous (P)") {
                    let _ = cmd_tx.send(AppCommand::Previous);
                }

                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::new(34.0, 34.0), egui::Sense::click());
                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                let p = ui.painter();
                let c = rect.center();

                match pb.status {
                    PlaybackStatus::Loading => {
                        p.circle_filled(c, 16.0, CARD);
                        p.circle_stroke(c, 16.0, egui::Stroke::new(1.5_f32, ACCENT));
                        let spin_rect = egui::Rect::from_center_size(c, Vec2::splat(18.0));
                        let mut spin_ui =
                            ui.new_child(egui::UiBuilder::new().max_rect(spin_rect));
                        spin_ui.add(egui::Spinner::new().size(18.0).color(ACCENT));
                    }
                    PlaybackStatus::Playing | PlaybackStatus::Paused | PlaybackStatus::Stopped => {
                        let fill = if resp.hovered() {
                            ACCENT.gamma_multiply(1.12)
                        } else {
                            ACCENT
                        };
                        p.circle_filled(c, 16.0, fill);
                        if pb.status == PlaybackStatus::Playing {
                            let bar_w = 3.2;
                            let bar_h = 11.0;
                            let gap = 2.6;
                            p.rect_filled(
                                egui::Rect::from_center_size(
                                    egui::pos2(c.x - gap - bar_w * 0.5, c.y),
                                    Vec2::new(bar_w, bar_h),
                                ),
                                1.2,
                                SURFACE,
                            );
                            p.rect_filled(
                                egui::Rect::from_center_size(
                                    egui::pos2(c.x + gap + bar_w * 0.5, c.y),
                                    Vec2::new(bar_w, bar_h),
                                ),
                                1.2,
                                SURFACE,
                            );
                        } else {
                            let pts = vec![
                                egui::pos2(c.x - 4.0, c.y - 6.0),
                                egui::pos2(c.x - 4.0, c.y + 6.0),
                                egui::pos2(c.x + 6.5, c.y),
                            ];
                            p.add(egui::Shape::convex_polygon(
                                pts,
                                SURFACE,
                                egui::Stroke::NONE,
                            ));
                        }
                        if resp.on_hover_text("Play / Pause (Space)").clicked() {
                            let _ = cmd_tx.send(AppCommand::TogglePlayPause);
                        }
                    }
                }

                if icon_button(ui, "⏭", 15.5, TEXT, "Next (N)") {
                    let _ = cmd_tx.send(AppCommand::Next);
                }

                ui.add_space(4.0);
                let time_text = if pb.duration_secs > 0.0 {
                    format!(
                        "{} / {}",
                        format_duration(shown_pos),
                        format_duration(pb.duration_secs)
                    )
                } else {
                    format!("{} / --:--", format_duration(shown_pos))
                };
                ui.label(
                    RichText::new(time_text)
                        .size(11.0)
                        .monospace()
                        .color(TEXT_MUTED),
                );
            },
        );

        ui.add_space(4.0);

        // --- CENTER: YouTube Music Track Card (Cover + Title/Artist + Thumbs + Menu) ---
        ui.allocate_ui_with_layout(
            Vec2::new(center_w, 56.0),
            egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
            |ui| {
                let Some(ref track) = pb.current_track else {
                    return;
                };
                let content_w = center_w.min(460.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(content_w, 48.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        let thumb_size = Vec2::splat(44.0);
                        let mut cover_clicked = false;
                        let mut drew_img = false;
                        if let Some(ref url) = track.thumbnail_url {
                            if let Some(tex) = covers.get(url) {
                                let resp = ui
                                    .add(
                                        egui::Image::new(tex)
                                            .fit_to_exact_size(thumb_size)
                                            .rounding(Rounding::same(5.0))
                                            .sense(egui::Sense::click()),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text("Now Playing");
                                cover_clicked = resp.clicked();
                                drew_img = true;
                            }
                        }
                        if !drew_img {
                            let (rect, resp) =
                                ui.allocate_exact_size(thumb_size, egui::Sense::click());
                            ui.painter().rect_filled(rect, 5.0, CARD);
                            ui.painter().text(
                                rect.center(),
                                egui::Align2::CENTER_CENTER,
                                "♪",
                                egui::FontId::proportional(19.0),
                                ACCENT,
                            );
                            cover_clicked = resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Now Playing")
                                .clicked();
                        }
                        if cover_clicked {
                            if *page == ActivePage::NowPlaying {
                                *want_back = true;
                            } else {
                                *page = ActivePage::NowPlaying;
                            }
                        }

                        ui.add_space(8.0);
                        let is_local = track.video_id.starts_with("local:");
                        let actions_w = if is_local { 16.0 } else { 96.0 };
                        let text_w = (content_w - 56.0 - actions_w).max(90.0);

                        ui.allocate_ui_with_layout(
                            Vec2::new(text_w, 44.0),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    let title_resp = ui
                                        .add(
                                            egui::Label::new(
                                                RichText::new(&track.title)
                                                    .size(13.5)
                                                    .strong()
                                                    .color(TEXT),
                                            )
                                            .truncate()
                                            .sense(egui::Sense::click()),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                                    if title_resp.clicked() {
                                        if *page == ActivePage::NowPlaying {
                                            *want_back = true;
                                        } else {
                                            *page = ActivePage::NowPlaying;
                                        }
                                    }
                                    if pb.is_cached_playback {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new("●").size(8.0).color(GREEN),
                                            )
                                            .sense(egui::Sense::hover()),
                                        )
                                        .on_hover_text(
                                            if is_local {
                                                "Offline file"
                                            } else {
                                                "Playing from local cache"
                                            },
                                        );
                                    }
                                });
                                let artist_resp = ui
                                    .add(
                                        egui::Label::new(
                                            RichText::new(&track.artist)
                                                .size(11.5)
                                                .color(TEXT_MUTED),
                                        )
                                        .truncate()
                                        .sense(egui::Sense::click()),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                if artist_resp.clicked() && !track.artist.is_empty() {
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
                                }
                            },
                        );

                        if !is_local {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let liked = snap.liked_ids.contains(&track.video_id) || track.is_liked;
                            let disliked = snap.disliked_ids.contains(&track.video_id);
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
                            if thumb_up_button(
                                ui,
                                liked,
                                if liked { "Remove like" } else { "Like" },
                            ) {
                                let _ = cmd_tx.send(AppCommand::ToggleLike(track.clone()));
                            }

                            ui.menu_button(RichText::new("…").size(15.0).color(TEXT_MUTED), |ui| {
                                ui.set_min_width(190.0);
                                if ui.button("» Start Radio").clicked() {
                                    let _ = cmd_tx.send(AppCommand::StartRadio(track.clone()));
                                    ui.close_menu();
                                }
                                if ui.button("↗ Copy Link").clicked() {
                                    ui.ctx().copy_text(format!(
                                        "https://music.youtube.com/watch?v={}",
                                        track.video_id
                                    ));
                                    let _ = cmd_tx
                                        .send(AppCommand::ShowToast("Track link copied".into()));
                                    ui.close_menu();
                                }
                                if !track.artist.is_empty()
                                    && ui.button("→ Go to Artist").clicked()
                                {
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
                                        let _ =
                                            cmd_tx.send(AppCommand::LoadPlaylist(albid.clone()));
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
                                if !snap.library_playlists.is_empty() {
                                    ui.menu_button("♫ Add to Playlist", |ui| {
                                        for pl in snap.library_playlists.iter() {
                                            if ui.button(&pl.title).clicked() {
                                                let _ = cmd_tx.send(
                                                    AppCommand::AddTrackToPlaylist {
                                                        playlist_id: pl.browse_id.clone(),
                                                        playlist_title: pl.title.clone(),
                                                        track: track.clone(),
                                                    },
                                                );
                                                ui.close_menu();
                                            }
                                        }
                                    });
                                }
                                if cfg!(feature = "offline-export") { ui.menu_button("↓ Download", |ui| {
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
                                }); }
                            });
                        }
                    },
                );
            },
        );

        ui.add_space(4.0);

        // --- RIGHT: Volume + Repeat + Shuffle + Autoplay + Lyrics + Now Playing Chevron ---
        ui.allocate_ui_with_layout(
            Vec2::new(right_w, 56.0),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;

                // Far right: YouTube Music `▲ / ▼` toggle for full Now Playing page
                let np_open = *page == ActivePage::NowPlaying;
                if chevron_toggle_button(
                    ui,
                    np_open,
                    if np_open {
                        "Close Now Playing (Esc)"
                    } else {
                        "Open Now Playing (Q)"
                    },
                ) {
                    if np_open {
                        *want_back = true;
                    } else {
                        *page = ActivePage::NowPlaying;
                    }
                }

                // Lyrics icon toggle
                let lyrics_active =
                    *page == ActivePage::NowPlaying && *now_playing_tab == NowPlayingTab::Lyrics;
                if small_toggle_btn(ui, "♫", lyrics_active, ACCENT, "Lyrics (L)") {
                    if lyrics_active {
                        *want_back = true;
                    } else {
                        *now_playing_tab = NowPlayingTab::Lyrics;
                        *page = ActivePage::NowPlaying;
                        if let Some(ref ct) = pb.current_track {
                            let _ = cmd_tx.send(AppCommand::LoadLyrics(ct.video_id.clone()));
                        }
                    }
                }

                // Autoplay icon toggle
                let ap_on = snap.config.autoplay_radio;
                if small_toggle_btn(
                    ui,
                    "»",
                    ap_on,
                    GREEN,
                    if ap_on { "Autoplay: ON" } else { "Autoplay: OFF" },
                ) {
                    let _ = cmd_tx.send(AppCommand::ToggleAutoplay);
                }

                // Shuffle icon
                let shuffle_col = if snap.config.shuffle { ACCENT } else { TEXT_DIM };
                if icon_button(
                    ui,
                    "⇄",
                    14.5,
                    shuffle_col,
                    if snap.config.shuffle {
                        "Shuffle: ON"
                    } else {
                        "Shuffle: OFF"
                    },
                ) {
                    let _ = cmd_tx.send(AppCommand::ToggleShuffle);
                }

                // Repeat icon
                let (rep_icon, rep_col) = match snap.config.repeat {
                    RepeatMode::Off => ("↻", TEXT_DIM),
                    RepeatMode::All => ("↻", ACCENT),
                    RepeatMode::One => ("↻1", GREEN),
                };
                if icon_button(ui, rep_icon, 14.0, rep_col, snap.config.repeat.label()) {
                    let _ = cmd_tx.send(AppCommand::CycleRepeat);
                }

                // Volume slider + speaker icon
                let mut vol = if pb.muted { 0.0 } else { pb.volume };
                ui.spacing_mut().slider_width = 70.0;
                let vol_resp = ui.add(
                    egui::Slider::new(&mut vol, 0.0..=1.0)
                        .show_value(false)
                        .trailing_fill(true),
                );
                if vol_resp.changed() {
                    let _ = cmd_tx.send(AppCommand::SetVolume(vol));
                }

                let muted = pb.muted || pb.volume <= 0.01;
                if speaker_button(
                    ui,
                    muted,
                    pb.volume,
                    &format!("Volume: {}% (M)", (pb.volume * 100.0).round() as u32),
                ) {
                    let _ = cmd_tx.send(AppCommand::ToggleMute);
                }
            },
        );
    });
}

fn render_top_seek_bar(
    ui: &mut egui::Ui,
    width: f32,
    pos: f64,
    dur: f64,
    enabled: bool,
    cmd_tx: &Sender<AppCommand>,
    seeking_preview: &mut Option<f64>,
) {
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(width.max(100.0), 10.0),
        if enabled {
            egui::Sense::click_and_drag()
        } else {
            egui::Sense::hover()
        },
    );
    let resp = if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };

    let mut shown_pos = pos;
    if enabled {
        if let Some(pointer) = resp.interact_pointer_pos() {
            let frac = ((pointer.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0) as f64;
            let target = frac * dur;
            if resp.dragged() {
                *seeking_preview = Some(target);
                shown_pos = target;
            } else if resp.drag_stopped() || resp.clicked() {
                let final_target = seeking_preview.take().unwrap_or(target);
                shown_pos = final_target;
                let _ = cmd_tx.send(AppCommand::Seek(final_target));
            }
        } else if resp.drag_stopped() {
            if let Some(final_target) = seeking_preview.take() {
                let _ = cmd_tx.send(AppCommand::Seek(final_target));
            }
        }
    }

    let hot = enabled && (resp.hovered() || resp.dragged());
    let bar_h = if hot { 4.5 } else { 2.5 };
    let bar_y = rect.top() + 2.5;
    let track_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left(), bar_y),
        Vec2::new(rect.width(), bar_h),
    );
    let p = ui.painter();
    p.rect_filled(track_rect, 0.0, BORDER);

    let frac = if enabled && dur > 0.0 {
        (shown_pos / dur).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let fill_w = rect.width() * frac;
    if fill_w > 0.5 {
        let fill_rect = egui::Rect::from_min_size(
            egui::pos2(rect.left(), bar_y),
            Vec2::new(fill_w, bar_h),
        );
        p.rect_filled(fill_rect, 0.0, ACCENT);
    }
    if hot {
        let thumb_x = (rect.left() + fill_w).clamp(rect.left() + 5.0, rect.right() - 5.0);
        p.circle_filled(egui::pos2(thumb_x, bar_y + bar_h * 0.5), 5.5, ACCENT);
    }
}

/// Vector triangle chevron (`▲` to expand Now Playing, `▼` to collapse) — crisp at any DPI.
fn chevron_toggle_button(ui: &mut egui::Ui, is_open: bool, tooltip: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), egui::Sense::click());
    let resp = resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip);
    let p = ui.painter();
    if resp.hovered() || is_open {
        p.rect_filled(rect, 5.0, if is_open { ACTIVE } else { HOVER });
    }
    let c = rect.center();
    let col = if is_open || resp.hovered() {
        ACCENT
    } else {
        TEXT_MUTED
    };
    let pts = if is_open {
        vec![
            egui::pos2(c.x - 5.0, c.y - 2.5),
            egui::pos2(c.x + 5.0, c.y - 2.5),
            egui::pos2(c.x, c.y + 3.5),
        ]
    } else {
        vec![
            egui::pos2(c.x - 5.0, c.y + 2.5),
            egui::pos2(c.x + 5.0, c.y + 2.5),
            egui::pos2(c.x, c.y - 3.5),
        ]
    };
    p.add(egui::Shape::convex_polygon(pts, col, egui::Stroke::NONE));
    resp.clicked()
}

fn small_toggle_btn(
    ui: &mut egui::Ui,
    text: &str,
    active: bool,
    active_col: egui::Color32,
    tooltip: &str,
) -> bool {
    ui.add(
        egui::Button::new(
            RichText::new(text)
                .size(13.5)
                .color(if active { active_col } else { TEXT_DIM }),
        )
        .fill(if active {
            ACTIVE
        } else {
            egui::Color32::TRANSPARENT
        })
        .stroke(if active {
            egui::Stroke::new(1.0_f32, BORDER)
        } else {
            egui::Stroke::NONE
        })
        .rounding(Rounding::same(5.0))
        .min_size(Vec2::splat(26.0)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
    .on_hover_text(tooltip)
    .clicked()
}

fn icon_button(
    ui: &mut egui::Ui,
    symbol: &str,
    size: f32,
    color: egui::Color32,
    tooltip: &str,
) -> bool {
    let btn = egui::Button::new(RichText::new(symbol).size(size).color(color))
        .fill(egui::Color32::TRANSPARENT)
        .stroke(egui::Stroke::NONE)
        .min_size(Vec2::new(26.0, 26.0))
        .rounding(Rounding::same(6.0));
    ui.add(btn)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
        .clicked()
}

/// Vector speaker icon (never relies on emoji fonts; crisp at any DPI).
fn speaker_button(ui: &mut egui::Ui, muted: bool, volume: f32, tooltip: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(26.0), egui::Sense::click());
    let resp = resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip);

    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 6.0, HOVER);
    }

    let c = rect.center();
    let col = if muted { TEXT_DIM } else { TEXT_MUTED };

    p.rect_filled(
        egui::Rect::from_min_max(
            egui::pos2(c.x - 7.5, c.y - 2.6),
            egui::pos2(c.x - 4.2, c.y + 2.6),
        ),
        1.0,
        col,
    );
    let cone = vec![
        egui::pos2(c.x - 4.5, c.y - 2.6),
        egui::pos2(c.x - 0.5, c.y - 6.0),
        egui::pos2(c.x - 0.5, c.y + 6.0),
        egui::pos2(c.x - 4.5, c.y + 2.6),
    ];
    p.add(egui::Shape::convex_polygon(cone, col, egui::Stroke::NONE));

    let stroke = egui::Stroke::new(1.5_f32, col);
    if muted {
        p.line_segment(
            [
                egui::pos2(c.x + 2.5, c.y - 3.2),
                egui::pos2(c.x + 7.5, c.y + 3.2),
            ],
            stroke,
        );
        p.line_segment(
            [
                egui::pos2(c.x + 7.5, c.y - 3.2),
                egui::pos2(c.x + 2.5, c.y + 3.2),
            ],
            stroke,
        );
    } else {
        p.line_segment(
            [
                egui::pos2(c.x + 2.3, c.y - 2.4),
                egui::pos2(c.x + 3.6, c.y),
            ],
            stroke,
        );
        p.line_segment(
            [
                egui::pos2(c.x + 3.6, c.y),
                egui::pos2(c.x + 2.3, c.y + 2.4),
            ],
            stroke,
        );
        if volume > 0.45 {
            p.line_segment(
                [
                    egui::pos2(c.x + 5.2, c.y - 4.5),
                    egui::pos2(c.x + 7.2, c.y),
                ],
                stroke,
            );
            p.line_segment(
                [
                    egui::pos2(c.x + 7.2, c.y),
                    egui::pos2(c.x + 5.2, c.y + 4.5),
                ],
                stroke,
            );
        }
    }

    resp.clicked()
}
