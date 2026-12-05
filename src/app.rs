use crate::adblock::{AdblockService, FILTER_LISTS, host_from_url};
use crate::platform::{BrowserShortcut, PlatformBackend, current_backend};
use crate::tabs::{CloseResult, Tab, TabId, TabManager};
use crate::youtube;
use crate::ui_bridge::{
    ContextMenuPayload, FrameStatsPayload, OverlayState, ShieldListInfo, ShieldPanelPayload,
    SidebarState, SuggestionItem, TabSnapshot, ToolbarState, UiCommand, WindowAction,
    parse_ui_command,
};
use crate::url_util::{INTERNAL_NEWTAB_URL, SearchEngine, resolve_omnibox_input};
use serde::Deserialize;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Theme, Window, WindowBuilder};
use url::Url;
use wry::http::{HeaderValue, Response, header::CONTENT_TYPE};
use wry::{
    NewWindowResponse, PageLoadEvent, Rect, Theme as WryTheme, WebContext, WebView,
    WebViewBuilder,
};

#[cfg(target_os = "windows")]
use tao::platform::windows::WindowBuilderExtWindows;
#[cfg(target_os = "windows")]
use wry::{WebViewBuilderExtWindows, WebViewExtWindows};

const TOOLBAR_HTML: &str = include_str!("assets/toolbar.html");
const SIDEBAR_HTML: &str = include_str!("assets/sidebar.html");
const OVERLAY_HTML: &str = include_str!("assets/overlay.html");
const NEWTAB_HTML: &str = include_str!("assets/newtab.html");
const ADBLOCK_TEST_HTML: &str = include_str!("assets/adblock_test.html");

const TOOLBAR_HEIGHT_LOGICAL: f64 = 48.0;
const SIDEBAR_COLLAPSED_LOGICAL: f64 = 56.0;
const SIDEBAR_EXPANDED_LOGICAL: f64 = 244.0;
const TAB_SLEEP_TIMEOUT: Duration = Duration::from_secs(600);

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
        tab_id: TabId,
        started: bool,
        url: String,
    },
    TitleChanged {
        tab_id: TabId,
        title: String,
    },
    FaviconChanged {
        tab_id: TabId,
        favicon: Option<String>,
    },
    AudioChanged {
        tab_id: TabId,
        playing: bool,
    },
    NewWindowRequested {
        url: String,
    },
    Shortcut(BrowserShortcut),
    AdBlocked {
        tab_id: TabId,
    },
    AdblockUpdated,
    CosmeticProbeResult {
        tab_id: TabId,
        url: String,
        raw_json: String,
    },
    YoutubeLogProbeResult {
        tab_id: TabId,
        raw_json: String,
    },
    SleepTick,
    SleepProbeResult {
        tab_id: TabId,
        raw_json: String,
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
    frame_hud_visible: bool,
    frame_samples: VecDeque<f64>,
}

impl AppUiState {
    fn new() -> Self {
        Self {
            sidebar_hovered: false,
            context_menu: None,
            suggestions: None,
            shield_panel_open: false,
            frame_hud_visible: false,
            frame_samples: VecDeque::with_capacity(240),
        }
    }

    fn is_sidebar_expanded(&self, tabs: &TabManager) -> bool {
        self.sidebar_hovered || tabs.active_tab().is_new_tab() || self.context_menu.is_some()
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
            || self.suggestions.as_ref().is_some_and(|s| !s.is_empty())
    }

    fn needs_overlay_visible(&self) -> bool {
        self.has_modal_overlay() || self.frame_hud_visible
    }
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let platform = current_backend();

    let adblock = Arc::new(AdblockService::new(adblock_data_dir()));
    let adb_proxy = proxy.clone();
    adblock.start_background_tasks(Arc::new(move || {
        let _ = adb_proxy.send_event(AppEvent::AdblockUpdated);
    }));

    let mut window_builder = WindowBuilder::new()
        .with_title("Lumen")
        .with_inner_size(LogicalSize::new(1200.0, 780.0))
        .with_min_inner_size(LogicalSize::new(640.0, 420.0))
        .with_decorations(false)
        .with_transparent(true);

    #[cfg(target_os = "windows")]
    {
        window_builder = window_builder.with_undecorated_shadow(true);
    }

    let window = window_builder.build(&event_loop)?;
    let mut current_theme = window.theme();
    let accessibility = platform.system_accessibility();
    platform.configure_window(&window, current_theme, accessibility.reduce_transparency);

    let data_dir = webview_data_dir();
    let mut web_context = WebContext::new(Some(data_dir));

    let mut tabs = TabManager::new(INTERNAL_NEWTAB_URL.to_string());
    let mut ui_state = AppUiState::new();
    let initial_expanded = ui_state.is_sidebar_expanded(&tabs);

    let toolbar_wv = build_ui_webview(
        &window,
        &mut web_context,
        TOOLBAR_HTML,
        toolbar_rect(&window),
        &proxy,
        platform.as_ref(),
    )?;

    let page_wv = create_page_webview(
        &window,
        &mut web_context,
        tabs.active_id(),
        INTERNAL_NEWTAB_URL,
        page_rect(&window),
        current_theme,
        &proxy,
        platform.as_ref(),
        Arc::clone(&adblock),
    )?;
    tabs.active_tab_mut().webview = Some(page_wv);

    let sidebar_wv = build_ui_webview(
        &window,
        &mut web_context,
        SIDEBAR_HTML,
        sidebar_rect(&window, initial_expanded),
        &proxy,
        platform.as_ref(),
    )?;

    let overlay_wv = build_ui_webview(
        &window,
        &mut web_context,
        OVERLAY_HTML,
        overlay_modal_rect(&window),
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

    let search_engine = SearchEngine::DuckDuckGo;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                *control_flow = ControlFlow::Exit;
            }
            Event::WindowEvent {
                event: WindowEvent::Resized(_),
                ..
            } => {
                sync_all_bounds(
                    &window,
                    &tabs,
                    &ui_state,
                    &toolbar_wv,
                    &sidebar_wv,
                    &overlay_wv,
                    platform.as_ref(),
                );
                push_all_ui(
                    &window,
                    &tabs,
                    &ui_state,
                    &adblock,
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
                current_theme = new_theme;
                let acc = platform.system_accessibility();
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
                    &adblock,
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
                        &adblock,
                        &toolbar_wv,
                        &sidebar_wv,
                        &overlay_wv,
                        current_theme,
                        search_engine,
                        &proxy,
                        platform.as_ref(),
                        control_flow,
                    );
                }
                AppEvent::PageLoad {
                    tab_id,
                    started,
                    url,
                } => {
                    let mut restore_scroll: Option<(f64, f64)> = None;
                    let mut run_generic_cosmetic = false;
                    let mut finished_url = String::new();

                    if let Some(tab) = tabs.tab_mut(tab_id) {
                        tab.is_loading = started;
                        if started && !url.is_empty() && tab.url != url {
                            tab.blocked_count = 0;
                            tab.youtube_logs.clear();
                        }
                        if !url.is_empty() {
                            tab.url = url.clone();
                        }
                        if let Some(wv) = tab.webview.as_ref() {
                            tab.can_go_back = wv.can_go_back().unwrap_or(false);
                            tab.can_go_forward = wv.can_go_forward().unwrap_or(false);
                        }
                        if !started {
                            if tab.scroll_x != 0.0 || tab.scroll_y != 0.0 {
                                restore_scroll = Some((tab.scroll_x, tab.scroll_y));
                                tab.scroll_x = 0.0;
                                tab.scroll_y = 0.0;
                            }
                            if !tab.is_new_tab() {
                                run_generic_cosmetic = true;
                                finished_url = tab.url.clone();
                            }
                        }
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
                                probe_youtube_logs(tab_id, wv, &proxy);
                            }
                        }
                        if let Some((res, _)) = adblock.cosmetic_for_url(&finished_url, &page_host) {
                            if !res.generichide {
                                if let Some(wv) = tabs.tab(tab_id).and_then(|t| t.webview.as_ref()) {
                                    let p = proxy.clone();
                                    let url_copy = finished_url.clone();
                                    let _ = wv.evaluate_script_with_callback(
                                        COLLECT_CLASSES_IDS_JS,
                                        move |raw_json| {
                                            let _ = p.send_event(AppEvent::CosmeticProbeResult {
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
                        let _ = sidebar_wv.set_bounds(sidebar_rect(&window, true));
                        platform.bring_to_front(&sidebar_wv);
                    }
                    update_window_title(&window, tabs.active_tab());
                    push_all_ui(
                        &window,
                        &tabs,
                        &ui_state,
                        &adblock,
                        &toolbar_wv,
                        &sidebar_wv,
                        &overlay_wv,
                        current_theme,
                        platform.as_ref(),
                    );
                }
                AppEvent::CosmeticProbeResult {
                    tab_id,
                    url,
                    raw_json,
                } => {
                    let Ok(probe) = serde_json::from_str::<CosmeticProbe>(&raw_json) else {
                        return;
                    };
                    let page_host = host_from_url(&url);
                    let Some((res, _)) = adblock.cosmetic_for_url(&url, &page_host) else {
                        return;
                    };
                    if res.generichide {
                        return;
                    }
                    if let Some(css) = adblock.generic_cosmetic_css(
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
                AppEvent::YoutubeLogProbeResult { tab_id, raw_json } => {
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
                            &adblock,
                            &overlay_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                    }
                }
                AppEvent::TitleChanged { tab_id, title } => {
                    if let Some(tab) = tabs.tab_mut(tab_id) {
                        if !title.is_empty() {
                            tab.title = title;
                        }
                    }
                    if tabs.active_id() == tab_id {
                        update_window_title(&window, tabs.active_tab());
                    }
                    push_all_ui(
                        &window,
                        &tabs,
                        &ui_state,
                        &adblock,
                        &toolbar_wv,
                        &sidebar_wv,
                        &overlay_wv,
                        current_theme,
                        platform.as_ref(),
                    );
                }
                AppEvent::FaviconChanged { tab_id, favicon } => {
                    if let Some(tab) = tabs.tab_mut(tab_id) {
                        tab.favicon = favicon;
                    }
                    push_sidebar_state(&tabs, &ui_state, &sidebar_wv, current_theme, platform.as_ref());
                }
                AppEvent::AudioChanged { tab_id, playing } => {
                    if let Some(tab) = tabs.tab_mut(tab_id) {
                        tab.is_playing_audio = playing;
                    }
                    push_sidebar_state(&tabs, &ui_state, &sidebar_wv, current_theme, platform.as_ref());
                }
                AppEvent::AdBlocked { tab_id } => {
                    if let Some(tab) = tabs.tab_mut(tab_id) {
                        tab.blocked_count = tab.blocked_count.saturating_add(1);
                    }
                    if tabs.active_id() == tab_id {
                        push_toolbar_state(
                            &window,
                            &tabs,
                            &ui_state,
                            &adblock,
                            &toolbar_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                        if ui_state.shield_panel_open {
                            push_overlay_state(
                                &tabs,
                                &ui_state,
                                &adblock,
                                &overlay_wv,
                                current_theme,
                                platform.as_ref(),
                            );
                        }
                    }
                }
                AppEvent::AdblockUpdated => {
                    push_toolbar_state(
                        &window,
                        &tabs,
                        &ui_state,
                        &adblock,
                        &toolbar_wv,
                        current_theme,
                        platform.as_ref(),
                    );
                    if ui_state.shield_panel_open {
                        push_overlay_state(
                            &tabs,
                            &ui_state,
                            &adblock,
                            &overlay_wv,
                            current_theme,
                            platform.as_ref(),
                        );
                    }
                }
                AppEvent::NewWindowRequested { url } => {
                    let prev_id = tabs.active_id();
                    let new_id = tabs.new_tab(url, true);
                    switch_active_webview(
                        &window,
                        &mut web_context,
                        &mut tabs,
                        &ui_state,
                        &adblock,
                        Some(prev_id),
                        new_id,
                        &sidebar_wv,
                        &overlay_wv,
                        current_theme,
                        &proxy,
                        platform.as_ref(),
                    );
                    update_window_title(&window, tabs.active_tab());
                    push_all_ui(
                        &window,
                        &tabs,
                        &ui_state,
                        &adblock,
                        &toolbar_wv,
                        &sidebar_wv,
                        &overlay_wv,
                        current_theme,
                        platform.as_ref(),
                    );
                }
                AppEvent::Shortcut(sc) => {
                    handle_shortcut(
                        sc,
                        &window,
                        &mut web_context,
                        &mut tabs,
                        &mut ui_state,
                        &adblock,
                        &toolbar_wv,
                        &sidebar_wv,
                        &overlay_wv,
                        current_theme,
                        &proxy,
                        platform.as_ref(),
                        control_flow,
                    );
                }
                AppEvent::SleepTick => {
                    let candidates = tabs.sleep_candidates(Instant::now(), TAB_SLEEP_TIMEOUT);
                    for id in candidates {
                        if let Some(tab) = tabs.tab_mut(id) {
                            if let Some(wv) = tab.webview.as_ref() {
                                if platform.is_playing_audio(wv) {
                                    tab.is_playing_audio = true;
                                    continue;
                                }
                                let p = proxy.clone();
                                let _ = wv.evaluate_script_with_callback(
                                    PROBE_DIRTY_AND_SCROLL_JS,
                                    move |raw_json| {
                                        let _ = p.send_event(AppEvent::SleepProbeResult {
                                            tab_id: id,
                                            raw_json,
                                        });
                                    },
                                );
                            }
                        }
                    }
                }
                AppEvent::SleepProbeResult { tab_id, raw_json } => {
                    if tab_id == tabs.active_id() {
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
                    push_sidebar_state(&tabs, &ui_state, &sidebar_wv, current_theme, platform.as_ref());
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
    adblock: &Arc<AdblockService>,
    toolbar_wv: &WebView,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    current_theme: Theme,
    search_engine: SearchEngine,
    proxy: &EventLoopProxy<AppEvent>,
    platform: &dyn PlatformBackend,
    control_flow: &mut ControlFlow,
) {
    match cmd {
        UiCommand::Ready | UiCommand::SidebarReady | UiCommand::OverlayReady => {
            push_all_ui(
                window,
                tabs,
                ui_state,
                adblock,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
            );
        }
        UiCommand::Navigate { input } => {
            ui_state.suggestions = None;
            ui_state.context_menu = None;
            ui_state.shield_panel_open = false;
            if let Some(target) = resolve_omnibox_input(&input, search_engine) {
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
                sync_overlay_visibility(window, ui_state, overlay_wv, platform);
                push_all_ui(
                    window,
                    tabs,
                    ui_state,
                    adblock,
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
                adblock,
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
                adblock,
                Some(prev_id),
                new_id,
                sidebar_wv,
                overlay_wv,
                current_theme,
                proxy,
                platform,
            );
            update_window_title(window, tabs.active_tab());
            push_all_ui(
                window,
                tabs,
                ui_state,
                adblock,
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
                    adblock,
                    Some(prev_id),
                    next_id,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    proxy,
                    platform,
                );
                update_window_title(window, tabs.active_tab());
                push_all_ui(
                    window,
                    tabs,
                    ui_state,
                    adblock,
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
                adblock,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                proxy,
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
                    adblock,
                    Some(prev_id),
                    new_id,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    proxy,
                    platform,
                );
                update_window_title(window, tabs.active_tab());
                push_all_ui(
                    window,
                    tabs,
                    ui_state,
                    adblock,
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
                    adblock,
                    Some(prev_id),
                    new_id,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    proxy,
                    platform,
                );
                update_window_title(window, tabs.active_tab());
                push_all_ui(
                    window,
                    tabs,
                    ui_state,
                    adblock,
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
            push_sidebar_state(tabs, ui_state, sidebar_wv, current_theme, platform);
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
                    adblock,
                    None,
                    tabs.active_id(),
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    proxy,
                    platform,
                );
            }
            update_window_title(window, tabs.active_tab());
            push_all_ui(
                window,
                tabs,
                ui_state,
                adblock,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                platform,
            );
        }
        UiCommand::ReorderTab { id, to_index } => {
            if tabs.reorder_tab(id, to_index) {
                push_sidebar_state(tabs, ui_state, sidebar_wv, current_theme, platform);
            }
        }
        UiCommand::SidebarHover { expanded } => {
            ui_state.sidebar_hovered = expanded;
            if ui_state.is_sidebar_expanded(tabs) {
                let _ = sidebar_wv.set_bounds(sidebar_rect(window, true));
                platform.bring_to_front(sidebar_wv);
                if ui_state.needs_overlay_visible() {
                    platform.bring_to_front(overlay_wv);
                }
            }
            push_sidebar_state(tabs, ui_state, sidebar_wv, current_theme, platform);
            push_toolbar_state(window, tabs, ui_state, adblock, toolbar_wv, current_theme, platform);
        }
        UiCommand::SidebarCollapseFinished => {
            if !ui_state.is_sidebar_expanded(tabs) {
                let _ = sidebar_wv.set_bounds(sidebar_rect(window, false));
            }
        }
        UiCommand::ShowTabContextMenu { id, x, y } => {
            if let Some(tab) = tabs.tab(id) {
                let can_close_others = tabs.tabs().iter().any(|t| t.id != id && !t.is_pinned);
                ui_state.suggestions = None;
                ui_state.shield_panel_open = false;
                ui_state.context_menu = Some(ContextMenuPayload {
                    tab_id: id,
                    x,
                    y,
                    is_pinned: tab.is_pinned,
                    can_close_others,
                    can_reopen_closed: tabs.can_reopen_closed(),
                });
                sync_overlay_visibility(window, ui_state, overlay_wv, platform);
                push_overlay_state(tabs, ui_state, adblock, overlay_wv, current_theme, platform);
            }
        }
        UiCommand::ToggleShieldPanel => {
            ui_state.context_menu = None;
            ui_state.suggestions = None;
            ui_state.shield_panel_open = !ui_state.shield_panel_open;
            if ui_state.shield_panel_open {
                let tab = tabs.active_tab();
                if youtube::is_youtube_host(&host_from_url(&tab.url)) {
                    if let Some(wv) = tab.webview.as_ref() {
                        probe_youtube_logs(tab.id, wv, proxy);
                    }
                }
            }
            sync_overlay_visibility(window, ui_state, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, adblock, overlay_wv, current_theme, platform);
        }
        UiCommand::SetShieldGlobal { enabled } => {
            adblock.set_global_enabled(enabled);
            push_toolbar_state(window, tabs, ui_state, adblock, toolbar_wv, current_theme, platform);
            push_overlay_state(tabs, ui_state, adblock, overlay_wv, current_theme, platform);
        }
        UiCommand::SetShieldSite { host, enabled } => {
            adblock.set_site_enabled(&host, enabled);
            push_toolbar_state(window, tabs, ui_state, adblock, toolbar_wv, current_theme, platform);
            push_overlay_state(tabs, ui_state, adblock, overlay_wv, current_theme, platform);
        }
        UiCommand::UpdateAdblockLists => {
            let p = proxy.clone();
            adblock.trigger_update_now(Arc::new(move || {
                let _ = p.send_event(AppEvent::AdblockUpdated);
            }));
            push_overlay_state(tabs, ui_state, adblock, overlay_wv, current_theme, platform);
        }
        UiCommand::SaveCustomRules { rules } => {
            let p = proxy.clone();
            adblock.save_custom_rules(
                rules,
                Arc::new(move || {
                    let _ = p.send_event(AppEvent::AdblockUpdated);
                }),
            );
            push_overlay_state(tabs, ui_state, adblock, overlay_wv, current_theme, platform);
        }
        UiCommand::DismissOverlay => {
            ui_state.context_menu = None;
            ui_state.suggestions = None;
            ui_state.shield_panel_open = false;
            sync_overlay_visibility(window, ui_state, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, adblock, overlay_wv, current_theme, platform);
            if !ui_state.is_sidebar_expanded(tabs) {
                push_sidebar_state(tabs, ui_state, sidebar_wv, current_theme, platform);
            }
        }
        UiCommand::AddressBarInput { query, focused } => {
            ui_state.context_menu = None;
            ui_state.shield_panel_open = false;
            if !focused {
                ui_state.suggestions = None;
            } else {
                ui_state.suggestions = Some(build_suggestions(&query, tabs, search_engine));
            }
            sync_overlay_visibility(window, ui_state, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, adblock, overlay_wv, current_theme, platform);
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
                *control_flow = ControlFlow::Exit;
            }
        },
        UiCommand::ReturnFocusToPage => {
            ui_state.suggestions = None;
            sync_overlay_visibility(window, ui_state, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, adblock, overlay_wv, current_theme, platform);
            if let Some(wv) = tabs.active_tab().webview.as_ref() {
                let _ = wv.focus();
            }
        }
        UiCommand::ReportFrameSamples { samples_ms } => {
            ui_state.push_samples(samples_ms);
            if ui_state.frame_hud_visible {
                push_overlay_state(tabs, ui_state, adblock, overlay_wv, current_theme, platform);
            }
        }
        UiCommand::CloseFrameOverlay => {
            ui_state.frame_hud_visible = false;
            sync_overlay_visibility(window, ui_state, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, adblock, overlay_wv, current_theme, platform);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_shortcut(
    sc: BrowserShortcut,
    window: &Window,
    web_context: &mut WebContext,
    tabs: &mut TabManager,
    ui_state: &mut AppUiState,
    adblock: &Arc<AdblockService>,
    toolbar_wv: &WebView,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    current_theme: Theme,
    proxy: &EventLoopProxy<AppEvent>,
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
                adblock,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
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
                adblock,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                SearchEngine::DuckDuckGo,
                proxy,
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
                adblock,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                proxy,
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
                adblock,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                current_theme,
                SearchEngine::DuckDuckGo,
                proxy,
                platform,
                control_flow,
            );
        }
        BrowserShortcut::NextTab => {
            if let Some((prev_id, next_id)) = tabs.cycle_tab(1) {
                switch_active_webview(
                    window,
                    web_context,
                    tabs,
                    ui_state,
                    adblock,
                    Some(prev_id),
                    next_id,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    proxy,
                    platform,
                );
                update_window_title(window, tabs.active_tab());
                push_all_ui(
                    window,
                    tabs,
                    ui_state,
                    adblock,
                    toolbar_wv,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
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
                    adblock,
                    Some(prev_id),
                    next_id,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    proxy,
                    platform,
                );
                update_window_title(window, tabs.active_tab());
                push_all_ui(
                    window,
                    tabs,
                    ui_state,
                    adblock,
                    toolbar_wv,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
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
                        adblock,
                        Some(prev_id),
                        next_id,
                        sidebar_wv,
                        overlay_wv,
                        current_theme,
                        proxy,
                        platform,
                    );
                    update_window_title(window, tabs.active_tab());
                    push_all_ui(
                        window,
                        tabs,
                        ui_state,
                        adblock,
                        toolbar_wv,
                        sidebar_wv,
                        overlay_wv,
                        current_theme,
                        platform,
                    );
                }
            }
        }
        BrowserShortcut::ToggleFrameOverlay => {
            ui_state.frame_hud_visible = !ui_state.frame_hud_visible;
            sync_overlay_visibility(window, ui_state, overlay_wv, platform);
            push_overlay_state(tabs, ui_state, adblock, overlay_wv, current_theme, platform);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn close_tab_and_sync(
    id: TabId,
    close_window_if_last_empty: bool,
    window: &Window,
    web_context: &mut WebContext,
    tabs: &mut TabManager,
    ui_state: &mut AppUiState,
    adblock: &Arc<AdblockService>,
    toolbar_wv: &WebView,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    current_theme: Theme,
    proxy: &EventLoopProxy<AppEvent>,
    platform: &dyn PlatformBackend,
    control_flow: &mut ControlFlow,
) {
    let Some((result, dropped)) = tabs.close_tab(id) else {
        return;
    };
    drop(dropped);

    match result {
        CloseResult::LastEmptyTab => {
            if close_window_if_last_empty {
                *control_flow = ControlFlow::Exit;
            }
        }
        CloseResult::ReplacedWithNewTab { tab_id } => {
            switch_active_webview(
                window,
                web_context,
                tabs,
                ui_state,
                adblock,
                None,
                tab_id,
                sidebar_wv,
                overlay_wv,
                current_theme,
                proxy,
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
                    adblock,
                    None,
                    new_active,
                    sidebar_wv,
                    overlay_wv,
                    current_theme,
                    proxy,
                    platform,
                );
            }
        }
    }

    update_window_title(window, tabs.active_tab());
    push_all_ui(
        window,
        tabs,
        ui_state,
        adblock,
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
    adblock: &Arc<AdblockService>,
    prev_id: Option<TabId>,
    next_id: TabId,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    theme: Theme,
    proxy: &EventLoopProxy<AppEvent>,
    platform: &dyn PlatformBackend,
) {
    if let Some(pid) = prev_id {
        if pid != next_id {
            if let Some(prev_tab) = tabs.tab(pid) {
                if let Some(wv) = prev_tab.webview.as_ref() {
                    let _ = wv.set_visible(false);
                }
            }
        }
    }

    let pg_rect = page_rect(window);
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
                proxy,
                platform,
                Arc::clone(adblock),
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
            let _ = wv.set_bounds(pg_rect);
            let _ = wv.set_visible(true);
            let _ = wv.focus();
        }
    }

    if ui_state.is_sidebar_expanded(tabs) {
        let _ = sidebar_wv.set_bounds(sidebar_rect(window, true));
    }
    platform.bring_to_front(sidebar_wv);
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

    let wv = WebViewBuilder::new_with_web_context(web_context)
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
        .with_devtools(cfg!(debug_assertions))
        .build_as_child(window)?;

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
    proxy: &EventLoopProxy<AppEvent>,
    platform: &dyn PlatformBackend,
    adblock: Arc<AdblockService>,
) -> Result<WebView, Box<dyn std::error::Error>> {
    let load_proxy = proxy.clone();
    let title_proxy = proxy.clone();
    let new_win_proxy = proxy.clone();
    let sc_proxy = proxy.clone();
    let fav_proxy = proxy.clone();
    let audio_proxy = proxy.clone();
    let blk_proxy = proxy.clone();

    let mut builder = WebViewBuilder::new_with_web_context(web_context).with_bounds(bounds);

    #[cfg(target_os = "windows")]
    {
        builder = builder.with_theme(to_wry_theme(theme));
    }

    let webview = builder
        .with_custom_protocol("lumen".into(), |_id, req| serve_internal_page(req.uri().path()))
        .with_url(initial_url)
        .with_navigation_handler(|target_url| {
            let lower = target_url.to_ascii_lowercase();
            lower.starts_with("https://")
                || lower.starts_with("http://")
                || lower.starts_with("lumen://")
                || lower.starts_with("about:")
                || lower.starts_with("blob:")
        })
        .with_on_page_load_handler(move |event, url| {
            let started = matches!(event, PageLoadEvent::Started);
            let _ = load_proxy.send_event(AppEvent::PageLoad {
                tab_id,
                started,
                url,
            });
        })
        .with_document_title_changed_handler(move |title| {
            let _ = title_proxy.send_event(AppEvent::TitleChanged { tab_id, title });
        })
        .with_new_window_req_handler(move |url, _features| {
            let _ = new_win_proxy.send_event(AppEvent::NewWindowRequested { url });
            NewWindowResponse::Deny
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

    if let Err(err) = platform.install_page_observers(
        &webview,
        Box::new(move |favicon| {
            let _ = fav_proxy.send_event(AppEvent::FaviconChanged { tab_id, favicon });
        }),
        Box::new(move |playing| {
            let _ = audio_proxy.send_event(AppEvent::AudioChanged { tab_id, playing });
        }),
    ) {
        eprintln!("[Lumen] Page observer hook warning: {err}");
    }

    if let Err(err) = platform.install_adblock_hooks(
        &webview,
        adblock,
        Box::new(move || {
            let _ = blk_proxy.send_event(AppEvent::AdBlocked { tab_id });
        }),
    ) {
        eprintln!("[Lumen] Adblock hook warning: {err}");
    }

    Ok(webview)
}

fn serve_internal_page(path: &str) -> Response<Cow<'static, [u8]>> {
    let body: &'static [u8] = match path {
        "/newtab" | "/" | "" => NEWTAB_HTML.as_bytes(),
        "/adblock-test" => ADBLOCK_TEST_HTML.as_bytes(),
        _ => b"<!DOCTYPE html><html><body><h2>404 - Page Not Found</h2></body></html>",
    };

    Response::builder()
        .status(200)
        .header(CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"))
        .body(Cow::Borrowed(body))
        .expect("valid internal response")
}

fn toolbar_rect(window: &Window) -> Rect {
    let size = window.inner_size();
    let scale = window.scale_factor();
    let toolbar_h = ((TOOLBAR_HEIGHT_LOGICAL * scale).round() as u32).min(size.height);
    Rect {
        position: PhysicalPosition::new(0, 0).into(),
        size: PhysicalSize::new(size.width, toolbar_h).into(),
    }
}

fn sidebar_rect(window: &Window, expanded: bool) -> Rect {
    let size = window.inner_size();
    let scale = window.scale_factor();
    let toolbar_h = ((TOOLBAR_HEIGHT_LOGICAL * scale).round() as u32).min(size.height);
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

fn page_rect(window: &Window) -> Rect {
    let size = window.inner_size();
    let scale = window.scale_factor();
    let toolbar_h = ((TOOLBAR_HEIGHT_LOGICAL * scale).round() as u32).min(size.height);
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

fn overlay_modal_rect(window: &Window) -> Rect {
    let size = window.inner_size();
    let scale = window.scale_factor();
    let toolbar_h = ((TOOLBAR_HEIGHT_LOGICAL * scale).round() as u32).min(size.height);
    Rect {
        position: PhysicalPosition::new(0, toolbar_h as i32).into(),
        size: PhysicalSize::new(size.width, size.height.saturating_sub(toolbar_h)).into(),
    }
}

fn overlay_hud_rect(window: &Window) -> Rect {
    let size = window.inner_size();
    let scale = window.scale_factor();
    let toolbar_h = ((TOOLBAR_HEIGHT_LOGICAL * scale).round() as u32).min(size.height);
    let hud_w = ((252.0 * scale).round() as u32).min(size.width);
    let hud_h = ((162.0 * scale).round() as u32).min(size.height.saturating_sub(toolbar_h));
    Rect {
        position: PhysicalPosition::new(size.width.saturating_sub(hud_w) as i32, toolbar_h as i32)
            .into(),
        size: PhysicalSize::new(hud_w, hud_h).into(),
    }
}

fn sync_overlay_visibility(
    window: &Window,
    ui_state: &AppUiState,
    overlay_wv: &WebView,
    platform: &dyn PlatformBackend,
) {
    if !ui_state.needs_overlay_visible() {
        let _ = overlay_wv.set_visible(false);
        return;
    }
    let rect = if ui_state.has_modal_overlay() {
        overlay_modal_rect(window)
    } else {
        overlay_hud_rect(window)
    };
    let _ = overlay_wv.set_bounds(rect);
    let _ = overlay_wv.set_visible(true);
    platform.bring_to_front(overlay_wv);
}

fn sync_all_bounds(
    window: &Window,
    tabs: &TabManager,
    ui_state: &AppUiState,
    toolbar_wv: &WebView,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    platform: &dyn PlatformBackend,
) {
    let _ = toolbar_wv.set_bounds(toolbar_rect(window));
    let _ = sidebar_wv.set_bounds(sidebar_rect(window, ui_state.is_sidebar_expanded(tabs)));
    let pg = page_rect(window);
    if let Some(wv) = tabs.active_tab().webview.as_ref() {
        let _ = wv.set_bounds(pg);
    }
    platform.bring_to_front(sidebar_wv);
    sync_overlay_visibility(window, ui_state, overlay_wv, platform);
}

#[allow(clippy::too_many_arguments)]
fn push_all_ui(
    window: &Window,
    tabs: &TabManager,
    ui_state: &AppUiState,
    adblock: &AdblockService,
    toolbar_wv: &WebView,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    theme: Theme,
    platform: &dyn PlatformBackend,
) {
    push_toolbar_state(window, tabs, ui_state, adblock, toolbar_wv, theme, platform);
    push_sidebar_state(tabs, ui_state, sidebar_wv, theme, platform);
    push_overlay_state(tabs, ui_state, adblock, overlay_wv, theme, platform);
}

fn push_toolbar_state(
    window: &Window,
    tabs: &TabManager,
    ui_state: &AppUiState,
    adblock: &AdblockService,
    toolbar_wv: &WebView,
    theme: Theme,
    platform: &dyn PlatformBackend,
) {
    let tab = tabs.active_tab();
    let (display_url, is_new_tab) = tab.display_url();
    let acc = platform.system_accessibility();
    let host = host_from_url(&tab.url);
    let state = ToolbarState {
        url: display_url,
        is_new_tab,
        is_loading: tab.is_loading,
        can_go_back: tab.can_go_back,
        can_go_forward: tab.can_go_forward,
        is_secure: tab.is_secure(),
        is_maximized: window.is_maximized(),
        sidebar_expanded: ui_state.is_sidebar_expanded(tabs),
        shield_active: adblock.is_enabled_for_host(&host),
        blocked_count: if platform.supports_request_counting() {
            Some(tab.blocked_count)
        } else {
            None
        },
        theme: theme_str(theme),
        reduce_motion: acc.reduce_motion,
        reduce_transparency: acc.reduce_transparency,
    };

    if let Ok(json) = serde_json::to_string(&state) {
        let _ = toolbar_wv.evaluate_script(&format!(
            "window.__lumenApplyToolbar && window.__lumenApplyToolbar({json});"
        ));
    }
}

fn push_sidebar_state(
    tabs: &TabManager,
    ui_state: &AppUiState,
    sidebar_wv: &WebView,
    theme: Theme,
    platform: &dyn PlatformBackend,
) {
    let acc = platform.system_accessibility();
    let active_id = tabs.active_id();
    let snapshots = tabs
        .tabs()
        .iter()
        .map(|tab| tab_snapshot(tab, tab.id == active_id))
        .collect();

    let state = SidebarState {
        tabs: snapshots,
        expanded: ui_state.is_sidebar_expanded(tabs),
        can_reopen_closed: tabs.can_reopen_closed(),
        theme: theme_str(theme),
        reduce_motion: acc.reduce_motion,
        reduce_transparency: acc.reduce_transparency,
    };

    if let Ok(json) = serde_json::to_string(&state) {
        let _ = sidebar_wv.evaluate_script(&format!(
            "window.__lumenApplySidebar && window.__lumenApplySidebar({json});"
        ));
    }
}

fn push_overlay_state(
    tabs: &TabManager,
    ui_state: &AppUiState,
    adblock: &AdblockService,
    overlay_wv: &WebView,
    theme: Theme,
    platform: &dyn PlatformBackend,
) {
    let acc = platform.system_accessibility();
    let shield_panel = if ui_state.shield_panel_open {
        let tab = tabs.active_tab();
        let site_host = host_from_url(&tab.url);
        let status = adblock.status();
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

    let state = OverlayState {
        theme: theme_str(theme),
        reduce_motion: acc.reduce_motion,
        reduce_transparency: acc.reduce_transparency,
        context_menu: ui_state.context_menu.clone(),
        suggestions: ui_state.suggestions.clone(),
        shield_panel,
        frame_stats: ui_state.frame_stats(),
    };

    if let Ok(json) = serde_json::to_string(&state) {
        let _ = overlay_wv.evaluate_script(&format!(
            "window.__lumenApplyOverlay && window.__lumenApplyOverlay({json});"
        ));
    }
}

fn probe_youtube_logs(tab_id: TabId, wv: &WebView, proxy: &EventLoopProxy<AppEvent>) {
    let p = proxy.clone();
    let _ = wv.evaluate_script_with_callback("window.__lumenYtLog || []", move |raw_json| {
        let _ = p.send_event(AppEvent::YoutubeLogProbeResult { tab_id, raw_json });
    });
}

fn build_suggestions(query: &str, tabs: &TabManager, engine: SearchEngine) -> Vec<SuggestionItem> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let q_lower = q.to_ascii_lowercase();
    let mut items = Vec::new();

    for tab in tabs.tabs() {
        if tab.id == tabs.active_id() || tab.is_new_tab() {
            continue;
        }
        if tab.title.to_ascii_lowercase().contains(&q_lower)
            || tab.url.to_ascii_lowercase().contains(&q_lower)
        {
            items.push(SuggestionItem {
                kind: "Tab",
                title: tab.title.clone(),
                subtitle: tab.display_url().0,
                target: tab.url.clone(),
                tab_id: Some(tab.id),
            });
            if items.len() >= 3 {
                break;
            }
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

    items
}

fn tab_snapshot(tab: &Tab, is_active: bool) -> TabSnapshot {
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
    }
}

fn update_window_title(window: &Window, tab: &Tab) {
    let title_text = if tab.title.is_empty() {
        "Lumen".to_string()
    } else {
        format!("{} — Lumen", tab.title)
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

fn webview_data_dir() -> PathBuf {
    app_data_root().join("WebView2")
}

fn adblock_data_dir() -> PathBuf {
    app_data_root().join("adblock")
}
