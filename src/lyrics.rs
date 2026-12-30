use crate::innertube::InnerTubeClient;
use crate::models::{LyricLine, LyricsData, Track};
use reqwest::blocking::Client;
use serde::Deserialize;
use std::sync::OnceLock;
use std::time::Duration;

const LRCLIB_USER_AGENT: &str = "Vesper/0.1 (Native Rust YouTube Music client)";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrcLibRecord {
    #[serde(default)]
    track_name: String,
    #[serde(default)]
    artist_name: String,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    instrumental: Option<bool>,
    #[serde(default)]
    plain_lyrics: Option<String>,
    #[serde(default)]
    synced_lyrics: Option<String>,
}

/// Parses standard LRC text (`[mm:ss.xx]`, `[mm:ss.xxx]`, multi-timestamp lines, optional `[offset:ms]`).
pub fn parse_lrc(raw: &str) -> Vec<LyricLine> {
    let mut offset_secs = 0.0_f64;
    let mut lines: Vec<LyricLine> = Vec::new();

    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("[offset:") {
            if let Some(val_str) = rest.strip_suffix(']') {
                if let Ok(ms) = val_str.trim().parse::<f64>() {
                    offset_secs = ms / 1000.0;
                }
            }
            continue;
        }

        let mut timestamps: Vec<f64> = Vec::new();
        let mut cursor = trimmed;
        while cursor.starts_with('[') {
            let Some(close_idx) = cursor.find(']') else {
                break;
            };
            let tag = &cursor[1..close_idx];
            if let Some(ts) = parse_lrc_timestamp(tag) {
                timestamps.push(ts);
                cursor = &cursor[close_idx + 1..];
            } else {
                break;
            }
        }

        if timestamps.is_empty() {
            continue;
        }
        let text = cursor.trim();
        if text.is_empty() {
            continue;
        }
        for ts in timestamps {
            lines.push(LyricLine {
                time_secs: (ts - offset_secs).max(0.0),
                text: text.to_string(),
            });
        }
    }

    lines.sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
    lines
}

fn parse_lrc_timestamp(tag: &str) -> Option<f64> {
    let (min_str, sec_str) = tag.split_once(':')?;
    if min_str.is_empty() || !min_str.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mins: f64 = min_str.parse().ok()?;
    let secs: f64 = sec_str.parse().ok()?;
    if !secs.is_finite() || secs < 0.0 {
        return None;
    }
    Some(mins * 60.0 + secs)
}

/// Returns the index of the currently active synced lyric line for `position_secs`.
pub fn active_lyric_index(lines: &[LyricLine], position_secs: f64) -> Option<usize> {
    if lines.is_empty() {
        return None;
    }
    let target = position_secs + 0.15;
    let pos = lines.partition_point(|l| l.time_secs <= target);
    pos.checked_sub(1)
}

/// Strips noisy YouTube suffixes like `(Official Music Video)` or `[Lyrics]` for better LRCLIB hits.
pub fn clean_track_title(title: &str) -> String {
    let mut s = title.trim().to_string();
    let noisy_markers = [
        "official video",
        "official music video",
        "official audio",
        "official lyric video",
        "lyric video",
        "lyrics",
        "visualizer",
        "music video",
        "audio",
        "hd",
        "4k",
    ];

    for (open, close) in [('(', ')'), ('[', ']')] {
        while let Some(start) = s.rfind(open) {
            let Some(rel_end) = s[start..].find(close) else {
                break;
            };
            let end = start + rel_end;
            let inner = s[start + 1..end].trim().to_lowercase();
            if noisy_markers.iter().any(|m| inner == *m || inner.contains(m)) {
                let mut next = String::with_capacity(s.len());
                next.push_str(s[..start].trim_end());
                let after = s[end + 1..].trim_start();
                if !after.is_empty() {
                    if !next.is_empty() {
                        next.push(' ');
                    }
                    next.push_str(after);
                }
                s = next;
            } else {
                break;
            }
        }
    }

    s.trim().to_string()
}

fn primary_artist(artist: &str) -> String {
    let trimmed = artist.trim();
    for sep in [" • ", ", ", " & ", " feat. ", " ft. ", " x "] {
        if let Some((first, _)) = trimmed.split_once(sep) {
            let f = first.trim();
            if !f.is_empty() {
                return f.to_string();
            }
        }
    }
    trimmed.to_string()
}

fn lrclib_client() -> &'static Client {
    static HTTP: OnceLock<Client> = OnceLock::new();
    HTTP.get_or_init(|| {
        Client::builder()
            .user_agent(LRCLIB_USER_AGENT)
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(5))
            .pool_max_idle_per_host(2)
            .build()
            .expect("lrclib HTTP client")
    })
}

fn query_lrclib(track: &Track) -> Option<LyricsData> {
    let http = lrclib_client();
    let raw_title = track.title.trim();
    let raw_artist = track.artist.trim();
    if raw_title.is_empty() {
        return None;
    }

    let cleaned_title = clean_track_title(raw_title);
    let artist = primary_artist(raw_artist);

    // 1. Direct exact lookup via /api/get
    let mut params: Vec<(&str, String)> = vec![("track_name", cleaned_title.clone())];
    if !artist.is_empty() {
        params.push(("artist_name", artist.clone()));
    }
    if !track.album.trim().is_empty() {
        params.push(("album_name", track.album.trim().to_string()));
    }
    if let Some(dur) = track.duration_secs.filter(|&d| d > 0) {
        params.push(("duration", dur.to_string()));
    }

    let mut plain_backup: Option<String> = None;

    if let Ok(resp) = http
        .get("https://lrclib.net/api/get")
        .query(&params)
        .send()
    {
        if resp.status().is_success() {
            if let Ok(rec) = resp.json::<LrcLibRecord>() {
                if let Some(data) = record_to_lyrics(&rec) {
                    if !data.synced.is_empty() {
                        return Some(data);
                    }
                    if data.plain.is_some() {
                        plain_backup = data.plain;
                    }
                }
            }
        }
    }

    // 2. Fallback fuzzy search via /api/search
    let mut search_params: Vec<(&str, String)> = vec![("track_name", cleaned_title.clone())];
    if !artist.is_empty() {
        search_params.push(("artist_name", artist.clone()));
    }
    if let Ok(resp) = http
        .get("https://lrclib.net/api/search")
        .query(&search_params)
        .send()
    {
        if resp.status().is_success() {
            if let Ok(records) = resp.json::<Vec<LrcLibRecord>>() {
                if let Some(best) = pick_best_lrclib_match(
                    &records,
                    &cleaned_title,
                    &artist,
                    track.duration_secs,
                ) {
                    if let Some(data) = record_to_lyrics(best) {
                        if !data.synced.is_empty() {
                            return Some(data);
                        }
                        if plain_backup.is_none() {
                            plain_backup = data.plain;
                        }
                    }
                }
            }
        }
    }

    plain_backup.map(|plain| LyricsData {
        synced: Vec::new(),
        plain: Some(plain),
        source: Some("LRCLIB".into()),
    })
}

fn record_to_lyrics(rec: &LrcLibRecord) -> Option<LyricsData> {
    if rec.instrumental == Some(true) {
        return None;
    }
    let synced = rec
        .synced_lyrics
        .as_deref()
        .map(parse_lrc)
        .unwrap_or_default();
    let plain = rec
        .plain_lyrics
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    if synced.is_empty() && plain.is_none() {
        return None;
    }
    Some(LyricsData {
        synced,
        plain,
        source: Some("LRCLIB".into()),
    })
}

fn pick_best_lrclib_match<'a>(
    records: &'a [LrcLibRecord],
    title: &str,
    artist: &str,
    duration_secs: Option<u64>,
) -> Option<&'a LrcLibRecord> {
    let title_l = title.to_lowercase();
    let artist_l = artist.to_lowercase();

    records
        .iter()
        .filter(|r| r.instrumental != Some(true))
        .filter(|r| {
            r.synced_lyrics
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false)
                || r.plain_lyrics
                    .as_deref()
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false)
        })
        .filter(|r| {
            if let (Some(want), Some(got)) = (duration_secs, r.duration) {
                (got - want as f64).abs() <= 15.0
            } else {
                true
            }
        })
        .max_by_key(|r| {
            let mut score: i32 = 0;
            if r.synced_lyrics
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false)
            {
                score += 100;
            }
            let rt = r.track_name.to_lowercase();
            let ra = r.artist_name.to_lowercase();
            if rt == title_l {
                score += 40;
            } else if rt.contains(&title_l) || title_l.contains(&rt) {
                score += 20;
            }
            if !artist_l.is_empty() {
                if ra == artist_l {
                    score += 35;
                } else if ra.contains(&artist_l) || artist_l.contains(&ra) {
                    score += 15;
                }
            }
            if let (Some(want), Some(got)) = (duration_secs, r.duration) {
                let diff = (got - want as f64).abs();
                if diff <= 2.0 {
                    score += 25;
                } else if diff <= 6.0 {
                    score += 12;
                }
            }
            score
        })
}

/// Fetches synced lyrics from LRCLIB first; falls back to YouTube Music lyrics, then LRCLIB plain text.
pub fn fetch_lyrics_with_fallback(
    client: &InnerTubeClient,
    track: Option<&Track>,
    video_id: &str,
) -> Result<LyricsData, String> {
    let mut lrclib_plain: Option<String> = None;

    if let Some(t) = track {
        if let Some(data) = query_lrclib(t) {
            if !data.synced.is_empty() {
                return Ok(data);
            }
            lrclib_plain = data.plain;
        }
    }

    if !video_id.starts_with("local:") {
        match client.fetch_lyrics(video_id) {
            Ok(Some(text)) if !text.trim().is_empty() => {
                return Ok(LyricsData {
                    synced: Vec::new(),
                    plain: Some(text),
                    source: Some("YouTube Music".into()),
                });
            }
            Ok(_) => {}
            Err(e) => {
                if let Some(plain) = lrclib_plain {
                    return Ok(LyricsData {
                        synced: Vec::new(),
                        plain: Some(plain),
                        source: Some("LRCLIB".into()),
                    });
                }
                return Err(e);
            }
        }
    }

    if let Some(plain) = lrclib_plain {
        return Ok(LyricsData {
            synced: Vec::new(),
            plain: Some(plain),
            source: Some("LRCLIB".into()),
        });
    }

    Ok(LyricsData::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_lrc_multi_timestamps_and_metadata() {
        let sample = "\
[ar:MYTH & ROID]
[ti:theater D]
[offset:500]
[00:12.50]First line
[00:20.00][01:05.250]Chorus repeated
[00:15.00]
invalid line without timestamp
";
        let lines = parse_lrc(sample);
        assert_eq!(lines.len(), 3);
        assert!((lines[0].time_secs - 12.0).abs() < 0.01);
        assert_eq!(lines[0].text, "First line");
        assert!((lines[1].time_secs - 19.5).abs() < 0.01);
        assert_eq!(lines[1].text, "Chorus repeated");
        assert!((lines[2].time_secs - 64.75).abs() < 0.01);
        assert_eq!(lines[2].text, "Chorus repeated");
    }

    #[test]
    fn test_active_lyric_index_boundaries() {
        let lines = vec![
            LyricLine {
                time_secs: 5.0,
                text: "A".into(),
            },
            LyricLine {
                time_secs: 12.0,
                text: "B".into(),
            },
            LyricLine {
                time_secs: 20.0,
                text: "C".into(),
            },
        ];
        assert_eq!(active_lyric_index(&lines, 0.0), None);
        assert_eq!(active_lyric_index(&lines, 4.9), Some(0)); // within 0.15s lead-in
        assert_eq!(active_lyric_index(&lines, 11.5), Some(0));
        assert_eq!(active_lyric_index(&lines, 12.0), Some(1));
        assert_eq!(active_lyric_index(&lines, 99.0), Some(2));
    }

    #[test]
    fn test_clean_track_title_strips_youtube_suffixes() {
        assert_eq!(
            clean_track_title("Love Psalm (Official Audio)"),
            "Love Psalm"
        );
        assert_eq!(
            clean_track_title("Only Way [Official Music Video]"),
            "Only Way"
        );
        assert_eq!(
            clean_track_title("Hacking to the Gate (TV Size)"),
            "Hacking to the Gate (TV Size)"
        );
    }
}
