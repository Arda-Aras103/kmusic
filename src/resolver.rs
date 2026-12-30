use reqwest::blocking::Client;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const CACHE_TTL: Duration = Duration::from_secs(45 * 60);
const VISITOR_TTL: Duration = Duration::from_secs(4 * 60 * 60);
const VISIONOS_CLIENT_VERSION: &str = "1.02";
const VISIONOS_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";

#[derive(Debug, Clone)]
pub struct ResolvedStream {
    pub url: String,
    pub duration_secs: Option<f64>,
    pub loudness_db: Option<f32>,
    pub user_agent: Option<String>,
    pub fetched_at: Instant,
}

/// Converts YouTube's `loudnessDb` (positive = louder than -14 LUFS target) to a safe linear gain.
pub fn compute_loudness_gain(loudness_db: Option<f32>, enabled: bool) -> f32 {
    if !enabled {
        return 1.0;
    }
    let Some(db) = loudness_db else {
        return 1.0;
    };
    if !db.is_finite() {
        return 1.0;
    }
    // Positive loudnessDb means the track is louder than target -> attenuate.
    // Clamp attenuation/boost so quiet tracks never clip harshly.
    let linear = 10.0_f32.powf(-db / 20.0);
    linear.clamp(0.25, 1.25)
}

#[derive(Clone)]
pub struct StreamResolver {
    http: Client,
    yt_dlp_bin: PathBuf,
    js_runtime: Option<String>,
    cache: Arc<Mutex<HashMap<String, ResolvedStream>>>,
    in_flight: Arc<Mutex<HashSet<String>>>,
    visitor_data: Arc<Mutex<Option<(String, Instant)>>>,
    visitor_lock: Arc<Mutex<()>>,
}

impl StreamResolver {
    pub fn new() -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(90))
            .build()
            .expect("failed to build resolver http client");
        Self {
            http,
            yt_dlp_bin: find_yt_dlp(),
            js_runtime: find_js_runtime(),
            cache: Arc::new(Mutex::new(HashMap::new())),
            in_flight: Arc::new(Mutex::new(HashSet::new())),
            visitor_data: Arc::new(Mutex::new(None)),
            visitor_lock: Arc::new(Mutex::new(())),
        }
    }

    /// Pre-warms `visitorData` + TLS connection pool to youtube.com in background on startup,
    /// verifying that the assigned `visitorData` is NOT in YouTube's 403 PO-token A/B bucket.
    pub fn prewarm_async(&self) {
        let this = self.clone();
        thread::Builder::new()
            .name("vesper-prewarm".into())
            .spawn(move || {
                let _ = this.get_verified_visitor_data(false);
            })
            .ok();
    }

    /// Ensures the cached `visitorData` produces HTTP 200 audio URLs.
    pub fn ensure_verified_visitor(&self, force_refresh: bool) -> bool {
        self.get_verified_visitor_data(force_refresh).is_ok()
    }

    /// Invalidates the current `visitorData` and URL cache (called if googlevideo returns 403).
    pub fn rotate_visitor_data(&self) {
        if let Ok(mut g) = self.visitor_data.lock() {
            *g = None;
        }
        if let Ok(mut g) = self.cache.lock() {
            g.clear();
        }
    }

    fn probe_stream_ok(&self, url: &str) -> bool {
        // Lightweight GET checking status only (closes immediately without downloading body)
        self.http
            .get(url)
            .header(
                "User-Agent",
                "Mozilla/5.0 (X11; Linux x86_64; rv:136.0) Gecko/20100101 Firefox/136.0",
            )
            .send()
            .map(|r| r.status().is_success())
            .unwrap_or(false)
    }

    /// Deduplicated, concurrency-capped non-blocking background URL resolution.
    /// Never spawns before a verified `visitorData` exists and caps at 2 concurrent prefetches
    /// so sweeping the mouse across a long playlist never rate-limits YouTube.
    pub fn prefetch_async(&self, video_id: String, cookies_file: Option<PathBuf>) {
        if video_id.is_empty() || video_id.starts_with("local:") {
            return;
        }
        // Wait until startup prewarm has locked in a verified HTTP-200 visitorData
        let has_verified_vd = self
            .visitor_data
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|(_, ts)| ts.elapsed() < VISITOR_TTL))
            .unwrap_or(false);
        if !has_verified_vd {
            return;
        }
        if self.get_cached(&video_id).is_some() {
            return;
        }
        {
            let Ok(mut guard) = self.in_flight.lock() else {
                return;
            };
            if guard.len() >= 2 || !guard.insert(video_id.clone()) {
                return;
            }
        }
        let this = self.clone();
        thread::Builder::new()
            .name(format!("vesper-prefetch-{video_id}"))
            .spawn(move || {
                let _ = this.resolve(&video_id, cookies_file.as_deref());
                if let Ok(mut guard) = this.in_flight.lock() {
                    guard.remove(&video_id);
                }
            })
            .ok();
    }

    pub fn get_cached(&self, video_id: &str) -> Option<ResolvedStream> {
        let mut guard = self.cache.lock().ok()?;
        if let Some(entry) = guard.get(video_id) {
            if entry.fetched_at.elapsed() < CACHE_TTL {
                return Some(entry.clone());
            }
            guard.remove(video_id);
        }
        None
    }

    pub fn invalidate(&self, video_id: &str) {
        if let Ok(mut guard) = self.cache.lock() {
            guard.remove(video_id);
        }
    }

    pub fn resolve(
        &self,
        video_id: &str,
        cookies_file: Option<&Path>,
    ) -> Result<ResolvedStream, String> {
        if let Some(hit) = self.get_cached(video_id) {
            return Ok(hit);
        }

        // Fast path (~350-450ms, zero Python spawn): direct InnerTube VISIONOS /player endpoint
        if let Ok(fast) = self.resolve_innertube_visionos(video_id) {
            if let Ok(mut guard) = self.cache.lock() {
                guard.insert(video_id.to_string(), fast.clone());
            }
            return Ok(fast);
        }

        self.resolve_fallback(video_id, cookies_file)
    }

    /// Resolves directly via yt-dlp (used when fast-path fails or a stream returns HTTP 403).
    pub fn resolve_fallback(
        &self,
        video_id: &str,
        cookies_file: Option<&Path>,
    ) -> Result<ResolvedStream, String> {
        let res = if let Some(cf) = cookies_file {
            if cf.is_file() {
                self.run_yt_dlp(video_id, Some(cf))
                    .or_else(|_| self.run_yt_dlp(video_id, None))
            } else {
                self.run_yt_dlp(video_id, None)
            }
        } else {
            self.run_yt_dlp(video_id, None)
        }?;

        if let Ok(mut guard) = self.cache.lock() {
            guard.insert(video_id.to_string(), res.clone());
        }
        Ok(res)
    }

    fn fetch_fresh_visitor_data(&self) -> Result<String, String> {
        let resp = self
            .http
            .get("https://www.youtube.com/sw.js_data")
            .header(
                "User-Agent",
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/136.0.0.0 Safari/537.36",
            )
            .send()
            .map_err(|e| format!("Failed to fetch visitorData: {e}"))?;

        let raw = resp.text().map_err(|e| e.to_string())?;
        extract_visitor_data(&raw)
            .ok_or_else(|| "visitorData not found in sw.js_data".to_string())
    }

    /// Serialized, verified-only `visitorData` acquisition.
    /// NEVER publishes an unverified `visitorData` to `self.visitor_data`, eliminating
    /// the race where concurrent resolvers/prefetches could cache 403 URLs.
    fn get_verified_visitor_data(&self, force_refresh: bool) -> Result<String, String> {
        if !force_refresh {
            if let Ok(guard) = self.visitor_data.lock() {
                if let Some((ref vd, ts)) = *guard {
                    if ts.elapsed() < VISITOR_TTL {
                        return Ok(vd.clone());
                    }
                }
            }
        }

        let _serial = self
            .visitor_lock
            .lock()
            .map_err(|_| "visitor_lock poisoned".to_string())?;

        // Re-check after acquiring lock (another thread may have just verified one!)
        if !force_refresh {
            if let Ok(guard) = self.visitor_data.lock() {
                if let Some((ref vd, ts)) = *guard {
                    if ts.elapsed() < VISITOR_TTL {
                        return Ok(vd.clone());
                    }
                }
            }
        }

        for _ in 0..6 {
            let Ok(cand) = self.fetch_fresh_visitor_data() else {
                continue;
            };
            if let Ok(probe_stream) = self.fetch_visionos_player("e-fA-gBCkj0", &cand) {
                if self.probe_stream_ok(&probe_stream.url) {
                    if let Ok(mut guard) = self.visitor_data.lock() {
                        *guard = Some((cand.clone(), Instant::now()));
                    }
                    if force_refresh {
                        if let Ok(mut cache) = self.cache.lock() {
                            cache.clear();
                        }
                    }
                    return Ok(cand);
                }
            }
        }
        Err("Failed to acquire verified HTTP 200 visitorData".into())
    }

    fn resolve_innertube_visionos(&self, video_id: &str) -> Result<ResolvedStream, String> {
        let mut visitor = self.get_verified_visitor_data(false)?;
        for attempt in 0..2 {
            match self.fetch_visionos_player(video_id, &visitor) {
                Ok(stream) => return Ok(stream),
                Err(e) if attempt == 0 && e.contains("LOGIN_REQUIRED") => {
                    visitor = self.get_verified_visitor_data(true)?;
                }
                Err(e) => return Err(e),
            }
        }
        Err("VISIONOS player request failed".into())
    }

    fn fetch_visionos_player(
        &self,
        video_id: &str,
        visitor_data: &str,
    ) -> Result<ResolvedStream, String> {
        let body = json!({
            "videoId": video_id,
            "context": {
                "client": {
                    "clientName": "VISIONOS",
                    "clientVersion": VISIONOS_CLIENT_VERSION,
                    "deviceMake": "Apple",
                    "deviceModel": "RealityDevice17,1",
                    "userAgent": VISIONOS_USER_AGENT,
                    "osName": "visionOS",
                    "osVersion": "26.5.23O471",
                    "hl": "en",
                    "timeZone": "UTC",
                    "utcOffsetMinutes": 0,
                }
            },
            "playbackContext": {
                "contentPlaybackContext": {
                    "html5Preference": "HTML5_PREF_WANTS",
                }
            },
            "contentCheckOk": true,
            "racyCheckOk": true,
        });

        let resp = self
            .http
            .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
            .header("User-Agent", VISIONOS_USER_AGENT)
            .header("Origin", "https://www.youtube.com")
            .header("X-Youtube-Client-Name", "101")
            .header("X-Youtube-Client-Version", VISIONOS_CLIENT_VERSION)
            .header("X-Goog-Visitor-Id", visitor_data)
            .json(&body)
            .send()
            .map_err(|e| e.to_string())?;

        if !resp.status().is_success() {
            return Err(format!("VISIONOS player HTTP {}", resp.status()));
        }

        let json: Value = resp.json().map_err(|e| e.to_string())?;
        let status = json
            .pointer("/playabilityStatus/status")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if status != "OK" {
            return Err(format!("VISIONOS player status: {status}"));
        }

        let duration_secs = json
            .pointer("/videoDetails/lengthSeconds")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<f64>().ok());

        let config_loudness = json
            .pointer("/playerConfig/audioConfig/loudnessDb")
            .and_then(|v| v.as_f64())
            .map(|x| x as f32)
            .or_else(|| {
                let perc = json
                    .pointer("/playerConfig/audioConfig/perceptualLoudnessDb")
                    .and_then(|v| v.as_f64())?;
                let target = json
                    .pointer("/playerConfig/audioConfig/loudnessTargetLkfs")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(-14.0);
                Some((perc - target) as f32)
            });

        let formats = json
            .pointer("/streamingData/adaptiveFormats")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "No adaptiveFormats found".to_string())?;

        // Score audio formats: prefer Opus 251 > M4A 140 > highest audio bitrate
        let mut best: Option<(i64, String, Option<f32>)> = None;
        for f in formats {
            let mime = f.get("mimeType").and_then(|v| v.as_str()).unwrap_or("");
            if !mime.starts_with("audio/") {
                continue;
            }
            let Some(url) = f.get("url").and_then(|v| v.as_str()) else {
                continue;
            };
            if !url.starts_with("http") {
                continue;
            }
            let itag = f.get("itag").and_then(|v| v.as_i64()).unwrap_or(0);
            let bitrate = f.get("bitrate").and_then(|v| v.as_i64()).unwrap_or(0);
            let bonus = match itag {
                251 => 1_000_000, // Best Opus
                140 => 700_000,   // Best AAC/M4A
                250 => 500_000,
                _ if mime.contains("opus") => 400_000,
                _ => 0,
            };
            let score = bonus + bitrate;
            let fmt_loud = f
                .get("loudnessDb")
                .and_then(|v| v.as_f64())
                .map(|x| x as f32)
                .or(config_loudness);

            if best.as_ref().map(|(s, _, _)| score > *s).unwrap_or(true) {
                best = Some((score, url.to_string(), fmt_loud));
            }
        }

        let (_, url, loudness_db) =
            best.ok_or_else(|| "No direct audio URL found".to_string())?;

        // IMPORTANT: Do NOT pass VISIONOS_USER_AGENT to googlevideo.com / ffmpeg —
        // Safari UA triggers HTTP 403 on adaptive audio URLs, whereas default UA succeeds (HTTP 200).
        Ok(ResolvedStream {
            url,
            duration_secs,
            loudness_db,
            user_agent: None,
            fetched_at: Instant::now(),
        })
    }

    fn run_yt_dlp(
        &self,
        video_id: &str,
        cookies_file: Option<&Path>,
    ) -> Result<ResolvedStream, String> {
        let watch_url = format!("https://music.youtube.com/watch?v={video_id}");
        let mut cmd = Command::new(&self.yt_dlp_bin);
        cmd.args([
            "-f",
            "bestaudio[ext=webm]/bestaudio[ext=m4a]/bestaudio/best",
            "--no-playlist",
            "--no-warnings",
            "--quiet",
            "--print",
            "%(duration)s",
            "--print",
            "%(url)s",
        ]);
        if let Some(ref rt) = self.js_runtime {
            cmd.arg("--js-runtimes").arg(rt);
        }
        if let Some(cf) = cookies_file {
            cmd.arg("--cookies").arg(cf);
        }
        cmd.arg(&watch_url);

        let output = cmd.output().map_err(|e| {
            format!(
                "Failed to run yt-dlp ({}): {e}",
                self.yt_dlp_bin.display()
            )
        })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "Failed to resolve stream ({video_id}): {}",
                stderr.trim()
            ));
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let lines: Vec<&str> = stdout
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect();

        let (duration_secs, url) = match lines.as_slice() {
            [dur, url, ..] if url.starts_with("http") => {
                (dur.parse::<f64>().ok(), (*url).to_string())
            }
            [url] if url.starts_with("http") => (None, (*url).to_string()),
            _ => {
                return Err(format!(
                    "yt-dlp returned no valid stream URL ({video_id})"
                ));
            }
        };

        Ok(ResolvedStream {
            url,
            duration_secs,
            loudness_db: None,
            user_agent: None,
            fetched_at: Instant::now(),
        })
    }
}

fn extract_visitor_data(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i + 24 < bytes.len() {
        if bytes[i] == b'"' && bytes[i + 1] == b'C' && bytes[i + 2] == b'g' {
            let start = i + 1;
            let mut end = start + 2;
            while end < bytes.len() && bytes[end] != b'"' {
                let c = bytes[end];
                if !(c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'%')) {
                    end = start;
                    break;
                }
                end += 1;
            }
            if end > start + 20 && end < bytes.len() && bytes[end] == b'"' {
                return Some(raw[start..end].to_string());
            }
        }
        i += 1;
    }
    None
}

fn find_yt_dlp() -> PathBuf {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
    let candidates = [
        home.join(".local/bin/yt-dlp"),
        PathBuf::from("/usr/bin/yt-dlp"),
        PathBuf::from("/usr/local/bin/yt-dlp"),
    ];
    for c in candidates {
        if c.is_file() {
            return c;
        }
    }
    PathBuf::from("yt-dlp")
}

/// Detect an installed JS runtime for yt-dlp's YouTube EJS solver (yt-dlp >= 2026
/// only enables `deno` by default and requires `--js-runtimes <name>:<path>` for node/bun/quickjs).
fn find_js_runtime() -> Option<String> {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
    let specs: &[(&str, &[PathBuf])] = &[
        (
            "deno",
            &[
                home.join(".deno/bin/deno"),
                home.join(".local/bin/deno"),
                PathBuf::from("/usr/bin/deno"),
                PathBuf::from("/usr/local/bin/deno"),
            ],
        ),
        (
            "node",
            &[
                PathBuf::from("/usr/bin/node"),
                PathBuf::from("/usr/local/bin/node"),
                home.join(".local/bin/node"),
            ],
        ),
        (
            "bun",
            &[
                home.join(".bun/bin/bun"),
                home.join(".local/bin/bun"),
                PathBuf::from("/usr/bin/bun"),
            ],
        ),
        (
            "quickjs",
            &[
                PathBuf::from("/usr/bin/qjs"),
                PathBuf::from("/usr/local/bin/qjs"),
                home.join(".local/bin/qjs"),
            ],
        ),
    ];
    for (name, paths) in specs {
        for p in *paths {
            if p.is_file() {
                return Some(format!("{name}:{}", p.display()));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_loudness_gain_normalization() {
        assert!((compute_loudness_gain(Some(0.0), true) - 1.0).abs() < 1e-4);
        assert!((compute_loudness_gain(Some(6.0206), true) - 0.5).abs() < 0.01);
        // Quiet tracks capped at 1.25x to avoid clipping
        assert!((compute_loudness_gain(Some(-12.0), true) - 1.25).abs() < 1e-4);
        // Disabled -> unity gain
        assert_eq!(compute_loudness_gain(Some(8.0), false), 1.0);
    }

    #[test]
    fn test_extract_visitor_data_from_sw_js() {
        let sample = r#")] }'
[[["a","Cgt0WmNsS3RBcm5NYyiYkMHZBjIKCgJUUhIEGgAgLUgB"]]]"#;
        assert_eq!(
            extract_visitor_data(sample).as_deref(),
            Some("Cgt0WmNsS3RBcm5NYyiYkMHZBjIKCgJUUhIEGgAgLUgB")
        );
        assert_eq!(extract_visitor_data("no visitor here"), None);
    }
}
