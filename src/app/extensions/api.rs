//! `/api/extensions*` endpoints served to `lumen://localhost/extensions`.

use super::manifest::{inspect_extension_dir, is_crx_id_segment};
use super::registry::{self, Origin, Registry, resolve_extension_folder};
use super::store::{
    download_and_unpack_edge_crx, extract_edge_extension_id, unpack_package_bytes,
    unpack_package_file,
};
use super::{BrowseKind, ExtensionCacheState, ExtensionEvent};
use crate::app::{AppEvent, json_response};
use crate::profiles::ProfileManager;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tao::event_loop::EventLoopProxy;
use wry::http::{Method, Request, Response};

const MAX_BODY_BYTES: usize = 8192;
const MAX_UPLOAD_BODY_BYTES: usize = 32 * 1024 * 1024;
const MAX_PATH_CHARS: usize = 1024;

type ApiResponse = Response<Cow<'static, [u8]>>;

pub(in crate::app) struct ApiContext<'a> {
    pub cache: &'a Arc<Mutex<ExtensionCacheState>>,
    pub profiles: &'a Arc<Mutex<ProfileManager>>,
    pub proxy: &'a EventLoopProxy<AppEvent>,
    pub profile_id: &'a str,
    pub is_private: bool,
}

pub(in crate::app) fn handle(
    req: &Request<Vec<u8>>,
    path: &str,
    method: &Method,
    ctx: &ApiContext,
) -> Option<ApiResponse> {
    if path.starts_with("/api/extensions")
        && let Some(reason) = unavailable(ctx)
    {
        return Some(error_response(501, reason));
    }
    let response = match (method, path) {
        (&Method::GET, "/api/extensions") => list(req, ctx),
        (&Method::POST, "/api/extensions/install") => install_folder_or_file(req, ctx),
        (&Method::POST, "/api/extensions/install-edge") => install_from_store(req, ctx),
        (&Method::POST, "/api/extensions/install-package") => install_uploaded_package(req, ctx),
        (&Method::POST, "/api/extensions/browse-folder") => browse(ctx, BrowseKind::Folder),
        (&Method::POST, "/api/extensions/browse-package") => browse(ctx, BrowseKind::Package),
        (&Method::POST, "/api/extensions/toggle") => toggle(req, ctx),
        (&Method::POST, "/api/extensions/reload") => reload(req, ctx),
        (&Method::POST, "/api/extensions/pin") => toggle_pin(req, ctx),
        (&Method::POST, "/api/extensions/open") => open_action(req, ctx),
        (&Method::POST, "/api/extensions/open-side-panel") => open_side_panel(req, ctx),
        (&Method::POST, "/api/extensions/update-all") => update_all(ctx),
        (&Method::POST, "/api/extensions/remove") => remove(req, ctx),
        _ => return None,
    };
    Some(response.unwrap_or_else(|error| error))
}

fn unavailable(ctx: &ApiContext) -> Option<&'static str> {
    if !cfg!(target_os = "windows") {
        Some("Native Chromium extensions are currently active on Windows")
    } else if ctx.is_private {
        Some("Extensions are turned off in private profiles")
    } else {
        None
    }
}

fn send(proxy: &EventLoopProxy<AppEvent>, event: ExtensionEvent) {
    let _ = proxy.send_event(AppEvent::Extension(event));
}

fn error_response(status: u16, message: &str) -> ApiResponse {
    json_response(
        status,
        serde_json::json!({ "ok": false, "error": message })
            .to_string()
            .into_bytes(),
    )
}

fn parse_body_limit<T: DeserializeOwned>(
    body: &[u8],
    limit: usize,
) -> Result<T, (u16, &'static str)> {
    if body.len() > limit {
        return Err((413, "payload too large"));
    }
    serde_json::from_slice(body).map_err(|_| (400, "invalid json"))
}

fn parse_body<T: DeserializeOwned>(body: &[u8]) -> Result<T, (u16, &'static str)> {
    parse_body_limit(body, MAX_BODY_BYTES)
}

fn read_body<T: DeserializeOwned>(req: &Request<Vec<u8>>) -> Result<T, ApiResponse> {
    parse_body(req.body()).map_err(|(status, message)| error_response(status, message))
}

fn profile_dir(ctx: &ApiContext) -> Result<PathBuf, ApiResponse> {
    super::profile_dir(ctx.profiles, ctx.profile_id)
        .ok_or_else(|| error_response(404, "profile not found"))
}

fn started(op_id: u64) -> ApiResponse {
    let body = serde_json::json!({ "ok": true, "opId": op_id });
    json_response(200, body.to_string().into_bytes())
}

fn ok_json() -> ApiResponse {
    json_response(200, br#"{"ok":true}"#.to_vec())
}

fn begin_op(ctx: &ApiContext, target: &str) -> Result<u64, ApiResponse> {
    let mut cache = ctx
        .cache
        .lock()
        .map_err(|_| error_response(500, "extension state unavailable"))?;
    cache
        .profile(ctx.profile_id)
        .begin_op(target)
        .map_err(started)
}

fn wants_sync(query: Option<&str>) -> bool {
    query.is_some_and(|qs| {
        url::form_urlencoded::parse(qs.as_bytes()).any(|(k, v)| k == "sync" && v == "1")
    })
}

fn list(req: &Request<Vec<u8>>, ctx: &ApiContext) -> Result<ApiResponse, ApiResponse> {
    if wants_sync(req.uri().query()) {
        send(
            ctx.proxy,
            ExtensionEvent::Sync {
                profile_id: ctx.profile_id.to_string(),
            },
        );
    }
    let registry = Registry::load(&profile_dir(ctx)?);
    let mut cache = ctx
        .cache
        .lock()
        .map_err(|_| error_response(500, "extension state unavailable"))?;
    let state = cache.profile(ctx.profile_id);
    let items: Vec<serde_json::Value> = state
        .items
        .iter()
        .map(|ext| {
            let folder = resolve_extension_folder(&registry, &ext.id);
            let meta = folder.as_deref().and_then(inspect_extension_dir);
            let rec = registry.find(&ext.id);

            let launch_url = if is_crx_id_segment(&ext.id) {
                meta.as_ref()
                    .and_then(|m| m.openable_page())
                    .map(str::to_string)
                    .or_else(|| {
                        rec.and_then(|r| r.page.as_deref())
                            .and_then(super::manifest::is_safe_extension_page)
                    })
                    .map(|page| format!("chrome-extension://{}/{page}", ext.id.to_ascii_lowercase()))
            } else {
                None
            };

            let name = meta
                .as_ref()
                .map(|m| m.name.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| ext.name.clone());

            serde_json::json!({
                "id": ext.id.to_ascii_lowercase(),
                "name": name,
                "description": meta.as_ref().map(|m| m.description.as_str()).unwrap_or(""),
                "version": meta.as_ref().map(|m| m.version.as_str()).or_else(|| rec.map(|r| r.version.as_str())).unwrap_or(""),
                "manifestVersion": meta.as_ref().map(|m| m.manifest_version).unwrap_or(3),
                "source": rec.map(|r| r.origin.label()).unwrap_or("Profile"),
                "enabled": ext.enabled,
                "pinned": registry.is_pinned(&ext.id),
                "icon": meta.as_ref().and_then(|m| m.icon_data_url.clone()),
                "launchUrl": launch_url,
                "hasPopup": meta.as_ref().is_some_and(|m| m.popup_page.is_some()),
                "hasSidePanel": meta.as_ref().is_some_and(|m| m.side_panel_page.is_some()),
                "hasOptions": meta.as_ref().is_some_and(|m| m.options_page.is_some()),
                "commands": meta.as_ref().map(|m| &m.commands[..]).unwrap_or(&[]),
                "permissions": meta.as_ref().map(|m| &m.permissions[..]).unwrap_or(&[]),
            })
        })
        .collect();
    let body = serde_json::json!({
        "items": items,
        "listError": state.list_error,
        "ops": state.ops,
    });
    Ok(json_response(200, body.to_string().into_bytes()))
}

fn prepare_in_background(
    ctx: &ApiContext,
    profile_dir: PathBuf,
    origin: Origin,
    op_id: u64,
    fill: impl FnOnce(&Path) -> Result<(), String> + Send + 'static,
) {
    let proxy = ctx.proxy.clone();
    let profile_id = ctx.profile_id.to_string();
    std::thread::spawn(move || {
        let event = match registry::prepare(&profile_dir, origin, op_id, fill) {
            Ok(prepared) => ExtensionEvent::Install {
                op_id,
                profile_id,
                prepared,
            },
            Err(err) => ExtensionEvent::OpDone {
                op_id,
                profile_id,
                result: Err(err),
            },
        };
        send(&proxy, event);
    });
}

/// Starts installing either an unpacked folder OR a `.crx` / `.zip` file at `raw_path`.
pub(in crate::app) fn start_local_path_install(
    cache: &Arc<Mutex<ExtensionCacheState>>,
    profiles: &Arc<Mutex<ProfileManager>>,
    proxy: &EventLoopProxy<AppEvent>,
    profile_id: &str,
    raw_path: &str,
) -> Result<u64, String> {
    let path = raw_path.trim().trim_matches('"');
    if path.is_empty()
        || path.len() > MAX_PATH_CHARS
        || path.chars().any(char::is_control)
        || !Path::new(path).is_absolute()
    {
        return Err("Enter the full path of an unpacked folder or .crx / .zip file".to_string());
    }
    let dir = super::profile_dir(profiles, profile_id)
        .ok_or_else(|| "profile not found".to_string())?;
    let source = PathBuf::from(path);

    if source.is_file() {
        let ext_name = source
            .extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if !matches!(ext_name.as_str(), "crx" | "zip") {
            return Err("Package file must be a .crx or .zip archive".to_string());
        }
        let canonical = source
            .canonicalize()
            .map_err(|_| "Cannot open package file".to_string())?;
        let tag = canonical.to_string_lossy().to_ascii_lowercase();
        let origin = Origin::Package(tag);
        let op_id = cache
            .lock()
            .map_err(|_| "extension state unavailable".to_string())?
            .profile(profile_id)
            .begin_op(&origin.key())
            .map_err(|running| running.to_string())?;
        let proxy_c = proxy.clone();
        let pid_c = profile_id.to_string();
        std::thread::spawn(move || {
            let event = match registry::prepare(&dir, origin, op_id, move |staging| {
                unpack_package_file(&canonical, staging)
            }) {
                Ok(prepared) => ExtensionEvent::Install {
                    op_id,
                    profile_id: pid_c,
                    prepared,
                },
                Err(err) => ExtensionEvent::OpDone {
                    op_id,
                    profile_id: pid_c,
                    result: Err(err),
                },
            };
            send(&proxy_c, event);
        });
        return Ok(op_id);
    }

    if !source.join("manifest.json").is_file() {
        return Err("That folder does not contain manifest.json".to_string());
    }
    let canonical = source
        .canonicalize()
        .map_err(|_| "That folder cannot be opened".to_string())?;
    let origin = Origin::Folder(canonical);
    let op_id = {
        let mut g = cache
            .lock()
            .map_err(|_| "extension state unavailable".to_string())?;
        g.profile(profile_id).begin_op(&origin.key()).unwrap_or_else(|r| r)
    };
    let event = match registry::in_place(dir, source, origin) {
        Ok(prepared) => ExtensionEvent::Install {
            op_id,
            profile_id: profile_id.to_string(),
            prepared,
        },
        Err(err) => ExtensionEvent::OpDone {
            op_id,
            profile_id: profile_id.to_string(),
            result: Err(err),
        },
    };
    send(proxy, event);
    Ok(op_id)
}

fn install_folder_or_file(
    req: &Request<Vec<u8>>,
    ctx: &ApiContext,
) -> Result<ApiResponse, ApiResponse> {
    #[derive(Deserialize)]
    struct InstallReq {
        path: String,
    }
    let parsed: InstallReq = read_body(req)?;
    match start_local_path_install(
        ctx.cache,
        ctx.profiles,
        ctx.proxy,
        ctx.profile_id,
        &parsed.path,
    ) {
        Ok(op_id) => Ok(started(op_id)),
        Err(err) => Err(error_response(400, &err)),
    }
}

fn install_uploaded_package(
    req: &Request<Vec<u8>>,
    ctx: &ApiContext,
) -> Result<ApiResponse, ApiResponse> {
    #[derive(Deserialize)]
    struct UploadReq {
        filename: String,
        data: String,
    }
    let parsed: UploadReq = parse_body_limit(req.body(), MAX_UPLOAD_BODY_BYTES)
        .map_err(|(s, m)| error_response(s, m))?;
    let fname = parsed.filename.trim();
    if fname.is_empty() || fname.len() > 256 || fname.chars().any(char::is_control) {
        return Err(error_response(400, "Invalid package filename"));
    }
    let bytes = crate::crypto::base64_decode(parsed.data.trim())
        .map_err(|_| error_response(400, "Invalid base64 package payload"))?;
    if bytes.is_empty() || bytes.len() as u64 > super::store::MAX_PACKAGE_BYTES {
        return Err(error_response(400, "Invalid package size"));
    }
    let dir = profile_dir(ctx)?;
    let origin = Origin::Package(format!("upload:{}", fname.to_ascii_lowercase()));
    let op_id = begin_op(ctx, &origin.key())?;
    prepare_in_background(ctx, dir, origin, op_id, move |staging| {
        unpack_package_bytes(&bytes, staging).map(|_| ())
    });
    Ok(started(op_id))
}

fn install_from_store(
    req: &Request<Vec<u8>>,
    ctx: &ApiContext,
) -> Result<ApiResponse, ApiResponse> {
    #[derive(Deserialize)]
    struct InstallEdgeReq {
        target: String,
    }
    let parsed: InstallEdgeReq = read_body(req)?;
    start_store_install(ctx, &parsed.target).map(started)
}

pub(super) fn start_store_install(ctx: &ApiContext, target: &str) -> Result<u64, ApiResponse> {
    if let Some(reason) = unavailable(ctx) {
        return Err(error_response(501, reason));
    }
    let Some((ext_id, store)) = extract_edge_extension_id(target) else {
        return Err(error_response(
            400,
            "Enter a valid Edge Add-ons / Chrome Web Store URL or 32-character extension ID",
        ));
    };
    let dir = profile_dir(ctx)?;
    let origin = Origin::Store(ext_id.clone());
    let op_id = begin_op(ctx, &origin.key())?;
    prepare_in_background(ctx, dir, origin, op_id, move |staging| {
        download_and_unpack_edge_crx(&ext_id, store, staging)
    });
    Ok(op_id)
}

fn browse(ctx: &ApiContext, kind: BrowseKind) -> Result<ApiResponse, ApiResponse> {
    send(
        ctx.proxy,
        ExtensionEvent::BrowseInstall {
            profile_id: ctx.profile_id.to_string(),
            kind,
        },
    );
    Ok(ok_json())
}

fn parse_extension_id(raw: &str) -> Result<String, ApiResponse> {
    let trimmed = raw.trim();
    if !is_crx_id_segment(trimmed) {
        return Err(error_response(400, "invalid extension id"));
    }
    Ok(trimmed.to_ascii_lowercase())
}

#[derive(Deserialize)]
struct IdReq {
    id: String,
}

fn toggle(req: &Request<Vec<u8>>, ctx: &ApiContext) -> Result<ApiResponse, ApiResponse> {
    #[derive(Deserialize)]
    struct ToggleReq {
        id: String,
        enabled: bool,
    }
    let parsed: ToggleReq = read_body(req)?;
    let id = parse_extension_id(&parsed.id)?;
    let op_id = begin_op(ctx, &format!("id:{id}"))?;
    send(
        ctx.proxy,
        ExtensionEvent::Toggle {
            op_id,
            profile_id: ctx.profile_id.to_string(),
            id,
            enabled: parsed.enabled,
        },
    );
    Ok(started(op_id))
}

fn reload(req: &Request<Vec<u8>>, ctx: &ApiContext) -> Result<ApiResponse, ApiResponse> {
    let parsed: IdReq = read_body(req)?;
    let id = parse_extension_id(&parsed.id)?;
    let op_id = begin_op(ctx, &format!("reload:{id}"))?;
    send(
        ctx.proxy,
        ExtensionEvent::Reload {
            op_id,
            profile_id: ctx.profile_id.to_string(),
            id,
        },
    );
    Ok(started(op_id))
}

fn toggle_pin(req: &Request<Vec<u8>>, ctx: &ApiContext) -> Result<ApiResponse, ApiResponse> {
    let parsed: IdReq = read_body(req)?;
    let id = parse_extension_id(&parsed.id)?;
    send(
        ctx.proxy,
        ExtensionEvent::TogglePin {
            profile_id: ctx.profile_id.to_string(),
            id,
        },
    );
    Ok(ok_json())
}

fn open_action(req: &Request<Vec<u8>>, ctx: &ApiContext) -> Result<ApiResponse, ApiResponse> {
    let parsed: IdReq = read_body(req)?;
    let id = parse_extension_id(&parsed.id)?;
    send(
        ctx.proxy,
        ExtensionEvent::ActivateExtension {
            profile_id: ctx.profile_id.to_string(),
            id,
        },
    );
    Ok(ok_json())
}

fn open_side_panel(req: &Request<Vec<u8>>, ctx: &ApiContext) -> Result<ApiResponse, ApiResponse> {
    let parsed: IdReq = read_body(req)?;
    let id = parse_extension_id(&parsed.id)?;
    send(
        ctx.proxy,
        ExtensionEvent::OpenSidePanel {
            profile_id: ctx.profile_id.to_string(),
            id,
        },
    );
    Ok(ok_json())
}

fn update_all(ctx: &ApiContext) -> Result<ApiResponse, ApiResponse> {
    let dir = profile_dir(ctx)?;
    let reg = Registry::load(&dir);
    let mut first_op = None;
    for rec in reg.records {
        if let Origin::Store(ext_id) = rec.origin
            && let Ok(op_id) = begin_op(ctx, &format!("store-upd:{ext_id}"))
        {
            if first_op.is_none() {
                first_op = Some(op_id);
            }
            prepare_in_background(
                ctx,
                dir.clone(),
                Origin::Store(ext_id.clone()),
                op_id,
                move |staging| {
                    download_and_unpack_edge_crx(&ext_id, super::store::Store::Chrome, staging)
                },
            );
        }
    }
    match first_op {
        Some(id) => Ok(started(id)),
        None => Err(error_response(400, "No Store extensions to update")),
    }
}

fn remove(req: &Request<Vec<u8>>, ctx: &ApiContext) -> Result<ApiResponse, ApiResponse> {
    let parsed: IdReq = read_body(req)?;
    let id = parse_extension_id(&parsed.id)?;
    let op_id = begin_op(ctx, &format!("id:{id}"))?;
    send(
        ctx.proxy,
        ExtensionEvent::Remove {
            op_id,
            profile_id: ctx.profile_id.to_string(),
            id,
        },
    );
    Ok(started(op_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_requires_the_exact_query_parameter() {
        assert!(wants_sync(Some("sync=1")));
        assert!(wants_sync(Some("a=b&sync=1")));
        assert!(!wants_sync(Some("nosync=1")));
        assert!(!wants_sync(Some("sync=10")));
        assert!(!wants_sync(None));
    }

    #[test]
    fn rejects_oversized_and_malformed_bodies() {
        let big = vec![b' '; MAX_BODY_BYTES + 1];
        assert_eq!(parse_body::<serde_json::Value>(&big).unwrap_err().0, 413);
        assert_eq!(
            parse_body::<serde_json::Value>(b"{oops").unwrap_err().0,
            400
        );
    }

    #[test]
    fn validates_extension_ids_for_toggle_and_remove() {
        assert_eq!(
            parse_extension_id("  CJPALHDLNBPafiamejdnhcphjbkeiagm ").unwrap(),
            "cjpalhdlnbpafiamejdnhcphjbkeiagm"
        );
        assert!(parse_extension_id("../evil").is_err());
        assert!(parse_extension_id("").is_err());
        assert!(parse_extension_id("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz").is_err());
    }
}
