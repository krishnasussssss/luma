//! Authenticated loopback RPC + WebView2 document bridge for Chromium extensions.
//!
//! Covers both extension document contexts (popup, options, side panel, MV2 background)
//! via `window.chrome.webview` IPC and MV3 Service Workers via a local loopback HTTP
//! server bound strictly to `127.0.0.1` with a per-launch random secret token.

use super::manifest::{ExtensionManifestMeta, inspect_extension_dir, is_crx_id_segment};
use super::registry::{Registry, inspect_installed, resolve_extension_folder};
use crate::app::{AppEvent, BrowserEnv};
use crate::platform::PlatformBackend;
use crate::tabs::{TabId, TabManager};
use crate::url_util::is_safe_navigation_url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event_loop::{ControlFlow, EventLoopProxy};
use tao::window::WindowBuilder;
use wry::WebView;
#[cfg(target_os = "windows")]
use wry::WebViewBuilderExtWindows;

const EXT_COMMON_JS: &str = include_str!("ext_common.js");
const SW_MARKER_START: &str = "/*LUMEN_SW_BRIDGE_START*/";
const SW_MARKER_END: &str = "/*LUMEN_SW_BRIDGE_END*/";
const MAX_RPC_BODY: usize = 256 * 1024;
const ACTIVE_TAB_GRANT_SECS: u64 = 120;
const MAX_SCRIPT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocReplyTarget {
    Popup,
    SidePanel,
    PopupWindow(i64),
    Tab(TabId),
}

pub(in crate::app) enum RpcResponder {
    Channel(std::sync::mpsc::SyncSender<Result<Value, String>>),
    UiProxy {
        rpc_id: u64,
        target: DocReplyTarget,
        proxy: EventLoopProxy<AppEvent>,
    },
}

impl RpcResponder {
    fn send(self, result: Result<Value, String>) {
        match self {
            RpcResponder::Channel(tx) => {
                let _ = tx.send(result);
            }
            RpcResponder::UiProxy {
                rpc_id,
                target,
                proxy,
            } => {
                let _ = proxy.send_event(AppEvent::Extension(super::ExtensionEvent::DocRpcReply {
                    rpc_id,
                    target,
                    result,
                }));
            }
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::app) struct ActionLiveState {
    pub badge_text: String,
    pub badge_bg_color: Option<String>,
    pub badge_text_color: Option<String>,
    pub title: Option<String>,
    pub popup_path: Option<String>,
    pub enabled: Option<bool>,
    pub custom_icon: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(in crate::app) struct SidePanelLiveConfig {
    pub path: Option<String>,
    pub enabled: bool,
    pub open_on_action_click: bool,
}

#[derive(Debug, Clone)]
pub(in crate::app) struct ActiveTabGrant {
    pub tab_id: TabId,
    pub origin: String,
    pub expires_at: Instant,
}

#[derive(Debug, Clone, Serialize)]
struct QueuedExtEvent {
    name: String,
    args: Value,
}

struct BridgeServerInfo {
    port: u16,
    token: String,
    hub: Arc<SwEventHub>,
}

#[derive(Default)]
struct SwEventHub {
    queues: Mutex<HashMap<String, VecDeque<QueuedExtEvent>>>,
    wake: Condvar,
}

impl SwEventHub {
    fn push(&self, ext_id: &str, name: &str, args: Value) {
        if let Ok(mut map) = self.queues.lock() {
            let q = map.entry(ext_id.to_ascii_lowercase()).or_default();
            if q.len() >= 64 {
                q.pop_front();
            }
            q.push_back(QueuedExtEvent {
                name: name.to_string(),
                args,
            });
            self.wake.notify_all();
        }
    }

    fn drain_or_wait(&self, ext_id: &str, wait: Duration) -> Vec<QueuedExtEvent> {
        let key = ext_id.to_ascii_lowercase();
        let Ok(mut guard) = self.queues.lock() else {
            return Vec::new();
        };
        if let Some(q) = guard.get_mut(&key)
            && !q.is_empty()
        {
            return q.drain(..).collect();
        }
        let Ok((mut guard, _)) = self.wake.wait_timeout(guard, wait) else {
            return Vec::new();
        };
        guard
            .get_mut(&key)
            .map(|q| q.drain(..).collect())
            .unwrap_or_default()
    }
}

static BRIDGE_SERVER: OnceLock<BridgeServerInfo> = OnceLock::new();

fn generate_token() -> String {
    let bytes = crate::crypto::random_bytes_32();
    let mut out = String::with_capacity(64);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub(in crate::app) fn ensure_bridge_started(proxy: EventLoopProxy<AppEvent>) -> (u16, String) {
    let info = BRIDGE_SERVER.get_or_init(|| {
        let token = generate_token();
        let hub = Arc::new(SwEventHub::default());
        let listener =
            TcpListener::bind(("127.0.0.1", 0)).expect("bind loopback extension RPC bridge");
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
        let tok_srv = token.clone();
        let hub_srv = Arc::clone(&hub);
        std::thread::spawn(move || serve_loop(listener, proxy, tok_srv, hub_srv));
        BridgeServerInfo { port, token, hub }
    });
    (info.port, info.token.clone())
}

pub(in crate::app) fn push_sw_event(ext_id: &str, name: &str, args: Value) {
    if let Some(info) = BRIDGE_SERVER.get() {
        info.hub.push(ext_id, name, args);
    }
}

fn serve_loop(
    listener: TcpListener,
    proxy: EventLoopProxy<AppEvent>,
    token: String,
    hub: Arc<SwEventHub>,
) {
    for conn in listener.incoming().flatten() {
        let p = proxy.clone();
        let t = token.clone();
        let h = Arc::clone(&hub);
        std::thread::spawn(move || handle_http_conn(conn, &p, &t, &h));
    }
}

fn write_http_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Both);
}

fn handle_http_conn(
    mut stream: TcpStream,
    proxy: &EventLoopProxy<AppEvent>,
    expected_token: &str,
    hub: &SwEventHub,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let mut raw = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let mut header_end = None;
    let mut content_len = 0usize;

    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if raw.len() + n > MAX_RPC_BODY + 8192 {
                    write_http_response(&mut stream, "413 Payload Too Large", "application/json", br#"{"ok":false,"error":"payload too large"}"#);
                    return;
                }
                raw.extend_from_slice(&chunk[..n]);
                if header_end.is_none()
                    && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    header_end = Some(pos + 4);
                    let hdr_str = String::from_utf8_lossy(&raw[..pos]);
                    for line in hdr_str.lines().skip(1) {
                        if let Some((k, v)) = line.split_once(':')
                            && k.trim().eq_ignore_ascii_case("content-length")
                        {
                            content_len = v.trim().parse::<usize>().unwrap_or(0).min(MAX_RPC_BODY);
                        }
                    }
                }
                if let Some(hend) = header_end
                    && raw.len() >= hend + content_len
                {
                    break;
                }
            }
            Err(_) => return,
        }
    }

    let Some(hend) = header_end else { return };
    let hdr_str = String::from_utf8_lossy(&raw[..hend - 4]);
    let mut lines = hdr_str.lines();
    let Some(req_line) = lines.next() else { return };
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");

    let mut hdr_token = "";
    let mut origin = "";
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let kt = k.trim();
            if kt.eq_ignore_ascii_case("x-lumen-ext-token") {
                hdr_token = v.trim();
            } else if kt.eq_ignore_ascii_case("origin") {
                origin = v.trim();
            }
        }
    }

    if !crate::crypto::constant_time_eq(hdr_token.as_bytes(), expected_token.as_bytes()) {
        write_http_response(&mut stream, "403 Forbidden", "application/json", br#"{"ok":false,"error":"forbidden"}"#);
        return;
    }
    if !origin.is_empty()
        && !origin.starts_with("chrome-extension://")
        && !origin.starts_with("extension://")
    {
        write_http_response(&mut stream, "403 Forbidden", "application/json", br#"{"ok":false,"error":"origin denied"}"#);
        return;
    }

    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if method == "GET" && path == "/events" {
        let ext_id = url::form_urlencoded::parse(query.as_bytes())
            .find(|(k, _)| k == "ext")
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default();
        if !is_crx_id_segment(&ext_id) {
            write_http_response(&mut stream, "400 Bad Request", "application/json", b"[]");
            return;
        }
        let events = hub.drain_or_wait(&ext_id, Duration::from_secs(20));
        let json_bytes = serde_json::to_vec(&events).unwrap_or_else(|_| b"[]".to_vec());
        write_http_response(&mut stream, "200 OK", "application/json", &json_bytes);
        return;
    }

    if method == "POST" && path == "/rpc" {
        let body = &raw[hend..raw.len().min(hend + content_len)];
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct RpcPayload {
            ext_id: String,
            method: String,
            #[serde(default)]
            params: Value,
        }
        let Ok(req) = serde_json::from_slice::<RpcPayload>(body) else {
            write_http_response(&mut stream, "400 Bad Request", "application/json", br#"{"ok":false,"error":"invalid json"}"#);
            return;
        };
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let _ = proxy.send_event(AppEvent::Extension(super::ExtensionEvent::BridgeRpc {
            ext_id: req.ext_id,
            method: req.method,
            params: req.params,
            reply_tx: tx,
        }));
        let reply = rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| Err("extension host timed out".to_string()));
        let payload = match reply {
            Ok(data) => json!({ "ok": true, "data": data }),
            Err(err) => json!({ "ok": false, "error": err }),
        };
        let out = serde_json::to_vec(&payload).unwrap_or_else(|_| br#"{"ok":false}"#.to_vec());
        write_http_response(&mut stream, "200 OK", "application/json", &out);
        return;
    }

    write_http_response(&mut stream, "404 Not Found", "application/json", br#"{"ok":false}"#);
}

/// Generates the document-start initialization script for extension HTML contexts
/// (popup, side panel, options page, extension tabs, MV2 background).
pub(in crate::app) fn document_init_script(ctx_kind: &str) -> String {
    let ctx_json = serde_json::to_string(ctx_kind).unwrap_or_else(|_| "\"page\"".to_string());
    format!(
        r#"(() => {{
  if (typeof location === 'undefined' || (location.protocol !== 'chrome-extension:' && location.protocol !== 'extension:')) return;
  const g = globalThis;
  const pending = new Map();
  let nextId = 1;
  g.__lumenExtRpcResolve = (id, ok, payload) => {{
    const entry = pending.get(id);
    if (!entry) return;
    pending.delete(id);
    if (ok) entry.resolve(payload);
    else entry.reject(new Error(typeof payload === 'string' ? payload : 'Extension host error'));
  }};
  g.__LUMEN_BRIDGE_CFG__ = {{ ctxKind: {ctx_json}, extId: location.hostname || '' }};
  g.__LUMEN_EXT_RPC__ = (method, params) => new Promise((resolve, reject) => {{
    if (!window.chrome || !window.chrome.webview || typeof window.chrome.webview.postMessage !== 'function') {{
      reject(new Error('WebView bridge unavailable'));
      return;
    }}
    const rpcId = nextId++;
    const timer = setTimeout(() => {{
      if (pending.delete(rpcId)) reject(new Error('RPC timeout'));
    }}, 10000);
    pending.set(rpcId, {{
      resolve: (v) => {{ clearTimeout(timer); resolve(v); }},
      reject: (e) => {{ clearTimeout(timer); reject(e); }}
    }});
    window.chrome.webview.postMessage('lumen-ext-rpc:' + JSON.stringify({{
      rpcId,
      extId: location.hostname || '',
      method,
      params: params || {{}}
    }}));
  }});
}})();
{EXT_COMMON_JS}"#
    )
}

/// Generates `__lumen_sw_bridge.js` for a Lumen-managed MV3 Service Worker folder.
fn sw_bridge_js(port: u16, token: &str) -> String {
    let tok_json = serde_json::to_string(token).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        r#"(() => {{
  const PORT = {port};
  const TOKEN = {tok_json};
  const extId = (typeof location !== 'undefined' && location.hostname) ? location.hostname : ((globalThis.chrome && globalThis.chrome.runtime && globalThis.chrome.runtime.id) || '');
  const base = 'http://127.0.0.1:' + PORT;
  globalThis.__LUMEN_BRIDGE_CFG__ = {{ ctxKind: 'background', extId }};
  globalThis.__LUMEN_EXT_RPC__ = (method, params) => {{
    return fetch(base + '/rpc', {{
      method: 'POST',
      headers: {{ 'Content-Type': 'application/json', 'X-Lumen-Ext-Token': TOKEN }},
      body: JSON.stringify({{ extId, method, params: params || {{}} }})
    }}).then(r => r.json()).then(res => {{
      if (res && res.ok) return res.data;
      throw new Error((res && res.error) || 'Extension RPC error');
    }});
  }};
  let polling = false;
  function startPoll() {{
    if (polling || !extId) return;
    polling = true;
    (async function loop() {{
      while (polling) {{
        try {{
          const r = await fetch(base + '/events?ext=' + encodeURIComponent(extId), {{
            headers: {{ 'X-Lumen-Ext-Token': TOKEN }}
          }});
          if (!r.ok) {{ await new Promise(ok => setTimeout(ok, 2000)); continue; }}
          const evs = await r.json();
          if (Array.isArray(evs) && typeof globalThis.__lumenExtEmitEvent === 'function') {{
            for (const ev of evs) {{
              if (ev && ev.name) globalThis.__lumenExtEmitEvent(ev.name, ev.args);
            }}
          }}
        }} catch (_) {{
          await new Promise(ok => setTimeout(ok, 3000));
        }}
      }}
    }})();
  }}
  setTimeout(startPoll, 50);
}})();
{EXT_COMMON_JS}"#
    )
}

/// Inserts a non-intrusive loader line at a safe offset inside a managed MV3 Service Worker
/// or MV2 background page / background script.
pub(super) fn stage_sw_bridge_in_folder(folder: &Path, meta: &ExtensionManifestMeta) {
    let Some(info) = BRIDGE_SERVER.get() else {
        return;
    };
    let Ok(canon_root) = folder.canonicalize() else {
        return;
    };

    let target_kind = if let Some(sw_rel) = meta.background_sw.as_deref() {
        Some(("sw", sw_rel))
    } else if let Some(bg_page) = meta.background_page.as_deref() {
        Some(("html", bg_page))
    } else {
        meta.background_scripts
            .first()
            .map(|s| ("mv2_script", s.as_str()))
    };
    let Some((kind, rel)) = target_kind else {
        return;
    };

    let Some(safe_rel) = super::manifest::is_safe_extension_page(rel) else {
        return;
    };
    let clean_rel = safe_rel.split(['?', '#']).next().unwrap_or(&safe_rel);
    let Ok(target_path) = canon_root.join(clean_rel).canonicalize() else {
        return;
    };
    if !target_path.starts_with(&canon_root) || !target_path.is_file() {
        return;
    }

    let bridge_path = canon_root.join("__lumen_sw_bridge.js");
    if std::fs::write(&bridge_path, sw_bridge_js(info.port, &info.token)).is_err() {
        return;
    }

    let Ok(orig_raw) = std::fs::read_to_string(&target_path) else {
        return;
    };
    if orig_raw.contains(SW_MARKER_START) || orig_raw.contains("/__lumen_sw_bridge.js") {
        return;
    }

    let updated = match kind {
        "html" => inject_mv2_background_html(&orig_raw),
        "mv2_script" => {
            let loader = format!(
                "{SW_MARKER_START};try{{if(typeof document!=='undefined'&&!document.getElementById('__lumen_ext_bridge')){{var __ls=document.createElement('script');__ls.id='__lumen_ext_bridge';__ls.src='/__lumen_sw_bridge.js';(document.head||document.documentElement).appendChild(__ls);}}}}catch(_){{}}{SW_MARKER_END}\n"
            );
            let insert_at = safe_js_insert_offset(&orig_raw);
            let mut out = String::with_capacity(orig_raw.len() + loader.len());
            out.push_str(&orig_raw[..insert_at]);
            out.push_str(&loader);
            out.push_str(&orig_raw[insert_at..]);
            out
        }
        _ => {
            let depth = clean_rel.matches('/').count();
            let rel_prefix = if depth == 0 {
                "./".to_string()
            } else {
                "../".repeat(depth)
            };
            let loader = if meta.background_sw_is_module {
                format!(
                    "{SW_MARKER_START}import '{rel_prefix}__lumen_sw_bridge.js';{SW_MARKER_END}\n"
                )
            } else {
                format!(
                    "{SW_MARKER_START};try{{self.importScripts('/__lumen_sw_bridge.js');}}catch(_){{}}{SW_MARKER_END}\n"
                )
            };
            let insert_at = safe_js_insert_offset(&orig_raw);
            let mut out = String::with_capacity(orig_raw.len() + loader.len());
            out.push_str(&orig_raw[..insert_at]);
            out.push_str(&loader);
            out.push_str(&orig_raw[insert_at..]);
            out
        }
    };
    let _ = std::fs::write(&target_path, updated);
}

fn inject_mv2_background_html(orig_raw: &str) -> String {
    let tag = "<!--LUMEN_SW_BRIDGE_START--><script src=\"/__lumen_sw_bridge.js\"></script><!--LUMEN_SW_BRIDGE_END-->\n";
    let lower = orig_raw.to_ascii_lowercase();
    let insert_at = if let Some(idx) = lower.find("<head") {
        lower[idx..].find('>').map(|rel| idx + rel + 1).unwrap_or(0)
    } else if let Some(idx) = lower.find("<body") {
        lower[idx..].find('>').map(|rel| idx + rel + 1).unwrap_or(0)
    } else {
        0
    };
    let mut out = String::with_capacity(orig_raw.len() + tag.len());
    out.push_str(&orig_raw[..insert_at]);
    out.push_str(tag);
    out.push_str(&orig_raw[insert_at..]);
    out
}

/// Finds a byte offset right after BOM, leading comments, and `'use strict';`.
fn safe_js_insert_offset(src: &str) -> usize {
    let bytes = src.as_bytes();
    let mut i = if src.starts_with('\u{feff}') { 3 } else { 0 };
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i..i + 2) == Some(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes.get(i..i + 2) == Some(b"/*") {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if bytes.get(i..i + 12) == Some(b"'use strict'")
            || bytes.get(i..i + 12) == Some(b"\"use strict\"")
        {
            i += 12;
            while i < bytes.len() && matches!(bytes[i], b';' | b' ' | b'\t' | b'\r' | b'\n') {
                i += 1;
            }
            continue;
        }
        break;
    }
    i
}

pub(in crate::app) struct AuthFlowWindow {
    pub win: tao::window::Window,
    pub webview: WebView,
    pub ext_id: String,
    pub responder: Option<RpcResponder>,
    pub cache_scopes: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
pub(in crate::app) struct CachedAuthToken {
    pub token: String,
    pub scopes: Vec<String>,
    pub expires_at: Instant,
}

/// Host state for bridged extension popup windows, OAuth auth windows, action badges,
/// side panel, and activeTab grants.
#[derive(Default)]
pub(in crate::app) struct ExtensionBridgeRuntime {
    pub actions: HashMap<String, ActionLiveState>,
    pub side_panels: HashMap<String, SidePanelLiveConfig>,
    pub active_grants: HashMap<String, ActiveTabGrant>,
    pub popup_windows: HashMap<i64, (tao::window::Window, WebView, String)>,
    pub auth_windows: HashMap<i64, AuthFlowWindow>,
    pub auth_tokens: HashMap<(String, String), CachedAuthToken>,
    next_win_id: AtomicU64,
}

impl ExtensionBridgeRuntime {
    pub fn grant_active_tab(&mut self, ext_id: &str, tab_id: TabId, url: &str) {
        let origin = url::Url::parse(url)
            .ok()
            .and_then(|u| {
                u.host_str()
                    .map(|h| format!("{}://{}", u.scheme(), h.to_ascii_lowercase()))
            })
            .unwrap_or_default();
        self.active_grants.insert(
            ext_id.to_ascii_lowercase(),
            ActiveTabGrant {
                tab_id,
                origin,
                expires_at: Instant::now() + Duration::from_secs(ACTIVE_TAB_GRANT_SECS),
            },
        );
    }

    pub fn has_active_tab_grant(&self, ext_id: &str, tab_id: TabId, url: &str) -> bool {
        let Some(grant) = self.active_grants.get(&ext_id.to_ascii_lowercase()) else {
            return false;
        };
        if grant.tab_id != tab_id || Instant::now() > grant.expires_at {
            return false;
        }
        let origin = url::Url::parse(url)
            .ok()
            .and_then(|u| {
                u.host_str()
                    .map(|h| format!("{}://{}", u.scheme(), h.to_ascii_lowercase()))
            })
            .unwrap_or_default();
        origin == grant.origin
    }

    pub fn next_window_id(&self) -> i64 {
        let id = self.next_win_id.fetch_add(1, Ordering::Relaxed) + 100;
        id as i64
    }
}

fn color_value_to_css(val: &Value) -> Option<String> {
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        if !trimmed.is_empty() && trimmed.len() <= 32 {
            return Some(trimmed.to_string());
        }
    }
    if let Some(arr) = val.as_array()
        && arr.len() >= 3
    {
        let r = arr[0].as_u64()?.min(255);
        let g = arr[1].as_u64()?.min(255);
        let b = arr[2].as_u64()?.min(255);
        let a = arr.get(3).and_then(Value::as_u64).unwrap_or(255).min(255);
        return Some(format!("rgba({r},{g},{b},{:.2})", (a as f64) / 255.0));
    }
    None
}

fn tab_to_chrome_json(
    tab: &crate::tabs::Tab,
    index: usize,
    active: bool,
    incognito: bool,
    width: u32,
    height: u32,
) -> Value {
    let status = if tab.is_loading { "loading" } else { "complete" };
    json!({
        "id": tab.id as i64,
        "index": index,
        "windowId": 1,
        "active": active,
        "highlighted": active,
        "pinned": tab.is_pinned,
        "incognito": incognito,
        "url": tab.url,
        "title": tab.title,
        "favIconUrl": tab.favicon,
        "status": status,
        "audible": tab.is_playing_audio,
        "muted": false,
        "groupId": tab.group_id.map(|g| g as i64).unwrap_or(-1),
        "width": width,
        "height": height,
    })
}

fn resolve_ext_url(ext_id: &str, raw: &str) -> Result<String, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok("chrome://newtab".to_string());
    }
    if t.starts_with("chrome-extension://") || t.starts_with("extension://") {
        let parsed = url::Url::parse(t).map_err(|_| "Invalid extension URL".to_string())?;
        return Ok(parsed.to_string());
    }
    if t == "chrome://newtab" || t == "chrome://newtab/" || t == "lumen://newtab" {
        return Ok(crate::url_util::INTERNAL_NEWTAB_URL.to_string());
    }
    if !t.contains("://") && is_crx_id_segment(ext_id) {
        let clean = t.trim_start_matches('/');
        if super::manifest::is_safe_extension_page(clean).is_some() {
            return Ok(format!(
                "chrome-extension://{}/{}",
                ext_id.to_ascii_lowercase(),
                clean
            ));
        }
    }
    if is_safe_navigation_url(t) {
        return Ok(t.to_string());
    }
    Err("Blocked unsafe extension target URL".to_string())
}

#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn dispatch_rpc(
    ext_id: &str,
    method: &str,
    params: &Value,
    window: &tao::window::Window,
    elwt: &tao::event_loop::EventLoopWindowTarget<AppEvent>,
    web_context: &mut wry::WebContext,
    tabs: &mut TabManager,
    ui_state: &mut crate::app::AppUiState,
    env: &mut BrowserEnv,
    runtime: &mut ExtensionBridgeRuntime,
    extension_popup: &mut super::popup::ExtensionPopup,
    side_panel: &mut super::sidepanel::ExtensionSidePanel,
    theme: tao::window::Theme,
    platform: &dyn PlatformBackend,
    toolbar_wv: &WebView,
    sidebar_wv: &WebView,
    overlay_wv: &WebView,
    responder: RpcResponder,
) {
    let ext_lower = ext_id.to_ascii_lowercase();
    let active_id = tabs.active_id();
    let size = window.inner_size().to_logical::<f64>(window.scale_factor());
    let (w, h) = (size.width.max(320.0) as u32, size.height.max(240.0) as u32);
    let incog = env.is_effective_private();

    match method {
        "popup.resize" => {
            if let (Some(pw), Some(ph)) = (
                params.get("width").and_then(Value::as_f64),
                params.get("height").and_then(Value::as_f64),
            ) {
                extension_popup.resize(window, ui_state.horizontal_tabs, pw, ph);
            }
            responder.send(Ok(Value::Null));
        }
        "tabs.list" => {
            let list: Vec<Value> = tabs
                .tabs()
                .iter()
                .enumerate()
                .map(|(i, t)| tab_to_chrome_json(t, i, t.id == active_id, incog, w, h))
                .collect();
            responder.send(Ok(Value::Array(list)));
        }
        "tabs.get" => {
            let tid = params.get("tabId").and_then(Value::as_u64).unwrap_or(active_id);
            let res = tabs
                .tabs()
                .iter()
                .enumerate()
                .find(|(_, t)| t.id == tid)
                .map(|(i, t)| tab_to_chrome_json(t, i, t.id == active_id, incog, w, h))
                .ok_or_else(|| "Tab not found".to_string());
            responder.send(res);
        }
        "tabs.create" => {
            let raw_url = params.get("url").and_then(Value::as_str).unwrap_or("");
            let active = params.get("active").and_then(Value::as_bool).unwrap_or(true);
            match resolve_ext_url(&ext_lower, raw_url) {
                Ok(target_url) => {
                    let target = if target_url == "chrome://newtab" {
                        crate::url_util::INTERNAL_NEWTAB_URL.to_string()
                    } else {
                        target_url
                    };
                    let new_id = crate::app::open_url_in_new_tab(
                        &target,
                        active,
                        window,
                        web_context,
                        tabs,
                        ui_state,
                        env,
                        toolbar_wv,
                        sidebar_wv,
                        overlay_wv,
                        theme,
                        platform,
                    );
                    let res = tabs
                        .tabs()
                        .iter()
                        .enumerate()
                        .find(|(_, t)| t.id == new_id)
                        .map(|(i, t)| tab_to_chrome_json(t, i, t.id == tabs.active_id(), incog, w, h))
                        .unwrap_or_else(|| json!({ "id": new_id }));
                    responder.send(Ok(res));
                }
                Err(e) => {
                    responder.send(Err(e));
                }
            }
        }
        "tabs.update" => {
            let tid = params.get("tabId").and_then(Value::as_u64).unwrap_or(active_id);
            if let Some(url) = params.get("url").and_then(Value::as_str) {
                match resolve_ext_url(&ext_lower, url) {
                    Ok(target_url) => {
                        if let Some(tab) = tabs.tabs().iter().find(|t| t.id == tid)
                            && let Some(wv) = tab.webview.as_ref()
                        {
                            let _ = wv.load_url(&target_url);
                        }
                    }
                    Err(e) => {
                        responder.send(Err(e));
                        return;
                    }
                }
            }
            if params.get("active").and_then(Value::as_bool) == Some(true)
                && tid != tabs.active_id()
                && let Some((prev_id, next_id)) = tabs.select_tab(tid)
            {
                crate::app::switch_active_webview(
                    window,
                    web_context,
                    tabs,
                    ui_state,
                    env,
                    Some(prev_id),
                    next_id,
                    sidebar_wv,
                    overlay_wv,
                    theme,
                    platform,
                );
            }
            let cur_active = tabs.active_id();
            let res = tabs
                .tabs()
                .iter()
                .enumerate()
                .find(|(_, t)| t.id == tid)
                .map(|(i, t)| tab_to_chrome_json(t, i, t.id == cur_active, incog, w, h))
                .unwrap_or(Value::Null);
            responder.send(Ok(res));
        }
        "tabs.remove" => {
            let ids: Vec<u64> = params
                .get("tabIds")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
                .collect();
            let mut cf = ControlFlow::Wait;
            for tid in ids {
                crate::app::close_tab_and_sync(
                    tid,
                    false,
                    window,
                    web_context,
                    tabs,
                    ui_state,
                    env,
                    toolbar_wv,
                    sidebar_wv,
                    overlay_wv,
                    theme,
                    platform,
                    &mut cf,
                );
            }
            responder.send(Ok(Value::Null));
        }
        "tabs.reload" => {
            let tid = params.get("tabId").and_then(Value::as_u64).unwrap_or(active_id);
            if let Some(tab) = tabs.tabs().iter().find(|t| t.id == tid)
                && let Some(wv) = tab.webview.as_ref()
            {
                let _ = wv.reload();
            }
            responder.send(Ok(Value::Null));
        }
        "tabs.duplicate" => {
            let tid = params.get("tabId").and_then(Value::as_u64).unwrap_or(active_id);
            if let Some(tab) = tabs.tabs().iter().find(|t| t.id == tid) {
                let url = tab.url.clone();
                let new_id = crate::app::open_url_in_new_tab(
                    &url,
                    true,
                    window,
                    web_context,
                    tabs,
                    ui_state,
                    env,
                    toolbar_wv,
                    sidebar_wv,
                    overlay_wv,
                    theme,
                    platform,
                );
                responder.send(Ok(json!({ "id": new_id })));
            } else {
                responder.send(Err("Tab not found".to_string()));
            }
        }
        "tabs.captureVisibleTab" => {
            let Some(wv) = tabs.active_tab().webview.as_ref() else {
                responder.send(Err("No active tab WebView".to_string()));
                return;
            };
            platform.capture_preview_data_url(
                wv,
                Box::new(move |res| {
                    responder.send(res.map(Value::String));
                }),
            );
        }
        "windows.get" | "windows.getCurrent" | "windows.getLastFocused" => {
            let populate = params.get("populate").and_then(Value::as_bool).unwrap_or(false);
            let win_id = params.get("windowId").and_then(Value::as_i64).unwrap_or(1);
            let res = if win_id > 1
                && let Some((w_ref, _, _)) = runtime.popup_windows.get(&win_id)
            {
                let ws = w_ref.inner_size().to_logical::<f64>(w_ref.scale_factor());
                json!({
                    "id": win_id,
                    "focused": true,
                    "type": "popup",
                    "state": "normal",
                    "width": ws.width as u32,
                    "height": ws.height as u32,
                    "incognito": incog,
                    "tabs": []
                })
            } else {
                let mut obj = json!({
                    "id": 1,
                    "focused": true,
                    "top": 0,
                    "left": 0,
                    "width": w,
                    "height": h,
                    "incognito": incog,
                    "type": "normal",
                    "state": if window.is_maximized() { "maximized" } else if window.is_minimized() { "minimized" } else { "normal" }
                });
                if populate {
                    let list: Vec<Value> = tabs
                        .tabs()
                        .iter()
                        .enumerate()
                        .map(|(i, t)| tab_to_chrome_json(t, i, t.id == active_id, incog, w, h))
                        .collect();
                    obj.as_object_mut().unwrap().insert("tabs".into(), Value::Array(list));
                }
                obj
            };
            responder.send(Ok(res));
        }
        "windows.getAll" => {
            let populate = params.get("populate").and_then(Value::as_bool).unwrap_or(false);
            let mut main = json!({
                "id": 1,
                "focused": true,
                "width": w,
                "height": h,
                "incognito": incog,
                "type": "normal",
                "state": "normal"
            });
            if populate {
                let list: Vec<Value> = tabs
                    .tabs()
                    .iter()
                    .enumerate()
                    .map(|(i, t)| tab_to_chrome_json(t, i, t.id == active_id, incog, w, h))
                    .collect();
                main.as_object_mut().unwrap().insert("tabs".into(), Value::Array(list));
            }
            let mut all = vec![main];
            for (&pid, (w_ref, _, _)) in &runtime.popup_windows {
                let ws = w_ref.inner_size().to_logical::<f64>(w_ref.scale_factor());
                all.push(json!({
                    "id": pid,
                    "focused": false,
                    "width": ws.width as u32,
                    "height": ws.height as u32,
                    "incognito": incog,
                    "type": "popup",
                    "state": "normal",
                    "tabs": []
                }));
            }
            responder.send(Ok(Value::Array(all)));
        }
        "windows.create" => {
            let raw_url = params
                .get("url")
                .and_then(|v| v.as_str().or_else(|| v.as_array()?.first()?.as_str()))
                .unwrap_or("");
            let wtype = params.get("type").and_then(Value::as_str).unwrap_or("normal");
            let req_w = params.get("width").and_then(Value::as_f64).unwrap_or(420.0).clamp(260.0, 1400.0);
            let req_h = params.get("height").and_then(Value::as_f64).unwrap_or(620.0).clamp(240.0, 1000.0);

            match resolve_ext_url(&ext_lower, raw_url) {
                Ok(target_url) => {
                    if wtype == "popup" || wtype == "panel" || params.get("width").is_some() {
                        let win_id = runtime.next_window_id();
                        match open_extension_popup_window(
                            win_id,
                            &target_url,
                            req_w,
                            req_h,
                            env,
                            web_context,
                            elwt,
                            theme,
                            platform,
                        ) {
                            Ok((win, wv)) => {
                                runtime
                                    .popup_windows
                                    .insert(win_id, (win, wv, ext_lower.clone()));
                                responder.send(Ok(json!({
                                    "id": win_id,
                                    "focused": true,
                                    "type": "popup",
                                    "state": "normal",
                                    "width": req_w as u32,
                                    "height": req_h as u32,
                                    "incognito": incog,
                                    "tabs": [{ "id": win_id * 1000, "windowId": win_id, "url": target_url, "active": true }]
                                })));
                            }
                            Err(e) => {
                                responder.send(Err(format!("Failed opening popup window: {e}")));
                            }
                        }
                    } else {
                        let new_id = crate::app::open_url_in_new_tab(
                            &target_url,
                            true,
                            window,
                            web_context,
                            tabs,
                            ui_state,
                            env,
                            toolbar_wv,
                            sidebar_wv,
                            overlay_wv,
                            theme,
                            platform,
                        );
                        responder.send(Ok(json!({
                            "id": 1,
                            "focused": true,
                            "type": "normal",
                            "tabs": [{ "id": new_id, "windowId": 1, "url": target_url, "active": true }]
                        })));
                    }
                }
                Err(e) => {
                    responder.send(Err(e));
                }
            }
        }
        "windows.update" => {
            let wid = params.get("windowId").and_then(Value::as_i64).unwrap_or(1);
            let target_win = runtime
                .popup_windows
                .get(&wid)
                .map(|(w, _, _)| w)
                .unwrap_or(window);
            if params.get("focused").and_then(Value::as_bool) == Some(true) {
                target_win.set_focus();
            }
            if let (Some(nw), Some(nh)) = (
                params.get("width").and_then(Value::as_f64),
                params.get("height").and_then(Value::as_f64),
            ) {
                target_win.set_inner_size(LogicalSize::new(nw.clamp(240.0, 2400.0), nh.clamp(200.0, 1600.0)));
            }
            responder.send(Ok(json!({ "id": wid, "focused": true })));
        }
        "windows.remove" => {
            let wid = params.get("windowId").and_then(Value::as_i64).unwrap_or(-1);
            if wid > 1 && runtime.popup_windows.remove(&wid).is_some() {
                push_sw_event(&ext_lower, "windows.onRemoved", json!([wid]));
            }
            responder.send(Ok(Value::Null));
        }
        "action.setBadgeText" => {
            let text = params.get("text").and_then(Value::as_str).unwrap_or("").chars().take(8).collect();
            runtime.actions.entry(ext_lower).or_default().badge_text = text;
            let _ = env.proxy.send_event(AppEvent::Extension(super::ExtensionEvent::StateDirty));
            responder.send(Ok(Value::Null));
        }
        "action.getBadgeText" => {
            let txt = runtime.actions.get(&ext_lower).map(|a| a.badge_text.clone()).unwrap_or_default();
            responder.send(Ok(Value::String(txt)));
        }
        "action.setBadgeBackgroundColor" => {
            let css = params.get("color").and_then(color_value_to_css);
            runtime.actions.entry(ext_lower).or_default().badge_bg_color = css;
            let _ = env.proxy.send_event(AppEvent::Extension(super::ExtensionEvent::StateDirty));
            responder.send(Ok(Value::Null));
        }
        "action.getBadgeBackgroundColor" => {
            let col = runtime.actions.get(&ext_lower).and_then(|a| a.badge_bg_color.clone()).unwrap_or_else(|| "#0A84FF".into());
            responder.send(Ok(Value::String(col)));
        }
        "action.setBadgeTextColor" => {
            let css = params.get("color").and_then(color_value_to_css);
            runtime.actions.entry(ext_lower).or_default().badge_text_color = css;
            let _ = env.proxy.send_event(AppEvent::Extension(super::ExtensionEvent::StateDirty));
            responder.send(Ok(Value::Null));
        }
        "action.setTitle" => {
            let title = params.get("title").and_then(Value::as_str).map(str::to_string);
            runtime.actions.entry(ext_lower).or_default().title = title;
            let _ = env.proxy.send_event(AppEvent::Extension(super::ExtensionEvent::StateDirty));
            responder.send(Ok(Value::Null));
        }
        "action.getTitle" => {
            let title = runtime.actions.get(&ext_lower).and_then(|a| a.title.clone()).unwrap_or_default();
            responder.send(Ok(Value::String(title)));
        }
        "action.setPopup" => {
            let popup = params.get("popup").and_then(Value::as_str).map(str::to_string);
            runtime.actions.entry(ext_lower).or_default().popup_path = popup;
            responder.send(Ok(Value::Null));
        }
        "action.getPopup" => {
            let p = runtime.actions.get(&ext_lower).and_then(|a| a.popup_path.clone()).unwrap_or_default();
            responder.send(Ok(Value::String(p)));
        }
        "action.setIcon" => {
            if let Some(rel) = params.get("path").and_then(Value::as_str)
                && let Some(dir) = super::profile_dir(&env.profiles, &env.active_profile_id)
                && let Some(folder) = resolve_extension_folder(&Registry::load(&dir), &ext_lower)
                && let Some(data_url) = load_ext_image_data_url(&folder, rel)
            {
                runtime.actions.entry(ext_lower).or_default().custom_icon = Some(data_url);
                let _ = env.proxy.send_event(AppEvent::Extension(super::ExtensionEvent::StateDirty));
            }
            responder.send(Ok(Value::Null));
        }
        "action.setEnabled" => {
            let en = params.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            runtime.actions.entry(ext_lower).or_default().enabled = Some(en);
            let _ = env.proxy.send_event(AppEvent::Extension(super::ExtensionEvent::StateDirty));
            responder.send(Ok(Value::Null));
        }
        "action.openPopup" => {
            let _ = env.proxy.send_event(AppEvent::Extension(
                super::ExtensionEvent::ActivateExtension {
                    profile_id: env.active_profile_id.clone(),
                    id: ext_lower,
                },
            ));
            responder.send(Ok(Value::Null));
        }
        "sidePanel.setOptions" => {
            let cfg = runtime.side_panels.entry(ext_lower).or_default();
            if let Some(p) = params.get("path").and_then(Value::as_str) {
                cfg.path = super::manifest::is_safe_extension_page(p);
            }
            if let Some(en) = params.get("enabled").and_then(Value::as_bool) {
                cfg.enabled = en;
            }
            responder.send(Ok(Value::Null));
        }
        "sidePanel.getOptions" => {
            let dir = super::profile_dir(&env.profiles, &env.active_profile_id);
            let meta = dir.as_deref().and_then(|d| inspect_installed(&Registry::load(d), &ext_lower));
            let cfg = runtime.side_panels.get(&ext_lower);
            let path = cfg
                .and_then(|c| c.path.clone())
                .or_else(|| meta.as_ref().and_then(|m| m.side_panel_page.clone()));
            let enabled = cfg.map(|c| c.enabled).unwrap_or(path.is_some());
            responder.send(Ok(json!({ "path": path, "enabled": enabled })));
        }
        "sidePanel.setPanelBehavior" => {
            if let Some(open_on_click) = params.get("openPanelOnActionClick").and_then(Value::as_bool) {
                runtime
                    .side_panels
                    .entry(ext_lower)
                    .or_default()
                    .open_on_action_click = open_on_click;
            }
            responder.send(Ok(Value::Null));
        }
        "sidePanel.getPanelBehavior" => {
            let open_on_click = runtime
                .side_panels
                .get(&ext_lower)
                .is_some_and(|c| c.open_on_action_click);
            responder.send(Ok(json!({ "openPanelOnActionClick": open_on_click })));
        }
        "sidePanel.open" => {
            let dir = super::profile_dir(&env.profiles, &env.active_profile_id);
            let meta = dir.as_deref().and_then(|d| inspect_installed(&Registry::load(d), &ext_lower));
            let path = runtime
                .side_panels
                .get(&ext_lower)
                .and_then(|c| c.path.clone())
                .or_else(|| meta.as_ref().and_then(|m| m.side_panel_page.clone()));
            let Some(page_path) = path else {
                responder.send(Err("Extension has no side panel page".to_string()));
                return;
            };
            let title = meta
                .as_ref()
                .map(|m| m.name.clone())
                .unwrap_or_else(|| ext_lower.clone());
            #[cfg(target_os = "windows")]
            let profile_wv_name = env.active_profile_webview_name();
            #[cfg(not(target_os = "windows"))]
            let profile_wv_name: Option<String> = None;
            let open_res = side_panel.open(
                &ext_lower,
                &title,
                &page_path,
                window,
                web_context,
                ui_state.is_fullscreen,
                ui_state.horizontal_tabs,
                &env.active_profile_id,
                profile_wv_name,
                &env.proxy,
                theme,
                platform,
            );
            if open_res.is_ok() {
                ui_state.side_panel_ext_id = side_panel.open_ext_id().map(str::to_string);
                ui_state.side_panel_title = side_panel.open_ext_name().map(str::to_string);
                crate::app::sync_all_bounds(
                    window,
                    tabs,
                    ui_state,
                    &env.settings,
                    toolbar_wv,
                    sidebar_wv,
                    overlay_wv,
                    platform,
                );
                let _ = env.proxy.send_event(AppEvent::Extension(super::ExtensionEvent::StateDirty));
            }
            responder.send(open_res.map(|()| Value::Null));
        }
        "runtime.openOptionsPage" => {
            let dir = super::profile_dir(&env.profiles, &env.active_profile_id);
            let meta = dir.as_deref().and_then(|d| inspect_installed(&Registry::load(d), &ext_lower));
            let Some(page) = meta.and_then(|m| m.options_page) else {
                responder.send(Err("Extension does not define an options page".to_string()));
                return;
            };
            let url = format!("chrome-extension://{ext_lower}/{page}");
            let _ = crate::app::open_url_in_new_tab(
                &url,
                true,
                window,
                web_context,
                tabs,
                ui_state,
                env,
                toolbar_wv,
                sidebar_wv,
                overlay_wv,
                theme,
                platform,
            );
            responder.send(Ok(Value::Null));
        }
        "runtime.setUninstallURL" => {
            responder.send(Ok(Value::Null));
        }
        "identity.getRedirectURL" => {
            let path = params
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim_start_matches('/');
            responder.send(Ok(Value::String(format!(
                "https://{ext_lower}.chromiumapp.org/{path}"
            ))));
        }
        "identity.getProfileUserInfo" => {
            responder.send(Ok(json!({ "email": "", "id": "" })));
        }
        "identity.getAccounts" => {
            responder.send(Ok(json!([])));
        }
        "identity.removeCachedAuthToken" => {
            if let Some(tok) = params.get("token").and_then(Value::as_str) {
                runtime
                    .auth_tokens
                    .retain(|(eid, _), cached| !(eid == &ext_lower && cached.token == tok));
            }
            responder.send(Ok(Value::Null));
        }
        "identity.clearAllCachedAuthTokens" => {
            runtime.auth_tokens.retain(|(eid, _), _| eid != &ext_lower);
            responder.send(Ok(Value::Null));
        }
        "identity.launchWebAuthFlow" => {
            let Some(raw_url) = params.get("url").and_then(Value::as_str) else {
                responder.send(Err("Missing auth flow url".to_string()));
                return;
            };
            let Ok(parsed_url) = url::Url::parse(raw_url) else {
                responder.send(Err("Invalid auth flow url".to_string()));
                return;
            };
            if !matches!(parsed_url.scheme(), "https" | "http") {
                responder.send(Err("Auth flow url must use https or http".to_string()));
                return;
            }
            let interactive = params
                .get("interactive")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let redirect_prefix = derive_redirect_prefix(&parsed_url, &ext_lower);
            let win_id = runtime.next_window_id();
            match open_auth_flow_window(
                win_id,
                parsed_url.as_str(),
                redirect_prefix,
                interactive,
                &ext_lower,
                None,
                env,
                web_context,
                elwt,
                theme,
                platform,
                responder,
            ) {
                Ok(flow) => {
                    runtime.auth_windows.insert(win_id, flow);
                }
                Err((resp, err)) => resp.send(Err(err)),
            }
        }
        "identity.getAuthToken" => {
            let interactive = params
                .get("interactive")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let dir = super::profile_dir(&env.profiles, &env.active_profile_id);
            let meta = dir
                .as_deref()
                .and_then(|d| inspect_installed(&Registry::load(d), &ext_lower));
            let Some(oauth2) = meta.and_then(|m| m.oauth2) else {
                responder.send(Err(
                    "OAuth2 client_id is not configured in manifest.json; use chrome.identity.launchWebAuthFlow instead."
                        .to_string(),
                ));
                return;
            };
            let mut scopes: Vec<String> = params
                .get("scopes")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .filter(|v: &Vec<String>| !v.is_empty())
                .unwrap_or(oauth2.scopes);
            scopes.sort();
            scopes.dedup();
            let cache_key = (ext_lower.clone(), scopes.join(" "));
            runtime.auth_tokens.retain(|_, v| Instant::now() < v.expires_at);
            if let Some(cached) = runtime.auth_tokens.get(&cache_key) {
                responder.send(Ok(json!({
                    "token": cached.token,
                    "grantedScopes": cached.scopes,
                })));
                return;
            }
            if !interactive {
                responder.send(Err("OAuth2 not granted or revoked.".to_string()));
                return;
            }
            let redirect_uri = format!("https://{ext_lower}.chromiumapp.org/");
            let Ok(mut auth_url) = url::Url::parse("https://accounts.google.com/o/oauth2/v2/auth")
            else {
                responder.send(Err("Failed building OAuth2 URL".to_string()));
                return;
            };
            auth_url
                .query_pairs_mut()
                .append_pair("client_id", &oauth2.client_id)
                .append_pair("response_type", "token")
                .append_pair("redirect_uri", &redirect_uri)
                .append_pair("scope", &scopes.join(" "));
            let win_id = runtime.next_window_id();
            match open_auth_flow_window(
                win_id,
                auth_url.as_str(),
                redirect_uri,
                true,
                &ext_lower,
                Some(scopes),
                env,
                web_context,
                elwt,
                theme,
                platform,
                responder,
            ) {
                Ok(flow) => {
                    runtime.auth_windows.insert(win_id, flow);
                }
                Err((resp, err)) => resp.send(Err(err)),
            }
        }
        "commands.getAll" => {
            let dir = super::profile_dir(&env.profiles, &env.active_profile_id);
            let cmds: Vec<Value> = dir
                .as_deref()
                .and_then(|d| inspect_installed(&Registry::load(d), &ext_lower))
                .map(|m| {
                    m.commands
                        .into_iter()
                        .map(|c| {
                            json!({
                                "name": c.name,
                                "description": c.description,
                                "shortcut": c.suggested_key.unwrap_or_default()
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            responder.send(Ok(Value::Array(cmds)));
        }
        "scripting.executeScript" | "scripting.insertCSS" | "scripting.removeCSS" => {
            let target_tid = params.get("tabId").and_then(Value::as_u64).unwrap_or(active_id);
            let Some(tab) = tabs.tabs().iter().find(|t| t.id == target_tid) else {
                responder.send(Err("Target tab not found".to_string()));
                return;
            };
            let Some(wv) = tab.webview.as_ref() else {
                responder.send(Err("Target tab is sleeping or unloaded".to_string()));
                return;
            };
            let Some(dir) = super::profile_dir(&env.profiles, &env.active_profile_id) else {
                responder.send(Err("Profile unavailable".to_string()));
                return;
            };
            let reg = Registry::load(&dir);
            let Some(folder) = resolve_extension_folder(&reg, &ext_lower) else {
                responder.send(Err("Extension folder unavailable".to_string()));
                return;
            };
            let Some(meta) = inspect_extension_dir(&folder) else {
                responder.send(Err("Manifest unavailable".to_string()));
                return;
            };
            let permitted = meta.grants_host(&tab.url)
                || runtime.has_active_tab_grant(&ext_lower, target_tid, &tab.url);
            if !permitted {
                responder.send(Err(
                    "Cannot access contents of url. Extension requires host permission or activeTab click.".to_string(),
                ));
                return;
            }
            let res = run_scripting_action(method, params, &folder, wv, &ext_lower);
            responder.send(res);
        }
        _ => {
            responder.send(Err(format!("Unsupported extension RPC method: {method}")));
        }
    }
}

fn run_scripting_action(
    method: &str,
    params: &Value,
    folder: &Path,
    target_wv: &WebView,
    ext_id: &str,
) -> Result<Value, String> {
    let mut contents = String::new();
    if let Some(files) = params.get("files").and_then(Value::as_array) {
        let canon_root = folder
            .canonicalize()
            .map_err(|_| "Extension folder unreadable".to_string())?;
        for fval in files {
            let Some(rel) = fval.as_str() else { continue };
            let clean = rel.trim().trim_start_matches('/');
            let full = canon_root
                .join(clean)
                .canonicalize()
                .map_err(|_| format!("Script file not found: {rel}"))?;
            if !full.starts_with(&canon_root) || !full.is_file() {
                return Err(format!("Blocked invalid extension script path: {rel}"));
            }
            let meta = std::fs::metadata(&full).map_err(|e| e.to_string())?;
            if meta.len() as usize + contents.len() > MAX_SCRIPT_BYTES {
                return Err("Extension script exceeded size limit".to_string());
            }
            let txt = std::fs::read_to_string(&full).map_err(|e| e.to_string())?;
            contents.push_str(&txt);
            contents.push('\n');
        }
    }

    match method {
        "scripting.executeScript" => {
            let inline = params.get("code").and_then(Value::as_str).unwrap_or("");
            let code = if !contents.is_empty() {
                contents
            } else {
                inline.to_string()
            };
            if code.is_empty() {
                return Ok(json!([]));
            }
            target_wv
                .evaluate_script(&code)
                .map_err(|e| format!("executeScript failed: {e}"))?;
            Ok(json!([{ "result": null }]))
        }
        "scripting.insertCSS" => {
            let inline = params.get("css").and_then(Value::as_str).unwrap_or("");
            let css = if !contents.is_empty() { contents } else { inline.to_string() };
            let css_json = serde_json::to_string(&css).map_err(|e| e.to_string())?;
            let id_json = serde_json::to_string(&format!("lumen-ext-css-{ext_id}")).unwrap_or_default();
            let js = format!(
                "(() => {{ const s = document.createElement('style'); s.dataset.lumenExt = {id_json}; s.textContent = {css_json}; (document.head || document.documentElement).appendChild(s); }})();"
            );
            target_wv
                .evaluate_script(&js)
                .map_err(|e| format!("insertCSS failed: {e}"))?;
            Ok(Value::Null)
        }
        "scripting.removeCSS" => {
            let id_json = serde_json::to_string(&format!("lumen-ext-css-{ext_id}")).unwrap_or_default();
            let js = format!(
                "(() => {{ document.querySelectorAll('style[data-lumen-ext]').forEach(el => {{ if (el.dataset.lumenExt === {id_json}) el.remove(); }}); }})();"
            );
            target_wv
                .evaluate_script(&js)
                .map_err(|e| format!("removeCSS failed: {e}"))?;
            Ok(Value::Null)
        }
        _ => Ok(Value::Null),
    }
}

fn load_ext_image_data_url(folder: &Path, rel: &str) -> Option<String> {
    let clean = super::manifest::is_safe_extension_page(rel)?;
    let canon = folder.canonicalize().ok()?;
    let full = canon.join(clean.split(['?', '#']).next().unwrap_or(&clean)).canonicalize().ok()?;
    if !full.starts_with(&canon) || !full.is_file() {
        return None;
    }
    let bytes = std::fs::read(&full).ok()?;
    if bytes.is_empty() || bytes.len() > 512 * 1024 {
        return None;
    }
    let ext = full.extension()?.to_str()?.to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        _ => return None,
    };
    Some(format!("data:{mime};base64,{}", crate::crypto::base64_encode(&bytes)))
}

#[allow(clippy::too_many_arguments)]
fn open_extension_popup_window(
    win_id: i64,
    url: &str,
    width: f64,
    height: f64,
    env: &BrowserEnv,
    web_context: &mut wry::WebContext,
    elwt: &tao::event_loop::EventLoopWindowTarget<AppEvent>,
    theme: tao::window::Theme,
    platform: &dyn PlatformBackend,
) -> Result<(tao::window::Window, WebView), String> {
    let win = WindowBuilder::new()
        .with_title("Lumen Extension")
        .with_inner_size(LogicalSize::new(width, height))
        .with_position(LogicalPosition::new(120.0, 90.0))
        .build(elwt)
        .map_err(|e| e.to_string())?;
    platform.configure_window(&win, theme, false);

    let new_tab = env.proxy.clone();
    let profile_id = env.active_profile_id.clone();

    #[allow(unused_mut)]
    let mut builder = wry::WebViewBuilder::new_with_web_context(web_context)
        .with_initialization_script(document_init_script("popup"))
        .with_url(url)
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

    let wv = builder.build(&win).map_err(|e| e.to_string())?;
    platform.install_extension_doc_rpc(
        &wv,
        env.proxy.clone(),
        DocReplyTarget::PopupWindow(win_id),
    );

    Ok((win, wv))
}

fn derive_redirect_prefix(auth_url: &url::Url, ext_id: &str) -> String {
    let default_prefix = format!("https://{ext_id}.chromiumapp.org/");
    for (k, v) in auth_url.query_pairs() {
        if k.eq_ignore_ascii_case("redirect_uri")
            && let Ok(r) = url::Url::parse(&v)
            && matches!(r.scheme(), "https" | "http")
            && let Some(host) = r.host_str()
            && (host.to_ascii_lowercase().ends_with(".chromiumapp.org")
                || host.eq_ignore_ascii_case("localhost")
                || host == "127.0.0.1")
        {
            return format!(
                "{}://{}{}",
                r.scheme(),
                host.to_ascii_lowercase(),
                r.path()
            );
        }
    }
    default_prefix
}

pub(super) fn matches_redirect_url(candidate: &str, redirect_prefix: &str) -> bool {
    let Ok(c) = url::Url::parse(candidate) else {
        return false;
    };
    let Ok(p) = url::Url::parse(redirect_prefix) else {
        return false;
    };
    c.scheme().eq_ignore_ascii_case(p.scheme())
        && c.host_str()
            .zip(p.host_str())
            .is_some_and(|(ch, ph)| ch.eq_ignore_ascii_case(ph))
        && c.path().starts_with(p.path())
}

pub(super) fn extract_oauth_token_from_url(raw: &str) -> Option<(String, u64)> {
    let parsed = url::Url::parse(raw).ok()?;
    let fragment = parsed.fragment()?;
    let mut token = None;
    let mut expires_in = 3600u64;
    for pair in fragment.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        if k == "access_token" && !v.is_empty() {
            token = Some(
                url::form_urlencoded::parse(format!("t={v}").as_bytes())
                    .next()
                    .map(|(_, val)| val.into_owned())
                    .unwrap_or_else(|| v.to_string()),
            );
        } else if k == "expires_in"
            && let Ok(secs) = v.parse::<u64>()
        {
            expires_in = secs.clamp(60, 86_400);
        }
    }
    token.map(|t| (t, expires_in))
}

pub(in crate::app) fn complete_auth_redirect(
    runtime: &mut ExtensionBridgeRuntime,
    win_id: i64,
    redirect_url: String,
) {
    let Some(mut flow) = runtime.auth_windows.remove(&win_id) else {
        return;
    };
    let Some(responder) = flow.responder.take() else {
        return;
    };
    if let Some(scopes) = flow.cache_scopes.take() {
        if let Some((token, expires_in)) = extract_oauth_token_from_url(&redirect_url) {
            let key = (flow.ext_id.clone(), scopes.join(" "));
            runtime.auth_tokens.insert(
                key,
                CachedAuthToken {
                    token: token.clone(),
                    scopes: scopes.clone(),
                    expires_at: Instant::now() + Duration::from_secs(expires_in),
                },
            );
            responder.send(Ok(json!({
                "token": token,
                "grantedScopes": scopes,
            })));
        } else {
            responder.send(Err("Authorization did not return an access token.".to_string()));
        }
    } else {
        responder.send(Ok(Value::String(redirect_url)));
    }
}

pub(in crate::app) fn fail_auth_flow(
    runtime: &mut ExtensionBridgeRuntime,
    win_id: i64,
    error: &str,
) {
    if let Some(mut flow) = runtime.auth_windows.remove(&win_id)
        && let Some(responder) = flow.responder.take()
    {
        responder.send(Err(error.to_string()));
    }
}

#[allow(clippy::too_many_arguments)]
fn open_auth_flow_window(
    win_id: i64,
    url: &str,
    redirect_prefix: String,
    interactive: bool,
    ext_id: &str,
    cache_scopes: Option<Vec<String>>,
    env: &BrowserEnv,
    web_context: &mut wry::WebContext,
    elwt: &tao::event_loop::EventLoopWindowTarget<AppEvent>,
    theme: tao::window::Theme,
    platform: &dyn PlatformBackend,
    responder: RpcResponder,
) -> Result<AuthFlowWindow, (RpcResponder, String)> {
    let win = match WindowBuilder::new()
        .with_title("Sign in — Lumen Extension")
        .with_inner_size(LogicalSize::new(520.0, 660.0))
        .with_position(LogicalPosition::new(160.0, 80.0))
        .with_visible(interactive)
        .build(elwt)
    {
        Ok(w) => w,
        Err(e) => return Err((responder, format!("Failed creating auth window: {e}"))),
    };
    platform.configure_window(&win, theme, false);

    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let proxy_nav = env.proxy.clone();
    let prefix_nav = redirect_prefix.clone();
    let done_nav = Arc::clone(&done);

    let proxy_load = env.proxy.clone();
    let prefix_load = redirect_prefix;
    let done_load = Arc::clone(&done);

    #[allow(unused_mut)]
    let mut builder = wry::WebViewBuilder::new_with_web_context(web_context)
        .with_url(url)
        .with_navigation_handler(move |target| {
            if matches_redirect_url(&target, &prefix_nav) {
                if !done_nav.swap(true, Ordering::SeqCst) {
                    let _ = proxy_nav.send_event(AppEvent::Extension(
                        super::ExtensionEvent::AuthRedirect {
                            win_id,
                            url: target,
                        },
                    ));
                }
                return false;
            }
            true
        })
        .with_on_page_load_handler(move |ev, loaded_url| {
            if matches!(ev, wry::PageLoadEvent::Finished) {
                if matches_redirect_url(&loaded_url, &prefix_load) {
                    if !done_load.swap(true, Ordering::SeqCst) {
                        let _ = proxy_load.send_event(AppEvent::Extension(
                            super::ExtensionEvent::AuthRedirect {
                                win_id,
                                url: loaded_url,
                            },
                        ));
                    }
                } else if !interactive && !done_load.swap(true, Ordering::SeqCst) {
                    let _ = proxy_load.send_event(AppEvent::Extension(
                        super::ExtensionEvent::AuthFailed {
                            win_id,
                            error: "User interaction required.".to_string(),
                        },
                    ));
                }
            }
        });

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

    let wv = match builder.build(&win) {
        Ok(wv) => wv,
        Err(e) => return Err((responder, format!("Failed creating auth webview: {e}"))),
    };

    Ok(AuthFlowWindow {
        win,
        webview: wv,
        ext_id: ext_id.to_string(),
        responder: Some(responder),
        cache_scopes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_safe_insert_offset_after_comments_and_use_strict() {
        let s1 = "\u{feff}// banner\n'use strict';\nconsole.log(1);";
        let off1 = safe_js_insert_offset(s1);
        assert!(s1[off1..].starts_with("console.log"));

        let s2 = "/* multi\nline */\n\"use strict\";\nexport default 1;";
        let off2 = safe_js_insert_offset(s2);
        assert!(s2[off2..].starts_with("export default 1;"));
    }

    #[test]
    fn converts_rgba_array_or_hex_colors() {
        assert_eq!(color_value_to_css(&json!("#FF00AA")).as_deref(), Some("#FF00AA"));
        assert_eq!(
            color_value_to_css(&json!([10, 20, 30, 255])).as_deref(),
            Some("rgba(10,20,30,1.00)")
        );
    }

    #[test]
    fn injects_mv2_background_html_safely_in_head() {
        let html = "<!doctype html><html><head><title>BG</title></head><body></body></html>";
        let patched = inject_mv2_background_html(html);
        assert!(patched.contains("<!--LUMEN_SW_BRIDGE_START-->"));
        assert!(patched.contains("/__lumen_sw_bridge.js"));
        assert!(patched.find("/__lumen_sw_bridge.js").unwrap() < patched.find("<title>").unwrap());
    }

    #[test]
    fn matches_identity_redirects_and_extracts_tokens() {
        let prefix = "https://abcdefabcdefabcdefabcdefabcdefab.chromiumapp.org/";
        assert!(matches_redirect_url(
            "https://abcdefabcdefabcdefabcdefabcdefab.chromiumapp.org/oauth2#access_token=ya29.test_tok&expires_in=1800",
            prefix
        ));
        assert!(!matches_redirect_url("https://evil.example/oauth2", prefix));
        assert_eq!(
            extract_oauth_token_from_url(
                "https://abcdefabcdefabcdefabcdefabcdefab.chromiumapp.org/#access_token=ya29.abc&expires_in=1200"
            ),
            Some(("ya29.abc".to_string(), 1200))
        );
    }
}
