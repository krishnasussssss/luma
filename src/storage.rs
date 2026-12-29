use crate::downloads::{DownloadItem, DownloadStatus};
use crate::url_util::SearchEngine;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TabLayout {
    #[default]
    Vertical,
    Horizontal,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WindowControlsPosition {
    #[default]
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UiDensity {
    Compact,
    #[default]
    Default,
    Comfy,
}

impl UiDensity {
    pub fn as_str(self) -> &'static str {
        match self {
            UiDensity::Compact => "compact",
            UiDensity::Default => "default",
            UiDensity::Comfy => "comfy",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct GlobalChromeLayout {
    pub tab_layout: TabLayout,
    pub window_controls_position: WindowControlsPosition,
}

fn global_chrome_layout_path(base_dir: &Path) -> PathBuf {
    if let Some(parent) = base_dir.parent()
        && parent.file_name().and_then(|n| n.to_str()) == Some("profiles")
        && let Some(root) = parent.parent()
    {
        return root.join("chrome_layout.json");
    }
    base_dir.join("chrome_layout.json")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteEntry {
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BrowserSettings {
    pub search_engine: SearchEngine,
    pub online_suggestions: bool,
    pub tab_sleep_minutes: u64,
    pub aggressive_memory_saver: bool,
    pub restore_session: bool,
    pub block_popups: bool,
    pub strip_tracking_params: bool,
    pub theme: ThemePreference,
    pub theme_palette: String,
    pub custom_accent: Option<String>,
    pub ui_density: UiDensity,
    pub corner_radius: u8,
    pub glass_blur_px: u8,
    pub newtab_wallpaper: String,
    pub hyper_glass: bool,
    pub save_passwords: bool,
    pub tab_layout: TabLayout,
    pub window_controls_position: WindowControlsPosition,
    pub reduce_motion: Option<bool>,
    pub reduce_transparency: Option<bool>,
    pub favorites: Vec<FavoriteEntry>,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            search_engine: SearchEngine::DuckDuckGo,
            online_suggestions: false,
            tab_sleep_minutes: 10,
            aggressive_memory_saver: false,
            restore_session: true,
            block_popups: false,
            strip_tracking_params: true,
            theme: ThemePreference::System,
            theme_palette: "default".to_string(),
            custom_accent: None,
            ui_density: UiDensity::Default,
            corner_radius: 12,
            glass_blur_px: 12,
            newtab_wallpaper: "default".to_string(),
            hyper_glass: false,
            save_passwords: true,
            tab_layout: TabLayout::Vertical,
            window_controls_position: WindowControlsPosition::Left,
            reduce_motion: None,
            reduce_transparency: None,
            favorites: vec![
                FavoriteEntry {
                    title: "DuckDuckGo".to_string(),
                    url: "https://duckduckgo.com/".to_string(),
                },
                FavoriteEntry {
                    title: "Wikipedia".to_string(),
                    url: "https://www.wikipedia.org/".to_string(),
                },
                FavoriteEntry {
                    title: "GitHub".to_string(),
                    url: "https://github.com/".to_string(),
                },
                FavoriteEntry {
                    title: "YouTube".to_string(),
                    url: "https://www.youtube.com/".to_string(),
                },
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub visit_count: i64,
    pub last_visited: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkEntry {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
    pub created_at: i64,
    pub last_visited: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PasswordEntry {
    pub id: i64,
    pub origin: String,
    pub username: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedSessionTab {
    pub url: String,
    pub title: String,
    pub is_pinned: bool,
    pub is_active: bool,
}

pub struct StorageService {
    conn: Mutex<Connection>,
    bookmarks_cache: Mutex<HashSet<String>>,
    site_zoom_cache: Mutex<HashMap<String, f64>>,
    settings_path: PathBuf,
    chrome_layout_path: PathBuf,
    vault_key: Option<[u8; 32]>,
    vault_error: Option<String>,
    is_private: bool,
}

impl StorageService {
    pub fn open(base_dir: PathBuf, is_private: bool) -> Result<Self, String> {
        let _ = fs::create_dir_all(&base_dir);
        let settings_path = base_dir.join("settings.json");

        let conn = if is_private {
            let c = Connection::open_in_memory().map_err(|e| format!("SQLite memory init: {e}"))?;
            let _ = c.execute_batch("PRAGMA temp_store = MEMORY; PRAGMA cache_size = -4000;");
            c
        } else {
            let db_path = base_dir.join("lumen.db");
            let c = Connection::open(&db_path).map_err(|e| format!("SQLite open: {e}"))?;
            let _ = c.execute_batch(
                "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA temp_store = MEMORY; PRAGMA cache_size = -4000; PRAGMA secure_delete = OFF;",
            );
            c
        };

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                url TEXT NOT NULL UNIQUE,
                title TEXT NOT NULL,
                visit_count INTEGER NOT NULL DEFAULT 1,
                last_visited INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_history_last ON history(last_visited DESC);

            CREATE TABLE IF NOT EXISTS bookmarks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                url TEXT NOT NULL UNIQUE,
                title TEXT NOT NULL,
                favicon TEXT,
                created_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_bookmarks_created ON bookmarks(created_at DESC, id DESC);

            CREATE TABLE IF NOT EXISTS site_zoom (
                host TEXT PRIMARY KEY,
                zoom_factor REAL NOT NULL
            );

            CREATE TABLE IF NOT EXISTS site_permissions (
                host TEXT NOT NULL,
                kind TEXT NOT NULL,
                allowed INTEGER NOT NULL,
                PRIMARY KEY (host, kind)
            );

            CREATE TABLE IF NOT EXISTS session_tabs (
                position INTEGER PRIMARY KEY,
                url TEXT NOT NULL,
                title TEXT NOT NULL,
                is_pinned INTEGER NOT NULL,
                is_active INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS downloads (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                filename TEXT NOT NULL,
                url TEXT NOT NULL,
                path TEXT NOT NULL UNIQUE,
                received_bytes INTEGER NOT NULL,
                total_bytes INTEGER NOT NULL,
                status TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_downloads_created ON downloads(created_at DESC, id DESC);

            CREATE TABLE IF NOT EXISTS passwords (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                origin TEXT NOT NULL,
                username TEXT NOT NULL,
                password_enc TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                UNIQUE(origin, username)
            );
            CREATE INDEX IF NOT EXISTS idx_passwords_origin ON passwords(origin);",
        )
        .map_err(|e| format!("SQLite schema error: {e}"))?;

        let _ = conn.execute("ALTER TABLE bookmarks ADD COLUMN favicon TEXT", []);

        let _ = conn.execute_batch(
            "DELETE FROM history WHERE id NOT IN (SELECT id FROM history ORDER BY last_visited DESC LIMIT 5000);
             DELETE FROM downloads WHERE id NOT IN (SELECT id FROM downloads ORDER BY created_at DESC, id DESC LIMIT 500);",
        );

        let (vault_key, vault_error) = match crate::crypto::load_or_create_vault_key(&base_dir, is_private) {
            Ok(k) => (Some(k), None),
            Err(e) => {
                eprintln!("[Lumen vault] failed to unlock vault key (existing data preserved): {e}");
                (
                    None,
                    Some("Password vault key could not be unlocked; existing passwords are preserved on disk.".to_string()),
                )
            }
        };

        let mut bookmarks_set = HashSet::new();
        if let Ok(mut stmt) = conn.prepare("SELECT url FROM bookmarks")
            && let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0))
        {
            for url in rows.flatten() {
                bookmarks_set.insert(url);
            }
        }

        let mut zoom_map = HashMap::new();
        if let Ok(mut stmt) = conn.prepare("SELECT host, zoom_factor FROM site_zoom")
            && let Ok(rows) =
                stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, f64>(1)?)))
        {
            for (host, factor) in rows.flatten() {
                zoom_map.insert(host, factor);
            }
        }

        let chrome_layout_path = global_chrome_layout_path(&base_dir);
        Ok(Self {
            conn: Mutex::new(conn),
            bookmarks_cache: Mutex::new(bookmarks_set),
            site_zoom_cache: Mutex::new(zoom_map),
            settings_path,
            chrome_layout_path,
            vault_key,
            vault_error,
            is_private,
        })
    }

    pub fn load_settings(&self) -> BrowserSettings {
        let mut parsed: BrowserSettings = match fs::read_to_string(&self.settings_path) {
            Ok(raw) => match serde_json::from_str(&raw) {
                Ok(s) => s,
                Err(_) => {
                    if !self.is_private {
                        let bak = self.settings_path.with_extension("json.bak");
                        let _ = fs::rename(&self.settings_path, &bak);
                    }
                    BrowserSettings::default()
                }
            },
            Err(_) => BrowserSettings::default(),
        };
        if let Ok(raw_layout) = fs::read_to_string(&self.chrome_layout_path)
            && let Ok(layout) = serde_json::from_str::<GlobalChromeLayout>(&raw_layout)
        {
            parsed.tab_layout = layout.tab_layout;
            parsed.window_controls_position = layout.window_controls_position;
        }
        parsed
            .favorites
            .retain(|f| is_recordable_url(f.url.trim()));
        parsed.favorites.truncate(8);
        parsed.tab_sleep_minutes = parsed.tab_sleep_minutes.clamp(1, 240);
        parsed.theme_palette = normalize_theme_palette(&parsed.theme_palette).to_string();
        parsed.custom_accent = parsed.custom_accent.as_deref().and_then(normalize_hex_color);
        parsed.corner_radius = parsed.corner_radius.clamp(6, 18);
        parsed.glass_blur_px = parsed.glass_blur_px.clamp(8, 28);
        parsed.newtab_wallpaper = normalize_wallpaper(&parsed.newtab_wallpaper).to_string();
        parsed
    }

    pub fn save_settings(&self, settings: &BrowserSettings) -> Result<(), String> {
        if self.is_private {
            return Ok(());
        }
        let mut clean = settings.clone();
        clean
            .favorites
            .retain(|f| is_recordable_url(f.url.trim()));
        clean.favorites.truncate(8);
        clean.tab_sleep_minutes = clean.tab_sleep_minutes.clamp(1, 240);
        clean.theme_palette = normalize_theme_palette(&clean.theme_palette).to_string();
        clean.custom_accent = clean.custom_accent.as_deref().and_then(normalize_hex_color);
        clean.corner_radius = clean.corner_radius.clamp(6, 18);
        clean.glass_blur_px = clean.glass_blur_px.clamp(8, 28);
        clean.newtab_wallpaper = normalize_wallpaper(&clean.newtab_wallpaper).to_string();
        let json = serde_json::to_string_pretty(&clean)
            .map_err(|e| format!("Settings serialize error: {e}"))?;
        write_atomic(&self.settings_path, json.as_bytes())
            .map_err(|e| format!("Settings write error: {e}"))?;
        let layout = GlobalChromeLayout {
            tab_layout: clean.tab_layout.clone(),
            window_controls_position: clean.window_controls_position.clone(),
        };
        if let Ok(layout_json) = serde_json::to_string_pretty(&layout) {
            let _ = write_atomic(&self.chrome_layout_path, layout_json.as_bytes());
        }
        Ok(())
    }

    pub fn record_visit(&self, url: &str, title: &str) {
        if self.is_private || !is_recordable_url(url) {
            return;
        }
        let now = now_epoch_i64();
        let trimmed_title = title.trim();
        let initial_title = if trimmed_title.is_empty() {
            url
        } else {
            trimmed_title
        };
        if let Ok(conn) = self.conn.lock() {
            let _ = conn.execute(
                "INSERT INTO history (url, title, visit_count, last_visited)
                 VALUES (?1, ?2, 1, ?3)
                 ON CONFLICT(url) DO UPDATE SET
                   title = CASE WHEN length(?4) > 0 THEN ?4 ELSE history.title END,
                   visit_count = history.visit_count + 1,
                   last_visited = ?3",
                params![url, initial_title, now, trimmed_title],
            );
        }
    }

    pub fn update_history_title(&self, url: &str, title: &str) {
        let trimmed = title.trim();
        if self.is_private || trimmed.is_empty() || !is_recordable_url(url) {
            return;
        }
        if let Ok(conn) = self.conn.lock() {
            let _ = conn.execute(
                "UPDATE history SET title = ?2 WHERE url = ?1",
                params![url, trimmed],
            );
        }
    }

    pub fn import_history_entries(&self, entries: &[(String, String, i64, i64)]) -> usize {
        if self.is_private || entries.is_empty() {
            return 0;
        }
        let Ok(mut conn) = self.conn.lock() else {
            return 0;
        };
        let Ok(tx) = conn.transaction() else {
            return 0;
        };
        let mut count = 0usize;
        {
            let Ok(mut stmt) = tx.prepare(
                "INSERT INTO history (url, title, visit_count, last_visited)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(url) DO UPDATE SET
                   title = CASE WHEN length(?2) > 0 THEN ?2 ELSE history.title END,
                   visit_count = MAX(history.visit_count, excluded.visit_count),
                   last_visited = MAX(history.last_visited, excluded.last_visited)",
            ) else {
                return 0;
            };
            for (url, title, visit_count, last_visited) in entries {
                if !is_recordable_url(url) {
                    continue;
                }
                let clean_title = if title.trim().is_empty() {
                    url.as_str()
                } else {
                    title.trim()
                };
                if stmt
                    .execute(params![
                        url,
                        clean_title,
                        (*visit_count).max(1),
                        (*last_visited).max(0)
                    ])
                    .is_ok()
                {
                    count += 1;
                }
            }
        }
        if tx.commit().is_ok() {
            count
        } else {
            0
        }
    }

    pub fn search_history(&self, query: &str, limit: usize) -> Vec<HistoryEntry> {
        let Ok(conn) = self.conn.lock() else {
            return Vec::new();
        };
        let q = query.trim();
        let limit_i = limit.min(200) as i64;
        if q.is_empty() {
            let Ok(mut stmt) = conn.prepare(
                "SELECT id, url, title, visit_count, last_visited
                 FROM history ORDER BY last_visited DESC LIMIT ?1",
            ) else {
                return Vec::new();
            };
            return stmt
                .query_map(params![limit_i], map_history_row)
                .map(|rows| rows.filter_map(Result::ok).collect())
                .unwrap_or_default();
        }
        let escaped = escape_like_pattern(q);
        let like = format!("%{escaped}%");
        let Ok(mut stmt) = conn.prepare(
            "SELECT id, url, title, visit_count, last_visited
             FROM history
             WHERE url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\'
             ORDER BY visit_count DESC, last_visited DESC
             LIMIT ?2",
        ) else {
            return Vec::new();
        };
        stmt.query_map(params![like, limit_i], map_history_row)
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn clear_history(&self) {
        if let Ok(conn) = self.conn.lock() {
            let _ = conn.execute_batch(
                "PRAGMA secure_delete = ON; DELETE FROM history; PRAGMA wal_checkpoint(TRUNCATE); PRAGMA secure_delete = OFF;",
            );
        }
    }

    pub fn delete_download(&self, path: &str) {
        let Ok(conn) = self.conn.lock() else {
            return;
        };
        let _ = conn.execute("DELETE FROM downloads WHERE path = ?1", params![path]);
    }

    pub fn upsert_download(&self, item: &DownloadItem) {
        let Ok(conn) = self.conn.lock() else {
            return;
        };
        let status_str = match item.status {
            DownloadStatus::InProgress => "in_progress",
            DownloadStatus::Completed => "completed",
            DownloadStatus::Cancelled => "cancelled",
            DownloadStatus::Failed => "failed",
        };
        let _ = conn.execute(
            "INSERT INTO downloads (filename, url, path, received_bytes, total_bytes, status, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(path) DO UPDATE SET
               filename = excluded.filename,
               url = excluded.url,
               received_bytes = excluded.received_bytes,
               total_bytes = excluded.total_bytes,
               status = excluded.status,
               created_at = excluded.created_at",
            params![
                item.filename,
                item.url,
                item.path,
                item.received_bytes,
                item.total_bytes,
                status_str,
                item.created_at
            ],
        );
    }

    pub fn list_downloads(&self) -> Vec<DownloadItem> {
        let Ok(conn) = self.conn.lock() else {
            return Vec::new();
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT id, filename, url, path, received_bytes, total_bytes, status, created_at
             FROM downloads
             ORDER BY created_at DESC, id DESC
             LIMIT 100",
        ) else {
            return Vec::new();
        };
        stmt.query_map([], |row| {
            let status_raw: String = row.get(6)?;
            let status = match status_raw.as_str() {
                "completed" => DownloadStatus::Completed,
                "cancelled" => DownloadStatus::Cancelled,
                "failed" => DownloadStatus::Failed,
                _ => DownloadStatus::Cancelled,
            };
            Ok(DownloadItem {
                id: row.get::<_, i64>(0)? as u64,
                filename: row.get(1)?,
                url: row.get(2)?,
                path: row.get(3)?,
                received_bytes: row.get(4)?,
                total_bytes: row.get(5)?,
                status,
                created_at: row.get(7)?,
            })
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
    }

    pub fn delete_history_entry(&self, id: i64) -> bool {
        if let Ok(conn) = self.conn.lock() {
            return conn
                .execute("DELETE FROM history WHERE id = ?1", params![id])
                .map(|n| n > 0)
                .unwrap_or(false);
        }
        false
    }

    pub fn get_site_zoom(&self, host: &str) -> Option<f64> {
        if host.is_empty() {
            return None;
        }
        self.site_zoom_cache
            .lock()
            .ok()
            .and_then(|c| c.get(host).copied())
    }

    pub fn set_site_zoom(&self, host: &str, factor: f64) {
        if self.is_private || host.is_empty() || !factor.is_finite() {
            return;
        }
        let clamped = factor.clamp(0.25, 5.0);
        let reset = (clamped - 1.0).abs() < 0.01;
        {
            let Ok(conn) = self.conn.lock() else {
                return;
            };
            if reset {
                let _ = conn.execute("DELETE FROM site_zoom WHERE host = ?1", params![host]);
            } else {
                let _ = conn.execute(
                    "INSERT INTO site_zoom (host, zoom_factor) VALUES (?1, ?2)
                     ON CONFLICT(host) DO UPDATE SET zoom_factor = ?2",
                    params![host, clamped],
                );
            }
        }
        if let Ok(mut cache) = self.site_zoom_cache.lock() {
            if reset {
                cache.remove(host);
            } else {
                cache.insert(host.to_string(), clamped);
            }
        }
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn get_permission(&self, host: &str, kind: &str) -> Option<bool> {
        if self.is_private || host.is_empty() {
            return None;
        }
        let Ok(conn) = self.conn.lock() else {
            return None;
        };
        conn.query_row(
            "SELECT allowed FROM site_permissions WHERE host = ?1 AND kind = ?2",
            params![host, kind],
            |row| row.get::<_, i64>(0).map(|v| v != 0),
        )
        .optional()
        .ok()
        .flatten()
    }

    pub fn set_permission(&self, host: &str, kind: &str, allowed: bool) {
        if self.is_private || host.is_empty() {
            return;
        }
        let Ok(conn) = self.conn.lock() else {
            return;
        };
        let _ = conn.execute(
            "INSERT INTO site_permissions (host, kind, allowed) VALUES (?1, ?2, ?3)
             ON CONFLICT(host, kind) DO UPDATE SET allowed = ?3",
            params![host, kind, if allowed { 1 } else { 0 }],
        );
    }

    pub fn save_session(&self, tabs: &[SavedSessionTab]) {
        if self.is_private {
            return;
        }
        let Ok(mut conn) = self.conn.lock() else {
            return;
        };
        let Ok(tx) = conn.transaction() else {
            return;
        };
        let _ = tx.execute("DELETE FROM session_tabs", []);
        if let Ok(mut stmt) = tx.prepare_cached(
            "INSERT INTO session_tabs (position, url, title, is_pinned, is_active)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        ) {
            for (idx, t) in tabs.iter().enumerate() {
                let _ = stmt.execute(params![
                    idx as i64,
                    t.url,
                    t.title,
                    if t.is_pinned { 1 } else { 0 },
                    if t.is_active { 1 } else { 0 },
                ]);
            }
        }
        let _ = tx.commit();
    }

    pub fn checkpoint_wal(&self) {
        if self.is_private {
            return;
        }
        if let Ok(conn) = self.conn.lock() {
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
    }

    pub fn load_session(&self) -> Vec<SavedSessionTab> {
        if self.is_private {
            return Vec::new();
        }
        let Ok(conn) = self.conn.lock() else {
            return Vec::new();
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT url, title, is_pinned, is_active FROM session_tabs ORDER BY position ASC",
        ) else {
            return Vec::new();
        };
        stmt.query_map([], |row| {
            Ok(SavedSessionTab {
                url: row.get(0)?,
                title: row.get(1)?,
                is_pinned: row.get::<_, i64>(2)? != 0,
                is_active: row.get::<_, i64>(3)? != 0,
            })
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        if !is_recordable_url(url) {
            return false;
        }
        self.bookmarks_cache
            .lock()
            .map(|c| c.contains(url))
            .unwrap_or(false)
    }

    pub fn bookmark_count(&self) -> usize {
        self.bookmarks_cache
            .lock()
            .map(|c| c.len())
            .unwrap_or(0)
    }

    pub fn list_bookmarks(&self) -> Vec<BookmarkEntry> {
        let Ok(conn) = self.conn.lock() else {
            return Vec::new();
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT b.id, b.url, b.title, b.favicon, b.created_at, h.last_visited
             FROM bookmarks b
             LEFT JOIN history h ON h.url = b.url
             ORDER BY b.created_at DESC, b.id DESC
             LIMIT 500",
        ) else {
            return Vec::new();
        };
        stmt.query_map([], |row| {
            Ok(BookmarkEntry {
                id: row.get(0)?,
                url: row.get(1)?,
                title: row.get(2)?,
                favicon: row.get(3)?,
                created_at: row.get(4)?,
                last_visited: row.get(5)?,
            })
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
    }

    pub fn upsert_bookmark(&self, url: &str, title: &str, favicon: Option<&str>) -> Result<(), String> {
        if !is_recordable_url(url) {
            return Err("Only http/https URLs can be bookmarked".to_string());
        }
        let now = now_epoch_i64();
        let trimmed = title.trim();
        let effective_title = if trimmed.is_empty() { url } else { trimmed };
        {
            let conn = self.conn.lock().map_err(|_| "DB lock error".to_string())?;
            conn.execute(
                "INSERT INTO bookmarks (url, title, favicon, created_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(url) DO UPDATE SET
                   title = excluded.title,
                   favicon = COALESCE(excluded.favicon, bookmarks.favicon)",
                params![url, effective_title, favicon, now],
            )
            .map_err(|e| format!("Bookmark save error: {e}"))?;
        }
        if let Ok(mut cache) = self.bookmarks_cache.lock() {
            cache.insert(url.to_string());
        }
        Ok(())
    }

    pub fn toggle_bookmark(&self, url: &str, title: &str, favicon: Option<&str>) -> bool {
        if !is_recordable_url(url) {
            return false;
        }
        if self.is_bookmarked(url) {
            if let Ok(conn) = self.conn.lock() {
                let _ = conn.execute("DELETE FROM bookmarks WHERE url = ?1", params![url]);
            }
            if let Ok(mut cache) = self.bookmarks_cache.lock() {
                cache.remove(url);
            }
            false
        } else {
            self.upsert_bookmark(url, title, favicon).is_ok()
        }
    }

    pub fn delete_bookmark(&self, id: i64) -> bool {
        let deleted_url = {
            let Ok(conn) = self.conn.lock() else {
                return false;
            };
            let url: Option<String> = conn
                .query_row("SELECT url FROM bookmarks WHERE id = ?1", params![id], |row| {
                    row.get(0)
                })
                .optional()
                .ok()
                .flatten();
            if url.is_some()
                && conn
                    .execute("DELETE FROM bookmarks WHERE id = ?1", params![id])
                    .map(|n| n > 0)
                    .unwrap_or(false)
            {
                url
            } else {
                None
            }
        };
        if let Some(url) = deleted_url {
            if let Ok(mut cache) = self.bookmarks_cache.lock() {
                cache.remove(&url);
            }
            true
        } else {
            false
        }
    }

    pub fn import_bookmarks_entries(&self, entries: &[FavoriteEntry]) -> usize {
        if self.is_private {
            return 0;
        }
        let mut imported = 0usize;
        let mut added_urls = Vec::new();
        let now = now_epoch_i64();
        {
            let Ok(conn) = self.conn.lock() else {
                return 0;
            };
            let Ok(mut stmt) = conn.prepare_cached(
                "INSERT OR IGNORE INTO bookmarks (url, title, favicon, created_at)
                 VALUES (?1, ?2, NULL, ?3)",
            ) else {
                return 0;
            };
            for entry in entries.iter().take(500) {
                if !is_recordable_url(&entry.url) {
                    continue;
                }
                let clean_url = entry.url.trim();
                let title = if entry.title.trim().is_empty() {
                    clean_url
                } else {
                    entry.title.trim()
                };
                if stmt
                    .execute(params![clean_url, title, now])
                    .map(|n| n > 0)
                    .unwrap_or(false)
                {
                    imported += 1;
                    added_urls.push(clean_url.to_string());
                }
            }
        }
        if !added_urls.is_empty()
            && let Ok(mut cache) = self.bookmarks_cache.lock()
        {
            cache.extend(added_urls);
        }
        imported
    }

    pub fn vault_error(&self) -> Option<&str> {
        self.vault_error.as_deref()
    }

    pub fn save_password(&self, origin: &str, username: &str, plaintext: &str) -> Result<(), String> {
        if self.is_private {
            return Err("Passwords cannot be saved in Private mode".to_string());
        }
        if origin.len() > 512 {
            return Err("Origin is too long (max 512 bytes)".to_string());
        }
        let norm_origin = normalize_password_origin(origin)
            .ok_or_else(|| "Invalid website origin (http/https required)".to_string())?;
        if norm_origin.contains('\0') {
            return Err("Origin contains invalid characters".to_string());
        }
        let user = username.trim();
        if user.is_empty() {
            return Err("Username cannot be empty".to_string());
        }
        if user.len() > 256 {
            return Err("Username is too long (max 256 bytes)".to_string());
        }
        if user.contains('\0') {
            return Err("Username contains invalid characters".to_string());
        }
        if plaintext.is_empty() {
            return Err("Password cannot be empty".to_string());
        }
        if plaintext.len() > 4096 {
            return Err("Password is too long (max 4096 bytes)".to_string());
        }
        let vault_key = self
            .vault_key
            .as_ref()
            .ok_or_else(|| self.vault_error.clone().unwrap_or_else(|| "Password vault unavailable".to_string()))?;
        let enc = crate::crypto::encrypt_password(vault_key, &norm_origin, user, plaintext)?;
        let now = now_epoch_i64();
        let conn = self.conn.lock().map_err(|_| "Storage lock error".to_string())?;
        conn.execute(
            "INSERT INTO passwords (origin, username, password_enc, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT(origin, username) DO UPDATE SET
               password_enc = excluded.password_enc,
               updated_at = excluded.updated_at",
            params![norm_origin, user, enc, now],
        )
        .map_err(|e| format!("Save password failed: {e}"))?;
        Ok(())
    }

    pub fn list_passwords(&self, query: &str) -> Vec<PasswordEntry> {
        let Ok(conn) = self.conn.lock() else {
            return Vec::new();
        };
        let q = query.trim();
        let mut out = Vec::new();
        let map_row = |row: &rusqlite::Row<'_>| {
            Ok(PasswordEntry {
                id: row.get(0)?,
                origin: row.get(1)?,
                username: row.get(2)?,
                created_at: row.get(3)?,
                updated_at: row.get(4)?,
            })
        };
        if q.is_empty() {
            if let Ok(mut stmt) = conn.prepare(
                "SELECT id, origin, username, created_at, updated_at
                 FROM passwords ORDER BY updated_at DESC, id DESC LIMIT 1000",
            ) && let Ok(rows) = stmt.query_map([], map_row) {
                for r in rows.flatten() {
                    out.push(r);
                }
            }
        } else {
            let pat = format!("%{}%", escape_like_pattern(q));
            if let Ok(mut stmt) = conn.prepare(
                "SELECT id, origin, username, created_at, updated_at
                 FROM passwords
                 WHERE origin LIKE ?1 ESCAPE '\\' OR username LIKE ?1 ESCAPE '\\'
                 ORDER BY updated_at DESC, id DESC LIMIT 1000",
            ) && let Ok(rows) = stmt.query_map(params![pat], map_row) {
                for r in rows.flatten() {
                    out.push(r);
                }
            }
        }
        out
    }

    pub fn reveal_password(&self, id: i64) -> Result<String, String> {
        let vault_key = self
            .vault_key
            .as_ref()
            .ok_or_else(|| self.vault_error.clone().unwrap_or_else(|| "Password vault unavailable".to_string()))?;
        let (origin, username, enc): (String, String, String) = {
            let conn = self.conn.lock().map_err(|_| "Storage lock error".to_string())?;
            conn.query_row(
                "SELECT origin, username, password_enc FROM passwords WHERE id = ?1",
                params![id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .map_err(|_| "Password entry not found".to_string())?
        };
        crate::crypto::decrypt_password(vault_key, &origin, &username, &enc)
    }

    pub fn delete_password(&self, id: i64) -> bool {
        let Ok(conn) = self.conn.lock() else {
            return false;
        };
        conn.execute("DELETE FROM passwords WHERE id = ?1", params![id])
            .map(|n| n > 0)
            .unwrap_or(false)
    }

    pub fn clear_passwords(&self) {
        if let Ok(conn) = self.conn.lock() {
            let _ = conn.execute_batch(
                "PRAGMA secure_delete = ON; DELETE FROM passwords; PRAGMA wal_checkpoint(TRUNCATE); PRAGMA secure_delete = OFF;",
            );
        }
    }

    pub fn import_passwords(&self, entries: &[(String, String, String)]) -> usize {
        if self.is_private {
            return 0;
        }
        let mut count = 0usize;
        for (origin, username, plaintext) in entries.iter().take(1_000) {
            if self.save_password(origin, username, plaintext).is_ok() {
                count += 1;
            }
        }
        count
    }
}

pub fn normalize_theme_palette(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "ocean" => "ocean",
        "emerald" => "emerald",
        "rose" => "rose",
        "amber" => "amber",
        "violet" => "violet",
        "graphite" => "graphite",
        "aurora" => "aurora",
        "sunset" => "sunset",
        "midnight" => "midnight",
        "matcha" => "matcha",
        "sakura" => "sakura",
        "cyber" => "cyber",
        _ => "default",
    }
}

fn normalize_password_origin(raw: &str) -> Option<String> {
    let u = url::Url::parse(raw.trim()).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    let host = u.host_str()?;
    if host.eq_ignore_ascii_case("lumen.localhost") {
        return None;
    }
    let mut origin = format!("{}://{}", u.scheme(), host.to_ascii_lowercase());
    if let Some(port) = u.port() {
        origin.push_str(&format!(":{port}"));
    }
    Some(origin)
}

fn map_history_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryEntry> {
    Ok(HistoryEntry {
        id: row.get(0)?,
        url: row.get(1)?,
        title: row.get(2)?,
        visit_count: row.get(3)?,
        last_visited: row.get(4)?,
    })
}

fn is_recordable_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.len() > 8192 || trimmed.chars().any(char::is_control) {
        return false;
    }
    url::Url::parse(trimmed).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https")
            && !u
                .host_str()
                .is_some_and(|h| h.eq_ignore_ascii_case("lumen.localhost"))
    })
}

pub fn normalize_hex_color(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#')?;
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(format!("#{}", hex.to_ascii_uppercase()))
    } else {
        None
    }
}

pub fn normalize_wallpaper(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "palette" => "palette",
        "aurora" => "aurora",
        "sunset" => "sunset",
        "midnight" => "midnight",
        "matcha" => "matcha",
        "sakura" => "sakura",
        "cyber" => "cyber",
        _ => "default",
    }
}

fn escape_like_pattern(q: &str) -> String {
    let mut out = String::with_capacity(q.len());
    for ch in q.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn write_atomic(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = target.with_extension(format!("tmp.{}", std::process::id()));
    if let Err(e) = fs::write(&tmp, bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

fn now_epoch_i64() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_history_zoom_permissions_and_session() {
        let dir = std::env::temp_dir().join(format!("lumen-storage-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let svc = StorageService::open(dir.clone(), false).expect("open storage");

        svc.record_visit("https://rust-lang.org/", "Rust Programming Language");
        svc.record_visit("https://rust-lang.org/", "Rust");
        let found = svc.search_history("rust", 10);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].visit_count, 2);

        svc.set_site_zoom("example.com", 1.25);
        assert_eq!(svc.get_site_zoom("example.com"), Some(1.25));
        svc.set_site_zoom("example.com", 1.0);
        assert_eq!(svc.get_site_zoom("example.com"), None);

        svc.set_permission("meet.example.com", "camera", true);
        assert_eq!(svc.get_permission("meet.example.com", "camera"), Some(true));

        assert_eq!(normalize_hex_color("#0a84ff"), Some("#0A84FF".to_string()));
        assert_eq!(normalize_hex_color("red"), None);
        assert_eq!(normalize_hex_color("#12345"), None);
        assert_eq!(normalize_wallpaper("Aurora"), "aurora");
        assert_eq!(normalize_wallpaper("evil://x"), "default");
        assert_eq!(UiDensity::Compact.as_str(), "compact");

        // Verify global chrome layout sync across default and secondary profiles.
        let root_dir = std::env::temp_dir().join(format!("lumen-chrome-sync-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root_dir);
        let prof_a = StorageService::open(root_dir.clone(), false).expect("open root profile");
        let prof_b = StorageService::open(root_dir.join("profiles").join("work"), false)
            .expect("open secondary profile");
        let mut s_a = prof_a.load_settings();
        s_a.tab_layout = TabLayout::Horizontal;
        s_a.window_controls_position = WindowControlsPosition::Right;
        prof_a.save_settings(&s_a).expect("save profile a");

        let s_b = prof_b.load_settings();
        assert_eq!(s_b.tab_layout, TabLayout::Horizontal);
        assert_eq!(s_b.window_controls_position, WindowControlsPosition::Right);
        let _ = fs::remove_dir_all(&root_dir);

        let session = vec![SavedSessionTab {
            url: "https://example.com/".to_string(),
            title: "Example".to_string(),
            is_pinned: true,
            is_active: true,
        }];
        svc.save_session(&session);
        assert_eq!(svc.load_session(), session);

        let mut settings = svc.load_settings();
        assert_eq!(settings.tab_layout, TabLayout::Vertical);
        assert_eq!(settings.window_controls_position, WindowControlsPosition::Left);
        settings.search_engine = SearchEngine::Brave;
        settings.tab_layout = TabLayout::Horizontal;
        settings.window_controls_position = WindowControlsPosition::Right;
        svc.save_settings(&settings).expect("save settings");
        let reloaded = svc.load_settings();
        assert_eq!(reloaded.search_engine, SearchEngine::Brave);
        assert_eq!(reloaded.tab_layout, TabLayout::Horizontal);
        assert_eq!(reloaded.window_controls_position, WindowControlsPosition::Right);

        svc.clear_history();
        assert!(svc.search_history("", 10).is_empty());

        svc.record_visit("https://a.example/", "A");
        svc.record_visit("https://b.example/", "B");
        let items = svc.search_history("", 10);
        assert_eq!(items.len(), 2);
        svc.delete_history_entry(items[0].id);
        assert_eq!(svc.search_history("", 10).len(), 1);

        let dl = DownloadItem {
            id: 99,
            filename: "sample.mp4".to_string(),
            url: "https://example.com/sample.mp4".to_string(),
            path: dir.join("sample.mp4").to_string_lossy().to_string(),
            received_bytes: 512,
            total_bytes: 1024,
            status: DownloadStatus::InProgress,
            created_at: 1700000000,
        };
        svc.upsert_download(&dl);
        let mut dl_done = dl.clone();
        dl_done.received_bytes = 1024;
        dl_done.status = DownloadStatus::Completed;
        svc.upsert_download(&dl_done);
        let stored = svc.list_downloads();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].status, DownloadStatus::Completed);
        svc.delete_download(&dl.path);
        assert!(svc.list_downloads().is_empty());

        assert!(!svc.is_bookmarked("https://rust-lang.org/"));
        assert!(svc.toggle_bookmark("https://rust-lang.org/", "Rust", None));
        assert!(svc.is_bookmarked("https://rust-lang.org/"));
        assert_eq!(svc.bookmark_count(), 1);
        let bms = svc.list_bookmarks();
        assert_eq!(bms.len(), 1);
        assert_eq!(bms[0].title, "Rust");
        assert!(!svc.toggle_bookmark("https://rust-lang.org/", "Rust", None));
        assert!(!svc.is_bookmarked("https://rust-lang.org/"));
        svc.upsert_bookmark("https://example.org/", "Example", None).expect("upsert");
        let bms2 = svc.list_bookmarks();
        assert!(svc.delete_bookmark(bms2[0].id));
        assert_eq!(svc.bookmark_count(), 0);

        drop(svc);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn private_storage_persists_nothing_to_disk() {
        let dir = std::env::temp_dir().join(format!("lumen-priv-storage-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let svc = StorageService::open(dir.clone(), true).expect("open private");
        svc.record_visit("https://secret.example/", "Secret");
        assert!(svc.search_history("secret", 10).is_empty());
        assert!(!dir.join("lumen.db").exists());
        drop(svc);
        let _ = fs::remove_dir_all(&dir);
    }
}
