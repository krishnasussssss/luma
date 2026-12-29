use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/krishnasussssss/luma/releases/latest";
const IST_OFFSET_SECS: u64 = 19_800; // UTC+05:30
const SECS_PER_DAY: u64 = 86_400;
const MIDNIGHT_WINDOW_SECS: u64 = 120; // 12:00:00 AM - 12:01:59 AM IST
const MAX_RELEASE_JSON_BYTES: u64 = 2 * 1024 * 1024;
const MAX_INSTALLER_BYTES: u64 = 128 * 1024 * 1024;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PendingUpdate {
    version: String,
    installer_path: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

fn updates_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Lumen")
        .join("updates")
}

fn pending_manifest_path() -> PathBuf {
    updates_dir().join("pending.json")
}

/// Returns `(ist_day_index, seconds_since_midnight_ist)`.
pub fn ist_day_and_sec(unix_secs: u64) -> (u64, u64) {
    let ist = unix_secs.saturating_add(IST_OFFSET_SECS);
    (ist / SECS_PER_DAY, ist % SECS_PER_DAY)
}

/// True only during the 12:00 AM IST window (`00:00:00` to `00:01:59` IST).
#[cfg(test)]
pub fn is_midnight_ist_window(unix_secs: u64) -> bool {
    ist_day_and_sec(unix_secs).1 < MIDNIGHT_WINDOW_SECS
}

pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?.trim();
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_unreleased_or_demo_version(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }
    lower.contains("demo")
        || lower.contains("unreleased")
        || lower.contains("-alpha")
        || lower.contains("-beta")
        || lower.contains("-rc")
        || lower.contains("-dev")
        || lower.contains("-pre")
        || lower.contains("-nightly")
        || lower.contains("-canary")
        || lower.contains("+dev")
}

/// Formats a version for display: `unreleased V1.0.0 beta` / `unreleased V0.x.xx` for
/// unreleased/demo builds, and `V1.0.0 beta` / `V0.x.xx` for official releases.
pub fn display_version(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let without_meta = trimmed.split('+').next().unwrap_or(trimmed).trim();
    let (core, tag) = match without_meta.split_once('-') {
        Some((c, rest)) => (c.trim(), rest.trim()),
        None => (without_meta, ""),
    };
    let clean_tag: Vec<&str> = tag
        .split(['-', '.', '_'])
        .filter(|part| {
            let p = part.trim();
            !p.is_empty() && !p.eq_ignore_ascii_case("unreleased")
        })
        .collect();
    let formatted = if clean_tag.is_empty() {
        format!("V{core}")
    } else {
        format!("V{core} {}", clean_tag.join(" "))
    };
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.contains("unreleased") || lower.contains("demo") {
        format!("unreleased {formatted}")
    } else {
        formatted
    }
}

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    if is_unreleased_or_demo_version(latest) || is_unreleased_or_demo_version(current) {
        return false;
    }
    match (parse_semver(latest), parse_semver(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn build_http_agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let config = ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(60)))
        .build();
    ureq::Agent::new_with_config(config)
}

fn is_trusted_release_download_url(raw: &str) -> bool {
    let Ok(url) = url::Url::parse(raw.trim()) else {
        return false;
    };
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    url.host_str().is_some_and(|host| {
        let h = host.to_ascii_lowercase();
        h == "github.com" || h.ends_with(".github.com") || h.ends_with(".githubusercontent.com")
    })
}

fn sanitize_tag_filename(tag: &str) -> String {
    let cleaned: String = tag
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "latest".to_string()
    } else {
        cleaned
    }
}

fn is_staged_installer_in_dir(dir: &Path, candidate: &Path) -> bool {
    if !candidate.is_file() {
        return false;
    }
    let is_exe = candidate
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    if !is_exe {
        return false;
    }
    let (Ok(canon_dir), Ok(canon_cand)) = (dir.canonicalize(), candidate.canonicalize()) else {
        return false;
    };
    canon_cand.parent() == Some(canon_dir.as_path())
}

fn write_bounded_installer(reader: impl Read, part_path: &Path, limit: u64) -> Result<(), String> {
    let write_res = (|| -> Result<(), String> {
        let mut out = std::fs::File::create(part_path)
            .map_err(|e| format!("Create update file failed: {e}"))?;
        let mut limited = reader.take(limit + 1);
        let mut total = 0u64;
        let mut first_two = [0u8; 2];
        let mut magic_len = 0usize;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = limited
                .read(&mut buf)
                .map_err(|e| format!("Read update file failed: {e}"))?;
            if n == 0 {
                break;
            }
            if magic_len < 2 {
                let take = (2 - magic_len).min(n);
                first_two[magic_len..magic_len + take].copy_from_slice(&buf[..take]);
                magic_len += take;
            }
            total = total.saturating_add(n as u64);
            if total > limit {
                return Err("Installer payload exceeds maximum allowed size".to_string());
            }
            std::io::Write::write_all(&mut out, &buf[..n])
                .map_err(|e| format!("Write update file failed: {e}"))?;
        }
        if magic_len < 2 || &first_two != b"MZ" {
            return Err("Downloaded installer is not a valid Windows executable".to_string());
        }
        Ok(())
    })();
    if write_res.is_err() {
        let _ = std::fs::remove_file(part_path);
    }
    write_res
}

fn cleanup_stale_updates() {
    let dir = updates_dir();
    let pending_file = pending_manifest_path();
    if let Ok(raw) = std::fs::read_to_string(&pending_file)
        && let Ok(p) = serde_json::from_str::<PendingUpdate>(&raw)
        && is_newer_version(&p.version, CURRENT_VERSION)
        && is_staged_installer_in_dir(&dir, Path::new(&p.installer_path))
    {
        return;
    }
    let _ = std::fs::remove_file(&pending_file);
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.filter_map(Result::ok) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Checks GitHub Releases API once, stages `LumenSetup.exe` if a newer version exists,
/// and returns `Ok(Some(tag_name))` when ready for restart.
pub fn check_and_stage_update() -> Result<Option<String>, String> {
    if !cfg!(target_os = "windows") {
        return Ok(None);
    }
    if is_unreleased_or_demo_version(CURRENT_VERSION) {
        return Ok(None);
    }
    let agent = build_http_agent();
    let mut resp = agent
        .get(GITHUB_LATEST_RELEASE_URL)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "Lumen-Browser")
        .call()
        .map_err(|e| format!("GitHub release check failed: {e}"))?;

    let raw_body = resp
        .body_mut()
        .with_config()
        .limit(MAX_RELEASE_JSON_BYTES)
        .read_to_string()
        .map_err(|e| format!("GitHub release read failed: {e}"))?;
    let release: GithubRelease = serde_json::from_str(&raw_body)
        .map_err(|e| format!("Invalid GitHub release JSON: {e}"))?;

    if release.draft || release.prerelease || is_unreleased_or_demo_version(&release.tag_name) {
        return Ok(None);
    }
    if !is_newer_version(&release.tag_name, CURRENT_VERSION) {
        return Ok(None);
    }

    let asset = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("LumenSetup.exe"))
        .or_else(|| {
            release
                .assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
        })
        .ok_or_else(|| "Latest release has no Windows installer asset".to_string())?;

    if !is_trusted_release_download_url(&asset.browser_download_url) {
        return Err("Untrusted release download host rejected".to_string());
    }

    let dir = updates_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Updates dir error: {e}"))?;

    let tag_slug = sanitize_tag_filename(&release.tag_name);
    let final_path = dir.join(format!("LumenSetup-{tag_slug}.exe"));
    if !final_path.is_file() {
        let part_path = dir.join(format!("LumenSetup-{tag_slug}.exe.part"));
        let mut dl_resp = agent
            .get(&asset.browser_download_url)
            .header("User-Agent", "Lumen-Browser")
            .call()
            .map_err(|e| format!("Installer download failed: {e}"))?;

        write_bounded_installer(dl_resp.body_mut().as_reader(), &part_path, MAX_INSTALLER_BYTES)?;
        if final_path.exists() {
            let _ = std::fs::remove_file(&final_path);
        }
        if let Err(e) = std::fs::rename(&part_path, &final_path) {
            let _ = std::fs::remove_file(&part_path);
            return Err(format!("Finalize update file failed: {e}"));
        }
    }

    let manifest = PendingUpdate {
        version: release.tag_name.clone(),
        installer_path: final_path.to_string_lossy().to_string(),
    };
    let bytes = serde_json::to_vec(&manifest).map_err(|e| format!("Manifest JSON error: {e}"))?;
    std::fs::write(pending_manifest_path(), bytes)
        .map_err(|e| format!("Write pending manifest failed: {e}"))?;

    Ok(Some(release.tag_name))
}

/// Launches any staged update if it is newer than `CURRENT_VERSION`, returning `true`
/// when the caller should exit immediately so the installer can swap binaries.
pub fn consume_pending_update_and_launch(relaunch: bool) -> bool {
    let pending_file = pending_manifest_path();
    let Ok(raw) = std::fs::read_to_string(&pending_file) else {
        cleanup_stale_updates();
        return false;
    };
    let Ok(pending) = serde_json::from_str::<PendingUpdate>(&raw) else {
        let _ = std::fs::remove_file(&pending_file);
        return false;
    };
    if !is_newer_version(&pending.version, CURRENT_VERSION) {
        cleanup_stale_updates();
        return false;
    }
    let installer = Path::new(&pending.installer_path);
    if !is_staged_installer_in_dir(&updates_dir(), installer) {
        let _ = std::fs::remove_file(&pending_file);
        return false;
    }

    // Consume pending manifest first so an installer failure cannot loop infinitely.
    let _ = std::fs::remove_file(&pending_file);

    let mut cmd = Command::new(installer);
    cmd.arg("--silent");
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent() {
            cmd.arg(format!("--dir={}", dir.display()));
        }
    if relaunch {
        cmd.arg("--relaunch");
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn().is_ok()
}

/// Spawns a lightweight background scheduler that checks GitHub only at 12:00 AM IST.
pub fn spawn_update_scheduler<F>(on_update_ready: F)
where
    F: Fn(String) + Send + 'static,
{
    if is_unreleased_or_demo_version(CURRENT_VERSION) {
        return;
    }
    std::thread::spawn(move || {
        let mut last_checked_day: Option<u64> = None;
        loop {
            std::thread::sleep(Duration::from_secs(25));
            let now = now_unix_secs();
            let (day, sec) = ist_day_and_sec(now);
            if sec < MIDNIGHT_WINDOW_SECS && last_checked_day != Some(day) {
                last_checked_day = Some(day);
                match check_and_stage_update() {
                    Ok(Some(version)) => on_update_ready(version),
                    Ok(None) => {}
                    Err(err) => eprintln!("[Lumen updater] {err}"),
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ist_midnight_corresponds_to_18_30_utc() {
        // 2026-12-07T18:30:00Z == 2026-12-08T00:00:00 IST
        let utc_1830: u64 = 1_796_668_200;
        let (day_before, sec_before) = ist_day_and_sec(utc_1830 - 1);
        let (day_at, sec_at) = ist_day_and_sec(utc_1830);
        assert_eq!(sec_before, SECS_PER_DAY - 1);
        assert_eq!(sec_at, 0);
        assert_eq!(day_at, day_before + 1);
        assert!(!is_midnight_ist_window(utc_1830 - 1));
        assert!(is_midnight_ist_window(utc_1830));
        assert!(is_midnight_ist_window(utc_1830 + 60));
        assert!(!is_midnight_ist_window(utc_1830 + 120));
    }

    #[test]
    fn compares_release_semver_tags_correctly() {
        assert!(is_newer_version("v0.3.2", "0.3.1"));
        assert!(is_newer_version("0.4.0", "v0.3.1"));
        assert!(is_newer_version("v1.0.0", "0.9.9"));
        assert!(!is_newer_version("v0.3.1", "0.3.1"));
        assert!(!is_newer_version("v0.3.0", "0.3.1"));
    }

    #[test]
    fn enforces_https_github_host_for_release_assets() {
        assert!(is_trusted_release_download_url(
            "https://github.com/krishnasussssss/luma/releases/download/v0.3.3/LumenSetup.exe"
        ));
        assert!(is_trusted_release_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset/123/LumenSetup.exe"
        ));
        assert!(!is_trusted_release_download_url(
            "http://github.com/krishnasussssss/luma/releases/download/v0.3.3/LumenSetup.exe"
        ));
        assert!(!is_trusted_release_download_url(
            "https://evil.example/LumenSetup.exe"
        ));
        assert!(!is_trusted_release_download_url(
            "https://user@github.com/evil/LumenSetup.exe"
        ));
    }

    #[test]
    fn exempts_demo_and_unreleased_versions_from_auto_update() {
        assert!(is_unreleased_or_demo_version("v0.4.0-demo"));
        assert!(is_unreleased_or_demo_version("0.4.0-alpha.1"));
        assert!(is_unreleased_or_demo_version("v0.4.0-rc1"));
        assert!(is_unreleased_or_demo_version("v0.4.0-unreleased"));
        assert!(!is_unreleased_or_demo_version("v0.3.5"));

        assert!(!is_newer_version("v0.4.0-demo", "0.3.5"));
        assert!(!is_newer_version("v0.4.0-beta.2", "0.3.5"));
        assert!(!is_newer_version("v0.5.0", "0.4.0-demo"));
        assert!(is_newer_version("v0.3.6", "0.3.5"));
    }

    #[test]
    fn formats_display_version_for_unreleased_and_official() {
        assert_eq!(display_version("1.0.0-beta.unreleased"), "unreleased V1.0.0 beta");
        assert_eq!(display_version("1.0.0-beta"), "V1.0.0 beta");
        assert_eq!(display_version("0.3.13-unreleased"), "unreleased V0.3.13");
        assert_eq!(display_version("v0.3.13-unreleased"), "unreleased V0.3.13");
        assert_eq!(display_version("1.0.0"), "V1.0.0");
        assert_eq!(display_version("0.3.13"), "V0.3.13");
        assert_eq!(display_version("v0.3.13"), "V0.3.13");
    }

    #[test]
    fn staged_installer_must_reside_inside_updates_dir_and_be_bounded_pe() {
        let base = std::env::temp_dir().join(format!("lumen_upd_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let upd_dir = base.join("updates");
        let other_dir = base.join("other");
        std::fs::create_dir_all(&upd_dir).unwrap();
        std::fs::create_dir_all(&other_dir).unwrap();

        let good = upd_dir.join("LumenSetup-v1.0.0.exe");
        let evil_ext = upd_dir.join("LumenSetup-v1.0.0.bat");
        let outside = other_dir.join("evil.exe");
        std::fs::write(&good, b"MZ").unwrap();
        std::fs::write(&evil_ext, b"calc").unwrap();
        std::fs::write(&outside, b"MZ").unwrap();

        assert!(is_staged_installer_in_dir(&upd_dir, &good));
        assert!(!is_staged_installer_in_dir(&upd_dir, &evil_ext));
        assert!(!is_staged_installer_in_dir(&upd_dir, &outside));
        assert!(!is_staged_installer_in_dir(
            &upd_dir,
            &upd_dir.join("..").join("other").join("evil.exe")
        ));

        let part = upd_dir.join("test.part");
        assert!(write_bounded_installer(&b"MZpayload"[..], &part, 16).is_ok());
        assert!(write_bounded_installer(&b"<html>nope"[..], &part, 64).is_err());
        assert!(!part.exists());
        assert!(write_bounded_installer(&b"MZ0123456789abcdef"[..], &part, 8).is_err());
        assert!(!part.exists());

        let _ = std::fs::remove_dir_all(&base);
    }
}
