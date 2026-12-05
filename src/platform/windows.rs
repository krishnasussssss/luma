use super::{BrowserShortcut, PlatformBackend, SystemAccessibility};
use std::sync::Arc;
use tao::platform::windows::WindowExtWindows;
use tao::window::{Theme, Window};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
    COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN, ICoreWebView2_8, ICoreWebView2_15,
};
use webview2_com::{
    AcceleratorKeyPressedEventHandler, FaviconChangedEventHandler, GetFaviconCompletedHandler,
    IsDocumentPlayingAudioChangedEventHandler,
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
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_TOP, SPI_GETCLIENTAREAANIMATION, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetWindowPos, SystemParametersInfoW,
};
use windows_core::{BOOL, Interface, w};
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

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}
