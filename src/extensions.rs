use crate::adblock_resources::encode_base64;
use flate2::read::DeflateDecoder;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledExtensionRecord {
    pub id: String,
    #[serde(default)]
    pub webview_id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub enabled: bool,
    pub path: String,
    #[serde(default)]
    pub popup_rel: Option<String>,
    #[serde(default)]
    pub options_rel: Option<String>,
    #[serde(default)]
    pub icon_data_url: Option<String>,
    pub color_a: String,
    pub color_b: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredBrowserExt {
    pub source_browser: &'static str,
    pub ext_id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub path: String,
    pub icon_data_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct PersistedExtensions {
    extensions: Vec<InstalledExtensionRecord>,
}

pub struct ExtensionStore {
    root_dir: PathBuf,
    profile_dir: PathBuf,
    registry_path: PathBuf,
    items: Vec<InstalledExtensionRecord>,
}

impl ExtensionStore {
    pub fn load(app_data_root: PathBuf, profile_id: &str) -> Self {
        let safe_prof: String = profile_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        let prof_seg = if safe_prof.is_empty() {
            "default".to_string()
        } else {
            safe_prof
        };
        let root_dir = app_data_root.join("extensions");
        let profile_dir = root_dir.join(prof_seg);
        let registry_path = profile_dir.join("registry.json");

        let mut persisted = fs::read_to_string(&registry_path)
            .ok()
            .and_then(|s| serde_json::from_str::<PersistedExtensions>(&s).ok())
            .unwrap_or_default();

        persisted
            .extensions
            .retain(|ext| Path::new(&ext.path).join("manifest.json").is_file());

        let mut store = Self {
            root_dir,
            profile_dir,
            registry_path,
            items: persisted.extensions,
        };
        store.refresh_metadata_from_disk();
        store
    }

    pub fn save(&self) {
        let _ = fs::create_dir_all(&self.profile_dir);
        let payload = PersistedExtensions {
            extensions: self.items.clone(),
        };
        if let Ok(json) = serde_json::to_string_pretty(&payload) {
            let tmp = self.registry_path.with_extension("tmp");
            if fs::write(&tmp, json.as_bytes()).is_ok() {
                let _ = fs::rename(&tmp, &self.registry_path);
            }
        }
    }

    pub fn items(&self) -> &[InstalledExtensionRecord] {
        &self.items
    }

    pub fn get(&self, id: &str) -> Option<&InstalledExtensionRecord> {
        self.items
            .iter()
            .find(|e| e.id == id || (!e.webview_id.is_empty() && e.webview_id == id))
    }

    pub fn install_from_folder(&mut self, src_dir: &Path) -> Result<InstalledExtensionRecord, String> {
        let resolved_root = find_manifest_root(src_dir)
            .ok_or_else(|| format!("No manifest.json found in {}", src_dir.display()))?;
        let meta = parse_manifest(&resolved_root)?;

        let slug = unique_ext_slug(&self.profile_dir, &meta.name);
        let dest_dir = self.profile_dir.join(&slug);
        copy_dir_recursive(&resolved_root, &dest_dir)?;

        Ok(self.upsert_record(slug, dest_dir, meta))
    }

    pub fn install_from_archive_bytes(
        &mut self,
        slug_hint: &str,
        bytes: &[u8],
    ) -> Result<InstalledExtensionRecord, String> {
        let zip_slice = strip_crx_header(bytes)?;
        let temp_dir = self
            .root_dir
            .join(format!("tmp-{}", slug_hint.chars().take(24).collect::<String>()));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).map_err(|e| format!("Create temp dir failed: {e}"))?;

        if let Err(err) = extract_zip_bytes(zip_slice, &temp_dir) {
            let _ = fs::remove_dir_all(&temp_dir);
            return Err(err);
        }

        let Some(manifest_root) = find_manifest_root(&temp_dir) else {
            let _ = fs::remove_dir_all(&temp_dir);
            return Err("Archive does not contain a valid manifest.json".to_string());
        };

        let meta = match parse_manifest(&manifest_root) {
            Ok(m) => m,
            Err(e) => {
                let _ = fs::remove_dir_all(&temp_dir);
                return Err(e);
            }
        };

        let base_hint = if slug_hint.trim().is_empty() {
            &meta.name
        } else {
            slug_hint
        };
        let slug = unique_ext_slug(&self.profile_dir, base_hint);
        let dest_dir = self.profile_dir.join(&slug);
        if let Err(e) = fs::create_dir_all(&self.profile_dir) {
            let _ = fs::remove_dir_all(&temp_dir);
            return Err(format!("Failed creating profile extension dir: {e}"));
        }

        let move_res = if manifest_root == temp_dir {
            fs::rename(&temp_dir, &dest_dir).or_else(|_| copy_dir_recursive(&temp_dir, &dest_dir))
        } else {
            copy_dir_recursive(&manifest_root, &dest_dir)
        };
        let _ = fs::remove_dir_all(&temp_dir);
        move_res.map_err(|e| format!("Failed saving unpacked extension: {e}"))?;

        Ok(self.upsert_record(slug, dest_dir, meta))
    }

    pub fn set_webview_id(&mut self, local_id: &str, webview_id: String, enabled: bool) {
        if let Some(rec) = self.items.iter_mut().find(|e| e.id == local_id) {
            rec.webview_id = webview_id;
            rec.enabled = enabled;
            self.save();
        }
    }

    pub fn sync_runtime_states(&mut self, runtime: &[(String, String, bool)]) {
        for (wv_id, name, enabled) in runtime {
            if let Some(rec) = self
                .items
                .iter_mut()
                .find(|e| (!e.webview_id.is_empty() && e.webview_id == *wv_id) || e.name == *name)
            {
                if rec.webview_id.is_empty() {
                    rec.webview_id = wv_id.clone();
                }
                rec.enabled = *enabled;
            }
        }
        self.save();
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) {
        if let Some(rec) = self
            .items
            .iter_mut()
            .find(|e| e.id == id || (!e.webview_id.is_empty() && e.webview_id == id))
        {
            rec.enabled = enabled;
            self.save();
        }
    }

    pub fn remove(&mut self, id: &str) -> Option<InstalledExtensionRecord> {
        let pos = self
            .items
            .iter()
            .position(|e| e.id == id || (!e.webview_id.is_empty() && e.webview_id == id))?;
        let removed = self.items.remove(pos);
        let p = PathBuf::from(&removed.path);
        if p.starts_with(&self.profile_dir) {
            let _ = fs::remove_dir_all(&p);
        }
        self.save();
        Some(removed)
    }

    pub fn scan_desktop_extensions(&self) -> Vec<DiscoveredBrowserExt> {
        let Some(local_app) = dirs::data_local_dir() else {
            return Vec::new();
        };
        let roots: &[(&str, PathBuf)] = &[
            (
                "Chrome",
                local_app.join("Google").join("Chrome").join("User Data").join("Default").join("Extensions"),
            ),
            (
                "Edge",
                local_app.join("Microsoft").join("Edge").join("User Data").join("Default").join("Extensions"),
            ),
            (
                "Brave",
                local_app
                    .join("BraveSoftware")
                    .join("Brave-Browser")
                    .join("User Data")
                    .join("Default")
                    .join("Extensions"),
            ),
        ];

        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for (browser, ext_root) in roots {
            let Ok(entries) = fs::read_dir(ext_root) else {
                continue;
            };
            for ent in entries.flatten() {
                let ext_dir = ent.path();
                if !ext_dir.is_dir() {
                    continue;
                }
                let ext_id = ent.file_name().to_string_lossy().to_string();
                if self.items.iter().any(|r| r.id == ext_id || r.webview_id == ext_id) || !seen.insert(ext_id.clone()) {
                    continue;
                }
                let Ok(vers) = fs::read_dir(&ext_dir) else {
                    continue;
                };
                if let Some(ver_path) = vers.flatten().map(|v| v.path()).find(|p| p.join("manifest.json").is_file()) {
                    if let Ok(meta) = parse_manifest(&ver_path) {
                        out.push(DiscoveredBrowserExt {
                            source_browser: browser,
                            ext_id,
                            name: meta.name,
                            version: meta.version,
                            description: meta.description,
                            path: ver_path.to_string_lossy().to_string(),
                            icon_data_url: meta.icon_data_url,
                        });
                    }
                }
            }
        }
        out.truncate(18);
        out
    }

    fn refresh_metadata_from_disk(&mut self) {
        let mut changed = false;
        for rec in &mut self.items {
            if rec.icon_data_url.is_none() {
                if let Ok(meta) = parse_manifest(Path::new(&rec.path)) {
                    rec.icon_data_url = meta.icon_data_url;
                    if rec.popup_rel.is_none() {
                        rec.popup_rel = meta.popup_rel;
                    }
                    if rec.options_rel.is_none() {
                        rec.options_rel = meta.options_rel;
                    }
                    changed = true;
                }
            }
        }
        if changed {
            self.save();
        }
    }

    fn upsert_record(
        &mut self,
        id: String,
        dest_dir: PathBuf,
        meta: ManifestMeta,
    ) -> InstalledExtensionRecord {
        let (ca, cb) = palette_for_index(self.items.len());
        let rec = InstalledExtensionRecord {
            id: id.clone(),
            webview_id: String::new(),
            name: meta.name,
            version: meta.version,
            description: meta.description,
            enabled: true,
            path: dest_dir.to_string_lossy().to_string(),
            popup_rel: meta.popup_rel,
            options_rel: meta.options_rel,
            icon_data_url: meta.icon_data_url,
            color_a: ca.to_string(),
            color_b: cb.to_string(),
        };
        if let Some(existing) = self.items.iter_mut().find(|e| e.id == id) {
            *existing = rec.clone();
        } else {
            self.items.push(rec.clone());
        }
        self.save();
        rec
    }
}

pub fn download_webstore_crx(raw_input: &str) -> Result<(String, Vec<u8>), String> {
    let ext_id = extract_chrome_ext_id(raw_input).ok_or_else(|| {
        "Enter a Chrome Web Store URL or 32-character extension ID".to_string()
    })?;

    let crx_url = format!(
        "https://clients2.google.com/service/update2/crx?response=redirect&acceptformat=crx2,crx3&prodversion=131.0.0.0&x=id%3D{ext_id}%26installsource%3Dondemand%26uc"
    );
    let tls_config = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let agent: Agent = Agent::config_builder()
        .tls_config(tls_config)
        .timeout_connect(Some(Duration::from_secs(6)))
        .timeout_global(Some(Duration::from_secs(25)))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36")
        .build()
        .into();

    let mut resp = agent
        .get(&crx_url)
        .call()
        .map_err(|e| format!("Download from Chrome Web Store failed: {e}"))?;
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_vec()
        .map_err(|e| format!("Failed reading extension package: {e}"))?;

    Ok((ext_id, bytes))
}

pub fn extract_chrome_ext_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() == 32 && trimmed.chars().all(|c| ('a'..='p').contains(&c)) {
        return Some(trimmed.to_string());
    }
    for segment in trimmed.split(['/', '?', '&', '=', '#']) {
        if segment.len() == 32 && segment.chars().all(|c| ('a'..='p').contains(&c)) {
            return Some(segment.to_string());
        }
    }
    None
}

struct ManifestMeta {
    name: String,
    version: String,
    description: String,
    popup_rel: Option<String>,
    options_rel: Option<String>,
    icon_data_url: Option<String>,
}

fn parse_manifest(ext_dir: &Path) -> Result<ManifestMeta, String> {
    let raw = fs::read_to_string(ext_dir.join("manifest.json"))
        .map_err(|e| format!("Failed reading manifest.json: {e}"))?;
    let val: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("Invalid manifest.json: {e}"))?;

    let default_locale = val
        .get("default_locale")
        .and_then(|v| v.as_str())
        .unwrap_or("en");
    let msgs = load_locale_messages(ext_dir, default_locale);

    let name_raw = val.get("name").and_then(|v| v.as_str()).unwrap_or("Extension");
    let name = resolve_msg(name_raw, &msgs);
    let version = val
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("1.0")
        .to_string();
    let desc_raw = val
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("Chrome Extension");
    let description = resolve_msg(desc_raw, &msgs);

    let popup_rel = val
        .pointer("/action/default_popup")
        .or_else(|| val.pointer("/browser_action/default_popup"))
        .or_else(|| val.pointer("/page_action/default_popup"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim_start_matches('/').to_string())
        .filter(|s| !s.is_empty());

    let options_rel = val
        .pointer("/options_ui/page")
        .or_else(|| val.get("options_page"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim_start_matches('/').to_string())
        .filter(|s| !s.is_empty());

    let icon_rel = val.get("icons").and_then(|icons| {
        ["128", "64", "48", "32", "16"]
            .iter()
            .find_map(|sz| icons.get(*sz).and_then(|v| v.as_str()))
    });
    let icon_data_url = icon_rel.and_then(|rel| {
        let icon_path = ext_dir.join(rel.trim_start_matches('/'));
        let bytes = fs::read(icon_path).ok()?;
        let mime = if rel.to_ascii_lowercase().ends_with(".svg") {
            "image/svg+xml"
        } else {
            "image/png"
        };
        Some(format!("data:{mime};base64,{}", encode_base64(&bytes)))
    });

    Ok(ManifestMeta {
        name,
        version,
        description,
        popup_rel,
        options_rel,
        icon_data_url,
    })
}

fn load_locale_messages(ext_dir: &Path, default_locale: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for cand in [default_locale, "en", "en_US"] {
        let p = ext_dir.join("_locales").join(cand).join("messages.json");
        if let Ok(raw) = fs::read_to_string(p) {
            if let Ok(serde_json::Value::Object(obj)) = serde_json::from_str(&raw) {
                for (k, v) in obj {
                    if let Some(msg) = v.get("message").and_then(|m| m.as_str()) {
                        map.entry(k).or_insert_with(|| msg.to_string());
                    }
                }
            }
            if !map.is_empty() {
                break;
            }
        }
    }
    map
}

fn resolve_msg(raw: &str, msgs: &HashMap<String, String>) -> String {
    if let Some(inner) = raw.strip_prefix("__MSG_").and_then(|s| s.strip_suffix("__")) {
        if let Some(found) = msgs.get(inner).or_else(|| {
            msgs.iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(inner))
                .map(|(_, v)| v)
        }) {
            return found.clone();
        }
    }
    raw.to_string()
}

fn find_manifest_root(dir: &Path) -> Option<PathBuf> {
    if dir.join("manifest.json").is_file() {
        return Some(dir.to_path_buf());
    }
    let entries = fs::read_dir(dir).ok()?;
    for ent in entries.flatten() {
        let p = ent.path();
        if p.is_dir() && p.join("manifest.json").is_file() {
            return Some(p);
        }
    }
    None
}

fn unique_ext_slug(parent: &Path, raw: &str) -> String {
    let base: String = raw
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect::<String>()
        .trim_matches('_')
        .chars()
        .take(28)
        .collect();
    let stem = if base.is_empty() {
        "extension".to_string()
    } else {
        base
    };
    if !parent.join(&stem).exists() {
        return stem;
    }
    for i in 2..1000 {
        let next = format!("{stem}_{i}");
        if !parent.join(&next).exists() {
            return next;
        }
    }
    stem
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("Create dir {}: {e}", dst.display()))?;
    for ent in fs::read_dir(src).map_err(|e| format!("Read dir {}: {e}", src.display()))? {
        let ent = ent.map_err(|e| format!("Read entry: {e}"))?;
        let sp = ent.path();
        let dp = dst.join(ent.file_name());
        if sp.is_dir() {
            copy_dir_recursive(&sp, &dp)?;
        } else {
            fs::copy(&sp, &dp).map_err(|e| format!("Copy {}: {e}", sp.display()))?;
        }
    }
    Ok(())
}

fn strip_crx_header(bytes: &[u8]) -> Result<&[u8], String> {
    if bytes.starts_with(b"Cr24") && bytes.len() >= 12 {
        let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        if version == 2 && bytes.len() >= 16 {
            let pk_len = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
            let sig_len = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
            let off = 16usize.saturating_add(pk_len).saturating_add(sig_len);
            if off < bytes.len() {
                return Ok(&bytes[off..]);
            }
        } else if version == 3 {
            let hdr_len = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
            let off = 12usize.saturating_add(hdr_len);
            if off < bytes.len() {
                return Ok(&bytes[off..]);
            }
        }
    }
    if bytes.starts_with(b"PK\x03\x04") {
        return Ok(bytes);
    }
    if let Some(pos) = bytes.windows(4).position(|w| w == b"PK\x03\x04") {
        return Ok(&bytes[pos..]);
    }
    Err("Unsupported archive format (expected .crx or .zip)".to_string())
}

fn extract_zip_bytes(data: &[u8], out_dir: &Path) -> Result<(), String> {
    // Locate End of Central Directory (PK\x05\x06) for accurate sizes/offsets even with data descriptors.
    let eocd_pos = data
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .ok_or_else(|| "Invalid ZIP archive (missing EOCD)".to_string())?;
    if eocd_pos + 22 > data.len() {
        return Err("Truncated ZIP EOCD".to_string());
    }
    let cd_size = u32::from_le_bytes([
        data[eocd_pos + 12],
        data[eocd_pos + 13],
        data[eocd_pos + 14],
        data[eocd_pos + 15],
    ]) as usize;
    let cd_offset = u32::from_le_bytes([
        data[eocd_pos + 16],
        data[eocd_pos + 17],
        data[eocd_pos + 18],
        data[eocd_pos + 19],
    ]) as usize;
    if cd_offset + cd_size > data.len() {
        return Err("Corrupt ZIP central directory bounds".to_string());
    }

    let mut pos = cd_offset;
    let cd_end = cd_offset + cd_size;
    while pos + 46 <= cd_end {
        if &data[pos..pos + 4] != b"PK\x01\x02" {
            break;
        }
        let method = u16::from_le_bytes([data[pos + 10], data[pos + 11]]);
        let comp_size = u32::from_le_bytes([data[pos + 20], data[pos + 21], data[pos + 22], data[pos + 23]]) as usize;
        let name_len = u16::from_le_bytes([data[pos + 28], data[pos + 29]]) as usize;
        let extra_len = u16::from_le_bytes([data[pos + 30], data[pos + 31]]) as usize;
        let comment_len = u16::from_le_bytes([data[pos + 32], data[pos + 33]]) as usize;
        let local_off = u32::from_le_bytes([data[pos + 42], data[pos + 43], data[pos + 44], data[pos + 45]]) as usize;

        if pos + 46 + name_len > cd_end {
            break;
        }
        let name_str = String::from_utf8_lossy(&data[pos + 46..pos + 46 + name_len]).into_owned();
        pos += 46 + name_len + extra_len + comment_len;

        if name_str.ends_with('/') || name_str.ends_with('\\') {
            if let Some(rel) = sanitize_rel_path(&name_str) {
                let _ = fs::create_dir_all(out_dir.join(rel));
            }
            continue;
        }
        let Some(rel) = sanitize_rel_path(&name_str) else {
            continue;
        };

        if local_off + 30 > data.len() || &data[local_off..local_off + 4] != b"PK\x03\x04" {
            return Err(format!("Corrupt local header for {name_str}"));
        }
        let lf_name = u16::from_le_bytes([data[local_off + 26], data[local_off + 27]]) as usize;
        let lf_extra = u16::from_le_bytes([data[local_off + 28], data[local_off + 29]]) as usize;
        let payload_start = local_off + 30 + lf_name + lf_extra;
        let payload_end = payload_start.saturating_add(comp_size);
        if payload_end > data.len() {
            return Err(format!("Truncated entry payload for {name_str}"));
        }
        let comp_slice = &data[payload_start..payload_end];

        let target = out_dir.join(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Mkdir failed: {e}"))?;
        }

        if method == 0 {
            fs::write(&target, comp_slice).map_err(|e| format!("Write failed: {e}"))?;
        } else if method == 8 {
            let mut dec = DeflateDecoder::new(comp_slice);
            let mut out = File::create(&target).map_err(|e| format!("Create failed: {e}"))?;
            io::copy(&mut dec, &mut out).map_err(|e| format!("Inflate {name_str} failed: {e}"))?;
        } else {
            return Err(format!("Unsupported ZIP compression method {method} in {name_str}"));
        }
    }
    Ok(())
}

fn sanitize_rel_path(raw: &str) -> Option<PathBuf> {
    let mut clean = PathBuf::new();
    for seg in raw.replace('\\', "/").split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains(':') {
            return None;
        }
        let p = Path::new(seg);
        if matches!(p.components().next(), Some(Component::Normal(_))) {
            clean.push(seg);
        } else {
            return None;
        }
    }
    if clean.as_os_str().is_empty() {
        None
    } else {
        Some(clean)
    }
}

fn palette_for_index(idx: usize) -> (&'static str, &'static str) {
    const PALETTES: &[(&str, &str)] = &[
        ("#059669", "#EA580C"),
        ("#0284C7", "#16A34A"),
        ("#7C3AED", "#1D4ED8"),
        ("#E11D48", "#D97706"),
        ("#DB2777", "#7C3AED"),
        ("#2563EB", "#0F766E"),
    ];
    PALETTES[idx % PALETTES.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::DeflateEncoder;
    use std::io::Write;

    fn build_test_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (name, body) in entries {
            let off = out.len() as u32;
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::fast());
            enc.write_all(body).expect("compress");
            let comp = enc.finish().expect("finish");

            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&8u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&comp);

            cd.extend_from_slice(b"PK\x01\x02");
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&8u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(body.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&off.to_le_bytes());
            cd.extend_from_slice(name.as_bytes());
        }
        let cd_off = out.len() as u32;
        out.extend_from_slice(&cd);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn extracts_chrome_extension_id_from_url_and_raw() {
        let id = "cjpalhdlnbpafiamejdnhcphjbkeiagm";
        assert_eq!(extract_chrome_ext_id(id).as_deref(), Some(id));
        assert_eq!(
            extract_chrome_ext_id(
                "https://chromewebstore.google.com/detail/ublock-origin/cjpalhdlnbpafiamejdnhcphjbkeiagm?hl=en"
            )
            .as_deref(),
            Some(id)
        );
        assert!(extract_chrome_ext_id("https://example.com").is_none());
    }

    #[test]
    fn unpacks_crx3_and_blocks_path_traversal() {
        let dir = std::env::temp_dir().join(format!("lumen-ext-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut store = ExtensionStore::load(dir.clone(), "default");

        let manifest = br#"{"manifest_version":3,"name":"Test Tool","version":"1.2.0","description":"Helpful test","action":{"default_popup":"popup.html"}}"#;
        let zip_bytes = build_test_zip(&[
            ("manifest.json", manifest),
            ("../evil.txt", b"blocked"),
            ("popup.html", b"<h1>Hi</h1>"),
        ]);

        // Wrap ZIP inside a CRX3 header
        let mut crx = Vec::new();
        crx.extend_from_slice(b"Cr24");
        crx.extend_from_slice(&3u32.to_le_bytes());
        crx.extend_from_slice(&4u32.to_le_bytes());
        crx.extend_from_slice(b"HDR0");
        crx.extend_from_slice(&zip_bytes);

        let rec = store
            .install_from_archive_bytes("test_tool", &crx)
            .expect("install crx3");
        assert_eq!(rec.name, "Test Tool");
        assert_eq!(rec.version, "1.2.0");
        assert_eq!(rec.popup_rel.as_deref(), Some("popup.html"));
        assert!(!dir.join("evil.txt").exists());
        assert!(!dir.join("extensions").join("evil.txt").exists());

        assert!(store.remove(&rec.id).is_some());
        let _ = fs::remove_dir_all(&dir);
    }
}
