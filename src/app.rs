use crate::platform::{BrowserShortcut, PlatformBackend, current_backend};
use crate::tabs::{TabId, TabManager};
use crate::ui_bridge::{UiCommand, UiState, WindowAction, parse_ui_command};
use crate::url_util::{INTERNAL_NEWTAB_URL, SearchEngine, resolve_omnibox_input};
use std::borrow::Cow;
use std::path::PathBuf;
use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Theme, Window, WindowBuilder};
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
const NEWTAB_HTML: &str = include_str!("assets/newtab.html");
const TOOLBAR_HEIGHT_LOGICAL: f64 = 48.0;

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
    NewWindowRequested {
        tab_id: TabId,
        url: String,
    },
    Shortcut(BrowserShortcut),
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let platform = current_backend();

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

    let (toolbar_rect, page_rect) = compute_layout(&window);

    let ui_proxy = proxy.clone();
    let toolbar_wv = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_bounds(toolbar_rect)
        .with_transparent(true)
        .with_html(TOOLBAR_HTML)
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
        .build_as_child(&window)?;

    let toolbar_sc_proxy = proxy.clone();
    if let Err(err) = platform.install_shortcuts(
        &toolbar_wv,
        Box::new(move |sc| {
            let _ = toolbar_sc_proxy.send_event(AppEvent::Shortcut(sc));
        }),
    ) {
        eprintln!("[Lumen] Toolbar shortcut hook warning: {err}");
    }

    let mut tabs = TabManager::new(INTERNAL_NEWTAB_URL.to_string());
    let active_id = tabs.active_tab().id;
    let page_wv = create_page_webview(
        &window,
        &mut web_context,
        active_id,
        INTERNAL_NEWTAB_URL,
        page_rect,
        current_theme,
        &proxy,
        platform.as_ref(),
    )?;
    tabs.active_tab_mut().webview = Some(page_wv);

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
                let (tb_rect, pg_rect) = compute_layout(&window);
                let _ = toolbar_wv.set_bounds(tb_rect);
                if let Some(wv) = tabs.active_tab().webview.as_ref() {
                    let _ = wv.set_bounds(pg_rect);
                }
                push_ui_state(&window, &tabs, &toolbar_wv, current_theme, platform.as_ref());
            }
            Event::WindowEvent {
                event: WindowEvent::ThemeChanged(new_theme),
                ..
            } => {
                current_theme = new_theme;
                let acc = platform.system_accessibility();
                platform.update_window_theme(&window, current_theme, acc.reduce_transparency);
                #[cfg(target_os = "windows")]
                if let Some(wv) = tabs.active_tab().webview.as_ref() {
                    let _ = wv.set_theme(to_wry_theme(current_theme));
                }
                push_ui_state(&window, &tabs, &toolbar_wv, current_theme, platform.as_ref());
            }
            Event::UserEvent(app_event) => match app_event {
                AppEvent::Ui(cmd) => match cmd {
                    UiCommand::Ready => {
                        push_ui_state(&window, &tabs, &toolbar_wv, current_theme, platform.as_ref());
                    }
                    UiCommand::Navigate { input } => {
                        if let Some(target) = resolve_omnibox_input(&input, search_engine) {
                            let tab = tabs.active_tab_mut();
                            tab.url = target.clone();
                            tab.is_loading = true;
                            if let Some(wv) = tab.webview.as_ref() {
                                let _ = wv.load_url(&target);
                                let _ = wv.focus();
                            }
                            push_ui_state(
                                &window,
                                &tabs,
                                &toolbar_wv,
                                current_theme,
                                platform.as_ref(),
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
                                let _ = wv.reload();
                            }
                        }
                        push_ui_state(&window, &tabs, &toolbar_wv, current_theme, platform.as_ref());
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
                        if let Some(wv) = tabs.active_tab().webview.as_ref() {
                            let _ = wv.focus();
                        }
                    }
                },
                AppEvent::PageLoad {
                    tab_id,
                    started,
                    url,
                } => {
                    if let Some(tab) = tabs.tab_mut(tab_id) {
                        tab.is_loading = started;
                        if !url.is_empty() {
                            tab.url = url;
                        }
                        if let Some(wv) = tab.webview.as_ref() {
                            tab.can_go_back = wv.can_go_back().unwrap_or(false);
                            tab.can_go_forward = wv.can_go_forward().unwrap_or(false);
                        }
                    }
                    push_ui_state(&window, &tabs, &toolbar_wv, current_theme, platform.as_ref());
                }
                AppEvent::TitleChanged { tab_id, title } => {
                    if let Some(tab) = tabs.tab_mut(tab_id) {
                        if !title.is_empty() {
                            tab.title = title.clone();
                        }
                    }
                    if tabs.active_tab().id == tab_id {
                        let title_text = if tabs.active_tab().title.is_empty() {
                            "Lumen".to_string()
                        } else {
                            format!("{} — Lumen", tabs.active_tab().title)
                        };
                        window.set_title(&title_text);
                    }
                    push_ui_state(&window, &tabs, &toolbar_wv, current_theme, platform.as_ref());
                }
                AppEvent::NewWindowRequested { tab_id, url } => {
                    // Phase 1 has a single tab, so links requesting a new window open in that tab.
                    if let Some(tab) = tabs.tab_mut(tab_id) {
                        if let Some(wv) = tab.webview.as_ref() {
                            let _ = wv.load_url(&url);
                        }
                    }
                }
                AppEvent::Shortcut(sc) => match sc {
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
                            let _ = wv.reload();
                        }
                        push_ui_state(&window, &tabs, &toolbar_wv, current_theme, platform.as_ref());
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
                },
            },
            _ => {}
        }
    });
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
) -> Result<WebView, Box<dyn std::error::Error>> {
    let load_proxy = proxy.clone();
    let title_proxy = proxy.clone();
    let new_win_proxy = proxy.clone();
    let sc_proxy = proxy.clone();

    let mut builder = WebViewBuilder::new_with_web_context(web_context)
        .with_bounds(bounds);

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
            let _ = new_win_proxy.send_event(AppEvent::NewWindowRequested { tab_id, url });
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

    Ok(webview)
}

fn serve_internal_page(path: &str) -> Response<Cow<'static, [u8]>> {
    let body: &'static [u8] = match path {
        "/newtab" | "/" | "" => NEWTAB_HTML.as_bytes(),
        _ => b"<!DOCTYPE html><html><body><h2>404 - Page Not Found</h2></body></html>",
    };

    Response::builder()
        .status(200)
        .header(CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"))
        .body(Cow::Borrowed(body))
        .expect("valid internal response")
}

fn compute_layout(window: &Window) -> (Rect, Rect) {
    let size = window.inner_size();
    let scale = window.scale_factor();
    let toolbar_h = ((TOOLBAR_HEIGHT_LOGICAL * scale).round() as u32).min(size.height);
    let page_h = size.height.saturating_sub(toolbar_h);

    let toolbar_rect = Rect {
        position: PhysicalPosition::new(0, 0).into(),
        size: PhysicalSize::new(size.width, toolbar_h).into(),
    };
    let page_rect = Rect {
        position: PhysicalPosition::new(0, toolbar_h as i32).into(),
        size: PhysicalSize::new(size.width, page_h).into(),
    };

    (toolbar_rect, page_rect)
}

fn push_ui_state(
    window: &Window,
    tabs: &TabManager,
    toolbar_wv: &WebView,
    theme: Theme,
    platform: &dyn PlatformBackend,
) {
    let tab = tabs.active_tab();
    let (display_url, is_new_tab) = tab.display_url();
    let acc = platform.system_accessibility();
    let state = UiState {
        tab_title: tab.title.clone(),
        url: display_url,
        is_new_tab,
        is_loading: tab.is_loading,
        can_go_back: tab.can_go_back,
        can_go_forward: tab.can_go_forward,
        is_secure: tab.is_secure(),
        is_maximized: window.is_maximized(),
        theme: match theme {
            Theme::Dark => "dark",
            _ => "light",
        },
        reduce_motion: acc.reduce_motion,
        reduce_transparency: acc.reduce_transparency,
    };

    if let Ok(json) = serde_json::to_string(&state) {
        let script = format!("window.__lumenApplyState && window.__lumenApplyState({json});");
        let _ = toolbar_wv.evaluate_script(&script);
    }
}

fn to_wry_theme(theme: Theme) -> WryTheme {
    match theme {
        Theme::Dark => WryTheme::Dark,
        Theme::Light => WryTheme::Light,
        _ => WryTheme::Auto,
    }
}

fn webview_data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Lumen")
        .join("WebView2")
}
