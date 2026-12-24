# What's New in Lumen Browser — From v0.1.0 to v0.3.12

This document traces Lumen Browser's evolution from its first release to **v0.3.12**: what was added, how the architecture improved, and what was intentionally removed to keep Lumen fast, clean, and distraction-free.

---

## The Journey at a Glance

Lumen started as a lightweight, single-layout Rust desktop browser (`tao` + `wry` + WebView2) focused on a frosted vertical sidebar and built-in ad-blocking. Over eleven major releases, it evolved into a cross-platform (Windows + macOS), extension-capable, multi-profile browser with Split View, Tab Groups, flexible Horizontal/Vertical layouts, a translucent 3D Bookmark Book overlay, and strict local-first security.

---

## Latest Release: v0.3.12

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
