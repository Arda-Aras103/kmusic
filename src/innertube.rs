use crate::cookies::{AuthCookies, YTM_ORIGIN};
use crate::models::{
    is_shelf_blocked, parse_duration_text, ArtistDetail, ArtistSummary, HomeShelf, PlaylistDetail,
    PlaylistSummary, SearchFilter, SearchResults, ShelfItem, Track, YouTubeAccount,
};
use reqwest::blocking::Client;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const USER_AGENT: &str =
    "Mozilla/5.0 (X11; Linux x86_64; rv:136.0) Gecko/20100101 Firefox/136.0";
const CLIENT_VERSION: &str = "1.20260401.01.00";
const POST_JSON_RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(2)];

fn is_transient_transport_error(err: &reqwest::Error) -> bool {
    err.is_timeout() || err.is_connect() || err.is_body() || err.is_decode() || err.is_request()
}

fn retry_transient<T, F>(delays: &[Duration], mut op: F) -> Result<T, String>
where
    F: FnMut() -> Result<T, (String, bool)>,
{
    let mut attempt = 0;
    loop {
        match op() {
            Ok(val) => return Ok(val),
            Err((msg, retryable)) => {
                if !retryable || attempt >= delays.len() {
                    return Err(msg);
                }
                std::thread::sleep(delays[attempt]);
                attempt += 1;
            }
        }
    }
}

#[derive(Clone)]
pub struct InnerTubeClient {
    http: Client,
    auth: Arc<Mutex<AuthCookies>>,
    page_id: Arc<Mutex<Option<String>>>,
    visitor_id: Arc<Mutex<Option<String>>>,
    hl: Arc<Mutex<String>>,
    gl: Arc<Mutex<String>>,
}

impl InnerTubeClient {
    pub fn new(
        auth: AuthCookies,
        page_id: Option<String>,
        hl: String,
        gl: String,
    ) -> Self {
        let http = Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(45))
            .build()
            .expect("failed to build reqwest client");
        Self {
            http,
            auth: Arc::new(Mutex::new(auth)),
            page_id: Arc::new(Mutex::new(page_id)),
            visitor_id: Arc::new(Mutex::new(None)),
            hl: Arc::new(Mutex::new(hl)),
            gl: Arc::new(Mutex::new(gl)),
        }
    }

    pub fn update_auth(&self, auth: AuthCookies) {
        if let Ok(mut guard) = self.auth.lock() {
            *guard = auth;
        }
    }

    pub fn set_page_id(&self, pid: Option<String>) {
        if let Ok(mut guard) = self.page_id.lock() {
            *guard = pid;
        }
    }

    pub fn page_id_snapshot(&self) -> Option<String> {
        self.page_id.lock().ok().and_then(|g| g.clone())
    }

    pub fn auth_snapshot(&self) -> AuthCookies {
        self.auth.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn is_authenticated(&self) -> bool {
        self.auth
            .lock()
            .map(|g| g.is_authenticated())
            .unwrap_or(false)
    }

    fn post_json(&self, endpoint: &str, mut body: Value) -> Result<Value, String> {
        let hl = self.hl.lock().map(|g| g.clone()).unwrap_or_else(|_| "tr".into());
        let gl = self.gl.lock().map(|g| g.clone()).unwrap_or_else(|_| "TR".into());

        let context = json!({
            "client": {
                "clientName": "WEB_REMIX",
                "clientVersion": CLIENT_VERSION,
                "hl": hl,
                "gl": gl,
            },
            "user": {
                "lockedSafetyMode": false
            }
        });

        if let Some(obj) = body.as_object_mut() {
            obj.insert("context".into(), context);
        }

        let url = format!("{YTM_ORIGIN}/youtubei/v1/{endpoint}?prettyPrint=false");
        let accept_lang = format!("{hl}-{gl},{hl};q=0.9,en;q=0.8");

        let text = retry_transient(&POST_JSON_RETRY_DELAYS, || {
            let mut req = self
                .http
                .post(&url)
                .header("Origin", YTM_ORIGIN)
                .header("Referer", format!("{YTM_ORIGIN}/"))
                .header("X-Origin", YTM_ORIGIN)
                .header("X-Goog-AuthUser", "0")
                .header("X-Youtube-Client-Name", "67")
                .header("X-Youtube-Client-Version", CLIENT_VERSION)
                .header("Accept-Language", &accept_lang);

            if let Ok(auth) = self.auth.lock() {
                if !auth.cookie_header.is_empty() {
                    req = req.header("Cookie", &auth.cookie_header);
                }
                if let Some(sapisidhash) = auth.sapisidhash_header() {
                    req = req.header("Authorization", sapisidhash);
                }
            }

            if let Ok(pid) = self.page_id.lock() {
                if let Some(ref p) = *pid {
                    if !p.is_empty() {
                        req = req.header("X-Goog-PageId", p);
                    }
                }
            }

            if let Ok(vid) = self.visitor_id.lock() {
                if let Some(ref v) = *vid {
                    req = req.header("X-Goog-Visitor-Id", v);
                }
            }

            let resp = req.json(&body).send().map_err(|e| {
                (
                    format!("Network error ({endpoint}): {e}"),
                    is_transient_transport_error(&e),
                )
            })?;

            let status = resp.status();
            let text = resp.text().map_err(|e| {
                (
                    format!("Failed to read response ({endpoint}): {e}"),
                    is_transient_transport_error(&e),
                )
            })?;

            if !status.is_success() {
                let preview: String = text.chars().take(180).collect();
                return Err((format!("HTTP {status} ({endpoint}): {preview}"), false));
            }

            Ok(text)
        })?;

        let val: Value = serde_json::from_str(&text)
            .map_err(|e| format!("JSON parse error ({endpoint}): {e}"))?;

        if let Some(vdata) = val
            .pointer("/responseContext/visitorData")
            .and_then(|v| v.as_str())
        {
            if let Ok(mut vid) = self.visitor_id.lock() {
                if vid.is_none() {
                    *vid = Some(vdata.to_string());
                }
            }
        }

        Ok(val)
    }

    pub fn fetch_accounts(&self) -> Result<Vec<YouTubeAccount>, String> {
        let json = self.post_json("account/accounts_list", json!({}))?;
        Ok(parse_accounts_list(&json))
    }

    /// Probes default + brand channels when no page_id is saved yet and picks the one with
    /// the richest YouTube Music library (liked songs / playlists).
    pub fn detect_best_account(&self) -> (Vec<YouTubeAccount>, Option<String>) {
        let Ok(accounts) = self.fetch_accounts() else {
            return (Vec::new(), self.page_id_snapshot());
        };
        if accounts.len() <= 1 || self.page_id_snapshot().is_some() {
            return (accounts, self.page_id_snapshot());
        }

        // Check if current (default) channel already has a substantial liked list
        let default_count = self
            .fetch_liked_songs()
            .map(|d| d.tracks.len())
            .unwrap_or(0);
        if default_count >= 5 {
            return (accounts, None);
        }

        let mut best_pid: Option<String> = None;
        let mut best_score = default_count;

        for acc in &accounts {
            let Some(ref pid) = acc.page_id else {
                continue;
            };
            self.set_page_id(Some(pid.clone()));
            let liked = self
                .fetch_liked_songs()
                .map(|d| d.tracks.len())
                .unwrap_or(0);
            if liked > best_score {
                best_score = liked;
                best_pid = Some(pid.clone());
            }
        }

        self.set_page_id(best_pid.clone());
        (accounts, best_pid)
    }

    pub fn fetch_home(
        &self,
        blocked_shelves: &[String],
        clean_enabled: bool,
    ) -> Result<Vec<HomeShelf>, String> {
        let json = self.post_json("browse", json!({ "browseId": "FEmusic_home" }))?;
        let mut shelves = parse_home_shelves(&json, blocked_shelves, clean_enabled);

        // Fetch one continuation page automatically so Home is rich even after ytmusic-cleaner filtering
        if let Some(cont) = find_continuation_token(&json) {
            if let Ok(page2) = self.post_json("browse", json!({ "continuation": cont })) {
                let more = parse_home_shelves(&page2, blocked_shelves, clean_enabled);
                let existing: HashSet<String> = shelves.iter().map(|s| s.title.clone()).collect();
                for s in more {
                    if !existing.contains(&s.title) {
                        shelves.push(s);
                    }
                }
            }
        }
        Ok(shelves)
    }

    pub fn fetch_library_playlists(&self) -> Result<Vec<PlaylistSummary>, String> {
        let json = self.post_json("browse", json!({ "browseId": "FEmusic_liked_playlists" }))?;
        Ok(parse_library_playlists(&json))
    }

    pub fn fetch_liked_songs(&self) -> Result<PlaylistDetail, String> {
        self.fetch_playlist("VLLM")
    }

    pub fn fetch_history(&self) -> Result<PlaylistDetail, String> {
        let json = self.post_json("browse", json!({ "browseId": "FEmusic_history" }))?;
        let mut detail = parse_playlist_detail("FEmusic_history", &json);
        if detail.title.is_empty() {
            detail.title = "Son Dinlenenler".into();
        }
        Ok(detail)
    }

    pub fn fetch_playlist(&self, raw_browse_id: &str) -> Result<PlaylistDetail, String> {
        let browse_id = normalize_browse_id(raw_browse_id);
        let json = self.post_json("browse", json!({ "browseId": browse_id }))?;
        Ok(parse_playlist_detail(&browse_id, &json))
    }

    pub fn fetch_playlist_continuation(
        &self,
        continuation: &str,
    ) -> Result<(Vec<Track>, Option<String>), String> {
        let json = self.post_json("browse", json!({ "continuation": continuation }))?;
        let mut tracks = Vec::new();
        let mut seen = HashSet::new();
        collect_responsive_tracks(&json, &mut tracks, &mut seen);
        let next_cont = find_continuation_token(&json);
        Ok((tracks, next_cont))
    }

    /// Fetches all pages of the user's Liked Songs (`VLLM`) up to `max_pages`.
    pub fn fetch_all_liked_tracks(&self, max_pages: usize) -> Result<Vec<Track>, String> {
        let mut first = self.fetch_liked_songs()?;
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for mut t in first.tracks.drain(..) {
            t.is_liked = true;
            t.is_disliked = false;
            if seen.insert(t.video_id.clone()) {
                out.push(t);
            }
        }
        let mut cont = first.continuation;
        let mut pages = 1usize;
        while let Some(tok) = cont {
            if pages >= max_pages {
                break;
            }
            match self.fetch_playlist_continuation(&tok) {
                Ok((more, next_tok)) => {
                    for mut t in more {
                        t.is_liked = true;
                        t.is_disliked = false;
                        if seen.insert(t.video_id.clone()) {
                            out.push(t);
                        }
                    }
                    cont = next_tok;
                    pages += 1;
                }
                Err(_) => break,
            }
        }
        Ok(out)
    }

    /// Scans `FEmusic_history` (plus continuations up to `max_pages`) for previously disliked tracks.
    pub fn fetch_history_disliked_tracks(&self, max_pages: usize) -> Result<Vec<Track>, String> {
        let first = self.fetch_history()?;
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for t in first.tracks {
            if t.is_disliked && seen.insert(t.video_id.clone()) {
                out.push(t);
            }
        }
        let mut cont = first.continuation;
        let mut pages = 1usize;
        while let Some(tok) = cont {
            if pages >= max_pages {
                break;
            }
            match self.fetch_playlist_continuation(&tok) {
                Ok((more, next_tok)) => {
                    for t in more {
                        if t.is_disliked && seen.insert(t.video_id.clone()) {
                            out.push(t);
                        }
                    }
                    cont = next_tok;
                    pages += 1;
                }
                Err(_) => break,
            }
        }
        Ok(out)
    }

    pub fn search(&self, query: &str, filter: SearchFilter) -> Result<SearchResults, String> {
        let mut body = json!({ "query": query });
        if let Some(params) = filter.innertube_params() {
            if let Some(obj) = body.as_object_mut() {
                obj.insert("params".into(), json!(params));
            }
        }
        let json = self.post_json("search", body)?;
        Ok(parse_search_results(query, &json))
    }

    pub fn fetch_radio(
        &self,
        video_id: &str,
        playlist_id: Option<&str>,
    ) -> Result<Vec<Track>, String> {
        let pid = playlist_id
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("RDAMVM{video_id}"));
        let json = self.post_json(
            "next",
            json!({
                "videoId": video_id,
                "playlistId": pid,
                "isAudioOnly": true,
                "enablePersistentPlaylistPanel": true,
            }),
        )?;
        Ok(parse_watch_next_tracks(&json, Some(video_id)))
    }

    pub fn set_like(&self, video_id: &str, liked: bool) -> Result<(), String> {
        let endpoint = if liked { "like/like" } else { "like/removelike" };
        self.post_json(endpoint, json!({ "target": { "videoId": video_id } }))?;
        Ok(())
    }

    pub fn set_dislike(&self, video_id: &str, disliked: bool) -> Result<(), String> {
        let endpoint = if disliked {
            "like/dislike"
        } else {
            "like/removelike"
        };
        self.post_json(endpoint, json!({ "target": { "videoId": video_id } }))?;
        Ok(())
    }

    pub fn fetch_artist(&self, browse_id: &str) -> Result<ArtistDetail, String> {
        let json = self.post_json("browse", json!({ "browseId": browse_id }))?;
        Ok(parse_artist_detail(browse_id, &json))
    }

    pub fn create_playlist(
        &self,
        title: &str,
        description: &str,
        privacy: &str,
    ) -> Result<String, String> {
        let json = self.post_json(
            "playlist/create",
            json!({
                "title": title.trim(),
                "description": description.trim(),
                "privacyStatus": privacy,
            }),
        )?;
        json.get("playlistId")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| "Playlist created but no playlistId returned".into())
    }

    pub fn add_to_playlist(&self, raw_playlist_id: &str, video_id: &str) -> Result<(), String> {
        let pid = raw_playlist_id
            .trim()
            .strip_prefix("VL")
            .unwrap_or(raw_playlist_id.trim());
        self.post_json(
            "browse/edit_playlist",
            json!({
                "playlistId": pid,
                "actions": [{
                    "action": "ACTION_ADD_VIDEO",
                    "addedVideoId": video_id,
                    "dedupeOption": "DEDUPE_OPTION_CHECK",
                }],
            }),
        )?;
        Ok(())
    }

    pub fn add_tracks_to_playlist(
        &self,
        raw_playlist_id: &str,
        video_ids: &[String],
    ) -> Result<usize, String> {
        let pid = raw_playlist_id
            .trim()
            .strip_prefix("VL")
            .unwrap_or(raw_playlist_id.trim());
        let mut added = 0usize;
        for chunk in video_ids.chunks(50) {
            let actions: Vec<Value> = chunk
                .iter()
                .map(|vid| {
                    json!({
                        "action": "ACTION_ADD_VIDEO",
                        "addedVideoId": vid,
                        "dedupeOption": "DEDUPE_OPTION_CHECK",
                    })
                })
                .collect();
            if actions.is_empty() {
                continue;
            }
            self.post_json(
                "browse/edit_playlist",
                json!({
                    "playlistId": pid,
                    "actions": actions,
                }),
            )?;
            added += chunk.len();
        }
        Ok(added)
    }

    pub fn remove_from_playlist(
        &self,
        raw_playlist_id: &str,
        video_id: &str,
        set_video_id: &str,
    ) -> Result<(), String> {
        let pid = raw_playlist_id
            .trim()
            .strip_prefix("VL")
            .unwrap_or(raw_playlist_id.trim());
        self.post_json(
            "browse/edit_playlist",
            json!({
                "playlistId": pid,
                "actions": [{
                    "action": "ACTION_REMOVE_VIDEO",
                    "removedVideoId": video_id,
                    "setVideoId": set_video_id,
                }],
            }),
        )?;
        Ok(())
    }

    pub fn fetch_lyrics(&self, video_id: &str) -> Result<Option<String>, String> {
        let next_json = self.post_json(
            "next",
            json!({
                "videoId": video_id,
                "isAudioOnly": true,
            }),
        )?;
        let Some(lyrics_browse_id) = find_lyrics_browse_id(&next_json) else {
            return Ok(None);
        };
        let browse_json = self.post_json("browse", json!({ "browseId": lyrics_browse_id }))?;
        Ok(find_lyrics_text(&browse_json))
    }
}

fn parse_accounts_list(root: &Value) -> Vec<YouTubeAccount> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    fn walk(v: &Value, out: &mut Vec<YouTubeAccount>, seen: &mut HashSet<String>) {
        match v {
            Value::Object(map) => {
                if let Some(ai) = map.get("accountItem") {
                    let name = ai.get("accountName").map(join_runs).unwrap_or_default();
                    let handle = ai.get("channelHandle").map(join_runs).unwrap_or_default();
                    let is_selected = ai
                        .get("isSelected")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(false);
                    let mut page_id: Option<String> = None;
                    if let Some(tokens) = ai
                        .pointer("/serviceEndpoint/selectActiveIdentityEndpoint/supportedTokens")
                        .and_then(|x| x.as_array())
                    {
                        for t in tokens {
                            if let Some(pid) =
                                t.pointer("/pageIdToken/pageId").and_then(|x| x.as_str())
                            {
                                page_id = Some(pid.to_string());
                            }
                        }
                    }
                    let key = format!("{}:{:?}", name, page_id);
                    if !name.is_empty() && seen.insert(key) {
                        out.push(YouTubeAccount {
                            name,
                            handle,
                            page_id,
                            is_selected,
                        });
                    }
                    return;
                }
                for child in map.values() {
                    walk(child, out, seen);
                }
            }
            Value::Array(arr) => {
                for item in arr {
                    walk(item, out, seen);
                }
            }
            _ => {}
        }
    }

    walk(root, &mut out, &mut seen);
    out
}

pub fn normalize_browse_id(id: &str) -> String {
    let trimmed = id.trim();
    if trimmed.starts_with("VL")
        || trimmed.starts_with("MPREb")
        || trimmed.starts_with("FEmusic")
        || trimmed.starts_with("UC")
    {
        trimmed.to_string()
    } else if trimmed == "LM"
        || trimmed.starts_with("PL")
        || trimmed.starts_with("OLAK")
        || trimmed.starts_with("RDCLAK")
    {
        format!("VL{trimmed}")
    } else {
        trimmed.to_string()
    }
}

// --- JSON Extraction Helpers ---

fn join_runs(val: &Value) -> String {
    if let Some(s) = val.get("simpleText").and_then(|v| v.as_str()) {
        return s.trim().to_string();
    }
    let Some(runs) = val.get("runs").and_then(|v| v.as_array()) else {
        return String::new();
    };
    let mut out = String::new();
    for r in runs {
        if let Some(t) = r.get("text").and_then(|v| v.as_str()) {
            out.push_str(t);
        }
    }
    out.trim().to_string()
}

fn best_thumbnail(val: &Value) -> Option<String> {
    let arr = val
        .pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")
        .or_else(|| val.pointer("/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails"))
        .or_else(|| val.pointer("/thumbnail/thumbnails"))
        .and_then(|v| v.as_array())?;

    // Prefer medium/high square thumbnail (~226-544px) for crisp album art without huge 1200px transfers
    let mut best: Option<(&str, u64)> = None;
    for t in arr {
        let Some(url) = t.get("url").and_then(|v| v.as_str()) else {
            continue;
        };
        let w = t.get("width").and_then(|v| v.as_u64()).unwrap_or(0);
        match best {
            None => best = Some((url, w)),
            Some((_, bw)) => {
                if (w >= bw && w <= 600) || (bw < 200 && w > bw) {
                    best = Some((url, w));
                }
            }
        }
    }
    best.map(|(u, _)| {
        if u.starts_with("//") {
            format!("https:{u}")
        } else {
            u.to_string()
        }
    })
}

fn find_first_string_key<'a>(val: &'a Value, key: &str) -> Option<&'a str> {
    match val {
        Value::Object(map) => {
            if let Some(v) = map.get(key).and_then(|x| x.as_str()) {
                if !v.is_empty() {
                    return Some(v);
                }
            }
            for child in map.values() {
                if let Some(found) = find_first_string_key(child, key) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for item in arr {
                if let Some(found) = find_first_string_key(item, key) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LikeRating {
    Like,
    Dislike,
    Indifferent,
}

fn extract_like_rating(item: &Value) -> LikeRating {
    // Check menu toggle/like renderer or playlistItemData
    fn walk(v: &Value) -> Option<LikeRating> {
        match v {
            Value::Object(map) => {
                if let Some(status) = map.get("likeStatus").and_then(|x| x.as_str()) {
                    return Some(match status {
                        "LIKE" => LikeRating::Like,
                        "DISLIKE" => LikeRating::Dislike,
                        _ => LikeRating::Indifferent,
                    });
                }
                for child in map.values() {
                    if let Some(res) = walk(child) {
                        return Some(res);
                    }
                }
                None
            }
            Value::Array(arr) => {
                for child in arr {
                    if let Some(res) = walk(child) {
                        return Some(res);
                    }
                }
                None
            }
            _ => None,
        }
    }
    walk(item).unwrap_or(LikeRating::Indifferent)
}

fn is_play_count_text(s: &str) -> bool {
    let low = s.to_lowercase();
    low.contains("dinlenme")
        || low.contains("görüntüleme")
        || low.contains("oynatma")
        || low.contains("izlenme")
        || low.ends_with(" plays")
        || low.ends_with(" views")
        || low.contains(" views")
        || low.contains(" plays")
}

fn parse_responsive_track(item: &Value) -> Option<Track> {
    let video_id = item
        .pointer("/playlistItemData/videoId")
        .and_then(|v| v.as_str())
        .or_else(|| {
            item.pointer("/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId")
                .and_then(|v| v.as_str())
        })
        .or_else(|| find_first_string_key(item, "videoId"))?;

    let cols = item.get("flexColumns").and_then(|v| v.as_array())?;
    let title = cols
        .first()
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
        .map(join_runs)
        .unwrap_or_default();
    if title.is_empty() {
        return None;
    }

    let mut artist = String::new();
    let mut album = String::new();
    let mut duration_text = String::new();

    if let Some(col1) = cols
        .get(1)
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs"))
        .and_then(|v| v.as_array())
    {
        // Group runs by bullet separator (`•` / `·`) so multi-artist strings
        // like ["Fat Papi", " ve ", "X"] stay intact instead of splitting "ve" into album.
        let mut segments: Vec<String> = Vec::new();
        let mut cur = String::new();
        for run in col1 {
            let Some(txt) = run.get("text").and_then(|t| t.as_str()) else {
                continue;
            };
            let trimmed = txt.trim();
            if trimmed == "•" || trimmed == "·" {
                let s = cur.trim().to_string();
                if !s.is_empty() {
                    segments.push(s);
                }
                cur.clear();
            } else {
                cur.push_str(txt);
            }
        }
        let tail = cur.trim().to_string();
        if !tail.is_empty() {
            segments.push(tail);
        }

        // Filter out leading type labels like "Şarkı", "Song", "Video"
        let cleaned: Vec<&String> = segments
            .iter()
            .filter(|p| {
                !matches!(
                    p.to_lowercase().as_str(),
                    "şarkı" | "song" | "video" | "single" | "ep"
                )
            })
            .collect();

        for seg in &cleaned {
            if parse_duration_text(seg).is_some() {
                duration_text = (*seg).clone();
            } else if artist.is_empty() {
                artist = (*seg).clone();
            } else if album.is_empty() && !is_play_count_text(seg) {
                album = (*seg).clone();
            }
        }
    }

    // Some playlists put album in flexColumns[2] (or play count on artist pages — skip play counts!)
    if album.is_empty() {
        for col_idx in 2..cols.len() {
            if let Some(col) = cols
                .get(col_idx)
                .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
            {
                let text = join_runs(col).trim().to_string();
                if !text.is_empty()
                    && parse_duration_text(&text).is_none()
                    && !is_play_count_text(&text)
                {
                    album = text;
                    break;
                }
            }
        }
    }

    // Fixed columns usually hold duration
    if duration_text.is_empty() {
        if let Some(fixed) = item.get("fixedColumns").and_then(|v| v.as_array()) {
            for fc in fixed {
                if let Some(t) = fc.pointer("/musicResponsiveListItemFixedColumnRenderer/text") {
                    let s = join_runs(t);
                    if parse_duration_text(&s).is_some() {
                        duration_text = s;
                        break;
                    }
                }
            }
        }
    }

    let duration_secs = parse_duration_text(&duration_text);
    let set_video_id = item
        .pointer("/playlistItemData/playlistSetVideoId")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let (artist_browse_id, album_browse_id) = extract_artist_album_browse_ids(item);

    let rating = extract_like_rating(item);
    Some(Track {
        video_id: video_id.to_string(),
        title,
        artist,
        album,
        duration_text,
        duration_secs,
        thumbnail_url: best_thumbnail(item),
        is_liked: rating == LikeRating::Like,
        is_disliked: rating == LikeRating::Dislike,
        set_video_id,
        artist_browse_id,
        album_browse_id,
    })
}

fn parse_responsive_playlist(item: &Value) -> Option<PlaylistSummary> {
    let browse_id = item
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(|v| v.as_str())?;
    let is_album = browse_id.starts_with("MPREb");
    let is_playlist = browse_id.starts_with("VL")
        || browse_id.starts_with("PL")
        || browse_id.starts_with("OLAK")
        || browse_id.starts_with("RDCLAK");
    if !is_album && !is_playlist {
        return None;
    }

    let cols = item.get("flexColumns").and_then(|v| v.as_array())?;
    let title = cols
        .first()
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
        .map(join_runs)
        .unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    let subtitle = cols
        .get(1)
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
        .map(join_runs)
        .unwrap_or_default();

    Some(PlaylistSummary {
        browse_id: browse_id.to_string(),
        playlist_id: browse_id.strip_prefix("VL").map(|s| s.to_string()),
        title,
        subtitle,
        thumbnail_url: best_thumbnail(item),
        is_album,
    })
}

fn parse_two_row_item(item: &Value) -> Option<ShelfItem> {
    let title = item.get("title").map(join_runs).unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    let subtitle = item.get("subtitle").map(join_runs).unwrap_or_default();
    let thumb = best_thumbnail(item);

    // Check if it's a directly playable song/video
    if let Some(video_id) = item
        .pointer("/navigationEndpoint/watchEndpoint/videoId")
        .and_then(|v| v.as_str())
    {
        let artist = subtitle
            .split('•')
            .map(|s| s.trim())
            .find(|s| {
                !s.is_empty()
                    && !matches!(s.to_lowercase().as_str(), "şarkı" | "song" | "video")
            })
            .unwrap_or("")
            .to_string();
        let (artist_browse_id, album_browse_id) = extract_artist_album_browse_ids(item);
        return Some(ShelfItem::Track(Track {
            video_id: video_id.to_string(),
            title,
            artist,
            album: String::new(),
            duration_text: String::new(),
            duration_secs: None,
            thumbnail_url: thumb,
            is_liked: false,
            is_disliked: false,
            set_video_id: None,
            artist_browse_id,
            album_browse_id,
        }));
    }

    // Otherwise check if it's a playlist or album
    if let Some(browse_id) = item
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(|v| v.as_str())
    {
        if browse_id == "FEmusic_liked_videos" || browse_id == "VLLM" || browse_id == "LM" {
            return Some(ShelfItem::Playlist(PlaylistSummary {
                browse_id: "VLLM".into(),
                playlist_id: Some("LM".into()),
                title,
                subtitle,
                thumbnail_url: thumb,
                is_album: false,
            }));
        }
        let is_album = browse_id.starts_with("MPREb");
        let is_playlist = browse_id.starts_with("VL")
            || browse_id.starts_with("PL")
            || browse_id.starts_with("OLAK")
            || browse_id.starts_with("RDCLAK");
        if is_album || is_playlist {
            return Some(ShelfItem::Playlist(PlaylistSummary {
                browse_id: browse_id.to_string(),
                playlist_id: browse_id.strip_prefix("VL").map(|s| s.to_string()),
                title,
                subtitle,
                thumbnail_url: thumb,
                is_album,
            }));
        }
    }

    // Fallback: playable mix via watchPlaylistEndpoint
    if let Some(playlist_id) = item
        .pointer("/navigationEndpoint/watchPlaylistEndpoint/playlistId")
        .and_then(|v| v.as_str())
    {
        return Some(ShelfItem::Playlist(PlaylistSummary {
            browse_id: normalize_browse_id(playlist_id),
            playlist_id: Some(playlist_id.to_string()),
            title,
            subtitle,
            thumbnail_url: thumb,
            is_album: false,
        }));
    }

    None
}

fn parse_home_shelves(
    root: &Value,
    blocked_shelves: &[String],
    clean_enabled: bool,
) -> Vec<HomeShelf> {
    let mut shelves = Vec::new();
    fn walk(
        v: &Value,
        out: &mut Vec<HomeShelf>,
        blocked: &[String],
        clean: bool,
    ) {
        match v {
            Value::Object(map) => {
                if let Some(carousel) = map.get("musicCarouselShelfRenderer") {
                    let title = carousel
                        .pointer("/header/musicCarouselShelfBasicHeaderRenderer/title")
                        .map(join_runs)
                        .unwrap_or_default();
                    if !(clean && is_shelf_blocked(&title, blocked)) {
                        let mut items = Vec::new();
                        if let Some(contents) = carousel.get("contents").and_then(|c| c.as_array())
                        {
                            for c in contents {
                                if let Some(two) = c.get("musicTwoRowItemRenderer") {
                                    if let Some(item) = parse_two_row_item(two) {
                                        items.push(item);
                                    }
                                } else if let Some(resp) = c.get("musicResponsiveListItemRenderer")
                                {
                                    if let Some(t) = parse_responsive_track(resp) {
                                        items.push(ShelfItem::Track(t));
                                    } else if let Some(p) = parse_responsive_playlist(resp) {
                                        items.push(ShelfItem::Playlist(p));
                                    }
                                }
                            }
                        }
                        if !items.is_empty() {
                            let all_tracks = items.iter().all(|it| matches!(it, ShelfItem::Track(_)));
                            out.push(HomeShelf {
                                title: if title.is_empty() {
                                    if all_tracks {
                                        "Quick Picks".into()
                                    } else {
                                        "Recommended".into()
                                    }
                                } else {
                                    title
                                },
                                items,
                            });
                        }
                    }
                    return;
                }

                if let Some(shelf) = map.get("musicShelfRenderer") {
                    let title = shelf.get("title").map(join_runs).unwrap_or_default();
                    if !(clean && is_shelf_blocked(&title, blocked)) {
                        let mut items = Vec::new();
                        if let Some(contents) = shelf.get("contents").and_then(|c| c.as_array()) {
                            for c in contents {
                                if let Some(resp) = c.get("musicResponsiveListItemRenderer") {
                                    if let Some(t) = parse_responsive_track(resp) {
                                        items.push(ShelfItem::Track(t));
                                    }
                                }
                            }
                        }
                        if !items.is_empty() {
                            out.push(HomeShelf {
                                title: if title.is_empty() {
                                    "Quick Picks".into()
                                } else {
                                    title
                                },
                                items,
                            });
                        }
                    }
                    return;
                }

                for child in map.values() {
                    walk(child, out, blocked, clean);
                }
            }
            Value::Array(arr) => {
                for item in arr {
                    walk(item, out, blocked, clean);
                }
            }
            _ => {}
        }
    }

    walk(root, &mut shelves, blocked_shelves, clean_enabled);
    shelves
}

fn is_hidden_system_playlist(p: &PlaylistSummary) -> bool {
    let bid = p.browse_id.trim();
    if matches!(bid, "VLLM" | "LM" | "VLSE" | "SE") {
        return true;
    }
    let pid = p.playlist_id.as_deref().unwrap_or("").trim();
    if matches!(pid, "LM" | "SE") {
        return true;
    }
    let title = p.title.trim().to_lowercase();
    matches!(
        title.as_str(),
        "beğendiğim müzikler"
            | "beğenilen müzikler"
            | "liked music"
            | "yeni bölümler"
            | "new episodes"
            | "episodes for later"
            | "sonra izlenecek bölümler"
    )
}

fn parse_library_playlists(root: &Value) -> Vec<PlaylistSummary> {
    let mut playlists = Vec::new();
    let mut seen = HashSet::new();

    fn walk(v: &Value, out: &mut Vec<PlaylistSummary>, seen: &mut HashSet<String>) {
        match v {
            Value::Object(map) => {
                if let Some(two) = map.get("musicTwoRowItemRenderer") {
                    if let Some(ShelfItem::Playlist(p)) = parse_two_row_item(two) {
                        if !is_hidden_system_playlist(&p) && seen.insert(p.browse_id.clone()) {
                            out.push(p);
                        }
                    }
                }
                if let Some(resp) = map.get("musicResponsiveListItemRenderer") {
                    if let Some(p) = parse_responsive_playlist(resp) {
                        if !is_hidden_system_playlist(&p) && seen.insert(p.browse_id.clone()) {
                            out.push(p);
                        }
                    }
                }
                for child in map.values() {
                    walk(child, out, seen);
                }
            }
            Value::Array(arr) => {
                for item in arr {
                    walk(item, out, seen);
                }
            }
            _ => {}
        }
    }

    walk(root, &mut playlists, &mut seen);
    playlists
}

fn collect_responsive_tracks(v: &Value, out: &mut Vec<Track>, seen: &mut HashSet<String>) {
    match v {
        Value::Object(map) => {
            if let Some(resp) = map.get("musicResponsiveListItemRenderer") {
                if let Some(t) = parse_responsive_track(resp) {
                    let dedup_key = t
                        .set_video_id
                        .clone()
                        .unwrap_or_else(|| format!("{}:{}", t.video_id, out.len()));
                    if seen.insert(dedup_key) {
                        out.push(t);
                    }
                }
                return;
            }
            for child in map.values() {
                collect_responsive_tracks(child, out, seen);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_responsive_tracks(item, out, seen);
            }
        }
        _ => {}
    }
}

fn find_continuation_token(v: &Value) -> Option<String> {
    match v {
        Value::Object(map) => {
            if let Some(tok) = v
                .pointer("/nextContinuationData/continuation")
                .and_then(|x| x.as_str())
            {
                return Some(tok.to_string());
            }
            if let Some(tok) = v
                .pointer("/continuationEndpoint/continuationCommand/token")
                .and_then(|x| x.as_str())
            {
                return Some(tok.to_string());
            }
            for child in map.values() {
                if let Some(found) = find_continuation_token(child) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for item in arr {
                if let Some(found) = find_continuation_token(item) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn find_playlist_header(v: &Value) -> (String, String, Option<String>) {
    fn walk(v: &Value) -> Option<(String, String, Option<String>)> {
        match v {
            Value::Object(map) => {
                for key in [
                    "musicResponsiveHeaderRenderer",
                    "musicDetailHeaderRenderer",
                ] {
                    if let Some(h) = map.get(key) {
                        let title = h.get("title").map(join_runs).unwrap_or_default();
                        let subtitle = h
                            .get("subtitle")
                            .map(join_runs)
                            .unwrap_or_default();
                        let thumb = best_thumbnail(h);
                        if !title.is_empty() {
                            return Some((title, subtitle, thumb));
                        }
                    }
                }
                for child in map.values() {
                    if let Some(res) = walk(child) {
                        return Some(res);
                    }
                }
                None
            }
            Value::Array(arr) => {
                for item in arr {
                    if let Some(res) = walk(item) {
                        return Some(res);
                    }
                }
                None
            }
            _ => None,
        }
    }
    walk(v).unwrap_or_else(|| (String::new(), String::new(), None))
}

fn parse_playlist_detail(browse_id: &str, root: &Value) -> PlaylistDetail {
    let (mut title, subtitle, mut thumbnail_url) = find_playlist_header(root);
    let mut tracks = Vec::new();
    let mut seen = HashSet::new();
    collect_responsive_tracks(root, &mut tracks, &mut seen);

    // For Liked Songs, mark tracks as liked!
    if browse_id == "VLLM" || browse_id == "LM" {
        if title.is_empty() {
            title = "Liked Songs".into();
        }
        for t in &mut tracks {
            t.is_liked = true;
        }
    }

    if thumbnail_url.is_none() {
        thumbnail_url = tracks.first().and_then(|t| t.thumbnail_url.clone());
    }

    // For album pages, tracks often omit thumbnail/album; inherit from album header
    if browse_id.starts_with("MPREb") {
        for t in &mut tracks {
            if t.thumbnail_url.is_none() {
                t.thumbnail_url = thumbnail_url.clone();
            }
            if t.album.is_empty() {
                t.album = title.clone();
            }
        }
    }

    let continuation = find_continuation_token(root);
    PlaylistDetail {
        browse_id: browse_id.to_string(),
        title,
        subtitle,
        thumbnail_url,
        tracks,
        continuation,
    }
}

fn parse_search_results(query: &str, root: &Value) -> SearchResults {
    let mut tracks = Vec::new();
    let mut playlists = Vec::new();
    let mut seen_tracks = HashSet::new();
    let mut seen_pl = HashSet::new();

    fn walk(
        v: &Value,
        tracks: &mut Vec<Track>,
        playlists: &mut Vec<PlaylistSummary>,
        seen_t: &mut HashSet<String>,
        seen_p: &mut HashSet<String>,
    ) {
        match v {
            Value::Object(map) => {
                // Top result card (`musicCardShelfRenderer`)
                if let Some(card) = map.get("musicCardShelfRenderer") {
                    let title = card.get("title").map(join_runs).unwrap_or_default();
                    let subtitle = card.get("subtitle").map(join_runs).unwrap_or_default();
                    if let Some(vid) = card
                        .pointer("/title/runs/0/navigationEndpoint/watchEndpoint/videoId")
                        .and_then(|x| x.as_str())
                        .or_else(|| {
                            card.pointer("/onTap/watchEndpoint/videoId")
                                .and_then(|x| x.as_str())
                        })
                    {
                        if !title.is_empty() && seen_t.insert(vid.to_string()) {
                            let artist = subtitle
                                .split('•')
                                .map(|s| s.trim())
                                .find(|s| {
                                    !s.is_empty()
                                        && !matches!(
                                            s.to_lowercase().as_str(),
                                            "şarkı" | "song" | "video"
                                        )
                                })
                                .unwrap_or("")
                                .to_string();
                            let (artist_browse_id, album_browse_id) =
                                extract_artist_album_browse_ids(card);
                            tracks.push(Track {
                                video_id: vid.to_string(),
                                title,
                                artist,
                                album: String::new(),
                                duration_text: String::new(),
                                duration_secs: None,
                                thumbnail_url: best_thumbnail(card),
                                is_liked: false,
                                is_disliked: false,
                                set_video_id: None,
                                artist_browse_id,
                                album_browse_id,
                            });
                        }
                    } else if let Some(bid) = card
                        .pointer("/title/runs/0/navigationEndpoint/browseEndpoint/browseId")
                        .and_then(|x| x.as_str())
                    {
                        if (bid.starts_with("MPREb") || bid.starts_with("VL"))
                            && !title.is_empty()
                            && seen_p.insert(bid.to_string())
                        {
                            playlists.push(PlaylistSummary {
                                browse_id: bid.to_string(),
                                playlist_id: bid.strip_prefix("VL").map(|s| s.to_string()),
                                title,
                                subtitle,
                                thumbnail_url: best_thumbnail(card),
                                is_album: bid.starts_with("MPREb"),
                            });
                        }
                    }
                }

                if let Some(resp) = map.get("musicResponsiveListItemRenderer") {
                    if let Some(t) = parse_responsive_track(resp) {
                        if seen_t.insert(t.video_id.clone()) {
                            tracks.push(t);
                        }
                    } else if let Some(p) = parse_responsive_playlist(resp) {
                        if seen_p.insert(p.browse_id.clone()) {
                            playlists.push(p);
                        }
                    }
                    return;
                }

                for child in map.values() {
                    walk(child, tracks, playlists, seen_t, seen_p);
                }
            }
            Value::Array(arr) => {
                for item in arr {
                    walk(item, tracks, playlists, seen_t, seen_p);
                }
            }
            _ => {}
        }
    }

    walk(root, &mut tracks, &mut playlists, &mut seen_tracks, &mut seen_pl);
    SearchResults {
        query: query.to_string(),
        tracks,
        playlists,
    }
}

fn parse_watch_next_tracks(root: &Value, exclude_video_id: Option<&str>) -> Vec<Track> {
    let mut tracks = Vec::new();
    let mut seen = HashSet::new();
    if let Some(ex) = exclude_video_id {
        seen.insert(ex.to_string());
    }

    fn walk(v: &Value, out: &mut Vec<Track>, seen: &mut HashSet<String>) {
        match v {
            Value::Object(map) => {
                if let Some(p) = map.get("playlistPanelVideoRenderer") {
                    if let Some(vid) = p.get("videoId").and_then(|x| x.as_str()) {
                        if seen.insert(vid.to_string()) {
                            let title = p.get("title").map(join_runs).unwrap_or_default();
                            let byline = p
                                .get("longBylineText")
                                .or_else(|| p.get("shortBylineText"))
                                .map(join_runs)
                                .unwrap_or_default();
                            let mut parts = byline.split('•').map(|s| s.trim());
                            let artist = parts.next().unwrap_or("").to_string();
                            let album = parts.next().unwrap_or("").to_string();
                            let duration_text = p
                                .get("lengthText")
                                .map(join_runs)
                                .unwrap_or_default();
                            let duration_secs = parse_duration_text(&duration_text);
                            let (artist_browse_id, album_browse_id) =
                                extract_artist_album_browse_ids(p);
                            if !title.is_empty() {
                                out.push(Track {
                                    video_id: vid.to_string(),
                                    title,
                                    artist,
                                    album,
                                    duration_text,
                                    duration_secs,
                                    thumbnail_url: best_thumbnail(p),
                                    is_liked: false,
                                    is_disliked: false,
                                    set_video_id: None,
                                    artist_browse_id,
                                    album_browse_id,
                                });
                            }
                        }
                    }
                    return;
                }
                for child in map.values() {
                    walk(child, out, seen);
                }
            }
            Value::Array(arr) => {
                for item in arr {
                    walk(item, out, seen);
                }
            }
            _ => {}
        }
    }

    walk(root, &mut tracks, &mut seen);
    tracks
}

fn find_lyrics_browse_id(v: &Value) -> Option<String> {
    match v {
        Value::Object(map) => {
            if let Some(bid) = map.get("browseId").and_then(|x| x.as_str()) {
                if bid.starts_with("MPLYt_") {
                    return Some(bid.to_string());
                }
            }
            for child in map.values() {
                if let Some(found) = find_lyrics_browse_id(child) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for item in arr {
                if let Some(found) = find_lyrics_browse_id(item) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn find_lyrics_text(v: &Value) -> Option<String> {
    match v {
        Value::Object(map) => {
            if let Some(shelf) = map.get("musicDescriptionShelfRenderer") {
                if let Some(desc) = shelf.get("description") {
                    let txt = join_runs(desc);
                    if !txt.is_empty() {
                        return Some(txt);
                    }
                }
            }
            for child in map.values() {
                if let Some(found) = find_lyrics_text(child) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for item in arr {
                if let Some(found) = find_lyrics_text(item) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn extract_artist_album_browse_ids(v: &Value) -> (Option<String>, Option<String>) {
    let mut artist_id: Option<String> = None;
    let mut album_id: Option<String> = None;

    fn walk(val: &Value, artist: &mut Option<String>, album: &mut Option<String>) {
        if artist.is_some() && album.is_some() {
            return;
        }
        match val {
            Value::Object(map) => {
                if let Some(bid) = val
                    .pointer("/browseEndpoint/browseId")
                    .and_then(|x| x.as_str())
                {
                    if artist.is_none() && bid.starts_with("UC") {
                        *artist = Some(bid.to_string());
                    } else if album.is_none() && bid.starts_with("MPREb") {
                        *album = Some(bid.to_string());
                    }
                }
                for child in map.values() {
                    walk(child, artist, album);
                }
            }
            Value::Array(arr) => {
                for item in arr {
                    walk(item, artist, album);
                }
            }
            _ => {}
        }
    }

    walk(v, &mut artist_id, &mut album_id);
    (artist_id, album_id)
}

fn parse_artist_detail(browse_id: &str, root: &Value) -> ArtistDetail {
    let mut name = String::new();
    let mut description = String::new();
    let mut subscribers = String::new();
    let mut thumbnail_url = None;

    fn find_header(
        v: &Value,
        name: &mut String,
        desc: &mut String,
        subs: &mut String,
        thumb: &mut Option<String>,
    ) {
        if !name.is_empty() {
            return;
        }
        match v {
            Value::Object(map) => {
                for key in [
                    "musicImmersiveHeaderRenderer",
                    "musicVisualHeaderRenderer",
                    "musicHeaderRenderer",
                ] {
                    if let Some(h) = map.get(key) {
                        let t = h.get("title").map(join_runs).unwrap_or_default();
                        if !t.is_empty() {
                            *name = t;
                            *desc = h.get("description").map(join_runs).unwrap_or_default();
                            *subs = h
                                .pointer("/subscriptionButton/subscribeButtonRenderer/subscriberCountText")
                                .or_else(|| {
                                    h.pointer("/subscriptionButton/subscribeButtonRenderer/shortSubscriberCountText")
                                })
                                .map(join_runs)
                                .unwrap_or_default();
                            *thumb = best_thumbnail(h);
                            return;
                        }
                    }
                }
                for child in map.values() {
                    find_header(child, name, desc, subs, thumb);
                }
            }
            Value::Array(arr) => {
                for item in arr {
                    find_header(item, name, desc, subs, thumb);
                }
            }
            _ => {}
        }
    }

    find_header(
        root,
        &mut name,
        &mut description,
        &mut subscribers,
        &mut thumbnail_url,
    );

    let mut top_songs = Vec::new();
    let mut seen_tracks = HashSet::new();
    collect_responsive_tracks(root, &mut top_songs, &mut seen_tracks);

    let mut albums = Vec::new();
    let mut singles = Vec::new();
    let mut related_artists = Vec::new();
    let mut seen_pl = HashSet::new();
    let mut seen_art = HashSet::new();

    fn walk_carousels(
        v: &Value,
        albums: &mut Vec<PlaylistSummary>,
        singles: &mut Vec<PlaylistSummary>,
        related: &mut Vec<ArtistSummary>,
        seen_pl: &mut HashSet<String>,
        seen_art: &mut HashSet<String>,
    ) {
        match v {
            Value::Object(map) => {
                if let Some(carousel) = map.get("musicCarouselShelfRenderer") {
                    let shelf_title = carousel
                        .pointer("/header/musicCarouselShelfBasicHeaderRenderer/title")
                        .map(join_runs)
                        .unwrap_or_default()
                        .to_lowercase();
                    if let Some(contents) = carousel.get("contents").and_then(|c| c.as_array()) {
                        for c in contents {
                            if let Some(two) = c.get("musicTwoRowItemRenderer") {
                                if let Some(bid) = two
                                    .pointer("/navigationEndpoint/browseEndpoint/browseId")
                                    .and_then(|x| x.as_str())
                                {
                                    if bid.starts_with("UC") {
                                        let aname = two.get("title").map(join_runs).unwrap_or_default();
                                        let sub = two.get("subtitle").map(join_runs).unwrap_or_default();
                                        if !aname.is_empty() && seen_art.insert(bid.to_string()) {
                                            related.push(ArtistSummary {
                                                browse_id: bid.to_string(),
                                                name: aname,
                                                subtitle: sub,
                                                thumbnail_url: best_thumbnail(two),
                                            });
                                        }
                                        continue;
                                    }
                                }
                                if let Some(ShelfItem::Playlist(p)) = parse_two_row_item(two) {
                                    if seen_pl.insert(p.browse_id.clone()) {
                                        if shelf_title.contains("single") || shelf_title.contains("tekli") {
                                            singles.push(p);
                                        } else {
                                            albums.push(p);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    return;
                }
                for child in map.values() {
                    walk_carousels(child, albums, singles, related, seen_pl, seen_art);
                }
            }
            Value::Array(arr) => {
                for item in arr {
                    walk_carousels(item, albums, singles, related, seen_pl, seen_art);
                }
            }
            _ => {}
        }
    }

    walk_carousels(
        root,
        &mut albums,
        &mut singles,
        &mut related_artists,
        &mut seen_pl,
        &mut seen_art,
    );

    if thumbnail_url.is_none() {
        thumbnail_url = top_songs.first().and_then(|t| t.thumbnail_url.clone());
    }

    ArtistDetail {
        browse_id: browse_id.to_string(),
        name: if name.is_empty() {
            "Artist".into()
        } else {
            name
        },
        description,
        subscribers,
        thumbnail_url,
        top_songs,
        albums,
        singles,
        related_artists,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_responsive_track_fixture() {
        let fixture = json!({
            "playlistItemData": { "videoId": "dQw4w9WgXcQ" },
            "flexColumns": [
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Never Gonna Give You Up" }] } } },
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Şarkı" }, { "text": " • " }, { "text": "Rick Astley" }, { "text": " • " }, { "text": "Whenever You Need Somebody" }, { "text": " • " }, { "text": "3:33" }] } } }
            ],
            "thumbnail": { "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [{ "url": "https://lh3.googleusercontent.com/test", "width": 226 }] } } }
        });
        let track = parse_responsive_track(&fixture).expect("should parse track");
        assert_eq!(track.video_id, "dQw4w9WgXcQ");
        assert_eq!(track.title, "Never Gonna Give You Up");
        assert_eq!(track.artist, "Rick Astley");
        assert_eq!(track.album, "Whenever You Need Somebody");
        assert_eq!(track.duration_secs, Some(213));
    }

    #[test]
    fn test_normalize_browse_id() {
        assert_eq!(normalize_browse_id("LM"), "VLLM");
        assert_eq!(normalize_browse_id("VLLM"), "VLLM");
        assert_eq!(normalize_browse_id("PL12345"), "VLPL12345");
        assert_eq!(normalize_browse_id("MPREb_abc"), "MPREb_abc");
    }

    #[test]
    fn test_hidden_system_playlists_filtered() {
        let mk = |bid: &str, title: &str| PlaylistSummary {
            browse_id: bid.into(),
            playlist_id: bid.strip_prefix("VL").map(|s| s.into()),
            title: title.into(),
            subtitle: String::new(),
            thumbnail_url: None,
            is_album: false,
        };
        assert!(is_hidden_system_playlist(&mk("VLLM", "Beğendiğim müzikler")));
        assert!(is_hidden_system_playlist(&mk("VLSE", "Yeni Bölümler")));
        assert!(is_hidden_system_playlist(&mk("VLPL_x", "Yeni Bölümler")));
        assert!(!is_hidden_system_playlist(&mk("VLPL123", "1998-2025 Best Songs")));
        assert!(!is_hidden_system_playlist(&mk("VLPL456", "2026 Recap")));
    }

    #[test]
    fn test_parse_responsive_track_multi_artist_turkish_and_play_count() {
        let fixture = json!({
            "playlistItemData": { "videoId": "szNE0mZ2sRw" },
            "flexColumns": [
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "NKBİ X YAPAMAM (Remix)" }] } } },
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [
                    { "text": "Güneş" }, { "text": " ve " }, { "text": "Lvbel C5" }
                ] } } },
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "137 Mn dinlenme" }] } } },
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Atlantis" }] } } }
            ]
        });
        let track = parse_responsive_track(&fixture).expect("should parse track");
        assert_eq!(track.artist, "Güneş ve Lvbel C5");
        assert_eq!(track.album, "Atlantis");
    }

    #[test]
    fn test_parse_responsive_track_dislike_status() {
        let fixture = json!({
            "playlistItemData": { "videoId": "dis_123" },
            "flexColumns": [
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Disliked Song" }] } } },
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Artist X" }] } } }
            ],
            "menu": { "menuRenderer": { "topLevelButtons": [{ "likeButtonRenderer": { "likeStatus": "DISLIKE" } }] } }
        });
        let track = parse_responsive_track(&fixture).expect("should parse track");
        assert!(!track.is_liked);
        assert!(track.is_disliked);
    }

    #[test]
    fn test_retry_transient_succeeds_after_transient_failures() {
        let delays = [Duration::ZERO, Duration::ZERO];
        let mut attempts = 0;
        let res = retry_transient(&delays, || {
            attempts += 1;
            if attempts < 3 {
                Err((format!("transient error {attempts}"), true))
            } else {
                Ok("ok")
            }
        });
        assert_eq!(res, Ok("ok"));
        assert_eq!(attempts, 3);
    }

    #[test]
    fn test_retry_transient_exhausts_retries() {
        let delays = [Duration::ZERO, Duration::ZERO];
        let mut attempts = 0;
        let res: Result<(), String> = retry_transient(&delays, || {
            attempts += 1;
            Err((format!("transient error {attempts}"), true))
        });
        assert_eq!(res, Err("transient error 3".to_string()));
        assert_eq!(attempts, 3);
    }

    #[test]
    fn test_retry_transient_does_not_retry_non_retryable_errors() {
        let delays = [Duration::ZERO, Duration::ZERO];
        let mut attempts = 0;
        let res: Result<(), String> = retry_transient(&delays, || {
            attempts += 1;
            Err(("HTTP 401 (browse): Unauthorized".to_string(), false))
        });
        assert_eq!(res, Err("HTTP 401 (browse): Unauthorized".to_string()));
        assert_eq!(attempts, 1);
    }
}
