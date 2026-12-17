use serde::{Deserialize, Serialize};
use std::collections::hash_map::RandomState;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BrowserProfile {
    pub id: String,
    pub name: String,
    pub subtitle: String,
    pub color_a: String,
    pub color_b: String,
    #[serde(default)]
    pub is_incognito: bool,
    #[serde(default)]
    pub is_default: bool,
}

impl BrowserProfile {
    pub fn webview_profile_name(&self) -> Option<String> {
        if self.is_default {
            return None;
        }
        let safe: String = self
            .id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .take(40)
            .collect();
        if safe.is_empty() {
            return None;
        }
        if self.is_incognito {
            Some(format!("lumen_incog_{}_{safe}", std::process::id()))
        } else {
            Some(format!("lumen_{safe}"))
        }
    }

    pub fn storage_dir(&self, app_root: &Path) -> PathBuf {
        if self.is_default {
            app_root.to_path_buf()
        } else {
            app_root.join("profiles").join(&self.id)
        }
    }
}

pub fn is_valid_profile_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 48 {
        return false;
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return false;
    }
    let upper = id.to_ascii_uppercase();
    !matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

pub fn is_valid_hex_color(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
}

fn random_hex_suffix() -> String {
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u32(std::process::id());
    format!("{:08x}", hasher.finish() as u32)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProfileRegistry {
    pub active_id: String,
    pub profiles: Vec<BrowserProfile>,
}

impl Default for ProfileRegistry {
    fn default() -> Self {
        Self {
            active_id: "default".to_string(),
            profiles: vec![BrowserProfile {
                id: "default".to_string(),
                name: "Default".to_string(),
                subtitle: "Main profile".to_string(),
                color_a: "#3B82F6".to_string(),
                color_b: "#1E3A8A".to_string(),
                is_incognito: false,
                is_default: true,
            }],
        }
    }
}

fn is_stock_legacy_preset(p: &BrowserProfile) -> bool {
    !p.is_default
        && matches!(
            (p.id.as_str(), p.subtitle.as_str()),
            ("work", "Focus & Projects")
                | ("studio", "Media & Research")
                | ("guest", "Ephemeral session")
        )
}

pub struct ProfileManager {
    path: PathBuf,
    app_root: PathBuf,
    registry: ProfileRegistry,
}

impl ProfileManager {
    pub fn load(app_root: PathBuf) -> Self {
        let path = app_root.join("profiles.json");
        let mut modified = false;
        let mut registry = match fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<ProfileRegistry>(&raw) {
                Ok(parsed) => parsed,
                Err(_) => {
                    let bak = path.with_extension("json.bak");
                    let _ = fs::rename(&path, &bak);
                    modified = true;
                    ProfileRegistry::default()
                }
            },
            Err(_) => {
                modified = true;
                ProfileRegistry::default()
            }
        };

        let mut seen_ids = HashSet::new();
        let before_len = registry.profiles.len();
        registry.profiles.retain(|p| {
            !is_stock_legacy_preset(p)
                && is_valid_profile_id(&p.id)
                && seen_ids.insert(p.id.clone())
        });
        if registry.profiles.len() != before_len {
            modified = true;
        }
        if registry.profiles.is_empty() {
            registry = ProfileRegistry::default();
            modified = true;
        }
        let mut found_default = false;
        for (idx, p) in registry.profiles.iter_mut().enumerate() {
            if p.is_default {
                if found_default {
                    p.is_default = false;
                    modified = true;
                } else {
                    found_default = true;
                }
            }
            let palette = preset_palette(idx);
            if !is_valid_hex_color(&p.color_a) {
                p.color_a = palette.0.to_string();
                modified = true;
            }
            if !is_valid_hex_color(&p.color_b) {
                p.color_b = palette.1.to_string();
                modified = true;
            }
        }
        if !registry.profiles.iter().any(|p| p.id == registry.active_id) {
            registry.active_id = registry.profiles[0].id.clone();
            modified = true;
        }

        let mgr = Self {
            path,
            app_root,
            registry,
        };
        if modified {
            let _ = mgr.save();
        }
        mgr
    }

    pub fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Profile dir error: {e}"))?;
        }
        let json = serde_json::to_string_pretty(&self.registry)
            .map_err(|e| format!("Profile serialize error: {e}"))?;
        let tmp = self.path.with_extension(format!("tmp.{}", std::process::id()));
        fs::write(&tmp, json.as_bytes()).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("Profile write error: {e}")
        })?;
        fs::rename(&tmp, &self.path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("Profile rename error: {e}")
        })?;
        Ok(())
    }

    pub fn profiles(&self) -> &[BrowserProfile] {
        &self.registry.profiles
    }

    pub fn active_id(&self) -> &str {
        &self.registry.active_id
    }

    pub fn get(&self, id: &str) -> Option<&BrowserProfile> {
        self.registry.profiles.iter().find(|p| p.id == id)
    }

    pub fn active_profile(&self) -> &BrowserProfile {
        self.get(&self.registry.active_id)
            .unwrap_or(&self.registry.profiles[0])
    }

    pub fn set_active(&mut self, id: &str) -> bool {
        if self.registry.profiles.iter().any(|p| p.id == id) {
            self.registry.active_id = id.to_string();
            let _ = self.save();
            true
        } else {
            false
        }
    }

    pub fn create_profile(
        &mut self,
        name: &str,
        color_a: Option<String>,
        color_b: Option<String>,
        is_incognito: bool,
    ) -> BrowserProfile {
        let clean_name = name.trim();
        let display_name = if clean_name.is_empty() {
            format!("Profile {}", self.registry.profiles.len() + 1)
        } else {
            clean_name
                .chars()
                .filter(|c| !c.is_control())
                .take(28)
                .collect()
        };

        let slug_base: String = display_name
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>()
            .trim_matches('_')
            .to_string();
        let base = if slug_base.is_empty() {
            "profile".to_string()
        } else {
            slug_base.chars().take(18).collect()
        };

        let mut candidate = format!("{base}_{}", random_hex_suffix());
        while !is_valid_profile_id(&candidate)
            || self.registry.profiles.iter().any(|p| p.id == candidate)
        {
            candidate = format!("profile_{}", random_hex_suffix());
        }

        let palette = preset_palette(self.registry.profiles.len());
        let valid_a = color_a
            .filter(|c| is_valid_hex_color(c))
            .unwrap_or_else(|| palette.0.to_string());
        let valid_b = color_b
            .filter(|c| is_valid_hex_color(c))
            .unwrap_or_else(|| palette.1.to_string());

        let profile = BrowserProfile {
            id: candidate,
            name: display_name,
            subtitle: if is_incognito {
                "Private space".to_string()
            } else {
                "Custom profile".to_string()
            },
            color_a: valid_a,
            color_b: valid_b,
            is_incognito,
            is_default: false,
        };
        self.registry.profiles.push(profile.clone());
        let _ = self.save();
        profile
    }

    pub fn delete_profile(&mut self, id: &str) -> Option<BrowserProfile> {
        let pos = self.registry.profiles.iter().position(|p| p.id == id)?;
        if self.registry.profiles[pos].is_default || self.registry.profiles.len() <= 1 {
            return None;
        }
        let removed = self.registry.profiles.remove(pos);
        if self.registry.active_id == id {
            self.registry.active_id = self.registry.profiles[0].id.clone();
        }
        let profiles_dir = self.app_root.join("profiles");
        let dir = removed.storage_dir(&self.app_root);
        if !removed.is_default
            && is_valid_profile_id(&removed.id)
            && dir.parent() == Some(profiles_dir.as_path())
            && dir.file_name() == Some(OsStr::new(&removed.id))
        {
            let _ = fs::remove_dir_all(dir);
        }
        let _ = self.save();
        Some(removed)
    }
}

/// Best-effort cleanup of a deleted profile's on-disk storage & WebView2 folder.
pub fn cleanup_deleted_profile_disk(
    app_root: &Path,
    webview_data_dir: &Path,
    profile: &BrowserProfile,
) {
    if profile.is_default || !is_valid_profile_id(&profile.id) {
        return;
    }
    let profiles_dir = app_root.join("profiles");
    let storage_dir = profile.storage_dir(app_root);
    if storage_dir.parent() == Some(profiles_dir.as_path())
        && storage_dir.file_name() == Some(OsStr::new(&profile.id))
    {
        let _ = fs::remove_dir_all(storage_dir);
    }
    if let Some(wv_name) = profile.webview_profile_name() {
        let eb_dir = webview_data_dir.join("EBWebView").join(&wv_name);
        let direct_dir = webview_data_dir.join(&wv_name);
        let _ = fs::remove_dir_all(eb_dir);
        let _ = fs::remove_dir_all(direct_dir);
    }
}

fn preset_palette(index: usize) -> (&'static str, &'static str) {
    const PALETTES: &[(&str, &str)] = &[
        ("#0EA5E9", "#1E3A8A"),
        ("#F59E0B", "#78350F"),
        ("#10B981", "#064E3B"),
        ("#F43F5E", "#881337"),
        ("#6366F1", "#312E81"),
        ("#14B8A6", "#134E4A"),
    ];
    PALETTES[index % PALETTES.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_switches_and_deletes_isolated_profiles() {
        let dir = std::env::temp_dir().join(format!("lumen-prof-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut mgr = ProfileManager::load(dir.clone());
        assert_eq!(mgr.active_id(), "default");
        assert_eq!(mgr.profiles().len(), 1);
        assert!(mgr.active_profile().webview_profile_name().is_none());

        let created = mgr.create_profile(
            "Study Lab",
            Some("not-a-color".into()),
            Some("#123456".into()),
            false,
        );
        assert_eq!(created.name, "Study Lab");
        assert_ne!(created.color_a, "not-a-color");
        assert!(is_valid_hex_color(&created.color_a));
        assert_eq!(created.color_b, "#123456");
        assert!(created.webview_profile_name().is_some());
        let p_dir = created.storage_dir(&dir);
        assert!(p_dir.ends_with(&created.id));
        fs::create_dir_all(&p_dir).unwrap();
        assert!(mgr.set_active(&created.id));
        assert_eq!(mgr.active_id(), created.id);

        assert!(mgr.delete_profile("default").is_none());
        let deleted = mgr.delete_profile(&created.id).expect("deletes custom profile");
        assert_eq!(deleted.id, created.id);
        assert!(!p_dir.exists());
        assert_eq!(mgr.active_id(), "default");

        // Recreating with the same name must produce a distinct, never-reused ID.
        let recreated = mgr.create_profile("Study Lab", None, None, false);
        assert_ne!(recreated.id, created.id);

        // Incognito profiles use an ephemeral WebView2 profile name.
        let incog = mgr.create_profile("Anon", None, None, true);
        assert!(incog
            .webview_profile_name()
            .unwrap()
            .starts_with("lumen_incog_"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_traversal_and_backs_up_corrupt_registry() {
        let dir = std::env::temp_dir().join(format!("lumen-prof-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        fs::write(dir.join("profiles.json"), "{corrupt json").unwrap();
        let _mgr = ProfileManager::load(dir.clone());
        assert!(dir.join("profiles.json.bak").is_file());

        fs::write(
            dir.join("profiles.json"),
            r##"{"activeId":"../escape","profiles":[{"id":"../escape","name":"Bad","subtitle":"","colorA":"#000000","colorB":"#111111"},{"id":"CON","name":"Win","subtitle":"","colorA":"#000000","colorB":"#111111"}]}"##,
        )
        .unwrap();
        let mgr2 = ProfileManager::load(dir.clone());
        assert_eq!(mgr2.active_id(), "default");
        assert_eq!(mgr2.profiles().len(), 1);

        fs::write(
            dir.join("profiles.json"),
            r##"{"activeId":"good","profiles":[{"id":"good","name":"Good","subtitle":"","colorA":"red;background:url(javascript:1)","colorB":"evil","isDefault":true}]}"##,
        )
        .unwrap();
        let mgr3 = ProfileManager::load(dir.clone());
        assert!(is_valid_hex_color(&mgr3.profiles()[0].color_a));
        assert!(is_valid_hex_color(&mgr3.profiles()[0].color_b));

        let _ = fs::remove_dir_all(&dir);
    }
}
