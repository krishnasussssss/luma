use super::{BrowserShortcut, PlatformBackend, SystemAccessibility};
use std::sync::Arc;
use tao::platform::windows::WindowExtWindows;
use tao::window::{Theme, Window};
use webview2_com::AcceleratorKeyPressedEventHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows_core::{BOOL, w};
use windows::Win32::Graphics::Dwm::{
    DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_CONTROL, VK_F5, VK_L, VK_LEFT, VK_MENU, VK_R, VK_RIGHT, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use wry::{WebView, WebViewExtWindows};

pub struct WindowsBackend;

impl PlatformBackend for WindowsBackend {
    fn configure_window(&self, window: &Window, theme: Theme, reduce_transparency: bool) {
        let hwnd = HWND(window.hwnd() as *mut _);
        unsafe {
            // Extend DWM glass/backdrop sheet across the full client area so transparent
            // toolbar WebView pixels receive Windows 11 Mica/Acrylic blur.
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

            // Try Windows 11 Mica (DWMSBT_MAINWINDOW), fall back to Acrylic, or NONE when
            // reduce-transparency is enabled (solid background rendered by CSS).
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
}
