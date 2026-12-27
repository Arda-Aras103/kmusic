//! Loads KDE Plasma system fonts via fontconfig (adapted from kquicklook).
//! Ensures crisp Turkish UTF-8 text and monochrome media symbols with zero binary bloat.

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

static KOREAN_FONT_LOADED: AtomicBool = AtomicBool::new(false);

/// Returns true if `text` contains Korean Hangul characters.
pub fn contains_hangul(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(
            c as u32,
            0xAC00..=0xD7A3 | 0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F
        )
    })
}

/// Hint glibc on Linux to return freed heap arenas back to the OS.
pub fn trim_heap_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::malloc_trim(0);
    }
}

fn normalize_face_index(path: &Path, raw_index: u32) -> u32 {
    let is_ttc = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ttc"));
    if is_ttc {
        raw_index & 0xFFFF
    } else {
        0
    }
}

fn is_usable(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(ext.as_str(), "ttf" | "otf" | "ttc") && path.is_file()
}

fn fc_match(pattern: &str) -> Option<(PathBuf, u32)> {
    let out = Command::new("fc-match")
        .args(["--format=%{file}\n%{index}", pattern])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines();
    let file = PathBuf::from(lines.next()?.trim());
    let raw_index = lines.next().and_then(|i| i.trim().parse().ok()).unwrap_or(0);
    let index = normalize_face_index(&file, raw_index);
    is_usable(&file).then_some((file, index))
}

fn known_path(candidates: &[&str]) -> Option<(PathBuf, u32)> {
    candidates
        .iter()
        .map(PathBuf::from)
        .find(|p| is_usable(p))
        .map(|p| (p, 0))
}

const SANS_PATHS: &[&str] = &[
    "/usr/share/fonts/google-noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/google-noto-vf/NotoSans[wght].ttf",
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
    "/usr/share/fonts/liberation-sans/LiberationSans-Regular.ttf",
];

const MONO_PATHS: &[&str] = &[
    "/usr/share/fonts/google-noto-vf/NotoSansMono[wght].ttf",
    "/usr/share/fonts/hack-fonts/Hack-Regular.ttf",
    "/usr/share/fonts/dejavu-sans-mono-fonts/DejaVuSansMono.ttf",
    "/usr/share/fonts/liberation-mono/LiberationMono-Regular.ttf",
];

const SYMBOL1_PATHS: &[&str] = &[
    "/usr/share/fonts/google-noto-vf/NotoSansSymbols[wght].ttf",
    "/usr/share/fonts/google-noto/NotoSansSymbols-Regular.ttf",
    "/usr/share/fonts/noto/NotoSansSymbols-Regular.ttf",
];

const SYMBOL2_PATHS: &[&str] = &[
    "/usr/share/fonts/google-noto/NotoSansSymbols2-Regular.ttf",
    "/usr/share/fonts/google-noto-symbols2/NotoSansSymbols2-Regular.ttf",
    "/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf",
];

const MATH_PATHS: &[&str] = &[
    "/usr/share/fonts/google-noto/NotoSansMath-Regular.ttf",
    "/usr/share/fonts/noto/NotoSansMath-Regular.ttf",
];

const MEDIA_SYMBOL_PATHS: &[&str] = &[
    "/usr/share/fonts/adwaita-mono-fonts/AdwaitaMono-Regular.ttf",
    "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];

const EXTRA_SYMBOL_PATHS: &[&str] = &[
    "/usr/share/fonts/source-foundry-hack-fonts/Hack-Regular.ttf",
    "/usr/share/fonts/nerd-fonts/Lilex/LilexNerdFontPropo-Regular.ttf",
    "/usr/share/fonts/opensymbol/opens___.ttf",
];

const CJK_PATHS: &[&str] = &[
    "/usr/share/fonts/google-droid-sans-fonts/DroidSansFallbackFull.ttf",
    "/usr/share/fonts/droid/DroidSansFallbackFull.ttf",
    "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
];

fn load_unique(
    name: &str,
    found: Option<(PathBuf, u32)>,
    loaded: &mut Vec<(PathBuf, u32, String)>,
    defs: &mut FontDefinitions,
) -> Option<String> {
    let (path, index) = found?;
    if let Some((_, _, existing)) = loaded.iter().find(|(p, i, _)| *p == path && *i == index) {
        return Some(existing.clone());
    }
    let bytes = std::fs::read(&path).ok()?;
    let mut data = FontData::from_owned(bytes);
    data.index = index;
    defs.font_data.insert(name.to_owned(), data);
    loaded.push((path, index, name.to_owned()));
    Some(name.to_owned())
}

pub fn system_font_definitions_with_options(include_korean: bool) -> Option<FontDefinitions> {
    let mut defs = FontDefinitions::empty();
    let mut loaded = Vec::new();

    let sans = load_unique(
        "sans",
        fc_match("sans-serif").or_else(|| known_path(SANS_PATHS)),
        &mut loaded,
        &mut defs,
    )?;
    let mono = load_unique(
        "mono",
        fc_match("monospace").or_else(|| known_path(MONO_PATHS)),
        &mut loaded,
        &mut defs,
    )
    .unwrap_or_else(|| sans.clone());
    let symbols1 = load_unique(
        "symbols1",
        known_path(SYMBOL1_PATHS).or_else(|| fc_match("Noto Sans Symbols")),
        &mut loaded,
        &mut defs,
    );
    let symbols2 = load_unique(
        "symbols2",
        known_path(SYMBOL2_PATHS).or_else(|| fc_match("Noto Sans Symbols 2")),
        &mut loaded,
        &mut defs,
    );
    let math = load_unique(
        "math",
        known_path(MATH_PATHS).or_else(|| fc_match("Noto Sans Math")),
        &mut loaded,
        &mut defs,
    );
    let media_sym = load_unique(
        "media_sym",
        known_path(MEDIA_SYMBOL_PATHS).or_else(|| fc_match("Adwaita Mono")),
        &mut loaded,
        &mut defs,
    );
    let extra_sym = load_unique(
        "extra_sym",
        known_path(EXTRA_SYMBOL_PATHS),
        &mut loaded,
        &mut defs,
    );
    let cjk = load_unique(
        "cjk",
        known_path(CJK_PATHS)
            .or_else(|| fc_match("Noto Sans CJK JP"))
            .or_else(|| fc_match(":lang=ja")),
        &mut loaded,
        &mut defs,
    );
    // Defer the ~32 MB NotoSansCJK-VF.ttc Korean collection until a Hangul title actually appears.
    let cjk_kr = if include_korean {
        load_unique(
            "cjk_kr",
            fc_match("Noto Sans CJK KR").or_else(|| fc_match(":lang=ko")),
            &mut loaded,
            &mut defs,
        )
    } else {
        None
    };

    let mut prop = vec![sans.clone()];
    let mut monos = vec![mono];

    for extra in [symbols1, symbols2, math, media_sym, extra_sym, cjk, cjk_kr]
        .into_iter()
        .flatten()
    {
        if !prop.contains(&extra) {
            prop.push(extra.clone());
        }
        if !monos.contains(&extra) {
            monos.push(extra);
        }
    }
    if !monos.contains(&sans) {
        monos.push(sans);
    }

    defs.families.insert(FontFamily::Proportional, prop);
    defs.families.insert(FontFamily::Monospace, monos);
    Some(defs)
}

pub fn apply_system_fonts(ctx: &egui::Context) {
    if let Some(defs) = system_font_definitions_with_options(false) {
        ctx.set_fonts(defs);
        trim_heap_memory();
    }
}

/// Lazily loads the Korean CJK font collection the first time Hangul text is encountered.
pub fn ensure_korean_font_loaded(ctx: &egui::Context) {
    if KOREAN_FONT_LOADED.swap(true, Ordering::AcqRel) {
        return;
    }
    if let Some(defs) = system_font_definitions_with_options(true) {
        ctx.set_fonts(defs);
        trim_heap_memory();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_system_fonts_cover_all_ui_glyphs_turkish_and_cjk() {
        // Verify startup font chain (without heavy 32MB Korean TTC) covers Turkish, symbols, JP & ZH
        let base_defs = system_font_definitions_with_options(false)
            .expect("base system fonts should be available");
        let base_ctx = egui::Context::default();
        base_ctx.set_fonts(base_defs);
        let base_required = concat!(
            "ğĞüÜşŞıİöÖçÇ",
            "·»—’•…←↑→↓↗↻⇄⌂⌕⏭⏮⏸▶●◷☰♡♥♪♫⚙⚠✓✕❚",
            "空想メソロギヰ妖精帝國あいう周杰倫"
        );
        let _ = base_ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.label(base_required);
            });
        });
        let base_missing: Vec<String> = base_ctx.fonts(|fonts| {
            let mut guard = fonts.lock();
            let font = guard.fonts.font(&egui::FontId::proportional(14.0));
            let chars = font.characters();
            base_required
                .chars()
                .filter(|ch| !chars.contains_key(ch))
                .map(|ch| format!("'{ch}' (U+{:04X})", ch as u32))
                .collect()
        });
        assert!(
            base_missing.is_empty(),
            "Missing glyphs in base font chain: {base_missing:?}"
        );
        assert!(contains_hangul("아이유"));
        assert!(!contains_hangul("空想メソロギヰ"));

        // Verify full chain (with lazy Korean enabled) covers Korean too
        let defs = system_font_definitions_with_options(true)
            .expect("full system fonts should be available");
        let ctx = egui::Context::default();
        ctx.set_fonts(defs);
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.label("Beğenilen Şarkılar — Çalma Kuyruğu ♪ ▶ ⏸ ⏮ ⏭ ♥ ♡ ⇄ ↻ ☰ ⚙ 空想メソロギヰ");
            });
        });

        let required = concat!(
            // Turkish
            "ğĞüÜşŞıİöÖçÇ",
            // Every UI symbol used across sidebar, player_bar, views, toasts
            "·»—’•…←↑→↓↗↻⇄⌂⌕⏭⏮⏸▶●◷☰♡♥♪♫⚙⚠✓✕❚",
            // CJK: Japanese (Kanji, Katakana, Hiragana), Chinese, Korean
            "空想メソロギヰ妖精帝國あいう周杰倫아이유"
        );

        let missing: Vec<String> = ctx.fonts(|fonts| {
            let mut guard = fonts.lock();
            let font = guard.fonts.font(&egui::FontId::proportional(14.0));
            let chars = font.characters();
            required
                .chars()
                .filter(|ch| !chars.contains_key(ch))
                .map(|ch| format!("'{ch}' (U+{:04X})", ch as u32))
                .collect()
        });

        assert!(
            missing.is_empty(),
            "Missing glyphs in proportional font chain: {missing:?}"
        );

        // Also verify glyphs actually rasterize with non-zero bounding box in the atlas
        // (catches CFF2 variable fonts whose cmap loads but outlines fail to rasterize)
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.label(required);
            });
        });
        let empty_raster: Vec<String> = ctx.fonts(|fonts| {
            let font_id = egui::FontId::proportional(14.0);
            let galley = fonts.layout_no_wrap(required.to_string(), font_id, egui::Color32::WHITE);
            let mut empty = Vec::new();
            for row in &galley.rows {
                for g in &row.glyphs {
                    if !g.chr.is_whitespace()
                        && (g.uv_rect.size.x <= 0.0 || g.uv_rect.size.y <= 0.0)
                    {
                        empty.push(format!("'{}' (U+{:04X})", g.chr, g.chr as u32));
                    }
                }
            }
            empty
        });

        assert!(
            empty_raster.is_empty(),
            "Glyphs had empty rasterization (invisible in UI): {empty_raster:?}"
        );
    }
}
