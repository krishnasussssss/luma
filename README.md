# Lumen Browser

A minimal, fast, macOS-inspired desktop web browser built in **Rust** with `tao`, `wry`, and **WebView2** (Windows).

## Features

- **Minimal Frosted UI & 60fps Motion**:
  - Auto-minimizing left tab sidebar with pinned tabs, drag-reorder, tab sleeping, and private windows (`#1A1D46` / `#3B3B5E` exclusive private theme).
  - Optical **Cursor Motion Blur** across browser chrome and web pages, with a live on/off toggle in `lumen://settings` (respecting system `prefers-reduced-motion`).
- **Built-in Ad & Tracker Blocking**:
  - Powered by `adblock-rust` with `WebResourceRequested` network blocking, cosmetic/scriptlet injection, per-site Shield controls, and 4-layer YouTube ad-blocking.
- **Interactive Downloads Vault (`lumen://downloads`)**:
  - Dedicated folder button in the top toolbar opening a 60fps Bento/grid Downloads Vault with directional motion blur, media/cover previews, inline video/audio playback, and file management.
- **Multi-Profile Support**:
  - Isolated profiles (cookies, history, downloads, and settings) with a 3D G-hold profile switcher wheel.
- **Import Browser Data**:
  - One-click import of browsing history and bookmarks/New Tab favorites from **Google Chrome**, **Microsoft Edge**, **Brave**, **Opera**, **Opera GX**, **Vivaldi**, **Arc**, **Mozilla Firefox**, **LibreWolf**, and **Zen Browser** (works even while the source browser is open).
- **Custom Windows Installer (`LumenSetup.exe`)**:
  - Editorial 3D book-spine installer with options for default search engine, custom install directory, and setting Lumen as the default browser.

## Internal Pages

- `lumen://newtab` — Minimal New Tab page with quick favorites
- `lumen://settings` — Search engine, appearance, cursor motion blur, profiles, import browser data, and history controls
- `lumen://downloads` — Interactive Downloads Vault
- `lumen://history` — Full searchable browsing history

## Building from Source (Windows)

### Prerequisites
- Rust toolchain (edition 2024, `rustc` >= 1.92)
- Visual Studio Build Tools (MSVC) + Windows 10/11 SDK (`rc.exe` is required by `build.rs`)
- Microsoft Edge WebView2 Runtime (pre-installed on Windows 10/11)

### Run & Test
```powershell
cargo test
cargo build --release
```

### Build Installer
```powershell
cd installer
cargo build --release
```

The compiled browser binary is output to `target/release/lumen.exe` and the setup executable to `installer/target/release/lumen-setup.exe` (distributed in releases as `LumenSetup.exe`).
