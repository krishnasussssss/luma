//! Manifest (MV2/MV3), JSONC, `_locales`, icon, and Chromium capability parser.

use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use url::Url;

const MAX_ICON_BYTES: usize = 512 * 1024;
const MAX_MANIFEST_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::app) struct ManifestCommand {
    pub name: String,
    pub description: String,
    pub suggested_key: Option<String>,
}

#[derive(Debug, Clone)]
pub(in crate::app) struct OAuth2Config {
    pub client_id: String,
    pub scopes: Vec<String>,
}

#[derive(Debug, Clone)]
pub(in crate::app) struct ExtensionManifestMeta {
    pub manifest_version: u8,
    pub version: String,
    pub name: String,
    pub short_name: String,
    pub description: String,
    pub icon_data_url: Option<String>,
    pub popup_page: Option<String>,
    pub has_action: bool,
    pub action_title: Option<String>,
    pub options_page: Option<String>,
    pub side_panel_page: Option<String>,
    pub newtab_override: Option<String>,
    pub background_sw: Option<String>,
    pub background_sw_is_module: bool,
    pub background_page: Option<String>,
    pub background_scripts: Vec<String>,
    pub permissions: Vec<String>,
    pub host_permissions: Vec<String>,
    pub commands: Vec<ManifestCommand>,
    pub oauth2: Option<OAuth2Config>,
}

impl ExtensionManifestMeta {
    /// Best standalone page to open when clicking "Open" in `lumen://extensions`.
    pub fn openable_page(&self) -> Option<&str> {
        self.options_page
            .as_deref()
            .or(self.side_panel_page.as_deref())
            .or(self.popup_page.as_deref())
            .or(self.newtab_override.as_deref())
    }

    /// True when the extension declares matching host permissions for `url`.
    pub fn grants_host(&self, target_url: &str) -> bool {
        let Ok(parsed) = Url::parse(target_url) else {
            return false;
        };
        if !matches!(parsed.scheme(), "http" | "https") {
            return false;
        }
        let target_host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
        let all_patterns = self
            .host_permissions
            .iter()
            .chain(self.permissions.iter())
            .map(String::as_str);
        for pat in all_patterns {
            if matches_host_pattern(pat, parsed.scheme(), &target_host) {
                return true;
            }
        }
        false
    }
}

pub(super) fn is_crx_id_segment(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'a'..=b'p' | b'A'..=b'P'))
}

pub(in crate::app) fn is_safe_extension_page(raw: &str) -> Option<String> {
    let page = raw.trim().trim_start_matches('/');
    if page.is_empty()
        || page.len() > 512
        || page.contains('\\')
        || page.contains(':')
        || page.chars().any(char::is_control)
    {
        return None;
    }
    let path_only = page.split(['?', '#']).next().unwrap_or(page);
    if path_only.is_empty()
        || path_only
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return None;
    }
    let parsed = Url::parse(&format!(
        "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/{page}"
    ))
    .ok()?;
    if parsed.scheme() != "chrome-extension"
        || parsed.host_str() != Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    {
        return None;
    }
    Some(page.to_string())
}

/// Strips UTF-8 BOM, `//` / `/* */` comments, and trailing commas outside string literals.
pub(super) fn strip_jsonc(raw: &str) -> String {
    let s = raw.trim_start_matches('\u{feff}');
    let bytes = s.as_bytes();
    let mut no_comments = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let mut in_str = false;
    let mut escape = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            no_comments.push(b);
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_str = true;
            no_comments.push(b);
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'/' {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if bytes[i + 1] == b'*' {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    if bytes[i] == b'\n' {
                        no_comments.push(b'\n');
                    }
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
                continue;
            }
        }
        no_comments.push(b);
        i += 1;
    }

    let cleaned = String::from_utf8_lossy(&no_comments);
    let cb = cleaned.as_bytes();
    let mut out = Vec::with_capacity(cb.len());
    in_str = false;
    escape = false;
    i = 0;
    while i < cb.len() {
        let b = cb[i];
        if in_str {
            out.push(b);
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_str = true;
            out.push(b);
            i += 1;
            continue;
        }
        if b == b',' {
            let mut j = i + 1;
            while j < cb.len() && cb[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < cb.len() && matches!(cb[j], b'}' | b']') {
                i += 1;
                continue;
            }
        }
        out.push(b);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(super) fn parse_manifest(raw: &str) -> Option<Value> {
    if raw.len() > MAX_MANIFEST_BYTES {
        return None;
    }
    let clean = strip_jsonc(raw);
    serde_json::from_str(&clean).ok()
}

#[cfg(test)]
fn launch_page(manifest: &Value) -> Option<String> {
    first_page(
        manifest,
        &[
            "/options_ui/page",
            "/options_page",
            "/side_panel/default_path",
            "/action/default_popup",
            "/browser_action/default_popup",
            "/page_action/default_popup",
        ],
    )
}

pub(super) fn popup_page(manifest: &Value) -> Option<String> {
    first_page(
        manifest,
        &[
            "/action/default_popup",
            "/browser_action/default_popup",
            "/page_action/default_popup",
        ],
    )
}

fn first_page(manifest: &Value, pointers: &[&str]) -> Option<String> {
    pointers
        .iter()
        .filter_map(|pointer| manifest.pointer(pointer)?.as_str())
        .find_map(is_safe_extension_page)
}

fn sanitize_version(raw: Option<&str>) -> String {
    let v: String = raw
        .unwrap_or("0")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.')
        .take(32)
        .collect();
    if v.is_empty() || v.chars().all(|c| c == '.') {
        "0".to_string()
    } else {
        v
    }
}

fn load_locales(ext_dir: &Path, default_locale: Option<&str>) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let locales_dir = ext_dir.join("_locales");
    if !locales_dir.is_dir() {
        return map;
    }
    let mut candidates = Vec::new();
    if let Some(dl) = default_locale
        && !dl.trim().is_empty()
    {
        candidates.push(dl.trim().to_string());
    }
    for lang in ["en", "en_US", "en-US", "en_GB"] {
        if !candidates.iter().any(|c| c.eq_ignore_ascii_case(lang)) {
            candidates.push(lang.to_string());
        }
    }
    if let Ok(rd) = std::fs::read_dir(&locales_dir) {
        let mut available: Vec<(String, PathBuf)> = rd
            .filter_map(Result::ok)
            .filter(|e| e.path().is_dir())
            .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
            .collect();
        available.sort_by(|a, b| a.0.cmp(&b.0));

        // Load in priority order (first locale wins per key) — prefer default_locale/en first.
        let mut ordered = Vec::new();
        for cand in &candidates {
            if let Some(pos) = available.iter().position(|(n, _)| n.eq_ignore_ascii_case(cand)) {
                ordered.push(available.remove(pos).1);
            }
        }
        ordered.extend(available.into_iter().map(|(_, p)| p));

        for dir in ordered.into_iter().take(3) {
            let msg_path = dir.join("messages.json");
            let Ok(raw) = std::fs::read_to_string(&msg_path) else {
                continue;
            };
            let Some(Value::Object(obj)) = parse_manifest(&raw) else {
                continue;
            };
            for (k, v) in obj {
                if let Some(msg) = v.get("message").and_then(Value::as_str) {
                    map.entry(k.to_ascii_lowercase())
                        .or_insert_with(|| msg.to_string());
                }
            }
            if !map.is_empty() && default_locale.is_some() {
                break;
            }
        }
    }
    map
}

fn localize_text(raw: &str, messages: &HashMap<String, String>) -> String {
    let mut out = raw.to_string();
    let mut guard = 0;
    while let Some(start) = out.find("__MSG_")
        && guard < 8
    {
        guard += 1;
        let rest = &out[start + 6..];
        let Some(end_rel) = rest.find("__") else {
            break;
        };
        let key = rest[..end_rel].to_ascii_lowercase();
        let replacement = messages.get(&key).cloned().unwrap_or_default();
        out.replace_range(start..start + 6 + end_rel + 2, &replacement);
    }
    out.trim().to_string()
}

fn pick_icon_path_from_value(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => is_safe_extension_page(s),
        Value::Object(map) => {
            for preferred in ["48", "32", "64", "128", "38", "24", "19", "16", "256"] {
                if let Some(p) = map.get(preferred).and_then(Value::as_str)
                    && let Some(safe) = is_safe_extension_page(p)
                {
                    return Some(safe);
                }
            }
            map.values()
                .filter_map(Value::as_str)
                .find_map(is_safe_extension_page)
        }
        _ => None,
    }
}

fn load_icon_data_url(ext_dir: &Path, manifest: &Value) -> Option<String> {
    let rel = ["/action/default_icon", "/browser_action/default_icon", "/page_action/default_icon", "/icons"]
        .iter()
        .filter_map(|ptr| manifest.pointer(ptr))
        .find_map(pick_icon_path_from_value)?;
    let rel_clean = rel.split(['?', '#']).next().unwrap_or(&rel);
    let canon_root = ext_dir.canonicalize().ok()?;
    let full = canon_root.join(rel_clean).canonicalize().ok()?;
    if !full.starts_with(&canon_root) || !full.is_file() {
        return None;
    }
    let meta = std::fs::metadata(&full).ok()?;
    if meta.len() == 0 || meta.len() as usize > MAX_ICON_BYTES {
        return None;
    }
    let bytes = std::fs::read(&full).ok()?;
    let ext = full
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        _ => return None,
    };
    let encoded = crate::crypto::base64_encode(&bytes);
    Some(format!("data:{mime};base64,{encoded}"))
}

fn collect_string_array(val: Option<&Value>) -> Vec<String> {
    val.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

pub(in crate::app) fn inspect_extension_dir(ext_dir: &Path) -> Option<ExtensionManifestMeta> {
    let raw = std::fs::read_to_string(ext_dir.join("manifest.json")).ok()?;
    let manifest = parse_manifest(&raw)?;
    let default_locale = manifest.get("default_locale").and_then(Value::as_str);
    let messages = load_locales(ext_dir, default_locale);

    let mv = manifest
        .get("manifest_version")
        .and_then(Value::as_u64)
        .and_then(|n| u8::try_from(n).ok())
        .unwrap_or(3);
    let version = sanitize_version(manifest.get("version").and_then(Value::as_str));

    let raw_name = manifest
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Extension");
    let mut name = localize_text(raw_name, &messages);
    if name.is_empty() {
        name = raw_name.to_string();
    }
    let raw_short = manifest
        .get("short_name")
        .and_then(Value::as_str)
        .unwrap_or(raw_name);
    let mut short_name = localize_text(raw_short, &messages);
    if short_name.is_empty() {
        short_name = name.clone();
    }
    let description = manifest
        .get("description")
        .and_then(Value::as_str)
        .map(|s| localize_text(s, &messages))
        .unwrap_or_default();

    let popup = popup_page(&manifest);
    let has_action = popup.is_some()
        || manifest.get("action").is_some()
        || manifest.get("browser_action").is_some()
        || manifest.get("page_action").is_some();
    let action_title = ["/action/default_title", "/browser_action/default_title", "/page_action/default_title"]
        .iter()
        .filter_map(|ptr| manifest.pointer(ptr)?.as_str())
        .next()
        .map(|s| localize_text(s, &messages))
        .filter(|s| !s.is_empty());

    let options_page = first_page(&manifest, &["/options_ui/page", "/options_page"]);
    let side_panel_page = first_page(&manifest, &["/side_panel/default_path"]);
    let newtab_override = first_page(&manifest, &["/chrome_url_overrides/newtab"]);

    let bg = manifest.get("background");
    let background_sw = bg
        .and_then(|v| v.get("service_worker"))
        .and_then(Value::as_str)
        .and_then(is_safe_extension_page);
    let background_sw_is_module = bg
        .and_then(|v| v.get("type"))
        .and_then(Value::as_str)
        .is_some_and(|t| t.eq_ignore_ascii_case("module"));
    let background_page = bg
        .and_then(|v| v.get("page"))
        .and_then(Value::as_str)
        .and_then(is_safe_extension_page);
    let background_scripts = collect_string_array(bg.and_then(|v| v.get("scripts")));

    let permissions = collect_string_array(manifest.get("permissions"));
    let host_permissions = collect_string_array(manifest.get("host_permissions"));

    let mut commands = Vec::new();
    if let Some(Value::Object(cmd_map)) = manifest.get("commands") {
        for (cmd_name, cmd_val) in cmd_map {
            let desc = cmd_val
                .get("description")
                .and_then(Value::as_str)
                .map(|s| localize_text(s, &messages))
                .unwrap_or_default();
            let suggested_key = cmd_val
                .pointer("/suggested_key/windows")
                .or_else(|| cmd_val.pointer("/suggested_key/default"))
                .and_then(Value::as_str)
                .map(str::to_string);
            commands.push(ManifestCommand {
                name: cmd_name.clone(),
                description: desc,
                suggested_key,
            });
        }
        commands.sort_by(|a, b| a.name.cmp(&b.name));
    }

    let oauth2 = manifest.get("oauth2").and_then(|o| {
        let client_id = o.get("client_id").and_then(Value::as_str)?.trim().to_string();
        if client_id.is_empty() {
            return None;
        }
        let scopes = collect_string_array(o.get("scopes"));
        Some(OAuth2Config { client_id, scopes })
    });

    let icon_data_url = load_icon_data_url(ext_dir, &manifest);

    Some(ExtensionManifestMeta {
        manifest_version: mv,
        version,
        name,
        short_name,
        description,
        icon_data_url,
        popup_page: popup,
        has_action,
        action_title,
        options_page,
        side_panel_page,
        newtab_override,
        background_sw,
        background_sw_is_module,
        background_page,
        background_scripts,
        permissions,
        host_permissions,
        commands,
        oauth2,
    })
}

pub(super) fn matches_host_pattern(pattern: &str, scheme: &str, host: &str) -> bool {
    let p = pattern.trim();
    if p == "<all_urls>" || p == "*://*/*" {
        return matches!(scheme, "http" | "https");
    }
    let Some((pat_scheme, rest)) = p.split_once("://") else {
        return false;
    };
    if pat_scheme != "*" && !pat_scheme.eq_ignore_ascii_case(scheme) {
        return false;
    }
    let pat_host = rest.split('/').next().unwrap_or("").to_ascii_lowercase();
    if pat_host == "*" {
        return true;
    }
    if let Some(sub) = pat_host.strip_prefix("*.") {
        host == sub || host.ends_with(&format!(".{sub}"))
    } else {
        host == pat_host
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_jsonc_with_bom_comments_and_trailing_commas() {
        let raw = "\u{feff}{\n// Line comment\n\"name\": \"Test // not comment\",\n/* block */\n\"version\": \"1.2.3\",\n}";
        let parsed = parse_manifest(raw).unwrap();
        assert_eq!(parsed["name"], "Test // not comment");
        assert_eq!(parsed["version"], "1.2.3");
    }

    #[test]
    fn resolves_locales_and_side_panel_and_commands() {
        let dir = std::env::temp_dir().join(format!("lumen_manifest_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("_locales/en")).unwrap();
        std::fs::write(
            dir.join("_locales/en/messages.json"),
            r#"{"appName":{"message":"Trust Wallet"},"appDesc":{"message":"Crypto wallet"}}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("manifest.json"),
            r#"{
              "manifest_version": 3,
              "name": "__MSG_appName__",
              "description": "__MSG_appDesc__",
              "default_locale": "en",
              "version": "26.48.2",
              "action": { "default_popup": "popup.html" },
              "side_panel": { "default_path": "sidepanel.html" },
              "background": { "service_worker": "bg.js", "type": "module" },
              "permissions": ["tabs", "storage", "sidePanel"],
              "host_permissions": ["https://*.example.com/*"],
              "commands": { "open-panel": { "description": "Open", "suggested_key": { "default": "Alt+W" } } }
            }"#,
        )
        .unwrap();

        let meta = inspect_extension_dir(&dir).unwrap();
        assert_eq!(meta.name, "Trust Wallet");
        assert_eq!(meta.description, "Crypto wallet");
        assert_eq!(meta.popup_page.as_deref(), Some("popup.html"));
        assert_eq!(meta.side_panel_page.as_deref(), Some("sidepanel.html"));
        assert!(meta.background_sw_is_module);
        assert!(meta.grants_host("https://app.example.com/path"));
        assert!(!meta.grants_host("https://evil.org/"));
        assert_eq!(meta.commands.len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn options_and_popup_pages_skip_empty_and_unsafe_entries() {
        let manifest = |json: &str| parse_manifest(json).unwrap();
        let both = manifest(
            r#"{"options_ui":{"page":""},"options_page":"o.html","action":{"default_popup":"/popup.html"}}"#,
        );
        assert_eq!(launch_page(&both), Some("o.html".to_string()));
        assert_eq!(popup_page(&both), Some("popup.html".to_string()));
        assert_eq!(
            launch_page(&manifest("\u{feff}{\"options_page\":\"options..html\"}")),
            Some("options..html".to_string())
        );
        assert_eq!(launch_page(&manifest(r#"{"options_page":"a/../../b.html"}"#)), None);
        assert_eq!(
            launch_page(&manifest(r#"{"options_page":"https://evil.example/phish.html"}"#)),
            None
        );
        assert_eq!(
            popup_page(&manifest(r#"{"action":{"default_popup":"javascript:alert(1)"}}"#)),
            None
        );
        assert_eq!(
            popup_page(&manifest(r#"{"action":{"default_popup":"popup.html?tab=1"}}"#)),
            Some("popup.html?tab=1".to_string())
        );
    }
}
