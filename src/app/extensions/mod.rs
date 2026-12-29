//! Browser extension engine for Chromium (MV2 / MV3) extensions.
//!
//! - [`manifest`]: Tolerant JSONC + UTF-8 BOM + `_locales` + icon + capability parser.
//! - [`crx`]: Strict CRX2 / CRX3 / ZIP unpacking with wrapper folder unwrapping.
//! - [`store`]: Edge Add-ons / Chrome Web Store downloader and local `.crx`/`.zip` importer.
//! - [`registry`]: Per-profile extension records, pinned toolbar items, and versioned storage.
//! - [`bridge`]: Bidirectional Chromium API bridge (`chrome.tabs`, `chrome.windows`, `chrome.action`,
//!   `chrome.sidePanel`, `chrome.scripting`, `chrome.commands`, `browser.*`).
//! - [`popup`]: Dynamic anchored extension popup & toolbar item builder.
//! - [`sidepanel`]: Dockable right-hand Extension Side Panel host.
//! - [`events`]: App-loop coordinator for install, toggle, reload, remove, pin, updates, and RPC.
//! - [`api`]: `lumen://localhost/api/extensions*` backend endpoints.

pub(super) mod api;
pub(crate) mod bridge;
mod crx;
pub(super) mod events;
pub(super) mod manifest;
pub(super) mod popup;
pub(super) mod registry;
pub(super) mod sidepanel;
mod store;

use crate::platform::ExtensionInfo;
use crate::profiles::ProfileManager;
use registry::{Prepared, Record};
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_REMEMBERED_OPS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum OpState {
    Pending,
    Ok,
    Error,
}

#[derive(Debug, Clone, Serialize)]
struct OpStatus {
    id: u64,
    state: OpState,
    error: Option<String>,
}

#[derive(Default)]
pub(in crate::app) struct ProfileExtensions {
    pub(in crate::app) items: Vec<ExtensionInfo>,
    pub(in crate::app) list_error: Option<String>,
    ops: VecDeque<OpStatus>,
    in_flight: HashMap<String, u64>,
}

impl ProfileExtensions {
    fn begin_op(&mut self, target: &str) -> Result<u64, u64> {
        static NEXT_OP_ID: AtomicU64 = AtomicU64::new(1);
        if let Some(&running) = self.in_flight.get(target) {
            return Err(running);
        }
        let id = NEXT_OP_ID.fetch_add(1, Ordering::Relaxed);
        if self.ops.len() >= MAX_REMEMBERED_OPS {
            self.ops.pop_front();
        }
        self.ops.push_back(OpStatus {
            id,
            state: OpState::Pending,
            error: None,
        });
        self.in_flight.insert(target.to_string(), id);
        Ok(id)
    }

    fn finish_op(&mut self, id: u64, result: Result<(), String>) {
        self.in_flight.retain(|_, running| *running != id);
        if let Some(op) = self.ops.iter_mut().find(|op| op.id == id) {
            op.state = if result.is_ok() {
                OpState::Ok
            } else {
                OpState::Error
            };
            op.error = result.err();
        }
    }
}

#[derive(Default)]
pub(super) struct ExtensionCacheState {
    profiles: HashMap<String, ProfileExtensions>,
}

impl ExtensionCacheState {
    pub(in crate::app) fn profile(&mut self, profile_id: &str) -> &mut ProfileExtensions {
        self.profiles.entry(profile_id.to_string()).or_default()
    }
}

pub(super) fn profile_dir(profiles: &Mutex<ProfileManager>, profile_id: &str) -> Option<PathBuf> {
    let root = crate::app::app_data_root();
    profiles
        .lock()
        .ok()?
        .get(profile_id)
        .map(|profile| profile.storage_dir(&root))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BrowseKind {
    Folder,
    Package,
}

/// Extension operations routed through the app event loop.
#[derive(Debug)]
pub(crate) enum ExtensionEvent {
    Sync { profile_id: String },
    MenuRequested { profile_id: String },
    MenuReady {
        profile_id: String,
        result: Result<Vec<ExtensionInfo>, String>,
    },
    ActivateExtension { profile_id: String, id: String },
    OpenSidePanel { profile_id: String, id: String },
    CloseSidePanel,
    OpenOptions { profile_id: String, id: String },
    TogglePin { profile_id: String, id: String },
    RunCommand {
        profile_id: String,
        ext_id: String,
        command: String,
    },
    ArmPopup,
    ClosePopup,
    StateDirty,
    BrowseInstall {
        profile_id: String,
        kind: BrowseKind,
    },
    StorePageInstall { profile_id: String, url: String },
    Install {
        op_id: u64,
        profile_id: String,
        prepared: Prepared,
    },
    Installed {
        op_id: u64,
        profile_id: String,
        record: Record,
    },
    Toggle {
        op_id: u64,
        profile_id: String,
        id: String,
        enabled: bool,
    },
    Reload {
        op_id: u64,
        profile_id: String,
        id: String,
    },
    Remove {
        op_id: u64,
        profile_id: String,
        id: String,
    },
    Removed {
        op_id: u64,
        profile_id: String,
        id: String,
    },
    Updated {
        profile_id: String,
        result: Result<Vec<ExtensionInfo>, String>,
    },
    OpDone {
        op_id: u64,
        profile_id: String,
        result: Result<(), String>,
    },
    DocRpc {
        rpc_id: u64,
        ext_id: String,
        method: String,
        params: serde_json::Value,
        target: bridge::DocReplyTarget,
    },
    DocRpcReply {
        rpc_id: u64,
        target: bridge::DocReplyTarget,
        result: Result<serde_json::Value, String>,
    },
    BridgeRpc {
        ext_id: String,
        method: String,
        params: serde_json::Value,
        reply_tx: std::sync::mpsc::SyncSender<Result<serde_json::Value, String>>,
    },
    AuthRedirect {
        win_id: i64,
        url: String,
    },
    AuthFailed {
        win_id: i64,
        error: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operation_results_are_kept_per_operation() {
        let mut state = ProfileExtensions::default();
        let failed = state.begin_op("a").unwrap();
        let succeeded = state.begin_op("b").unwrap();
        state.finish_op(failed, Err("bad folder".to_string()));
        state.finish_op(succeeded, Ok(()));

        assert_eq!(state.ops[0].state, OpState::Error);
        assert_eq!(state.ops[0].error.as_deref(), Some("bad folder"));
        assert_eq!(state.ops[1].state, OpState::Ok);
    }

    #[test]
    fn a_target_cannot_be_started_twice_until_it_finishes() {
        let mut cache = ExtensionCacheState::default();
        let first = cache.profile("work").begin_op("a").unwrap();
        assert_eq!(cache.profile("work").begin_op("a"), Err(first));
        assert!(cache.profile("home").begin_op("a").is_ok());
        cache.profile("work").finish_op(first, Ok(()));
        assert!(cache.profile("work").begin_op("a").is_ok());
    }

    #[test]
    fn only_recent_operations_are_remembered() {
        let mut state = ProfileExtensions::default();
        for i in 0..(MAX_REMEMBERED_OPS + 5) {
            state.begin_op(&i.to_string()).unwrap();
        }
        assert_eq!(state.ops.len(), MAX_REMEMBERED_OPS);
    }
}
