# Lumen Browser QA Audit Report

**Scope:** `C:\Users\krish\Documents\Rusty Browser\lumen`  
**Automated checks:**
- `cargo test`: **77 passed, 0 failed, 0 ignored**
- `cargo clippy --all-targets -- -D warnings`: **0 warnings, exit code 0**

All findings below are prioritized by severity with exact file paths, line numbers, reproduction/impact notes, and concrete fix recommendations.

---

## High

### 1. Theme palette CSS overrides Private Mode theme (broken contrast)
- **Files:**
  - `src/assets/toolbar.html` (lines 38, 58–82)
  - `src/assets/sidebar.html` (lines 39, 53–77)
  - `src/assets/settings.html` (lines 38, 59–77)
- **Issue:** `html[data-palette="..."]` rules are declared *after* `html[data-private="true"]` with identical CSS specificity. When a user has any non-default palette selected (e.g., `ocean` or light `aurora`) and opens a Private window, the palette overrides `--accent` / `--bg-chrome` / `--bg`, replacing Private mode's deep navy theme. In light mode this can produce unreadable light-on-light text (`--text: #F4F0EB` from Private mode on a light palette background).
- **Fix:** Scope palette rules with `:not([data-private="true"])` (e.g., `html:not([data-private="true"])[data-palette="ocean"]`) in all three HTML files, or move `html[data-private="true"]` after the palette block with higher specificity.

### 2. Dead Hyper Glass CSS selectors in `sidebar.html` and `toolbar.html`
- **Files:**
  - `src/assets/sidebar.html` (lines 79–83 vs line 745)
  - `src/assets/toolbar.html` (lines 86–87, 91, 97 vs line 1189)
- **Issue:**
  - `sidebar.html:79` targets `.sidebar`, but the sidebar element is `<aside id="sidebar">` (`sidebar.html:745`). The blur/shadow rule never matches.
  - `toolbar.html:86–87` targets `.toolbar` and `.tabstrip`, and lines 91/97 target `.address-bar`, but the toolbar header is `<header id="toolbar">` (`toolbar.html:1189`) and the repo has no `.toolbar`, `.tabstrip`, or `.address-bar` elements in `toolbar.html`. Most of the Hyper Glass styling is inert.
- **Fix:** Update selectors to match the actual DOM IDs/classes (`#sidebar`, `#toolbar`, and the real tabstrip/omnibox selectors).

### 3. `settings.html` Hyper Glass ignores `reduce-transparency` and OS-independent `data-theme`
- **Files:** `src/assets/settings.html` (lines 72–89, 1148–1150, 1226–1235)
- **Issue:**
  - `html[data-hyper-glass="true"] .card` does not include `:not(.reduce-transparency)`, and `settings.html` never applies the `.reduce-transparency` class to `<html>`. Users who enable Reduce Transparency still get `backdrop-filter: blur(26px)` on Settings cards.
  - Gradient palette dark variants (lines 72–77) and dark Hyper Glass card styles (lines 84–89) use `@media (prefers-color-scheme: dark)` instead of `html[data-theme="dark"]`, and `settings.html` never sets `data-theme`. When Lumen's theme setting differs from the OS theme, Settings displays mismatched light/dark palette colors.
- **Fix:** Set `data-theme` and toggle `.reduce-transparency` on `document.documentElement` in `settings.html` (based on loaded settings), guard Hyper Glass rules with `:not(.reduce-transparency)`, and switch dark palette/glass rules to `[data-theme="dark"]`.

### 4. Browser Importer loads Chromium extensions in-place from external browser folders
- **Files:** `src/app.rs` (lines 5579–5616), `src/app/extensions/registry.rs` (lines 170–183)
- **Issue:** `/api/import/run` calls `extensions::registry::in_place(dir, folder, origin)` directly against Chrome/Edge/Brave's versioned extension directory (`.../<ext_id>/<version>/`). When the source browser updates that extension, it deletes the old version directory and breaks the extension inside Lumen. Additionally:
  - `op_id = base_op.saturating_add(idx as u64)` (`unix_secs * 1000 + idx`) can collide if import is invoked twice within the same second.
  - Failures from `canonicalize()` or `in_place()` are silently ignored while the API still returns `extensionsFound: N` with no success/failure count.
  - In Private mode, `import_browser_data` still reports `extensionsFound: N` even though `if !is_private` skips installing them.
- **Fix:** Copy imported extension directories into Lumen's profile extensions folder (or document linked-folder fragility), use a monotonic `AtomicU64` for `op_id`, return `extensionsQueued` / `extensionsFailed` counts, and skip extension discovery in Private mode.

---

## Medium

### 5. Password importer silently swallows database/decryption errors
- **Files:** `src/importer.rs` (lines 160–173)
- **Issue:** When `read_chromium_passwords()` returns `Err(e)` (e.g., locked/corrupt `Login Data`, schema change), `import_browser_data()` only logs via `eprintln!` and returns `Ok(...)` with `passwords_imported: 0, passwords_skipped: 0`. The user receives a success toast even though password import failed.
- **Fix:** Propagate or include a `password_error` / warning field in `ImportResult` and display it in `settings.html` instead of claiming success.

### 6. Password vault `list_passwords` caps at 500 while `import_passwords` allows 1,000
- **Files:** `src/storage.rs` (lines 774–806, 839–850)
- **Issue:** `import_passwords()` inserts up to 1,000 entries, but `list_passwords()` hard-limits results to `LIMIT 500` with no total count or pagination. Users with 501–1,000 passwords cannot see up to half their vault in Settings.
- **Fix:** Raise the limit to match `import_passwords()` (or add pagination / return `total` count so the UI can warn when truncated).

### 7. Chromium extension version picker uses lexicographic string comparison
- **Files:** `src/importer.rs` (line 505)
- **Issue:** `if best.as_ref().is_none_or(|(b, _)| vname > *b)` compares version folder names as plain strings. `"9.0.0"` sorts higher than `"10.0.0"`, and `"1.9"` beats `"1.10"`, so the importer can select an outdated version folder.
- **Fix:** Parse dot-separated numeric segments (`Vec<u32>`) when comparing version directory names, falling back to string comparison only for non-numeric segments.

### 8. `theme_palette` is never validated on backend load or `/api/settings` POST
- **Files:** `src/storage.rs` (lines 234–269), `src/app.rs` (lines 5311–5339)
- **Issue:** Arbitrary strings are accepted and persisted for `theme_palette` without checking against the known allowlist (`default`, 6 solid, 6 gradient palettes).
- **Fix:** Add a `normalize_theme_palette(&str) -> &'static str` helper and apply it in `load_settings`, `save_settings`, and `POST /api/settings`.

### 9. `save_passwords` setting is UI-only (not wired to browser engine)
- **Files:** `src/storage.rs` (lines 53, 72), `src/assets/settings.html` (lines 1184, 1230)
- **Issue:** `BrowserSettings.save_passwords` is persisted and exposed as a toggle in Settings, but is never read anywhere in `src/*.rs` (no form-capture/save prompt or autofill integration).
- **Fix:** Either wire `save_passwords` to the browser's password capture/autofill flow or clarify in the UI that it applies once autofill is enabled.

### 10. `StorageService::open` fails fatally if `vault.key` cannot be decrypted or is corrupted
- **Files:** `src/storage.rs` (line 222), `src/crypto.rs` (lines 371–383)
- **Issue:** If `vault.key` becomes corrupted or DPAPI fails (e.g., Windows profile migration), `load_or_create_vault_key()` returns `Err(...)`, aborting `StorageService::open()` and preventing startup.
- **Fix:** On unrecoverable vault key failure, back up the unreadable key file, generate a fresh key, and surface a non-fatal warning in the Password Vault UI (or allow the browser to open while disabling vault decrypt).

### 11. `clear_passwords()` does not checkpoint the SQLite WAL
- **Files:** `src/storage.rs` (lines 833–837)
- **Issue:** Unlike `clear_history()` (which executes `PRAGMA secure_delete = ON; DELETE FROM history; PRAGMA wal_checkpoint(TRUNCATE);`), `clear_passwords()` only runs `DELETE FROM passwords`. Deleted encrypted blobs remain in the `-wal` file on disk until an automatic checkpoint occurs.
- **Fix:** Match `clear_history()` by running `PRAGMA wal_checkpoint(TRUNCATE);` after `DELETE FROM passwords`.

### 12. Importer summary labels all skipped passwords as "app-bound skipped" and disables re-import
- **Files:** `src/assets/settings.html` (lines 1487–1499)
- **Issue:**
  - All categories (`0 history, 0 bookmarks, 0 passwords`) are shown even when unchecked.
  - Any skipped password (missing `Local State`, DPAPI/AES-GCM error, invalid UTF-8) is reported as `(${pSkip} app-bound skipped)`, even though only `v20` blobs are app-bound.
  - `importRunBtn.disabled = true` after completion prevents the user from re-running with different checkboxes without closing/reopening the modal or switching profiles.
- **Fix:** Only include checked categories in the summary text, use neutral wording (e.g. `skipped`), and re-enable `importRunBtn` when at least one category is checked.

### 13. Missing request body size limits on `/api/passwords*` and `/api/import/run`
- **Files:** `src/app.rs` (lines 5475–5570)
- **Issue:** Unlike `POST /api/settings` (which caps `req.body().len() <= 256 * 1024`), `/api/passwords`, `/api/passwords/reveal`, `/api/passwords/delete`, and `/api/import/run` deserialize `req.body()` without an explicit size cap, and `StorageService::save_password` imposes no length limits on `origin`, `username`, or `password`.
- **Fix:** Enforce sensible body size limits (e.g., 64 KiB) on these endpoints and cap `origin`/`username`/`password` lengths in `save_password`.

---

## Low / Edge Cases

### 14. `save_password` allows internal `http://lumen.localhost` origin
- **Files:** `src/storage.rs` (lines 851–862)
- **Issue:** `normalize_password_origin()` checks `http`/`https` scheme and host presence, but does not exclude `lumen.localhost` (unlike `is_recordable_url()`).
- **Fix:** Reject `lumen.localhost` in `normalize_password_origin()`.

### 15. `import_browser_data` drops `history_err` when other import toggles are enabled
- **Files:** `src/importer.rs` (lines 183–189)
- **Issue:** `if let (Some(he), true) = (&history_err, favorites_imported == 0 && !import_favorites && !import_passwords && !import_extensions)` only returns `history_err` when no other checkbox is enabled (or when `fav_err` also fails). If history fails while bookmarks/passwords/extensions are also checked, `history_err` is silently discarded.
- **Fix:** Collect per-category errors/warnings into `ImportResult` or return an error when all enabled categories fail.

### 16. `settings.html` Password Vault fetch handlers lack `try/catch` and `res.ok` checks
- **Files:** `src/assets/settings.html` (lines 1555–1635)
- **Issue:**
  - `Show`, `Copy`, `Delete`, `Add`, and `Clear` handlers lack `try/catch`, leaving unhandled promise rejections on network errors.
  - `Delete` has no confirmation dialog and shows `"Password deleted"` even if the HTTP request fails; `Clear` likewise does not check `res.ok`.
- **Fix:** Wrap fetch calls in `try/catch`, check `res.ok` before showing success toasts, and show an error toast on failure.

### 17. `base64_decode` does not strictly reject misplaced `=` padding
- **Files:** `src/crypto.rs` (lines 57–69)
- **Issue:** When `chunk[2] == b'='`, the decoder does not verify `chunk[3] == b'='` or that padding only appears in the final chunk.
- **Fix:** Validate that `chunk[2] == b'='` implies `chunk[3] == b'='` and that padding is only allowed on the final 4-byte chunk.

### 18. `build_aad` uses `\0` separator without length prefixing
- **Files:** `src/crypto.rs` (lines 404–410)
- **Issue:** `build_aad(origin, username)` joins bytes with a raw `0x00` byte. While unlikely with normalized URLs, length-prefixing (`u32` lengths + bytes) eliminates any theoretical ambiguity if either field ever contained `\0`.
- **Fix:** Prefix both `origin` and `username` lengths (or reject `\0` in `save_password`).

### 19. Non-Windows `crypto::imp` fallback is non-CSPRNG and non-constant-time
- **Files:** `src/crypto.rs` (lines 285–360)
- **Issue:** On non-Windows targets, `random_bytes()` seeds SHA-256 with `SystemTime::now()` + `process::id()`, `dpapi_protect`/`dpapi_unprotect` are no-ops (storing `vault.key` in plaintext), and `auth_tag` comparison uses `!=` instead of constant-time comparison. (Does not affect Windows production builds, but worth hardening if Linux/macOS support ships.)
- **Fix:** Use `getrandom`/OS CSPRNG and constant-time tag comparison on non-Windows targets, and document platform keyring requirements.

### 20. `glass-modal` does not close on `Escape`
- **Files:** `src/assets/settings.html` (lines 1159–1168)
- **Issue:** Clicking Cancel, `×`, or the backdrop dismisses the Hyper Glass confirmation modal, but pressing `Escape` does not.
- **Fix:** Add a `keydown` listener for `Escape` that calls `closeGlassModal()` when `glassModal.classList.contains("open")`.

### 21. `import_bookmarks_entries` / `extract_chromium_bookmarks` hard cap at 64 bookmarks
- **Files:** `src/importer.rs` (lines 649–650, 689)
- **Issue:** Both Chromium and Firefox bookmark readers stop after 64 bookmarks, silently omitting the rest of larger bookmark collections.
- **Fix:** Raise the cap (e.g., 500 to match `storage.rs:733` `import_bookmarks_entries`) or document the 64-bookmark limit in the import modal.
