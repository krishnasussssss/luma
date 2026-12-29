//! Per-profile record of installed extensions, toolbar pins, and managed folders.
//!
//! Store and `.crx`/`.zip` package installs live inside versioned folders under
//! `<profile dir>/installed_extensions/<key>/<version>-<time>/`.
//! Folder installs (`Origin::Folder`) are loaded directly from where the user keeps them
//! and are never modified or deleted by Lumen.

use super::manifest::{ExtensionManifestMeta, inspect_extension_dir};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const INSTALL_DIR: &str = "installed_extensions";
const REGISTRY_FILE: &str = "extensions.json";

/// Where an extension came from. Installing from the same place replaces it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Origin {
    Store(String),
    Package(String),
    Folder(PathBuf),
}

impl Origin {
    pub(super) fn key(&self) -> String {
        match self {
            Origin::Store(id) => id.clone(),
            Origin::Package(tag) => {
                let digest = Sha256::digest(tag.as_bytes());
                let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
                format!("pkg-{hex}")
            }
            Origin::Folder(path) => {
                let digest = Sha256::digest(path.to_string_lossy().to_lowercase().as_bytes());
                let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
                format!("folder-{hex}")
            }
        }
    }

    pub(super) fn is_managed(&self) -> bool {
        matches!(self, Origin::Store(_) | Origin::Package(_))
    }

    pub(super) fn label(&self) -> &'static str {
        match self {
            Origin::Store(_) => "Store",
            Origin::Package(_) => "Package",
            Origin::Folder(_) => "Unpacked",
        }
    }
}

/// An extension folder waiting to be loaded.
#[derive(Debug, Clone)]
pub(crate) struct Prepared {
    pub origin: Origin,
    pub version: String,
    pub profile_dir: PathBuf,
    pub folder: PathBuf,
    /// Options or launch page named by the manifest.
    pub page: Option<String>,
}

/// An installed extension record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Record {
    pub id: String,
    pub origin: Origin,
    pub version: String,
    pub folder: PathBuf,
    pub page: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum RegistryDisk {
    V2 {
        records: Vec<Record>,
        #[serde(default)]
        pinned: Vec<String>,
    },
    Legacy(Vec<Record>),
}

pub(in crate::app) struct Registry {
    path: PathBuf,
    pub records: Vec<Record>,
    pub pinned: Vec<String>,
}

impl Registry {
    pub(in crate::app) fn load(profile_dir: &Path) -> Self {
        let path = profile_dir.join(REGISTRY_FILE);
        let (records, pinned) = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<RegistryDisk>(&bytes) {
                Ok(RegistryDisk::V2 { records, pinned }) => (records, pinned),
                Ok(RegistryDisk::Legacy(records)) => (records, Vec::new()),
                Err(_) => {
                    let _ = std::fs::rename(&path, path.with_extension("json.bak"));
                    (Vec::new(), Vec::new())
                }
            },
            Err(_) => (Vec::new(), Vec::new()),
        };
        Self {
            path,
            records,
            pinned,
        }
    }

    pub(super) fn find(&self, id: &str) -> Option<&Record> {
        self.records.iter().find(|r| r.id.eq_ignore_ascii_case(id))
    }

    pub(super) fn is_pinned(&self, id: &str) -> bool {
        self.pinned.iter().any(|p| p.eq_ignore_ascii_case(id))
    }

    pub(super) fn set_pinned(&mut self, id: &str, pin: bool) -> Result<(), String> {
        let lower = id.trim().to_ascii_lowercase();
        self.pinned.retain(|p| !p.eq_ignore_ascii_case(&lower));
        if pin {
            self.pinned.push(lower);
        }
        self.save()
    }

    pub(super) fn upsert(&mut self, record: Record) -> Result<Option<Record>, String> {
        let replaced = self
            .records
            .iter()
            .position(|r| r.origin == record.origin || r.id.eq_ignore_ascii_case(&record.id))
            .map(|i| self.records.remove(i));
        self.records.push(record);
        self.save()?;
        Ok(replaced)
    }

    pub(super) fn remove(&mut self, id: &str) -> Result<Option<Record>, String> {
        let Some(index) = self
            .records
            .iter()
            .position(|r| r.id.eq_ignore_ascii_case(id))
        else {
            return Ok(None);
        };
        let removed = self.records.remove(index);
        self.pinned.retain(|p| !p.eq_ignore_ascii_case(id));
        self.save()?;
        Ok(Some(removed))
    }

    fn save(&self) -> Result<(), String> {
        let fail = |e: std::io::Error| format!("Saving the extension list failed: {e}");
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(fail)?;
        }
        let disk = RegistryDisk::V2 {
            records: self.records.clone(),
            pinned: self.pinned.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&disk).map_err(|e| e.to_string())?;
        let staging = self
            .path
            .with_extension(format!("tmp.{}", std::process::id()));
        std::fs::write(&staging, bytes).map_err(|e| {
            let _ = std::fs::remove_file(&staging);
            fail(e)
        })?;
        std::fs::rename(&staging, &self.path).map_err(|e| {
            let _ = std::fs::remove_file(&staging);
            fail(e)
        })
    }
}

/// Resolves the on-disk folder of `ext_id`, checking the registry and legacy shared directory.
pub(in crate::app) fn resolve_extension_folder(registry: &Registry, ext_id: &str) -> Option<PathBuf> {
    if let Some(record) = registry.find(ext_id)
        && record.folder.is_dir()
    {
        return Some(record.folder.clone());
    }
    let legacy = crate::app::app_data_root()
        .join("extensions")
        .join(ext_id.to_ascii_lowercase());
    legacy.is_dir().then_some(legacy)
}

/// Inspects the manifest + locales + icons of an installed extension.
pub(in crate::app) fn inspect_installed(registry: &Registry, ext_id: &str) -> Option<ExtensionManifestMeta> {
    let folder = resolve_extension_folder(registry, ext_id)?;
    inspect_extension_dir(&folder)
}

/// Fills a staging folder using `fill`, optionally applies the SW bridge if managed,
/// and moves it into its own versioned directory.
pub(super) fn prepare(
    profile_dir: &Path,
    origin: Origin,
    op_id: u64,
    fill: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<Prepared, String> {
    let root = profile_dir.join(INSTALL_DIR).join(origin.key());
    let staging = root.join(format!(".staging-{op_id}"));
    let _ = std::fs::remove_dir_all(&staging);
    let result = std::fs::create_dir_all(&staging)
        .map_err(|e| format!("Extensions dir error: {e}"))
        .and_then(|()| fill(&staging))
        .and_then(|()| finalise(profile_dir, &root, &staging, origin, op_id));
    if result.is_err() {
        discard(profile_dir, &staging);
    }
    result
}

fn finalise(
    profile_dir: &Path,
    root: &Path,
    staging: &Path,
    origin: Origin,
    op_id: u64,
) -> Result<Prepared, String> {
    let meta = inspect_extension_dir(staging)
        .ok_or_else(|| "The package does not contain a valid manifest.json".to_string())?;
    if origin.is_managed() {
        super::bridge::stage_sw_bridge_in_folder(staging, &meta);
    }
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    let folder = root.join(format!("{}-{millis}-{op_id}", meta.version));
    std::fs::rename(staging, &folder).map_err(|e| format!("Extensions dir error: {e}"))?;
    Ok(Prepared {
        origin,
        version: meta.version.clone(),
        profile_dir: profile_dir.to_path_buf(),
        folder,
        page: meta.openable_page().map(str::to_string),
    })
}

/// Refreshes `__lumen_sw_bridge.js` inside every Lumen-managed extension folder
/// so restarted sessions pick up the current ephemeral bridge port and secret token.
pub(in crate::app) fn refresh_managed_sw_bridges(profile_dir: &Path) {
    let registry = Registry::load(profile_dir);
    for rec in &registry.records {
        if rec.origin.is_managed()
            && is_managed_under(profile_dir, &rec.folder)
            && rec.folder.is_dir()
            && let Some(meta) = inspect_extension_dir(&rec.folder)
        {
            super::bridge::stage_sw_bridge_in_folder(&rec.folder, &meta);
        }
    }
}

/// Prepares a folder that is loaded from where the user keeps it (`Origin::Folder`).
pub(in crate::app) fn in_place(
    profile_dir: PathBuf,
    folder: PathBuf,
    origin: Origin,
) -> Result<Prepared, String> {
    let meta = inspect_extension_dir(&folder)
        .ok_or_else(|| "The folder does not contain a valid manifest.json".to_string())?;
    Ok(Prepared {
        origin,
        version: meta.version.clone(),
        profile_dir,
        folder,
        page: meta.openable_page().map(str::to_string),
    })
}

/// Whether Lumen created this folder inside `profile_dir/installed_extensions`.
/// Only such folders are ever deleted or rewritten.
pub(super) fn is_managed_under(profile_dir: &Path, folder: &Path) -> bool {
    let managed_root = profile_dir.join(INSTALL_DIR);
    let Some(ext_parent) = folder.parent() else {
        return false;
    };
    let Some(install_root) = ext_parent.parent() else {
        return false;
    };
    install_root == managed_root
        && ext_parent
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| !n.is_empty() && n != "." && n != "..")
        && folder
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| !n.is_empty() && n != "." && n != "..")
}

/// Deletes a Lumen-managed install folder, and its parent if empty.
pub(super) fn discard(profile_dir: &Path, folder: &Path) {
    if !is_managed_under(profile_dir, folder) {
        return;
    }
    let _ = std::fs::remove_dir_all(folder);
    if let Some(parent) = folder.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}

/// Deletes every version installed alongside `record.folder` if it is Lumen-managed.
pub(super) fn discard_all_versions(profile_dir: &Path, record: &Record) {
    if record.origin.is_managed()
        && is_managed_under(profile_dir, &record.folder)
        && let Some(parent) = record.folder.parent()
    {
        let _ = std::fs::remove_dir_all(parent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lumen_reg2_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn manifest(dir: &Path, version: &str) -> Result<(), String> {
        std::fs::write(
            dir.join("manifest.json"),
            format!(r#"{{"version":"{version}","options_page":"o.html"}}"#),
        )
        .map_err(|e| e.to_string())
    }

    #[test]
    fn each_install_gets_its_own_folder_and_a_failure_leaves_nothing() {
        let profile = temp_dir("prepare");
        let origin = Origin::Store("abc".to_string());
        let first = prepare(&profile, origin.clone(), 1, |d| manifest(d, "1.0")).unwrap();
        assert_eq!(first.version, "1.0");
        assert_eq!(first.page.as_deref(), Some("o.html"));

        let failed = prepare(&profile, origin, 2, |_| Err("download failed".to_string()));
        assert!(failed.is_err());
        assert!(first.folder.join("manifest.json").is_file());
        assert_eq!(
            std::fs::read_dir(first.folder.parent().unwrap())
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn registry_replaces_by_origin_and_preserves_pins_across_legacy_or_v2_load() {
        let profile = temp_dir("registry");
        let record = |id: &str, version: &str| Record {
            id: id.to_string(),
            origin: Origin::Store("abc".to_string()),
            version: version.to_string(),
            folder: profile.join(version),
            page: None,
        };
        let mut registry = Registry::load(&profile);
        assert!(registry.upsert(record("abc", "1")).unwrap().is_none());
        let replaced = registry.upsert(record("abc", "2")).unwrap().unwrap();
        assert_eq!(replaced.version, "1");
        registry.set_pinned("abc", true).unwrap();

        let mut reloaded = Registry::load(&profile);
        assert_eq!(reloaded.find("abc").unwrap().version, "2");
        assert!(reloaded.is_pinned("abc"));
        assert!(reloaded.remove("abc").unwrap().is_some());
        assert!(!reloaded.is_pinned("abc"));
        assert!(Registry::load(&profile).find("abc").is_none());
    }

    #[test]
    fn never_deletes_a_folder_it_did_not_create() {
        let root = temp_dir("own");
        let users = root.join("projects").join("my-extension");
        std::fs::create_dir_all(&users).unwrap();
        manifest(&users, "2").unwrap();
        let prepared = in_place(root.clone(), users.clone(), Origin::Folder(users.clone())).unwrap();
        assert_eq!(prepared.folder, users);

        discard(&root, &prepared.folder);
        let folder_record = Record {
            id: "abc".into(),
            origin: Origin::Folder(users.clone()),
            version: "2".into(),
            folder: users.clone(),
            page: None,
        };
        discard_all_versions(&root, &folder_record);
        assert!(users.join("manifest.json").is_file());

        let installed =
            prepare(&root, Origin::Package("ext.crx".into()), 1, |d| manifest(d, "1")).unwrap();
        let pkg_record = Record {
            id: "abc".into(),
            origin: Origin::Package("ext.crx".into()),
            version: "1".into(),
            folder: installed.folder.clone(),
            page: None,
        };
        discard_all_versions(&root, &pkg_record);
        assert!(!installed.folder.exists());
    }
}
