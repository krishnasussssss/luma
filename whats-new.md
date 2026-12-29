# What's New in Lumen Browser — From v0.1.0 to V1.0.0 beta

This document traces Lumen Browser's evolution from its first release to **V1.0.0 beta (`v1.0.0-beta`)**: what was added, how the architecture improved, and what was intentionally removed to keep Lumen fast, clean, and distraction-free.

---

## The Journey at a Glance

Lumen started as a lightweight, single-layout Rust desktop browser (`tao` + `wry` + WebView2) focused on a frosted vertical sidebar and built-in ad-blocking. By **V1.0.0 beta**, it has evolved into a cross-platform (Windows + macOS), multi-profile browser with a rewritten Chromium (MV3 & MV2) extension engine, docked Side Panel, Extensions Hub, Split View, Tab Groups, flexible Horizontal/Vertical layouts, curated Themes & frosted Hyper Glass UI, an encrypted Password Vault, a translucent 3D Bookmark Book overlay, and strict local-first security.

---

## Latest Release: V1.0.0 beta (`v1.0.0-beta`)

### Rewritten Chromium Extension Engine (MV3 & MV2)
- **Isolated UI Chrome:** Moved Lumen's `toolbar`, `sidebar`, and `overlay` WebViews into a dedicated `lumen_ui_chrome` profile so internal UI tabs never pollute `chrome.tabs.query` or extension contexts.
- **Full Chromium API Bridge (`127.0.0.1` Loopback + Document IPC):** Authenticated loopback HTTP RPC server (random 256-bit per-launch token, `X-Lumen-Ext-Token`, `Origin` validation) plus `chrome-extension://` `WebMessageReceived` IPC covering:
  - `chrome.tabs.*` (merged native + Lumen tab IDs, create/update/remove/reload/duplicate/captureVisibleTab)
  - `chrome.windows.*` (including secondary native popup windows via `windows.create` and `windows.onRemoved`)
  - `chrome.action` / `chrome.browserAction` / `chrome.pageAction` (live badges, colors, titles, icons, popups, `onClicked`)
  - `chrome.sidePanel` (dockable `380px` right-hand WebView host synced across resize and fullscreen)
  - `chrome.scripting` + legacy MV2 `tabs.executeScript` / `tabs.insertCSS` fallback scoped by host permissions and `activeTab` grants
  - `chrome.commands`, `chrome.runtime.openOptionsPage`, `chrome.runtime.getContexts(SIDE_PANEL)`, MV2 `chrome.extension` compatibility aliases, and global `browser.*` Promise wrapper
- **MV2 Extension Support:** Added `ExtensionManifestV2Unsupported,ExtensionManifestV2Disabled` to `--disable-features` (while retained by WebView2) and extended Lumen's managed background bridge injection to MV2 `background.page` and `background.scripts`. User-owned unpacked `Origin::Folder` directories are never modified on disk.
- **`chrome.identity` OAuth2:** Added `getRedirectURL`, `launchWebAuthFlow` (real native popup window intercepting `https://<ext_id>.chromiumapp.org/*` redirects), `getAuthToken` (using `manifest.oauth2` with expiring in-memory token caching), `removeCachedAuthToken`, `clearAllCachedAuthTokens`, `getProfileUserInfo`, `getAccounts`, and `onSignInChanged`.
- **`chrome.cast` Non-Chrome Compatibility Surface:** Added the `chrome.cast` namespace (enums, constructors, `media.*`, `initialize`, `requestSession`) so extensions probing Cast do not crash with `TypeError`. Reports `isAvailable: false` / `ReceiverAvailability.UNAVAILABLE` honestly because Google's proprietary Cast hardware stack is not included in non-Chrome WebView2 builds.
- **Redesigned Extensions UI & Installers:** Added toolbar `#pinned-extensions` bar with live badges/icons, `#ext-sp-chip` Side Panel chip, frosted `#ext-hub` popover, Command Palette extension entries, redesigned `lumen://extensions` page with MV2/MV3 badges, native Win32 folder/package pickers, `.crx`/`.zip` package install with wrapper-folder unwrapping, drag-and-drop install, JSONC/BOM/`_locales` (`__MSG_*__`) manifest parsing, and persistent pin state.

### UI, Stability & Version Rename
- **Official `V1.0.0 beta` Release:** Promoted from `1.0.0-beta.unreleased` (`unreleased V1.0.0 beta`) to official `1.0.0-beta` (`V1.0.0 beta`).
- **Hyper Glass Frosted UI Polish:** Refined layered frost glass effects across browser chrome and overlays while keeping private mode and Reduce Transparency accessible.
- **WebView2 `HRESULT(0x8007139F)` Fix:** Standardized `apply_windows_env_options` across every WebView builder sharing `web_context` to prevent environment option mismatch crashes on startup.
- **Performance & Dead-Code Cleanup:** Ongoing dead-code removal, build cache trimming, and optimization across adblock, storage, YouTube shielding, and chrome UI.

### Known Platform Notes
- **Google Cast hardware streaming** requires Google's proprietary Media Router component not shipped in WebView2.
- **Chrome Sync account identity** (`getProfileUserInfo` / `getAccounts`) returns empty values; interactive OAuth2 works when `manifest.oauth2.client_id` is configured for the extension's redirect URI.
- **MV2 lifetime** depends on the installed WebView2 runtime retaining MV2 implementation code.
- **macOS (`WKWebView`)** does not execute Windows WebView2 binary/MV3 extensions natively.

---

## Previous Highlight: v0.3.13 — Christmas Update 🎄

### Added & Improved
- **Theme Color Palettes (Solid & Gradient):** Choose from **Default**, **6 solid palettes** (*Ocean*, *Emerald*, *Rose*, *Amber*, *Violet*, *Graphite*), and **6 gradient palettes** (*Aurora*, *Sunset*, *Midnight*, *Matcha*, *Sakura*, *Cyber*) in `lumen://settings`. Themes sync live across the toolbar, sidebar, and settings—while keeping **Private Mode** strictly isolated for contrast and privacy.
- **Experimental Hyper Glass UI:** Toggle multi-layered frosted glass across `#toolbar`, `#htab-bar`, `#htab-strip`, `.address-wrap`, `#sidebar`, and Settings cards. Includes a confirmation warning modal noting it is in an **experimental phase** and may lag on low-end GPUs, and automatically respects **Reduce Transparency**.
- **Encrypted Password Vault:** New native `src/crypto.rs` module using **AES-256-GCM (Windows CNG)** with a per-profile 256-bit master key wrapped by **Windows DPAPI** (zero external crypto dependencies). Each password is bound to its `(origin, username)` via Additional Authenticated Data (AAD) so rows cannot be swapped across sites. Manage, search, reveal, copy, add, delete, and clear saved logins right in `lumen://settings` (plus non-fatal recovery if `vault.key` cannot be unlocked and `PRAGMA secure_delete = ON` + WAL truncation on wipe).
- **Upgraded Browser Data Importer:** Now detects and imports:
  - **Browsing History**
  - **Bookmarks & New Tab Favorites** (raised cap to 500 bookmarks into Lumen's SQLite bookmarks table + top sites)
  - **Saved Passwords** from Chromium (`Login Data` + `Local State` `os_crypt.encrypted_key` decrypted via DPAPI + AES-256-GCM, gracefully skipping app-bound `v20` entries and reporting warnings)
  - **Installed Extensions** from Chromium profiles (numeric version selection, queued through Lumen's existing extension installer)
- **Window Controls Position (`Left` / `Right`):** Pick Mac-style left or Windows-style right placement for the Close / Minimize / Maximize controls in `lumen://settings`, with seamless layout sync in both Horizontal and Vertical tab modes.
- **Bulletproof Double-Click to Maximize:** Tracks `mousedown` timing so double-clicking empty chrome reliably maximizes/restores even when WebView2 drag handling fires.
- **Picture-in-Picture (PiP) & Google Image Search:** Added a toolbar PiP button and an address-bar Image Search button (paste, drag-and-drop, or pick an image to search via Google Lens).
- **Manual "Update to Latest Version" Button:** Check GitHub Releases on demand from **Settings → About Lumen**, see live status, and restart to apply updates.
- **Official Versioning Convention:** Unreleased builds now display as `unreleased V0.x.xx` (auto-update exempt) and automatically switch to official `V0.x.xx` when released.
- **Windows PE `VERSIONINFO` Metadata & Signing Helper:** Embedded proper version metadata in both `lumen.exe` and `LumenSetup.exe`, and added `scripts/sign-windows.ps1` for Authenticode signing.

### QA & Bug Fixes
- Audited and resolved 21 findings (`issue.md` → `fix-issue.md`): fixed Private mode CSS overriding palettes, fixed Hyper Glass DOM selectors across toolbar/sidebar, added Settings `data-theme` & `reduce-transparency` sync, added `theme_palette` allowlist validation, body/field length caps on `/api/passwords*` and `/api/import/run`, strict Base64 padding validation, constant-time tag compare on non-Windows fallback, and monotonic extension import `op_id` generation.

---

## v0.3.12

### Added & Improved
- **Translucent 3D Bookmark Book Overlay:** Clicking the Bookmarks button now opens a floating 3D perspective card deck directly over the active tab(s) (with frosted translucent backdrop — Light, Dark, and Private modes).
- **Per-Site Brand Color Gradients:** Each bookmark card automatically extracts its dominant brand color from the site's favicon (with a curated brand-color fallback map for popular sites) instead of random colors.
- **Richer Bookmark Cards:** Displays each site's **title**, **link**, **saved time**, and **last visited time** (via SQLite `LEFT JOIN history`), plus inline search filtering, hover/active delete (`×`), scroll/drag/arrow browsing, `Enter` to open, and `Esc` to close.

### Removed
- **Old `lumen://bookmarks` Page & Dead Code:** Removed the legacy full-page `bookmarks.html` WebGL2 gallery, `BOOKMARKS_HTML`, `INTERNAL_BOOKMARKS_URL`, `refresh_bookmarks_tabs()`, `AppEvent::BookmarksChanged`, and the unused `/api/bookmarks*` endpoints.

---

## v0.3.11

### Added & Improved
- **Refined Horizontal Tabs Layout (macOS-style):** Tabs now sit at the very top right beside the Close / Minimize / Maximize traffic-light controls, with the navigation controls, URL bar, and utility buttons neatly docked underneath.
- **Collapsible, Color-Coded Tab Groups:** Right-click any tab to create a group or move tabs into an existing group. Click a group header/pill to collapse or expand its tabs seamlessly, or right-click it to rename, pick from 8 accent colors, or ungroup. In Vertical mode, collapsed group headers render as clean `28×28` color-ring circles; in Horizontal mode, they appear as compact pills.
- **OAuth & Sign-Up Pop-Up Windows (with Reputation Protection):** Fixed `wry`'s native `NewWindowRequested` handling on Windows so sign-in, OAuth, payment, and `about:blank` pop-up windows open natively with `window.opener` and `postMessage` intact—while still blocking unsafe URI schemes and ad-network destinations via `adblock-rust`.
- **New Tab Search Suggestions (`lumen://newtab`):** Typing in the home page search box now shows live suggestions from your local history, bookmarks, and optional online suggestions (if enabled in Settings), with full keyboard navigation (`↑` / `↓` / `Enter` / `Esc`).
- **Window Layouts Snap Menu:** Right-clicking the green **Maximize** button opens a quick visual layout picker (**Left Half**, **Full**, **Right Half**, **Top Half**, **Bottom**, **Left / Center / Right ⅓**, plus **960×640**, **1280×800**, and **1440×900** centered presets).

---

## Evolution Timeline (v0.1.0 → v0.3.10)

### v0.3.10 — Split View & Dual Tab Layouts
- **Chrome-Style Split View:** Added a toolbar Split View toggle, `[L | R]` active-pane switcher, pane swap, sidebar `L`/`R` pairing badges, and context menu actions. Focusing either pane seamlessly syncs the URL bar, navigation buttons, bookmark star, lock icon, and zoom level.
- **Flush Panes:** Removed the 2px gap between split panes so no desktop backdrop bleeds through.
- **Vertical & Horizontal Tab Switcher:** Added a visual **Tab Bar Layout** selector in `lumen://settings` (Vertical remains the default).

### v0.3.9 — macOS Polish & ProMotion
- Added native macOS `WKWebView` lifecycle hooks (SPA URL tracking, favicon, fullscreen, audio state, pane focus), native app menu & keyboard shortcuts, Finder reveal fixes, and display-refresh-aware animation pacing.

### v0.3.7 – v0.3.8 — Official Edge & Chrome Extensions + Security Hardening
- **Extension Support (`lumen://extensions`):** Added Edge Add-ons and Chrome Web Store `.crx` installation, toolbar extensions menu, extension popups over the active page, and per-profile extension isolation (disabled in Private profiles).
- **Security Audit & Refactor:** Enforced strict CRX3/ZIP path-traversal and size checks, origin-verified store install messages, and modularized the extension subsystem.
- **Download Started Toast & Anti-Flash Switching:** Added bottom-right download notifications and smooth tab-reveal timing so switching or closing tabs never flashes the desktop underneath.

### v0.3.6 — Omnibox Drafts & Live URL Sync
- Preserved per-tab typed omnibox drafts across tab switches and focus changes, and hooked WebView2 `SourceChanged` / `HistoryChanged` so SPA navigations always update the address bar.

### v0.3.5 — Speed, GPU Acceleration & macOS CI
- Enabled GPU acceleration flags (`--ignore-gpu-blocklist`, `--enable-accelerated-2d-canvas`), trimmed startup overhead, added the Browser Version card in Settings, exempted unreleased/demo builds from auto-update, and added the universal macOS `.dmg` GitHub Actions workflow.

### v0.3.3 – v0.3.4 — CircularGallery Bookmarks & Ad-Blocker Fixes
- Added **CircularGallery** WebGL2 bookmarks (`lumen://bookmarks`) with a toolbar bookmark star and gallery badge.
- Fixed Gmail loading compatibility and strengthened YouTube ad-blocking.

### v0.3.2 — Data Importer, Auto-Updater & Security Hardening
- Added one-click **Import Browser Data** (Chrome, Edge, Brave, Opera, Opera GX, Vivaldi, Arc, Firefox, LibreWolf, Zen — even while open via safe locked-DB copies).
- Added daily 12:00 AM IST GitHub Releases update check with a bottom-right restart banner.
- Hardened internal `lumen://localhost` APIs with strict host/origin checks and per-session `X-Lumen-Token` validation.

### v0.3.0 – v0.3.1 — Downloads Vault & Motion Experiments
- Introduced `lumen://downloads` with Bento/grid media previews and inline audio/video playback.
- Introduced an editorial 3D book-spine Windows installer (`LumenSetup.exe`) in `v0.2.0`.

---

## What We Removed (and Why)

Building a great browser means knowing what to cut:
- **Whole-Browser Cursor Motion Blur:** Experimented with an optical 60fps cursor trail in `v0.3.0–v0.3.1`, then removed it in `v0.3.4` to eliminate pointer-canvas overhead and keep scrolling/hovering crisp and native.
- **Cluttered New Tab Favorite Tiles:** Removed static New Tab shortcut tiles so the home page stays fast, minimal, and focused on search & suggestions.
- **Dead Code & Dropped Experiments:** Repeatedly audited and stripped unused code paths, legacy prototype references, and redundant UI assets to keep binary size small (~5.2 MB browser, ~3.4 MB setup) and startup near-instant.
- **Over-Aggressive Auth Pop-Up Blocking:** Replaced blanket blocking of sized pop-up windows with reputation-aware handling so sign-in and payment flows work out of the box without sacrificing ad/tracker protection.
