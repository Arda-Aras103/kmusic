use crate::config::cache_dir;
use rusqlite::Connection;
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const YTM_ORIGIN: &str = "https://music.youtube.com";

#[derive(Debug, Clone)]
pub struct BrowserProfile {
    pub label: String,
    pub cookies_db: PathBuf,
}

#[derive(Debug, Clone)]
pub struct CookieEntry {
    pub host: String,
    pub path: String,
    pub is_secure: bool,
    pub expiry: i64,
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Default)]
pub struct AuthCookies {
    pub source_label: String,
    pub entries: Vec<CookieEntry>,
    pub cookie_header: String,
    pub sapisid: Option<String>,
    pub sapisid_1p: Option<String>,
    pub sapisid_3p: Option<String>,
    pub netscape_file: Option<PathBuf>,
}

impl AuthCookies {
    pub fn is_authenticated(&self) -> bool {
        (self.sapisid.is_some() || self.sapisid_3p.is_some() || self.sapisid_1p.is_some())
            && !self.cookie_header.is_empty()
    }

    pub fn sapisidhash_header(&self) -> Option<String> {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_secs();
        let mut parts = Vec::new();
        if let Some(ref v) = self.sapisid {
            parts.push(compute_hash_scheme("SAPISIDHASH", ts, v, YTM_ORIGIN));
        }
        if let Some(ref v) = self.sapisid_1p {
            parts.push(compute_hash_scheme("SAPISID1PHASH", ts, v, YTM_ORIGIN));
        }
        if let Some(ref v) = self.sapisid_3p {
            parts.push(compute_hash_scheme("SAPISID3PHASH", ts, v, YTM_ORIGIN));
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" "))
        }
    }

    pub fn from_manual_header(raw: &str) -> Self {
        let trimmed = raw.trim();
        let mut sapisid = None;
        let mut sapisid_1p = None;
        let mut sapisid_3p = None;
        let mut entries = Vec::new();
        for part in trimmed.split(';') {
            let Some((k, v)) = part.trim().split_once('=') else {
                continue;
            };
            let k = k.trim();
            let v = v.trim();
            match k {
                "SAPISID" => sapisid = Some(v.to_string()),
                "__Secure-1PAPISID" => sapisid_1p = Some(v.to_string()),
                "__Secure-3PAPISID" => sapisid_3p = Some(v.to_string()),
                _ => {}
            }
            entries.push(CookieEntry {
                host: ".youtube.com".into(),
                path: "/".into(),
                is_secure: true,
                expiry: 0,
                name: k.into(),
                value: v.into(),
            });
        }
        let mut auth = Self {
            source_label: "Manual Cookie".into(),
            entries,
            cookie_header: trimmed.to_string(),
            sapisid,
            sapisid_1p,
            sapisid_3p,
            netscape_file: None,
        };
        auth.netscape_file = write_netscape_cookies(&auth.entries).ok();
        auth
    }
}

pub fn compute_hash_scheme(scheme: &str, timestamp: u64, value: &str, origin: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(format!("{timestamp} {value} {origin}").as_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("{scheme} {timestamp}_{digest}")
}

#[cfg(test)]
pub fn compute_sapisidhash(timestamp: u64, sapisid: &str, origin: &str) -> String {
    compute_hash_scheme("SAPISIDHASH", timestamp, sapisid, origin)
}

/// Discover Zen Browser (Flatpak & native) and Firefox profiles containing `cookies.sqlite`.
/// Profiles containing "ytmusic" in their name are ranked first!
pub fn discover_browser_profiles() -> Vec<BrowserProfile> {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
    let roots = [
        ("Zen Flatpak", home.join(".var/app/app.zen_browser.zen/.zen")),
        ("Zen Flatpak (alt)", home.join(".var/app/io.github.zen_browser.zen/.zen")),
        ("Zen", home.join(".zen")),
        ("Firefox", home.join(".mozilla/firefox")),
    ];

    let mut found = Vec::new();
    for (browser, root) in roots {
        let Ok(rd) = fs::read_dir(&root) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let db = p.join("cookies.sqlite");
            if db.is_file() {
                let name = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("profile")
                    .to_string();
                found.push(BrowserProfile {
                    label: format!("{browser}: {name}"),
                    cookies_db: db,
                });
            }
        }
    }

    // Prioritize dedicated `ytmusic` profile, then Default, then everything else
    found.sort_by_key(|prof| {
        let lower = prof.label.to_lowercase();
        let rank = if lower.contains("ytmusic") {
            0
        } else if lower.contains("default") {
            1
        } else {
            2
        };
        (rank, lower)
    });
    found
}

/// Safely read YouTube cookies from a browser profile without ever locking or modifying the live DB.
pub fn load_cookies_from_profile(profile: &BrowserProfile) -> Result<AuthCookies, String> {
    let tmp_dir = cache_dir().join("cookie_snapshot");
    let _ = fs::create_dir_all(&tmp_dir);
    let _ = fs::set_permissions(&tmp_dir, fs::Permissions::from_mode(0o700));

    let dst_db = tmp_dir.join("cookies.sqlite");
    copy_sqlite_with_sidecars(&profile.cookies_db, &dst_db)?;

    let conn = Connection::open(&dst_db)
        .map_err(|e| format!("Failed to open SQLite ({}): {e}", profile.label))?;

    let mut stmt = conn
        .prepare(
            "SELECT host, path, isSecure, expiry, name, value \
             FROM moz_cookies \
             WHERE (host LIKE '%youtube.com' OR host LIKE '%.google.com') \
               AND (originAttributes = '' OR originAttributes IS NULL)",
        )
        .map_err(|e| format!("Cookie query failed: {e}"))?;

    let rows = stmt
        .query_map([], |row| {
            Ok(CookieEntry {
                host: row.get::<_, String>(0)?,
                path: row.get::<_, String>(1)?,
                is_secure: row.get::<_, i64>(2).unwrap_or(1) != 0,
                expiry: row.get::<_, i64>(3).unwrap_or(0),
                name: row.get::<_, String>(4)?,
                value: row.get::<_, String>(5)?,
            })
        })
        .map_err(|e| format!("Cookie read error: {e}"))?;

    let mut entries = Vec::new();
    let mut yt_map: BTreeMap<String, String> = BTreeMap::new();
    let mut sapisid: Option<String> = None;
    let mut sapisid_1p: Option<String> = None;
    let mut sapisid_3p: Option<String> = None;

    for r in rows.flatten() {
        let is_yt = r.host.ends_with("youtube.com");
        if is_yt {
            // Prefer music.youtube.com over .youtube.com if duplicates exist
            let overwrite = !yt_map.contains_key(&r.name) || r.host == "music.youtube.com";
            if overwrite {
                yt_map.insert(r.name.clone(), r.value.clone());
            }
            match r.name.as_str() {
                "SAPISID" => sapisid = Some(r.value.clone()),
                "__Secure-1PAPISID" => sapisid_1p = Some(r.value.clone()),
                "__Secure-3PAPISID" => sapisid_3p = Some(r.value.clone()),
                _ => {}
            }
        }
        entries.push(r);
    }

    // Clean up snapshot DB immediately after reading
    let _ = fs::remove_file(&dst_db);
    let _ = fs::remove_file(tmp_dir.join("cookies.sqlite-wal"));
    let _ = fs::remove_file(tmp_dir.join("cookies.sqlite-shm"));

    let cookie_header = yt_map
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");

    let netscape_file = if !entries.is_empty() {
        write_netscape_cookies(&entries).ok()
    } else {
        None
    };

    Ok(AuthCookies {
        source_label: profile.label.clone(),
        entries,
        cookie_header,
        sapisid,
        sapisid_1p,
        sapisid_3p,
        netscape_file,
    })
}

/// Automatically select preferred profile (or first profile that has valid SAPISID auth).
pub fn load_best_cookies(
    preferred_label: Option<&str>,
    manual_header: Option<&str>,
) -> AuthCookies {
    if let Some(raw) = manual_header {
        if !raw.trim().is_empty() {
            return AuthCookies::from_manual_header(raw);
        }
    }

    let profiles = discover_browser_profiles();
    if let Some(pref) = preferred_label {
        if let Some(p) = profiles.iter().find(|p| p.label == pref) {
            if let Ok(auth) = load_cookies_from_profile(p) {
                if auth.is_authenticated() {
                    return auth;
                }
            }
        }
    }

    for p in &profiles {
        if let Ok(auth) = load_cookies_from_profile(p) {
            if auth.is_authenticated() {
                return auth;
            }
        }
    }

    AuthCookies {
        source_label: "Anonymous (not signed in)".into(),
        ..Default::default()
    }
}

fn copy_sqlite_with_sidecars(src: &Path, dst: &Path) -> Result<(), String> {
    fs::copy(src, dst).map_err(|e| format!("Failed to copy cookies.sqlite: {e}"))?;
    let _ = fs::set_permissions(dst, fs::Permissions::from_mode(0o600));
    for suffix in ["-wal", "-shm"] {
        let mut s = src.as_os_str().to_os_string();
        s.push(suffix);
        let src_sc = PathBuf::from(s);
        let mut d = dst.as_os_str().to_os_string();
        d.push(suffix);
        let dst_sc = PathBuf::from(d);
        if src_sc.is_file() {
            let _ = fs::copy(&src_sc, &dst_sc);
            let _ = fs::set_permissions(&dst_sc, fs::Permissions::from_mode(0o600));
        } else {
            let _ = fs::remove_file(&dst_sc);
        }
    }
    Ok(())
}

fn sanitize_tsv_field(raw: &str) -> String {
    raw.chars()
        .filter(|&c| c != '\r' && c != '\n' && c != '\t')
        .collect()
}

fn write_netscape_cookies_to(out: &Path, entries: &[CookieEntry]) -> Result<PathBuf, String> {
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut buf = String::from("# Netscape HTTP Cookie File\n");
    for e in entries {
        let host = sanitize_tsv_field(&e.host);
        let path = sanitize_tsv_field(&e.path);
        let name = sanitize_tsv_field(&e.name);
        let value = sanitize_tsv_field(&e.value);
        let include_sub = if host.starts_with('.') {
            "TRUE"
        } else {
            "FALSE"
        };
        let secure = if e.is_secure { "TRUE" } else { "FALSE" };
        buf.push_str(&format!(
            "{host}\t{include_sub}\t{path}\t{secure}\t{}\t{name}\t{value}\n",
            e.expiry
        ));
    }
    let tmp = out.with_extension("txt.tmp");
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(|e| e.to_string())?;
    file.write_all(buf.as_bytes()).map_err(|e| e.to_string())?;
    drop(file);
    fs::rename(&tmp, out).map_err(|e| e.to_string())?;
    Ok(out.to_path_buf())
}

fn write_netscape_cookies(entries: &[CookieEntry]) -> Result<PathBuf, String> {
    write_netscape_cookies_to(&cache_dir().join("ytdlp_cookies.txt"), entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sapisidhash_format() {
        let h = compute_sapisidhash(1700000000, "test_sapisid", "https://music.youtube.com");
        assert!(h.starts_with("SAPISIDHASH 1700000000_"));
        assert_eq!(h.len(), "SAPISIDHASH 1700000000_".len() + 40);
    }

    #[test]
    fn test_manual_cookie_parsing() {
        let auth = AuthCookies::from_manual_header("PREF=tz=Europe.Istanbul; SAPISID=abc/123; SID=xyz");
        assert!(auth.is_authenticated());
        assert_eq!(auth.sapisid.as_deref(), Some("abc/123"));
    }

    #[test]
    fn test_write_netscape_cookies_0600_and_tsv_sanitization() {
        let dir = std::env::temp_dir().join(format!("vesper_cookies_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let out = dir.join("ytdlp_cookies.txt");

        let entries = vec![CookieEntry {
            host: ".youtube.com".into(),
            path: "/".into(),
            is_secure: true,
            expiry: 1800000000,
            name: "SAP\tIS\r\nID".into(),
            value: "val\t1\r\ninjected\trow".into(),
        }];

        let written = write_netscape_cookies_to(&out, &entries).expect("write should succeed");
        assert_eq!(written, out);

        let mode = fs::metadata(&out).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let content = fs::read_to_string(&out).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], "# Netscape HTTP Cookie File");
        let cols: Vec<&str> = lines[1].split('\t').collect();
        assert_eq!(cols.len(), 7);
        assert_eq!(cols[5], "SAPISID");
        assert_eq!(cols[6], "val1injectedrow");

        let _ = fs::remove_dir_all(&dir);
    }
}
