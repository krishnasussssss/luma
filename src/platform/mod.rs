use crate::adblock::AdblockService;
use crate::downloads::{DownloadId, DownloadItem, DownloadStatus};
use crate::storage::StorageService;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tao::window::{Theme, Window};
use wry::WebView;

#[cfg(target_os = "windows")]
mod windows;

/// System-level accessibility preferences that affect UI animations and translucency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemAccessibility {
    pub reduce_motion: bool,
    pub reduce_transparency: bool,
}

/// Global keyboard shortcuts intercepted from WebViews and dispatched to the app loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserShortcut {
    FocusAddressBar,
    Reload,
    Back,
    Forward,
    NewTab,
    CloseTab,
    ReopenClosedTab,
    PrivateWindow,
    BookmarkToggle,
    ToggleBookmarksBar,
    FindInPage,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Print,
    OpenSettings,
    OpenHistory,
    ToggleProfileWheel,
    ToggleExtensions,
    NextTab,
    PrevTab,
    SelectTab(usize),
    ToggleFrameOverlay,
}

#[derive(Debug, Clone)]
pub enum PlatformDownloadEvent {
    Started(DownloadItem),
    Progress {
        id: DownloadId,
        received_bytes: i64,
        total_bytes: i64,
    },
    Finished {
        id: DownloadId,
        status: DownloadStatus,
    },
}

#[derive(Debug, Clone)]
pub struct PermissionPromptRequest {
    pub req_id: u64,
    pub host: String,
    pub kind: String,
}

pub struct PageLifecycleCallbacks {
    pub on_favicon: Box<dyn Fn(Option<String>) + Send + Sync>,
    pub on_audio_changed: Box<dyn Fn(bool) + Send + Sync>,
    pub on_open_in_new_tab: Box<dyn Fn(String) + Send + Sync>,
    pub on_popup_blocked: Box<dyn Fn() + Send + Sync>,
    pub on_fullscreen_changed: Box<dyn Fn(bool) + Send + Sync>,
    pub on_navigation_error: Box<dyn Fn(String, String) + Send + Sync>,
    pub on_process_failed: Box<dyn Fn(String) + Send + Sync>,
    pub on_download_event: Box<dyn Fn(PlatformDownloadEvent) + Send + Sync>,
    pub on_permission_request: Box<dyn Fn(PermissionPromptRequest) + Send + Sync>,
}

/// Platform abstraction for window backdrop, theme, accessibility, and native web engine hooks.
pub trait PlatformBackend {
    fn configure_window(&self, window: &Window, theme: Theme, reduce_transparency: bool);
    fn update_window_theme(&self, window: &Window, theme: Theme, reduce_transparency: bool);
    fn system_accessibility(&self) -> SystemAccessibility;
    fn stop_loading(&self, webview: &WebView) -> Result<(), String>;
    fn bring_to_front(&self, webview: &WebView);
    fn is_playing_audio(&self, webview: &WebView) -> bool;
    fn supports_request_counting(&self) -> bool;
    fn set_zoom(&self, webview: &WebView, factor: f64);
    fn print_page(&self, webview: &WebView);
    fn clear_browsing_data(&self, webview: &WebView);
    fn cancel_download(&self, id: DownloadId);
    fn resolve_permission(&self, req_id: u64, allow: bool);
    fn configure_chrome_webview(&self, webview: &WebView);
    fn set_low_memory_mode(&self, webview: &WebView, low: bool);
    fn set_suspended(&self, webview: &WebView, suspended: bool);
    fn trim_process_memory(&self);

    fn install_shortcuts(
        &self,
        webview: &WebView,
        on_shortcut: Box<dyn Fn(BrowserShortcut) + Send + Sync>,
    ) -> Result<(), String>;

    fn install_page_hooks(
        &self,
        webview: &WebView,
        adblock: Arc<AdblockService>,
        storage: Arc<StorageService>,
        block_popups: Arc<std::sync::atomic::AtomicBool>,
        on_blocked: Box<dyn Fn() + Send + Sync>,
        callbacks: PageLifecycleCallbacks,
    ) -> Result<(), String>;

    fn install_browser_extension(
        &self,
        webview: &WebView,
        folder_path: &Path,
        on_done: Box<dyn FnOnce(Result<(String, bool), String>) + Send>,
    );

    fn set_browser_extension_enabled(&self, webview: &WebView, wv_ext_id: &str, enabled: bool);

    fn remove_browser_extension(&self, webview: &WebView, wv_ext_id: &str);

    fn sync_browser_extensions(
        &self,
        webview: &WebView,
        on_done: Box<dyn FnOnce(Vec<(String, String, bool)>) + Send>,
    );

    fn pick_extension_folder(&self, window: &Window) -> Option<PathBuf>;

    fn pick_extension_archive(&self, window: &Window) -> Option<PathBuf>;
}

pub fn current_backend() -> Box<dyn PlatformBackend> {
    #[cfg(target_os = "windows")]
    {
        Box::new(windows::WindowsBackend::new())
    }
    #[cfg(not(target_os = "windows"))]
    {
        compile_error!("Windows backend is active; macOS backend will be added in Phase 6.")
    }
}
