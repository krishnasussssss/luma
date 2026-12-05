use super::{BrowserShortcut, PlatformBackend, SystemAccessibility};
use crate::adblock::{AdblockService, NetworkDecision, host_from_url, normalize_host};
use crate::adblock_resources::{encode_base64, parse_base64_data_url};
use crate::youtube;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use tao::platform::windows::WindowExtWindows;
use tao::window::{Theme, Window};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
    COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN, COREWEBVIEW2_WEB_RESOURCE_CONTEXT,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST,
    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL, ICoreWebView2, ICoreWebView2_8,
    ICoreWebView2_15, ICoreWebView2_22,
};
use webview2_com::{
    AcceleratorKeyPressedEventHandler, AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    FaviconChangedEventHandler, GetFaviconCompletedHandler,
    IsDocumentPlayingAudioChangedEventHandler, NavigationStartingEventHandler,
    WebResourceRequestedEventHandler, take_pwstr,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::Graphics::Dwm::{
    DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::System::Com::IStream;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_1, VK_9, VK_CONTROL, VK_F, VK_F5, VK_L, VK_LEFT, VK_MENU, VK_R, VK_RIGHT,
    VK_SHIFT, VK_T, VK_TAB, VK_W,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_TOP, SPI_GETCLIENTAREAANIMATION, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetWindowPos, SystemParametersInfoW,
};
use windows_core::{BOOL, HSTRING, Interface, PWSTR, w};
use wry::{WebView, WebViewExtWindows};

pub struct WindowsBackend;

impl PlatformBackend for WindowsBackend {
    fn configure_window(&self, window: &Window, theme: Theme, reduce_transparency: bool) {
        let hwnd = HWND(window.hwnd() as *mut _);
        unsafe {
            let margins = MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

            let corner_pref = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const corner_pref).cast(),
                std::mem::size_of_val(&corner_pref) as u32,
            );
        }

        self.update_window_theme(window, theme, reduce_transparency);
    }

    fn update_window_theme(&self, window: &Window, theme: Theme, reduce_transparency: bool) {
        let hwnd = HWND(window.hwnd() as *mut _);
        let is_dark = BOOL::from(matches!(theme, Theme::Dark));
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const is_dark).cast(),
                std::mem::size_of_val(&is_dark) as u32,
            );

            let backdrop = if reduce_transparency {
                DWMSBT_NONE
            } else {
                DWMSBT_MAINWINDOW
            };
            if DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                (&raw const backdrop).cast(),
                std::mem::size_of_val(&backdrop) as u32,
            )
            .is_err()
                && !reduce_transparency
            {
                let acrylic = DWMSBT_TRANSIENTWINDOW;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    (&raw const acrylic).cast(),
                    std::mem::size_of_val(&acrylic) as u32,
                );
            }
        }
    }

    fn system_accessibility(&self) -> SystemAccessibility {
        let mut animations_enabled = BOOL::from(true);
        let reduce_motion = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some((&raw mut animations_enabled).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
            .is_ok()
                && !animations_enabled.as_bool()
        };

        let mut transparency_enabled: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                w!("EnableTransparency"),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut transparency_enabled).cast()),
                Some(&raw mut size),
            )
        };
        let reduce_transparency = status == ERROR_SUCCESS && transparency_enabled == 0;

        SystemAccessibility {
            reduce_motion,
            reduce_transparency,
        }
    }

    fn stop_loading(&self, webview: &WebView) -> Result<(), String> {
        unsafe { webview.webview().Stop() }.map_err(|e| format!("WebView2 Stop failed: {e}"))
    }

    fn bring_to_front(&self, webview: &WebView) {
        unsafe {
            let _ = SetWindowPos(
                webview.hwnd(),
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    fn is_playing_audio(&self, webview: &WebView) -> bool {
        let Ok(wv8) = webview.webview().cast::<ICoreWebView2_8>() else {
            return false;
        };
        let mut playing = BOOL::from(false);
        unsafe { wv8.IsDocumentPlayingAudio(&mut playing).is_ok() && playing.as_bool() }
    }

    fn supports_request_counting(&self) -> bool {
        true
    }

    fn install_shortcuts(
        &self,
        webview: &WebView,
        on_shortcut: Box<dyn Fn(BrowserShortcut) + Send + Sync>,
    ) -> Result<(), String> {
        let controller = webview.controller();
        let cb = Arc::new(on_shortcut);
        let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else {
                return Ok(());
            };
            unsafe {
                let mut kind = COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN;
                args.KeyEventKind(&mut kind)?;
                if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                    && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
                {
                    return Ok(());
                }

                let mut vk: u32 = 0;
                args.VirtualKey(&mut vk)?;

                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                let alt = GetKeyState(VK_MENU.0 as i32) < 0;
                let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;

                let shortcut = if ctrl && !alt && !shift && vk == VK_L.0 as u32 {
                    Some(BrowserShortcut::FocusAddressBar)
                } else if (ctrl && !alt && !shift && vk == VK_R.0 as u32)
                    || (!ctrl && !alt && !shift && vk == VK_F5.0 as u32)
                {
                    Some(BrowserShortcut::Reload)
                } else if ctrl && !alt && !shift && vk == VK_T.0 as u32 {
                    Some(BrowserShortcut::NewTab)
                } else if ctrl && !alt && !shift && vk == VK_W.0 as u32 {
                    Some(BrowserShortcut::CloseTab)
                } else if ctrl && !alt && shift && vk == VK_T.0 as u32 {
                    Some(BrowserShortcut::ReopenClosedTab)
                } else if ctrl && !alt && shift && vk == VK_F.0 as u32 {
                    Some(BrowserShortcut::ToggleFrameOverlay)
                } else if ctrl && !alt && !shift && vk == VK_TAB.0 as u32 {
                    Some(BrowserShortcut::NextTab)
                } else if ctrl && !alt && shift && vk == VK_TAB.0 as u32 {
                    Some(BrowserShortcut::PrevTab)
                } else if ctrl && !alt && !shift && vk >= VK_1.0 as u32 && vk <= VK_9.0 as u32 {
                    Some(BrowserShortcut::SelectTab((vk - VK_1.0 as u32) as usize))
                } else if alt && !ctrl && !shift && vk == VK_LEFT.0 as u32 {
                    Some(BrowserShortcut::Back)
                } else if alt && !ctrl && !shift && vk == VK_RIGHT.0 as u32 {
                    Some(BrowserShortcut::Forward)
                } else {
                    None
                };

                if let Some(sc) = shortcut {
                    args.SetHandled(true)?;
                    cb(sc);
                }
            }
            Ok(())
        }));

        let mut token = 0i64;
        unsafe { controller.add_AcceleratorKeyPressed(&handler, &mut token) }
            .map_err(|e| format!("Failed to attach accelerator key handler: {e}"))?;
        Ok(())
    }

    fn install_page_observers(
        &self,
        webview: &WebView,
        on_favicon: Box<dyn Fn(Option<String>) + Send + Sync>,
        on_audio_changed: Box<dyn Fn(bool) + Send + Sync>,
    ) -> Result<(), String> {
        let core = webview.webview();

        if let Ok(wv8) = core.cast::<ICoreWebView2_8>() {
            let audio_cb = Arc::new(on_audio_changed);
            let wv8_clone = wv8.clone();
            let handler = IsDocumentPlayingAudioChangedEventHandler::create(Box::new(
                move |_sender, _args| {
                    let mut playing = BOOL::from(false);
                    if unsafe { wv8_clone.IsDocumentPlayingAudio(&mut playing) }.is_ok() {
                        audio_cb(playing.as_bool());
                    }
                    Ok(())
                },
            ));
            let mut token = 0i64;
            let _ = unsafe { wv8.add_IsDocumentPlayingAudioChanged(&handler, &mut token) };
        }

        if let Ok(wv15) = core.cast::<ICoreWebView2_15>() {
            let fav_cb = Arc::new(on_favicon);
            let wv15_clone = wv15.clone();
            let handler = FaviconChangedEventHandler::create(Box::new(move |_sender, _args| {
                let fav_cb_inner = Arc::clone(&fav_cb);
                let completed = GetFaviconCompletedHandler::create(Box::new(
                    move |hr, stream: Option<IStream>| {
                        if hr.is_err() {
                            fav_cb_inner(None);
                            return Ok(());
                        }
                        if let Some(stream) = stream {
                            let bytes = read_istream_bytes(&stream, 256 * 1024);
                            if !bytes.is_empty() {
                                let encoded = encode_base64(&bytes);
                                fav_cb_inner(Some(format!("data:image/png;base64,{encoded}")));
                                return Ok(());
                            }
                        }
                        fav_cb_inner(None);
                        Ok(())
                    },
                ));
                let _ = unsafe {
                    wv15_clone.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &completed)
                };
                Ok(())
            }));
            let mut token = 0i64;
            let _ = unsafe { wv15.add_FaviconChanged(&handler, &mut token) };
        }

        Ok(())
    }

    fn install_adblock_hooks(
        &self,
        webview: &WebView,
        adblock: Arc<AdblockService>,
        on_blocked: Box<dyn Fn() + Send + Sync>,
    ) -> Result<(), String> {
        let core = webview.webview();
        let env = webview.environment();

        // Register request filter covering documents, subresources, and worker requests where supported.
        unsafe {
            if let Ok(wv22) = core.cast::<ICoreWebView2_22>() {
                wv22.AddWebResourceRequestedFilterWithRequestSourceKinds(
                    w!("*"),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                )
                .map_err(|e| format!("AddWebResourceRequestedFilterWithRequestSourceKinds: {e}"))?;
            } else {
                core.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)
                    .map_err(|e| format!("AddWebResourceRequestedFilter: {e}"))?;
            }
        }

        let current_doc_url = Arc::new(RwLock::new(String::new()));
        let frame_scripts = Arc::new(Mutex::new(FrameScriptCache::default()));
        let blocked_cb = Arc::new(on_blocked);

        // Update current main-frame URL and document-start scriptlets/cosmetics on NavigationStarting.
        {
            let doc_url_lock = Arc::clone(&current_doc_url);
            let adblock_nav = Arc::clone(&adblock);
            let frame_scripts_nav = Arc::clone(&frame_scripts);
            let core_nav = core.clone();
            let nav_handler = NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                let mut uri_pwstr = PWSTR::null();
                if unsafe { args.Uri(&mut uri_pwstr) }.is_ok() {
                    let uri = take_pwstr(uri_pwstr);
                    if let Ok(mut w) = doc_url_lock.write() {
                        *w = uri.clone();
                    }
                    let host = host_from_url(&uri);
                    refresh_document_start_script(
                        &core_nav,
                        &adblock_nav,
                        &frame_scripts_nav,
                        &uri,
                        &host,
                        true,
                    );
                }
                Ok(())
            }));
            let mut token = 0i64;
            unsafe { core.add_NavigationStarting(&nav_handler, &mut token) }
                .map_err(|e| format!("add_NavigationStarting: {e}"))?;
        }

        // Intercept all requests (including subframes and worker requests) in WebResourceRequested.
        {
            let doc_url_lock = Arc::clone(&current_doc_url);
            let adblock_req = Arc::clone(&adblock);
            let frame_scripts_req = Arc::clone(&frame_scripts);
            let core_req = core.clone();
            let req_handler =
                WebResourceRequestedEventHandler::create(Box::new(move |_sender, args| {
                    let Some(args) = args else {
                        return Ok(());
                    };
                    let request = unsafe { args.Request() }?;
                    let mut uri_pwstr = PWSTR::null();
                    unsafe { request.Uri(&mut uri_pwstr) }?;
                    let url = take_pwstr(uri_pwstr);

                    let lower = url.to_ascii_lowercase();
                    if lower.starts_with("http://lumen.localhost/")
                        || lower.starts_with("https://lumen.localhost/")
                        || lower.starts_with("lumen://")
                        || lower.starts_with("about:")
                        || lower.starts_with("data:")
                        || lower.starts_with("blob:")
                    {
                        return Ok(());
                    }

                    let mut ctx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
                    let _ = unsafe { args.ResourceContext(&mut ctx) };
                    let req_type = map_resource_context(ctx);

                    let mut method_pwstr = PWSTR::null();
                    let method = if unsafe { request.Method(&mut method_pwstr) }.is_ok() {
                        take_pwstr(method_pwstr)
                    } else {
                        "GET".to_string()
                    };

                    let referer = unsafe { request.Headers() }.ok().and_then(|headers| {
                        let mut val = PWSTR::null();
                        unsafe { headers.GetHeader(w!("Referer"), &mut val) }
                            .ok()
                            .map(|()| take_pwstr(val))
                    });
                    let main_url = doc_url_lock
                        .read()
                        .map(|s| s.clone())
                        .unwrap_or_default();
                    let source_url = referer
                        .filter(|r| !r.is_empty())
                        .unwrap_or_else(|| {
                            if main_url.is_empty() {
                                url.clone()
                            } else {
                                main_url.clone()
                            }
                        });
                    let page_host = if main_url.is_empty() {
                        host_from_url(&source_url)
                    } else {
                        host_from_url(&main_url)
                    };

                    if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT {
                        refresh_document_start_script(
                            &core_req,
                            &adblock_req,
                            &frame_scripts_req,
                            &url,
                            &page_host,
                            false,
                        );
                    }

                    match adblock_req.check_network(
                        &url,
                        &source_url,
                        req_type,
                        &method,
                        &page_host,
                    ) {
                        NetworkDecision::Allow => {}
                        NetworkDecision::Block => {
                            if youtube::is_youtube_host(&page_host) {
                                eprintln!("[Lumen YT] Layer 1 (Network): blocked {url}");
                            }
                            let response = unsafe {
                                env.CreateWebResourceResponse(
                                    None,
                                    403,
                                    w!("Blocked by Lumen"),
                                    w!("Content-Length: 0\r\nAccess-Control-Allow-Origin: *"),
                                )
                            }?;
                            unsafe { args.SetResponse(&response) }?;
                            blocked_cb();
                        }
                        NetworkDecision::Redirect { data_url } => {
                            if youtube::is_youtube_host(&page_host) {
                                eprintln!("[Lumen YT] Layer 1 (Network): redirected {url}");
                            }
                            if let Some((mime, bytes)) = parse_base64_data_url(&data_url) {
                                let stream = if bytes.is_empty() {
                                    None
                                } else {
                                    unsafe { SHCreateMemStream(Some(&bytes)) }
                                };
                                let headers = HSTRING::from(format!(
                                    "Content-Type: {mime}\r\nAccess-Control-Allow-Origin: *"
                                ));
                                let response = unsafe {
                                    env.CreateWebResourceResponse(
                                        stream.as_ref(),
                                        200,
                                        w!("OK"),
                                        &headers,
                                    )
                                }?;
                                unsafe { args.SetResponse(&response) }?;
                                blocked_cb();
                            }
                        }
                    }

                    Ok(())
                }));

            let mut token = 0i64;
            unsafe { core.add_WebResourceRequested(&req_handler, &mut token) }
                .map_err(|e| format!("add_WebResourceRequested: {e}"))?;
        }

        Ok(())
    }
}

#[derive(Default)]
struct FrameScriptCache {
    registered_id: Option<String>,
    host_scripts: HashMap<String, String>,
    order: Vec<String>,
}

fn refresh_document_start_script(
    core: &ICoreWebView2,
    adblock: &AdblockService,
    cache: &Arc<Mutex<FrameScriptCache>>,
    frame_url: &str,
    page_host: &str,
    reset_frames: bool,
) {
    let frame_host = normalize_host(&host_from_url(frame_url));
    if frame_host.is_empty() {
        return;
    }

    let mut script_for_frame = String::new();
    if let Some((res, base_script)) = adblock.cosmetic_for_url(frame_url, page_host) {
        if youtube::is_youtube_host(&frame_host) && !res.injected_script.is_empty() {
            eprintln!("[Lumen YT] Layer 1 (FilterList): active scriptlets for {frame_host}");
        }
        script_for_frame.push_str(&base_script);
    }
    if youtube::is_youtube_host(&frame_host) && adblock.is_enabled_for_host(page_host) {
        if !script_for_frame.is_empty() {
            script_for_frame.push('\n');
        }
        script_for_frame.push_str(&youtube::build_youtube_document_start_script());
        eprintln!("[Lumen YT] Layers 2-4 armed at document_start for {frame_host}");
    }

    let combined = {
        let Ok(mut guard) = cache.lock() else {
            return;
        };
        if reset_frames {
            guard.host_scripts.clear();
            guard.order.clear();
        }
        if !script_for_frame.is_empty() {
            if !guard.host_scripts.contains_key(&frame_host) {
                if guard.order.len() >= 8 {
                    let oldest = guard.order.remove(0);
                    guard.host_scripts.remove(&oldest);
                }
                guard.order.push(frame_host.clone());
            }
            guard.host_scripts.insert(frame_host, script_for_frame);
        }

        if let Some(old_id) = guard.registered_id.take() {
            let old_h = HSTRING::from(old_id);
            unsafe {
                let _ = core.RemoveScriptToExecuteOnDocumentCreated(&old_h);
            }
        }

        if guard.host_scripts.is_empty() {
            return;
        }

        let mut js = String::from("(function(){\nvar h=(location.hostname||'').toLowerCase().replace(/^www\\./,'');\nvar m={\n");
        for (host, body) in &guard.host_scripts {
            if let Ok(key_json) = serde_json::to_string(host) {
                js.push_str(&format!("{key_json}:function(){{\n{body}\n}},\n"));
            }
        }
        js.push_str("};\nvar fn=m[h];\nif(fn){try{fn();}catch(_){}}\n})();");
        js
    };

    let cache_for_cb = Arc::clone(cache);
    let completed = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(
        move |hr, id| {
            if hr.is_ok() {
                let id_str = id.to_string();
                if !id_str.is_empty() {
                    if let Ok(mut guard) = cache_for_cb.lock() {
                        guard.registered_id = Some(id_str);
                    }
                }
            }
            Ok(())
        },
    ));
    let js_h = HSTRING::from(combined);
    unsafe {
        let _ = core.AddScriptToExecuteOnDocumentCreated(&js_h, &completed);
    }
}

fn map_resource_context(ctx: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) -> &'static str {
    if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT {
        "sub_frame"
    } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET {
        "stylesheet"
    } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT {
        "script"
    } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE {
        "image"
    } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA {
        "media"
    } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT {
        "font"
    } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST {
        "xmlhttprequest"
    } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH {
        "fetch"
    } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING {
        "ping"
    } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET {
        "websocket"
    } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT {
        "csp_report"
    } else {
        "other"
    }
}

fn read_istream_bytes(stream: &IStream, max_bytes: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let mut read = 0u32;
        let hr = unsafe { stream.Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut read)) };
        if hr.is_err() || read == 0 {
            break;
        }
        let take = (read as usize).min(max_bytes.saturating_sub(out.len()));
        out.extend_from_slice(&buf[..take]);
        if out.len() >= max_bytes {
            break;
        }
    }
    out
}
