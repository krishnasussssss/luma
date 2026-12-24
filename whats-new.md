# What's New in Lumen Browser — From v0.1.0 to v0.3.13 (Christmas Update)

This document traces Lumen Browser's evolution from its first release to **v0.3.13 — Christmas Update**: what was added, how the architecture improved, and what was intentionally removed to keep Lumen fast, clean, and distraction-free.

---

## The Journey at a Glance

Lumen started as a lightweight, single-layout Rust desktop browser (`tao` + `wry` + WebView2) focused on a frosted vertical sidebar and built-in ad-blocking. Over twelve major releases, it evolved into a cross-platform (Windows + macOS), extension-capable, multi-profile browser with Split View, Tab Groups, flexible Horizontal/Vertical layouts, curated Themes & experimental Hyper Glass UI, an encrypted Password Vault, a translucent 3D Bookmark Book overlay, and strict local-first security.

---

## Latest Release: v0.3.13 — Christmas Update 🎄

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
