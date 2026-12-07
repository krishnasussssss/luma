use crate::adblock::{AdblockService, FILTER_LISTS, host_from_url};
use crate::downloads::{DownloadManager, DownloadStatus, reveal_in_folder};
use crate::extensions::{ExtensionStore, InstalledExtensionRecord, DiscoveredBrowserExt, download_webstore_crx};
use crate::platform::{
    BrowserShortcut, PageLifecycleCallbacks, PermissionPromptRequest, PlatformBackend,
    PlatformDownloadEvent, SystemAccessibility, current_backend,
};
use crate::profiles::ProfileManager;
use crate::storage::{BrowserSettings, SavedSessionTab, StorageService, ThemePreference};
use crate::tabs::{CloseResult, Tab, TabId, TabManager};
use crate::ui_bridge::{
    ContextMenuPayload, ExtensionCardPayload, ExtensionsPanelPayload, FindBarPayload,
    FrameStatsPayload, OverlayState, PermissionPromptPayload, ProfileCardPayload,
    ProfileTransitionPayload, ProfileWheelPayload, ShieldListInfo, ShieldPanelPayload,
    SidebarState, SuggestionItem, TabSnapshot, ToolbarState, UiCommand, WindowAction,
    parse_ui_command,
};
use crate::url_util::{
    INTERNAL_HISTORY_URL, INTERNAL_NEWTAB_URL, INTERNAL_SETTINGS_URL, SearchEngine,
    resolve_omnibox_input,
};
use crate::youtube;
use serde::Deserialize;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Fullscreen, Icon, Theme, Window, WindowBuilder};
use url::Url;
use wry::http::{HeaderValue, Method, Request, Response, header::CONTENT_TYPE};
use wry::{PageLoadEvent, Rect, Theme as WryTheme, WebContext, WebView, WebViewBuilder};

#[cfg(target_os = "windows")]
use tao::platform::windows::WindowBuilderExtWindows;
#[cfg(target_os = "windows")]
use wry::{WebViewBuilderExtWindows, WebViewExtWindows};

const TOOLBAR_HTML: &str = include_str!("assets/toolbar.html");
const SIDEBAR_HTML: &str = include_str!("assets/sidebar.html");
const OVERLAY_HTML: &str = include_str!("assets/overlay.html");
const NEWTAB_HTML: &str = include_str!("assets/newtab.html");
const ADBLOCK_TEST_HTML: &str = include_str!("assets/adblock_test.html");
const SETTINGS_HTML: &str = include_str!("assets/settings.html");
const HISTORY_HTML: &str = include_str!("assets/history.html");
const LUMEN_ICON_RGBA: &[u8] = include_bytes!("assets/lumen-icon-64.rgba");
const LUMEN_ICON_PNG: &[u8] = include_bytes!("assets/lumen-icon.png");
const LUMEN_ICON_ICO: &[u8] = include_bytes!("assets/lumen.ico");

#[cfg(target_os = "windows")]
const LOW_RESOURCE_BROWSER_ARGS: &str = "\
--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,msEdgeShoppingAssist,msEdgeSidebarV2,Translate,OptimizationHints \
--disable-background-networking \
--disable-component-update \
--disable-domain-reliability \
--disable-breakpad \
--no-pings";

const TOOLBAR_BASE_HEIGHT_LOGICAL: f64 = 48.0;
const BOOKMARKS_BAR_HEIGHT_LOGICAL: f64 = 28.0;
const SIDEBAR_COLLAPSED_LOGICAL: f64 = 56.0;
const SIDEBAR_EXPANDED_LOGICAL: f64 = 244.0;

fn toolbar_height_logical(show_bookmarks_bar: bool) -> f64 {
    if show_bookmarks_bar {
        TOOLBAR_BASE_HEIGHT_LOGICAL + BOOKMARKS_BAR_HEIGHT_LOGICAL
    } else {
        TOOLBAR_BASE_HEIGHT_LOGICAL
    }
}

const PROBE_DIRTY_AND_SCROLL_JS: &str = r#"(function(){
  var dirty = false;
  var fields = document.querySelectorAll('input, textarea, select');
  for (var i = 0; i < fields.length; i++) {
    var el = fields[i];
    if (el.type === 'hidden' || el.disabled) continue;
    if (el.tagName === 'SELECT') {
      if (el.selectedIndex > 0) { dirty = true; break; }
    } else if (el.type === 'checkbox' || el.type === 'radio') {
      if (el.checked !== el.defaultChecked) { dirty = true; break; }
    } else if ((el.value || '') !== (el.defaultValue || '') && el.value.trim().length > 0) {
      dirty = true; break;
    }
  }
  return { dirty: dirty, x: window.scrollX || 0, y: window.scrollY || 0 };
})()"#;

const COLLECT_CLASSES_IDS_JS: &str = r#"(function(){
  var classes = new Set();
  var ids = new Set();
  var els = document.querySelectorAll('[class],[id]');
  for (var i = 0; i < els.length && i < 1500; i++) {
    var el = els[i];
    if (el.id) ids.add(el.id);
    if (el.classList) {
      for (var j = 0; j < el.classList.length; j++) {
        classes.add(el.classList[j]);
        if (classes.size >= 500) break;
      }
    }
  }
  return { classes: Array.from(classes), ids: Array.from(ids) };
})()"#;

#[derive(Debug)]
enum AppEvent {
    Ui(UiCommand),
    PageLoad {
        profile_id: String,
        tab_id: TabId,
        started: bool,
        url: String,
    },
    TitleChanged {
        profile_id: String,
        tab_id: TabId,
        title: String,
    },
    FaviconChanged {
        profile_id: String,
        tab_id: TabId,
        favicon: Option<String>,
    },
    AudioChanged {
        profile_id: String,
        tab_id: TabId,
        playing: bool,
    },
    OpenInNewTab {
        url: String,
    },
    PopupBlocked,
    FullscreenChanged {
        profile_id: String,
        tab_id: TabId,
        fullscreen: bool,
    },
    NavigationError {
        profile_id: String,
        tab_id: TabId,
        url: String,
        error: String,
    },
    ProcessFailed {
        profile_id: String,
        tab_id: TabId,
        reason: String,
    },
    DownloadEvent(PlatformDownloadEvent),
    PermissionRequest(PermissionPromptRequest),
    SettingsUpdated(BrowserSettings),
    ClearBrowsingData,
    SwitchProfile {
        id: String,
    },
    DeleteProfileRuntime {
        id: String,
    },
    ProfilesChanged,
    ProfileTransitionEnd {
        seq: u64,
    },
    ProfileTransitionCleanup {
        seq: u64,
    },
    OnlineSuggestions {
        seq: u64,
        terms: Vec<String>,
    },
    Shortcut(BrowserShortcut),
    AdBlocked {
        profile_id: String,
        tab_id: TabId,
    },
    AdblockUpdated,
    CosmeticProbeResult {
        profile_id: String,
        tab_id: TabId,
        url: String,
        raw_json: String,
    },
    YoutubeLogProbeResult {
        profile_id: String,
        tab_id: TabId,
        raw_json: String,
    },
    SleepTick,
    SleepProbeResult {
        profile_id: String,
        tab_id: TabId,
        raw_json: String,
    },
    ExtensionAttachResult {
        profile_id: String,
        local_id: String,
        target_enabled: bool,
        announce: bool,
        res: Result<(String, bool), String>,
    },
    ExtensionRuntimeSynced {
        profile_id: String,
        list: Vec<(String, String, bool)>,
    },
    ExtensionDownloaded {
        profile_id: String,
        slug_hint: String,
        res: Result<Vec<u8>, String>,
    },
}

#[derive(Deserialize)]
struct SleepProbe {
    dirty: bool,
    x: f64,
    y: f64,
}

#[derive(Deserialize)]
struct CosmeticProbe {
    classes: Vec<String>,
    ids: Vec<String>,
}

struct AppUiState {
    sidebar_hovered: bool,
    context_menu: Option<ContextMenuPayload>,
    suggestions: Option<Vec<SuggestionItem>>,
    shield_panel_open: bool,
    downloads_panel_open: bool,
    find_bar_visible: bool,
    permission_queue: VecDeque<PermissionPromptPayload>,
    profile_wheel_open: bool,
    extensions_panel_open: bool,
    ext_busy: bool,
    ext_status_msg: Option<String>,
    ext_error_msg: Option<String>,
    profile_transition: Option<ProfileTransitionPayload>,
    profile_transition_fading: bool,
    address_bar_focused: bool,
    transition_seq: u64,
    is_fullscreen: bool,
    frame_hud_visible: bool,
    frame_samples: VecDeque<f64>,
    online_sug_seq: u64,
    online_sug_query: String,
    online_sug_terms: Vec<String>,
    last_toolbar_json: std::cell::RefCell<String>,
    last_sidebar_json: std::cell::RefCell<String>,
    last_overlay_json: std::cell::RefCell<String>,
}

impl AppUiState {
    fn new() -> Self {
        Self {
            sidebar_hovered: false,
            context_menu: None,
            suggestions: None,
            shield_panel_open: false,
            downloads_panel_open: false,
            find_bar_visible: false,
            permission_queue: VecDeque::new(),
            profile_wheel_open: false,
            extensions_panel_open: false,
            ext_busy: false,
            ext_status_msg: None,
            ext_error_msg: None,
            profile_transition: None,
            profile_transition_fading: false,
            address_bar_focused: false,
            transition_seq: 0,
            is_fullscreen: false,
            frame_hud_visible: false,
            frame_samples: VecDeque::with_capacity(240),
            online_sug_seq: 0,
            online_sug_query: String::new(),
            online_sug_terms: Vec::new(),
            last_toolbar_json: std::cell::RefCell::new(String::new()),
            last_sidebar_json: std::cell::RefCell::new(String::new()),
            last_overlay_json: std::cell::RefCell::new(String::new()),
        }
    }

    fn is_sidebar_expanded(&self, tabs: &TabManager) -> bool {
        !self.is_fullscreen
            && (self.sidebar_hovered || tabs.active_tab().is_new_tab() || self.context_menu.is_some())
    }

    fn push_samples(&mut self, samples: Vec<f64>) {
        for s in samples {
            if s.is_finite() && s > 0.4 && s < 120.0 {
                if self.frame_samples.len() >= 240 {
                    self.frame_samples.pop_front();
                }
                self.frame_samples.push_back(s);
            }
        }
    }

    fn frame_stats(&self) -> FrameStatsPayload {
        if self.frame_samples.is_empty() {
            return FrameStatsPayload {
                visible: self.frame_hud_visible,
                avg_ms: 0.0,
                p95_ms: 0.0,
                max_ms: 0.0,
                fps: 0.0,
                under_budget_pct: 100.0,
                sample_count: 0,
                recent_ms: Vec::new(),
            };
        }
        let mut sorted: Vec<f64> = self.frame_samples.iter().copied().collect();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let sum: f64 = sorted.iter().sum();
        let avg_ms = sum / sorted.len() as f64;
        let p95_idx = ((sorted.len() as f64 * 0.95).ceil() as usize)
            .saturating_sub(1)
            .min(sorted.len() - 1);
        let p95_ms = sorted[p95_idx];
        let max_ms = *sorted.last().unwrap_or(&0.0);
        let under = sorted.iter().filter(|&&v| v <= 16.75).count();
        let under_budget_pct = (under as f64 / sorted.len() as f64) * 100.0;
        let recent_start = self.frame_samples.len().saturating_sub(28);
        let recent_ms = self.frame_samples.iter().skip(recent_start).copied().collect();

        FrameStatsPayload {
            visible: self.frame_hud_visible,
            avg_ms,
            p95_ms,
            max_ms,
            fps: if avg_ms > 0.0 { 1000.0 / avg_ms } else { 0.0 },
            under_budget_pct,
            sample_count: sorted.len(),
            recent_ms,
        }
    }

    fn has_modal_overlay(&self) -> bool {
        self.context_menu.is_some()
            || self.shield_panel_open
            || self.downloads_panel_open
            || !self.permission_queue.is_empty()
            || self.profile_wheel_open
            || self.extensions_panel_open
            || self.profile_transition.is_some()
            || self.profile_transition_fading
            || self.suggestions.as_ref().is_some_and(|s| !s.is_empty())
    }

    fn needs_overlay_visible(&self) -> bool {
        self.has_modal_overlay() || self.find_bar_visible || self.frame_hud_visible
    }
}

struct ProfileRuntime {
    storage: Arc<StorageService>,
    extensions: ExtensionStore,
    settings: BrowserSettings,
    block_popups: Arc<AtomicBool>,
    tabs: TabManager,
}

struct BrowserEnv {
    is_private: bool,
    profiles: Arc<Mutex<ProfileManager>>,
    active_profile_id: String,
    inactive_profiles: HashMap<String, ProfileRuntime>,
    storage: Arc<StorageService>,
    extensions: ExtensionStore,
    extensions_hydrated: HashSet<String>,
    discovered_extensions: Vec<DiscoveredBrowserExt>,
    settings: BrowserSettings,
    block_popups: Arc<AtomicBool>,
    downloads: DownloadManager,
    adblock: Arc<AdblockService>,
    proxy: EventLoopProxy<AppEvent>,
}

impl BrowserEnv {
    fn is_effective_private(&self) -> bool {
        if self.is_private {
            return true;
        }
        self.profiles
            .lock()
            .ok()
            .and_then(|g| g.get(&self.active_profile_id).map(|p| p.is_incognito))
            .unwrap_or(false)
    }

    fn active_profile_webview_name(&self) -> Option<String> {
        if self.is_private {
            return None;
        }
        self.profiles
            .lock()
            .ok()
            .and_then(|g| g.get(&self.active_profile_id).and_then(|p| p.webview_profile_name()))
    }

    fn active_profile_display_name(&self) -> Option<String> {
        if self.is_private {
            return Some("Private".to_string());
        }
        self.profiles.lock().ok().and_then(|g| {
            let p = g.get(&self.active_profile_id)?;
            if p.is_default {
                None
            } else {
                Some(p.name.clone())
            }
        })
    }

    fn tabs_for_profile_mut<'a>(
        &'a mut self,
        profile_id: &str,
        active_tabs: &'a mut TabManager,
    ) -> Option<&'a mut TabManager> {
        if profile_id == self.active_profile_id {
            Some(active_tabs)
        } else {
            self.inactive_profiles
                .get_mut(profile_id)
                .map(|r| &mut r.tabs)
        }
    }
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let is_private = std::env::args().any(|a| a == "--private");
    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let platform = current_backend();

    let profiles_mgr = ProfileManager::load(app_data_root());
    let active_profile = profiles_mgr.active_profile().clone();
    let active_profile_id = active_profile.id.clone();
    let profiles = Arc::new(Mutex::new(profiles_mgr));

    let effective_private = is_private || active_profile.is_incognito;
    let profile_dir = active_profile.storage_dir(&app_data_root());
    let storage = Arc::new(StorageService::open(profile_dir, effective_private)?);
    let settings = storage.load_settings();
    let block_popups = Arc::new(AtomicBool::new(settings.block_popups));

    let adblock = Arc::new(AdblockService::new(adblock_data_dir()));
    let adb_proxy = proxy.clone();
    adblock.start_background_tasks(Arc::new(move || {
        let _ = adb_proxy.send_event(AppEvent::AdblockUpdated);
    }));

    let mut window_builder = WindowBuilder::new()
        .with_title(if is_private { "Lumen (Private)" } else { "Lumen" })
        .with_window_icon(load_app_icon())
        .with_inner_size(LogicalSize::new(1200.0, 780.0))
        .with_min_inner_size(LogicalSize::new(640.0, 420.0))
        .with_decorations(false)
        .with_transparent(true);

    #[cfg(target_os = "windows")]
    {
        window_builder = window_builder.with_undecorated_shadow(true);
    }

    let window = window_builder.build(&event_loop)?;
    let mut os_theme = window.theme();
    let mut current_theme = resolve_effective_theme(os_theme, &settings.theme, effective_private);
    let accessibility = resolve_accessibility(platform.as_ref(), &settings);
    platform.configure_window(&window, current_theme, accessibility.reduce_transparency);

    let data_dir = webview_data_dir();
    let mut web_context = WebContext::new(Some(data_dir));

    let mut tabs = TabManager::new(INTERNAL_NEWTAB_URL.to_string());
    if !effective_private && settings.restore_session {
        let saved = storage.load_session();
        if !saved.is_empty() {
            tabs.restore_session_tabs(&saved);
        }
    }
    let startup_urls = collect_startup_urls();
    if !startup_urls.is_empty() {
        if tabs.tabs().len() == 1 && tabs.active_tab().is_new_tab() {
            tabs = TabManager::new(startup_urls[0].clone());
            for extra in startup_urls.iter().skip(1) {
                let _ = tabs.new_tab(extra.clone(), true);
            }
        } else {
            for u in startup_urls {
                let _ = tabs.new_tab(u, true);
            }
        }
    }

    let extensions = ExtensionStore::load(app_data_root(), &active_profile_id);
    let mut env = BrowserEnv {
        is_private,
        profiles,
        active_profile_id,
        inactive_profiles: HashMap::new(),
        storage,
        extensions,
        extensions_hydrated: HashSet::new(),
        discovered_extensions: Vec::new(),
        settings,
        block_popups,
        downloads: DownloadManager::new(),
        adblock,
        proxy: proxy.clone(),
    };

    let mut ui_state = AppUiState::new();
    let initial_expanded = ui_state.is_sidebar_expanded(&tabs);
    let show_bm = env.settings.show_bookmarks_bar;

    let toolbar_wv = build_ui_webview(
        &window,
        &mut web_context,
        TOOLBAR_HTML,
        toolbar_rect(&window, show_bm),
        &proxy,
        platform.as_ref(),
    )?;

    let active_id = tabs.active_id();
    let initial_url = tabs.active_tab().url.clone();
    let page_wv = create_page_webview(
        &window,
        &mut web_context,
        active_id,
        &initial_url,
        page_rect(&window, show_bm, false),
        current_theme,
        &env,
        platform.as_ref(),
    )?;
    tabs.active_tab_mut().webview = Some(page_wv);
    ensure_profile_extensions_loaded(tabs.active_tab().webview.as_ref(), &mut env, platform.as_ref());

    let sidebar_wv = build_ui_webview(
        &window,
        &mut web_context,
        SIDEBAR_HTML,
        sidebar_rect(&window, initial_expanded, show_bm),
        &proxy,
        platform.as_ref(),
    )?;

    let overlay_wv = build_ui_webview(
        &window,
        &mut web_context,
        OVERLAY_HTML,
        overlay_modal_rect(&window, show_bm),
        &proxy,
        platform.as_ref(),
    )?;
    let _ = overlay_wv.set_visible(false);

    let sleep_proxy = proxy.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(60));
            if sleep_proxy.send_event(AppEvent::SleepTick).is_err() {
                break;
            }
        }
    });

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                persist_session(&env, &tabs);
                *control_flow = ControlFlow::Exit;
            }
            Event::WindowEvent {
                event: WindowEvent::Resized(size),
                ..
            } => {
                if size.width == 0 || size.height == 0 {
                    platform.trim_process_memory();
                    return;
                }
                sync_all_bounds(
                    &window,
                    &tabs,
                    &ui_state,
                    &env.settings,
                    &toolbar_wv,
                    &sidebar_wv,
                    &overlay_wv,
                    platform.as_ref(),
                );
                push_all_ui(
                    &window,
                    &tabs,
                    &ui_state,
                    &env,
                    &toolbar_wv,
                    &sidebar_wv,
                    &overlay_wv,
                    current_theme,
                    platform.as_ref(),
                );
            }
            Event::WindowEvent {
                event: WindowEvent::ThemeChanged(new_theme),
                ..
            } => {
                os_theme = new_theme;
                current_theme = resolve_effective_theme(os_theme, &env.settings.theme, env.is_effective_private());
                let acc = resolve_accessibility(platform.as_ref(), &env.settings);
                platform.update_window_theme(&window, current_theme, acc.reduce_transparency);
                #[cfg(target_os = "windows")]
                for tab in tabs.tabs() {
                    if let Some(wv) = tab.webview.as_ref() {
                        let _ = wv.set_theme(to_wry_theme(current_theme));
                    }
                }
                push_all_ui(
                    &window,
                    &tabs,
                    &ui_state,
                    &env,
                    &toolbar_wv,
                    &sidebar_wv,
                    &overlay_wv,
                    current_theme,
                    platform.as_ref(),
                );
            }
            Event::UserEvent(app_event) => match app_event {
                AppEvent::Ui(cmd) => {
                    handle_ui_command(
                        cmd,
                        &window,
                        &mut web_context,
                        &mut tabs,
                        &mut ui_state,
                        &mut env,
                        &toolbar_wv,
                        &sidebar_wv,
                        &overlay_wv,
                        current_theme,
                        platform.as_ref(),
                        control_flow,
                    );
                }
                AppEvent::PageLoad {
                    profile_id,
                    tab_id,
                    started,
                    url,
                } => {
                    if profile_id != env.active_profile_id {
                        if let Some(target_tabs) = env.tabs_for_profile_mut(&profile_id, &mut tabs) {
                            if let Some(tab) = target_tabs.tab_mut(tab_id) {
                                tab.is_loading = started;
                                if !url.is_empty()
                                    && !url.starts_with("data:")
                                    && !(url == "about:blank" && tab.url != "about:blank")
                                {
                                    tab.url = url;
                                }
                            }
                        }
                        return;
                    }

                    let mut restore_scroll: Option<(f64, f64)> = None;
                    let mut run_generic_cosmetic = false;
                    let mut finished_url = String::new();
                    let mut finished_title = String::new();
                    let mut apply_zoom: Option<f64> = None;

                    if let Some(tab) = tabs.tab_mut(tab_id) {
                        tab.is_loading = started;
                        if started && !url.is_empty() && tab.url != url {
                            tab.blocked_count = 0;
                            tab.youtube_logs.clear();
                        }
                        if !url.is_empty()
                            && !url.starts_with("data:")
                            && !(url == "about:blank" && tab.url != "about:blank")
                        {
                            tab.url = url.clone();
                        }
                        if let Some(wv) = tab.webview.as_ref() {
                            tab.can_go_back = wv.can_go_back().unwrap_or(false);
                            tab.can_go_forward = wv.can_go_forward().unwrap_or(false);
                        }
                        if !started {
                            let host = host_from_url(&tab.url);
                            let target_zoom = env.storage.get_site_zoom(&host).unwrap_or(1.0);
                            if (tab.zoom_factor - target_zoom).abs() > 0.01 {
                                tab.zoom_factor = target_zoom;
                            }
                            apply_zoom = Some(tab.zoom_factor);

                            if tab.scroll_x != 0.0 || tab.scroll_y != 0.0 {
                                restore_scroll = Some((tab.scroll_x, tab.scroll_y));
                                tab.scroll_x = 0.0;
                                tab.scroll_y = 0.0;
                            }
                            if !tab.is_new_tab() {
                                run_generic_cosmetic = true;
                                finished_url = tab.url.clone();
                                finished_title = tab.title.clone();
                            }
                        }
                    }

                    if let Some(factor) = apply_zoom {
                        if let Some(wv) = tabs.tab(tab_id).and_then(|t| t.webview.as_ref()) {
                            platform.set_zoom(wv, factor);
                        }
                    }

                    if !started && !finished_url.is_empty() {
                        env.storage.record_visit(&finished_url, &finished_title);
                        persist_session(&env, &tabs);
                    }

                    if let Some((sx, sy)) = restore_scroll {
                        if let Some(wv) = tabs.tab(tab_id).and_then(|t| t.webview.as_ref()) {
                            let _ = wv.evaluate_script(&format!("window.scrollTo({sx}, {sy});"));
                        }
                    }

                    if run_generic_cosmetic {
                        let page_host = host_from_url(&finished_url);
                        if youtube::is_youtube_host(&page_host) {
                            if let Some(wv) = tabs.tab(tab_id).and_then(|t| t.webview.as_ref()) {
                                probe_youtube_logs(&profile_id, tab_id, wv, &env.proxy);
                            }
                        }
                        if let Some((res, _)) = env.adblock.cosmetic_for_url(&finished_url, &page_host) {
                            if !res.generichide {
                                if let Some(wv) = tabs.tab(tab_id).and_then(|t| t.webview.as_ref()) {
                                    let p = env.proxy.clone();
                                    let url_copy = finished_url.clone();
                                    let pid = profile_id.clone();
                                    let _ = wv.evaluate_script_with_callback(
                                        COLLECT_CLASSES_IDS_JS,
                                        move |raw_json| {
                                            let _ = p.send_event(AppEvent::CosmeticProbeResult {
                                                profile_id: pid.clone(),
                                                tab_id,
                                                url: url_copy.clone(),
                                                raw_json,
                                            });
                                        },
                                    );
                                }
                            }
                        }
                    }

                    if tabs.active_id() == tab_id && ui_state.is_sidebar_expanded(&tabs) {
                        let _ = sidebar_wv.set_bounds(sidebar_rect(
                            &window,
                            true,
                            env.settings.show_bookmarks_bar,
                        ));
                        platform.bring_to_front(&sidebar_wv);
                    }
                    update_window_title(&window, tabs.active_tab(), env.active_profile_display_name().as_deref());
                    push_all_ui(
                        &window,
                        &tabs,
                        &ui_state,
                        &env,
                        &toolbar_wv,
                        &sidebar_wv,
                        &overlay_wv,
                        current_theme,
                        platform.as_ref(),
                    );
                }
                AppEvent::CosmeticProbeResult {
                    profile_id,
                    tab_id,
                    url,
                    raw_json,
                } => {
                    if profile_id != env.active_profile_id {
                        return;
                    }
                    let Ok(probe) = serde_json::from_str::<CosmeticProbe>(&raw_json) else {
                        return;
                    };
                    let page_host = host_from_url(&url);
                    let Some((res, _)) = env.adblock.cosmetic_for_url(&url, &page_host) else {
                        return;
                    };
                    if res.generichide {
                        return;
                    }
                    if let Some(css) = env.adblock.generic_cosmetic_css(
                        &probe.classes,
                        &probe.ids,
                        &res.exceptions,
                        &page_host,
                    ) {
                        if let Ok(css_json) = serde_json::to_string(&css) {
                            if let Some(wv) = tabs.tab(tab_id).and_then(|t| t.webview.as_ref()) {
                                let script = format!(
                                    "(function(){{var p=document.head||document.documentElement;if(!p)return;var s=document.querySelector('style[data-lumen-generic=\"1\"]');if(!s){{s=document.createElement('style');s.setAttribute('data-lumen-generic','1');p.appendChild(s);}}s.textContent={css_json};}})();"
                                );
                                let _ = wv.evaluate_script(&script);
                            }
                        }
                    }
                }
                AppEvent::YoutubeLogProbeResult {
                    profile_id,
                    tab_id,
                    raw_json,
                } => {
                    if profile_id != env.active_profile_id {
                        return;
                    }
                    let Ok(entries) = serde_json::from_str::<Vec<String>>(&raw_json) else {
                        return;
                    };
                    if let Some(tab) = tabs.tab_mut(tab_id) {
                        for entry in &entries {
                            if !tab.youtube_logs.contains(entry) {
                                eprintln!("{entry}");
                                tab.youtube_logs.push(entry.clone());
                            }
                        }
                    }
                    if ui_state.shield_panel_open && tabs.active_id() == tab_id {
                        push_overlay_state(
                            &tabs,
                            &ui_state,
                            &env,
                            &overlay_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                    }
                }
                AppEvent::TitleChanged {
                    profile_id,
                    tab_id,
                    title,
                } => {
                    if profile_id != env.active_profile_id {
                        if let Some(target_tabs) = env.tabs_for_profile_mut(&profile_id, &mut tabs) {
                            if let Some(tab) = target_tabs.tab_mut(tab_id) {
                                if !title.is_empty() {
                                    tab.title = title;
                                }
                            }
                        }
                        return;
                    }
                    let mut visit: Option<(String, String)> = None;
                    if let Some(tab) = tabs.tab_mut(tab_id) {
                        if !title.is_empty() {
                            tab.title = title;
                        }
                        if !tab.is_new_tab() {
                            visit = Some((tab.url.clone(), tab.title.clone()));
                        }
                    }
                    if let Some((u, t)) = visit {
                        env.storage.record_visit(&u, &t);
                    }
                    if tabs.active_id() == tab_id {
                        update_window_title(&window, tabs.active_tab(), env.active_profile_display_name().as_deref());
                    }
                    push_all_ui(
                        &window,
                        &tabs,
                        &ui_state,
                        &env,
                        &toolbar_wv,
                        &sidebar_wv,
                        &overlay_wv,
                        current_theme,
                        platform.as_ref(),
                    );
                }
                AppEvent::FaviconChanged {
                    profile_id,
                    tab_id,
                    favicon,
                } => {
                    let is_curr = profile_id == env.active_profile_id;
                    if let Some(target_tabs) = env.tabs_for_profile_mut(&profile_id, &mut tabs) {
                        if let Some(tab) = target_tabs.tab_mut(tab_id) {
                            tab.favicon = favicon;
                        }
                    }
                    if is_curr {
                        push_sidebar_state(
                            &tabs,
                            &ui_state,
                            &env,
                            &sidebar_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                    }
                }
                AppEvent::AudioChanged {
                    profile_id,
                    tab_id,
                    playing,
                } => {
                    let is_curr = profile_id == env.active_profile_id;
                    if let Some(target_tabs) = env.tabs_for_profile_mut(&profile_id, &mut tabs) {
                        if let Some(tab) = target_tabs.tab_mut(tab_id) {
                            tab.is_playing_audio = playing;
                        }
                    }
                    if is_curr {
                        push_sidebar_state(
                            &tabs,
                            &ui_state,
                            &env,
                            &sidebar_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                    }
                }
                AppEvent::AdBlocked { profile_id, tab_id } => {
                    let is_curr = profile_id == env.active_profile_id;
                    if let Some(target_tabs) = env.tabs_for_profile_mut(&profile_id, &mut tabs) {
                        if let Some(tab) = target_tabs.tab_mut(tab_id) {
                            tab.blocked_count = tab.blocked_count.saturating_add(1);
                        }
                    }
                    if is_curr {
                        push_sidebar_state(
                            &tabs,
                            &ui_state,
                            &env,
                            &sidebar_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                        if tabs.active_id() == tab_id {
                            push_toolbar_state(
                                &window,
                                &tabs,
                                &ui_state,
                                &env,
                                &toolbar_wv,
                                current_theme,
                                platform.as_ref(),
                            );
                            if ui_state.shield_panel_open {
                                push_overlay_state(
                                    &tabs,
                                    &ui_state,
                                    &env,
                                    &overlay_wv,
                                    current_theme,
                                    platform.as_ref(),
                                );
                            }
                        }
                    }
                }
                AppEvent::AdblockUpdated => {
                    push_toolbar_state(
                        &window,
                        &tabs,
                        &ui_state,
                        &env,
                        &toolbar_wv,
                        current_theme,
                        platform.as_ref(),
                    );
                    push_sidebar_state(
                        &tabs,
                        &ui_state,
                        &env,
                        &sidebar_wv,
                        current_theme,
                        platform.as_ref(),
                    );
                    if ui_state.shield_panel_open {
                        push_overlay_state(
                            &tabs,
                            &ui_state,
                            &env,
                            &overlay_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                    }
                }
                AppEvent::OpenInNewTab { url } => {
                    let prev_id = tabs.active_id();
                    let new_id = tabs.new_tab(url, true);
                    switch_active_webview(
                        &window,
                        &mut web_context,
                        &mut tabs,
                        &ui_state,
                        &env,
                        Some(prev_id),
                        new_id,
                        &sidebar_wv,
                        &overlay_wv,
                        current_theme,
                        platform.as_ref(),
                    );
                    persist_session(&env, &tabs);
                    update_window_title(&window, tabs.active_tab(), env.active_profile_display_name().as_deref());
                    push_all_ui(
                        &window,
                        &tabs,
                        &ui_state,
                        &env,
                        &toolbar_wv,
                        &sidebar_wv,
                        &overlay_wv,
                        current_theme,
                        platform.as_ref(),
                    );
                }
                AppEvent::PopupBlocked => {
                    eprintln!("[Lumen] Blocked unrequested popup window");
                }
                AppEvent::FullscreenChanged {
                    profile_id,
                    tab_id,
                    fullscreen,
                } => {
                    if profile_id == env.active_profile_id && tabs.active_id() == tab_id {
                        ui_state.is_fullscreen = fullscreen;
                        if fullscreen {
                            window.set_fullscreen(Some(Fullscreen::Borderless(None)));
                            let _ = toolbar_wv.set_visible(false);
                            let _ = sidebar_wv.set_visible(false);
                        } else {
                            window.set_fullscreen(None);
                            let _ = toolbar_wv.set_visible(true);
                            let _ = sidebar_wv.set_visible(true);
                        }
                        sync_all_bounds(
                            &window,
                            &tabs,
                            &ui_state,
                            &env.settings,
                            &toolbar_wv,
                            &sidebar_wv,
                            &overlay_wv,
                            platform.as_ref(),
                        );
                    }
                }
                AppEvent::NavigationError {
                    profile_id,
                    tab_id,
                    url,
                    error,
                } => {
                    let is_curr = profile_id == env.active_profile_id;
                    if let Some(target_tabs) = env.tabs_for_profile_mut(&profile_id, &mut tabs) {
                        if let Some(tab) = target_tabs.tab_mut(tab_id) {
                            tab.is_loading = false;
                            tab.url = url.clone();
                            if let Some(wv) = tab.webview.as_ref() {
                                let _ = wv.load_html(&render_error_html(&url, &error));
                            }
                        }
                    }
                    if is_curr && tabs.active_id() == tab_id {
                        push_all_ui(
                            &window,
                            &tabs,
                            &ui_state,
                            &env,
                            &toolbar_wv,
                            &sidebar_wv,
                            &overlay_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                    }
                }
                AppEvent::ProcessFailed {
                    profile_id,
                    tab_id,
                    reason,
                } => {
                    let is_curr = profile_id == env.active_profile_id;
                    if let Some(target_tabs) = env.tabs_for_profile_mut(&profile_id, &mut tabs) {
                        let target_url = target_tabs
                            .tab(tab_id)
                            .map(|t| t.url.clone())
                            .unwrap_or_else(|| INTERNAL_NEWTAB_URL.to_string());
                        if let Some(tab) = target_tabs.tab_mut(tab_id) {
                            tab.is_loading = false;
                            if let Some(wv) = tab.webview.as_ref() {
                                let _ = wv.load_html(&render_crash_html(&target_url, &reason));
                            }
                        }
                    }
                    if is_curr {
                        push_all_ui(
                            &window,
                            &tabs,
                            &ui_state,
                            &env,
                            &toolbar_wv,
                            &sidebar_wv,
                            &overlay_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                    }
                }
                AppEvent::DownloadEvent(ev) => {
                    match ev {
                        PlatformDownloadEvent::Started(item) => {
                            env.downloads.add_or_update(item);
                            ui_state.downloads_panel_open = true;
                            ui_state.context_menu = None;
                            ui_state.shield_panel_open = false;
                            ui_state.suggestions = None;
                            sync_overlay_visibility(
                                &window,
                                &ui_state,
                                &env.settings,
                                &overlay_wv,
                                platform.as_ref(),
                            );
                        }
                        PlatformDownloadEvent::Progress {
                            id,
                            received_bytes,
                            total_bytes,
                        } => {
                            env.downloads.update_progress(id, received_bytes, total_bytes);
                        }
                        PlatformDownloadEvent::Finished { id, status } => {
                            env.downloads.update_status(id, status);
                        }
                    }
                    push_toolbar_state(
                        &window,
                        &tabs,
                        &ui_state,
                        &env,
                        &toolbar_wv,
                        current_theme,
                        platform.as_ref(),
                    );
                    if ui_state.downloads_panel_open {
                        push_overlay_state(
                            &tabs,
                            &ui_state,
                            &env,
                            &overlay_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                    }
                }
                AppEvent::PermissionRequest(req) => {
                    ui_state.permission_queue.push_back(PermissionPromptPayload {
                        req_id: req.req_id,
                        host: req.host,
                        kind: req.kind,
                    });
                    sync_overlay_visibility(
                        &window,
                        &ui_state,
                        &env.settings,
                        &overlay_wv,
                        platform.as_ref(),
                    );
                    push_overlay_state(
                        &tabs,
                        &ui_state,
                        &env,
                        &overlay_wv,
                        current_theme,
                        platform.as_ref(),
                    );
                }
                AppEvent::SettingsUpdated(new_settings) => {
                    env.block_popups
                        .store(new_settings.block_popups, Ordering::Relaxed);
                    env.settings = new_settings;
                    current_theme = resolve_effective_theme(os_theme, &env.settings.theme, env.is_effective_private());
                    let acc = resolve_accessibility(platform.as_ref(), &env.settings);
                    platform.update_window_theme(&window, current_theme, acc.reduce_transparency);
                    #[cfg(target_os = "windows")]
                    for tab in tabs.tabs() {
                        if let Some(wv) = tab.webview.as_ref() {
                            let _ = wv.set_theme(to_wry_theme(current_theme));
                        }
                    }
                    sync_all_bounds(
                        &window,
                        &tabs,
                        &ui_state,
                        &env.settings,
                        &toolbar_wv,
                        &sidebar_wv,
                        &overlay_wv,
                        platform.as_ref(),
                    );
                    push_all_ui(
                        &window,
                        &tabs,
                        &ui_state,
                        &env,
                        &toolbar_wv,
                        &sidebar_wv,
                        &overlay_wv,
                        current_theme,
                        platform.as_ref(),
                    );
                }
                AppEvent::ClearBrowsingData => {
                    for tab in tabs.tabs() {
                        if let Some(wv) = tab.webview.as_ref() {
                            platform.clear_browsing_data(wv);
                        }
                    }
                    let _ = platform.clear_browsing_data(&toolbar_wv);
                    push_all_ui(
                        &window,
                        &tabs,
                        &ui_state,
                        &env,
                        &toolbar_wv,
                        &sidebar_wv,
                        &overlay_wv,
                        current_theme,
                        platform.as_ref(),
                    );
                }
                AppEvent::OnlineSuggestions { seq, terms } => {
                    if seq == ui_state.online_sug_seq && ui_state.suggestions.is_some() {
                        ui_state.online_sug_terms = terms;
                        let q = ui_state.online_sug_query.clone();
                        ui_state.suggestions = Some(build_suggestions(
                            &q,
                            &tabs,
                            &env.storage,
                            env.settings.search_engine,
                            &ui_state.online_sug_terms,
                        ));
                        sync_overlay_visibility(
                            &window,
                            &ui_state,
                            &env.settings,
                            &overlay_wv,
                            platform.as_ref(),
                        );
                        push_overlay_state(
                            &tabs,
                            &ui_state,
                            &env,
                            &overlay_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                    }
                }
                AppEvent::SwitchProfile { id } => {
                    switch_active_profile(
                        &id,
                        &window,
                        &mut web_context,
                        &mut tabs,
                        &mut ui_state,
                        &mut env,
                        &toolbar_wv,
                        &sidebar_wv,
                        &overlay_wv,
                        os_theme,
                        &mut current_theme,
                        platform.as_ref(),
                    );
                }
                AppEvent::DeleteProfileRuntime { id } => {
                    if id != env.active_profile_id {
                        env.inactive_profiles.remove(&id);
                        platform.trim_process_memory();
                    }
                    if ui_state.profile_wheel_open {
                        push_overlay_state(
                            &tabs,
                            &ui_state,
                            &env,
                            &overlay_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                    }
                }
                AppEvent::ProfilesChanged => {
                    if ui_state.profile_wheel_open {
                        push_overlay_state(
                            &tabs,
                            &ui_state,
                            &env,
                            &overlay_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                    }
                }
                AppEvent::ProfileTransitionEnd { seq } => {
                    if ui_state
                        .profile_transition
                        .as_ref()
                        .is_some_and(|t| t.seq == seq)
                    {
                        ui_state.profile_transition = None;
                        ui_state.profile_transition_fading = true;
                        push_overlay_state(
                            &tabs,
                            &ui_state,
                            &env,
                            &overlay_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                        let p_clean = env.proxy.clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_millis(230));
                            let _ = p_clean.send_event(AppEvent::ProfileTransitionCleanup { seq });
                        });
                    }
                }
                AppEvent::ProfileTransitionCleanup { seq } => {
                    if seq == ui_state.transition_seq && ui_state.profile_transition.is_none() {
                        ui_state.profile_transition_fading = false;
                        sync_overlay_visibility(
                            &window,
                            &ui_state,
                            &env.settings,
                            &overlay_wv,
                            platform.as_ref(),
                        );
                        push_overlay_state(
                            &tabs,
                            &ui_state,
                            &env,
                            &overlay_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                        if !ui_state.needs_overlay_visible() {
                            if let Some(wv) = tabs.active_tab().webview.as_ref() {
                                let _ = wv.focus();
                            }
                        }
                    }
                }
                AppEvent::Shortcut(sc) => {
                    handle_shortcut(
                        sc,
                        &window,
                        &mut web_context,
                        &mut tabs,
                        &mut ui_state,
                        &mut env,
                        &toolbar_wv,
                        &sidebar_wv,
                        &overlay_wv,
                        os_theme,
                        &mut current_theme,
                        platform.as_ref(),
                        control_flow,
                    );
                }
                AppEvent::SleepTick => {
                    let timeout = Duration::from_secs(env.settings.tab_sleep_minutes.saturating_mul(60));
                    let candidates = tabs.sleep_candidates(Instant::now(), timeout);
                    let pid = env.active_profile_id.clone();
                    for id in candidates {
                        if let Some(tab) = tabs.tab_mut(id) {
                            if let Some(wv) = tab.webview.as_ref() {
                                if platform.is_playing_audio(wv) {
                                    tab.is_playing_audio = true;
                                    continue;
                                }
                                let p = env.proxy.clone();
                                let pid_c = pid.clone();
                                let _ = wv.evaluate_script_with_callback(
                                    PROBE_DIRTY_AND_SCROLL_JS,
                                    move |raw_json| {
                                        let _ = p.send_event(AppEvent::SleepProbeResult {
                                            profile_id: pid_c.clone(),
                                            tab_id: id,
                                            raw_json,
                                        });
                                    },
                                );
                            }
                        }
                    }
                }
                AppEvent::SleepProbeResult {
                    profile_id,
                    tab_id,
                    raw_json,
                } => {
                    if profile_id != env.active_profile_id || tab_id == tabs.active_id() {
                        return;
                    }
                    let Ok(probe) = serde_json::from_str::<SleepProbe>(&raw_json) else {
                        return;
                    };
                    if probe.dirty {
                        return;
                    }
                    if let Some(tab) = tabs.tab_mut(tab_id) {
                        if !tab.is_playing_audio {
                            tab.scroll_x = probe.x;
                            tab.scroll_y = probe.y;
                            tab.is_sleeping = true;
                            tab.webview = None;
                        }
                    }
                    platform.trim_process_memory();
                    push_sidebar_state(
                        &tabs,
                        &ui_state,
                        &env,
                        &sidebar_wv,
                        current_theme,
                        platform.as_ref(),
                    );
                }
                AppEvent::ExtensionRuntimeSynced { profile_id, list } => {
                    if profile_id == env.active_profile_id {
                        env.extensions.sync_runtime_states(&list);
                        let active_wv = tabs.active_tab().webview.as_ref();
                        if let Some(wv) = active_wv {
                            let to_attach: Vec<InstalledExtensionRecord> = env
                                .extensions
                                .items()
                                .iter()
                                .filter(|rec| {
                                    rec.webview_id.is_empty()
                                        || !list.iter().any(|(wid, _, _)| wid == &rec.webview_id)
                                })
                                .cloned()
                                .collect();
                            for rec in to_attach {
                                attach_extension_record(
                                    profile_id.clone(),
                                    &rec,
                                    wv,
                                    platform.as_ref(),
                                    env.proxy.clone(),
                                    false,
                                );
                            }
                            for rec in env.extensions.items() {
                                if !rec.webview_id.is_empty()
                                    && let Some((_, _, rt_enabled)) =
                                        list.iter().find(|(wid, _, _)| wid == &rec.webview_id)
                                    && *rt_enabled != rec.enabled
                                {
                                    platform.set_browser_extension_enabled(
                                        wv,
                                        &rec.webview_id,
                                        rec.enabled,
                                    );
                                }
                            }
                        }
                        push_toolbar_state(
                            &window,
                            &tabs,
                            &ui_state,
                            &env,
                            &toolbar_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                        if ui_state.extensions_panel_open {
                            push_overlay_state(
                                &tabs,
                                &ui_state,
                                &env,
                                &overlay_wv,
                                current_theme,
                                platform.as_ref(),
                            );
                        }
                    }
                }
                AppEvent::ExtensionAttachResult {
                    profile_id,
                    local_id,
                    target_enabled,
                    announce,
                    res,
                } => {
                    if profile_id == env.active_profile_id {
                        ui_state.ext_busy = false;
                        match res {
                            Ok((wv_id, runtime_enabled)) => {
                                env.extensions.set_webview_id(&local_id, wv_id.clone(), target_enabled);
                                if runtime_enabled != target_enabled
                                    && let Some(wv) = tabs.active_tab().webview.as_ref()
                                {
                                    platform.set_browser_extension_enabled(wv, &wv_id, target_enabled);
                                }
                                if announce {
                                    let name = env
                                        .extensions
                                        .get(&local_id)
                                        .map(|r| r.name.clone())
                                        .unwrap_or_else(|| "Extension".to_string());
                                    ui_state.ext_error_msg = None;
                                    ui_state.ext_status_msg = Some(format!("Installed {name}"));
                                }
                            }
                            Err(err) => {
                                if announce {
                                    ui_state.ext_status_msg = None;
                                    ui_state.ext_error_msg = Some(err);
                                }
                            }
                        }
                        push_toolbar_state(
                            &window,
                            &tabs,
                            &ui_state,
                            &env,
                            &toolbar_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                        if ui_state.extensions_panel_open {
                            push_overlay_state(
                                &tabs,
                                &ui_state,
                                &env,
                                &overlay_wv,
                                current_theme,
                                platform.as_ref(),
                            );
                        }
                    }
                }
                AppEvent::ExtensionDownloaded {
                    profile_id,
                    slug_hint,
                    res,
                } => {
                    if profile_id == env.active_profile_id {
                        match res {
                            Ok(bytes) => {
                                match env.extensions.install_from_archive_bytes(&slug_hint, &bytes) {
                                    Ok(rec) => {
                                        if let Some(wv) = tabs.active_tab().webview.as_ref() {
                                            attach_extension_record(
                                                profile_id,
                                                &rec,
                                                wv,
                                                platform.as_ref(),
                                                env.proxy.clone(),
                                                true,
                                            );
                                        } else {
                                            ui_state.ext_busy = false;
                                            ui_state.ext_status_msg = Some(format!("Installed {}", rec.name));
                                        }
                                    }
                                    Err(err) => {
                                        ui_state.ext_busy = false;
                                        ui_state.ext_status_msg = None;
                                        ui_state.ext_error_msg = Some(err);
                                    }
                                }
                            }
                            Err(err) => {
                                ui_state.ext_busy = false;
                                ui_state.ext_status_msg = None;
                                ui_state.ext_error_msg = Some(err);
                            }
                        }
                        push_toolbar_state(
                            &window,
                            &tabs,
                            &ui_state,
                            &env,
                            &toolbar_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                        if ui_state.extensions_panel_open {
                            push_overlay_state(
                                &tabs,
                                &ui_state,
                                &env,
                                &overlay_wv,
                                current_theme,
                                platform.as_ref(),
                            );
                        }
                    }
                }
            },
            _ => {}
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn handle_ui_command(
    cmd: UiCommand,
    window: &Window,
    web_context: &mut WebContext,
    tabs: &mut TabManager,
    ui_state: &mut AppUiState,
    env: &mut BrowserEnv,
    toolbar_wv: &WebView,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    current_theme: Theme,
    platform: &dyn PlatformBackend,
    control_flow: &mut ControlFlow,
) {
    match cmd {
        UiCommand::Ready => {
            ui_state.last_toolbar_json.borrow_mut().clear();
            push_all_ui(
                window,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
            );
        }
        UiCommand::SidebarReady => {
            ui_state.last_sidebar_json.borrow_mut().clear();
            push_sidebar_state(tabs, ui_state, env, sidebar_wv, current_theme, platform);
        }
        UiCommand::OverlayReady => {
            ui_state.last_overlay_json.borrow_mut().clear();
            push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
        }
        UiCommand::Navigate { input } => {
            ui_state.address_bar_focused = false;
            clear_transient_modals(tabs, ui_state, sidebar_wv);
            if let Some(target) = resolve_omnibox_input(&input, env.settings.search_engine) {
                let tab = tabs.active_tab_mut();
                tab.url = target.clone();
                tab.is_loading = true;
                tab.is_sleeping = false;
                tab.blocked_count = 0;
                tab.favicon = None;
                if let Some(wv) = tab.webview.as_ref() {
                    let _ = wv.load_url(&target);
                    let _ = wv.focus();
                }
                persist_session(env, tabs);
                sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
                push_all_ui(
                    window,
                    tabs,
                    ui_state,
                    env,
                    toolbar_wv,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    platform,
                );
            }
        }
        UiCommand::Back => {
            if let Some(wv) = tabs.active_tab().webview.as_ref() {
                if wv.can_go_back().unwrap_or(false) {
                    let _ = wv.go_back();
                }
            }
        }
        UiCommand::Forward => {
            if let Some(wv) = tabs.active_tab().webview.as_ref() {
                if wv.can_go_forward().unwrap_or(false) {
                    let _ = wv.go_forward();
                }
            }
        }
        UiCommand::ReloadOrStop => {
            let tab = tabs.active_tab_mut();
            if let Some(wv) = tab.webview.as_ref() {
                if tab.is_loading {
                    let _ = platform.stop_loading(wv);
                    tab.is_loading = false;
                } else {
                    tab.is_loading = true;
                    tab.blocked_count = 0;
                    let _ = wv.reload();
                }
            }
            push_all_ui(
                window,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
            );
        }
        UiCommand::NewTab { url } => {
            let prev_id = tabs.active_id();
            let target = url.unwrap_or_else(|| INTERNAL_NEWTAB_URL.to_string());
            let new_id = tabs.new_tab(target, true);
            switch_active_webview(
                window,
                web_context,
                tabs,
                ui_state,
                env,
                Some(prev_id),
                new_id,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
            );
            persist_session(env, tabs);
            update_window_title(
                window,
                tabs.active_tab(),
                env.active_profile_display_name().as_deref(),
            );
            push_all_ui(
                window,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
            );
            if tabs.active_tab().is_new_tab() {
                let _ = toolbar_wv.focus();
                let _ = toolbar_wv.evaluate_script(
                    "window.__lumenFocusAddressBar && window.__lumenFocusAddressBar();",
                );
            }
        }
        UiCommand::SelectTab { id } => {
            if id == tabs.active_id() {
                return;
            }
            if let Some((prev_id, next_id)) = tabs.select_tab(id) {
                switch_active_webview(
                    window,
                    web_context,
                    tabs,
                    ui_state,
                    env,
                    Some(prev_id),
                    next_id,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    platform,
                );
                persist_session(env, tabs);
                update_window_title(window, tabs.active_tab(), env.active_profile_display_name().as_deref());
                push_all_ui(
                    window,
                    tabs,
                    ui_state,
                    env,
                    toolbar_wv,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    platform,
                );
            }
        }
        UiCommand::CloseTab { id } => {
            close_tab_and_sync(
                id,
                false,
                window,
                web_context,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
                control_flow,
            );
        }
        UiCommand::ReopenClosedTab => {
            let prev_id = tabs.active_id();
            if let Some(new_id) = tabs.reopen_closed_tab() {
                switch_active_webview(
                    window,
                    web_context,
                    tabs,
                    ui_state,
                    env,
                    Some(prev_id),
                    new_id,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    platform,
                );
                persist_session(env, tabs);
                update_window_title(window, tabs.active_tab(), env.active_profile_display_name().as_deref());
                push_all_ui(
                    window,
                    tabs,
                    ui_state,
                    env,
                    toolbar_wv,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    platform,
                );
            }
        }
        UiCommand::DuplicateTab { id } => {
            let prev_id = tabs.active_id();
            if let Some(new_id) = tabs.duplicate_tab(id) {
                switch_active_webview(
                    window,
                    web_context,
                    tabs,
                    ui_state,
                    env,
                    Some(prev_id),
                    new_id,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    platform,
                );
                persist_session(env, tabs);
                update_window_title(window, tabs.active_tab(), env.active_profile_display_name().as_deref());
                push_all_ui(
                    window,
                    tabs,
                    ui_state,
                    env,
                    toolbar_wv,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    platform,
                );
            }
        }
        UiCommand::TogglePinTab { id } => {
            tabs.toggle_pin(id);
            persist_session(env, tabs);
            push_sidebar_state(
                tabs,
                ui_state,
                env,
                sidebar_wv,
                current_theme,
                platform,
            );
        }
        UiCommand::CloseOtherTabs { id } => {
            let prev_active = tabs.active_id();
            let _dropped = tabs.close_other_tabs(id);
            if tabs.active_id() != prev_active {
                switch_active_webview(
                    window,
                    web_context,
                    tabs,
                    ui_state,
                    env,
                    None,
                    tabs.active_id(),
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    platform,
                );
            }
            persist_session(env, tabs);
            update_window_title(
                window,
                tabs.active_tab(),
                env.active_profile_display_name().as_deref(),
            );
            push_all_ui(
                window,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
            );
        }
        UiCommand::ReorderTab { id, to_index } => {
            if tabs.reorder_tab(id, to_index) {
                persist_session(env, tabs);
                push_sidebar_state(
                    tabs,
                    ui_state,
                    env,
                    sidebar_wv,
                    current_theme,
                    platform,
                );
            }
        }
        UiCommand::SidebarHover { expanded } => {
            ui_state.sidebar_hovered = expanded;
            if ui_state.is_sidebar_expanded(tabs) {
                let _ = sidebar_wv.set_bounds(sidebar_rect(
                    window,
                    true,
                    env.settings.show_bookmarks_bar,
                ));
                platform.bring_to_front(sidebar_wv);
                if ui_state.needs_overlay_visible() {
                    platform.bring_to_front(overlay_wv);
                }
            }
            push_sidebar_state(
                tabs,
                ui_state,
                env,
                sidebar_wv,
                current_theme,
                platform,
            );
            push_toolbar_state(
                window,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                current_theme,
                platform,
            );
        }
        UiCommand::SidebarCollapseFinished => {
            if !ui_state.is_sidebar_expanded(tabs) {
                let _ = sidebar_wv.set_bounds(sidebar_rect(
                    window,
                    false,
                    env.settings.show_bookmarks_bar,
                ));
            }
        }
        UiCommand::ShowTabContextMenu { id, x, y } => {
            if let Some(tab) = tabs.tab(id) {
                let can_close_others = tabs.tabs().iter().any(|t| t.id != id && !t.is_pinned);
                clear_transient_modals(tabs, ui_state, sidebar_wv);
                ui_state.context_menu = Some(ContextMenuPayload {
                    tab_id: id,
                    x,
                    y,
                    is_pinned: tab.is_pinned,
                    can_close_others,
                    can_reopen_closed: tabs.can_reopen_closed(),
                });
                sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
                push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
            }
        }
        UiCommand::ToggleShieldPanel => {
            let next = !ui_state.shield_panel_open;
            clear_transient_modals(tabs, ui_state, sidebar_wv);
            ui_state.shield_panel_open = next;
            if ui_state.shield_panel_open {
                let tab = tabs.active_tab();
                if youtube::is_youtube_host(&host_from_url(&tab.url)) {
                    if let Some(wv) = tab.webview.as_ref() {
                        probe_youtube_logs(&env.active_profile_id, tab.id, wv, &env.proxy);
                    }
                }
            }
            sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
        }
        UiCommand::SetShieldGlobal { enabled } => {
            env.adblock.set_global_enabled(enabled);
            push_all_ui(
                window,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
            );
        }
        UiCommand::SetShieldSite { host, enabled } => {
            env.adblock.set_site_enabled(&host, enabled);
            push_all_ui(
                window,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
            );
        }
        UiCommand::UpdateAdblockLists => {
            let p = env.proxy.clone();
            env.adblock.trigger_update_now(Arc::new(move || {
                let _ = p.send_event(AppEvent::AdblockUpdated);
            }));
            push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
        }
        UiCommand::SaveCustomRules { rules } => {
            let p = env.proxy.clone();
            env.adblock.save_custom_rules(
                rules,
                Arc::new(move || {
                    let _ = p.send_event(AppEvent::AdblockUpdated);
                }),
            );
            push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
        }
        UiCommand::ToggleBookmark => {
            let tab = tabs.active_tab();
            if !tab.is_new_tab() {
                env.storage.toggle_bookmark(&tab.url, &tab.title);
                push_toolbar_state(
                    window,
                    tabs,
                    ui_state,
                    env,
                    toolbar_wv,
                    current_theme,
                    platform,
                );
            }
        }
        UiCommand::ToggleDownloadsPanel => {
            let next = !ui_state.downloads_panel_open;
            clear_transient_modals(tabs, ui_state, sidebar_wv);
            ui_state.downloads_panel_open = next;
            sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
        }
        UiCommand::CancelDownload { id } => {
            platform.cancel_download(id);
            env.downloads.update_status(id, DownloadStatus::Cancelled);
            push_toolbar_state(window, tabs, ui_state, env, toolbar_wv, current_theme, platform);
            push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
        }
        UiCommand::RevealDownload { path } => {
            reveal_in_folder(&path);
        }
        UiCommand::FindQuery { query, forward } => {
            if !query.is_empty() {
                if let Some(wv) = tabs.active_tab().webview.as_ref() {
                    if let Ok(q_json) = serde_json::to_string(&query) {
                        let backward = if forward { "false" } else { "true" };
                        let _ = wv.evaluate_script(&format!(
                            "window.find({q_json}, false, {backward}, true, false, false, false);"
                        ));
                    }
                }
            }
        }
        UiCommand::CloseFindBar => {
            ui_state.find_bar_visible = false;
            if let Some(wv) = tabs.active_tab().webview.as_ref() {
                let _ = wv.evaluate_script("window.getSelection && window.getSelection().removeAllRanges();");
                let _ = wv.focus();
            }
            sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
        }
        UiCommand::ZoomReset => {
            apply_zoom_action(
                ZoomAction::Reset,
                window,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                current_theme,
                platform,
            );
        }
        UiCommand::RespondPermission {
            req_id,
            host,
            kind,
            allow,
        } => {
            platform.resolve_permission(req_id, allow);
            env.storage.set_permission(&host, &kind, allow);
            ui_state.permission_queue.retain(|p| p.req_id != req_id);
            sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
        }
        UiCommand::OpenPrivateWindow => {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe).arg("--private").spawn();
            }
        }
        UiCommand::OpenSettings => {
            open_or_navigate_internal(
                INTERNAL_SETTINGS_URL,
                window,
                web_context,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
            );
        }
        UiCommand::OpenHistory => {
            open_or_navigate_internal(
                INTERNAL_HISTORY_URL,
                window,
                web_context,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
            );
        }
        UiCommand::OpenTabShield { id } => {
            if id != tabs.active_id() {
                if let Some((prev_id, next_id)) = tabs.select_tab(id) {
                    switch_active_webview(
                        window,
                        web_context,
                        tabs,
                        ui_state,
                        env,
                        Some(prev_id),
                        next_id,
                        sidebar_wv,
                        overlay_wv,
                        current_theme,
                        platform,
                    );
                    persist_session(env, tabs);
                    update_window_title(
                        window,
                        tabs.active_tab(),
                        env.active_profile_display_name().as_deref(),
                    );
                }
                ui_state.shield_panel_open = true;
            } else {
                ui_state.shield_panel_open = !ui_state.shield_panel_open;
            }
            ui_state.context_menu = None;
            ui_state.suggestions = None;
            ui_state.downloads_panel_open = false;
            ui_state.profile_wheel_open = false;
            set_background_blur(tabs, sidebar_wv, false);
            if ui_state.shield_panel_open {
                let tab = tabs.active_tab();
                if youtube::is_youtube_host(&host_from_url(&tab.url)) {
                    if let Some(wv) = tab.webview.as_ref() {
                        probe_youtube_logs(&env.active_profile_id, tab.id, wv, &env.proxy);
                    }
                }
            }
            sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
            push_all_ui(
                window,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
            );
        }
        UiCommand::OpenProfileWheel => {
            let next = !ui_state.profile_wheel_open;
            clear_transient_modals(tabs, ui_state, sidebar_wv);
            ui_state.profile_wheel_open = next;
            set_background_blur(tabs, sidebar_wv, ui_state.profile_wheel_open);
            sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
            if ui_state.profile_wheel_open {
                let _ = overlay_wv.focus();
            } else if let Some(wv) = tabs.active_tab().webview.as_ref() {
                let _ = wv.focus();
            }
        }
        UiCommand::ToggleExtensionsPanel => {
            toggle_extensions_panel(
                window,
                tabs,
                ui_state,
                env,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
            );
        }
        UiCommand::ExtInstallWebstore { input } => {
            let raw = input.trim().to_string();
            if raw.is_empty() {
                ui_state.ext_error_msg = Some("Paste a Chrome Web Store URL or extension ID".to_string());
                push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
                return;
            }
            ui_state.ext_busy = true;
            ui_state.ext_error_msg = None;
            ui_state.ext_status_msg = Some("Downloading package from Chrome Web Store...".to_string());
            push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);

            let pid = env.active_profile_id.clone();
            let proxy = env.proxy.clone();
            std::thread::spawn(move || {
                let outcome = download_webstore_crx(&raw);
                let (slug_hint, res) = match outcome {
                    Ok((id, bytes)) => (id, Ok(bytes)),
                    Err(e) => (String::new(), Err(e)),
                };
                let _ = proxy.send_event(AppEvent::ExtensionDownloaded {
                    profile_id: pid,
                    slug_hint,
                    res,
                });
            });
        }
        UiCommand::ExtLoadUnpacked => {
            if let Some(dir) = platform.pick_extension_folder(window) {
                let res = env.extensions.install_from_folder(&dir);
                finalize_local_extension_install(
                    res,
                    window,
                    tabs,
                    ui_state,
                    env,
                    toolbar_wv,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    platform,
                );
            }
        }
        UiCommand::ExtLoadArchive => {
            if let Some(file_path) = platform.pick_extension_archive(window) {
                let hint = file_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("ext")
                    .to_string();
                let res = std::fs::read(&file_path)
                    .map_err(|e| format!("Failed reading {}: {e}", file_path.display()))
                    .and_then(|bytes| env.extensions.install_from_archive_bytes(&hint, &bytes));
                finalize_local_extension_install(
                    res,
                    window,
                    tabs,
                    ui_state,
                    env,
                    toolbar_wv,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    platform,
                );
            }
        }
        UiCommand::ExtImportFromPath { path } => {
            let allowed = env.discovered_extensions.iter().any(|d| d.path == path);
            let res = if !allowed {
                Err("Extension path is not in discovered browser extensions".to_string())
            } else {
                env.extensions.install_from_folder(Path::new(&path))
            };
            finalize_local_extension_install(
                res,
                window,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
            );
        }
        UiCommand::ExtToggleEnabled { id, enabled } => {
            let wv_id = env.extensions.get(&id).map(|r| r.webview_id.clone()).unwrap_or_default();
            env.extensions.set_enabled(&id, enabled);
            if !wv_id.is_empty()
                && let Some(wv) = tabs.active_tab().webview.as_ref()
            {
                platform.set_browser_extension_enabled(wv, &wv_id, enabled);
            }
            push_toolbar_state(window, tabs, ui_state, env, toolbar_wv, current_theme, platform);
            push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
        }
        UiCommand::ExtRemove { id } => {
            if let Some(removed) = env.extensions.remove(&id) {
                if !removed.webview_id.is_empty()
                    && let Some(wv) = tabs.active_tab().webview.as_ref()
                {
                    platform.remove_browser_extension(wv, &removed.webview_id);
                }
                ui_state.ext_error_msg = None;
                ui_state.ext_status_msg = Some(format!("Removed {}", removed.name));
            }
            push_toolbar_state(window, tabs, ui_state, env, toolbar_wv, current_theme, platform);
            push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
        }
        UiCommand::ExtOpenPage { url } => {
            let lower = url.to_ascii_lowercase();
            if lower.starts_with("chrome-extension://") || lower.starts_with("extension://") {
                clear_transient_modals(tabs, ui_state, sidebar_wv);
                open_url_in_new_tab(
                    &url,
                    window,
                    web_context,
                    tabs,
                    ui_state,
                    env,
                    toolbar_wv,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    platform,
                );
            }
        }
        UiCommand::ExtOpenWebstore => {
            clear_transient_modals(tabs, ui_state, sidebar_wv);
            open_url_in_new_tab(
                "https://chromewebstore.google.com/",
                window,
                web_context,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
            );
        }
        UiCommand::SwitchProfile { id } => {
            clear_transient_modals(tabs, ui_state, sidebar_wv);
            let _ = env.proxy.send_event(AppEvent::SwitchProfile { id });
        }
        UiCommand::CreateProfile {
            name,
            is_incognito,
            color_a,
            color_b,
        } => {
            let created_id = env
                .profiles
                .lock()
                .ok()
                .map(|mut g| g.create_profile(&name, color_a, color_b, is_incognito).id);
            clear_transient_modals(tabs, ui_state, sidebar_wv);
            if let Some(new_id) = created_id {
                let _ = env.proxy.send_event(AppEvent::SwitchProfile { id: new_id });
            } else {
                sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
                push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
            }
        }
        UiCommand::DeleteProfile { id } => {
            let (deleted, fallback_id) = env
                .profiles
                .lock()
                .ok()
                .map(|mut g| {
                    let ok = g.delete_profile(&id);
                    (ok, g.active_profile().id.clone())
                })
                .unwrap_or((false, "default".to_string()));
            if deleted {
                if id == env.active_profile_id {
                    let _ = env.proxy.send_event(AppEvent::SwitchProfile { id: fallback_id });
                }
                let _ = env.proxy.send_event(AppEvent::DeleteProfileRuntime { id });
            }
        }
        UiCommand::DismissOverlay => {
            let had_blur = clear_transient_modals(tabs, ui_state, sidebar_wv);
            sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
            if had_blur && !ui_state.needs_overlay_visible() {
                if let Some(wv) = tabs.active_tab().webview.as_ref() {
                    let _ = wv.focus();
                }
            }
            if !ui_state.is_sidebar_expanded(tabs) {
                push_sidebar_state(
                    tabs,
                    ui_state,
                    env,
                    sidebar_wv,
                    current_theme,
                    platform,
                );
            }
        }
        UiCommand::AddressBarInput { query, focused } => {
            ui_state.address_bar_focused = focused;
            clear_transient_modals(tabs, ui_state, sidebar_wv);
            if !focused {
                ui_state.suggestions = None;
                ui_state.online_sug_terms.clear();
            } else {
                ui_state.online_sug_query = query.clone();
                ui_state.online_sug_terms.clear();
                ui_state.online_sug_seq = ui_state.online_sug_seq.wrapping_add(1);
                ui_state.suggestions = Some(build_suggestions(
                    &query,
                    tabs,
                    &env.storage,
                    env.settings.search_engine,
                    &[],
                ));
                let trimmed = query.trim().to_string();
                if env.settings.online_suggestions
                    && trimmed.len() >= 2
                    && !trimmed.contains("://")
                    && !trimmed.contains('.')
                {
                    let seq = ui_state.online_sug_seq;
                    let p = env.proxy.clone();
                    std::thread::spawn(move || {
                        let terms = fetch_online_suggestions(&trimmed);
                        if !terms.is_empty() {
                            let _ = p.send_event(AppEvent::OnlineSuggestions { seq, terms });
                        }
                    });
                }
            }
            sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
        }
        UiCommand::DragWindow => {
            let _ = window.drag_window();
        }
        UiCommand::WindowControl { action } => match action {
            WindowAction::Minimize => window.set_minimized(true),
            WindowAction::MaximizeToggle => {
                window.set_maximized(!window.is_maximized());
            }
            WindowAction::Close => {
                persist_session(env, tabs);
                *control_flow = ControlFlow::Exit;
            }
        },
        UiCommand::ReturnFocusToPage => {
            ui_state.address_bar_focused = false;
            if ui_state.profile_wheel_open {
                ui_state.profile_wheel_open = false;
                set_background_blur(tabs, sidebar_wv, false);
            }
            ui_state.suggestions = None;
            sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
            if let Some(wv) = tabs.active_tab().webview.as_ref() {
                let _ = wv.focus();
            }
        }
        UiCommand::ReportFrameSamples { samples_ms } => {
            ui_state.push_samples(samples_ms);
            if ui_state.frame_hud_visible {
                push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
            }
        }
        UiCommand::CloseFrameOverlay => {
            ui_state.frame_hud_visible = false;
            sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
        }
    }
}

#[derive(Clone, Copy)]
enum ZoomAction {
    In,
    Out,
    Reset,
}

#[allow(clippy::too_many_arguments)]
fn apply_zoom_action(
    action: ZoomAction,
    window: &Window,
    tabs: &mut TabManager,
    ui_state: &AppUiState,
    env: &BrowserEnv,
    toolbar_wv: &WebView,
    current_theme: Theme,
    platform: &dyn PlatformBackend,
) {
    let tab = tabs.active_tab_mut();
    let next = match action {
        ZoomAction::In => (tab.zoom_factor + 0.1).clamp(0.5, 3.0),
        ZoomAction::Out => (tab.zoom_factor - 0.1).clamp(0.5, 3.0),
        ZoomAction::Reset => 1.0,
    };
    let rounded = (next * 100.0).round() / 100.0;
    tab.zoom_factor = rounded;
    if let Some(wv) = tab.webview.as_ref() {
        platform.set_zoom(wv, rounded);
    }
    let host = host_from_url(&tab.url);
    env.storage.set_site_zoom(&host, rounded);
    push_toolbar_state(window, tabs, ui_state, env, toolbar_wv, current_theme, platform);
}

#[allow(clippy::too_many_arguments)]
fn open_or_navigate_internal(
    target_url: &str,
    window: &Window,
    web_context: &mut WebContext,
    tabs: &mut TabManager,
    ui_state: &mut AppUiState,
    env: &mut BrowserEnv,
    toolbar_wv: &WebView,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    current_theme: Theme,
    platform: &dyn PlatformBackend,
) {
    clear_transient_modals(tabs, ui_state, sidebar_wv);
    if let Some(existing_id) = tabs.tabs().iter().find(|t| t.url == target_url).map(|t| t.id) {
        if let Some((prev_id, next_id)) = tabs.select_tab(existing_id) {
            switch_active_webview(
                window,
                web_context,
                tabs,
                ui_state,
                env,
                Some(prev_id),
                next_id,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
            );
        }
    } else {
        let prev_id = tabs.active_id();
        let new_id = tabs.new_tab(target_url.to_string(), true);
        switch_active_webview(
            window,
            web_context,
            tabs,
            ui_state,
            env,
            Some(prev_id),
            new_id,
            sidebar_wv,
            overlay_wv,
            current_theme,
            platform,
        );
    }
    sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
    persist_session(env, tabs);
    update_window_title(window, tabs.active_tab(), env.active_profile_display_name().as_deref());
    push_all_ui(
        window,
        tabs,
        ui_state,
        env,
        toolbar_wv,
        sidebar_wv,
        overlay_wv,
        current_theme,
        platform,
    );
}

#[allow(clippy::too_many_arguments)]
fn handle_shortcut(
    sc: BrowserShortcut,
    window: &Window,
    web_context: &mut WebContext,
    tabs: &mut TabManager,
    ui_state: &mut AppUiState,
    env: &mut BrowserEnv,
    toolbar_wv: &WebView,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    os_theme: Theme,
    current_theme: &mut Theme,
    platform: &dyn PlatformBackend,
    control_flow: &mut ControlFlow,
) {
    match sc {
        BrowserShortcut::FocusAddressBar => {
            let _ = toolbar_wv.focus();
            let _ = toolbar_wv.evaluate_script(
                "window.__lumenFocusAddressBar && window.__lumenFocusAddressBar();",
            );
        }
        BrowserShortcut::Reload => {
            let tab = tabs.active_tab_mut();
            if let Some(wv) = tab.webview.as_ref() {
                tab.is_loading = true;
                tab.blocked_count = 0;
                let _ = wv.reload();
            }
            push_all_ui(
                window,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                *current_theme,
                platform,
            );
        }
        BrowserShortcut::Back => {
            if let Some(wv) = tabs.active_tab().webview.as_ref() {
                if wv.can_go_back().unwrap_or(false) {
                    let _ = wv.go_back();
                }
            }
        }
        BrowserShortcut::Forward => {
            if let Some(wv) = tabs.active_tab().webview.as_ref() {
                if wv.can_go_forward().unwrap_or(false) {
                    let _ = wv.go_forward();
                }
            }
        }
        BrowserShortcut::NewTab => {
            handle_ui_command(
                UiCommand::NewTab { url: None },
                window,
                web_context,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                *current_theme,
                platform,
                control_flow,
            );
        }
        BrowserShortcut::CloseTab => {
            let id = tabs.active_id();
            close_tab_and_sync(
                id,
                true,
                window,
                web_context,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                *current_theme,
                platform,
                control_flow,
            );
        }
        BrowserShortcut::ReopenClosedTab => {
            handle_ui_command(
                UiCommand::ReopenClosedTab,
                window,
                web_context,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                *current_theme,
                platform,
                control_flow,
            );
        }
        BrowserShortcut::PrivateWindow => {
            handle_ui_command(
                UiCommand::OpenPrivateWindow,
                window,
                web_context,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                *current_theme,
                platform,
                control_flow,
            );
        }
        BrowserShortcut::BookmarkToggle => {
            handle_ui_command(
                UiCommand::ToggleBookmark,
                window,
                web_context,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                *current_theme,
                platform,
                control_flow,
            );
        }
        BrowserShortcut::ToggleBookmarksBar => {
            env.settings.show_bookmarks_bar = !env.settings.show_bookmarks_bar;
            env.storage.save_settings(&env.settings);
            sync_all_bounds(
                window,
                tabs,
                ui_state,
                &env.settings,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                platform,
            );
            push_all_ui(
                window,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                *current_theme,
                platform,
            );
        }
        BrowserShortcut::FindInPage => {
            clear_transient_modals(tabs, ui_state, sidebar_wv);
            ui_state.find_bar_visible = true;
            sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, env, overlay_wv, *current_theme, platform);
            let _ = overlay_wv.focus();
        }
        BrowserShortcut::ZoomIn => apply_zoom_action(
            ZoomAction::In,
            window,
            tabs,
            ui_state,
            env,
            toolbar_wv,
            *current_theme,
            platform,
        ),
        BrowserShortcut::ZoomOut => apply_zoom_action(
            ZoomAction::Out,
            window,
            tabs,
            ui_state,
            env,
            toolbar_wv,
            *current_theme,
            platform,
        ),
        BrowserShortcut::ZoomReset => apply_zoom_action(
            ZoomAction::Reset,
            window,
            tabs,
            ui_state,
            env,
            toolbar_wv,
            *current_theme,
            platform,
        ),
        BrowserShortcut::Print => {
            if let Some(wv) = tabs.active_tab().webview.as_ref() {
                platform.print_page(wv);
            }
        }
        BrowserShortcut::OpenSettings => {
            open_or_navigate_internal(
                INTERNAL_SETTINGS_URL,
                window,
                web_context,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                *current_theme,
                platform,
            );
        }
        BrowserShortcut::OpenHistory => {
            open_or_navigate_internal(
                INTERNAL_HISTORY_URL,
                window,
                web_context,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                *current_theme,
                platform,
            );
        }
        BrowserShortcut::NextTab => {
            if let Some((prev_id, next_id)) = tabs.cycle_tab(1) {
                switch_active_webview(
                    window,
                    web_context,
                    tabs,
                    ui_state,
                    env,
                    Some(prev_id),
                    next_id,
                    sidebar_wv,
                    overlay_wv,
                    *current_theme,
                    platform,
                );
                persist_session(env, tabs);
                update_window_title(
                    window,
                    tabs.active_tab(),
                    env.active_profile_display_name().as_deref(),
                );
                push_all_ui(
                    window,
                    tabs,
                    ui_state,
                    env,
                    toolbar_wv,
                    sidebar_wv,
                    overlay_wv,
                    *current_theme,
                    platform,
                );
            }
        }
        BrowserShortcut::PrevTab => {
            if let Some((prev_id, next_id)) = tabs.cycle_tab(-1) {
                switch_active_webview(
                    window,
                    web_context,
                    tabs,
                    ui_state,
                    env,
                    Some(prev_id),
                    next_id,
                    sidebar_wv,
                    overlay_wv,
                    *current_theme,
                    platform,
                );
                persist_session(env, tabs);
                update_window_title(
                    window,
                    tabs.active_tab(),
                    env.active_profile_display_name().as_deref(),
                );
                push_all_ui(
                    window,
                    tabs,
                    ui_state,
                    env,
                    toolbar_wv,
                    sidebar_wv,
                    overlay_wv,
                    *current_theme,
                    platform,
                );
            }
        }
        BrowserShortcut::SelectTab(idx) => {
            if let Some((prev_id, next_id)) = tabs.select_by_shortcut_index(idx) {
                if prev_id != next_id {
                    switch_active_webview(
                        window,
                        web_context,
                        tabs,
                        ui_state,
                        env,
                        Some(prev_id),
                        next_id,
                        sidebar_wv,
                        overlay_wv,
                        *current_theme,
                        platform,
                    );
                    persist_session(env, tabs);
                    update_window_title(
                        window,
                        tabs.active_tab(),
                        env.active_profile_display_name().as_deref(),
                    );
                    push_all_ui(
                        window,
                        tabs,
                        ui_state,
                        env,
                        toolbar_wv,
                        sidebar_wv,
                        overlay_wv,
                        *current_theme,
                        platform,
                    );
                }
            }
        }
        BrowserShortcut::ToggleFrameOverlay => {
            ui_state.frame_hud_visible = !ui_state.frame_hud_visible;
            sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, env, overlay_wv, *current_theme, platform);
        }
        BrowserShortcut::ToggleProfileWheel => {
            let next = !ui_state.profile_wheel_open;
            clear_transient_modals(tabs, ui_state, sidebar_wv);
            ui_state.profile_wheel_open = next;
            set_background_blur(tabs, sidebar_wv, ui_state.profile_wheel_open);
            sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, env, overlay_wv, *current_theme, platform);
            if ui_state.profile_wheel_open {
                let _ = overlay_wv.focus();
            } else if let Some(wv) = tabs.active_tab().webview.as_ref() {
                let _ = wv.focus();
            }
        }
        BrowserShortcut::ToggleExtensions => {
            toggle_extensions_panel(
                window,
                tabs,
                ui_state,
                env,
                sidebar_wv,
                overlay_wv,
                *current_theme,
                platform,
            );
        }
    }
    let _ = os_theme;
}

#[allow(clippy::too_many_arguments)]
fn switch_active_profile(
    target_id: &str,
    window: &Window,
    web_context: &mut WebContext,
    tabs: &mut TabManager,
    ui_state: &mut AppUiState,
    env: &mut BrowserEnv,
    toolbar_wv: &WebView,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    os_theme: Theme,
    current_theme: &mut Theme,
    platform: &dyn PlatformBackend,
) {
    clear_transient_modals(tabs, ui_state, sidebar_wv);

    if target_id == env.active_profile_id {
        sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
        push_overlay_state(tabs, ui_state, env, overlay_wv, *current_theme, platform);
        return;
    }

    let target_profile = {
        let Ok(mut mgr) = env.profiles.lock() else {
            return;
        };
        let Some(p) = mgr.get(target_id).cloned() else {
            return;
        };
        mgr.set_active(target_id);
        p
    };

    ui_state.transition_seq = ui_state.transition_seq.wrapping_add(1);
    let tr_seq = ui_state.transition_seq;
    ui_state.profile_transition_fading = false;
    ui_state.profile_transition = Some(ProfileTransitionPayload {
        seq: tr_seq,
        name: target_profile.name.clone(),
        color_a: target_profile.color_a.clone(),
        color_b: target_profile.color_b.clone(),
        is_incognito: target_profile.is_incognito,
    });
    sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
    push_overlay_state(tabs, ui_state, env, overlay_wv, *current_theme, platform);

    persist_session(env, tabs);
    for tab in tabs.tabs() {
        if let Some(wv) = tab.webview.as_ref() {
            let _ = wv.set_visible(false);
            platform.set_low_memory_mode(wv, true);
            if !tab.is_playing_audio && !tab.is_loading {
                platform.set_suspended(wv, true);
            }
        }
    }

    let outgoing_id = env.active_profile_id.clone();
    let placeholder_tabs = TabManager::new(INTERNAL_NEWTAB_URL.to_string());
    let outgoing_tabs = std::mem::replace(tabs, placeholder_tabs);
    let placeholder_ext = ExtensionStore::load(app_data_root(), target_id);
    let outgoing_ext = std::mem::replace(&mut env.extensions, placeholder_ext);
    let outgoing_runtime = ProfileRuntime {
        storage: Arc::clone(&env.storage),
        extensions: outgoing_ext,
        settings: env.settings.clone(),
        block_popups: Arc::clone(&env.block_popups),
        tabs: outgoing_tabs,
    };
    env.inactive_profiles.insert(outgoing_id, outgoing_runtime);

    if let Some(incoming) = env.inactive_profiles.remove(target_id) {
        env.storage = incoming.storage;
        env.extensions = incoming.extensions;
        env.settings = incoming.settings;
        env.block_popups = incoming.block_popups;
        *tabs = incoming.tabs;
    } else {
        let profile_dir = target_profile.storage_dir(&app_data_root());
        let effective_private = env.is_private || target_profile.is_incognito;
        let storage = match StorageService::open(profile_dir, effective_private) {
            Ok(s) => Arc::new(s),
            Err(err) => {
                eprintln!("[Lumen] Failed opening profile storage ({target_id}): {err}");
                Arc::clone(&env.storage)
            }
        };
        let settings = storage.load_settings();
        let block_popups = Arc::new(AtomicBool::new(settings.block_popups));
        let incoming_tabs = build_tabs_for_profile(&storage, effective_private, settings.restore_session);
        env.storage = storage;
        env.settings = settings;
        env.block_popups = block_popups;
        *tabs = incoming_tabs;
    }

    env.active_profile_id = target_id.to_string();

    *current_theme = resolve_effective_theme(os_theme, &env.settings.theme, env.is_effective_private());
    let acc = resolve_accessibility(platform, &env.settings);
    platform.update_window_theme(window, *current_theme, acc.reduce_transparency);

    let active_id = tabs.active_id();
    switch_active_webview(
        window,
        web_context,
        tabs,
        ui_state,
        env,
        None,
        active_id,
        sidebar_wv,
        overlay_wv,
        *current_theme,
        platform,
    );
    ensure_profile_extensions_loaded(tabs.active_tab().webview.as_ref(), env, platform);
    sync_all_bounds(
        window,
        tabs,
        ui_state,
        &env.settings,
        toolbar_wv,
        sidebar_wv,
        overlay_wv,
        platform,
    );
    platform.bring_to_front(overlay_wv);
    update_window_title(
        window,
        tabs.active_tab(),
        env.active_profile_display_name().as_deref(),
    );
    push_all_ui(
        window,
        tabs,
        ui_state,
        env,
        toolbar_wv,
        sidebar_wv,
        overlay_wv,
        *current_theme,
        platform,
    );

    let p_end = env.proxy.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(160));
        let _ = p_end.send_event(AppEvent::ProfileTransitionEnd { seq: tr_seq });
    });
}

fn build_tabs_for_profile(
    storage: &StorageService,
    effective_private: bool,
    restore_session: bool,
) -> TabManager {
    if !effective_private && restore_session {
        let saved = storage.load_session();
        if !saved.is_empty() {
            let mut mgr = TabManager::new(saved[0].url.clone());
            if let Some(t) = mgr.tab_mut(1) {
                t.title = saved[0].title.clone();
                t.is_pinned = saved[0].is_pinned;
            }
            let mut active_id = if saved[0].is_active { 1 } else { 0 };
            for entry in saved.iter().skip(1) {
                let id = mgr.new_tab(entry.url.clone(), false);
                if let Some(t) = mgr.tab_mut(id) {
                    t.title = entry.title.clone();
                }
                if entry.is_pinned {
                    mgr.toggle_pin(id);
                }
                if entry.is_active {
                    active_id = id;
                }
            }
            if active_id != 0 {
                let _ = mgr.select_tab(active_id);
            }
            return mgr;
        }
    }
    TabManager::new(INTERNAL_NEWTAB_URL.to_string())
}

#[allow(clippy::too_many_arguments)]
fn close_tab_and_sync(
    id: TabId,
    close_window_if_last_empty: bool,
    window: &Window,
    web_context: &mut WebContext,
    tabs: &mut TabManager,
    ui_state: &mut AppUiState,
    env: &mut BrowserEnv,
    toolbar_wv: &WebView,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    current_theme: Theme,
    platform: &dyn PlatformBackend,
    control_flow: &mut ControlFlow,
) {
    let Some((result, dropped)) = tabs.close_tab(id) else {
        return;
    };
    drop(dropped);
    platform.trim_process_memory();

    match result {
        CloseResult::LastEmptyTab => {
            if close_window_if_last_empty {
                persist_session(env, tabs);
                *control_flow = ControlFlow::Exit;
            }
        }
        CloseResult::ReplacedWithNewTab { tab_id } => {
            switch_active_webview(
                window,
                web_context,
                tabs,
                ui_state,
                env,
                None,
                tab_id,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
            );
        }
        CloseResult::Closed {
            previous_active,
            new_active,
        } => {
            if previous_active == id {
                switch_active_webview(
                    window,
                    web_context,
                    tabs,
                    ui_state,
                    env,
                    None,
                    new_active,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    platform,
                );
            }
        }
    }

    persist_session(env, tabs);
    update_window_title(window, tabs.active_tab(), env.active_profile_display_name().as_deref());
    push_all_ui(
        window,
        tabs,
        ui_state,
        env,
        toolbar_wv,
        sidebar_wv,
        overlay_wv,
        current_theme,
        platform,
    );
}

#[allow(clippy::too_many_arguments)]
fn switch_active_webview(
    window: &Window,
    web_context: &mut WebContext,
    tabs: &mut TabManager,
    ui_state: &AppUiState,
    env: &BrowserEnv,
    prev_id: Option<TabId>,
    next_id: TabId,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    theme: Theme,
    platform: &dyn PlatformBackend,
) {
    if let Some(pid) = prev_id {
        if pid != next_id {
            if let Some(prev_tab) = tabs.tab(pid) {
                if let Some(wv) = prev_tab.webview.as_ref() {
                    let _ = wv.set_visible(false);
                    platform.set_low_memory_mode(wv, true);
                    if !prev_tab.is_playing_audio && !prev_tab.is_loading {
                        platform.set_suspended(wv, true);
                    }
                }
            }
        }
    }

    let pg_rect = page_rect(window, env.settings.show_bookmarks_bar, ui_state.is_fullscreen);
    let needs_create = tabs.tab(next_id).is_some_and(|t| t.webview.is_none());

    if needs_create {
        if let Some(tab) = tabs.tab_mut(next_id) {
            let url = tab.url.clone();
            match create_page_webview(
                window,
                web_context,
                next_id,
                &url,
                pg_rect,
                theme,
                env,
                platform,
            ) {
                Ok(wv) => {
                    tab.is_sleeping = false;
                    tab.webview = Some(wv);
                }
                Err(err) => {
                    eprintln!("[Lumen] Failed to create tab WebView: {err}");
                }
            }
        }
    } else if let Some(tab) = tabs.tab(next_id) {
        if let Some(wv) = tab.webview.as_ref() {
            platform.set_suspended(wv, false);
            platform.set_low_memory_mode(wv, false);
            let _ = wv.set_bounds(pg_rect);
            let _ = wv.set_visible(true);
            let _ = wv.focus();
        }
    }

    if ui_state.is_sidebar_expanded(tabs) {
        let _ = sidebar_wv.set_bounds(sidebar_rect(
            window,
            true,
            env.settings.show_bookmarks_bar,
        ));
    }
    if !ui_state.is_fullscreen {
        platform.bring_to_front(sidebar_wv);
    }
    if ui_state.needs_overlay_visible() {
        platform.bring_to_front(overlay_wv);
    }
}

fn build_ui_webview(
    window: &Window,
    web_context: &mut WebContext,
    html: &str,
    bounds: Rect,
    proxy: &EventLoopProxy<AppEvent>,
    platform: &dyn PlatformBackend,
) -> Result<WebView, Box<dyn std::error::Error>> {
    let ui_proxy = proxy.clone();
    let sc_proxy = proxy.clone();

    let mut builder = WebViewBuilder::new_with_web_context(web_context)
        .with_bounds(bounds)
        .with_transparent(true)
        .with_html(html)
        .with_ipc_handler(move |req| {
            let origin = req.uri().to_string();
            match parse_ui_command(&origin, req.body()) {
                Ok(cmd) => {
                    let _ = ui_proxy.send_event(AppEvent::Ui(cmd));
                }
                Err(err) => {
                    eprintln!("[Lumen IPC] {err}");
                }
            }
        })
        .with_devtools(cfg!(debug_assertions));

    #[cfg(target_os = "windows")]
    {
        builder = builder
            .with_browser_extensions_enabled(true)
            .with_additional_browser_args(LOW_RESOURCE_BROWSER_ARGS);
    }

    let wv = builder.build_as_child(window)?;
    platform.configure_chrome_webview(&wv);

    if let Err(err) = platform.install_shortcuts(
        &wv,
        Box::new(move |sc| {
            let _ = sc_proxy.send_event(AppEvent::Shortcut(sc));
        }),
    ) {
        eprintln!("[Lumen] UI shortcut hook warning: {err}");
    }

    Ok(wv)
}

#[allow(clippy::too_many_arguments)]
fn create_page_webview(
    window: &Window,
    web_context: &mut WebContext,
    tab_id: TabId,
    initial_url: &str,
    bounds: Rect,
    theme: Theme,
    env: &BrowserEnv,
    platform: &dyn PlatformBackend,
) -> Result<WebView, Box<dyn std::error::Error>> {
    let load_proxy = env.proxy.clone();
    let title_proxy = env.proxy.clone();
    let sc_proxy = env.proxy.clone();
    let fav_proxy = env.proxy.clone();
    let audio_proxy = env.proxy.clone();
    let newtab_proxy = env.proxy.clone();
    let popup_proxy = env.proxy.clone();
    let fs_proxy = env.proxy.clone();
    let err_proxy = env.proxy.clone();
    let crash_proxy = env.proxy.clone();
    let dl_proxy = env.proxy.clone();
    let perm_proxy = env.proxy.clone();
    let blk_proxy = env.proxy.clone();
    let proto_storage = Arc::clone(&env.storage);
    let proto_is_private = env.is_effective_private();
    let proto_profiles = Arc::clone(&env.profiles);
    let proto_proxy = env.proxy.clone();
    let pid_load = env.active_profile_id.clone();
    let pid_title = env.active_profile_id.clone();
    let pid_fav = env.active_profile_id.clone();
    let pid_audio = env.active_profile_id.clone();
    let pid_fs = env.active_profile_id.clone();
    let pid_err = env.active_profile_id.clone();
    let pid_crash = env.active_profile_id.clone();
    let pid_blk = env.active_profile_id.clone();

    let mut builder = WebViewBuilder::new_with_web_context(web_context)
        .with_bounds(bounds)
        .with_incognito(env.is_effective_private());

    #[cfg(target_os = "windows")]
    {
        builder = builder
            .with_theme(to_wry_theme(theme))
            .with_browser_extensions_enabled(true)
            .with_additional_browser_args(LOW_RESOURCE_BROWSER_ARGS);
        if let Some(pname) = env.active_profile_webview_name() {
            builder = builder.with_profile_name(pname);
        }
    }

    let webview = builder
        .with_custom_protocol("lumen".into(), move |_id, req| {
            serve_internal_page(req, &proto_storage, proto_is_private, &proto_profiles, &proto_proxy)
        })
        .with_url(initial_url)
        .with_navigation_handler(|target_url| {
            let lower = target_url.to_ascii_lowercase();
            lower.starts_with("https://")
                || lower.starts_with("http://")
                || lower.starts_with("lumen://")
                || lower.starts_with("chrome-extension://")
                || lower.starts_with("extension://")
                || lower.starts_with("about:")
                || lower.starts_with("blob:")
        })
        .with_on_page_load_handler(move |event, url| {
            let started = matches!(event, PageLoadEvent::Started);
            let _ = load_proxy.send_event(AppEvent::PageLoad {
                profile_id: pid_load.clone(),
                tab_id,
                started,
                url,
            });
        })
        .with_document_title_changed_handler(move |title| {
            let _ = title_proxy.send_event(AppEvent::TitleChanged {
                profile_id: pid_title.clone(),
                tab_id,
                title,
            });
        })
        .with_devtools(cfg!(debug_assertions))
        .build_as_child(window)?;

    if let Err(err) = platform.install_shortcuts(
        &webview,
        Box::new(move |sc| {
            let _ = sc_proxy.send_event(AppEvent::Shortcut(sc));
        }),
    ) {
        eprintln!("[Lumen] Page shortcut hook warning: {err}");
    }

    let callbacks = PageLifecycleCallbacks {
        on_favicon: Box::new(move |favicon| {
            let _ = fav_proxy.send_event(AppEvent::FaviconChanged {
                profile_id: pid_fav.clone(),
                tab_id,
                favicon,
            });
        }),
        on_audio_changed: Box::new(move |playing| {
            let _ = audio_proxy.send_event(AppEvent::AudioChanged {
                profile_id: pid_audio.clone(),
                tab_id,
                playing,
            });
        }),
        on_open_in_new_tab: Box::new(move |url| {
            let _ = newtab_proxy.send_event(AppEvent::OpenInNewTab { url });
        }),
        on_popup_blocked: Box::new(move || {
            let _ = popup_proxy.send_event(AppEvent::PopupBlocked);
        }),
        on_fullscreen_changed: Box::new(move |fullscreen| {
            let _ = fs_proxy.send_event(AppEvent::FullscreenChanged {
                profile_id: pid_fs.clone(),
                tab_id,
                fullscreen,
            });
        }),
        on_navigation_error: Box::new(move |url, error| {
            let _ = err_proxy.send_event(AppEvent::NavigationError {
                profile_id: pid_err.clone(),
                tab_id,
                url,
                error,
            });
        }),
        on_process_failed: Box::new(move |reason| {
            let _ = crash_proxy.send_event(AppEvent::ProcessFailed {
                profile_id: pid_crash.clone(),
                tab_id,
                reason,
            });
        }),
        on_download_event: Box::new(move |ev| {
            let _ = dl_proxy.send_event(AppEvent::DownloadEvent(ev));
        }),
        on_permission_request: Box::new(move |req| {
            let _ = perm_proxy.send_event(AppEvent::PermissionRequest(req));
        }),
    };

    if let Err(err) = platform.install_page_hooks(
        &webview,
        Arc::clone(&env.adblock),
        Arc::clone(&env.storage),
        Arc::clone(&env.block_popups),
        Box::new(move || {
            let _ = blk_proxy.send_event(AppEvent::AdBlocked {
                profile_id: pid_blk.clone(),
                tab_id,
            });
        }),
        callbacks,
    ) {
        eprintln!("[Lumen] Page hook warning: {err}");
    }

    Ok(webview)
}

fn serve_internal_page(
    req: Request<Vec<u8>>,
    storage: &StorageService,
    is_private: bool,
    profiles: &Arc<Mutex<ProfileManager>>,
    proxy: &EventLoopProxy<AppEvent>,
) -> Response<Cow<'static, [u8]>> {
    let path = req.uri().path();
    let method = req.method().clone();

    if path == "/icon.png" && method == Method::GET {
        return Response::builder()
            .status(200)
            .header(CONTENT_TYPE, HeaderValue::from_static("image/png"))
            .body(Cow::Borrowed(LUMEN_ICON_PNG))
            .expect("valid png icon response");
    }

    if path == "/favicon.ico" && method == Method::GET {
        return Response::builder()
            .status(200)
            .header(CONTENT_TYPE, HeaderValue::from_static("image/x-icon"))
            .body(Cow::Borrowed(LUMEN_ICON_ICO))
            .expect("valid ico response");
    }

    if path == "/api/newtab-data" && method == Method::GET {
        let settings = storage.load_settings();
        let search_template = match settings.search_engine {
            SearchEngine::DuckDuckGo => "https://duckduckgo.com/?q=",
            SearchEngine::Google => "https://www.google.com/search?q=",
            SearchEngine::Brave => "https://search.brave.com/search?q=",
            SearchEngine::Bing => "https://www.bing.com/search?q=",
        };
        let payload = serde_json::json!({
            "searchTemplate": search_template,
            "favorites": settings.favorites,
        });
        return json_response(200, payload.to_string().into_bytes());
    }

    if path == "/api/settings" && method == Method::GET {
        let settings = storage.load_settings();
        let bytes = serde_json::to_vec(&settings).unwrap_or_else(|_| b"{}".to_vec());
        return json_response(200, bytes);
    }

    if path == "/api/settings" && method == Method::POST {
        return match serde_json::from_slice::<BrowserSettings>(req.body()) {
            Ok(mut parsed) => {
                parsed.favorites.truncate(8);
                parsed.tab_sleep_minutes = parsed.tab_sleep_minutes.clamp(1, 240);
                storage.save_settings(&parsed);
                let _ = proxy.send_event(AppEvent::SettingsUpdated(parsed));
                json_response(200, br#"{"ok":true}"#.to_vec())
            }
            Err(_) => json_response(400, br#"{"ok":false,"error":"invalid json"}"#.to_vec()),
        };
    }

    if path == "/api/history" && method == Method::GET {
        let q = req
            .uri()
            .query()
            .and_then(|qs| {
                url::form_urlencoded::parse(qs.as_bytes())
                    .find(|(k, _)| k == "q")
                    .map(|(_, v)| v.into_owned())
            })
            .unwrap_or_default();
        let rows = storage.search_history(&q, 150);
        let bytes = serde_json::to_vec(&rows).unwrap_or_else(|_| b"[]".to_vec());
        return json_response(200, bytes);
    }

    if path == "/api/history/delete" && method == Method::POST {
        let id = req
            .uri()
            .query()
            .and_then(|qs| {
                url::form_urlencoded::parse(qs.as_bytes())
                    .find(|(k, _)| k == "id")
                    .and_then(|(_, v)| v.parse::<i64>().ok())
            });
        if let Some(entry_id) = id {
            storage.delete_history_entry(entry_id);
        }
        return json_response(200, br#"{"ok":true}"#.to_vec());
    }

    if path == "/api/clear-data" && method == Method::POST {
        storage.clear_history();
        let _ = proxy.send_event(AppEvent::ClearBrowsingData);
        return json_response(200, br#"{"ok":true}"#.to_vec());
    }

    if path == "/api/profiles" && method == Method::GET {
        let Ok(mgr) = profiles.lock() else {
            return json_response(500, br#"{"ok":false}"#.to_vec());
        };
        let payload = serde_json::json!({
            "activeId": mgr.active_id(),
            "profiles": mgr.profiles(),
        });
        return json_response(200, payload.to_string().into_bytes());
    }

    if path == "/api/profiles" && method == Method::POST {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct CreateProfileReq {
            name: String,
            #[serde(default)]
            is_incognito: bool,
            #[serde(default)]
            color_a: Option<String>,
            #[serde(default)]
            color_b: Option<String>,
        }
        return match serde_json::from_slice::<CreateProfileReq>(req.body()) {
            Ok(parsed) => {
                let Ok(mut mgr) = profiles.lock() else {
                    return json_response(500, br#"{"ok":false}"#.to_vec());
                };
                let created = mgr.create_profile(
                    &parsed.name,
                    parsed.color_a,
                    parsed.color_b,
                    parsed.is_incognito,
                );
                let _ = proxy.send_event(AppEvent::ProfilesChanged);
                let bytes = serde_json::to_vec(&created).unwrap_or_else(|_| b"{}".to_vec());
                json_response(200, bytes)
            }
            Err(_) => json_response(400, br#"{"ok":false,"error":"invalid json"}"#.to_vec()),
        };
    }

    if path == "/api/profiles/switch" && method == Method::POST {
        let id = req
            .uri()
            .query()
            .and_then(|qs| {
                url::form_urlencoded::parse(qs.as_bytes())
                    .find(|(k, _)| k == "id")
                    .map(|(_, v)| v.into_owned())
            })
            .unwrap_or_default();
        if id.is_empty() {
            return json_response(400, br#"{"ok":false,"error":"missing id"}"#.to_vec());
        }
        let _ = proxy.send_event(AppEvent::SwitchProfile { id });
        return json_response(200, br#"{"ok":true}"#.to_vec());
    }

    if path == "/api/profiles/delete" && method == Method::POST {
        let id = req
            .uri()
            .query()
            .and_then(|qs| {
                url::form_urlencoded::parse(qs.as_bytes())
                    .find(|(k, _)| k == "id")
                    .map(|(_, v)| v.into_owned())
            })
            .unwrap_or_default();
        if id.is_empty() {
            return json_response(400, br#"{"ok":false,"error":"missing id"}"#.to_vec());
        }
        let Ok(mut mgr) = profiles.lock() else {
            return json_response(500, br#"{"ok":false}"#.to_vec());
        };
        let prev_active = mgr.active_id().to_string();
        let ok = mgr.delete_profile(&id);
        let next_active = mgr.active_id().to_string();
        drop(mgr);
        if ok {
            if prev_active == id && next_active != id {
                let _ = proxy.send_event(AppEvent::SwitchProfile { id: next_active });
            }
            let _ = proxy.send_event(AppEvent::DeleteProfileRuntime { id });
        }
        return json_response(
            200,
            serde_json::json!({ "ok": ok }).to_string().into_bytes(),
        );
    }

    let html = match path {
        "/newtab" | "/" | "" => NEWTAB_HTML,
        "/adblock-test" => ADBLOCK_TEST_HTML,
        "/settings" => SETTINGS_HTML,
        "/history" => HISTORY_HTML,
        _ => "<!DOCTYPE html><html><body><h2>404 - Page Not Found</h2></body></html>",
    };

    let body: Cow<'static, [u8]> = if is_private {
        Cow::Owned(
            html.replacen("<html lang=\"en\">", "<html lang=\"en\" data-private=\"true\">", 1)
                .into_bytes(),
        )
    } else {
        Cow::Borrowed(html.as_bytes())
    };

    Response::builder()
        .status(200)
        .header(CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"))
        .body(body)
        .expect("valid internal response")
}

fn json_response(status: u16, body: Vec<u8>) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"))
        .body(Cow::Owned(body))
        .expect("valid json response")
}

fn toolbar_rect(window: &Window, show_bookmarks_bar: bool) -> Rect {
    let size = window.inner_size();
    let scale = window.scale_factor();
    let toolbar_h =
        ((toolbar_height_logical(show_bookmarks_bar) * scale).round() as u32).min(size.height);
    Rect {
        position: PhysicalPosition::new(0, 0).into(),
        size: PhysicalSize::new(size.width, toolbar_h).into(),
    }
}

fn sidebar_rect(window: &Window, expanded: bool, show_bookmarks_bar: bool) -> Rect {
    let size = window.inner_size();
    let scale = window.scale_factor();
    let toolbar_h =
        ((toolbar_height_logical(show_bookmarks_bar) * scale).round() as u32).min(size.height);
    let logical_w = if expanded {
        SIDEBAR_EXPANDED_LOGICAL
    } else {
        SIDEBAR_COLLAPSED_LOGICAL
    };
    let sidebar_w = ((logical_w * scale).round() as u32).min(size.width);
    Rect {
        position: PhysicalPosition::new(0, toolbar_h as i32).into(),
        size: PhysicalSize::new(sidebar_w, size.height.saturating_sub(toolbar_h)).into(),
    }
}

fn page_rect(window: &Window, show_bookmarks_bar: bool, is_fullscreen: bool) -> Rect {
    let size = window.inner_size();
    if is_fullscreen {
        return Rect {
            position: PhysicalPosition::new(0, 0).into(),
            size: PhysicalSize::new(size.width, size.height).into(),
        };
    }
    let scale = window.scale_factor();
    let toolbar_h =
        ((toolbar_height_logical(show_bookmarks_bar) * scale).round() as u32).min(size.height);
    let rail_w = ((SIDEBAR_COLLAPSED_LOGICAL * scale).round() as u32).min(size.width);
    Rect {
        position: PhysicalPosition::new(rail_w as i32, toolbar_h as i32).into(),
        size: PhysicalSize::new(
            size.width.saturating_sub(rail_w),
            size.height.saturating_sub(toolbar_h),
        )
        .into(),
    }
}

fn overlay_modal_rect(window: &Window, show_bookmarks_bar: bool) -> Rect {
    let size = window.inner_size();
    let scale = window.scale_factor();
    let toolbar_h =
        ((toolbar_height_logical(show_bookmarks_bar) * scale).round() as u32).min(size.height);
    Rect {
        position: PhysicalPosition::new(0, toolbar_h as i32).into(),
        size: PhysicalSize::new(size.width, size.height.saturating_sub(toolbar_h)).into(),
    }
}

fn overlay_corner_rect(
    window: &Window,
    show_bookmarks_bar: bool,
    find_bar_visible: bool,
    frame_hud_visible: bool,
) -> Rect {
    let size = window.inner_size();
    let scale = window.scale_factor();
    let toolbar_h =
        ((toolbar_height_logical(show_bookmarks_bar) * scale).round() as u32).min(size.height);
    let logical_w = if find_bar_visible { 336.0 } else { 252.0 };
    let logical_h = if frame_hud_visible && find_bar_visible {
        220.0
    } else if frame_hud_visible {
        162.0
    } else {
        56.0
    };
    let hud_w = ((logical_w * scale).round() as u32).min(size.width);
    let hud_h = ((logical_h * scale).round() as u32).min(size.height.saturating_sub(toolbar_h));
    Rect {
        position: PhysicalPosition::new(size.width.saturating_sub(hud_w) as i32, toolbar_h as i32)
            .into(),
        size: PhysicalSize::new(hud_w, hud_h).into(),
    }
}

fn sync_overlay_visibility(
    window: &Window,
    ui_state: &AppUiState,
    settings: &BrowserSettings,
    overlay_wv: &WebView,
    platform: &dyn PlatformBackend,
) {
    if !ui_state.needs_overlay_visible() {
        let _ = overlay_wv.set_visible(false);
        platform.set_low_memory_mode(overlay_wv, true);
        return;
    }
    platform.set_low_memory_mode(overlay_wv, false);
    let rect = if ui_state.has_modal_overlay() {
        overlay_modal_rect(window, settings.show_bookmarks_bar)
    } else {
        overlay_corner_rect(
            window,
            settings.show_bookmarks_bar,
            ui_state.find_bar_visible,
            ui_state.frame_hud_visible,
        )
    };
    let _ = overlay_wv.set_bounds(rect);
    let _ = overlay_wv.set_visible(true);
    platform.bring_to_front(overlay_wv);
}

#[allow(clippy::too_many_arguments)]
fn sync_all_bounds(
    window: &Window,
    tabs: &TabManager,
    ui_state: &AppUiState,
    settings: &BrowserSettings,
    toolbar_wv: &WebView,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    platform: &dyn PlatformBackend,
) {
    let show_bm = settings.show_bookmarks_bar;
    if !ui_state.is_fullscreen {
        let _ = toolbar_wv.set_bounds(toolbar_rect(window, show_bm));
        let _ = sidebar_wv.set_bounds(sidebar_rect(
            window,
            ui_state.is_sidebar_expanded(tabs),
            show_bm,
        ));
    }
    let pg = page_rect(window, show_bm, ui_state.is_fullscreen);
    if let Some(wv) = tabs.active_tab().webview.as_ref() {
        let _ = wv.set_bounds(pg);
    }
    if !ui_state.is_fullscreen {
        platform.bring_to_front(sidebar_wv);
    }
    sync_overlay_visibility(window, ui_state, settings, overlay_wv, platform);
}

#[allow(clippy::too_many_arguments)]
fn push_all_ui(
    window: &Window,
    tabs: &TabManager,
    ui_state: &AppUiState,
    env: &BrowserEnv,
    toolbar_wv: &WebView,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    theme: Theme,
    platform: &dyn PlatformBackend,
) {
    push_toolbar_state(window, tabs, ui_state, env, toolbar_wv, theme, platform);
    push_sidebar_state(tabs, ui_state, env, sidebar_wv, theme, platform);
    push_overlay_state(tabs, ui_state, env, overlay_wv, theme, platform);
}

fn push_toolbar_state(
    window: &Window,
    tabs: &TabManager,
    ui_state: &AppUiState,
    env: &BrowserEnv,
    toolbar_wv: &WebView,
    theme: Theme,
    platform: &dyn PlatformBackend,
) {
    let tab = tabs.active_tab();
    let (display_url, is_new_tab) = tab.display_url();
    let acc = resolve_accessibility(platform, &env.settings);
    let host = host_from_url(&tab.url);
    let bookmarks = if env.settings.show_bookmarks_bar {
        env.storage.list_bookmarks()
    } else {
        Vec::new()
    };
    let profile_name = env
        .profiles
        .lock()
        .ok()
        .and_then(|g| g.get(&env.active_profile_id).map(|p| p.name.clone()))
        .unwrap_or_else(|| "Personal".to_string());
    let state = ToolbarState {
        url: display_url,
        is_new_tab,
        is_loading: tab.is_loading,
        can_go_back: tab.can_go_back,
        can_go_forward: tab.can_go_forward,
        is_secure: tab.is_secure(),
        is_maximized: window.is_maximized(),
        sidebar_expanded: ui_state.is_sidebar_expanded(tabs),
        shield_active: env.adblock.is_enabled_for_host(&host),
        blocked_count: if platform.supports_request_counting() {
            Some(tab.blocked_count)
        } else {
            None
        },
        is_bookmarked: !is_new_tab && env.storage.is_bookmarked(&tab.url),
        show_bookmarks_bar: env.settings.show_bookmarks_bar,
        bookmarks,
        has_downloads: !env.downloads.items().is_empty(),
        downloading_active: env.downloads.has_active(),
        ext_count: env.extensions.items().iter().filter(|e| e.enabled).count(),
        is_private: env.is_effective_private(),
        zoom_pct: (tab.zoom_factor * 100.0).round() as u32,
        profile_id: env.active_profile_id.clone(),
        profile_name,
        theme: theme_str(theme),
        reduce_motion: acc.reduce_motion,
        reduce_transparency: acc.reduce_transparency,
    };

    if let Ok(json) = serde_json::to_string(&state) {
        let mut prev = ui_state.last_toolbar_json.borrow_mut();
        if *prev != json {
            let _ = toolbar_wv.evaluate_script(&format!(
                "window.__lumenApplyToolbar && window.__lumenApplyToolbar({json});"
            ));
            *prev = json;
        }
    }
}

fn push_sidebar_state(
    tabs: &TabManager,
    ui_state: &AppUiState,
    env: &BrowserEnv,
    sidebar_wv: &WebView,
    theme: Theme,
    platform: &dyn PlatformBackend,
) {
    let acc = resolve_accessibility(platform, &env.settings);
    let active_id = tabs.active_id();
    let snapshots = tabs
        .tabs()
        .iter()
        .map(|tab| tab_snapshot(tab, tab.id == active_id, &env.adblock))
        .collect();

    let state = SidebarState {
        tabs: snapshots,
        expanded: ui_state.is_sidebar_expanded(tabs),
        can_reopen_closed: tabs.can_reopen_closed(),
        is_private: env.is_effective_private(),
        theme: theme_str(theme),
        reduce_motion: acc.reduce_motion,
        reduce_transparency: acc.reduce_transparency,
    };

    if let Ok(json) = serde_json::to_string(&state) {
        let mut prev = ui_state.last_sidebar_json.borrow_mut();
        if *prev != json {
            let _ = sidebar_wv.evaluate_script(&format!(
                "window.__lumenApplySidebar && window.__lumenApplySidebar({json});"
            ));
            *prev = json;
        }
    }
}

fn push_overlay_state(
    tabs: &TabManager,
    ui_state: &AppUiState,
    env: &BrowserEnv,
    overlay_wv: &WebView,
    theme: Theme,
    platform: &dyn PlatformBackend,
) {
    if !ui_state.needs_overlay_visible() && ui_state.last_overlay_json.borrow().is_empty() {
        return;
    }
    let acc = resolve_accessibility(platform, &env.settings);
    let shield_panel = if ui_state.shield_panel_open {
        let tab = tabs.active_tab();
        let site_host = host_from_url(&tab.url);
        let status = env.adblock.status();
        let site_enabled = site_host.is_empty() || !status.disabled_hosts.contains(&site_host);
        Some(ShieldPanelPayload {
            site_host,
            global_enabled: status.global_enabled,
            site_enabled,
            blocked_count: if platform.supports_request_counting() {
                Some(tab.blocked_count)
            } else {
                None
            },
            engine_ready: status.engine_ready,
            updating: status.updating,
            last_updated_secs: status.last_updated_secs,
            last_error: status.last_error,
            loaded_lists: status.loaded_lists,
            custom_rules: status.custom_rules,
            lists: FILTER_LISTS
                .iter()
                .map(|m| ShieldListInfo {
                    name: m.name,
                    license: m.license,
                })
                .collect(),
            youtube_logs: tab.youtube_logs.clone(),
        })
    } else {
        None
    };

    let downloads_panel = if ui_state.downloads_panel_open {
        Some(env.downloads.items().to_vec())
    } else {
        None
    };

    let find_bar = if ui_state.find_bar_visible {
        Some(FindBarPayload { visible: true })
    } else {
        None
    };

    let profile_wheel = if ui_state.profile_wheel_open {
        env.profiles.lock().ok().map(|mgr| ProfileWheelPayload {
            hold_mode: false,
            active_id: env.active_profile_id.clone(),
            profiles: mgr
                .profiles()
                .iter()
                .map(|p| {
                    let is_active = p.id == env.active_profile_id;
                    let open_tabs = if is_active {
                        tabs.tabs().len()
                    } else {
                        env.inactive_profiles
                            .get(&p.id)
                            .map(|r| r.tabs.tabs().len())
                            .unwrap_or(0)
                    };
                    ProfileCardPayload {
                        id: p.id.clone(),
                        name: p.name.clone(),
                        subtitle: p.subtitle.clone(),
                        color_a: p.color_a.clone(),
                        color_b: p.color_b.clone(),
                        is_incognito: p.is_incognito,
                        is_default: p.is_default,
                        is_active,
                        open_tabs,
                    }
                })
                .collect(),
        })
    } else {
        None
    };

    let extensions_panel = if ui_state.extensions_panel_open {
        let items = env
            .extensions
            .items()
            .iter()
            .map(|rec| {
                let make_ext_url = |rel_opt: &Option<String>| -> Option<String> {
                    if rec.webview_id.is_empty() {
                        return None;
                    }
                    rel_opt.as_ref().map(|rel| {
                        format!(
                            "chrome-extension://{}/{}",
                            rec.webview_id,
                            rel.trim_start_matches('/')
                        )
                    })
                };
                ExtensionCardPayload {
                    id: rec.id.clone(),
                    webview_id: rec.webview_id.clone(),
                    name: rec.name.clone(),
                    version: rec.version.clone(),
                    description: rec.description.clone(),
                    enabled: rec.enabled,
                    popup_url: make_ext_url(&rec.popup_rel),
                    options_url: make_ext_url(&rec.options_rel),
                    icon_data_url: rec.icon_data_url.clone(),
                    color_a: rec.color_a.clone(),
                    color_b: rec.color_b.clone(),
                }
            })
            .collect();
        Some(ExtensionsPanelPayload {
            items,
            discovered: env.discovered_extensions.clone(),
            busy: ui_state.ext_busy,
            status_msg: ui_state.ext_status_msg.clone(),
            error_msg: ui_state.ext_error_msg.clone(),
        })
    } else {
        None
    };

    let state = OverlayState {
        is_private: env.is_effective_private(),
        theme: theme_str(theme),
        reduce_motion: acc.reduce_motion,
        reduce_transparency: acc.reduce_transparency,
        context_menu: ui_state.context_menu.clone(),
        suggestions: ui_state.suggestions.clone(),
        shield_panel,
        downloads_panel,
        find_bar,
        permission_prompt: ui_state.permission_queue.front().cloned(),
        profile_wheel,
        profile_transition: ui_state.profile_transition.clone(),
        extensions_panel,
        frame_stats: ui_state.frame_stats(),
    };

    if let Ok(json) = serde_json::to_string(&state) {
        let mut prev = ui_state.last_overlay_json.borrow_mut();
        if *prev != json {
            let _ = overlay_wv.evaluate_script(&format!(
                "window.__lumenApplyOverlay && window.__lumenApplyOverlay({json});"
            ));
            if ui_state.needs_overlay_visible() {
                *prev = json;
            } else {
                prev.clear();
            }
        }
    }
}

fn probe_youtube_logs(
    profile_id: &str,
    tab_id: TabId,
    wv: &WebView,
    proxy: &EventLoopProxy<AppEvent>,
) {
    let p = proxy.clone();
    let pid = profile_id.to_string();
    let _ = wv.evaluate_script_with_callback("window.__lumenYtLog || []", move |raw_json| {
        let _ = p.send_event(AppEvent::YoutubeLogProbeResult {
            profile_id: pid.clone(),
            tab_id,
            raw_json,
        });
    });
}

fn build_suggestions(
    query: &str,
    tabs: &TabManager,
    storage: &StorageService,
    engine: SearchEngine,
    online_terms: &[String],
) -> Vec<SuggestionItem> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let q_lower = q.to_ascii_lowercase();
    let mut items = Vec::new();
    let mut seen_targets = std::collections::HashSet::new();

    for tab in tabs.tabs() {
        if tab.id == tabs.active_id() || tab.is_new_tab() {
            continue;
        }
        if tab.title.to_ascii_lowercase().contains(&q_lower)
            || tab.url.to_ascii_lowercase().contains(&q_lower)
        {
            seen_targets.insert(tab.url.clone());
            items.push(SuggestionItem {
                kind: "Tab",
                title: tab.title.clone(),
                subtitle: tab.display_url().0,
                target: tab.url.clone(),
                tab_id: Some(tab.id),
            });
            if items.len() >= 2 {
                break;
            }
        }
    }

    for bm in storage.search_bookmarks(q, 3) {
        if seen_targets.insert(bm.url.clone()) {
            items.push(SuggestionItem {
                kind: "Bookmark",
                title: bm.title,
                subtitle: bm.url.clone(),
                target: bm.url,
                tab_id: None,
            });
        }
    }

    for hist in storage.search_history(q, 4) {
        if items.len() >= 7 {
            break;
        }
        if seen_targets.insert(hist.url.clone()) {
            items.push(SuggestionItem {
                kind: "History",
                title: hist.title,
                subtitle: hist.url.clone(),
                target: hist.url,
                tab_id: None,
            });
        }
    }

    if let Some(resolved) = resolve_omnibox_input(q, engine) {
        let is_search = resolved.contains("?q=");
        items.push(SuggestionItem {
            kind: if is_search { "Search" } else { "Go" },
            title: q.to_string(),
            subtitle: resolved,
            target: q.to_string(),
            tab_id: None,
        });
    }

    for term in online_terms {
        if items.len() >= 9 {
            break;
        }
        if !term.eq_ignore_ascii_case(q) {
            items.push(SuggestionItem {
                kind: "Search",
                title: term.clone(),
                subtitle: engine.search_url(term),
                target: term.clone(),
                tab_id: None,
            });
        }
    }

    items
}

fn set_background_blur(tabs: &TabManager, sidebar_wv: &WebView, blurred: bool) {
    let sidebar_script = if blurred {
        "(function(){var p=document.head||document.documentElement;if(!p)return;var s=document.getElementById('lumen-wheel-blur');if(!s){s=document.createElement('style');s.id='lumen-wheel-blur';p.appendChild(s);}s.textContent='#sidebar .sidebar-inner{filter:blur(10px) brightness(0.84)!important;transition:filter 180ms cubic-bezier(0.22,1,0.36,1)!important;}';})();"
    } else {
        "(function(){var s=document.getElementById('lumen-wheel-blur');if(s)s.remove();})();"
    };
    let page_script = if blurred {
        "(function(){var p=document.head||document.documentElement;if(!p)return;var s=document.getElementById('lumen-wheel-blur');if(!s){s=document.createElement('style');s.id='lumen-wheel-blur';p.appendChild(s);}s.textContent='html{overflow:hidden!important;}body{filter:blur(12px) saturate(1.12) brightness(0.86)!important;transition:filter 180ms cubic-bezier(0.22,1,0.36,1)!important;}';})();"
    } else {
        "(function(){var s=document.getElementById('lumen-wheel-blur');if(s)s.remove();})();"
    };
    let _ = sidebar_wv.evaluate_script(sidebar_script);
    if let Some(wv) = tabs.active_tab().webview.as_ref() {
        let _ = wv.evaluate_script(page_script);
    }
}

fn fetch_online_suggestions(query: &str) -> Vec<String> {
    let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    let req_url = format!("https://duckduckgo.com/ac/?q={encoded}&type=list");
    let agent = build_suggestions_agent();
    let Ok(mut resp) = agent.get(&req_url).call() else {
        return Vec::new();
    };
    let Ok(body) = resp.body_mut().read_to_string() else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&body) else {
        return Vec::new();
    };
    val.get(1)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .take(4)
                .collect()
        })
        .unwrap_or_default()
}

fn tab_snapshot(tab: &Tab, is_active: bool, adblock: &AdblockService) -> TabSnapshot {
    let (clean_url, is_new_tab) = tab.display_url();
    let host = Url::parse(&clean_url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| "New Tab".to_string());
    let stripped = host.strip_prefix("www.").unwrap_or(&host);
    let monogram = stripped
        .chars()
        .next()
        .map(|c| c.to_ascii_uppercase().to_string())
        .unwrap_or_else(|| "L".to_string());

    TabSnapshot {
        id: tab.id,
        title: tab.title.clone(),
        host_label: stripped.to_string(),
        monogram,
        favicon: tab.favicon.clone(),
        is_active,
        is_loading: tab.is_loading,
        is_pinned: tab.is_pinned,
        is_playing_audio: tab.is_playing_audio,
        is_sleeping: tab.is_sleeping,
        is_new_tab,
        blocked_count: tab.blocked_count,
        shield_active: is_new_tab || adblock.is_enabled_for_host(&host),
    }
}

fn persist_session(env: &BrowserEnv, tabs: &TabManager) {
    if env.is_effective_private() || !env.settings.restore_session {
        return;
    }
    let active_id = tabs.active_id();
    let snapshot: Vec<SavedSessionTab> = tabs
        .tabs()
        .iter()
        .map(|t| SavedSessionTab {
            url: t.url.clone(),
            title: t.title.clone(),
            is_pinned: t.is_pinned,
            is_active: t.id == active_id,
        })
        .collect();
    env.storage.save_session(&snapshot);
}

fn resolve_theme(os_theme: Theme, pref: &ThemePreference) -> Theme {
    match pref {
        ThemePreference::Light => Theme::Light,
        ThemePreference::Dark => Theme::Dark,
        ThemePreference::System => os_theme,
    }
}

fn resolve_effective_theme(os_theme: Theme, pref: &ThemePreference, is_private: bool) -> Theme {
    if is_private {
        Theme::Dark
    } else {
        resolve_theme(os_theme, pref)
    }
}

fn resolve_accessibility(
    platform: &dyn PlatformBackend,
    settings: &BrowserSettings,
) -> SystemAccessibility {
    let mut acc = platform.system_accessibility();
    if let Some(m) = settings.reduce_motion {
        acc.reduce_motion = m;
    }
    if let Some(t) = settings.reduce_transparency {
        acc.reduce_transparency = t;
    }
    acc
}

fn render_error_html(url: &str, error: &str) -> String {
    let esc_url = html_escape(url);
    let esc_err = html_escape(error);
    let http_fallback = if let Some(rest) = url.strip_prefix("https://") {
        let http_url = html_escape(&format!("http://{rest}"));
        format!(r#"<a class="btn" href="{http_url}">Open over HTTP</a>"#)
    } else {
        String::new()
    };
    format!(
        r#"<!DOCTYPE html><html lang="en"><head><meta charset="UTF-8"/><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline';"/><title>Can't Reach Page</title><style>
body{{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;background:#F5F5F7;color:#1D1D1F;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif;padding:24px}}
@media(prefers-color-scheme:dark){{body{{background:#1E1E1E;color:#F5F5F7}}.card{{background:#2C2C2E}}}}
.card{{max-width:460px;width:100%;background:#FFF;border-radius:14px;padding:24px;box-shadow:0 4px 20px rgba(0,0,0,.1)}}
h1{{margin:0 0 8px;font-size:18px}}p{{margin:0 0 10px;color:#8E8E93;font-size:13px;word-break:break-word}}.actions{{display:flex;gap:8px;margin-top:16px}}
.btn{{display:inline-block;padding:8px 14px;border-radius:8px;background:#007AFF;color:#FFF;text-decoration:none;font-size:13px;font-weight:500}}
.btn.alt{{background:rgba(128,128,128,.2);color:inherit}}</style></head>
<body><div class="card"><h1>This page can't be reached</h1><p>{esc_url}</p><p>{esc_err}</p><div class="actions"><a class="btn" href="{esc_url}">Try Again</a>{http_fallback}</div></div></body></html>"#
    )
}

fn render_crash_html(url: &str, reason: &str) -> String {
    let esc_url = html_escape(url);
    let esc_reason = html_escape(reason);
    format!(
        r#"<!DOCTYPE html><html lang="en"><head><meta charset="UTF-8"/><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline';"/><title>Tab Crashed</title><style>
body{{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;background:#F5F5F7;color:#1D1D1F;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif;padding:24px}}
@media(prefers-color-scheme:dark){{body{{background:#1E1E1E;color:#F5F5F7}}.card{{background:#2C2C2E}}}}
.card{{max-width:460px;width:100%;background:#FFF;border-radius:14px;padding:24px;box-shadow:0 4px 20px rgba(0,0,0,.1)}}
h1{{margin:0 0 8px;font-size:18px}}p{{margin:0 0 10px;color:#8E8E93;font-size:13px;word-break:break-word}}
.btn{{display:inline-block;margin-top:8px;padding:8px 14px;border-radius:8px;background:#007AFF;color:#FFF;text-decoration:none;font-size:13px;font-weight:500}}</style></head>
<body><div class="card"><h1>Aw, this tab stopped working</h1><p>{esc_reason}</p><a class="btn" href="{esc_url}">Reload Tab</a></div></body></html>"#
    )
}

fn html_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn update_window_title(window: &Window, tab: &Tab, profile_label: Option<&str>) {
    let suffix = match profile_label {
        Some(label) if !label.is_empty() => format!("Lumen ({label})"),
        _ => "Lumen".to_string(),
    };
    let title_text = if tab.title.is_empty() {
        suffix
    } else {
        format!("{} — {suffix}", tab.title)
    };
    window.set_title(&title_text);
}

fn theme_str(theme: Theme) -> &'static str {
    match theme {
        Theme::Dark => "dark",
        _ => "light",
    }
}

fn to_wry_theme(theme: Theme) -> WryTheme {
    match theme {
        Theme::Dark => WryTheme::Dark,
        Theme::Light => WryTheme::Light,
        _ => WryTheme::Auto,
    }
}

fn app_data_root() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Lumen")
}

fn load_app_icon() -> Option<Icon> {
    Icon::from_rgba(LUMEN_ICON_RGBA.to_vec(), 64, 64).ok()
}

fn webview_data_dir() -> PathBuf {
    app_data_root().join("WebView2")
}

fn build_suggestions_agent() -> ureq::Agent {
    let tls_config = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls_config)
        .timeout_connect(Some(Duration::from_millis(1500)))
        .timeout_global(Some(Duration::from_millis(2500)))
        .user_agent("Lumen/0.1")
        .build()
        .into()
}

fn collect_startup_urls() -> Vec<String> {
    let mut out = Vec::new();
    for arg in std::env::args().skip(1) {
        if arg.starts_with('-') {
            continue;
        }
        let lower = arg.to_ascii_lowercase();
        if lower.starts_with("https://")
            || lower.starts_with("http://")
            || lower.starts_with("file://")
        {
            out.push(arg);
        } else {
            let p = PathBuf::from(&arg);
            if p.is_file() {
                if let Ok(url) = Url::from_file_path(&p) {
                    out.push(url.to_string());
                }
            }
        }
    }
    out
}

fn adblock_data_dir() -> PathBuf {
    app_data_root().join("adblock")
}

#[allow(clippy::too_many_arguments)]
fn toggle_extensions_panel(
    window: &Window,
    tabs: &TabManager,
    ui_state: &mut AppUiState,
    env: &mut BrowserEnv,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    current_theme: Theme,
    platform: &dyn PlatformBackend,
) {
    let next = !ui_state.extensions_panel_open;
    clear_transient_modals(tabs, ui_state, sidebar_wv);
    ui_state.extensions_panel_open = next;
    if next {
        ui_state.ext_error_msg = None;
        env.discovered_extensions = env.extensions.scan_desktop_extensions();
        ensure_profile_extensions_loaded(tabs.active_tab().webview.as_ref(), env, platform);
    }
    set_background_blur(tabs, sidebar_wv, ui_state.extensions_panel_open);
    sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
    push_overlay_state(tabs, ui_state, env, overlay_wv, current_theme, platform);
    if ui_state.extensions_panel_open {
        let _ = overlay_wv.focus();
    } else if let Some(wv) = tabs.active_tab().webview.as_ref() {
        let _ = wv.focus();
    }
}

fn clear_transient_modals(tabs: &TabManager, ui_state: &mut AppUiState, sidebar_wv: &WebView) -> bool {
    let had_blur = ui_state.profile_wheel_open || ui_state.extensions_panel_open;
    ui_state.context_menu = None;
    ui_state.shield_panel_open = false;
    ui_state.downloads_panel_open = false;
    ui_state.profile_wheel_open = false;
    ui_state.extensions_panel_open = false;
    ui_state.suggestions = None;
    if had_blur {
        set_background_blur(tabs, sidebar_wv, false);
    }
    had_blur
}

#[allow(clippy::too_many_arguments)]
fn finalize_local_extension_install(
    res: Result<InstalledExtensionRecord, String>,
    window: &Window,
    tabs: &TabManager,
    ui_state: &mut AppUiState,
    env: &BrowserEnv,
    toolbar_wv: &WebView,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    current_theme: Theme,
    platform: &dyn PlatformBackend,
) {
    ui_state.ext_error_msg = None;
    match res {
        Ok(rec) => {
            ui_state.ext_busy = true;
            ui_state.ext_status_msg = Some(format!("Installing {}...", rec.name));
            if let Some(wv) = tabs.active_tab().webview.as_ref() {
                attach_extension_record(
                    env.active_profile_id.clone(),
                    &rec,
                    wv,
                    platform,
                    env.proxy.clone(),
                    true,
                );
            } else {
                ui_state.ext_busy = false;
                ui_state.ext_status_msg = Some(format!("Installed {}", rec.name));
            }
        }
        Err(err) => {
            ui_state.ext_status_msg = None;
            ui_state.ext_error_msg = Some(err);
        }
    }
    push_all_ui(
        window,
        tabs,
        ui_state,
        env,
        toolbar_wv,
        sidebar_wv,
        overlay_wv,
        current_theme,
        platform,
    );
}

fn attach_extension_record(
    profile_id: String,
    rec: &InstalledExtensionRecord,
    wv: &WebView,
    platform: &dyn PlatformBackend,
    proxy: EventLoopProxy<AppEvent>,
    announce: bool,
) {
    let local_id = rec.id.clone();
    let target_enabled = rec.enabled;
    platform.install_browser_extension(
        wv,
        Path::new(&rec.path),
        Box::new(move |res| {
            let _ = proxy.send_event(AppEvent::ExtensionAttachResult {
                profile_id,
                local_id,
                target_enabled,
                announce,
                res,
            });
        }),
    );
}

fn ensure_profile_extensions_loaded(
    wv_opt: Option<&WebView>,
    env: &mut BrowserEnv,
    platform: &dyn PlatformBackend,
) {
    let Some(wv) = wv_opt else {
        return;
    };
    if !env.extensions_hydrated.insert(env.active_profile_id.clone()) {
        return;
    }
    let pid = env.active_profile_id.clone();
    let proxy = env.proxy.clone();
    platform.sync_browser_extensions(
        wv,
        Box::new(move |list| {
            let _ = proxy.send_event(AppEvent::ExtensionRuntimeSynced {
                profile_id: pid,
                list,
            });
        }),
    );
}

#[allow(clippy::too_many_arguments)]
fn open_url_in_new_tab(
    target: &str,
    window: &Window,
    web_context: &mut WebContext,
    tabs: &mut TabManager,
    ui_state: &mut AppUiState,
    env: &mut BrowserEnv,
    toolbar_wv: &WebView,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    current_theme: Theme,
    platform: &dyn PlatformBackend,
) {
    let prev_id = tabs.active_id();
    let new_id = tabs.new_tab(target.to_string(), true);
    switch_active_webview(
        window,
        web_context,
        tabs,
        ui_state,
        env,
        Some(prev_id),
        new_id,
        sidebar_wv,
        overlay_wv,
        current_theme,
        platform,
    );
    persist_session(env, tabs);
    sync_overlay_visibility(window, ui_state, &env.settings, overlay_wv, platform);
    update_window_title(
        window,
        tabs.active_tab(),
        env.active_profile_display_name().as_deref(),
    );
    push_all_ui(
        window,
        tabs,
        ui_state,
        env,
        toolbar_wv,
        sidebar_wv,
        overlay_wv,
        current_theme,
        platform,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_agent_builds_with_native_tls() {
        let _agent = build_suggestions_agent();
    }

    #[test]
    fn private_theme_only_activates_in_private_mode() {
        assert_eq!(
            resolve_effective_theme(Theme::Light, &ThemePreference::Light, true),
            Theme::Dark
        );
        assert_eq!(
            resolve_effective_theme(Theme::Light, &ThemePreference::Light, false),
            Theme::Light
        );
    }
}
