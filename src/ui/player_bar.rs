use crate::controller::{AppCommand, SharedAppState};
use crate::covers::CoverCache;
use crate::models::{format_duration, DownloadFormat, PlaybackStatus, RepeatMode, SearchFilter};
use crate::theme::{
    ACCENT, ACTIVE, BORDER, CARD, GREEN, HOVER, RED, SURFACE, TEXT, TEXT_DIM, TEXT_MUTED,
};
use crate::ui::icons::{thumb_down_button, thumb_up_button};
use crate::ui::{ActivePage, NowPlayingTab};
use crossbeam_channel::Sender;
use eframe::egui::{self, RichText, Rounding, Vec2};

#[allow(clippy::too_many_arguments)]
pub fn render_player_bar(
    ui: &mut egui::Ui,
    snap: &SharedAppState,
    cmd_tx: &Sender<AppCommand>,
    covers: &mut CoverCache,
    page: &mut ActivePage,
    now_playing_tab: &mut NowPlayingTab,
    right_drawer_open: &mut bool,
    want_back: &mut bool,
    search_query: &mut String,
    seeking_preview: &mut Option<f64>,
) {
    let pb = &snap.playback;
    let total_w = ui.available_width();
    let left_w = (total_w * 0.30).clamp(250.0, 360.0);
    let right_w = (total_w * 0.25).clamp(220.0, 290.0);
    let center_w = (total_w - left_w - right_w - 16.0).max(260.0);

    ui.horizontal_centered(|ui| {
        // --- LEFT: Album Art + Track Info + Thumbs Up/Down + Menu ---
        ui.allocate_ui_with_layout(
            Vec2::new(left_w, 64.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                if let Some(ref track) = pb.current_track {
                    let thumb_size = Vec2::splat(52.0);
                    let mut cover_clicked = false;
                    let mut drew_img = false;
                    if let Some(ref url) = track.thumbnail_url {
                        if let Some(tex) = covers.get(url) {
                            let resp = ui
                                .add(
                                    egui::Image::new(tex)
                                        .fit_to_exact_size(thumb_size)
                                        .rounding(Rounding::same(6.0))
                                        .sense(egui::Sense::click()),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Toggle Now Playing view");
                            cover_clicked = resp.clicked();
                            drew_img = true;
                        }
                    }
                    if !drew_img {
                        let (rect, resp) = ui.allocate_exact_size(thumb_size, egui::Sense::click());
                        ui.painter().rect_filled(rect, 6.0, CARD);
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "♪",
                            egui::FontId::proportional(22.0),
                            ACCENT,
                        );
                        cover_clicked = resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Toggle Now Playing view")
                            .clicked();
                    }
                    if cover_clicked {
                        if *page == ActivePage::NowPlaying {
                            *want_back = true;
                        } else {
                            *page = ActivePage::NowPlaying;
                        }
                    }

                    ui.add_space(6.0);
                    let is_local = track.video_id.starts_with("local:");
                    let text_w = (left_w - 146.0).clamp(72.0, 190.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(text_w, 52.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.add_space(3.0);
                            let title_resp = ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(&track.title).size(13.5).strong().color(TEXT),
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
                            let artist_resp = ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(&track.artist).size(11.5).color(TEXT_MUTED),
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
                            if pb.is_cached_playback {
                                ui.label(
                                    RichText::new(if is_local {
                                        "● Offline File"
                                    } else {
                                        "● Local Cache"
                                    })
                                    .size(10.0)
                                    .color(GREEN),
                                );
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
                                "Dislike (Vault & skip)"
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

                        // Compact actions popup menu (`…`)
                        ui.menu_button(RichText::new("…").size(15.0).color(TEXT_MUTED), |ui| {
                            ui.set_min_width(195.0);
                            if ui.button("» Start Radio").clicked() {
                                let _ = cmd_tx.send(AppCommand::StartRadio(track.clone()));
                                ui.close_menu();
                            }
                            if ui.button("↗ Share (Copy link)").clicked() {
                                ui.ctx().copy_text(format!(
                                    "https://music.youtube.com/watch?v={}",
                                    track.video_id
                                ));
                                let _ = cmd_tx
                                    .send(AppCommand::ShowToast("Track link copied".into()));
                                ui.close_menu();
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
                        });
                    }
                } else {
                    ui.label(
                        RichText::new("Pick a track to start playing")
                            .size(12.5)
                            .color(TEXT_DIM),
                    );
                }
            },
        );

        ui.add_space(4.0);

        // --- CENTER: Transport Controls + Interactive Seek Bar ---
        ui.allocate_ui_with_layout(
            Vec2::new(center_w, 64.0),
            egui::Layout::top_down(egui::Align::Center),
            |ui| {
                // 4x 28px icon buttons + 1x 34px center button + 4x 10px spacing = 186px
                let controls_w = 186.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(controls_w, 34.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;

                        let shuffle_col = if snap.config.shuffle { ACCENT } else { TEXT_DIM };
                        if icon_button(ui, "⇄", 15.0, shuffle_col, "Shuffle") {
                            let _ = cmd_tx.send(AppCommand::ToggleShuffle);
                        }

                        if icon_button(ui, "⏮", 15.5, TEXT, "Previous (P)") {
                            let _ = cmd_tx.send(AppCommand::Previous);
                        }

                        let (rect, resp) = ui.allocate_exact_size(
                            Vec2::new(34.0, 34.0),
                            egui::Sense::click(),
                        );
                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        let p = ui.painter();
                        let c = rect.center();

                        match pb.status {
                            PlaybackStatus::Loading => {
                                p.circle_filled(c, 16.0, CARD);
                                p.circle_stroke(
                                    c,
                                    16.0,
                                    egui::Stroke::new(1.5_f32, ACCENT),
                                );
                                let spin_rect =
                                    egui::Rect::from_center_size(c, Vec2::splat(18.0));
                                let mut spin_ui = ui.new_child(
                                    egui::UiBuilder::new().max_rect(spin_rect),
                                );
                                spin_ui.add(egui::Spinner::new().size(18.0).color(ACCENT));
                            }
                            PlaybackStatus::Playing
                            | PlaybackStatus::Paused
                            | PlaybackStatus::Stopped => {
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

                        let (rep_icon, rep_col) = match snap.config.repeat {
                            RepeatMode::Off => ("↻", TEXT_DIM),
                            RepeatMode::All => ("↻", ACCENT),
                            RepeatMode::One => ("↻1", GREEN),
                        };
                        if icon_button(ui, rep_icon, 14.5, rep_col, snap.config.repeat.label()) {
                            let _ = cmd_tx.send(AppCommand::CycleRepeat);
                        }
                    },
                );

                // Seek bar
                let dur = pb.duration_secs.max(1.0);
                let mut shown_pos = seeking_preview.unwrap_or(pb.position_secs).clamp(0.0, dur);
                ui.horizontal(|ui| {
                    ui.add_sized(
                        Vec2::new(40.0, 16.0),
                        egui::Label::new(
                            RichText::new(format_duration(shown_pos))
                                .size(11.0)
                                .monospace()
                                .color(TEXT_MUTED),
                        ),
                    );
                    let slider_w = (center_w - 102.0).max(120.0);
                    ui.spacing_mut().slider_width = slider_w;
                    let slider = egui::Slider::new(&mut shown_pos, 0.0..=dur)
                        .show_value(false)
                        .trailing_fill(true);
                    let resp = ui.add_enabled(pb.current_track.is_some(), slider);
                    if resp.dragged() {
                        *seeking_preview = Some(shown_pos);
                    }
                    if resp.drag_stopped() || (resp.clicked() && !resp.dragged()) {
                        let target = seeking_preview.take().unwrap_or(shown_pos);
                        let _ = cmd_tx.send(AppCommand::Seek(target));
                    }
                    ui.add_sized(
                        Vec2::new(40.0, 16.0),
                        egui::Label::new(
                            RichText::new(if pb.duration_secs > 0.0 {
                                format_duration(pb.duration_secs)
                            } else {
                                "--:--".into()
                            })
                            .size(11.0)
                            .monospace()
                            .color(TEXT_DIM),
                        ),
                    );
                });
            },
        );

        ui.add_space(4.0);

        // --- RIGHT: Autoplay, Lyrics, Queue, Mute + Volume ---
        ui.allocate_ui_with_layout(
            Vec2::new(right_w, 64.0),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;

                let mut vol = if pb.muted { 0.0 } else { pb.volume };
                ui.spacing_mut().slider_width = 78.0;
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

                let drawer_up_next_active = (*right_drawer_open
                    && *page != ActivePage::NowPlaying
                    && *now_playing_tab != NowPlayingTab::Lyrics)
                    || (*page == ActivePage::NowPlaying
                        && *now_playing_tab != NowPlayingTab::Lyrics);
                if small_toggle_btn(
                    ui,
                    "☰",
                    drawer_up_next_active,
                    ACCENT,
                    "Toggle Up Next & History side panel",
                ) {
                    if *page == ActivePage::NowPlaying {
                        *now_playing_tab = NowPlayingTab::UpNext;
                    } else if *right_drawer_open && *now_playing_tab == NowPlayingTab::UpNext {
                        *right_drawer_open = false;
                    } else {
                        *now_playing_tab = NowPlayingTab::UpNext;
                        *right_drawer_open = true;
                    }
                }

                let lyrics_active = (*right_drawer_open
                    && *page != ActivePage::NowPlaying
                    && *now_playing_tab == NowPlayingTab::Lyrics)
                    || (*page == ActivePage::NowPlaying
                        && *now_playing_tab == NowPlayingTab::Lyrics);
                if small_toggle_btn(ui, "♫", lyrics_active, ACCENT, "Lyrics") {
                    if *page == ActivePage::NowPlaying {
                        *now_playing_tab = NowPlayingTab::Lyrics;
                    } else if *right_drawer_open && *now_playing_tab == NowPlayingTab::Lyrics {
                        *right_drawer_open = false;
                    } else {
                        *now_playing_tab = NowPlayingTab::Lyrics;
                        *right_drawer_open = true;
                    }
                    if let Some(ref ct) = pb.current_track {
                        let _ = cmd_tx.send(AppCommand::LoadLyrics(ct.video_id.clone()));
                    }
                }

                let ap_on = snap.config.autoplay_radio;
                if small_toggle_btn(
                    ui,
                    "Auto",
                    ap_on,
                    GREEN,
                    if ap_on {
                        "Autoplay: ON (plays similar songs when queue ends)"
                    } else {
                        "Autoplay: OFF"
                    },
                ) {
                    let _ = cmd_tx.send(AppCommand::ToggleAutoplay);
                }
            },
        );
    });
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
                .size(12.0)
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
        .rounding(Rounding::same(5.0)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
    .on_hover_text(tooltip)
    .clicked()
}

fn icon_button(
    ui: &mut egui::Ui,
    glyph: &str,
    size: f32,
    color: egui::Color32,
    tooltip: &str,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.hovered() {
        ui.painter()
            .circle_filled(rect.center(), 13.0, HOVER.gamma_multiply(0.5));
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        egui::FontId::proportional(size),
        if resp.hovered() { TEXT } else { color },
    );
    resp.on_hover_text(tooltip).clicked()
}

fn speaker_button(ui: &mut egui::Ui, muted: bool, volume: f32, tooltip: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(26.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.hovered() {
        ui.painter()
            .circle_filled(rect.center(), 12.0, HOVER.gamma_multiply(0.5));
    }
    let p = ui.painter();
    let c = rect.center();
    let col = if muted {
        RED
    } else if resp.hovered() {
        TEXT
    } else {
        TEXT_MUTED
    };

    let cone = vec![
        egui::pos2(c.x - 6.0, c.y - 2.5),
        egui::pos2(c.x - 2.8, c.y - 2.5),
        egui::pos2(c.x + 0.8, c.y - 5.5),
        egui::pos2(c.x + 0.8, c.y + 5.5),
        egui::pos2(c.x - 2.8, c.y + 2.5),
        egui::pos2(c.x - 6.0, c.y + 2.5),
    ];
    p.add(egui::Shape::convex_polygon(cone, col, egui::Stroke::NONE));

    if muted {
        let stroke = egui::Stroke::new(1.6_f32, RED);
        p.line_segment(
            [egui::pos2(c.x + 3.0, c.y - 3.0), egui::pos2(c.x + 7.5, c.y + 3.0)],
            stroke,
        );
        p.line_segment(
            [egui::pos2(c.x + 7.5, c.y - 3.0), egui::pos2(c.x + 3.0, c.y + 3.0)],
            stroke,
        );
    } else {
        let stroke = egui::Stroke::new(1.4_f32, col);
        if volume > 0.05 {
            p.line_segment(
                [egui::pos2(c.x + 3.5, c.y - 2.8), egui::pos2(c.x + 3.5, c.y + 2.8)],
                stroke,
            );
        }
        if volume > 0.45 {
            p.line_segment(
                [egui::pos2(c.x + 6.2, c.y - 4.8), egui::pos2(c.x + 6.2, c.y + 4.8)],
                stroke,
            );
        }
    }

    resp.on_hover_text(tooltip).clicked()
}
