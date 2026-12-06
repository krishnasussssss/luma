use serde::{Deserialize, Serialize};
use std::fs;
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
            None
        } else {
            let safe: String = self
                .id
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                .take(32)
                .collect();
            if safe.is_empty() {
                None
            } else {
                Some(format!("lumen_{safe}"))
            }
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
            profiles: vec![
                BrowserProfile {
                    id: "default".to_string(),
                    name: "Personal".to_string(),
                    subtitle: "Main space".to_string(),
                    color_a: "#FF6B2C".to_string(),
                    color_b: "#7A1C1C".to_string(),
                    is_incognito: false,
                    is_default: true,
                },
                BrowserProfile {
                    id: "work".to_string(),
                    name: "Work".to_string(),
                    subtitle: "Focus & Projects".to_string(),
                    color_a: "#17B890".to_string(),
                    color_b: "#0A4F6E".to_string(),
                    is_incognito: false,
                    is_default: false,
                },
                BrowserProfile {
                    id: "studio".to_string(),
                    name: "Studio".to_string(),
                    subtitle: "Media & Research".to_string(),
                    color_a: "#8B5CF6".to_string(),
                    color_b: "#2E1065".to_string(),
                    is_incognito: false,
                    is_default: false,
                },
                BrowserProfile {
                    id: "guest".to_string(),
                    name: "Guest".to_string(),
                    subtitle: "Ephemeral session".to_string(),
                    color_a: "#EC4899".to_string(),
                    color_b: "#500724".to_string(),
                    is_incognito: true,
                    is_default: false,
                },
            ],
        }
    }
}

pub struct ProfileManager {
    path: PathBuf,
    app_root: PathBuf,
    registry: ProfileRegistry,
}

impl ProfileManager {
    pub fn load(app_root: PathBuf) -> Self {
        let path = app_root.join("profiles.json");
        let mut registry = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<ProfileRegistry>(&s).ok())
            .unwrap_or_default();

        if registry.profiles.is_empty() {
            registry = ProfileRegistry::default();
        }
        if !registry.profiles.iter().any(|p| p.id == registry.active_id) {
            registry.active_id = registry.profiles[0].id.clone();
        }

        let mgr = Self {
            path,
            app_root,
            registry,
        };
        mgr.save();
        mgr
    }

    pub fn save(&self) {
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.registry) {
            let tmp = self.path.with_extension("tmp");
            if fs::write(&tmp, json.as_bytes()).is_ok() {
                let _ = fs::rename(&tmp, &self.path);
            }
        }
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
            self.save();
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
            clean_name.chars().take(28).collect()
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

        let mut candidate = base.clone();
        let mut idx = 2usize;
        while self.registry.profiles.iter().any(|p| p.id == candidate) {
            candidate = format!("{base}_{idx}");
            idx += 1;
        }

        let palette = preset_palette(self.registry.profiles.len());
        let profile = BrowserProfile {
            id: candidate,
            name: display_name,
            subtitle: if is_incognito {
                "Private space".to_string()
            } else {
                "Custom profile".to_string()
            },
            color_a: color_a.unwrap_or_else(|| palette.0.to_string()),
            color_b: color_b.unwrap_or_else(|| palette.1.to_string()),
            is_incognito,
            is_default: false,
        };
        self.registry.profiles.push(profile.clone());
        self.save();
        profile
    }

    pub fn delete_profile(&mut self, id: &str) -> bool {
        let Some(pos) = self.registry.profiles.iter().position(|p| p.id == id) else {
            return false;
        };
        if self.registry.profiles[pos].is_default || self.registry.profiles.len() <= 1 {
            return false;
        }
        let removed = self.registry.profiles.remove(pos);
        if self.registry.active_id == id {
            self.registry.active_id = self.registry.profiles[0].id.clone();
        }
        let dir = removed.storage_dir(&self.app_root);
        if !removed.is_default && dir.starts_with(&self.app_root) {
            let _ = fs::remove_dir_all(dir);
        }
        self.save();
        true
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
        assert!(mgr.active_profile().webview_profile_name().is_none());

        let created = mgr.create_profile("Study Lab", None, None, false);
        assert_eq!(created.name, "Study Lab");
        assert!(created.webview_profile_name().is_some());
        assert!(created.storage_dir(&dir).ends_with(&created.id));
        assert!(mgr.set_active(&created.id));
        assert_eq!(mgr.active_id(), created.id);

        assert!(!mgr.delete_profile("default"));
        assert!(mgr.delete_profile(&created.id));
        assert_eq!(mgr.active_id(), "default");

        let _ = fs::remove_dir_all(&dir);
    }
}
