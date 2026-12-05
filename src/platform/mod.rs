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

    /// Installs native accelerator shortcut hooks on a child WebView.
    fn install_shortcuts(
        &self,
        webview: &WebView,
        on_shortcut: Box<dyn Fn(BrowserShortcut) + Send + Sync>,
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
        compile_error!("Phase 1 targets Windows first; macOS backend will be added in Phase 6.")
    }
}
