use crate::adblock::AdblockService;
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
    NextTab,
    PrevTab,
    SelectTab(usize),
    ToggleFrameOverlay,
}

/// Platform abstraction for window backdrop, theme, accessibility, and native web engine hooks.
pub trait PlatformBackend {
    /// Applies OS-specific window styling (vibrancy/Mica, rounded corners, dark frame).
    fn configure_window(&self, window: &Window, theme: Theme, reduce_transparency: bool);

    /// Updates window chrome theme when OS or user theme changes.
    fn update_window_theme(&self, window: &Window, theme: Theme, reduce_transparency: bool);

    /// Reads OS accessibility preferences (reduced motion & reduced transparency).
    fn system_accessibility(&self) -> SystemAccessibility;

    /// Stops any active navigation or resource load in the given page WebView.
    fn stop_loading(&self, webview: &WebView) -> Result<(), String>;

    /// Raises a child WebView above sibling child WebViews without stealing keyboard focus.
    fn bring_to_front(&self, webview: &WebView);

    /// Returns whether a page WebView is currently playing audio.
    fn is_playing_audio(&self, webview: &WebView) -> bool;

    /// Returns whether this platform supports real per-request counting.
    fn supports_request_counting(&self) -> bool;

    /// Installs native accelerator shortcut hooks on a child WebView.
    fn install_shortcuts(
        &self,
        webview: &WebView,
        on_shortcut: Box<dyn Fn(BrowserShortcut) + Send + Sync>,
    ) -> Result<(), String>;

    /// Installs favicon and audio-playing listeners on a page WebView.
    fn install_page_observers(
        &self,
        webview: &WebView,
        on_favicon: Box<dyn Fn(Option<String>) + Send + Sync>,
        on_audio_changed: Box<dyn Fn(bool) + Send + Sync>,
    ) -> Result<(), String>;

    /// Installs per-request ad blocking and document-start scriptlet/cosmetic injection on a page WebView.
    fn install_adblock_hooks(
        &self,
        webview: &WebView,
        adblock: Arc<AdblockService>,
        on_blocked: Box<dyn Fn() + Send + Sync>,
    ) -> Result<(), String>;
}

/// Returns the active platform backend for the current OS.
pub fn current_backend() -> Box<dyn PlatformBackend> {
    #[cfg(target_os = "windows")]
    {
        Box::new(windows::WindowsBackend)
    }
    #[cfg(not(target_os = "windows"))]
    {
        compile_error!("Windows backend is active; macOS backend will be added in Phase 6.")
    }
}
