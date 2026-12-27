use reqwest::blocking::Client;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Copy)]
pub struct SkipSegment {
    pub start: f64,
    pub end: f64,
}

#[derive(Clone)]
pub struct SponsorBlockClient {
    http: Client,
    cache: Arc<Mutex<HashMap<String, Vec<SkipSegment>>>>,
}

impl SponsorBlockClient {
    pub fn new() -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(3))
            .user_agent("KMusic/0.1 (Linux)")
            .build()
            .expect("failed to build sponsorblock client");
        Self {
            http,
            cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Fail-silent lookup of `music_offtopic` segments (non-music intros/outros/skits).
    pub fn fetch_music_offtopic(&self, video_id: &str) -> Vec<SkipSegment> {
        if video_id.starts_with("local:") || video_id.len() < 8 {
            return Vec::new();
        }
        if let Ok(guard) = self.cache.lock() {
            if let Some(hit) = guard.get(video_id) {
                return hit.clone();
            }
        }

        let url = format!(
            "https://sponsor.ajay.app/api/skipSegments?videoID={video_id}&categories=%5B%22music_offtopic%22%5D"
        );
        let segs = match self.http.get(&url).send() {
            Ok(resp) if resp.status().is_success() => resp
                .json::<Value>()
                .ok()
                .map(|v| parse_segments(&v))
                .unwrap_or_default(),
            _ => Vec::new(),
        };

        if let Ok(mut guard) = self.cache.lock() {
            guard.insert(video_id.to_string(), segs.clone());
        }
        segs
    }
}

fn parse_segments(val: &Value) -> Vec<SkipSegment> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(seg) = item.get("segment").and_then(|v| v.as_array()) else {
            continue;
        };
        if seg.len() >= 2 {
            if let (Some(start), Some(end)) = (seg[0].as_f64(), seg[1].as_f64()) {
                if start >= 0.0 && end > start + 2.0 {
                    out.push(SkipSegment { start, end });
                }
            }
        }
    }
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_parse_sponsorblock_segments() {
        let raw = json!([
            { "segment": [0.0, 24.5], "category": "music_offtopic" },
            { "segment": [210.0, 242.0], "category": "music_offtopic" },
            { "segment": [10.0, 10.5], "category": "music_offtopic" } // too short -> ignored
        ]);
        let segs = parse_segments(&raw);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].start, 0.0);
        assert_eq!(segs[0].end, 24.5);
        assert_eq!(segs[1].start, 210.0);
    }
}
