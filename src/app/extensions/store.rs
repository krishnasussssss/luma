//! Edge Add-ons / Chrome Web Store integration, local `.crx` / `.zip` unpacking,
//! and resolving launch pages for installed extensions.

use super::crx::{crx3_first_key, crx3_public_key, unpack_crx_zip_to_dir};
use super::manifest::{is_crx_id_segment, parse_manifest};
use std::io::Read;
use std::path::Path;
use std::time::Duration;
use url::Url;

pub(super) const MAX_PACKAGE_BYTES: u64 = 64 * 1024 * 1024;
/// Used when the installed WebView2 version cannot be read.
const FALLBACK_VERSION: &str = "131.0.0.0";

fn browser_version(runtime: Option<String>) -> String {
    runtime
        .and_then(|v| v.split_whitespace().next().map(str::to_string))
        .filter(|v| v.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
        .unwrap_or_else(|| FALLBACK_VERSION.to_string())
}

fn user_agent(version: &str) -> String {
    format!(
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{version} Safari/537.36 Edg/{version}"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Store {
    Edge,
    Chrome,
}

/// Reads an extension ID from a bare 32-char ID or a store detail page URL.
pub(super) fn extract_edge_extension_id(raw: &str) -> Option<(String, Store)> {
    let trimmed = raw.trim();
    if is_crx_id_segment(trimmed) {
        return Some((trimmed.to_ascii_lowercase(), Store::Edge));
    }
    let parsed = Url::parse(trimmed).ok()?;
    if parsed.scheme() != "https"
        || parsed.port().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    let segments: Vec<&str> = parsed.path_segments()?.collect();
    let store = match parsed.host_str()?.to_ascii_lowercase().as_str() {
        "microsoftedge.microsoft.com" => Store::Edge,
        "chromewebstore.google.com" => Store::Chrome,
        "chrome.google.com" if segments.first() == Some(&"webstore") => Store::Chrome,
        _ => return None,
    };
    let after = &segments[segments.iter().position(|s| *s == "detail")? + 1..];
    [after.get(1), after.first()]
        .into_iter()
        .flatten()
        .find(|segment| is_crx_id_segment(segment))
        .map(|id| (id.to_ascii_lowercase(), store))
}

fn add_manifest_key(dir: &Path, public_key: &[u8]) -> Result<(), String> {
    let path = dir.join("manifest.json");
    let raw =
        std::fs::read_to_string(&path).map_err(|e| format!("Reading manifest failed: {e}"))?;
    let Some(mut manifest) = parse_manifest(&raw) else {
        return Ok(());
    };
    let Some(fields) = manifest.as_object_mut() else {
        return Err("manifest.json is not a JSON object".to_string());
    };
    fields.insert(
        "key".to_string(),
        crate::adblock_resources::encode_base64(public_key).into(),
    );
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    std::fs::write(&path, bytes).map_err(|e| format!("Writing manifest failed: {e}"))
}

fn build_store_agent() -> ureq::Agent {
    let tls_config = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls_config)
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(300)))
        .build()
        .into()
}

fn fetch_crx_bytes(agent: &ureq::Agent, url: &str, version: &str) -> Result<Vec<u8>, String> {
    let mut resp = agent
        .get(url)
        .header("User-Agent", user_agent(version))
        .call()
        .map_err(|e| format!("Store download failed: {e}"))?;
    read_package(resp.body_mut().as_reader(), MAX_PACKAGE_BYTES)
}

fn read_package(reader: impl Read, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("CRX read failed: {e}"))?;
    if bytes.len() as u64 > limit {
        return Err(format!(
            "Extension package is larger than {} MB",
            limit / (1024 * 1024)
        ));
    }
    if !bytes.starts_with(b"Cr24") && !bytes.starts_with(b"PK\x03\x04") {
        return Err("Store returned an invalid extension package".to_string());
    }
    Ok(bytes)
}

/// Unpacks local `.crx` or `.zip` bytes into `dest`, validates `manifest.json`, and preserves CRX3 key.
pub(super) fn unpack_package_bytes(bytes: &[u8], dest: &Path) -> Result<Option<String>, String> {
    unpack_crx_zip_to_dir(bytes, dest)?;
    if !dest.join("manifest.json").is_file() {
        return Err("Package does not contain manifest.json".to_string());
    }
    if bytes.starts_with(b"Cr24")
        && bytes.get(4..8) == Some(&3u32.to_le_bytes())
        && let Some((ext_id, key)) = crx3_first_key(bytes)
    {
        add_manifest_key(dest, key)?;
        return Ok(Some(ext_id));
    }
    Ok(None)
}

/// Reads and unpacks a local `.crx` / `.zip` file into `dest`.
pub(super) fn unpack_package_file(src: &Path, dest: &Path) -> Result<(), String> {
    let file =
        std::fs::File::open(src).map_err(|e| format!("Cannot open package file: {e}"))?;
    let bytes = read_package(file, MAX_PACKAGE_BYTES)?;
    unpack_package_bytes(&bytes, dest)?;
    Ok(())
}

pub(super) fn download_and_unpack_edge_crx(
    ext_id: &str,
    store: Store,
    dest: &Path,
) -> Result<(), String> {
    let version = browser_version(wry::webview_version().ok());
    let edge_url = format!(
        "https://edge.microsoft.com/extensionwebstorebase/v1/crx?response=redirect&prod=edgecrx&prodchannel=&x=id%3D{ext_id}%26installsource%3Dondemand%26uc"
    );
    let cws_url = format!(
        "https://clients2.google.com/service/update2/crx?response=redirect&prodversion={version}&os=win&arch=x64&os_arch=x86_64&nacl_arch=x86-64&acceptformat=crx2,crx3&x=id%3D{ext_id}%26uc"
    );
    let agent = build_store_agent();
    let edge = ("Edge Add-ons", edge_url);
    let chrome = ("Chrome Web Store", cws_url);
    let sources = match store {
        Store::Edge => [edge, chrome],
        Store::Chrome => [chrome, edge],
    };
    let mut bytes = None;
    let mut errors = Vec::new();
    for (name, url) in sources {
        match fetch_crx_bytes(&agent, &url, &version) {
            Ok(b) => {
                bytes = Some(b);
                break;
            }
            Err(err) => errors.push(format!("{name}: {err}")),
        }
    }
    let bytes = bytes.ok_or_else(|| errors.join("; "))?;

    unpack_crx_zip_to_dir(&bytes, dest)?;
    if !dest.join("manifest.json").is_file() {
        return Err("Downloaded package did not contain manifest.json".to_string());
    }
    if bytes.starts_with(b"Cr24") && bytes.get(4..8) == Some(&3u32.to_le_bytes()) {
        let Some(key) = crx3_public_key(&bytes, ext_id) else {
            return Err("Extension package ID does not match requested store ID".to_string());
        };
        add_manifest_key(dest, key)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "cjpalhdlnbpafiamejdnhcphjbkeiagm";

    fn parsed(url: &str) -> Option<(String, Store)> {
        extract_edge_extension_id(url)
    }

    #[test]
    fn extracts_edge_extension_id_from_url_or_bare_id() {
        assert_eq!(parsed(ID), Some((ID.to_string(), Store::Edge)));
        assert_eq!(
            parsed(
                "https://microsoftedge.microsoft.com/addons/detail/ublock-origin/ODFAFEPNKMBHCCPBEJGMIEHPCHACAEAK?hl=en-US"
            ),
            Some(("odfafepnkmbhccpbejgmiehpchacaeak".to_string(), Store::Edge))
        );
        assert_eq!(
            parsed("https://evil.example/detail/x/cjpalhdlnbpafiamejdnhcphjbkeiagm"),
            None
        );
        assert_eq!(parsed("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"), None);
    }

    #[test]
    fn accepts_chrome_store_layouts_including_the_old_address() {
        let chrome = Some((ID.to_string(), Store::Chrome));
        for url in [
            format!("https://chromewebstore.google.com/detail/ublock-origin/{ID}"),
            format!("https://chromewebstore.google.com/detail/{ID}"),
            format!("https://chromewebstore.google.com/detail/ublock-origin/{ID}/reviews"),
            format!("https://chrome.google.com/webstore/detail/ublock-origin/{ID}"),
        ] {
            assert_eq!(parsed(&url), chrome, "{url}");
        }
    }

    #[test]
    fn a_slug_that_looks_like_an_id_is_not_taken_as_one() {
        let url = format!(
            "https://chromewebstore.google.com/detail/abcdefghijklmnopabcdefghijklmnop/{ID}"
        );
        assert_eq!(parsed(&url), Some((ID.to_string(), Store::Chrome)));
    }

    #[test]
    fn rejects_non_https_and_userinfo_store_urls() {
        assert_eq!(
            parsed("http://chromewebstore.google.com/detail/ublock-origin/cjpalhdlnbpafiamejdnhcphjbkeiagm"),
            None
        );
        assert_eq!(
            parsed("https://user@chromewebstore.google.com/detail/ublock-origin/cjpalhdlnbpafiamejdnhcphjbkeiagm"),
            None
        );
        assert_eq!(
            parsed("https://chromewebstore.google.com:8443/detail/ublock-origin/cjpalhdlnbpafiamejdnhcphjbkeiagm"),
            None
        );
    }

    #[test]
    fn asks_the_stores_for_the_installed_runtime_version() {
        assert_eq!(
            browser_version(Some("140.0.3485.66".into())),
            "140.0.3485.66"
        );
        assert_eq!(
            browser_version(Some("141.0.1.0 canary".into())),
            "141.0.1.0"
        );
        assert_eq!(browser_version(Some("1&x=y".into())), FALLBACK_VERSION);
        assert_eq!(browser_version(None), FALLBACK_VERSION);
    }

    #[test]
    fn rejects_oversized_and_non_package_downloads() {
        assert!(read_package(&b"PK\x03\x04rest"[..], 8).is_ok());
        assert!(
            read_package(&b"PK\x03\x04rest!"[..], 8)
                .unwrap_err()
                .contains("larger")
        );
        assert!(read_package(&b"<html>PK\x03\x04"[..], 64).is_err());
    }
}
