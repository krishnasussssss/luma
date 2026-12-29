//! App event-loop handling for extension operations.

use super::api::{self, ApiContext};
use super::manifest::inspect_extension_dir;
use super::registry::{self, Origin, Prepared, Record, Registry, resolve_extension_folder};
use super::{ExtensionEvent, ProfileExtensions};
use crate::app::{AppEvent, BrowserEnv};
use crate::platform::{ExtensionInfo, PlatformBackend};
use crate::tabs::TabManager;
use crate::url_util::{INTERNAL_EXTENSIONS_URL, normalize_internal_url};
use tao::event_loop::EventLoopProxy;
use wry::WebView;

type ListCallback = Box<dyn FnOnce(Result<Vec<ExtensionInfo>, String>) + Send>;

const NO_PAGE: &str =
    "No loaded page in this profile to apply the change to. Open one and try again.";

/// Handles stateless / background-list extension operations on the UI thread.
pub(in crate::app) fn handle(
    event: ExtensionEvent,
    tabs: &TabManager,
    env: &BrowserEnv,
    platform: &dyn PlatformBackend,
) {
    let webview_of = |profile_id: &str| profile_webview(profile_id, tabs, env);
    match event {
        ExtensionEvent::Sync { profile_id } => {
            let p = env.proxy.clone();
            let pid = profile_id.clone();
            let done: ListCallback = Box::new(move |result| {
                send(
                    &p,
                    ExtensionEvent::Updated {
                        profile_id: pid,
                        result,
                    },
                );
            });
            match webview_of(&profile_id) {
                Some(wv) => platform.list_extensions(wv, done),
                None => done(Err(NO_PAGE.to_string())),
            }
        }
        ExtensionEvent::MenuRequested { profile_id } => {
            let p = env.proxy.clone();
            let pid = profile_id.clone();
            let done: ListCallback = Box::new(move |result| {
                send(
                    &p,
                    ExtensionEvent::MenuReady {
                        profile_id: pid,
                        result,
                    },
                );
            });
            match webview_of(&profile_id) {
                Some(wv) => platform.list_extensions(wv, done),
                None => done(Err(NO_PAGE.to_string())),
            }
        }
        ExtensionEvent::StorePageInstall { profile_id, url } => {
            let is_private = env.is_private
                || env
                    .profiles
                    .lock()
                    .ok()
                    .and_then(|p| p.get(&profile_id).map(|p| p.is_incognito))
                    .unwrap_or(false);
            let ctx = ApiContext {
                cache: &env.extensions_cache,
                profiles: &env.profiles,
                proxy: &env.proxy,
                profile_id: &profile_id,
                is_private,
            };
            let _ = api::start_store_install(&ctx, &url);
            let _ = env.proxy.send_event(AppEvent::OpenInNewTab {
                profile_id,
                url: INTERNAL_EXTENSIONS_URL.to_string(),
            });
        }
        ExtensionEvent::Install {
            op_id,
            profile_id,
            prepared,
        } => install(op_id, profile_id, prepared, env, webview_of, platform),
        ExtensionEvent::Installed {
            op_id,
            profile_id,
            record,
        } => {
            let webview = webview_of(&profile_id);
            let result = record_install(env, &profile_id, record, webview, platform);
            finish(env, op_id, profile_id, result);
        }
        ExtensionEvent::Toggle {
            op_id,
            profile_id,
            id,
            enabled,
        } => {
            let done = op_done(env, op_id, profile_id.clone());
            match webview_of(&profile_id) {
                Some(wv) => platform.set_extension_enabled(wv, &id, enabled, done),
                None => done(Err(NO_PAGE.to_string())),
            }
        }
        ExtensionEvent::Reload {
            op_id,
            profile_id,
            id,
        } => reload_extension(op_id, profile_id, &id, env, webview_of, platform),
        ExtensionEvent::TogglePin { profile_id, id } => {
            if let Some(dir) = super::profile_dir(&env.profiles, &profile_id) {
                let mut reg = Registry::load(&dir);
                let next = !reg.is_pinned(&id);
                let _ = reg.set_pinned(&id, next);
            }
            send(&env.proxy, ExtensionEvent::StateDirty);
            refresh_extensions_tabs(&profile_id, tabs, env);
        }
        ExtensionEvent::Remove {
            op_id,
            profile_id,
            id,
        } => {
            let Some(wv) = webview_of(&profile_id) else {
                finish(env, op_id, profile_id, Err(NO_PAGE.to_string()));
                return;
            };
            let p = env.proxy.clone();
            let removed_id = id.clone();
            platform.remove_extension(
                wv,
                &id,
                Box::new(move |result| match result {
                    Ok(()) => send(
                        &p,
                        ExtensionEvent::Removed {
                            op_id,
                            profile_id,
                            id: removed_id,
                        },
                    ),
                    Err(err) => send(
                        &p,
                        ExtensionEvent::OpDone {
                            op_id,
                            profile_id,
                            result: Err(err),
                        },
                    ),
                }),
            );
        }
        ExtensionEvent::Removed {
            op_id,
            profile_id,
            id,
        } => {
            let result = forget(env, &profile_id, &id);
            finish(env, op_id, profile_id, result);
        }
        ExtensionEvent::Updated { profile_id, result } => {
            with_state(env, &profile_id, |state| match result {
                Ok(items) => {
                    state.items = items;
                    state.list_error = None;
                }
                Err(err) => state.list_error = Some(err),
            });
            refresh_extensions_tabs(&profile_id, tabs, env);
            send(&env.proxy, ExtensionEvent::StateDirty);
        }
        ExtensionEvent::OpDone {
            op_id,
            profile_id,
            result,
        } => {
            let succeeded = result.is_ok();
            with_state(env, &profile_id, |state| state.finish_op(op_id, result));
            if succeeded {
                send(
                    &env.proxy,
                    ExtensionEvent::Sync {
                        profile_id: profile_id.clone(),
                    },
                );
            }
            refresh_extensions_tabs(&profile_id, tabs, env);
            send(&env.proxy, ExtensionEvent::StateDirty);
        }
        // Handled directly inside the main window event loop (needs window/tabs/sidepanel).
        ExtensionEvent::MenuReady { .. }
        | ExtensionEvent::ActivateExtension { .. }
        | ExtensionEvent::OpenSidePanel { .. }
        | ExtensionEvent::CloseSidePanel
        | ExtensionEvent::OpenOptions { .. }
        | ExtensionEvent::RunCommand { .. }
        | ExtensionEvent::ArmPopup
        | ExtensionEvent::ClosePopup
        | ExtensionEvent::StateDirty
        | ExtensionEvent::BrowseInstall { .. }
        | ExtensionEvent::DocRpc { .. }
        | ExtensionEvent::DocRpcReply { .. }
        | ExtensionEvent::BridgeRpc { .. }
        | ExtensionEvent::AuthRedirect { .. }
        | ExtensionEvent::AuthFailed { .. } => {}
    }
}

fn send(proxy: &EventLoopProxy<AppEvent>, event: ExtensionEvent) {
    let _ = proxy.send_event(AppEvent::Extension(event));
}

fn finish(env: &BrowserEnv, op_id: u64, profile_id: String, result: Result<(), String>) {
    send(
        &env.proxy,
        ExtensionEvent::OpDone {
            op_id,
            profile_id,
            result,
        },
    );
}

fn op_done(
    env: &BrowserEnv,
    op_id: u64,
    profile_id: String,
) -> Box<dyn FnOnce(Result<(), String>) + Send> {
    let p = env.proxy.clone();
    Box::new(move |result| {
        send(
            &p,
            ExtensionEvent::OpDone {
                op_id,
                profile_id,
                result,
            },
        );
    })
}

fn reload_extension<'a>(
    op_id: u64,
    profile_id: String,
    id: &str,
    env: &BrowserEnv,
    webview_of: impl Fn(&str) -> Option<&'a WebView>,
    platform: &dyn PlatformBackend,
) {
    let Some(dir) = super::profile_dir(&env.profiles, &profile_id) else {
        finish(env, op_id, profile_id, Err("Profile unavailable".to_string()));
        return;
    };
    let reg = Registry::load(&dir);
    let Some(folder) = resolve_extension_folder(&reg, id) else {
        finish(
            env,
            op_id,
            profile_id,
            Err("Extension folder not found on disk".to_string()),
        );
        return;
    };
    let origin = reg
        .find(id)
        .map(|r| r.origin.clone())
        .unwrap_or_else(|| Origin::Folder(folder.clone()));
    if origin.is_managed()
        && let Some(meta) = inspect_extension_dir(&folder)
    {
        super::bridge::stage_sw_bridge_in_folder(&folder, &meta);
    }
    let prepared = match registry::in_place(dir, folder, origin) {
        Ok(p) => p,
        Err(e) => {
            finish(env, op_id, profile_id, Err(e));
            return;
        }
    };
    let Some(wv) = webview_of(&profile_id) else {
        finish(env, op_id, profile_id, Err(NO_PAGE.to_string()));
        return;
    };
    let path_str = prepared.folder.to_string_lossy().into_owned();
    let p = env.proxy.clone();
    let id_owned = id.to_ascii_lowercase();
    platform.remove_extension(
        wv,
        &id_owned,
        Box::new(move |_rm_res| {
            send(
                &p,
                ExtensionEvent::Install {
                    op_id,
                    profile_id,
                    prepared,
                },
            );
        }),
    );
    let _ = path_str;
}

fn install<'a>(
    op_id: u64,
    profile_id: String,
    prepared: Prepared,
    env: &BrowserEnv,
    webview_of: impl Fn(&str) -> Option<&'a WebView>,
    platform: &dyn PlatformBackend,
) {
    let Some(wv) = webview_of(&profile_id) else {
        registry::discard(&prepared.profile_dir, &prepared.folder);
        finish(env, op_id, profile_id, Err(NO_PAGE.to_string()));
        return;
    };
    let p = env.proxy.clone();
    let path = prepared.folder.to_string_lossy().into_owned();
    let discard_profile_dir = prepared.profile_dir.clone();
    let discard_folder = prepared.folder.clone();
    platform.install_extension(
        wv,
        &path,
        Box::new(move |result| match result {
            Ok(info) => send(
                &p,
                ExtensionEvent::Installed {
                    op_id,
                    profile_id,
                    record: Record {
                        id: info.id,
                        origin: prepared.origin,
                        version: prepared.version,
                        folder: prepared.folder,
                        page: prepared.page,
                    },
                },
            ),
            Err(err) => {
                registry::discard(&discard_profile_dir, &discard_folder);
                send(
                    &p,
                    ExtensionEvent::OpDone {
                        op_id,
                        profile_id,
                        result: Err(err),
                    },
                );
            }
        }),
    );
}

fn record_install(
    env: &BrowserEnv,
    profile_id: &str,
    record: Record,
    webview: Option<&WebView>,
    platform: &dyn PlatformBackend,
) -> Result<(), String> {
    let dir = super::profile_dir(&env.profiles, profile_id)
        .ok_or_else(|| "The profile no longer exists".to_string())?;
    let new_id = record.id.clone();
    let new_folder = record.folder.clone();
    let Some(old) = Registry::load(&dir).upsert(record)? else {
        return Ok(());
    };
    if !old.id.eq_ignore_ascii_case(&new_id)
        && old.folder != new_folder
        && old.origin.is_managed()
        && let Some(wv) = webview
    {
        let folder = old.folder;
        let profile_dir = dir;
        platform.remove_extension(
            wv,
            &old.id,
            Box::new(move |result| {
                if result.is_ok() {
                    registry::discard(&profile_dir, &folder);
                }
            }),
        );
    }
    Ok(())
}

fn forget(env: &BrowserEnv, profile_id: &str, id: &str) -> Result<(), String> {
    let dir = super::profile_dir(&env.profiles, profile_id)
        .ok_or_else(|| "The profile no longer exists".to_string())?;
    if let Some(record) = Registry::load(&dir).remove(id)? {
        registry::discard_all_versions(&dir, &record);
    }
    Ok(())
}

fn with_state(env: &BrowserEnv, profile_id: &str, update: impl FnOnce(&mut ProfileExtensions)) {
    if let Ok(mut cache) = env.extensions_cache.lock() {
        update(cache.profile(profile_id));
    }
}

fn profile_tabs<'a>(
    profile_id: &str,
    active_tabs: &'a TabManager,
    env: &'a BrowserEnv,
) -> Option<&'a TabManager> {
    if profile_id == env.active_profile_id {
        Some(active_tabs)
    } else {
        env.inactive_profiles.get(profile_id).map(|r| &r.tabs)
    }
}

pub(in crate::app) fn profile_webview<'a>(
    profile_id: &str,
    active_tabs: &'a TabManager,
    env: &'a BrowserEnv,
) -> Option<&'a WebView> {
    let tabs = profile_tabs(profile_id, active_tabs, env)?;
    tabs.active_tab()
        .webview
        .as_ref()
        .or_else(|| tabs.tabs().iter().find_map(|tab| tab.webview.as_ref()))
}

fn refresh_extensions_tabs(profile_id: &str, active_tabs: &TabManager, env: &BrowserEnv) {
    let Some(tabs) = profile_tabs(profile_id, active_tabs, env) else {
        return;
    };
    for tab in tabs.tabs() {
        if normalize_internal_url(&tab.url).eq_ignore_ascii_case(INTERNAL_EXTENSIONS_URL)
            && let Some(wv) = &tab.webview
        {
            let _ = wv.evaluate_script("window.__refreshExtensions && window.__refreshExtensions();");
        }
    }
}
