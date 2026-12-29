//! Dockable right-hand Extension Side Panel host (`manifest.side_panel` & `chrome.sidePanel`).

use super::bridge::{DocReplyTarget, document_init_script};
use super::manifest::is_crx_id_segment;
use crate::app::AppEvent;
use crate::platform::PlatformBackend;
use crate::url_util::is_safe_navigation_url;
use tao::dpi::{PhysicalPosition, PhysicalSize};
use tao::window::{Theme, Window};
use wry::{Rect, WebContext, WebView};
#[cfg(target_os = "windows")]
use wry::WebViewBuilderExtWindows;

pub(in crate::app) const SIDE_PANEL_WIDTH_LOGICAL: f64 = 380.0;

pub(in crate::app) struct ActiveSidePanel {
    pub ext_id: String,
    pub ext_name: String,
    pub webview: WebView,
}

#[derive(Default)]
pub(in crate::app) struct ExtensionSidePanel(Option<ActiveSidePanel>);

impl ExtensionSidePanel {
    pub fn open_ext_id(&self) -> Option<&str> {
        self.0.as_ref().map(|p| p.ext_id.as_str())
    }

    pub fn open_ext_name(&self) -> Option<&str> {
        self.0.as_ref().map(|p| p.ext_name.as_str())
    }

    pub fn webview(&self) -> Option<&WebView> {
        self.0.as_ref().map(|p| &p.webview)
    }

    pub fn bounds(&self, window: &Window, is_fullscreen: bool, is_horizontal: bool) -> Rect {
        let size = window.inner_size();
        let scale = window.scale_factor();
        let toolbar_h = if is_fullscreen {
            0
        } else {
            ((crate::app::toolbar_height_logical(is_horizontal) * scale).round() as u32)
                .min(size.height)
        };
        let panel_w = ((SIDE_PANEL_WIDTH_LOGICAL * scale).round() as u32)
            .min(size.width.saturating_sub(240));
        Rect {
            position: PhysicalPosition::new(
                size.width.saturating_sub(panel_w) as i32,
                toolbar_h as i32,
            )
            .into(),
            size: PhysicalSize::new(panel_w, size.height.saturating_sub(toolbar_h)).into(),
        }
    }

    pub fn sync_bounds(
        &self,
        window: &Window,
        is_fullscreen: bool,
        is_horizontal: bool,
        platform: &dyn PlatformBackend,
    ) {
        if let Some(panel) = &self.0 {
            if is_fullscreen {
                let _ = panel.webview.set_visible(false);
                return;
            }
            let rect = self.bounds(window, false, is_horizontal);
            let _ = panel.webview.set_bounds(rect);
            let _ = panel.webview.set_visible(true);
            platform.bring_to_front(&panel.webview);
        }
    }

    pub fn close(&mut self) -> bool {
        self.0.take().is_some()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open(
        &mut self,
        ext_id: &str,
        ext_name: &str,
        page: &str,
        window: &Window,
        web_context: &mut WebContext,
        is_fullscreen: bool,
        is_horizontal: bool,
        active_profile_id: &str,
        profile_webview_name: Option<String>,
        proxy: &tao::event_loop::EventLoopProxy<AppEvent>,
        theme: Theme,
        platform: &dyn PlatformBackend,
    ) -> Result<(), String> {
        if !is_crx_id_segment(ext_id) {
            return Err("Invalid extension ID".to_string());
        }
        let Some(safe_page) = super::manifest::is_safe_extension_page(page) else {
            return Err("Invalid side panel page".to_string());
        };
        let ext_lower = ext_id.to_ascii_lowercase();
        let url = format!("chrome-extension://{ext_lower}/{safe_page}");
        let bounds = self.bounds(window, is_fullscreen, is_horizontal);

        let new_tab = proxy.clone();
        let profile_id = active_profile_id.to_string();

        #[allow(unused_mut)]
        let mut builder = wry::WebViewBuilder::new_with_web_context(web_context)
            .with_bounds(bounds)
            .with_focused(true)
            .with_initialization_script(document_init_script("side_panel"))
            .with_url(&url)
            .with_new_window_req_handler(move |target, _| {
                if is_safe_navigation_url(&target) {
                    let _ = new_tab.send_event(AppEvent::OpenInNewTab {
                        profile_id: profile_id.clone(),
                        url: target,
                    });
                }
                wry::NewWindowResponse::Deny
            })
            .with_devtools(cfg!(debug_assertions));

        #[cfg(target_os = "windows")]
        {
            builder = crate::app::apply_windows_env_options(builder)
                .with_theme(crate::app::to_wry_theme(theme));
            if let Some(name) = profile_webview_name {
                builder = builder.with_profile_name(name);
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (theme, profile_webview_name);

        self.0 = None;
        let webview = builder
            .build_as_child(window)
            .map_err(|e| format!("Failed opening side panel: {e}"))?;
        platform.install_extension_doc_rpc(&webview, proxy.clone(), DocReplyTarget::SidePanel);
        let _ = webview.set_visible(true);
        platform.bring_to_front(&webview);

        self.0 = Some(ActiveSidePanel {
            ext_id: ext_lower,
            ext_name: ext_name.to_string(),
            webview,
        });
        Ok(())
    }
}
