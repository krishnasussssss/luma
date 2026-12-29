//! WebView2 browser-extension backend: list, install, enable/disable, remove,
//! listen for Store & Document RPC messages, and show native folder/package pickers.

use super::super::ExtensionInfo;
use crate::app::AppEvent;
use crate::app::extensions::ExtensionEvent;
use crate::app::extensions::bridge::DocReplyTarget;
use serde::Deserialize;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tao::event_loop::EventLoopProxy;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2_13, ICoreWebView2BrowserExtension,
    ICoreWebView2BrowserExtensionList, ICoreWebView2Profile7,
};
use webview2_com::{
    BrowserExtensionEnableCompletedHandler, BrowserExtensionRemoveCompletedHandler,
    FocusChangedEventHandler, ProfileAddBrowserExtensionCompletedHandler,
    ProfileGetBrowserExtensionsCompletedHandler, WebMessageReceivedEventHandler,
    WindowCloseRequestedEventHandler, take_pwstr,
};
use windows::Win32::Foundation::{HWND, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
    IShellItem, SIGDN_FILESYSPATH,
};
use windows_core::{BOOL, HSTRING, Interface, PWSTR, w};
use wry::{WebView, WebViewExtWindows};

const API_UNAVAILABLE: &str = "WebView2 profile extensions API unavailable";
const STORE_MESSAGE_PREFIX: &str = "lumen-install:";
const DOC_RPC_PREFIX: &str = "lumen-ext-rpc:";

struct ComGuard(bool);

impl ComGuard {
    fn new() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self(hr.is_ok() && hr != RPC_E_CHANGED_MODE)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

/// Forwards install requests posted by the store helper script from verified store pages.
pub(super) fn listen_for_store_installs(
    core: &ICoreWebView2,
    on_install: Box<dyn Fn(String) + Send + Sync>,
) -> Result<(), String> {
    let handler = WebMessageReceivedEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else {
            return Ok(());
        };
        let mut source = PWSTR::null();
        unsafe { args.Source(&mut source) }?;
        let source_url = take_pwstr(source);
        if !is_store_page(&source_url) {
            return Ok(());
        }
        let mut message = PWSTR::null();
        if unsafe { args.TryGetWebMessageAsString(&mut message) }.is_ok()
            && let Some(url) = take_pwstr(message).strip_prefix(STORE_MESSAGE_PREFIX)
            && is_matching_store_install_url(&source_url, url)
        {
            on_install(url.to_string());
        }
        Ok(())
    }));
    let mut token = 0i64;
    unsafe { core.add_WebMessageReceived(&handler, &mut token) }
        .map_err(|e| format!("add_WebMessageReceived: {e}"))
}

/// Receives `lumen-ext-rpc:` messages strictly from `chrome-extension://` / `extension://` pages.
pub(super) fn listen_for_doc_rpc(
    core: &ICoreWebView2,
    proxy: EventLoopProxy<AppEvent>,
    target: DocReplyTarget,
) {
    let handler = WebMessageReceivedEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else {
            return Ok(());
        };
        let mut source = PWSTR::null();
        if unsafe { args.Source(&mut source) }.is_err() {
            return Ok(());
        }
        let source_url = take_pwstr(source);
        let Ok(parsed_src) = url::Url::parse(&source_url) else {
            return Ok(());
        };
        if !matches!(parsed_src.scheme(), "chrome-extension" | "extension") {
            return Ok(());
        }
        let Some(ext_id) = parsed_src.host_str().map(str::to_ascii_lowercase) else {
            return Ok(());
        };

        let mut message = PWSTR::null();
        if unsafe { args.TryGetWebMessageAsString(&mut message) }.is_err() {
            return Ok(());
        }
        let raw = take_pwstr(message);
        let Some(json_str) = raw.strip_prefix(DOC_RPC_PREFIX) else {
            return Ok(());
        };

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct DocRpcMsg {
            rpc_id: u64,
            method: String,
            #[serde(default)]
            params: serde_json::Value,
        }
        if let Ok(msg) = serde_json::from_str::<DocRpcMsg>(json_str) {
            let _ = proxy.send_event(AppEvent::Extension(ExtensionEvent::DocRpc {
                rpc_id: msg.rpc_id,
                ext_id,
                method: msg.method,
                params: msg.params,
                target,
            }));
        }
        Ok(())
    }));
    let mut token = 0i64;
    let _ = unsafe { core.add_WebMessageReceived(&handler, &mut token) };
}

fn is_store_page(source: &str) -> bool {
    url::Url::parse(source).is_ok_and(|url| {
        url.scheme() == "https"
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && matches!(
                url.host_str().map(str::to_ascii_lowercase).as_deref(),
                Some(
                    "microsoftedge.microsoft.com"
                        | "chromewebstore.google.com"
                        | "chrome.google.com"
                )
            )
    })
}

fn store_detail_id(raw: &str) -> Option<(String, String)> {
    let parsed = url::Url::parse(raw.trim()).ok()?;
    if parsed.scheme() != "https"
        || parsed.port().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    if !matches!(
        host.as_str(),
        "microsoftedge.microsoft.com" | "chromewebstore.google.com" | "chrome.google.com"
    ) {
        return None;
    }
    let segments: Vec<&str> = parsed.path_segments()?.collect();
    let detail_idx = segments.iter().position(|s| *s == "detail")?;
    let after = &segments[detail_idx + 1..];
    let id = [after.get(1), after.first()]
        .into_iter()
        .flatten()
        .find(|seg| seg.len() == 32 && seg.bytes().all(|b| matches!(b, b'a'..=b'p' | b'A'..=b'P')))?;
    Some((host, id.to_ascii_lowercase()))
}

fn is_matching_store_install_url(source: &str, target: &str) -> bool {
    match (store_detail_id(source), store_detail_id(target)) {
        (Some(src), Some(dst)) => src == dst,
        _ => false,
    }
}

pub(super) fn pick_folder_dialog(hwnd: HWND) -> Option<String> {
    let _com = ComGuard::new();
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let _ = dialog.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
        let _ = dialog.SetTitle(&HSTRING::from("Select Unpacked Extension Folder"));
        if dialog.Show(Some(hwnd)).is_err() {
            return None;
        }
        let item: IShellItem = dialog.GetResult().ok()?;
        let pwstr: PWSTR = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let out = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0.cast()));
        out
    }
}

pub(super) fn pick_package_dialog(hwnd: HWND) -> Option<String> {
    let _com = ComGuard::new();
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let _ = dialog.SetOptions(FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM);
        let _ = dialog.SetTitle(&HSTRING::from("Install Extension Package (.crx / .zip)"));
        let filters = [
            COMDLG_FILTERSPEC {
                pszName: w!("Extension Packages (*.crx;*.zip)"),
                pszSpec: w!("*.crx;*.zip"),
            },
            COMDLG_FILTERSPEC {
                pszName: w!("All Files (*.*)"),
                pszSpec: w!("*.*"),
            },
        ];
        let _ = dialog.SetFileTypes(&filters);
        if dialog.Show(Some(hwnd)).is_err() {
            return None;
        }
        let item: IShellItem = dialog.GetResult().ok()?;
        let pwstr: PWSTR = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let out = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0.cast()));
        out
    }
}

/// Reports when a popup should be closed: it lost focus or called `window.close()`.
pub(super) fn watch_popup(webview: &WebView, on_dismiss: Box<dyn Fn() + Send + Sync>) {
    let on_dismiss = Arc::new(on_dismiss);
    let mut token = 0i64;
    let dismiss = Arc::clone(&on_dismiss);
    let lost_focus = FocusChangedEventHandler::create(Box::new(move |_, _| {
        dismiss();
        Ok(())
    }));
    let _ = unsafe { webview.controller().add_LostFocus(&lost_focus, &mut token) };
    let close = WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
        on_dismiss();
        Ok(())
    }));
    let _ = unsafe {
        webview
            .webview()
            .add_WindowCloseRequested(&close, &mut token)
    };
}

type Callback<T> = Box<dyn FnOnce(Result<T, String>) + Send>;
type Pending<T> = Arc<Mutex<Option<Callback<T>>>>;

fn pending<T>(on_done: Callback<T>) -> Pending<T> {
    Arc::new(Mutex::new(Some(on_done)))
}

fn finish<T>(cb: &Pending<T>, res: Result<T, String>) {
    let taken = cb.lock().ok().and_then(|mut g| g.take());
    if let Some(f) = taken {
        f(res);
    }
}

pub(super) fn list_extensions(webview: &WebView, on_done: Callback<Vec<ExtensionInfo>>) {
    let Some(profile) = profile7_from_webview(webview) else {
        on_done(Err(API_UNAVAILABLE.to_string()));
        return;
    };
    let cb = pending(on_done);
    let cb_handler = Arc::clone(&cb);
    let handler = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |hr, list| {
        let res = match (hr, list) {
            (Err(e), _) => Err(format!("GetBrowserExtensions failed: {e}")),
            (Ok(()), Some(list)) => read_extension_list(&list)
                .map(|entries| entries.into_iter().map(|(info, _)| info).collect()),
            (Ok(()), None) => Ok(Vec::new()),
        };
        finish(&cb_handler, res);
        Ok(())
    }));
    if let Err(e) = unsafe { profile.GetBrowserExtensions(&handler) } {
        finish(&cb, Err(format!("GetBrowserExtensions failed: {e}")));
    }
}

pub(super) fn install_extension(
    webview: &WebView,
    folder_path: &str,
    on_done: Callback<ExtensionInfo>,
) {
    let folder = folder_path.trim().trim_matches('"');
    let p = Path::new(folder);
    if !p.is_dir() || !p.join("manifest.json").is_file() {
        on_done(Err(
            "Folder must be an unpacked Edge/Chrome extension containing manifest.json".to_string(),
        ));
        return;
    }
    let Some(profile) = profile7_from_webview(webview) else {
        on_done(Err(API_UNAVAILABLE.to_string()));
        return;
    };
    let folder_h = HSTRING::from(folder);
    let cb = pending(on_done);
    let cb_handler = Arc::clone(&cb);
    let handler = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |hr, ext| {
        let res = match (hr, ext) {
            (Err(e), _) => Err(format!("Failed to load extension: {e}")),
            (Ok(()), Some(ext)) => read_extension_info(&ext),
            (Ok(()), None) => Err("No extension handle returned".to_string()),
        };
        finish(&cb_handler, res);
        Ok(())
    }));
    if let Err(e) = unsafe { profile.AddBrowserExtension(&folder_h, &handler) } {
        finish(&cb, Err(format!("Failed to load extension: {e}")));
    }
}

pub(super) fn set_extension_enabled(
    webview: &WebView,
    id: &str,
    enabled: bool,
    on_done: Callback<()>,
) {
    mutate_extension_by_id(webview, id, ExtensionAction::Enable(enabled), on_done);
}

pub(super) fn remove_extension(webview: &WebView, id: &str, on_done: Callback<()>) {
    mutate_extension_by_id(webview, id, ExtensionAction::Remove, on_done);
}

fn profile7_from_webview(webview: &WebView) -> Option<ICoreWebView2Profile7> {
    let wv13 = webview.webview().cast::<ICoreWebView2_13>().ok()?;
    let profile = unsafe { wv13.Profile() }.ok()?;
    profile.cast::<ICoreWebView2Profile7>().ok()
}

fn read_extension_info(ext: &ICoreWebView2BrowserExtension) -> Result<ExtensionInfo, String> {
    let fail = |what: &str, e: windows_core::Error| format!("Reading extension {what} failed: {e}");

    let mut id_pwstr = PWSTR::null();
    unsafe { ext.Id(&mut id_pwstr) }.map_err(|e| fail("id", e))?;
    let id = take_pwstr(id_pwstr);

    let mut name_pwstr = PWSTR::null();
    unsafe { ext.Name(&mut name_pwstr) }.map_err(|e| fail("name", e))?;
    let name = take_pwstr(name_pwstr);

    let mut enabled = BOOL::from(false);
    unsafe { ext.IsEnabled(&mut enabled) }.map_err(|e| fail("state", e))?;

    Ok(ExtensionInfo {
        id,
        name,
        enabled: enabled.as_bool(),
    })
}

fn read_extension_list(
    list: &ICoreWebView2BrowserExtensionList,
) -> Result<Vec<(ExtensionInfo, ICoreWebView2BrowserExtension)>, String> {
    let mut count = 0u32;
    unsafe { list.Count(&mut count) }.map_err(|e| format!("Counting extensions failed: {e}"))?;
    let mut entries = Vec::with_capacity(count as usize);
    for i in 0..count {
        let ext = unsafe { list.GetValueAtIndex(i) }
            .map_err(|e| format!("Reading extension list failed: {e}"))?;
        let info = read_extension_info(&ext)?;
        if !info.id.is_empty() {
            entries.push((info, ext));
        }
    }
    Ok(entries)
}

enum ExtensionAction {
    Enable(bool),
    Remove,
}

fn mutate_extension_by_id(
    webview: &WebView,
    target_id: &str,
    action: ExtensionAction,
    on_done: Callback<()>,
) {
    let Some(profile) = profile7_from_webview(webview) else {
        on_done(Err(API_UNAVAILABLE.to_string()));
        return;
    };
    let target = target_id.trim().to_string();
    let cb = pending(on_done);
    let cb_handler = Arc::clone(&cb);
    let list_handler =
        ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |hr, list| {
            let matched = match (hr, list) {
                (Err(e), _) => Err(format!("GetBrowserExtensions failed: {e}")),
                (Ok(()), Some(list)) => read_extension_list(&list).and_then(|entries| {
                    entries
                        .into_iter()
                        .find(|(info, _)| info.id.eq_ignore_ascii_case(&target))
                        .map(|(_, ext)| ext)
                        .ok_or_else(|| "Extension not found".to_string())
                }),
                (Ok(()), None) => Err("Extension not found".to_string()),
            };
            match matched {
                Ok(ext) => apply_action(&ext, &action, &cb_handler),
                Err(err) => finish(&cb_handler, Err(err)),
            }
            Ok(())
        }));
    if let Err(e) = unsafe { profile.GetBrowserExtensions(&list_handler) } {
        finish(&cb, Err(format!("GetBrowserExtensions failed: {e}")));
    }
}

fn apply_action(ext: &ICoreWebView2BrowserExtension, action: &ExtensionAction, cb: &Pending<()>) {
    let cb_handler = Arc::clone(cb);
    match action {
        ExtensionAction::Enable(enable) => {
            let handler = BrowserExtensionEnableCompletedHandler::create(Box::new(move |res| {
                finish(&cb_handler, res.map_err(|e| format!("Enable failed: {e}")));
                Ok(())
            }));
            if let Err(e) = unsafe { ext.Enable(*enable, &handler) } {
                finish(cb, Err(format!("Enable failed: {e}")));
            }
        }
        ExtensionAction::Remove => {
            let handler = BrowserExtensionRemoveCompletedHandler::create(Box::new(move |res| {
                finish(&cb_handler, res.map_err(|e| format!("Remove failed: {e}")));
                Ok(())
            }));
            if let Err(e) = unsafe { ext.Remove(&handler) } {
                finish(cb, Err(format!("Remove failed: {e}")));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_store_pages_may_request_installs() {
        assert!(is_store_page(
            "https://chromewebstore.google.com/detail/x/y"
        ));
        assert!(is_store_page("https://chrome.google.com/webstore/detail/x/y"));
        assert!(is_store_page("https://microsoftedge.microsoft.com/addons"));
        assert!(!is_store_page("http://chromewebstore.google.com/"));
        assert!(!is_store_page(
            "https://chromewebstore.google.com.evil.example/"
        ));
        assert!(!is_store_page(
            "https://evil.example/?https://chromewebstore.google.com"
        ));
        assert!(!is_store_page(
            "https://chromewebstore.google.com:8443/detail/x/y"
        ));
        assert!(!is_store_page(
            "https://user@chromewebstore.google.com/detail/x/y"
        ));
    }

    #[test]
    fn store_install_message_must_match_sender_page_host_and_extension_id() {
        let id_a = "cjpalhdlnbpafiamejdnhcphjbkeiagm";
        let id_b = "odfafepnkmbhccpbejgmiehpchacaeak";
        let src = format!("https://chromewebstore.google.com/detail/ublock/{id_a}");
        assert!(is_matching_store_install_url(&src, &src));
        assert!(!is_matching_store_install_url(
            &src,
            &format!("https://chromewebstore.google.com/detail/other/{id_b}")
        ));
        assert!(!is_matching_store_install_url(&src, id_a));
        assert!(!is_matching_store_install_url(
            "https://chromewebstore.google.com/",
            &src
        ));
        assert!(!is_matching_store_install_url(
            &src,
            &format!("https://microsoftedge.microsoft.com/addons/detail/x/{id_a}")
        ));
    }
}
