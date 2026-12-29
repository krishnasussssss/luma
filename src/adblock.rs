use crate::adblock_resources::known_resources;
use adblock::Engine;
use adblock::cosmetic_filter_cache::{ProceduralOrActionFilter, UrlSpecificResources};
use adblock::filters::cosmetic::{CosmeticFilterAction, CosmeticFilterOperator};
use adblock::lists::{FilterFormat, FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::resources::PermissionMask;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use url::Url;

pub struct FilterListMeta {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub refresh_secs: u64,
    pub license: &'static str,
}

pub const FILTER_LISTS: &[FilterListMeta] = &[
    FilterListMeta {
        id: "easylist",
        name: "EasyList",
        url: "https://easylist.to/easylist/easylist.txt",
        refresh_secs: 24 * 3600,
        license: "GPLv3 / CC BY-SA 3.0",
    },
    FilterListMeta {
        id: "easyprivacy",
        name: "EasyPrivacy",
        url: "https://easylist.to/easylist/easyprivacy.txt",
        refresh_secs: 24 * 3600,
        license: "GPLv3 / CC BY-SA 3.0",
    },
    FilterListMeta {
        id: "ublock-filters",
        name: "uBlock Origin Filters",
        url: "https://ublockorigin.github.io/uAssets/filters/filters.min.txt",
        refresh_secs: 24 * 3600,
        license: "GPLv3",
    },
    FilterListMeta {
        id: "ublock-quick-fixes",
        name: "uBlock Origin Quick Fixes",
        url: "https://ublockorigin.github.io/uAssets/filters/quick-fixes.txt",
        refresh_secs: 4 * 3600,
        license: "GPLv3",
    },
];

// Deterministic local test rules used exclusively by the built-in `lumen://localhost/adblock-test` page.
const LOCAL_TEST_RULES: &str = "\
||ads.lumen-adtest.invalid^\n\
lumen.localhost##.lumen-test-cosmetic\n\
lumen.localhost##+js(set-constant, __lumenScriptletTest, blocked)\n";

const BUILTIN_YOUTUBE_AD_RULES: &str = "\
||doubleclick.net^\n\
||googlesyndication.com^\n\
||googleadservices.com^\n\
||youtube.com/pagead/*\n\
||youtube.com/api/stats/ads*\n\
||youtube.com/ptracking*\n\
||youtube.com/get_midroll_*\n\
||youtube.com/youtubei/v1/player/ad_break*\n";

fn starts_with_ignore_ascii_case(haystack: &str, prefix: &str) -> bool {
    haystack.len() >= prefix.len()
        && haystack.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let nb = needle.as_bytes();
    if nb.is_empty() {
        return true;
    }
    haystack
        .as_bytes()
        .windows(nb.len())
        .any(|w| w.eq_ignore_ascii_case(nb))
}

fn domain_matches(host: &str, domain: &str) -> bool {
    if host.is_empty() || domain.is_empty() {
        return false;
    }
    host.eq_ignore_ascii_case(domain)
        || (host.len() > domain.len()
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.'
            && host.as_bytes()[host.len() - domain.len()..].eq_ignore_ascii_case(domain.as_bytes()))
}

fn is_google_mail_or_auth_context(page_host: &str, req_host: &str) -> bool {
    let is_gmail_page = domain_matches(page_host, "mail.google.com")
        || page_host.eq_ignore_ascii_case("gmail.com")
        || page_host.eq_ignore_ascii_case("accounts.google.com");
    if !is_gmail_page {
        return false;
    }
    domain_matches(req_host, "mail.google.com")
        || req_host.eq_ignore_ascii_case("gmail.com")
        || req_host.eq_ignore_ascii_case("accounts.google.com")
        || req_host.eq_ignore_ascii_case("accounts.youtube.com")
        || req_host.eq_ignore_ascii_case("apis.google.com")
        || req_host.eq_ignore_ascii_case("ogs.google.com")
        || req_host.eq_ignore_ascii_case("contacts.google.com")
        || req_host.eq_ignore_ascii_case("clients6.google.com")
        || req_host.eq_ignore_ascii_case("ssl.gstatic.com")
        || req_host.eq_ignore_ascii_case("fonts.gstatic.com")
        || req_host.eq_ignore_ascii_case("www.gstatic.com")
        || domain_matches(req_host, "googleusercontent.com")
}

fn is_youtube_ad_request(req_host: &str, url: &str) -> bool {
    if domain_matches(req_host, "doubleclick.net")
        || domain_matches(req_host, "googlesyndication.com")
        || domain_matches(req_host, "googleadservices.com")
    {
        return true;
    }
    if crate::youtube::is_youtube_host(req_host) {
        return contains_ignore_ascii_case(url, "/pagead/")
            || contains_ignore_ascii_case(url, "/api/stats/ads")
            || contains_ignore_ascii_case(url, "/ptracking")
            || contains_ignore_ascii_case(url, "/get_midroll_")
            || contains_ignore_ascii_case(url, "/youtubei/v1/player/ad_break")
            || contains_ignore_ascii_case(url, "/youtubei/v1/ad_break");
    }
    false
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedAdblockState {
    pub global_enabled: bool,
    pub disabled_hosts: HashSet<String>,
    pub list_updated_at: HashMap<String, u64>,
    pub last_error: Option<String>,
}

impl Default for PersistedAdblockState {
    fn default() -> Self {
        Self {
            global_enabled: true,
            disabled_hosts: HashSet::new(),
            list_updated_at: HashMap::new(),
            last_error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AdblockStatus {
    pub global_enabled: bool,
    pub engine_ready: bool,
    pub updating: bool,
    pub last_updated_secs: Option<u64>,
    pub last_error: Option<String>,
    pub loaded_lists: usize,
    pub disabled_hosts: HashSet<String>,
    pub custom_rules: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkDecision {
    Allow,
    Block,
    Redirect { data_url: String },
}

const MAX_DECISION_CACHE_ENTRIES: usize = 4_096;
const EST_KB_PER_BLOCKED_REQ: u64 = 18;

type DecisionCache = Arc<RwLock<HashMap<u128, NetworkDecision>>>;

fn decision_cache_key(page_host: &str, req_host: &str, request_type: &str) -> u128 {
    let mut h1: u64 = 0xcbf29ce484222325;
    let mut h2: u64 = 0x9e3779b97f4a7c15;
    let mut feed = |bytes: &[u8], lowercase: bool| {
        for &raw in bytes {
            let b = if lowercase {
                raw.to_ascii_lowercase()
            } else {
                raw
            };
            h1 ^= b as u64;
            h1 = h1.wrapping_mul(0x100000001b3);
            h2 = h2.wrapping_mul(0x9e3779b185ebca87) ^ (b as u64);
        }
        h1 ^= 0xff;
        h1 = h1.wrapping_mul(0x100000001b3);
        h2 = h2.wrapping_mul(0x9e3779b185ebca87) ^ 0xff;
    };
    feed(page_host.as_bytes(), true);
    feed(req_host.as_bytes(), false);
    feed(request_type.as_bytes(), false);
    ((h1 as u128) << 64) | (h2 as u128)
}

pub struct AdblockService {
    base_dir: PathBuf,
    engine: Arc<RwLock<Arc<Engine>>>,
    state: Arc<RwLock<PersistedAdblockState>>,
    rebuild_lock: Arc<Mutex<()>>,
    engine_ready: Arc<AtomicBool>,
    updating: Arc<AtomicBool>,
    loaded_lists: Arc<RwLock<usize>>,
    custom_rules: Arc<RwLock<String>>,
    decision_cache: DecisionCache,
    blocked_total: Arc<AtomicU64>,
}

impl AdblockService {
    pub fn new(base_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(base_dir.join("lists"));
        let custom_path = base_dir.join("custom_rules.txt");
        ensure_custom_rules_file(&custom_path);
        let custom_rules = fs::read_to_string(&custom_path).unwrap_or_default();

        let persisted = load_state(&base_dir.join("state.json")).unwrap_or_default();

        let mut initial_engine = Engine::new_with_list_text(LOCAL_TEST_RULES);
        initial_engine.use_resources(known_resources());

        Self {
            base_dir,
            engine: Arc::new(RwLock::new(Arc::new(initial_engine))),
            state: Arc::new(RwLock::new(persisted)),
            rebuild_lock: Arc::new(Mutex::new(())),
            engine_ready: Arc::new(AtomicBool::new(false)),
            updating: Arc::new(AtomicBool::new(false)),
            loaded_lists: Arc::new(RwLock::new(0)),
            custom_rules: Arc::new(RwLock::new(custom_rules)),
            decision_cache: Arc::new(RwLock::new(HashMap::new())),
            blocked_total: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn stats(&self) -> (u64, u64) {
        let blocked = self.blocked_total.load(Ordering::Relaxed);
        (blocked, blocked.saturating_mul(EST_KB_PER_BLOCKED_REQ))
    }

    fn clear_decision_cache(&self) {
        if let Ok(mut c) = self.decision_cache.write() {
            c.clear();
        }
    }

    /// Loads cached serialized engine off the UI thread, then refreshes stale/missing lists over HTTPS.
    pub fn start_background_tasks(&self, on_change: Arc<dyn Fn() + Send + Sync>) {
        let base_dir = self.base_dir.clone();
        let engine_lock = Arc::clone(&self.engine);
        let state_lock = Arc::clone(&self.state);
        let rebuild_lock = Arc::clone(&self.rebuild_lock);
        let ready_flag = Arc::clone(&self.engine_ready);
        let updating_flag = Arc::clone(&self.updating);
        let loaded_lock = Arc::clone(&self.loaded_lists);
        let cache_lock = Arc::clone(&self.decision_cache);
        let cb = Arc::clone(&on_change);

        std::thread::spawn(move || {
            let cache_path = base_dir.join("engine.dat");
            if let Ok(bytes) = fs::read(&cache_path) {
                let mut cached = Engine::default();
                if cached.deserialize(&bytes).is_ok() {
                    cached.use_resources(known_resources());
                    if let Ok(mut w) = engine_lock.write() {
                        *w = Arc::new(cached);
                    }
                    if let Ok(mut dc) = cache_lock.write() {
                        dc.clear();
                    }
                    let count = count_existing_lists(&base_dir);
                    if let Ok(mut lc) = loaded_lock.write() {
                        *lc = count;
                    }
                    ready_flag.store(true, Ordering::Release);
                    cb();
                }
            }

            // Defer network list freshness check so cold-start first paint stays instant.
            std::thread::sleep(Duration::from_secs(3));

            let mut had_err = run_refresh(
                &base_dir,
                &engine_lock,
                &state_lock,
                &rebuild_lock,
                &ready_flag,
                &updating_flag,
                &loaded_lock,
                &cache_lock,
                false,
                &cb,
            );

            // Retry after 60s when starting offline / failing; otherwise poll hourly.
            loop {
                let wait_secs = if had_err { 60 } else { 3600 };
                std::thread::sleep(Duration::from_secs(wait_secs));
                had_err = run_refresh(
                    &base_dir,
                    &engine_lock,
                    &state_lock,
                    &rebuild_lock,
                    &ready_flag,
                    &updating_flag,
                    &loaded_lock,
                    &cache_lock,
                    false,
                    &cb,
                );
            }
        });
    }

    pub fn trigger_update_now(&self, on_change: Arc<dyn Fn() + Send + Sync>) {
        let base_dir = self.base_dir.clone();
        let engine_lock = Arc::clone(&self.engine);
        let state_lock = Arc::clone(&self.state);
        let rebuild_lock = Arc::clone(&self.rebuild_lock);
        let ready_flag = Arc::clone(&self.engine_ready);
        let updating_flag = Arc::clone(&self.updating);
        let loaded_lock = Arc::clone(&self.loaded_lists);
        let cache_lock = Arc::clone(&self.decision_cache);

        std::thread::spawn(move || {
            run_refresh(
                &base_dir,
                &engine_lock,
                &state_lock,
                &rebuild_lock,
                &ready_flag,
                &updating_flag,
                &loaded_lock,
                &cache_lock,
                true,
                &on_change,
            );
        });
    }

    pub fn save_custom_rules(&self, rules_text: String, on_change: Arc<dyn Fn() + Send + Sync>) {
        let custom_path = self.base_dir.join("custom_rules.txt");
        if let Err(err) = write_atomic(&custom_path, rules_text.as_bytes()) {
            eprintln!("[Lumen Adblock] Failed saving custom rules: {err}");
            return;
        }
        if let Ok(mut cr) = self.custom_rules.write() {
            *cr = rules_text;
        }
        let base_dir = self.base_dir.clone();
        let engine_lock = Arc::clone(&self.engine);
        let rebuild_lock = Arc::clone(&self.rebuild_lock);
        let ready_flag = Arc::clone(&self.engine_ready);
        let loaded_lock = Arc::clone(&self.loaded_lists);
        let cache_lock = Arc::clone(&self.decision_cache);

        std::thread::spawn(move || {
            rebuild_and_cache_engine(
                &base_dir,
                &engine_lock,
                &rebuild_lock,
                &ready_flag,
                &loaded_lock,
                &cache_lock,
            );
            on_change();
        });
    }

    pub fn set_global_enabled(&self, enabled: bool) {
        if let Ok(mut st) = self.state.write() {
            st.global_enabled = enabled;
            let _ = save_state(&self.base_dir.join("state.json"), &st);
        }
        self.clear_decision_cache();
    }

    pub fn set_site_enabled(&self, host: &str, enabled: bool) {
        let normalized = normalize_host(host);
        if normalized.is_empty() {
            return;
        }
        if let Ok(mut st) = self.state.write() {
            if enabled {
                st.disabled_hosts.remove(&normalized);
            } else {
                st.disabled_hosts.insert(normalized);
            }
            let _ = save_state(&self.base_dir.join("state.json"), &st);
        }
        self.clear_decision_cache();
    }

    pub fn is_enabled_for_host(&self, host: &str) -> bool {
        let Ok(st) = self.state.read() else {
            return true;
        };
        if !st.global_enabled {
            return false;
        }
        if st.disabled_hosts.is_empty() || host.trim().is_empty() {
            return true;
        }
        let normalized = normalize_host(host);
        if normalized.is_empty() {
            return true;
        }
        let mut cur: &str = &normalized;
        loop {
            if st.disabled_hosts.contains(cur) {
                return false;
            }
            let Some((_, rest)) = cur.split_once('.') else {
                break;
            };
            cur = rest;
        }
        true
    }

    pub fn status(&self) -> AdblockStatus {
        let st = self.state.read().map(|s| s.clone()).unwrap_or_default();
        let last_updated_secs = st.list_updated_at.values().copied().max();
        let loaded_lists = self.loaded_lists.read().map(|n| *n).unwrap_or(0);
        let custom_rules = self
            .custom_rules
            .read()
            .map(|s| s.clone())
            .unwrap_or_default();

        AdblockStatus {
            global_enabled: st.global_enabled,
            engine_ready: self.engine_ready.load(Ordering::Acquire),
            updating: self.updating.load(Ordering::Acquire),
            last_updated_secs,
            last_error: st.last_error,
            loaded_lists,
            disabled_hosts: st.disabled_hosts,
            custom_rules,
        }
    }

    pub fn check_network(
        &self,
        url: &str,
        source_url: &str,
        request_type: &str,
        method: &str,
        page_host: &str,
    ) -> NetworkDecision {
        if request_type == "main_frame" {
            return NetworkDecision::Allow;
        }
        if !self.is_enabled_for_host(page_host) {
            return NetworkDecision::Allow;
        }
        let req_host = host_from_url(url);
        if is_google_mail_or_auth_context(page_host, &req_host) {
            return NetworkDecision::Allow;
        }
        let is_yt_page = crate::youtube::is_youtube_host(page_host);
        if is_yt_page && domain_matches(&req_host, "googlevideo.com") {
            return NetworkDecision::Allow;
        }
        if is_yt_page && is_youtube_ad_request(&req_host, url) {
            self.blocked_total.fetch_add(1, Ordering::Relaxed);
            return NetworkDecision::Block;
        }
        let page_trimmed = page_host.trim();
        let is_first_party =
            domain_matches(&req_host, page_trimmed) || domain_matches(page_trimmed, &req_host);
        let cache_key = if !req_host.is_empty()
            && !is_first_party
            && !crate::youtube::is_youtube_host(&req_host)
            && matches!(request_type, "script" | "image" | "stylesheet" | "font" | "sub_frame")
        {
            Some(decision_cache_key(page_trimmed, &req_host, request_type))
        } else {
            None
        };
        if let Some(key) = cache_key
            && let Ok(dc) = self.decision_cache.read()
            && let Some(cached) = dc.get(&key)
        {
            if matches!(cached, NetworkDecision::Block | NetworkDecision::Redirect { .. }) {
                self.blocked_total.fetch_add(1, Ordering::Relaxed);
            }
            return cached.clone();
        }
        let Ok(req) = Request::new(url, source_url, request_type, method) else {
            return NetworkDecision::Allow;
        };
        let Ok(guard) = self.engine.read() else {
            return NetworkDecision::Allow;
        };
        let result = guard.check_network_request(&req);
        let decision = if let Some(ref redirect) = result.redirect
            && redirect.starts_with("data:")
        {
            self.blocked_total.fetch_add(1, Ordering::Relaxed);
            NetworkDecision::Redirect {
                data_url: redirect.clone(),
            }
        } else if result.should_block() {
            self.blocked_total.fetch_add(1, Ordering::Relaxed);
            NetworkDecision::Block
        } else {
            NetworkDecision::Allow
        };
        if let Some(key) = cache_key
            && let Ok(mut dc) = self.decision_cache.write()
        {
            if dc.len() >= MAX_DECISION_CACHE_ENTRIES {
                let mut keep = false;
                dc.retain(|_, _| {
                    keep = !keep;
                    keep
                });
            }
            dc.insert(key, decision.clone());
        }
        decision
    }

    pub fn cosmetic_for_url(&self, url: &str, page_host: &str) -> Option<(UrlSpecificResources, String)> {
        if !self.is_enabled_for_host(page_host) {
            return None;
        }
        let guard = self.engine.read().ok()?;
        let resources = guard.url_cosmetic_resources(url);
        let script = build_document_start_script(&resources);
        Some((resources, script))
    }

    pub fn generic_cosmetic_css(
        &self,
        classes: &[String],
        ids: &[String],
        exceptions: &HashSet<String>,
        page_host: &str,
    ) -> Option<String> {
        if !self.is_enabled_for_host(page_host) {
            return None;
        }
        let guard = self.engine.read().ok()?;
        let selectors = guard.hidden_class_id_selectors(classes, ids, exceptions);
        if selectors.is_empty() {
            return None;
        }
        let joined = selectors.join(", ");
        Some(format!("{joined} {{ display: none !important; }}"))
    }
}

pub fn host_from_url(raw_url: &str) -> String {
    if starts_with_ignore_ascii_case(raw_url, "http://lumen.localhost/")
        || starts_with_ignore_ascii_case(raw_url, "https://lumen.localhost/")
    {
        return "lumen.localhost".to_string();
    }
    Url::parse(raw_url)
        .ok()
        .and_then(|u| u.host_str().map(normalize_host))
        .unwrap_or_default()
}

pub fn normalize_host(host: &str) -> String {
    let h = host.trim().to_ascii_lowercase();
    h.strip_prefix("www.").unwrap_or(&h).to_string()
}

/// Builds a document-start script injecting scriptlets, hostname CSS selectors, and safe procedural actions.
pub fn build_document_start_script(res: &UrlSpecificResources) -> String {
    let mut js = String::new();

    if !res.injected_script.is_empty() {
        js.push_str("(function(){\n");
        js.push_str(&res.injected_script);
        js.push_str("\n})();\n");
    }

    let mut css_rules: Vec<String> = res
        .hide_selectors
        .iter()
        .map(|sel| format!("{sel} {{ display: none !important; }}"))
        .collect();
    let mut remove_selectors: Vec<String> = Vec::new();

    for raw_proc in &res.procedural_actions {
        if let Ok(parsed) = serde_json::from_str::<ProceduralOrActionFilter>(raw_proc) {
            if let Some((sel, style)) = parsed.as_css() {
                css_rules.push(format!("{sel} {{ {style} }}"));
            } else if matches!(
                (&parsed.selector[..], &parsed.action),
                ([CosmeticFilterOperator::CssSelector(_)], Some(CosmeticFilterAction::Remove))
            )
                && let CosmeticFilterOperator::CssSelector(sel) = &parsed.selector[0] {
                    remove_selectors.push(sel.clone());
                }
        }
    }

    if !css_rules.is_empty() {
        let css_text = css_rules.join("\n");
        if let Ok(css_json) = serde_json::to_string(&css_text) {
            js.push_str(&format!(
                r#"(function(){{
  var css = {css_json};
  function inject() {{
    var parent = document.head || document.documentElement;
    if (!parent) return false;
    if (document.querySelector('style[data-lumen-cosmetic="1"]')) return true;
    var st = document.createElement('style');
    st.setAttribute('data-lumen-cosmetic', '1');
    st.textContent = css;
    parent.appendChild(st);
    return true;
  }}
  if (!inject()) {{
    var mo = new MutationObserver(function() {{
      if (inject()) mo.disconnect();
    }});
    mo.observe(document, {{ childList: true }});
  }}
}})();
"#
            ));
        }
    }

    if !remove_selectors.is_empty()
        && let Ok(sels_json) = serde_json::to_string(&remove_selectors) {
            js.push_str(&format!(
                r#"(function(){{
  var sels = {sels_json};
  function sweep() {{
    for (var i = 0; i < sels.length; i++) {{
      try {{
        document.querySelectorAll(sels[i]).forEach(function(el) {{ el.remove(); }});
      }} catch (_) {{}}
    }}
  }}
  if (document.readyState === 'loading') {{
    document.addEventListener('DOMContentLoaded', sweep, {{ once: true }});
  }} else {{
    sweep();
  }}
}})();
"#
            ));
        }

    js
}

#[allow(clippy::too_many_arguments)]
fn run_refresh(
    base_dir: &Path,
    engine_lock: &Arc<RwLock<Arc<Engine>>>,
    state_lock: &Arc<RwLock<PersistedAdblockState>>,
    rebuild_lock: &Arc<Mutex<()>>,
    ready_flag: &Arc<AtomicBool>,
    updating_flag: &Arc<AtomicBool>,
    loaded_lock: &Arc<RwLock<usize>>,
    cache_lock: &DecisionCache,
    force: bool,
    on_change: &Arc<dyn Fn() + Send + Sync>,
) -> bool {
    if updating_flag.swap(true, Ordering::AcqRel) {
        return false;
    }
    on_change();

    let now = now_epoch_secs();
    let mut downloaded_any = false;
    let mut last_err: Option<String> = None;

    let tls_config = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let agent: Agent = Agent::config_builder()
        .tls_config(tls_config)
        .timeout_global(Some(Duration::from_secs(25)))
        .user_agent("Lumen/0.1")
        .build()
        .into();

    let existing_timestamps = state_lock
        .read()
        .map(|s| s.list_updated_at.clone())
        .unwrap_or_default();

    for meta in FILTER_LISTS {
        let dest = base_dir.join("lists").join(format!("{}.txt", meta.id));
        let last_ts = existing_timestamps.get(meta.id).copied().unwrap_or(0);
        let clock_went_back = last_ts > now;
        let is_stale = force
            || !dest.exists()
            || clock_went_back
            || now.saturating_sub(last_ts) >= meta.refresh_secs;

        if !is_stale {
            continue;
        }

        match download_filter_list(&agent, meta.url) {
            Ok(body) => {
                if let Err(err) = write_atomic(&dest, body.as_bytes()) {
                    last_err = Some(format!("{}: {err}", meta.name));
                } else {
                    downloaded_any = true;
                    if let Ok(mut st) = state_lock.write() {
                        st.list_updated_at.insert(meta.id.to_string(), now);
                    }
                }
            }
            Err(err) => {
                // Keep the last good copy on disk if download fails.
                last_err = Some(format!("{}: {err}", meta.name));
            }
        }
    }

    let had_err = last_err.is_some();
    if let Ok(mut st) = state_lock.write() {
        st.last_error = last_err;
        let _ = save_state(&base_dir.join("state.json"), &st);
    }

    if downloaded_any || !ready_flag.load(Ordering::Acquire) {
        rebuild_and_cache_engine(
            base_dir,
            engine_lock,
            rebuild_lock,
            ready_flag,
            loaded_lock,
            cache_lock,
        );
    }

    updating_flag.store(false, Ordering::Release);
    on_change();
    had_err
}

fn is_valid_filter_list_body(body: &str) -> bool {
    let trimmed = body.trim_start();
    if trimmed.is_empty() {
        return false;
    }
    let head = trimmed
        .chars()
        .take(256)
        .collect::<String>()
        .to_ascii_lowercase();
    if head.starts_with("<!doctype")
        || head.starts_with("<html")
        || head.starts_with("<?xml")
        || head.contains("<html")
    {
        return false;
    }
    trimmed
        .lines()
        .take(40)
        .any(|l| {
            let t = l.trim();
            !t.is_empty()
                && (t.starts_with('!')
                    || t.starts_with('[')
                    || t.starts_with("||")
                    || t.contains("##")
                    || t.starts_with('/'))
        })
}

fn download_filter_list(agent: &Agent, url: &str) -> Result<String, String> {
    let mut response = agent
        .get(url)
        .call()
        .map_err(|e| format!("HTTPS fetch failed: {e}"))?;
    let body = response
        .body_mut()
        .with_config()
        .limit(32 * 1024 * 1024)
        .lossy_utf8(true)
        .read_to_string()
        .map_err(|e| format!("Failed reading filter body: {e}"))?;

    if !is_valid_filter_list_body(&body) {
        return Err("Invalid filter list content (possible captive portal)".to_string());
    }
    Ok(body)
}

fn rebuild_and_cache_engine(
    base_dir: &Path,
    engine_lock: &Arc<RwLock<Arc<Engine>>>,
    rebuild_lock: &Arc<Mutex<()>>,
    ready_flag: &Arc<AtomicBool>,
    loaded_lock: &Arc<RwLock<usize>>,
    cache_lock: &DecisionCache,
) {
    let _guard = match rebuild_lock.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    let mut filter_set = FilterSet::new(false);
    let mut loaded = 0usize;

    for meta in FILTER_LISTS {
        let path = base_dir.join("lists").join(format!("{}.txt", meta.id));
        if let Ok(text) = fs::read_to_string(&path)
            && !text.trim().is_empty()
        {
            filter_set.add_filter_list(
                text,
                ParseOptions {
                    format: FilterFormat::Standard,
                    permissions: PermissionMask::default(),
                    ..Default::default()
                },
            );
            loaded += 1;
        }
    }

    // Custom user rules: strictly zero trusted permissions (PermissionMask::default()).
    let custom_path = base_dir.join("custom_rules.txt");
    if let Ok(custom_text) = fs::read_to_string(&custom_path)
        && !custom_text.trim().is_empty()
    {
        filter_set.add_filter_list(
            custom_text,
            ParseOptions {
                format: FilterFormat::Standard,
                permissions: PermissionMask::default(),
                ..Default::default()
            },
        );
    }

    // Deterministic built-in test rules for `lumen://localhost/adblock-test` and YouTube ad endpoints.
    filter_set.add_filter_list(LOCAL_TEST_RULES.to_string(), ParseOptions::default());
    filter_set.add_filter_list(BUILTIN_YOUTUBE_AD_RULES.to_string(), ParseOptions::default());

    let mut new_engine = Engine::new_with_filter_set(filter_set);
    new_engine.use_resources(known_resources());

    let serialized = new_engine.serialize();
    let _ = write_atomic(&base_dir.join("engine.dat"), &serialized);

    if let Ok(mut w) = engine_lock.write() {
        *w = Arc::new(new_engine);
    }
    if let Ok(mut dc) = cache_lock.write() {
        dc.clear();
    }
    if let Ok(mut lc) = loaded_lock.write() {
        *lc = loaded;
    }
    ready_flag.store(true, Ordering::Release);
}

fn count_existing_lists(base_dir: &Path) -> usize {
    FILTER_LISTS
        .iter()
        .filter(|meta| base_dir.join("lists").join(format!("{}.txt", meta.id)).exists())
        .count()
}

fn ensure_custom_rules_file(path: &Path) {
    if !path.exists() {
        let header = "! Lumen Custom Adblock Rules\n! Add Adblock Plus / uBlock rules below (one per line).\n";
        let _ = write_atomic(path, header.as_bytes());
    }
}

fn write_atomic(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = target.with_extension(format!("tmp.{}", std::process::id()));
    if let Err(e) = fs::write(&tmp, bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

fn load_state(path: &Path) -> Option<PersistedAdblockState> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn save_state(path: &Path, state: &PersistedAdblockState) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(state)?;
    write_atomic(path, json.as_bytes())
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_network_ads_and_respects_site_toggle() {
        let dir = std::env::temp_dir().join(format!("lumen-adb-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let svc = AdblockService::new(dir.clone());

        assert_eq!(
            svc.check_network(
                "https://ads.lumen-adtest.invalid/banner.js",
                "https://example.com/",
                "script",
                "GET",
                "example.com"
            ),
            NetworkDecision::Block
        );

        svc.set_site_enabled("www.example.com", false);
        assert_eq!(
            svc.check_network(
                "https://ads.lumen-adtest.invalid/banner.js",
                "https://example.com/",
                "script",
                "GET",
                "example.com"
            ),
            NetworkDecision::Allow
        );

        svc.set_site_enabled("example.com", true);
        svc.set_global_enabled(false);
        assert_eq!(
            svc.check_network(
                "https://ads.lumen-adtest.invalid/banner.js",
                "https://example.com/",
                "script",
                "GET",
                "example.com"
            ),
            NetworkDecision::Allow
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn generates_cosmetic_and_scriptlet_injection_for_test_host() {
        let dir = std::env::temp_dir().join(format!("lumen-adb-cos-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let svc = AdblockService::new(dir.clone());

        let (res, js) = svc
            .cosmetic_for_url("http://lumen.localhost/adblock-test", "lumen.localhost")
            .expect("cosmetic resources");
        assert!(res.hide_selectors.contains(".lumen-test-cosmetic"));
        assert!(js.contains("lumenSetConstant"));
        assert!(js.contains("__lumenScriptletTest"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn supports_redirect_resources_and_custom_rules() {
        let dir = std::env::temp_dir().join(format!("lumen-adb-redir-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let svc = AdblockService::new(dir.clone());
        let mut engine = Engine::new_with_list_text("||tracker.invalid/script.js$script,redirect=noop.js");
        engine.use_resources(known_resources());
        if let Ok(mut w) = svc.engine.write() {
            *w = Arc::new(engine);
        }
        let decision = svc.check_network(
            "https://tracker.invalid/script.js",
            "https://example.com/",
            "script",
            "GET",
            "example.com",
        );
        match decision {
            NetworkDecision::Redirect { data_url } => {
                let (mime, bytes) =
                    crate::adblock_resources::parse_base64_data_url(&data_url).expect("valid data url");
                assert_eq!(mime, "application/javascript");
                assert_eq!(bytes, b"(function(){})();");
            }
            other => panic!("expected Redirect, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn never_blocks_googlevideo_streams() {
        let dir = std::env::temp_dir().join(format!("lumen-adb-gv-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let svc = AdblockService::new(dir.clone());
        let engine = Engine::new_with_list_text("||googlevideo.com^");
        if let Ok(mut w) = svc.engine.write() {
            *w = Arc::new(engine);
        }
        assert_eq!(
            svc.check_network(
                "https://rr1---sn-abc.googlevideo.com/videoplayback?expire=1",
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
                "media",
                "GET",
                "youtube.com",
            ),
            NetworkDecision::Allow
        );
        assert_eq!(
            svc.check_network(
                "https://www.youtube.com/youtubei/v1/player/ad_break?key=1",
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
                "fetch",
                "POST",
                "youtube.com",
            ),
            NetworkDecision::Block
        );
        assert_eq!(
            svc.check_network(
                "https://accounts.google.com/v3/signin/identifier",
                "https://mail.google.com/",
                "sub_frame",
                "GET",
                "mail.google.com",
            ),
            NetworkDecision::Allow
        );
        assert_eq!(
            svc.check_network(
                "https://mail.google.com/mail/u/0/",
                "https://gmail.com/",
                "main_frame",
                "GET",
                "gmail.com",
            ),
            NetworkDecision::Allow
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fast_decision_cache_hits_and_clears_on_toggle() {
        let dir = std::env::temp_dir().join(format!("lumen-adb-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let svc = AdblockService::new(dir.clone());
        let engine = Engine::new_with_list_text("||tracker.example^");
        if let Ok(mut w) = svc.engine.write() {
            *w = Arc::new(engine);
        }
        assert_eq!(
            svc.check_network(
                "https://tracker.example/pixel.js",
                "https://news.example/",
                "script",
                "GET",
                "news.example",
            ),
            NetworkDecision::Block
        );
        assert_eq!(
            svc.decision_cache.read().map(|c| c.len()).unwrap_or(0),
            1
        );
        // Second call serves from cache and increments blocked stats.
        assert_eq!(
            svc.check_network(
                "https://tracker.example/pixel.js",
                "https://news.example/",
                "script",
                "GET",
                "news.example",
            ),
            NetworkDecision::Block
        );
        assert_eq!(svc.stats().0, 2);
        svc.set_site_enabled("news.example", false);
        assert_eq!(
            svc.decision_cache.read().map(|c| c.len()).unwrap_or(99),
            0
        );
        assert_eq!(
            svc.check_network(
                "https://tracker.example/pixel.js",
                "https://news.example/",
                "script",
                "GET",
                "news.example",
            ),
            NetworkDecision::Allow
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
