# Lumen Browser Bug Fix Summary

All valid High, Medium, and practical Low issues from `issue.md` were fixed with minimal, targeted edits. The profile switcher was not modified and nothing was published to GitHub.

## Verification

- `cargo test`: **77 passed, 0 failed, 0 ignored**
- `cargo clippy --all-targets -- -D warnings`: **0 warnings, exit code 0**

## Fixes Applied

### High
1. **Private mode CSS precedence over `data-palette`** (`src/assets/toolbar.html`, `src/assets/sidebar.html`, `src/assets/settings.html`)
   - Scoped all palette selectors with `html:not([data-private="true"])[data-palette="..."]` so Private mode's deep navy theme is never overridden by solid or gradient palettes.
2. **Dead Hyper Glass CSS selectors** (`src/assets/toolbar.html`, `src/assets/sidebar.html`)
   - Updated `toolbar.html` selectors to match actual DOM elements (`#toolbar`, `#htab-bar`, `#htab-strip`, `.address-wrap`).
   - Updated `sidebar.html` selector from `.sidebar` to `#sidebar`.
3. **`settings.html` theme & `reduce-transparency` handling** (`src/assets/settings.html`)
   - Added `applyThemeAttr()` to set `data-theme` (`light`/`dark`, resolving `system` via `matchMedia`) on load and save.
   - Added `applyReduceTransparencyClass()` to toggle `.reduce-transparency` on `document.documentElement` on load and save.
   - Guarded Hyper Glass card rules with `:not(.reduce-transparency)` and added `html[data-theme="dark"]` selectors alongside `@media (prefers-color-scheme: dark)` fallbacks for pre-JS paint.
4. **Importer extension handling & `op_id` collision safety** (`src/app.rs`)
   - Masked `import_extensions` with `!is_private` so extension discovery is skipped in Private mode and `extensionsFound` is `0`.
   - Replaced timestamp-based `op_id` with a monotonic `AtomicU64` (`IMPORT_OP_SEQ` starting at `1 << 62`) so repeated imports cannot collide.
   - Tracked and returned `extensionsQueued` and `extensionsFailed` counts in the `/api/import/run` JSON response.
   - *Note:* In-place linked loading of Chromium extension folders was retained to avoid a large staging/copy refactor outside minimal scope.

### Medium
5. **Surface password import errors as warnings** (`src/importer.rs`, `src/assets/settings.html`)
   - Added `warnings: Vec<String>` to `ImportResult` and recorded password import / vault unlock errors so `settings.html` displays them instead of reporting a silent success.
6. **Match `list_passwords` limit to `import_passwords`** (`src/storage.rs`)
   - Raised `list_passwords()` SQL `LIMIT` from `500` to `1000`.
7. **Numeric Chromium extension version comparison** (`src/importer.rs`)
   - Added `compare_extension_versions()` to compare dot-separated numeric segments (`u32`) with string fallback for non-numeric segments.
8. **Validate `theme_palette` backend-side** (`src/storage.rs`, `src/app.rs`)
   - Added `pub fn normalize_theme_palette(&str) -> &'static str` allowlist helper and applied it in `StorageService::load_settings`, `StorageService::save_settings`, and `POST /api/settings`.
9. **`save_passwords` setting**: Left as-is (requires browser engine form-capture/autofill integration outside minimal bugfix scope).
10. **Graceful `vault.key` corruption handling** (`src/storage.rs`, `src/app.rs`, `src/importer.rs`)
    - Changed `StorageService` to store `vault_key: Option<[u8; 32]>` and `vault_error: Option<String>`.
    - If `vault.key` cannot be unlocked/read at startup, the browser still opens cleanly **without overwriting or deleting `vault.key` on disk** (preserving existing encrypted data), logs the error, includes `warning` on `GET /api/passwords`, and returns a clear error from `save_password` / `reveal_password`.
11. **Checkpoint SQLite WAL in `clear_passwords()`** (`src/storage.rs`)
    - Updated `clear_passwords()` to run `PRAGMA secure_delete = ON; DELETE FROM passwords; PRAGMA wal_checkpoint(TRUNCATE);` matching `clear_history()`.
12. **Importer summary wording & re-import button** (`src/assets/settings.html`)
    - Only checked categories are included in the summary text.
    - Changed `"app-bound skipped"` to neutral `"skipped"`.
    - Replaced `importRunBtn.disabled = true` with `syncImportOptions()` so users can re-run imports immediately.
13. **Request body & field length caps** (`src/app.rs`, `src/storage.rs`)
    - Enforced a `64 * 1024` byte (64 KiB) body limit on `POST /api/passwords`, `/api/passwords/reveal`, `/api/passwords/delete`, and `/api/import/run`.
    - Enforced max lengths in `save_password`: `origin` ≤ 512 bytes, `username` ≤ 256 bytes, `plaintext` ≤ 4096 bytes.

### Low / Edge Cases
14. **Reject `lumen.localhost` in `normalize_password_origin()`** (`src/storage.rs`).
15. **Preserve non-fatal `history_err` / `fav_err` in `ImportResult.warnings`** (`src/importer.rs`).
16. **Hardened Password Vault UI handlers** (`src/assets/settings.html`)
    - Wrapped `Show`, `Copy`, `Delete`, `Add`, and `Clear` fetch handlers in `try/catch`, checked `res.ok`, and added confirmation before deleting an individual password.
17. **Strict `=` padding validation in `base64_decode`** (`src/crypto.rs`)
    - Rejected misplaced `=` padding outside the final chunk and rejected `chunk[2] == '='` when `chunk[3] != '='`.
18. **Reject `\0` in `origin`/`username` in `save_password`** (`src/storage.rs`)
    - Prevents theoretical AAD ambiguity while preserving full backwards compatibility with existing `lumen-v1:` encrypted passwords.
19. **Constant-time tag comparison on non-Windows fallback** (`src/crypto.rs`).
20. **Close `glass-modal` on `Escape`** (`src/assets/settings.html`).
21. **Raised bookmark import cap from 64 to 500** (`src/importer.rs`) for both Chromium and Firefox, matching `StorageService::import_bookmarks_entries`.
