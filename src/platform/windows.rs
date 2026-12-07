use super::{
    BrowserShortcut, PageLifecycleCallbacks, PermissionPromptRequest, PlatformBackend,
    PlatformDownloadEvent, SystemAccessibility,
};
use crate::adblock::{AdblockService, NetworkDecision, host_from_url, normalize_host};
use crate::adblock_resources::{encode_base64, parse_base64_data_url};
use crate::downloads::{DownloadId, DownloadItem, DownloadStatus, default_download_dir};
use crate::storage::StorageService;
use crate::youtube;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use tao::platform::windows::WindowExtWindows;
use tao::window::{Theme, Window};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND, COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED,
    COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED, COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG,
    COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    COREWEBVIEW2_PERMISSION_KIND, COREWEBVIEW2_PERMISSION_KIND_CAMERA,
    COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION, COREWEBVIEW2_PERMISSION_KIND_MICROPHONE,
    COREWEBVIEW2_PERMISSION_STATE_ALLOW, COREWEBVIEW2_PERMISSION_STATE_DENY,
    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE, COREWEBVIEW2_WEB_ERROR_STATUS,
    COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED, COREWEBVIEW2_WEB_RESOURCE_CONTEXT,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST,
    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL, ICoreWebView2, ICoreWebView2_3,
    ICoreWebView2_4, ICoreWebView2_8, ICoreWebView2_11, ICoreWebView2_13, ICoreWebView2_15,
    ICoreWebView2_19, ICoreWebView2_22, ICoreWebView2BrowserExtension, ICoreWebView2Deferral,
    ICoreWebView2DownloadOperation, ICoreWebView2Environment9,
    ICoreWebView2PermissionRequestedEventArgs, ICoreWebView2Profile7, ICoreWebView2Settings4,
    ICoreWebView2Settings6,
};
use webview2_com::{
    AcceleratorKeyPressedEventHandler, AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    BrowserExtensionEnableCompletedHandler, BrowserExtensionRemoveCompletedHandler,
    BytesReceivedChangedEventHandler, ContainsFullScreenElementChangedEventHandler,
    ContextMenuRequestedEventHandler, CustomItemSelectedEventHandler,
    DownloadStartingEventHandler, FaviconChangedEventHandler, GetFaviconCompletedHandler,
    IsDocumentPlayingAudioChangedEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    PermissionRequestedEventHandler, ProcessFailedEventHandler,
    ProfileAddBrowserExtensionCompletedHandler, ProfileGetBrowserExtensionsCompletedHandler,
    StateChangedEventHandler, TrySuspendCompletedHandler, WebResourceRequestedEventHandler,
    take_pwstr,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::Graphics::Dwm::{
    DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, IStream};
use windows::Win32::System::Memory::{SETPROCESSWORKINGSETSIZEEX_FLAGS, SetProcessWorkingSetSizeEx};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_0, VK_1, VK_9, VK_ADD, VK_B, VK_CONTROL, VK_D, VK_E, VK_F, VK_F5, VK_G, VK_H,
    VK_L, VK_LEFT, VK_MENU, VK_N, VK_NUMPAD0, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PLUS, VK_P, VK_R,
    VK_RIGHT, VK_SHIFT, VK_SUBTRACT, VK_T, VK_TAB, VK_W,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
    SHCreateMemStream, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_TOP, SPI_GETCLIENTAREAANIMATION, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetWindowPos, SystemParametersInfoW,
};
use windows_core::{BOOL, HSTRING, Interface, PWSTR, w};
use wry::{WebView, WebViewExtWindows};

pub struct WindowsBackend {
    downloads: Arc<Mutex<HashMap<DownloadId, ICoreWebView2DownloadOperation>>>,
    next_download_id: Arc<AtomicU64>,
    pending_permissions: Arc<
        Mutex<
            HashMap<
                u64,
                (
                    ICoreWebView2PermissionRequestedEventArgs,
                    ICoreWebView2Deferral,
                ),
            >,
        >,
    >,
    next_perm_id: Arc<AtomicU64>,
}

impl WindowsBackend {
    pub fn new() -> Self {
        Self {
            downloads: Arc::new(Mutex::new(HashMap::new())),
            next_download_id: Arc::new(AtomicU64::new(1)),
            pending_permissions: Arc::new(Mutex::new(HashMap::new())),
            next_perm_id: Arc::new(AtomicU64::new(1)),
        }
    }
}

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
        if let Ok(guard) = self.downloads.lock() {
            if let Some(op) = guard.get(&id) {
                unsafe {
                    let _ = op.Cancel();
                }
            }
        }
    }

    fn resolve_permission(&self, req_id: u64, allow: bool) {
        let entry = self
            .pending_permissions
            .lock()
            .ok()
            .and_then(|mut g| g.remove(&req_id));
        if let Some((args, deferral)) = entry {
            unsafe {
                let state = if allow {
                    COREWEBVIEW2_PERMISSION_STATE_ALLOW
                } else {
                    COREWEBVIEW2_PERMISSION_STATE_DENY
                };
                let _ = args.SetState(state);
                let _ = deferral.Complete();
            }
        }
    }

    fn configure_chrome_webview(&self, webview: &WebView) {
        let core = webview.webview();
        if let Ok(settings) = unsafe { core.Settings() } {
            unsafe {
                let _ = settings.SetIsStatusBarEnabled(false);
                let _ = settings.SetIsBuiltInErrorPageEnabled(false);
                if !cfg!(debug_assertions) {
                    let _ = settings.SetAreDefaultContextMenusEnabled(false);
                }
            }
            if let Ok(s4) = settings.cast::<ICoreWebView2Settings4>() {
                unsafe {
                    let _ = s4.SetIsPasswordAutosaveEnabled(false);
                    let _ = s4.SetIsGeneralAutofillEnabled(false);
                }
            }
            if let Ok(s6) = settings.cast::<ICoreWebView2Settings6>() {
                unsafe {
                    let _ = s6.SetIsSwipeNavigationEnabled(false);
                }
            }
        }
        self.set_low_memory_mode(webview, true);
    }

    fn set_low_memory_mode(&self, webview: &WebView, low: bool) {
        if let Ok(wv19) = webview.webview().cast::<ICoreWebView2_19>() {
            let level = if low {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            };
            unsafe {
                let _ = wv19.SetMemoryUsageTargetLevel(level);
            }
        }
    }

    fn set_suspended(&self, webview: &WebView, suspended: bool) {
        if let Ok(wv3) = webview.webview().cast::<ICoreWebView2_3>() {
            if suspended {
                let handler = TrySuspendCompletedHandler::create(Box::new(|_hr, _ok| Ok(())));
                unsafe {
                    let _ = wv3.TrySuspend(&handler);
                }
            } else {
                unsafe {
                    let _ = wv3.Resume();
                }
            }
        }
    }

    fn trim_process_memory(&self) {
        unsafe {
            let proc_handle = GetCurrentProcess();
            let _ = SetProcessWorkingSetSizeEx(
                proc_handle,
                usize::MAX,
                usize::MAX,
                SETPROCESSWORKINGSETSIZEEX_FLAGS(0),
            );
        }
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
                } else if ctrl && !alt && shift && vk == VK_N.0 as u32 {
                    Some(BrowserShortcut::PrivateWindow)
                } else if ctrl && !alt && shift && vk == VK_G.0 as u32 {
                    Some(BrowserShortcut::ToggleProfileWheel)
                } else if ctrl && !alt && shift && vk == VK_E.0 as u32 {
                    Some(BrowserShortcut::ToggleExtensions)
                } else if ctrl && !alt && !shift && vk == VK_D.0 as u32 {
                    Some(BrowserShortcut::BookmarkToggle)
                } else if ctrl && !alt && shift && vk == VK_B.0 as u32 {
                    Some(BrowserShortcut::ToggleBookmarksBar)
                } else if ctrl && !alt && !shift && vk == VK_F.0 as u32 {
                    Some(BrowserShortcut::FindInPage)
                } else if ctrl && !alt && shift && vk == VK_F.0 as u32 {
                    Some(BrowserShortcut::ToggleFrameOverlay)
                } else if ctrl && !alt && (vk == VK_OEM_PLUS.0 as u32 || vk == VK_ADD.0 as u32) {
                    Some(BrowserShortcut::ZoomIn)
                } else if ctrl && !alt && (vk == VK_OEM_MINUS.0 as u32 || vk == VK_SUBTRACT.0 as u32) {
                    Some(BrowserShortcut::ZoomOut)
                } else if ctrl && !alt && !shift && (vk == VK_0.0 as u32 || vk == VK_NUMPAD0.0 as u32) {
                    Some(BrowserShortcut::ZoomReset)
                } else if ctrl && !alt && !shift && vk == VK_P.0 as u32 {
                    Some(BrowserShortcut::Print)
                } else if ctrl && !alt && !shift && vk == VK_OEM_COMMA.0 as u32 {
                    Some(BrowserShortcut::OpenSettings)
                } else if ctrl && !alt && !shift && vk == VK_H.0 as u32 {
                    Some(BrowserShortcut::OpenHistory)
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

    fn install_page_hooks(
        &self,
        webview: &WebView,
        adblock: Arc<AdblockService>,
        storage: Arc<StorageService>,
        block_popups: Arc<AtomicBool>,
        on_blocked: Box<dyn Fn() + Send + Sync>,
        callbacks: PageLifecycleCallbacks,
    ) -> Result<(), String> {
        let core = webview.webview();
        let env = webview.environment();

        // 1. Audio state observer
        if let Ok(wv8) = core.cast::<ICoreWebView2_8>() {
            let audio_cb = Arc::new(callbacks.on_audio_changed);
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

        // 2. Favicon observer
        if let Ok(wv15) = core.cast::<ICoreWebView2_15>() {
            let fav_cb = Arc::new(callbacks.on_favicon);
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

        // 3. Fullscreen video support
        {
            let fs_cb = Arc::new(callbacks.on_fullscreen_changed);
            let handler = ContainsFullScreenElementChangedEventHandler::create(Box::new(
                move |sender, _args| {
                    if let Some(wv) = sender {
                        let mut fs = BOOL::from(false);
                        if unsafe { wv.ContainsFullScreenElement(&mut fs) }.is_ok() {
                            fs_cb(fs.as_bool());
                        }
                    }
                    Ok(())
                },
            ));
            let mut token = 0i64;
            let _ = unsafe { core.add_ContainsFullScreenElementChanged(&handler, &mut token) };
        }

        // 4. Right-click Context Menu: add "Open link in new tab" when target has a link URI
        let new_tab_cb = Arc::new(callbacks.on_open_in_new_tab);
        if let (Ok(wv11), Ok(env9)) = (
            core.cast::<ICoreWebView2_11>(),
            env.cast::<ICoreWebView2Environment9>(),
        ) {
            let new_tab_ctx = Arc::clone(&new_tab_cb);
            let handler = ContextMenuRequestedEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                unsafe {
                    let target = args.ContextMenuTarget()?;
                    let mut has_link = BOOL::from(false);
                    target.HasLinkUri(&mut has_link)?;
                    if !has_link.as_bool() {
                        return Ok(());
                    }
                    let mut link_pwstr = PWSTR::null();
                    target.LinkUri(&mut link_pwstr)?;
                    let link_uri = take_pwstr(link_pwstr);
                    if link_uri.is_empty() {
                        return Ok(());
                    }

                    let item = env9.CreateContextMenuItem(
                        w!("Open link in new tab"),
                        None,
                        COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
                    )?;
                    let cb_item = Arc::clone(&new_tab_ctx);
                    let selected_handler =
                        CustomItemSelectedEventHandler::create(Box::new(move |_s, _a| {
                            cb_item(link_uri.clone());
                            Ok(())
                        }));
                    let mut item_token = 0i64;
                    item.add_CustomItemSelected(&selected_handler, &mut item_token)?;

                    let menu_items = args.MenuItems()?;
                    menu_items.InsertValueAtIndex(0, &item)?;
                }
                Ok(())
            }));
            let mut token = 0i64;
            let _ = unsafe { wv11.add_ContextMenuRequested(&handler, &mut token) };
        }

        // 5. NewWindowRequested: popup blocking & opening clicked links as new tabs
        {
            let new_tab_win = Arc::clone(&new_tab_cb);
            let popup_cb = Arc::new(callbacks.on_popup_blocked);
            let handler = NewWindowRequestedEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                unsafe {
                    let mut uri_pwstr = PWSTR::null();
                    args.Uri(&mut uri_pwstr)?;
                    let uri = take_pwstr(uri_pwstr);
                    let mut is_user = BOOL::from(false);
                    args.IsUserInitiated(&mut is_user)?;
                    args.SetHandled(true)?;
                    if !is_user.as_bool() && block_popups.load(Ordering::Relaxed) {
                        popup_cb();
                    } else if !uri.is_empty() {
                        new_tab_win(uri);
                    }
                }
                Ok(())
            }));
            let mut token = 0i64;
            let _ = unsafe { core.add_NewWindowRequested(&handler, &mut token) };
        }

        // 6. Downloads with live progress and Cancel
        if let Ok(wv4) = core.cast::<ICoreWebView2_4>() {
            let dl_map = Arc::clone(&self.downloads);
            let dl_seq = Arc::clone(&self.next_download_id);
            let dl_cb = Arc::new(callbacks.on_download_event);
            let handler = DownloadStartingEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                unsafe {
                    let op = args.DownloadOperation()?;
                    let mut uri_pwstr = PWSTR::null();
                    op.Uri(&mut uri_pwstr)?;
                    let url = take_pwstr(uri_pwstr);

                    let mut orig_path_pwstr = PWSTR::null();
                    args.ResultFilePath(&mut orig_path_pwstr)?;
                    let orig_path = take_pwstr(orig_path_pwstr);
                    let file_name = PathBuf::from(&orig_path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("download")
                        .to_string();

                    let dest_path = unique_download_path(&file_name);
                    let dest_str = dest_path.to_string_lossy().to_string();
                    let _ = args.SetResultFilePath(&HSTRING::from(dest_str.clone()));
                    let _ = args.SetHandled(true);

                    let mut total: i64 = -1;
                    let _ = op.TotalBytesToReceive(&mut total);

                    let id = dl_seq.fetch_add(1, Ordering::Relaxed);
                    if let Ok(mut g) = dl_map.lock() {
                        g.insert(id, op.clone());
                    }

                    dl_cb(PlatformDownloadEvent::Started(DownloadItem {
                        id,
                        filename: file_name,
                        url,
                        path: dest_str,
                        received_bytes: 0,
                        total_bytes: total,
                        status: DownloadStatus::InProgress,
                    }));

                    let dl_cb_prog = Arc::clone(&dl_cb);
                    let op_prog = op.clone();
                    let prog_handler = BytesReceivedChangedEventHandler::create(Box::new(
                        move |_s, _a| {
                            let mut rec: i64 = 0;
                            let mut tot: i64 = -1;
                            let _ = op_prog.BytesReceived(&mut rec);
                            let _ = op_prog.TotalBytesToReceive(&mut tot);
                            dl_cb_prog(PlatformDownloadEvent::Progress {
                                id,
                                received_bytes: rec,
                                total_bytes: tot,
                            });
                            Ok(())
                        },
                    ));
                    let mut ptok = 0i64;
                    let _ = op.add_BytesReceivedChanged(&prog_handler, &mut ptok);

                    let dl_cb_state = Arc::clone(&dl_cb);
                    let dl_map_done = Arc::clone(&dl_map);
                    let op_state = op.clone();
                    let state_handler =
                        StateChangedEventHandler::create(Box::new(move |_s, _a| {
                            let mut st = COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED;
                            if op_state.State(&mut st).is_ok() {
                                let mapped = if st == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
                                    Some(DownloadStatus::Completed)
                                } else if st == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
                                    Some(DownloadStatus::Cancelled)
                                } else {
                                    None
                                };
                                if let Some(status) = mapped {
                                    if let Ok(mut g) = dl_map_done.lock() {
                                        g.remove(&id);
                                    }
                                    dl_cb_state(PlatformDownloadEvent::Finished { id, status });
                                }
                            }
                            Ok(())
                        }));
                    let mut stok = 0i64;
                    let _ = op.add_StateChanged(&state_handler, &mut stok);
                }
                Ok(())
            }));
            let mut token = 0i64;
            let _ = unsafe { wv4.add_DownloadStarting(&handler, &mut token) };
        }

        // 7. Permission prompts (Camera, Microphone, Location) with SQLite memory + async deferral
        {
            let perm_cb = Arc::new(callbacks.on_permission_request);
            let perm_map = Arc::clone(&self.pending_permissions);
            let perm_seq = Arc::clone(&self.next_perm_id);
            let storage_perm = Arc::clone(&storage);
            let handler = PermissionRequestedEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                unsafe {
                    let mut kind = COREWEBVIEW2_PERMISSION_KIND(0);
                    args.PermissionKind(&mut kind)?;
                    let Some(kind_str) = map_permission_kind(kind) else {
                        return Ok(());
                    };
                    let mut uri_pwstr = PWSTR::null();
                    args.Uri(&mut uri_pwstr)?;
                    let uri = take_pwstr(uri_pwstr);
                    let host = host_from_url(&uri);
                    if host.is_empty() {
                        return Ok(());
                    }
                    if let Some(saved) = storage_perm.get_permission(&host, kind_str) {
                        args.SetState(if saved {
                            COREWEBVIEW2_PERMISSION_STATE_ALLOW
                        } else {
                            COREWEBVIEW2_PERMISSION_STATE_DENY
                        })?;
                        return Ok(());
                    }
                    let deferral = args.GetDeferral()?;
                    let req_id = perm_seq.fetch_add(1, Ordering::Relaxed);
                    if let Ok(mut g) = perm_map.lock() {
                        g.insert(req_id, (args.clone(), deferral));
                    }
                    perm_cb(PermissionPromptRequest {
                        req_id,
                        host,
                        kind: kind_str.to_string(),
                    });
                }
                Ok(())
            }));
            let mut token = 0i64;
            let _ = unsafe { core.add_PermissionRequested(&handler, &mut token) };
        }

        // 8. Navigation tracking, Error pages, Process crash recovery, and Adblock/YouTube hooks
        let current_doc_url = Arc::new(RwLock::new(String::new()));
        let frame_scripts = Arc::new(Mutex::new(FrameScriptCache::default()));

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

        {
            let doc_url_lock = Arc::clone(&current_doc_url);
            let err_cb = Arc::new(callbacks.on_navigation_error);
            let comp_handler =
                NavigationCompletedEventHandler::create(Box::new(move |_sender, args| {
                    let Some(args) = args else {
                        return Ok(());
                    };
                    let mut ok = BOOL::from(true);
                    if unsafe { args.IsSuccess(&mut ok) }.is_ok() && !ok.as_bool() {
                        let mut status = COREWEBVIEW2_WEB_ERROR_STATUS(0);
                        let _ = unsafe { args.WebErrorStatus(&mut status) };
                        if status != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                            let failed_url = doc_url_lock
                                .read()
                                .map(|s| s.clone())
                                .unwrap_or_default();
                            if !failed_url.starts_with("http://lumen.localhost/")
                                && !failed_url.starts_with("lumen://")
                                && !failed_url.is_empty()
                            {
                                err_cb(failed_url, format!("Network error (code {})", status.0));
                            }
                        }
                    }
                    Ok(())
                }));
            let mut token = 0i64;
            let _ = unsafe { core.add_NavigationCompleted(&comp_handler, &mut token) };
        }

        {
            let fail_cb = Arc::new(callbacks.on_process_failed);
            let fail_handler =
                ProcessFailedEventHandler::create(Box::new(move |_sender, args| {
                    let Some(args) = args else {
                        return Ok(());
                    };
                    let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED;
                    if unsafe { args.ProcessFailedKind(&mut kind) }.is_ok() {
                        let label = if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
                            "Browser process exited"
                        } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE {
                            "Page became unresponsive"
                        } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED {
                            "Subframe crashed"
                        } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
                            "Page renderer crashed"
                        } else {
                            "Web process failed"
                        };
                        fail_cb(label.to_string());
                    }
                    Ok(())
                }));
            let mut token = 0i64;
            let _ = unsafe { core.add_ProcessFailed(&fail_handler, &mut token) };
        }

        // 9. WebResourceRequested ad blocking + worker filtering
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

        let blocked_cb = Arc::new(on_blocked);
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
                        || lower.starts_with("chrome-extension://")
                        || lower.starts_with("extension://")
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

        // 10. Subtle 60fps cursor motion blur (idle-zero CPU when cursor rests)
        {
            let blur_h = HSTRING::from(CURSOR_MOTION_BLUR_JS);
            let done = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(
                move |_hr, _id| Ok(()),
            ));
            unsafe {
                let _ = core.AddScriptToExecuteOnDocumentCreated(&blur_h, &done);
            }
        }

        Ok(())
    }

    fn install_browser_extension(
        &self,
        webview: &WebView,
        folder_path: &Path,
        on_done: Box<dyn FnOnce(Result<(String, bool), String>) + Send>,
    ) {
        let core = match unsafe { webview.controller().CoreWebView2() } {
            Ok(c) => c,
            Err(e) => {
                on_done(Err(format!("CoreWebView2 unavailable: {e}")));
                return;
            }
        };
        let profile7 = match core
            .cast::<ICoreWebView2_13>()
            .and_then(|wv13| unsafe { wv13.Profile() })
            .and_then(|prof| prof.cast::<ICoreWebView2Profile7>())
        {
            Ok(p) => p,
            Err(e) => {
                on_done(Err(format!("WebView2 Profile7 extensions API unavailable: {e}")));
                return;
            }
        };

        let slot_arc: Arc<Mutex<Option<Box<dyn FnOnce(Result<(String, bool), String>) + Send>>>> =
            Arc::new(Mutex::new(Some(on_done)));
        let slot_cb = Arc::clone(&slot_arc);
        let path_h = HSTRING::from(folder_path.to_string_lossy().as_ref());
        let handler = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(
            move |hr, ext_opt: Option<ICoreWebView2BrowserExtension>| {
                if let Some(cb) = slot_cb.lock().ok().and_then(|mut g| g.take()) {
                    if let Err(e) = hr {
                        cb(Err(format!("AddBrowserExtension failed: {e}")));
                    } else if let Some(ext) = ext_opt {
                        let mut id_pw = PWSTR::null();
                        let id = if unsafe { ext.Id(&mut id_pw) }.is_ok() {
                            take_pwstr(id_pw)
                        } else {
                            String::new()
                        };
                        let mut enabled_b = BOOL::from(true);
                        let _ = unsafe { ext.IsEnabled(&mut enabled_b) };
                        cb(Ok((id, enabled_b.as_bool())));
                    } else {
                        cb(Err("WebView2 returned no extension handle".to_string()));
                    }
                }
                Ok(())
            },
        ));
        if let Err(e) = unsafe { profile7.AddBrowserExtension(&path_h, &handler) }
            && let Some(cb) = slot_arc.lock().ok().and_then(|mut g| g.take())
        {
            cb(Err(format!("AddBrowserExtension call failed: {e}")));
        }
    }

    fn set_browser_extension_enabled(&self, webview: &WebView, wv_ext_id: &str, enabled: bool) {
        if wv_ext_id.is_empty() {
            return;
        }
        let target_id = wv_ext_id.to_string();
        with_webview_profile7(webview, move |profile7| {
            let handler = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(
                move |hr, list_opt| {
                    if hr.is_ok()
                        && let Some(list) = list_opt
                    {
                        let mut count = 0u32;
                        if unsafe { list.Count(&mut count) }.is_ok() {
                            for idx in 0..count {
                                if let Ok(ext) = unsafe { list.GetValueAtIndex(idx) } {
                                    let mut id_pw = PWSTR::null();
                                    if unsafe { ext.Id(&mut id_pw) }.is_ok()
                                        && take_pwstr(id_pw) == target_id
                                    {
                                        let done = BrowserExtensionEnableCompletedHandler::create(
                                            Box::new(|_hr| Ok(())),
                                        );
                                        let _ = unsafe {
                                            ext.Enable(enabled, &done)
                                        };
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    Ok(())
                },
            ));
            let _ = unsafe { profile7.GetBrowserExtensions(&handler) };
        });
    }

    fn remove_browser_extension(&self, webview: &WebView, wv_ext_id: &str) {
        if wv_ext_id.is_empty() {
            return;
        }
        let target_id = wv_ext_id.to_string();
        with_webview_profile7(webview, move |profile7| {
            let handler = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(
                move |hr, list_opt| {
                    if hr.is_ok()
                        && let Some(list) = list_opt
                    {
                        let mut count = 0u32;
                        if unsafe { list.Count(&mut count) }.is_ok() {
                            for idx in 0..count {
                                if let Ok(ext) = unsafe { list.GetValueAtIndex(idx) } {
                                    let mut id_pw = PWSTR::null();
                                    if unsafe { ext.Id(&mut id_pw) }.is_ok()
                                        && take_pwstr(id_pw) == target_id
                                    {
                                        let done = BrowserExtensionRemoveCompletedHandler::create(
                                            Box::new(|_hr| Ok(())),
                                        );
                                        let _ = unsafe { ext.Remove(&done) };
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    Ok(())
                },
            ));
            let _ = unsafe { profile7.GetBrowserExtensions(&handler) };
        });
    }

    fn sync_browser_extensions(
        &self,
        webview: &WebView,
        on_done: Box<dyn FnOnce(Vec<(String, String, bool)>) + Send>,
    ) {
        let slot_arc: Arc<Mutex<Option<Box<dyn FnOnce(Vec<(String, String, bool)>) + Send>>>> =
            Arc::new(Mutex::new(Some(on_done)));
        let slot_cb = Arc::clone(&slot_arc);
        let slot_outer = Arc::clone(&slot_arc);
        let ok = with_webview_profile7(webview, move |profile7| {
            let handler = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(
                move |hr, list_opt| {
                    if let Some(cb) = slot_cb.lock().ok().and_then(|mut g| g.take()) {
                        let mut out = Vec::new();
                        if hr.is_ok()
                            && let Some(list) = list_opt
                        {
                            let mut count = 0u32;
                            if unsafe { list.Count(&mut count) }.is_ok() {
                                for idx in 0..count {
                                    if let Ok(ext) = unsafe { list.GetValueAtIndex(idx) } {
                                        let mut id_pw = PWSTR::null();
                                        let id = if unsafe { ext.Id(&mut id_pw) }.is_ok() {
                                            take_pwstr(id_pw)
                                        } else {
                                            String::new()
                                        };
                                        let mut name_pw = PWSTR::null();
                                        let name = if unsafe { ext.Name(&mut name_pw) }.is_ok() {
                                            take_pwstr(name_pw)
                                        } else {
                                            String::new()
                                        };
                                        let mut enabled_b = BOOL::from(true);
                                        let _ = unsafe { ext.IsEnabled(&mut enabled_b) };
                                        out.push((id, name, enabled_b.as_bool()));
                                    }
                                }
                            }
                        }
                        cb(out);
                    }
                    Ok(())
                },
            ));
            if unsafe { profile7.GetBrowserExtensions(&handler) }.is_err()
                && let Some(cb) = slot_outer.lock().ok().and_then(|mut g| g.take())
            {
                cb(Vec::new());
            }
        });
        if !ok && let Some(cb) = slot_arc.lock().ok().and_then(|mut g| g.take()) {
            cb(Vec::new());
        }
    }

    fn pick_extension_folder(&self, window: &Window) -> Option<PathBuf> {
        let hwnd = HWND(window.hwnd() as *mut _);
        unsafe {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
            let opts = dialog.GetOptions().ok()?;
            dialog
                .SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
                .ok()?;
            let _ = dialog.SetTitle(w!("Select Unpacked Chrome Extension Folder"));
            dialog.Show(Some(hwnd)).ok()?;
            let item = dialog.GetResult().ok()?;
            let pw = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path_str = pw.to_string().ok();
            CoTaskMemFree(Some(pw.0.cast()));
            path_str.map(PathBuf::from)
        }
    }

    fn pick_extension_archive(&self, window: &Window) -> Option<PathBuf> {
        let hwnd = HWND(window.hwnd() as *mut _);
        unsafe {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
            let opts = dialog.GetOptions().ok()?;
            dialog
                .SetOptions(opts | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM)
                .ok()?;
            let specs = [COMDLG_FILTERSPEC {
                pszName: w!("Chrome Extension Packages (*.crx, *.zip)"),
                pszSpec: w!("*.crx;*.zip"),
            }];
            let _ = dialog.SetFileTypes(&specs);
            let _ = dialog.SetTitle(w!("Select Chrome Extension Package (.crx or .zip)"));
            dialog.Show(Some(hwnd)).ok()?;
            let item = dialog.GetResult().ok()?;
            let pw = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path_str = pw.to_string().ok();
            CoTaskMemFree(Some(pw.0.cast()));
            path_str.map(PathBuf::from)
        }
    }
}

fn with_webview_profile7<F>(webview: &WebView, f: F) -> bool
where
    F: FnOnce(ICoreWebView2Profile7),
{
    let Ok(core) = (unsafe { webview.controller().CoreWebView2() }) else {
        return false;
    };
    let Ok(wv13) = core.cast::<ICoreWebView2_13>() else {
        return false;
    };
    let Ok(profile) = (unsafe { wv13.Profile() }) else {
        return false;
    };
    let Ok(profile7) = profile.cast::<ICoreWebView2Profile7>() else {
        return false;
    };
    f(profile7);
    true
}

const CURSOR_MOTION_BLUR_JS: &str = r#"(function(){
if(window.__lumenCursorBlur)return;
window.__lumenCursorBlur=true;
try{if(window.matchMedia&&window.matchMedia('(prefers-reduced-motion: reduce)').matches)return;}catch(_){}
var pts=[],raf=0,cv=null,ctx=null,dpr=1;
function ensureCanvas(){
  if(cv)return true;
  var root=document.documentElement;
  if(!root)return false;
  cv=document.createElement('canvas');
  cv.setAttribute('aria-hidden','true');
  cv.style.cssText='position:fixed;inset:0;width:100vw;height:100vh;pointer-events:none;z-index:2147483646;';
  root.appendChild(cv);
  ctx=cv.getContext('2d',{alpha:true});
  resize();
  window.addEventListener('resize',resize,{passive:true});
  return !!ctx;
}
function resize(){
  if(!cv||!ctx)return;
  dpr=Math.min(window.devicePixelRatio||1,2);
  var w=Math.max(1,window.innerWidth||1),h=Math.max(1,window.innerHeight||1);
  if(cv.width!==Math.round(w*dpr)||cv.height!==Math.round(h*dpr)){
    cv.width=Math.round(w*dpr);
    cv.height=Math.round(h*dpr);
    ctx.setTransform(dpr,0,0,dpr,0,0);
  }
}
function draw(){
  raf=0;
  if(!ctx)return;
  var now=performance.now();
  while(pts.length&&(now-pts[0].t)>95)pts.shift();
  ctx.clearRect(0,0,window.innerWidth||1,window.innerHeight||1);
  if(pts.length>=2){
    ctx.lineCap='round';
    ctx.lineJoin='round';
    for(var i=1;i<pts.length;i++){
      var a=pts[i-1],b=pts[i];
      var age=(now-b.t)/95;
      var k=Math.max(0,1-age);
      var dx=b.x-a.x,dy=b.y-a.y;
      if(dx*dx+dy*dy<4)continue;
      ctx.beginPath();
      ctx.moveTo(a.x,a.y);
      ctx.lineTo(b.x,b.y);
      ctx.strokeStyle='rgba(175,205,255,'+(k*0.14).toFixed(3)+')';
      ctx.lineWidth=6.5*k+1.2;
      ctx.stroke();
      ctx.strokeStyle='rgba(255,255,255,'+(k*0.22).toFixed(3)+')';
      ctx.lineWidth=2.0*k+0.5;
      ctx.stroke();
    }
  }
  if(pts.length){
    raf=requestAnimationFrame(draw);
  }
}
window.addEventListener('mousemove',function(e){
  if(document.hidden)return;
  if(!ensureCanvas())return;
  var now=performance.now();
  var last=pts[pts.length-1];
  if(last&&Math.abs(last.x-e.clientX)+Math.abs(last.y-e.clientY)<3)return;
  pts.push({x:e.clientX,y:e.clientY,t:now});
  if(pts.length>6)pts.shift();
  if(!raf)raf=requestAnimationFrame(draw);
},{passive:true});
})();"#;

fn map_permission_kind(kind: COREWEBVIEW2_PERMISSION_KIND) -> Option<&'static str> {
    if kind == COREWEBVIEW2_PERMISSION_KIND_CAMERA {
        Some("camera")
    } else if kind == COREWEBVIEW2_PERMISSION_KIND_MICROPHONE {
        Some("microphone")
    } else if kind == COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION {
        Some("location")
    } else {
        None
    }
}

fn unique_download_path(file_name: &str) -> PathBuf {
    let dir = default_download_dir();
    let _ = std::fs::create_dir_all(&dir);
    let candidate = dir.join(file_name);
    if !candidate.exists() {
        return candidate;
    }
    let stem = candidate
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("download")
        .to_string();
    let ext = candidate
        .extension()
        .and_then(|s| s.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    for i in 1..1000 {
        let next = dir.join(format!("{stem} ({i}){ext}"));
        if !next.exists() {
            return next;
        }
    }
    candidate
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
        if !reset_frames && guard.host_scripts.contains_key(&frame_host) {
            return;
        }
        if !reset_frames && script_for_frame.is_empty() && guard.registered_id.is_none() {
            return;
        }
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
