//! Toolbar extension popover, dynamic popup WebView, and rich `ExtensionToolbarItem` builders.

use super::ExtensionCacheState;
use super::bridge::{DocReplyTarget, ExtensionBridgeRuntime, document_init_script};
use super::manifest::{inspect_extension_dir, is_crx_id_segment, is_safe_extension_page};
use super::registry::{Registry, resolve_extension_folder};
use crate::app::{AppEvent, BrowserEnv};
use crate::platform::{ExtensionInfo, PlatformBackend};
use crate::ui_bridge::ExtensionToolbarItem;
use crate::url_util::is_safe_navigation_url;
use std::path::Path;
use tao::window::{Theme, Window};
use wry::{Rect, WebContext, WebView};
#[cfg(target_os = "windows")]
use wry::WebViewBuilderExtWindows;

const DEFAULT_WIDTH: f64 = 380.0;
const DEFAULT_HEIGHT: f64 = 540.0;
const MARGIN: f64 = 10.0;
const MENU_SETTLE: std::time::Duration = std::time::Duration::from_millis(260);

struct ActivePopup {
    ext_id: String,
    webview: WebView,
}

/// Anchored extension popup WebView (`action.default_popup` / `browser_action.default_popup`).
#[derive(Default)]
pub(in crate::app) struct ExtensionPopup(Option<ActivePopup>);

impl ExtensionPopup {
    pub fn open_ext_id(&self) -> Option<&str> {
        self.0.as_ref().map(|p| p.ext_id.as_str())
    }

    pub fn webview(&self) -> Option<&WebView> {
        self.0.as_ref().map(|p| &p.webview)
    }

    pub fn arm(&self, env: &BrowserEnv, platform: &dyn PlatformBackend) {
        let Some(active) = self.0.as_ref() else {
            return;
        };
        let _ = active.webview.focus();
        let proxy = env.proxy.clone();
        platform.watch_popup(
            &active.webview,
            Box::new(move || {
                let _ = proxy.send_event(AppEvent::Extension(super::ExtensionEvent::ClosePopup));
            }),
        );
    }

    pub fn close(&mut self) {
        self.0 = None;
    }

    pub fn resize(&self, window: &Window, horizontal: bool, req_w: f64, req_h: f64) {
        if let Some(active) = &self.0 {
            let size = window.inner_size().to_logical::<f64>(window.scale_factor());
            let top = crate::app::toolbar_height_logical(horizontal);
            let w = req_w.clamp(260.0, 520.0).min((size.width - MARGIN * 2.0).max(260.0));
            let h = req_h
                .clamp(160.0, 620.0)
                .min((size.height - top - MARGIN).max(160.0));
            let rect = Rect {
                position: tao::dpi::LogicalPosition::new((size.width - w - MARGIN).max(0.0), top)
                    .into(),
                size: tao::dpi::LogicalSize::new(w, h).into(),
            };
            let _ = active.webview.set_bounds(rect);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open_popup(
        &mut self,
        ext_id: &str,
        page: &str,
        window: &Window,
        web_context: &mut WebContext,
        env: &BrowserEnv,
        horizontal: bool,
        theme: Theme,
        platform: &dyn PlatformBackend,
    ) -> Result<(), wry::Error> {
        if !is_crx_id_segment(ext_id) {
            return Err(wry::Error::InitScriptError);
        }
        let Some(safe_page) = is_safe_extension_page(page) else {
            return Err(wry::Error::InitScriptError);
        };
        let ext_lower = ext_id.to_ascii_lowercase();
        let url = format!("chrome-extension://{ext_lower}/{safe_page}");
        let new_tab = env.proxy.clone();
        let profile_id = env.active_profile_id.clone();

        let resize_script = r#"
(() => {
  if (location.protocol !== 'chrome-extension:' || window.__lumenPopupResizeHooked) return;
  window.__lumenPopupResizeHooked = true;
  let lastW = 0, lastH = 0, t = 0;
  function report() {
    t = 0;
    const de = document.documentElement;
    const b = document.body;
    const w = Math.max(de ? de.scrollWidth : 0, b ? b.scrollWidth : 0);
    const h = Math.max(de ? de.scrollHeight : 0, b ? b.scrollHeight : 0);
    if (w > 40 && h > 40 && (Math.abs(w - lastW) > 6 || Math.abs(h - lastH) > 6)) {
      lastW = w; lastH = h;
      if (typeof globalThis.__LUMEN_EXT_RPC__ === 'function') {
        globalThis.__LUMEN_EXT_RPC__('popup.resize', { width: w, height: h }).catch(() => {});
      }
    }
  }
  const schedule = () => { if (!t) t = setTimeout(report, 60); };
  window.addEventListener('DOMContentLoaded', schedule);
  window.addEventListener('load', schedule);
  if (typeof ResizeObserver === 'function' && document.documentElement) {
    new ResizeObserver(schedule).observe(document.documentElement);
  }
})();"#;

        let init_js = format!("{}\n{}", document_init_script("popup"), resize_script);

        #[allow(unused_mut)]
        let mut builder = wry::WebViewBuilder::new_with_web_context(web_context)
            .with_bounds(popup_bounds(window, horizontal))
            .with_focused(false)
            .with_initialization_script(init_js)
            .with_url(&url)
            .with_navigation_handler(move |target| is_popup_origin_url(&target, &ext_lower))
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
            if let Some(name) = env.active_profile_webview_name() {
                builder = builder.with_profile_name(name);
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = theme;

        self.close();
        let webview = builder.build_as_child(window)?;
        platform.install_extension_doc_rpc(&webview, env.proxy.clone(), DocReplyTarget::Popup);
        platform.bring_to_front(&webview);
        crate::app::send_after(
            &env.proxy,
            MENU_SETTLE,
            AppEvent::Extension(super::ExtensionEvent::ArmPopup),
        );

        self.0 = Some(ActivePopup {
            ext_id: ext_id.to_ascii_lowercase(),
            webview,
        });
        Ok(())
    }
}

pub(in crate::app) fn build_toolbar_items(
    profile_dir: Option<&Path>,
    cache: &std::sync::Mutex<ExtensionCacheState>,
    profile_id: &str,
    runtime: &ExtensionBridgeRuntime,
    active_side_panel_ext: Option<&str>,
) -> Vec<ExtensionToolbarItem> {
    let items_snapshot: Vec<ExtensionInfo> = cache
        .lock()
        .ok()
        .map(|mut c| c.profile(profile_id).items.clone())
        .unwrap_or_default();
    let registry = profile_dir.map(Registry::load);

    items_snapshot
        .into_iter()
        .filter(|ext| ext.enabled && is_crx_id_segment(&ext.id))
        .map(|ext| {
            let id_lower = ext.id.to_ascii_lowercase();
            let folder = registry
                .as_ref()
                .and_then(|reg| resolve_extension_folder(reg, &id_lower));
            let meta = folder.as_deref().and_then(inspect_extension_dir);
            let live = runtime.actions.get(&id_lower);
            let sp = runtime.side_panels.get(&id_lower);

            let name = meta
                .as_ref()
                .map(|m| m.short_name.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if ext.name.is_empty() {
                        id_lower.clone()
                    } else {
                        ext.name.clone()
                    }
                });
            let title = live
                .and_then(|a| a.title.clone())
                .or_else(|| meta.as_ref().and_then(|m| m.action_title.clone()))
                .unwrap_or_else(|| name.clone());
            let icon = live
                .and_then(|a| a.custom_icon.clone())
                .or_else(|| meta.as_ref().and_then(|m| m.icon_data_url.clone()));
            let has_popup = live
                .and_then(|a| a.popup_path.as_deref())
                .map(|p| !p.is_empty())
                .unwrap_or_else(|| meta.as_ref().is_some_and(|m| m.popup_page.is_some()));
            let has_side_panel = sp
                .map(|s| s.enabled && s.path.is_some())
                .unwrap_or_else(|| meta.as_ref().is_some_and(|m| m.side_panel_page.is_some()));
            let has_options = meta.as_ref().is_some_and(|m| m.options_page.is_some());
            let has_action = meta.as_ref().is_some_and(|m| m.has_action);
            let pinned = registry
                .as_ref()
                .is_some_and(|reg| reg.is_pinned(&id_lower));

            ExtensionToolbarItem {
                id: id_lower.clone(),
                name,
                title,
                icon,
                badge_text: live.map(|a| a.badge_text.clone()).unwrap_or_default(),
                badge_bg_color: live.and_then(|a| a.badge_bg_color.clone()),
                badge_text_color: live.and_then(|a| a.badge_text_color.clone()),
                enabled: live.and_then(|a| a.enabled).unwrap_or(ext.enabled),
                pinned,
                has_popup,
                has_side_panel,
                has_options,
                has_action,
                open_side_panel_on_click: sp.is_some_and(|s| s.open_on_action_click),
                side_panel_active: active_side_panel_ext
                    .is_some_and(|cur| cur.eq_ignore_ascii_case(&id_lower)),
            }
        })
        .collect()
}

pub(in crate::app) fn remember(
    cache: &std::sync::Mutex<ExtensionCacheState>,
    profile_id: &str,
    items: &[ExtensionInfo],
) {
    if let Ok(mut cache) = cache.lock() {
        let state = cache.profile(profile_id);
        state.items = items.to_vec();
        state.list_error = None;
    }
}

fn popup_bounds(window: &Window, horizontal: bool) -> Rect {
    let size = window.inner_size().to_logical::<f64>(window.scale_factor());
    let top = crate::app::toolbar_height_logical(horizontal);
    let width = DEFAULT_WIDTH.min((size.width - MARGIN * 2.0).max(260.0));
    let height = DEFAULT_HEIGHT.min((size.height - top - MARGIN).max(160.0));
    Rect {
        position: tao::dpi::LogicalPosition::new((size.width - width - MARGIN).max(0.0), top)
            .into(),
        size: tao::dpi::LogicalSize::new(width, height).into(),
    }
}

fn is_popup_origin_url(target: &str, ext_id: &str) -> bool {
    url::Url::parse(target).is_ok_and(|u| {
        u.scheme() == "chrome-extension"
            && u.host_str().is_some_and(|h| h.eq_ignore_ascii_case(ext_id))
            && u.port().is_none()
            && u.username().is_empty()
            && u.password().is_none()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_allows_only_its_own_extension_origin() {
        let id = "cjpalhdlnbpafiamejdnhcphjbkeiagm";
        assert!(is_popup_origin_url(
            &format!("chrome-extension://{id}/popup.html?x=1"),
            id
        ));
        assert!(!is_popup_origin_url("https://example.com/", id));
        assert!(!is_popup_origin_url(
            "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/popup.html",
            id
        ));
    }
}
