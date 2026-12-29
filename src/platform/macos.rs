use super::{
    BrowserShortcut, ExtensionInfo, PageLifecycleCallbacks, PlatformBackend, SystemAccessibility,
};
use crate::adblock::AdblockService;
use crate::downloads::DownloadId;
use crate::storage::StorageService;
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{
    NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem, NSWindowOrderingMode,
};
use objc2_foundation::NSString;
use serde::Deserialize;
use std::collections::HashSet;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex, Once, OnceLock};
use tao::window::{Theme, Window};
use wry::{WebView, WebViewExtMacOS};

/// macOS platform backend built on cross-platform tao/wry WKWebView primitives.
pub struct MacosBackend;

impl MacosBackend {
    pub fn new() -> Self {
        Self
    }
}

static AUDIO_PLAYING_WEBVIEWS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn audio_playing_set() -> &'static Mutex<HashSet<String>> {
    AUDIO_PLAYING_WEBVIEWS.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Records whether the given WKWebView is currently playing audio.
pub fn set_webview_audio_playing(webview_id: &str, playing: bool) {
    if let Ok(mut guard) = audio_playing_set().lock() {
        if playing {
            guard.insert(webview_id.to_string());
        } else {
            guard.remove(webview_id);
        }
    }
}

/// Installs the standard macOS Application and Edit menus once on the main thread
/// so Cmd+Q, Cmd+H, and standard WKWebView editing (Cmd+C/V/X/A/Z) work.
pub fn install_app_menu() {
    static MENU_ONCE: Once = Once::new();
    MENU_ONCE.call_once(|| {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let main_menu = NSMenu::new(mtm);

        // Application menu
        let app_menu_item = NSMenuItem::new(mtm);
        let app_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Lumen"));
        unsafe {
            let hide = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str("Hide Lumen"),
                Some(sel!(hide:)),
                &NSString::from_str("h"),
            );
            app_menu.addItem(&hide);

            let hide_others = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str("Hide Others"),
                Some(sel!(hideOtherApplications:)),
                &NSString::from_str("h"),
            );
            hide_others.setKeyEquivalentModifierMask(
                NSEventModifierFlags::Command | NSEventModifierFlags::Option,
            );
            app_menu.addItem(&hide_others);

            let show_all = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str("Show All"),
                Some(sel!(unhideAllApplications:)),
                &NSString::from_str(""),
            );
            app_menu.addItem(&show_all);
            app_menu.addItem(&NSMenuItem::separatorItem(mtm));

            let quit = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str("Quit Lumen"),
                Some(sel!(terminate:)),
                &NSString::from_str("q"),
            );
            app_menu.addItem(&quit);
        }
        app_menu_item.setSubmenu(Some(&app_menu));
        main_menu.addItem(&app_menu_item);

        // Edit menu
        let edit_menu_item = NSMenuItem::new(mtm);
        let edit_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Edit"));
        unsafe {
            let undo = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str("Undo"),
                Some(sel!(undo:)),
                &NSString::from_str("z"),
            );
            edit_menu.addItem(&undo);

            let redo = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str("Redo"),
                Some(sel!(redo:)),
                &NSString::from_str("Z"),
            );
            edit_menu.addItem(&redo);
            edit_menu.addItem(&NSMenuItem::separatorItem(mtm));

            let cut = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str("Cut"),
                Some(sel!(cut:)),
                &NSString::from_str("x"),
            );
            edit_menu.addItem(&cut);

            let copy = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str("Copy"),
                Some(sel!(copy:)),
                &NSString::from_str("c"),
            );
            edit_menu.addItem(&copy);

            let paste = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str("Paste"),
                Some(sel!(paste:)),
                &NSString::from_str("v"),
            );
            edit_menu.addItem(&paste);

            let select_all = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str("Select All"),
                Some(sel!(selectAll:)),
                &NSString::from_str("a"),
            );
            edit_menu.addItem(&select_all);
        }
        edit_menu_item.setSubmenu(Some(&edit_menu));
        main_menu.addItem(&edit_menu_item);

        NSApplication::sharedApplication(mtm).setMainMenu(Some(&main_menu));
    });
}

fn read_universal_access_bool(key: &str) -> bool {
    Command::new("defaults")
        .args(["read", "com.apple.universalaccess", key])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| {
            let val = String::from_utf8_lossy(&out.stdout);
            let trimmed = val.trim();
            trimmed == "1" || trimmed.eq_ignore_ascii_case("true")
        })
        .unwrap_or(false)
}

/// Reveals or opens a local file/directory in Finder/macOS default handler.
pub fn open_path_in_shell(path: &Path) {
    let _ = Command::new("open").arg(path).spawn();
}

const SHORTCUT_KEY_HANDLER_JS: &str = r#"(function(){
  if (window.__lumenMacShortcuts) return;
  window.__lumenMacShortcuts = true;
  function isEditable(el) {
    if (!el) return false;
    var tag = (el.tagName || '').toLowerCase();
    return tag === 'input' || tag === 'textarea' || tag === 'select' || el.isContentEditable;
  }
  function postShortcut(name) {
    try {
      if (window.ipc && typeof window.ipc.postMessage === 'function') {
        window.ipc.postMessage(JSON.stringify({ __lumen_shortcut: name }));
      }
    } catch (_) {}
  }
  window.addEventListener('keydown', function(e) {
    var name = null;
    if (e.ctrlKey && !e.metaKey && !e.altKey && e.code === 'Tab') {
      name = e.shiftKey ? 'PrevTab' : 'NextTab';
    } else if (e.metaKey && !e.ctrlKey && !e.altKey) {
      var code = e.code || '';
      var key = (e.key || '').toLowerCase();
      if (!e.shiftKey) {
        if (code === 'KeyL' || key === 'l') name = 'FocusAddressBar';
        else if (code === 'KeyK' || key === 'k') name = 'OpenCommandPalette';
        else if (code === 'KeyR' || key === 'r') name = 'Reload';
        else if (code === 'KeyT' || key === 't') name = 'NewTab';
        else if (code === 'KeyW' || key === 'w') name = 'CloseTab';
        else if (code === 'KeyF' || key === 'f') name = 'FindInPage';
        else if (code === 'Equal' || code === 'NumpadAdd' || key === '+' || key === '=') name = 'ZoomIn';
        else if (code === 'Minus' || code === 'NumpadSubtract' || key === '-') name = 'ZoomOut';
        else if (code === 'Digit0' || code === 'Numpad0') name = 'ZoomReset';
        else if (code === 'KeyP' || key === 'p') name = 'Print';
        else if (code === 'Comma' || key === ',') name = 'OpenSettings';
        else if (code === 'KeyY' || key === 'y') name = 'OpenHistory';
        else if (code === 'KeyJ' || key === 'j') name = 'OpenDownloads';
        else if (code === 'BracketLeft') name = 'Back';
        else if (code === 'BracketRight') name = 'Forward';
        else if (code === 'ArrowLeft' && !isEditable(e.target)) name = 'Back';
        else if (code === 'ArrowRight' && !isEditable(e.target)) name = 'Forward';
        else if (code >= 'Digit1' && code <= 'Digit9') {
          name = 'SelectTab:' + String(parseInt(code.slice(5), 10) - 1);
        }
      } else {
        if (code === 'KeyT' || key === 't') name = 'ReopenClosedTab';
        else if (code === 'KeyS' || key === 's') name = 'CaptureScreenshot';
        else if (code === 'KeyN' || key === 'n') name = 'PrivateWindow';
        else if (code === 'KeyG' || key === 'g') name = 'ToggleProfileWheel';
        else if (code === 'KeyF' || key === 'f') name = 'ToggleFrameOverlay';
        else if (code === 'KeyH' || key === 'h') name = 'OpenHistory';
        else if (code === 'BracketRight') name = 'NextTab';
        else if (code === 'BracketLeft') name = 'PrevTab';
      }
    } else if (e.metaKey && e.altKey && !e.ctrlKey && !e.shiftKey) {
      var acode = e.code || '';
      var akey = (e.key || '').toLowerCase();
      if (acode === 'KeyR' || akey === 'r') name = 'ToggleReaderMode';
      else if (acode === 'KeyD' || akey === 'd') name = 'ToggleForceDark';
    }
    if (name) {
      e.preventDefault();
      e.stopPropagation();
      postShortcut(name);
    }
  }, true);
})();"#;

const PAGE_LIFECYCLE_HOOKS_JS: &str = r#"(function(){
  if (window.__lumenMacPageHooks) return;
  window.__lumenMacPageHooks = true;
  function post(payload) {
    try {
      if (window.ipc && typeof window.ipc.postMessage === 'function') {
        window.ipc.postMessage(JSON.stringify(payload));
      }
    } catch (_) {}
  }

  var lastUrl = location.href;
  function emitUrl() {
    var cur = location.href;
    if (cur === lastUrl) return;
    lastUrl = cur;
    post({ __lumen_page: 'url', url: cur, canGoBack: history.length > 1, canGoForward: false });
  }
  var origPush = history.pushState;
  history.pushState = function() {
    var ret = origPush.apply(this, arguments);
    emitUrl();
    return ret;
  };
  var origReplace = history.replaceState;
  history.replaceState = function() {
    var ret = origReplace.apply(this, arguments);
    emitUrl();
    return ret;
  };
  window.addEventListener('popstate', emitUrl);
  window.addEventListener('hashchange', emitUrl);

  var lastFav = undefined;
  function resolveFavicon() {
    var selectors = [
      'link[rel~="icon"]',
      'link[rel="shortcut icon"]',
      'link[rel="apple-touch-icon"]'
    ];
    for (var i = 0; i < selectors.length; i++) {
      var el = document.querySelector(selectors[i]);
      if (el) {
        var href = el.getAttribute('href');
        if (href) {
          try { return new URL(href, location.href).href; } catch (_) {}
        }
      }
    }
    if (location.protocol === 'http:' || location.protocol === 'https:') {
      return location.origin + '/favicon.ico';
    }
    return null;
  }
  function emitFavicon() {
    var fav = resolveFavicon();
    if (fav === lastFav) return;
    lastFav = fav;
    post({ __lumen_page: 'favicon', favicon: fav });
  }
  document.addEventListener('DOMContentLoaded', function() {
    emitFavicon();
    var head = document.head || document.documentElement;
    if (head && typeof MutationObserver === 'function') {
      var timer = null;
      new MutationObserver(function() {
        if (timer) return;
        timer = setTimeout(function() { timer = null; emitFavicon(); }, 150);
      }).observe(head, { childList: true, subtree: true, attributes: true, attributeFilter: ['href', 'rel'] });
    }
  });
  window.addEventListener('load', emitFavicon);

  function emitFullscreen() {
    var fs = Boolean(document.fullscreenElement || document.webkitFullscreenElement);
    post({ __lumen_page: 'fullscreen', fullscreen: fs });
  }
  document.addEventListener('fullscreenchange', emitFullscreen);
  document.addEventListener('webkitfullscreenchange', emitFullscreen);

  var lastPlaying = false;
  function checkAudio() {
    var playing = false;
    var els = document.querySelectorAll('audio, video');
    for (var i = 0; i < els.length; i++) {
      var el = els[i];
      if (!el.paused && !el.ended && !el.muted && el.volume > 0) {
        playing = true;
        break;
      }
    }
    if (playing !== lastPlaying) {
      lastPlaying = playing;
      post({ __lumen_page: 'audio', playing: playing });
    }
  }
  ['play', 'pause', 'ended', 'emptied', 'volumechange'].forEach(function(ev) {
    document.addEventListener(ev, checkAudio, true);
  });

  function emitFocus() {
    post({ __lumen_page: 'focus' });
  }
  window.addEventListener('pointerdown', emitFocus, true);
  window.addEventListener('focus', emitFocus);
})();"#;

/// Initialization script for UI WebViews (`toolbar.html`, `sidebar.html`, `overlay.html`) on macOS.
pub fn ui_shortcut_init_script() -> &'static str {
    SHORTCUT_KEY_HANDLER_JS
}

/// Initialization script for page WebViews on macOS (shortcuts + SPA URL, favicon, fullscreen, audio hooks).
pub fn page_init_script() -> String {
    format!("{SHORTCUT_KEY_HANDLER_JS}\n{PAGE_LIFECYCLE_HOOKS_JS}")
}

#[derive(Debug, Deserialize)]
struct ShortcutIpcEnvelope {
    __lumen_shortcut: String,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "__lumen_page", rename_all = "snake_case")]
enum PageIpcEnvelope {
    Url {
        url: String,
        #[serde(rename = "canGoBack", default)]
        can_go_back: bool,
        #[serde(rename = "canGoForward", default)]
        can_go_forward: bool,
    },
    Favicon {
        favicon: Option<String>,
    },
    Fullscreen {
        fullscreen: bool,
    },
    Audio {
        playing: bool,
    },
    Focus,
}

/// Parsed IPC message from a macOS page WebView.
#[derive(Debug, PartialEq, Eq)]
pub enum MacosPageIpc {
    Shortcut(BrowserShortcut),
    Url {
        url: String,
        can_go_back: bool,
        can_go_forward: bool,
    },
    Favicon(Option<String>),
    Fullscreen(bool),
    Audio(bool),
    Focus,
}

fn shortcut_from_name(name: &str) -> Option<BrowserShortcut> {
    if let Some(rest) = name.strip_prefix("SelectTab:") {
        let idx = rest.parse::<usize>().ok()?;
        return (idx < 9).then_some(BrowserShortcut::SelectTab(idx));
    }
    match name {
        "FocusAddressBar" => Some(BrowserShortcut::FocusAddressBar),
        "Reload" => Some(BrowserShortcut::Reload),
        "Back" => Some(BrowserShortcut::Back),
        "Forward" => Some(BrowserShortcut::Forward),
        "NewTab" => Some(BrowserShortcut::NewTab),
        "CloseTab" => Some(BrowserShortcut::CloseTab),
        "ReopenClosedTab" => Some(BrowserShortcut::ReopenClosedTab),
        "PrivateWindow" => Some(BrowserShortcut::PrivateWindow),
        "FindInPage" => Some(BrowserShortcut::FindInPage),
        "ZoomIn" => Some(BrowserShortcut::ZoomIn),
        "ZoomOut" => Some(BrowserShortcut::ZoomOut),
        "ZoomReset" => Some(BrowserShortcut::ZoomReset),
        "Print" => Some(BrowserShortcut::Print),
        "OpenSettings" => Some(BrowserShortcut::OpenSettings),
        "OpenHistory" => Some(BrowserShortcut::OpenHistory),
        "OpenDownloads" => Some(BrowserShortcut::OpenDownloads),
        "ToggleProfileWheel" => Some(BrowserShortcut::ToggleProfileWheel),
        "OpenCommandPalette" => Some(BrowserShortcut::OpenCommandPalette),
        "ToggleReaderMode" => Some(BrowserShortcut::ToggleReaderMode),
        "CaptureScreenshot" => Some(BrowserShortcut::CaptureScreenshot),
        "ToggleForceDark" => Some(BrowserShortcut::ToggleForceDark),
        "NextTab" => Some(BrowserShortcut::NextTab),
        "PrevTab" => Some(BrowserShortcut::PrevTab),
        "ToggleFrameOverlay" => Some(BrowserShortcut::ToggleFrameOverlay),
        _ => None,
    }
}

/// Parses a shortcut-only IPC payload from a macOS UI WebView.
pub fn parse_shortcut_ipc(body: &str) -> Option<BrowserShortcut> {
    let env: ShortcutIpcEnvelope = serde_json::from_str(body).ok()?;
    shortcut_from_name(&env.__lumen_shortcut)
}

/// Parses either a shortcut or page lifecycle IPC payload from a macOS page WebView.
pub fn parse_page_ipc(body: &str) -> Option<MacosPageIpc> {
    if let Some(sc) = parse_shortcut_ipc(body) {
        return Some(MacosPageIpc::Shortcut(sc));
    }
    let env: PageIpcEnvelope = serde_json::from_str(body).ok()?;
    Some(match env {
        PageIpcEnvelope::Url {
            url,
            can_go_back,
            can_go_forward,
        } => MacosPageIpc::Url {
            url,
            can_go_back,
            can_go_forward,
        },
        PageIpcEnvelope::Favicon { favicon } => MacosPageIpc::Favicon(favicon),
        PageIpcEnvelope::Fullscreen { fullscreen } => MacosPageIpc::Fullscreen(fullscreen),
        PageIpcEnvelope::Audio { playing } => MacosPageIpc::Audio(playing),
        PageIpcEnvelope::Focus => MacosPageIpc::Focus,
    })
}

impl PlatformBackend for MacosBackend {
    fn configure_window(&self, window: &Window, theme: Theme, reduce_transparency: bool) {
        let _ = reduce_transparency;
        install_app_menu();
        window.set_theme(Some(theme));
    }

    fn update_window_theme(&self, window: &Window, theme: Theme, reduce_transparency: bool) {
        let _ = reduce_transparency;
        window.set_theme(Some(theme));
    }

    fn system_accessibility(&self) -> SystemAccessibility {
        SystemAccessibility {
            reduce_motion: read_universal_access_bool("reduceMotion"),
            reduce_transparency: read_universal_access_bool("reduceTransparency"),
        }
    }

    fn display_refresh_hz(&self, window: &Window) -> u32 {
        window
            .current_monitor()
            .and_then(|m| {
                let size = m.size();
                m.video_modes()
                    .filter(|v| v.size() == size)
                    .map(|v| u32::from(v.refresh_rate()))
                    .max()
                    .or_else(|| m.video_modes().map(|v| u32::from(v.refresh_rate())).max())
            })
            .filter(|&hz| hz > 0)
            .unwrap_or(60)
    }

    fn stop_loading(&self, webview: &WebView) -> Result<(), String> {
        webview
            .evaluate_script("window.stop();")
            .map_err(|e| e.to_string())
    }

    fn bring_to_front(&self, webview: &WebView) {
        let wk = webview.webview();
        if let Some(superview) = unsafe { wk.superview() } {
            superview.addSubview_positioned_relativeTo(&wk, NSWindowOrderingMode::Above, None);
        }
    }

    fn is_playing_audio(&self, webview: &WebView) -> bool {
        audio_playing_set()
            .lock()
            .map(|guard| guard.contains(webview.id()))
            .unwrap_or(false)
    }

    fn supports_request_counting(&self) -> bool {
        false
    }

    fn set_zoom(&self, webview: &WebView, factor: f64) {
        let _ = webview.zoom(factor);
    }

    fn print_page(&self, webview: &WebView) {
        let _ = webview.print();
    }

    fn clear_browsing_data(&self, webview: &WebView) {
        let _ = webview.clear_all_browsing_data();
    }

    fn cancel_download(&self, id: DownloadId) {
        let _ = id;
    }

    fn resolve_permission(&self, req_id: u64, allow: bool) {
        let _ = (req_id, allow);
    }

    fn configure_chrome_webview(&self, webview: &WebView) {
        let _ = webview;
    }

    fn set_low_memory_mode(&self, webview: &WebView, low: bool) {
        let _ = (webview, low);
    }

    fn set_suspended(&self, webview: &WebView, suspended: bool) {
        let _ = (webview, suspended);
    }

    fn trim_process_memory(&self) {}

    fn list_extensions(
        &self,
        webview: &WebView,
        on_done: Box<dyn FnOnce(Result<Vec<ExtensionInfo>, String>) + Send>,
    ) {
        let _ = webview;
        on_done(Ok(Vec::new()));
    }

    fn watch_popup(&self, _webview: &WebView, _on_dismiss: Box<dyn Fn() + Send + Sync>) {}

    fn install_extension(
        &self,
        webview: &WebView,
        folder_path: &str,
        on_done: Box<dyn FnOnce(Result<ExtensionInfo, String>) + Send>,
    ) {
        let _ = (webview, folder_path);
        on_done(Err("Edge extensions require Windows WebView2".to_string()));
    }

    fn set_extension_enabled(
        &self,
        webview: &WebView,
        id: &str,
        enabled: bool,
        on_done: Box<dyn FnOnce(Result<(), String>) + Send>,
    ) {
        let _ = (webview, id, enabled);
        on_done(Err("Edge extensions require Windows WebView2".to_string()));
    }

    fn remove_extension(
        &self,
        webview: &WebView,
        id: &str,
        on_done: Box<dyn FnOnce(Result<(), String>) + Send>,
    ) {
        let _ = (webview, id);
        on_done(Err("Edge extensions require Windows WebView2".to_string()));
    }

    fn install_shortcuts(
        &self,
        webview: &WebView,
        on_shortcut: Box<dyn Fn(BrowserShortcut) + Send + Sync>,
    ) -> Result<(), String> {
        let _ = (webview, on_shortcut);
        Ok(())
    }

    fn install_page_hooks(
        &self,
        webview: &WebView,
        adblock: Arc<AdblockService>,
        storage: Arc<StorageService>,
        on_blocked: Box<dyn Fn() + Send + Sync>,
        callbacks: PageLifecycleCallbacks,
    ) -> Result<(), String> {
        let _ = (webview, adblock, storage, on_blocked, callbacks);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_macos_shortcuts_and_page_ipc() {
        assert_eq!(
            parse_shortcut_ipc(r#"{"__lumen_shortcut":"NewTab"}"#),
            Some(BrowserShortcut::NewTab)
        );
        assert_eq!(
            parse_shortcut_ipc(r#"{"__lumen_shortcut":"SelectTab:2"}"#),
            Some(BrowserShortcut::SelectTab(2))
        );
        assert_eq!(parse_shortcut_ipc(r#"{"__lumen_shortcut":"SelectTab:9"}"#), None);
        assert_eq!(parse_shortcut_ipc(r#"{"type":"ready"}"#), None);

        assert_eq!(
            parse_page_ipc(r#"{"__lumen_page":"url","url":"https://example.com","canGoBack":true,"canGoForward":false}"#),
            Some(MacosPageIpc::Url {
                url: "https://example.com".to_string(),
                can_go_back: true,
                can_go_forward: false,
            })
        );
        assert_eq!(
            parse_page_ipc(r#"{"__lumen_page":"favicon","favicon":"https://example.com/icon.png"}"#),
            Some(MacosPageIpc::Favicon(Some(
                "https://example.com/icon.png".to_string()
            )))
        );
        assert_eq!(
            parse_page_ipc(r#"{"__lumen_page":"fullscreen","fullscreen":true}"#),
            Some(MacosPageIpc::Fullscreen(true))
        );
        assert_eq!(
            parse_page_ipc(r#"{"__lumen_page":"audio","playing":true}"#),
            Some(MacosPageIpc::Audio(true))
        );
        assert_eq!(
            parse_page_ipc(r#"{"__lumen_page":"focus"}"#),
            Some(MacosPageIpc::Focus)
        );
    }
}
