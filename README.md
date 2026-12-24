# Lumen Browser

**A fast, minimal, privacy-first desktop browser built in Rust.**

Lumen combines native OS performance (`tao`, `wry`, WebView2 on Windows, WKWebView on macOS) with a refined macOS-inspired interface, built-in ad & tracker blocking, tab groups, split view, and Edge/Chrome extension support — all in a ~5 MB binary.

---

## Why Switch to Lumen?

- **Lightweight & Instant, Not Bloated:** Built in Rust around the system's native web engine instead of bundling another 200 MB copy of Chromium. Low idle RAM, automatic background tab sleeping, and hardware-accelerated rendering.
- **Two Native Tab Layouts:** Keep the default **Vertical Sidebar** (auto-expanding rail with pinned tabs and circular group headers) or switch to **Horizontal Top Tabs** (tabs beside traffic lights, URL bar & utilities cleanly underneath) anytime in `lumen://settings`.
- **Built-in Ad & Tracker Shield:** Powered by `adblock-rust` with network-level blocking, cosmetic/scriptlet injection, per-site Shield controls, custom filter rules, and multi-layer YouTube ad-blocking — no extra setup required.
- **Side-by-Side Split View:** Compare pages, watch while reading, or code alongside docs with Chrome-style Split View and seamless URL/toolbar sync when clicking between panes.
- **Color-Coded Tab Groups:** Organize tabs into collapsible, color-coded groups with live rename and 8-color customization.
- **Extensions Ready:** Install extensions directly from **Microsoft Edge Add-ons** and the **Chrome Web Store**, or load unpacked extensions in `lumen://extensions`.
- **Privacy & Profiles Built In:** Isolated profiles with a 3D Profile Switcher wheel, dedicated Private Windows, local-first search suggestions (online suggestions off by default), and zero telemetry.
- **Smart Window Snapping:** Right-click the green **Maximize** button for instant Half, Third, Full, or preset-size (`960×640`, `1280×800`, `1440×900`) window layouts.
- **Easy Migration:** Import history and bookmarks from Chrome, Edge, Brave, Opera, Opera GX, Vivaldi, Arc, Firefox, LibreWolf, and Zen Browser in one click — even while those browsers are open.

---

## Key Features & Internal Pages

| Page | Purpose |
| :--- | :--- |
| `lumen://newtab` | Minimal New Tab with live history, bookmark & search suggestions |
| `lumen://settings` | Tab Layout (Vertical/Horizontal), Search Engine, Theme, Profiles, Data Import & Version |
| `lumen://downloads` | Downloads Vault with media previews and inline audio/video playback |
| `lumen://extensions` | Manage Edge/Chrome store and unpacked extensions |
| `lumen://history` | Full searchable browsing history |

Bookmarks open directly as a translucent 3D **Bookmark Book** overlay over the active tab from the toolbar button.

See [whats-new.md](whats-new.md) for the complete story of how Lumen evolved from `v0.1.0` to `v0.3.12`.

---

## Download & Install

Grab the latest release from the [GitHub Releases](https://github.com/krishnasussssss/luma/releases) page:
- **Windows Installer:** `LumenSetup.exe` (custom 3D book-spine installer with search engine & default-browser options)
- **Windows Portable:** `lumen.exe`
- **macOS:** `Lumen-macOS-universal.dmg`

---

## Building from Source

### Prerequisites (Windows)
- Rust toolchain (Edition 2024, `rustc` >= 1.92)
- Visual Studio Build Tools (MSVC) + Windows 10/11 SDK (`rc.exe` required for the installer)
- Microsoft Edge WebView2 Runtime (pre-installed on Windows 10/11)

### Test & Lint
```powershell
cargo test
cargo clippy --all-targets -- -D warnings
```

### Build Browser & Windows Installer
Run `build.bat` or build manually:
```powershell
cargo build --release
cd installer
cargo build --release
```
Outputs:
- Browser binary: `target/release/lumen.exe`
- Installer binary: `installer/target/release/lumen-setup.exe` (distributed as `LumenSetup.exe`)
