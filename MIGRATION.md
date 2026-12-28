# Rekzora Electron → Tauri v2 Migration Guide

**Version:** `2.0.0` · **Maintainer:** Mohd Tahir Shaikh (**NEURON TS LABS**)  
**Targets:** Windows (`x86_64-pc-windows-msvc`), Linux (`x86_64-unknown-linux-gnu`), macOS (`aarch64-apple-darwin`, `x86_64-apple-darwin`)

Rekzora v2.0.0 migrates the entire desktop runtime and recording engine from **Electron + Node.js (`v1.0.x`)** to **Tauri v2 + Rust**, while preserving the vanilla HTML/CSS/JS user interface and existing Windows user data.

---

## 1. Architecture Comparison (Before vs After)

| Area | Electron Baseline (v1.0.x) | Tauri v2 Architecture (v2.0.0) |
|---|---|---|
| **App Runtime** | Bundled Chromium + Node.js (`electron`) | Native OS WebView (**WebView2** on Windows, **WebKitGTK** on Linux, **WKWebView** on macOS) + Rust backend |
| **Platform Support** | Windows only | Windows, Linux, macOS |
| **Compiled Windows Binary Size** | ~106–116 MB (`electron-builder` setup/portable) | **14.62 MB** portable (`Rekzora-Portable-2.0.0.exe`) / **3.55 MB** setup (`Rekzora-Setup-2.0.0.exe`) |
| **Node.js Dependency** | Required Node 22+ & `npm install` | **Zero Node.js dependency** — pure Rust (`cargo`) + static frontend (`src/`) |
| **IPC & Security Boundary** | `main.js` + `preload.js` (`ipcMain`/`ipcRenderer`) | Tauri v2 `#[tauri::command]` handlers + capability files (`src-tauri/capabilities/{main,floating,region}.json`) + runtime `WindowRole` checks (`guard.rs`) + `src/tauri-bridge.js` |
| **Screen & Window Capture** | Electron `desktopCapturer` + Chromium `getDisplayMedia` | Pure-Rust `xcap` (`0.11`) screen, window, and custom region capture |
| **Audio Capture** | Browser `getUserMedia` / desktop audio constraint | Pure-Rust `cpal` (`0.18`) microphone capture + Windows WASAPI system-audio loopback |
| **Media Encoding & Muxing** | Renderer Chromium `MediaRecorder` (`VP9` / `Opus`) streaming base64 chunks over IPC | Native Rust thread encoding `V_VP8` (`vp8-encoder`) + `A_OPUS` (`opus1` 48 kHz stereo) into streaming `WebmMuxer` (`webm_muxer.rs`) with periodic `sync_data()` flushes |
| **Video Streaming Protocol** | Electron `protocol.handle('rekzora-video', ...)` | Tauri `register_uri_scheme_protocol("rekzora-video", ...)` serving strict `200`/`206` Byte Range responses (`http://rekzora-video.localhost/<id>/video` on Windows, `rekzora-video://<id>/video` on macOS/Linux) |
| **Drag-and-Drop to Other Apps** | `webContents.startDrag` | Native `drag` crate (`app_drag_start`) with `assets/icon-32.png` drag icon |
| **File Reveal & Quick Share** | Electron `shell.showItemInFolder` + `spawn` via PowerShell script | Win32 `SHOpenFolderAndSelectItems` (`platform.rs`) / `open` / `xdg-open` + launcher-prioritized scan in `share.rs` (Start Menu `.lnk` + Registry + Quick Share paths on Windows, `/Applications` on macOS, `PATH` on Linux) |
| **Test Suite** | JS `node --test` scripts | `cargo test` — **25 Rust unit & security tests** covering guard, schema, atomic store, canonical containment, WebM muxer/validator (`Duration` patch + 8-byte VINT), capture validation & linear resampling, range protocol, share launcher filtering, and high-DPI clamping |
| **Installer & CI** | `electron-builder` + `build/installer.nsh` | `tauri-apps/tauri-action@v0` + `build/tauri-installer.nsh` + 4-target GitHub Actions matrix (`.github/workflows/release.yml`) |

---

## 2. Repository File Mapping

### Removed Legacy Electron & Node Files
All obsolete Electron/Node artifacts were removed from the repository:
- `main.js`, `preload.js`, `lib/`, `tests/`
- `package.json`, `package-lock.json`
- `Start-Rekzora.bat`, `build.cmd`, `build/installer.nsh`
- `scripts/smoke-run.bat`, `scripts/test-quickshare.js`, `scripts/take-screenshots.cjs`, `scripts/make-checksums.cjs`, `scripts/make-license-rtf.cjs`

### New Rust & Tauri v2 Backend (`src-tauri/`)
| Module / Config | Responsibility |
|---|---|
| `src-tauri/Cargo.toml` | Crate manifest (`rekzora` v2.0.0), pure-Rust dependencies, release profile (`opt-level = 3`, `lto = "thin"`, `strip = true`) |
| `src-tauri/tauri.conf.json` | App identity (`com.neurontslabs.rekzora`), main window config, custom NSIS hook (`../build/tauri-installer.nsh`) & EULA (`../build/license.rtf`) |
| `src-tauri/capabilities/{main,floating,region}.json` | Least-privilege Tauri v2 ACL capabilities per window label |
| `src-tauri/src/lib.rs` & `main.rs` | Tauri setup, tray menu, global hotkeys, single-instance focus, close-to-tray behavior, async window commands, custom `rekzora-video` Byte Range handler, floating & region windows |
| `src-tauri/src/capture.rs` | Native capture loop (`xcap`), mic + WASAPI loopback (`cpal`), active pause-offset clock, RGBA→I420 conversion, `vp8-encoder` + `opus1` encoding, buffered streaming `WebmMuxer`, periodic `sync_data()`, JPEG thumbnail generation |
| `src-tauri/src/sources.rs` | Enumerates displays/windows and computes logical `DisplayBounds` adjusted by monitor `scale_factor` |
| `src-tauri/src/webm_muxer.rs` | Streaming EBML/WebM writer emitting `V_VP8` and optional `A_OPUS` tracks with `CodecDelay`, `SeekPreRoll`, `OpusHead`, and strictly monotonic Cluster/SimpleBlock timestamps |
| `src-tauri/src/webm_check.rs` | EBML vint & WebM Cluster validator used for finalization and crash recovery |
| `src-tauri/src/recording_session.rs` | State machine (`CREATED` → `RECORDING` / `PAUSED` → `FINALIZED` / `FAILED`) and owner checks |
| `src-tauri/src/library.rs` | Opaque `r_[a-z0-9]{12}` recording IDs, cross-volume safe `finalize_move`, disk-backed `library.json`, recoverable session scan |
| `src-tauri/src/manifest.rs` | Atomic crash-recovery manifests stored alongside temporary `.webm` files |
| `src-tauri/src/settings_schema.rs` & `json_store.rs` | Schema validation + atomic `.tmp` write with `.bak` corruption recovery |
| `src-tauri/src/guard.rs` | Runtime `WindowRole::{Main, Floating, Region}` authorization |
| `src-tauri/src/share.rs` | Safe launcher registry (`ShareRegistry`), helper-EXE filtering (`.vbs`, uninstallers, updaters), Quick Share launcher prioritization |
| `src-tauri/src/platform.rs` | Per-OS paths, Windows AppUserModelID, `SHOpenFolderAndSelectItems` file reveal, `OpenWith.exe`, folder open |

### Preserved Frontend (`src/`) + Compatibility Adapter
- `src/tauri-bridge.js` exposes the exact `window.rekzora` API shape previously injected by Electron's `preload.js`, scoped dynamically by window label (`main`, `floating`, `region`).
- `src/renderer/{index.html,app.js,recorder.js,styles.css}`, `src/floating/`, and `src/region/` retain the exact UI/UX architecture without visual redesign.

---

## 3. Data & Recording Compatibility for Existing Users

Existing Windows v1.0 users upgrading to v2.0.0 keep everything automatically:
- **Settings & Library Location (Windows):** Remains `%APPDATA%\Rekzora\` (`settings.json`, `library.json`, `recordings-tmp\`).
- **Default Output Folder (Windows):** Remains `%USERPROFILE%\Videos\Rekzora Recordings\`.
- **Legacy VP9 `.webm` Playback:** Old `.webm` files recorded in Electron (VP9/Opus) continue playing cleanly in the inbuilt player alongside new VP8/Opus `.webm` files.
- **Cross-Platform Storage Paths (New):**
  - **macOS:** `~/Library/Application Support/Rekzora/` & `~/Movies/Rekzora Recordings/`
  - **Linux:** `$XDG_CONFIG_HOME/rekzora/` (or `~/.config/rekzora/`) & `$XDG_VIDEOS_DIR/Rekzora Recordings/` (or `~/Videos/Rekzora Recordings/`)

---

## 4. Video Encoding, Audio & Reliability Changes

- **Video Codec:** `V_VP8` via pure-Rust `vp8-encoder` (RFC 6386, BSD-3-Clause licensed — see `THIRD-PARTY-NOTICES.txt`).
- **Auto Resolution Cap:** `auto` caps the long edge at **1920 px** (`1080p` ceiling) for smooth real-time pure-Rust VP8 frame pacing; explicit `240p` through `2160p` (4K) presets remain selectable in Settings.
- **Bitrate Scaling (`compute_bitrate` in `src-tauri/src/capture.rs`):**
  - `low`: 2.5 Mbps · `medium`: 5.5 Mbps · `high`: 10.0 Mbps · `ultra`: 18.0 Mbps at 1080p, scaled proportionally by pixel area (`max(factor, 0.4)`) and clamped between **1.2 Mbps** and **32.0 Mbps**.
- **Synchronized A/V Clock & Pause Handling:** Pause durations are subtracted from the monotonic presentation clock, keeping audio and video synchronized across pause/resume cycles and preventing unplayable timestamps.
- **Crash-Safe Flushing:** `WebmMuxer` flushes and calls `sync_data()` periodically during capture, ensuring interrupted recordings remain valid WebM containers for next-launch recovery.
- **High-DPI Multi-Monitor Positioning:** Window bounds convert physical pixels via monitor `scale_factor` so region selection overlays and the floating control bar align accurately and clamp inside the target monitor's work area (`compute_float_logical_pos`).

---

## 5. Verification Status Across Platforms

- **Windows (`x86_64-pc-windows-msvc`):** Locally verified with `cargo test` (**25/25 passing**), `scripts\build.ps1 -StopRunning` (**0 warnings**, `Rekzora-Portable-2.0.0.exe` `14.62 MB` + `Rekzora-Setup-2.0.0.exe` `3.55 MB`), and interactive runtime verification (recording, pause/resume/stop, crash recovery playback, inbuilt player seeking, Show in Folder, Quick Share, floating toolbar, window controls).
- **Linux (`x86_64-unknown-linux-gnu`) & macOS (`aarch64-apple-darwin`, `x86_64-apple-darwin`):** Implemented with cross-platform crates (`xcap`, `cpal`, `drag`, `tauri`) and configured in `.github/workflows/release.yml`, running CI `cargo test` and Tauri bundling on GitHub Actions runners (not locally executed on physical Linux/macOS hardware).
