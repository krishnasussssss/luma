# Lumen Browser for Android (`andriod build`)

A native Android edition of **Lumen Browser** built in **Kotlin + Jetpack Compose + Android System WebView (`androidx.webkit`)**, designed to adapt automatically to every Android phone, foldable, and tablet screen size while staying lightweight and fast.

## Engine Choice (Android Only)
- **Android System WebView + `androidx.webkit`** (desktop Windows WebView2 and macOS WKWebView are untouched).
- Pre-installed on Android for a tiny APK size (~3–6 MB), instant startup, hardware acceleration, algorithmic dark mode, Safe Browsing, native OAuth pop-ups (`onCreateWindow`), fullscreen HTML5 video, file uploads, and `shouldInterceptRequest` network ad-blocking.

## Adaptive Phone & Tablet UI
- **Compact Phones (`< 600dp`):** Bottom frosted pill address bar, tab counter pill, Bookmark Book button, and thumb-friendly action menu for one-handed use.
- **Tablets & Foldables (`>= 600dp`):** Unified top chrome with scrollable horizontal tab strip, address bar, and side-by-side **Split View** toggle.
- **Edge-to-Edge Auto-Resolution:** Respects status bars, navigation bars, cutouts, and on-screen keyboard (`imePadding`) across any resolution and orientation.

## Included Lumen Features
- **Lumen Themes:** Light, Dark, System, and exclusive Private Mode (`#1A1D46` / `#3B3B5E` / `#D5B0B0`).
- **Translucent 3D Bookmark Book:** Swipeable perspective card deck with per-site brand color gradients, title, link, saved time, last visited time, search filter, and delete.
- **Ad & Tracker Shield + YouTube Shield:** Network-level blocking via `shouldInterceptRequest`, per-site toggle, live blocked counter, and YouTube ad-skip/hide script injection.
- **Multi-Tab Switcher & Collapsible Tab Groups:** Color-coded groups (8-color palette, rename, collapse/expand, ungroup) + private tabs.
- **Mobile Essentials:** Pull-to-refresh, Request Desktop Site, Share, Find in Page, DownloadManager integration, file upload picker, OAuth/sign-up pop-up windows, fullscreen HTML5 video, predictive Back navigation, session restore, and clear browsing data.

## Removed Desktop-Only Features
- Traffic-light close/minimize/maximize controls & snap layouts
- Auto-expanding desktop vertical hover sidebar
- Desktop Edge/Chrome `.crx` extension unpacking
- Local PC browser data importer & Windows `LumenSetup.exe` installer
- Desktop frame-timing HUD overlay

## Building the APK
### Local (Android Studio)
1. Open `andriod build` in **Android Studio**.
2. Let Gradle sync (JDK 17, Android SDK 35).
3. Run on a device/emulator or choose **Build → Build Bundle(s) / APK(s) → Build APK(s)**.

### Cloud (GitHub Actions)
A workflow is included at `.github/workflows/build-android.yml` to compile the APK automatically on `ubuntu-latest` with JDK 17.
