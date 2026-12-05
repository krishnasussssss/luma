use serde::Serialize;
use std::path::PathBuf;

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
}

pub struct DownloadManager {
    items: Vec<DownloadItem>,
}

impl DownloadManager {
    pub fn new() -> Self {
        Self { items: Vec::new() }
    }

    pub fn add_or_update(&mut self, item: DownloadItem) {
        if let Some(existing) = self.items.iter_mut().find(|d| d.id == item.id) {
            *existing = item;
        } else {
            self.items.insert(0, item);
            if self.items.len() > 40 {
                self.items.truncate(40);
            }
        }
    }

    pub fn update_progress(&mut self, id: DownloadId, received_bytes: i64, total_bytes: i64) {
        if let Some(item) = self.items.iter_mut().find(|d| d.id == id) {
            item.received_bytes = received_bytes;
            if total_bytes > 0 {
                item.total_bytes = total_bytes;
            }
        }
    }

    pub fn update_status(&mut self, id: DownloadId, status: DownloadStatus) {
        if let Some(item) = self.items.iter_mut().find(|d| d.id == id) {
            item.status = status;
        }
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
