use crate::mpris::ExternalControl;
use crossbeam_channel::Sender;
use ksni::blocking::{Handle, TrayMethods};
use ksni::{Icon, MenuItem, ToolTip, Tray};

pub struct KMusicTray {
    pub now_playing: String,
    pub is_playing: bool,
    pub control_tx: Sender<ExternalControl>,
    icon_cache: Vec<Icon>,
}

impl KMusicTray {
    pub fn spawn(control_tx: Sender<ExternalControl>) -> Option<Handle<Self>> {
        let tray = Self {
            now_playing: "Stopped".into(),
            is_playing: false,
            control_tx,
            icon_cache: vec![build_tokyo_night_tray_icon()],
        };
        tray.spawn().ok()
    }
}

impl Tray for KMusicTray {
    fn id(&self) -> String {
        "kmusic".into()
    }

    fn title(&self) -> String {
        "KMusic".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        self.icon_cache.clone()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: "KMusic — YouTube Music".into(),
            description: self.now_playing.clone(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.control_tx.send(ExternalControl::ToggleWindow);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        use ksni::menu::StandardItem;
        let play_label = if self.is_playing {
            "Pause"
        } else {
            "Play"
        };
        vec![
            StandardItem {
                label: format!("♪ {}", self.now_playing),
                enabled: false,
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: play_label.into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.control_tx.send(ExternalControl::PlayPause);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Next Track".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.control_tx.send(ExternalControl::Next);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Previous Track".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.control_tx.send(ExternalControl::Previous);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Show / Hide Window".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.control_tx.send(ExternalControl::ToggleWindow);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Quit".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.control_tx.send(ExternalControl::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Generate a crisp 32x32 ARGB32 Tokyo Night circle + play triangle icon (no external assets required).
pub fn build_tokyo_night_tray_icon() -> Icon {
    let size: i32 = 32;
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    let cx = 15.5_f32;
    let cy = 15.5_f32;

    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let dist = (dx * dx + dy * dy).sqrt();

            // Play triangle inside circle
            let tx = x as f32 - 12.5;
            let ty = (y as f32 - cy).abs();
            let in_play = (0.0..=10.5).contains(&tx) && ty <= (10.5 - tx) * 0.62;

            let (a, r, g, b): (u8, u8, u8, u8) = if dist > 14.8 {
                (0, 0, 0, 0)
            } else if dist > 13.0 {
                // Accent ring #7aa2f7
                (255, 122, 162, 247)
            } else if in_play {
                // Crisp play symbol #c0caf5
                (255, 192, 202, 245)
            } else {
                // Tokyo Night card fill #1a1b26
                (255, 26, 27, 38)
            };

            // StatusNotifierItem expects network byte order ARGB32
            data.push(a);
            data.push(r);
            data.push(g);
            data.push(b);
        }
    }

    Icon {
        width: size,
        height: size,
        data,
    }
}

/// RGBA8 window icon for eframe ViewportBuilder::with_icon
pub fn build_window_icon_rgba() -> (Vec<u8>, u32, u32) {
    let icon = build_tokyo_night_tray_icon();
    let mut rgba = Vec::with_capacity(icon.data.len());
    for &[a, r, g, b] in icon.data.as_chunks::<4>().0 {
        rgba.push(r); // R
        rgba.push(g); // G
        rgba.push(b); // B
        rgba.push(a); // A
    }
    (rgba, icon.width as u32, icon.height as u32)
}
