use crate::adblock_resources::encode_base64;
use serde::Serialize;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub type DownloadId = u64;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStatus {
    InProgress,
    Completed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadItem {
    pub id: DownloadId,
    pub filename: String,
    pub url: String,
    pub path: String,
    pub received_bytes: i64,
    pub total_bytes: i64,
    pub status: DownloadStatus,
    pub created_at: i64,
}

pub struct DownloadManager {
    items: Vec<DownloadItem>,
}

impl DownloadManager {
    pub fn load(mut items: Vec<DownloadItem>) -> Self {
        items.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id)));
        items.truncate(100);
        Self { items }
    }

    pub fn add_or_update(&mut self, item: DownloadItem) -> Option<DownloadItem> {
        if let Some(existing) = self.items.iter_mut().find(|d| d.id == item.id) {
            *existing = item.clone();
            return Some(existing.clone());
        }
        self.items.insert(0, item.clone());
        if self.items.len() > 100 {
            self.items.truncate(100);
        }
        Some(item)
    }

    pub fn update_progress(
        &mut self,
        id: DownloadId,
        received_bytes: i64,
        total_bytes: i64,
    ) -> Option<DownloadItem> {
        let item = self.items.iter_mut().find(|d| d.id == id)?;
        item.received_bytes = received_bytes;
        if total_bytes > 0 {
            item.total_bytes = total_bytes;
        }
        Some(item.clone())
    }

    pub fn update_status(&mut self, id: DownloadId, status: DownloadStatus) -> Option<DownloadItem> {
        let item = self.items.iter_mut().find(|d| d.id == id)?;
        item.status = status;
        Some(item.clone())
    }

    pub fn get(&self, id: DownloadId) -> Option<&DownloadItem> {
        self.items.iter().find(|d| d.id == id)
    }

    pub fn remove(&mut self, id: DownloadId) -> Option<DownloadItem> {
        let pos = self.items.iter().position(|d| d.id == id)?;
        Some(self.items.remove(pos))
    }

    pub fn items(&self) -> &[DownloadItem] {
        &self.items
    }

    pub fn has_active(&self) -> bool {
        self.items
            .iter()
            .any(|d| d.status == DownloadStatus::InProgress)
    }
}

pub fn now_epoch_i64() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn default_download_dir() -> PathBuf {
    dirs::download_dir().unwrap_or_else(|| {
        dirs::home_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Downloads")
    })
}

pub fn reveal_in_folder(path: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer.exe")
            .arg(format!("/select,{path}"))
            .spawn();
    }
}

pub fn media_kind_and_mime(filename: &str) -> (&'static str, &'static str, &'static str) {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let (kind, mime): (&'static str, &'static str) = match ext.as_str() {
        "png" => ("image", "image/png"),
        "jpg" | "jpeg" => ("image", "image/jpeg"),
        "webp" => ("image", "image/webp"),
        "gif" => ("image", "image/gif"),
        "svg" => ("image", "image/svg+xml"),
        "bmp" => ("image", "image/bmp"),
        "ico" => ("image", "image/x-icon"),
        "avif" => ("image", "image/avif"),
        "mp4" | "m4v" => ("video", "video/mp4"),
        "webm" => ("video", "video/webm"),
        "mov" => ("video", "video/quicktime"),
        "mkv" => ("video", "video/x-matroska"),
        "ogv" => ("video", "video/ogg"),
        "mp3" => ("audio", "audio/mpeg"),
        "wav" => ("audio", "audio/wav"),
        "flac" => ("audio", "audio/flac"),
        "m4a" | "aac" => ("audio", "audio/mp4"),
        "ogg" | "opus" => ("audio", "audio/ogg"),
        "pdf" => ("pdf", "application/pdf"),
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "crx" => ("archive", "application/zip"),
        "exe" | "msi" => ("executable", "application/octet-stream"),
        "txt" | "md" | "json" | "csv" | "log" | "rs" | "js" | "ts" | "html" | "css" | "xml" => {
            ("document", "text/plain; charset=utf-8")
        }
        _ => ("file", "application/octet-stream"),
    };

    let ext_label = match ext.as_str() {
        "png" => "PNG",
        "jpg" | "jpeg" => "JPEG",
        "webp" => "WEBP",
        "gif" => "GIF",
        "svg" => "SVG",
        "bmp" => "BMP",
        "ico" => "ICO",
        "avif" => "AVIF",
        "mp4" => "MP4",
        "m4v" => "M4V",
        "webm" => "WEBM",
        "mov" => "MOV",
        "mkv" => "MKV",
        "ogv" => "OGV",
        "mp3" => "MP3",
        "wav" => "WAV",
        "flac" => "FLAC",
        "m4a" => "M4A",
        "aac" => "AAC",
        "ogg" => "OGG",
        "opus" => "OPUS",
        "pdf" => "PDF",
        "zip" => "ZIP",
        "7z" => "7Z",
        "rar" => "RAR",
        "tar" => "TAR",
        "gz" => "GZ",
        "crx" => "CRX",
        "exe" => "EXE",
        "msi" => "MSI",
        "txt" => "TXT",
        "md" => "MD",
        "json" => "JSON",
        "csv" => "CSV",
        "html" => "HTML",
        _ => "FILE",
    };

    (kind, mime, ext_label)
}

/// Extracts an embedded ID3v2 APIC cover image from an MP3 file if present.
pub fn extract_mp3_cover_data_url(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut header = [0u8; 10];
    file.read_exact(&mut header).ok()?;
    if &header[0..3] != b"ID3" {
        return None;
    }
    let version = header[3];
    if version < 3 || version > 4 {
        return None;
    }
    let tag_size = (((header[6] & 0x7F) as usize) << 21)
        | (((header[7] & 0x7F) as usize) << 14)
        | (((header[8] & 0x7F) as usize) << 7)
        | ((header[9] & 0x7F) as usize);
    let capped = tag_size.min(8 * 1024 * 1024);
    let mut body = vec![0u8; capped];
    file.read_exact(&mut body).ok()?;

    let mut pos = 0usize;
    while pos + 10 <= body.len() {
        let frame_id = &body[pos..pos + 4];
        if frame_id == [0, 0, 0, 0] {
            break;
        }
        let fsize = if version == 4 {
            (((body[pos + 4] & 0x7F) as usize) << 21)
                | (((body[pos + 5] & 0x7F) as usize) << 14)
                | (((body[pos + 6] & 0x7F) as usize) << 7)
                | ((body[pos + 7] & 0x7F) as usize)
        } else {
            u32::from_be_bytes([body[pos + 4], body[pos + 5], body[pos + 6], body[pos + 7]])
                as usize
        };
        pos += 10;
        if fsize == 0 || pos + fsize > body.len() {
            break;
        }
        if frame_id == b"APIC" && fsize > 4 {
            let frame = &body[pos..pos + fsize];
            let enc = frame[0];
            let rest = &frame[1..];
            let mime_end = rest.iter().position(|&b| b == 0)?;
            let mime_raw = std::str::from_utf8(&rest[..mime_end]).unwrap_or("image/jpeg");
            let mime = if mime_raw.starts_with("image/") {
                mime_raw
            } else {
                "image/jpeg"
            };
            let after_mime = &rest[mime_end + 1..];
            if after_mime.is_empty() {
                return None;
            }
            let after_type = &after_mime[1..];
            let desc_end = if enc == 1 || enc == 2 {
                let mut i = 0;
                let mut found = None;
                while i + 1 < after_type.len() {
                    if after_type[i] == 0 && after_type[i + 1] == 0 {
                        found = Some(i + 2);
                        break;
                    }
                    i += 2;
                }
                found?
            } else {
                after_type.iter().position(|&b| b == 0)? + 1
            };
            let img_bytes = &after_type[desc_end..];
            if !img_bytes.is_empty() && img_bytes.len() <= 6 * 1024 * 1024 {
                let b64 = encode_base64(img_bytes);
                return Some(format!("data:{mime};base64,{b64}"));
            }
            return None;
        }
        pos += fsize;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downloads_manager_orders_updates_and_removes() {
        let mut mgr = DownloadManager::load(vec![DownloadItem {
            id: 1,
            filename: "old.png".to_string(),
            url: "https://example.com/old.png".to_string(),
            path: "C:\\old.png".to_string(),
            received_bytes: 100,
            total_bytes: 100,
            status: DownloadStatus::Completed,
            created_at: 10,
        }]);
        mgr.add_or_update(DownloadItem {
            id: 2,
            filename: "clip.mp4".to_string(),
            url: "https://example.com/clip.mp4".to_string(),
            path: "C:\\clip.mp4".to_string(),
            received_bytes: 50,
            total_bytes: 200,
            status: DownloadStatus::InProgress,
            created_at: 20,
        });
        assert!(mgr.has_active());
        assert_eq!(mgr.items()[0].id, 2);
        mgr.update_progress(2, 200, 200);
        mgr.update_status(2, DownloadStatus::Completed);
        assert!(!mgr.has_active());
        assert!(mgr.remove(1).is_some());
        assert_eq!(mgr.items().len(), 1);
    }

    #[test]
    fn resolves_media_kinds_and_mimes() {
        assert_eq!(media_kind_and_mime("movie.mp4"), ("video", "video/mp4", "MP4"));
        assert_eq!(media_kind_and_mime("cover.webp"), ("image", "image/webp", "WEBP"));
        assert_eq!(media_kind_and_mime("song.mp3"), ("audio", "audio/mpeg", "MP3"));
        assert_eq!(media_kind_and_mime("spec.pdf"), ("pdf", "application/pdf", "PDF"));
    }
}
