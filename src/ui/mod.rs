mod extra_views;
mod icons;
mod palette;
mod player_bar;
mod sidebar;
mod views;

use crate::controller::{start_controller, AppCommand, AppControllerHandle};
use crate::covers::CoverCache;
use crate::models::SearchFilter;
use crate::theme::{self, ACCENT, BORDER_STRONG, CANVAS, CARD, RED, SURFACE, TEXT, TEXT_MUTED};
use crate::ui::extra_views::{OfflineTab, VaultTab};
use eframe::egui;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivePage {
    Home,
    Search,
    Liked,
    History,
    Playlist(String),
    Artist(String),
    NowPlaying,
    Offline,
    Vault,
    Equalizer,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NowPlayingTab {
    UpNext,
    Lyrics,
    Played,
}

pub struct KMusicApp {
    ctrl: AppControllerHandle,
    covers: CoverCache,
    page: ActivePage,
    nav_back: Vec<ActivePage>,
    nav_forward: Vec<ActivePage>,
    last_tracked_page: ActivePage,
    now_playing_tab: NowPlayingTab,
    right_drawer_open: bool,

    // UI-only local widget state
    search_query: String,
    search_filter: SearchFilter,
    focus_search_next_frame: bool,
    playlist_filter: String,
    last_playlist_id: String,
    queue_filter: String,
    save_queue_open: bool,
    save_queue_title: String,
    save_queue_privacy: String,
    offline_tab: OfflineTab,
    vault_tab: VaultTab,
    vault_filter: String,
    palette_open: bool,
    palette_query: String,
    palette_selected: usize,
    palette_focus_next: bool,
    new_playlist_open: bool,
    new_playlist_title: String,
    new_playlist_desc: String,
    new_playlist_privacy: String,
    new_blocked_shelf: String,
    manual_cookie_input: String,
    seeking_preview: Option<f64>,
    was_window_visible: bool,
    last_hangul_state_ptr: usize,
}

impl KMusicApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_uri: Option<String>) -> Self {
        crate::fonts::apply_system_fonts(&cc.egui_ctx);
        theme::apply_tokyo_night(&cc.egui_ctx);
        let ctrl = start_controller(cc.egui_ctx.clone(), initial_uri);
        let covers = CoverCache::new(cc.egui_ctx.clone());
        let manual_cookie_input = ctrl
            .state
            .read()
            .ok()
            .and_then(|s| s.config.manual_cookie_header.clone())
            .unwrap_or_default();

        Self {
            ctrl,
            covers,
            page: ActivePage::Home,
            nav_back: Vec::new(),
            nav_forward: Vec::new(),
            last_tracked_page: ActivePage::Home,
            now_playing_tab: NowPlayingTab::UpNext,
            right_drawer_open: false,
            search_query: String::new(),
            search_filter: SearchFilter::All,
            focus_search_next_frame: false,
            playlist_filter: String::new(),
            last_playlist_id: String::new(),
            queue_filter: String::new(),
            save_queue_open: false,
            save_queue_title: String::new(),
            save_queue_privacy: "PRIVATE".into(),
            offline_tab: OfflineTab::Downloads,
            vault_tab: VaultTab::Liked,
            vault_filter: String::new(),
            palette_open: false,
            palette_query: String::new(),
            palette_selected: 0,
            palette_focus_next: false,
            new_playlist_open: false,
            new_playlist_title: String::new(),
            new_playlist_desc: String::new(),
            new_playlist_privacy: "PRIVATE".into(),
            new_blocked_shelf: String::new(),
            manual_cookie_input,
            seeking_preview: None,
            was_window_visible: true,
            last_hangul_state_ptr: 0,
        }
    }

    fn ensure_page_loaded(&self, snap: &crate::controller::SharedAppState, target: &ActivePage) {
        match target {
            ActivePage::Home => {
                if snap.home_shelves.is_empty() && !snap.home_loading {
                    let _ = self.ctrl.cmd_tx.send(AppCommand::LoadHome);
                }
            }
            ActivePage::Liked => {
                let loaded = snap
                    .active_playlist
                    .as_ref()
                    .map(|p| p.browse_id == "VLLM")
                    .unwrap_or(false);
                if !loaded && !snap.playlist_loading {
                    let _ = self.ctrl.cmd_tx.send(AppCommand::LoadLiked);
                }
            }
            ActivePage::History => {
                let loaded = snap
                    .active_playlist
                    .as_ref()
                    .map(|p| p.browse_id == "FEmusic_history")
                    .unwrap_or(false);
                if !loaded && !snap.playlist_loading {
                    let _ = self.ctrl.cmd_tx.send(AppCommand::LoadHistory);
                }
            }
            ActivePage::Playlist(bid) => {
                let loaded = snap
                    .active_playlist
                    .as_ref()
                    .map(|p| &p.browse_id == bid)
                    .unwrap_or(false);
                if !loaded && !snap.playlist_loading {
                    let _ = self.ctrl.cmd_tx.send(AppCommand::LoadPlaylist(bid.clone()));
                }
            }
            ActivePage::Artist(aid) => {
                let loaded = snap
                    .active_artist
                    .as_ref()
                    .map(|a| &a.browse_id == aid)
                    .unwrap_or(false);
                if !loaded && !snap.artist_loading {
                    let _ = self.ctrl.cmd_tx.send(AppCommand::LoadArtist(aid.clone()));
                }
            }
            ActivePage::NowPlaying => {
                if self.now_playing_tab == NowPlayingTab::Lyrics {
                    if let Some(ref ct) = snap.playback.current_track {
                        if snap.lyrics_video_id.as_deref() != Some(ct.video_id.as_str()) {
                            let _ = self
                                .ctrl
                                .cmd_tx
                                .send(AppCommand::LoadLyrics(ct.video_id.clone()));
                        }
                    }
                }
            }
            ActivePage::Offline => {
                let _ = self.ctrl.cmd_tx.send(AppCommand::RefreshOfflineLibrary);
            }
            _ => {}
        }
    }

    fn go_back(&mut self, snap: &crate::controller::SharedAppState) {
        if let Some(prev) = self.nav_back.pop() {
            if prev != self.page {
                self.nav_forward.push(self.page.clone());
                self.page = prev.clone();
                self.last_tracked_page = prev.clone();
                self.ensure_page_loaded(snap, &prev);
            }
        }
    }

    fn go_forward(&mut self, snap: &crate::controller::SharedAppState) {
        if let Some(next) = self.nav_forward.pop() {
            if next != self.page {
                self.nav_back.push(self.page.clone());
                self.page = next.clone();
                self.last_tracked_page = next.clone();
                self.ensure_page_loaded(snap, &next);
            }
        }
    }

    fn handle_global_shortcuts(
        &mut self,
        ctx: &egui::Context,
        snap: &crate::controller::SharedAppState,
    ) {
        let typing = ctx.wants_keyboard_input();
        let mut trigger_back = false;
        let mut trigger_forward = false;

        ctx.input(|i| {
            if i.modifiers.ctrl && i.key_pressed(egui::Key::Q) {
                let _ = self.ctrl.cmd_tx.send(AppCommand::Quit);
                return;
            }
            if i.modifiers.ctrl && i.key_pressed(egui::Key::K) {
                self.palette_open = !self.palette_open;
                if self.palette_open {
                    self.palette_query.clear();
                    self.palette_selected = 0;
                    self.palette_focus_next = true;
                }
                return;
            }
            if self.palette_open || self.new_playlist_open || self.save_queue_open {
                return;
            }
            // Browser-style page navigation: Alt+Left / Alt+Right and Mouse Back / Forward
            if (i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft))
                || i.pointer.button_pressed(egui::PointerButton::Extra1)
            {
                trigger_back = true;
                return;
            }
            if (i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight))
                || i.pointer.button_pressed(egui::PointerButton::Extra2)
            {
                trigger_forward = true;
                return;
            }
            if i.modifiers.ctrl && i.key_pressed(egui::Key::F) {
                self.page = ActivePage::Search;
                self.focus_search_next_frame = true;
                return;
            }
            if typing {
                return;
            }
            if i.key_pressed(egui::Key::Space) {
                let _ = self.ctrl.cmd_tx.send(AppCommand::TogglePlayPause);
            } else if i.key_pressed(egui::Key::Slash) {
                self.page = ActivePage::Search;
                self.focus_search_next_frame = true;
            } else if i.key_pressed(egui::Key::N) {
                let _ = self.ctrl.cmd_tx.send(AppCommand::Next);
            } else if i.key_pressed(egui::Key::P) {
                let _ = self.ctrl.cmd_tx.send(AppCommand::Previous);
            } else if i.key_pressed(egui::Key::M) {
                let _ = self.ctrl.cmd_tx.send(AppCommand::ToggleMute);
            } else if !i.modifiers.ctrl && !i.modifiers.alt && i.key_pressed(egui::Key::Q) {
                if self.page == ActivePage::NowPlaying {
                    self.now_playing_tab = NowPlayingTab::UpNext;
                } else if self.right_drawer_open && self.now_playing_tab == NowPlayingTab::UpNext {
                    self.right_drawer_open = false;
                } else {
                    self.now_playing_tab = NowPlayingTab::UpNext;
                    self.right_drawer_open = true;
                }
            } else if !i.modifiers.ctrl && !i.modifiers.alt && i.key_pressed(egui::Key::L) {
                if self.page == ActivePage::NowPlaying {
                    self.now_playing_tab = NowPlayingTab::Lyrics;
                } else if self.right_drawer_open && self.now_playing_tab == NowPlayingTab::Lyrics {
                    self.right_drawer_open = false;
                } else {
                    self.now_playing_tab = NowPlayingTab::Lyrics;
                    self.right_drawer_open = true;
                }
                if let Some(ref ct) = snap.playback.current_track {
                    let _ = self
                        .ctrl
                        .cmd_tx
                        .send(AppCommand::LoadLyrics(ct.video_id.clone()));
                }
            } else if !i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight) {
                let cur = self
                    .ctrl
                    .state
                    .read()
                    .map(|s| s.playback.position_secs)
                    .unwrap_or(0.0);
                let _ = self.ctrl.cmd_tx.send(AppCommand::Seek(cur + 5.0));
            } else if !i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft) {
                let cur = self
                    .ctrl
                    .state
                    .read()
                    .map(|s| s.playback.position_secs)
                    .unwrap_or(0.0);
                let _ = self
                    .ctrl
                    .cmd_tx
                    .send(AppCommand::Seek((cur - 5.0).max(0.0)));
            } else if i.key_pressed(egui::Key::ArrowUp) {
                let v = self
                    .ctrl
                    .state
                    .read()
                    .map(|s| s.playback.volume)
                    .unwrap_or(0.8);
                let _ = self
                    .ctrl
                    .cmd_tx
                    .send(AppCommand::SetVolume((v + 0.05).min(1.0)));
            } else if i.key_pressed(egui::Key::ArrowDown) {
                let v = self
                    .ctrl
                    .state
                    .read()
                    .map(|s| s.playback.volume)
                    .unwrap_or(0.8);
                let _ = self
                    .ctrl
                    .cmd_tx
                    .send(AppCommand::SetVolume((v - 0.05).max(0.0)));
            }
        });

        if trigger_back {
            self.go_back(snap);
        } else if trigger_forward {
            self.go_forward(snap);
        }
    }

    fn render_new_playlist_modal(&mut self, ctx: &egui::Context) {
        if !self.new_playlist_open {
            return;
        }
        let mut close = false;
        let mut open_flag = self.new_playlist_open;
        egui::Window::new("Create New Playlist")
            .open(&mut open_flag)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(SURFACE)
                    .stroke(egui::Stroke::new(1.5_f32, BORDER_STRONG)),
            )
            .show(ctx, |ui| {
                ui.set_min_width(340.0);
                ui.label(egui::RichText::new("Playlist Name:").size(12.5).color(TEXT_MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_playlist_title)
                        .hint_text("e.g. Night Drive, Favorite OST...")
                        .desired_width(330.0),
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("Description (optional):")
                        .size(12.5)
                        .color(TEXT_MUTED),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_playlist_desc)
                        .hint_text("Short description...")
                        .desired_width(330.0),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Privacy:").size(12.5).color(TEXT_MUTED));
                    for (code, lbl) in [
                        ("PRIVATE", "Private"),
                        ("UNLISTED", "Unlisted"),
                        ("PUBLIC", "Public"),
                    ] {
                        let sel = self.new_playlist_privacy == code;
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(lbl)
                                        .size(12.0)
                                        .color(if sel { SURFACE } else { TEXT_MUTED }),
                                )
                                .fill(if sel { ACCENT } else { CARD }),
                            )
                            .clicked()
                        {
                            self.new_playlist_privacy = code.to_string();
                        }
                    }
                });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let can_create = !self.new_playlist_title.trim().is_empty();
                    if ui
                        .add_enabled(
                            can_create,
                            egui::Button::new(
                                egui::RichText::new("Create").strong().color(SURFACE),
                            )
                            .fill(ACCENT),
                        )
                        .clicked()
                    {
                        let _ = self.ctrl.cmd_tx.send(AppCommand::CreatePlaylist {
                            title: self.new_playlist_title.trim().to_string(),
                            description: self.new_playlist_desc.trim().to_string(),
                            privacy: self.new_playlist_privacy.clone(),
                        });
                        self.new_playlist_title.clear();
                        self.new_playlist_desc.clear();
                        close = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
        self.new_playlist_open = open_flag && !close;
    }

    fn render_save_queue_modal(
        &mut self,
        ctx: &egui::Context,
        snap: &crate::controller::SharedAppState,
    ) {
        if !self.save_queue_open {
            return;
        }
        let online_count = snap
            .queue
            .iter()
            .filter(|t| !t.video_id.starts_with("local:"))
            .count();
        let mut close = false;
        let mut open_flag = self.save_queue_open;
        egui::Window::new("Save Queue as Playlist")
            .open(&mut open_flag)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(SURFACE)
                    .stroke(egui::Stroke::new(1.5_f32, BORDER_STRONG)),
            )
            .show(ctx, |ui| {
                ui.set_min_width(340.0);
                ui.label(
                    egui::RichText::new(format!(
                        "Save {online_count} track(s) from the current queue to YouTube Music."
                    ))
                    .size(12.0)
                    .color(TEXT_MUTED),
                );
                ui.add_space(6.0);
                ui.label(egui::RichText::new("Playlist Name:").size(12.5).color(TEXT_MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut self.save_queue_title)
                        .hint_text("e.g. KMusic Radio Session...")
                        .desired_width(330.0),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Privacy:").size(12.5).color(TEXT_MUTED));
                    for (code, lbl) in [
                        ("PRIVATE", "Private"),
                        ("UNLISTED", "Unlisted"),
                        ("PUBLIC", "Public"),
                    ] {
                        let sel = self.save_queue_privacy == code;
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(lbl)
                                        .size(12.0)
                                        .color(if sel { SURFACE } else { TEXT_MUTED }),
                                )
                                .fill(if sel { ACCENT } else { CARD }),
                            )
                            .clicked()
                        {
                            self.save_queue_privacy = code.to_string();
                        }
                    }
                });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let can_save = online_count > 0 && !self.save_queue_title.trim().is_empty();
                    if ui
                        .add_enabled(
                            can_save,
                            egui::Button::new(
                                egui::RichText::new("Save Playlist")
                                    .strong()
                                    .color(SURFACE),
                            )
                            .fill(ACCENT),
                        )
                        .clicked()
                    {
                        let _ = self.ctrl.cmd_tx.send(AppCommand::SaveQueueAsPlaylist {
                            title: self.save_queue_title.trim().to_string(),
                            privacy: self.save_queue_privacy.clone(),
                        });
                        self.save_queue_title.clear();
                        close = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
        self.save_queue_open = open_flag && !close;
    }
}

impl eframe::App for KMusicApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.covers.poll(ctx);

        if ctx.input(|i| i.viewport().close_requested()) {
            let (close_to_tray, should_quit) = self
                .ctrl
                .state
                .read()
                .map(|s| (s.config.close_to_tray, s.should_quit))
                .unwrap_or((false, true));
            if close_to_tray && !should_quit {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                // On KDE Wayland, avoid winit's `Visible(false)` which unmaps the surface and breaks restore.
                // Delegate hiding cleanly to KWin scripting (minimized + skipTaskbar), with Minimized fallback.
                let _ = self.ctrl.cmd_tx.send(AppCommand::HideWindow);
                return;
            }
        }

        let snap = self.ctrl.state.snapshot();

        // Release GPU cover textures while minimized to tray; covers reload from disk in ~10ms on restore
        if !snap.window_visible && self.was_window_visible {
            self.covers.clear_gpu_textures();
        }
        self.was_window_visible = snap.window_visible;

        // Lazily load the ~32 MB Korean CJK font collection only if a Hangul title actually appears
        let snap_ptr = std::sync::Arc::as_ptr(&snap) as usize;
        if snap_ptr != self.last_hangul_state_ptr {
            self.last_hangul_state_ptr = snap_ptr;
            if state_contains_hangul(&snap) {
                crate::fonts::ensure_korean_font_loaded(ctx);
            }
        }

        self.handle_global_shortcuts(ctx, &snap);

        let mut want_back = false;
        let mut want_forward = false;

        // 1. Bottom persistent player bar
        egui::TopBottomPanel::bottom("kmusic_player_bar")
            .exact_height(84.0)
            .frame(
                egui::Frame::none()
                    .fill(SURFACE)
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::symmetric(14.0, 10.0)),
            )
            .show(ctx, |ui| {
                player_bar::render_player_bar(
                    ui,
                    &snap,
                    &self.ctrl.cmd_tx,
                    &mut self.covers,
                    &mut self.page,
                    &mut self.now_playing_tab,
                    &mut self.right_drawer_open,
                    &mut want_back,
                    &mut self.search_query,
                    &mut self.seeking_preview,
                );
            });

        // 2. Left navigation & playlists sidebar
        egui::SidePanel::left("kmusic_sidebar")
            .exact_width(232.0)
            .resizable(false)
            .frame(
                egui::Frame::none()
                    .fill(SURFACE)
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::symmetric(10.0, 12.0)),
            )
            .show(ctx, |ui| {
                let was_open = self.palette_open;
                sidebar::render_sidebar(
                    ui,
                    &snap,
                    &self.ctrl.cmd_tx,
                    &mut self.page,
                    !self.nav_back.is_empty(),
                    !self.nav_forward.is_empty(),
                    &mut want_back,
                    &mut want_forward,
                    &mut self.palette_open,
                    &mut self.new_playlist_open,
                );
                if !was_open && self.palette_open {
                    self.palette_query.clear();
                    self.palette_selected = 0;
                    self.palette_focus_next = true;
                }
            });

        // 2b. Optional Spotify-style right drawer (hidden automatically when full Now Playing page is active)
        if self.right_drawer_open && self.page != ActivePage::NowPlaying {
            egui::SidePanel::right("kmusic_right_drawer")
                .default_width(332.0)
                .width_range(280.0..=440.0)
                .resizable(true)
                .frame(
                    egui::Frame::none()
                        .fill(SURFACE)
                        .stroke(egui::Stroke::new(1.0_f32, theme::BORDER))
                        .inner_margin(egui::Margin::symmetric(12.0, 12.0)),
                )
                .show(ctx, |ui| {
                    views::render_right_drawer(
                        ui,
                        &snap,
                        &self.ctrl.cmd_tx,
                        &mut self.covers,
                        &mut self.page,
                        &mut self.now_playing_tab,
                        &mut self.right_drawer_open,
                        &mut self.queue_filter,
                        &mut self.save_queue_open,
                    );
                });
        }

        // 3. Central view
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(CANVAS)
                    .inner_margin(egui::Margin::symmetric(18.0, 14.0)),
            )
            .show(ctx, |ui| {
                if let Some(ref err) = snap.error_toast {
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgb(56, 26, 36))
                        .stroke(egui::Stroke::new(1.0_f32, RED))
                        .rounding(6.0)
                        .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.colored_label(RED, format!("⚠ {err}"));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("✕").clicked() {
                                            if let Ok(mut w) = self.ctrl.state.write() {
                                                w.error_toast = None;
                                            }
                                        }
                                    },
                                );
                            });
                        });
                    ui.add_space(6.0);
                } else if let Some(ref msg) = snap.status_toast {
                    egui::Frame::none()
                        .fill(theme::CARD)
                        .stroke(egui::Stroke::new(1.0_f32, theme::ACCENT))
                        .rounding(6.0)
                        .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.colored_label(TEXT, msg);
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("✕").clicked() {
                                            if let Ok(mut w) = self.ctrl.state.write() {
                                                w.status_toast = None;
                                            }
                                        }
                                    },
                                );
                            });
                        });
                    ui.add_space(6.0);
                }

                match self.page.clone() {
                    ActivePage::Home => views::render_home(
                        ui,
                        &snap,
                        &self.ctrl.cmd_tx,
                        &mut self.covers,
                        &mut self.page,
                    ),
                    ActivePage::Search => views::render_search(
                        ui,
                        &snap,
                        &self.ctrl.cmd_tx,
                        &mut self.covers,
                        &mut self.page,
                        &mut self.search_query,
                        &mut self.search_filter,
                        &mut self.focus_search_next_frame,
                    ),
                    ActivePage::Liked | ActivePage::History | ActivePage::Playlist(_) => {
                        let current_pl_id = snap
                            .active_playlist
                            .as_ref()
                            .map(|p| p.browse_id.clone())
                            .unwrap_or_default();
                        if current_pl_id != self.last_playlist_id {
                            self.playlist_filter.clear();
                            self.last_playlist_id = current_pl_id;
                        }
                        views::render_playlist_detail(
                            ui,
                            &snap,
                            &self.ctrl.cmd_tx,
                            &mut self.covers,
                            &mut self.playlist_filter,
                            &mut self.page,
                            &mut self.search_query,
                        );
                    }
                    ActivePage::Artist(_) => extra_views::render_artist(
                        ui,
                        &snap,
                        &self.ctrl.cmd_tx,
                        &mut self.covers,
                        &mut self.page,
                        &mut self.search_query,
                    ),
                    ActivePage::NowPlaying => views::render_now_playing(
                        ui,
                        &snap,
                        &self.ctrl.cmd_tx,
                        &mut self.covers,
                        &mut self.page,
                        &mut self.now_playing_tab,
                        &mut self.search_query,
                        &mut self.queue_filter,
                        &mut self.save_queue_open,
                    ),
                    ActivePage::Offline => extra_views::render_offline(
                        ui,
                        &snap,
                        &self.ctrl.cmd_tx,
                        &mut self.covers,
                        &mut self.offline_tab,
                    ),
                    ActivePage::Vault => extra_views::render_vault(
                        ui,
                        &snap,
                        &self.ctrl.cmd_tx,
                        &mut self.covers,
                        &mut self.vault_tab,
                        &mut self.vault_filter,
                    ),
                    ActivePage::Equalizer => {
                        extra_views::render_equalizer(ui, &snap, &self.ctrl.cmd_tx);
                    }
                    ActivePage::Settings => views::render_settings(
                        ui,
                        &snap,
                        &self.ctrl.cmd_tx,
                        &mut self.new_blocked_shelf,
                        &mut self.manual_cookie_input,
                    ),
                }
            });

        // 4. Modals
        self.render_new_playlist_modal(ctx);
        self.render_save_queue_modal(ctx, &snap);
        palette::render_quick_palette(
            ctx,
            &snap,
            &self.ctrl.cmd_tx,
            &mut self.page,
            &mut self.now_playing_tab,
            &mut self.search_query,
            &mut self.search_filter,
            &mut self.palette_open,
            &mut self.palette_query,
            &mut self.palette_selected,
            &mut self.palette_focus_next,
        );

        // 5. Commit navigation history transitions
        if want_back {
            if !self.nav_back.is_empty() {
                self.go_back(&snap);
            } else if self.page == ActivePage::NowPlaying {
                self.page = ActivePage::Home;
                self.last_tracked_page = ActivePage::Home;
            }
        } else if want_forward {
            self.go_forward(&snap);
        } else if self.page != self.last_tracked_page {
            self.nav_back.push(self.last_tracked_page.clone());
            if self.nav_back.len() > 50 {
                self.nav_back.remove(0);
            }
            self.nav_forward.clear();
            self.last_tracked_page = self.page.clone();
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Ok(mut s) = self.ctrl.state.write() {
            s.config.liked_ids_cache = s.liked_ids.clone();
            s.config.disliked_ids_cache = s.disliked_ids.clone();
            crate::config::save_config(&s.config);
            crate::config::save_session_state(&s.to_session_state());
            crate::config::save_vault(&s.vault);
        }
        let _ = self.ctrl.cmd_tx.send(AppCommand::Quit);
    }
}

fn state_contains_hangul(snap: &crate::controller::SharedAppState) -> bool {
    use crate::fonts::contains_hangul;
    use crate::models::ShelfItem;

    let track_has = |t: &crate::models::Track| {
        contains_hangul(&t.title) || contains_hangul(&t.artist) || contains_hangul(&t.album)
    };
    if snap.playback.current_track.as_ref().is_some_and(track_has) {
        return true;
    }
    if snap
        .lyrics
        .plain
        .as_deref()
        .is_some_and(contains_hangul)
        || snap.lyrics.synced.iter().any(|l| contains_hangul(&l.text))
    {
        return true;
    }
    if snap.queue.iter().take(40).any(track_has) {
        return true;
    }
    if snap.home_shelves.iter().any(|s| {
        contains_hangul(&s.title)
            || s.items.iter().any(|it| match it {
                ShelfItem::Track(t) => track_has(t),
                ShelfItem::Playlist(p) => {
                    contains_hangul(&p.title) || contains_hangul(&p.subtitle)
                }
            })
    }) {
        return true;
    }
    if let Some(ref pl) = snap.active_playlist {
        if contains_hangul(&pl.title) || pl.tracks.iter().take(60).any(track_has) {
            return true;
        }
    }
    if let Some(ref sr) = snap.search_results {
        if sr.tracks.iter().any(track_has)
            || sr
                .playlists
                .iter()
                .any(|p| contains_hangul(&p.title) || contains_hangul(&p.subtitle))
        {
            return true;
        }
    }
    false
}
