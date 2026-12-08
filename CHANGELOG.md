# Changelog

All notable changes to **Lumen Browser** are documented in this file.

## [v0.3.2] — 2026-12-08

### Security & Stability
- Hardened internal `http://lumen.localhost` / `lumen://localhost` API routes with strict host, `Origin`/`Referer`, and per-session `X-Lumen-Token` checks; opened downloaded executables/scripts safely in Windows Explorer rather than executing them.
- Fixed browser single-instance IPC mutex, profile ID traversal validation + `.json.bak` corrupt registry backup, ephemeral incognito profile storage (`lumen_incog_<pid>_<id>`), and clean folder deletion on profile removal.
- Fixed adblock list offline retry/backwards-clock handling, subdomain toggling, YouTube-scoped `googlevideo.com` allowances, safe scriptlet regex escaping, and self-test `.catch()` false pass.
- Prevented Downloads Vault (`lumen://downloads`) media playback restarts during polling, paused polling when hidden, fixed invalid `reduce-motion` CSS, and enabled keyboard navigation for address-bar suggestions, tabs, download cards, and installer controls.
- Fixed Windows installer COM initialization on GUI worker threads (`CoInitializeEx`), safe backup-and-swap updates, folder validation before closing running instances, uninstall cleanup, aligned version metadata (`0.3.1`), and Windows SDK (`rc.exe`) build documentation.

### Added
- **In-App Auto-Updater (12:00 AM IST)**: Checks GitHub Releases once daily at 12:00 AM IST for newer builds and displays a bottom-right restart notification when an update is ready.
- **Import Browser Data (`lumen://settings`)**: Added an **Import Data…** modal under *Tabs, Privacy & Data* to detect installed browser profiles (Google Chrome, Microsoft Edge, Brave, Opera, Opera GX, Vivaldi, Arc, Mozilla Firefox, LibreWolf, and Zen Browser) and import browsing history and bookmarks/New Tab favorites.
- **Safe Locked-DB Copy & Bulk Upsert**: Copies locked browser SQLite databases (`History` / `places.sqlite`) to temporary files with RAII cleanup so imports succeed even while other browsers are open, and performs transactional upserts into Lumen's SQLite history.

### Fixed
- Rebuilt custom `.lumen-dd` dropdown options dynamically when `#import-source` is populated so detected browser profiles display properly in the Import Browser Data modal.

## [v0.3.1] — 2026-12-07

### Added
- **Cursor Motion Blur Toggle**: Added a persistent **Cursor Motion Blur** checkbox under *Appearance* in `lumen://settings` (enabled by default).
- **Live Sync & Zero-Idle Overhead**: Toggling Cursor Motion Blur applies immediately across the toolbar, sidebar, overlays, and all open tabs without restarting, cancelling active animation frames and clearing the pointer canvas when turned off (while continuing to respect `prefers-reduced-motion`).

## [v0.3.0] — 2026-12-07

### Added
- **Interactive Downloads Vault (`lumen://downloads`)**: Replaced bookmarks UI with a top-toolbar folder button opening a 60fps Bento/grid Downloads Vault with directional X/Y motion blur, real download history only, media/cover previews, and inline playback.
- **Whole-Browser Cursor Motion Blur**: Injected subtle 60fps optical cursor motion blur across all chrome WebViews (`toolbar`, `sidebar`, `overlay`) and web pages.

## [v0.2.0] — 2026-12-06

### Added
- **Editorial 3D Book-Spine Installer (`LumenSetup.exe`)**: Redesigned installer UI with options to choose the default search engine, customize the installation directory, and set Lumen as the default browser.

## [v0.1.0] — 2026-12-06

### Added
- **Core Browser Architecture**: Multi-tab lifecycle, auto-minimizing 60fps sidebar, address bar with search suggestions, SQLite history, session restore, and context menus.
- **Ad & Tracker Blocking**: Built-in `adblock-rust` engine with `WebResourceRequested` blocking, cosmetic/scriptlet injection, Shield panel, and 4-layer YouTube ad-blocking.
- **Multi-Profile & Private Mode**: Isolated profile storage, 3D profile switcher wheel, and exclusive private window theme.
