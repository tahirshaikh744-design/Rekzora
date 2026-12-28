# Rekzora

**An open-source, offline-first screen recorder built with Tauri v2 and Rust for Windows, macOS, and Linux.**  
Made by **NEURON TS LABS** · Author: **Mohd Tahir Shaikh** (`tahirshaikh744@gmail.com`)

[![MIT License](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/github/v/release/tahirshaikh744-design/rekzora)](RELEASE-NOTES.md)

Rekzora v2.0.0 is completely migrated from Electron + Node.js (`v1.0.x`) to **Tauri v2 + Rust**, shrinking the Windows release executable to **14.6 MB**, eliminating the bundled Chromium/Node runtime, and expanding target platforms to Windows, macOS, and Linux while keeping 100% of the vanilla HTML/CSS/JS user interface and existing Windows user data.

> See [MIGRATION.md](MIGRATION.md) for the complete Electron → Tauri v2 architecture breakdown and module mapping.

---

## Screenshots

| Record & Preview | Source Picker |
|---|---|
| ![Record screen](docs/screenshots/record.png) | ![Source picker](docs/screenshots/picker.png) |

| Recordings Library & Player | Settings |
|---|---|
| ![Library view](docs/screenshots/library.png) | ![Settings view](docs/screenshots/settings.png) |

---

## Highlights

- **Tiny Native Footprint:** Built on **Tauri v2 + Rust** using your OS's native WebView (**WebView2** on Windows, **WebKitGTK** on Linux, **WKWebView** on macOS) — producing a **14.6 MB** standalone Windows executable (`rekzora.exe`).
- **Offline-First & Private:** Zero accounts, zero telemetry, zero outbound network connections. All recordings, manifests, and settings stay locally on disk.
- **Screen, Window & Region Capture:** Pure-Rust screen/window/custom-region capture powered by `xcap` (`0.11`) with a non-focusable always-on-top floating control bar (`Pause`, `Resume`, `Stop`). *(Webcam Picture-in-Picture compositing is not yet implemented in the native Rust engine.)*
- **Pure-Rust VP8 + Opus Recording Engine:** Encodes real-time `V_VP8` video (`vp8-encoder`, RFC 6386) and `A_OPUS` 48 kHz stereo audio (`cpal` + Windows WASAPI loopback) directly through a custom streaming `WebmMuxer` with periodic `sync_data()` disk flushes.
- **Crash-Safe Recovery:** Active sessions write atomic crash-recovery manifests alongside streaming `.webm` chunks. Interrupted recordings can be recovered or discarded cleanly on next launch.
- **Inbuilt Library, Seekable Player & Quick Share:** Opaque `r_*` library IDs, strict `200`/`206` HTTP Byte Range streaming via custom `rekzora-video` protocol (supporting both new VP8 and legacy VP9 `.webm` files), native drag-out (`drag` crate), `Show in Folder`, and direct **Quick Share / LocalSend / Nearby Share** launcher detection.
- **Dark & Light Themes + Custom Shortcuts:** Instant theme switch, customizable global hotkeys (`F9` toggle record, `F10` pause/resume by default; configurable to `F8`–`F12`), and optional close-to-tray behavior.

---

## Electron → Tauri v2 Migration Summary (v1.0 → v2.0.0)

| Aspect | Electron v1.0.x | Tauri v2 v2.0.0 |
|---|---|---|
| **Runtime** | Bundled Electron + Chromium + Node.js | **Tauri v2 + Rust** + OS native WebView |
| **OS Support** | Windows only | **Windows, macOS (`arm64` & `x64`), Linux** |
| **Windows Binary Size** | ~106–116 MB (`electron-builder`) | **14.62 MB** portable / **3.55 MB** NSIS setup |
| **Capture & Audio** | `desktopCapturer` + browser `MediaRecorder` (`VP9`) | Native Rust thread: `xcap` + `cpal` (WASAPI loopback) + `vp8-encoder` + `opus1` + streaming `WebmMuxer` (`V_VP8` / `A_OPUS`) |
| **Security & IPC** | `main.js` + `preload.js` | Per-window Tauri capabilities (`capabilities/{main,floating,region}.json`) + `guard.rs` `WindowRole` + `src/tauri-bridge.js` |
| **Test Suite** | Legacy JS tests (`node --test`) | `cargo test` (**25 Rust unit & security tests**) |
| **Existing User Data** | `%APPDATA%\Rekzora` | **100% preserved** (`%APPDATA%\Rekzora` + legacy VP9 `.webm` playback) |

Full migration guide: **[MIGRATION.md](MIGRATION.md)**.

---

## Quality, Resolution & Bitrate Behavior

Capture encoding is handled natively in `src-tauri/src/capture.rs`:

- **Container & Codecs:** `WebM` (`V_VP8` video + `A_OPUS` 48 kHz stereo audio). Legacy Electron-era `VP9` `.webm` files continue playing cleanly in the inbuilt player.
- **Resolution Presets:** `auto` caps the long edge at **1920 px** (`1080p` ceiling) for smooth real-time pure-Rust VP8 frame pacing. Explicit `240p`, `360p`, `480p`, `720p`, `1080p`, `1440p` (2560 px), and `2160p` (3840 px) presets are selectable in Settings.
- **Quality Presets:** `low` (2.5 Mbps), `medium` (5.5 Mbps), `high` (10.0 Mbps), and `ultra` (18.0 Mbps) base bitrates at 1080p, scaled proportionally by pixel area (`max(factor, 0.4)`) and clamped between **1.2 Mbps** and **32.0 Mbps**.
- **Frame Rates:** `24`, `30`, and `60` FPS.

---

## Where Data Is Stored

Rekzora uses OS-standard directories without storing anything remotely:

| OS | Settings, Library Index & Crash Temp | Default Recordings Output |
|---|---|---|
| **Windows** | `%APPDATA%\Rekzora\` (`settings.json`, `library.json`, `recordings-tmp\`) | `%USERPROFILE%\Videos\Rekzora Recordings\` |
| **macOS** | `~/Library/Application Support/Rekzora/` | `~/Movies/Rekzora Recordings/` |
| **Linux** | `$XDG_CONFIG_HOME/rekzora/` (`~/.config/rekzora/`) | `$XDG_VIDEOS_DIR/Rekzora Recordings/` (`~/Videos/Rekzora Recordings/`) |

---

## Building from Source (No Node.js Required)

### Prerequisites
- **Rust stable toolchain** (`rustup` / `cargo`)
- **Windows:** Edge WebView2 Runtime + MSVC C++ Build Tools
- **Linux (Ubuntu/Debian):**
  ```bash
  sudo apt-get update && sudo apt-get install -y \
    build-essential pkg-config libclang-dev \
    libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf \
    xdg-utils libfuse2 squashfs-tools libxdo-dev libssl-dev \
    libasound2-dev libx11-dev libxcb1-dev libxrandr-dev \
    libwayland-dev libgbm-dev libegl-dev libpipewire-0.3-dev libspa-0.2-dev libdbus-1-dev
  ```
- **macOS:** Xcode Command Line Tools (`xcode-select --install`)

### Run Tests & Build

```powershell
# Run all 25 Rust unit & security tests
cargo test --manifest-path src-tauri\Cargo.toml

# Build Windows Setup + Portable EXEs + SHA256SUMS.txt in dist\
# (Add -CleanTarget to remove src-tauri\target afterward for a clean repo folder)
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build.ps1
```

Or run Tauri directly during development:
```bash
cd src-tauri
cargo tauri dev
```

---

## Project Structure

```text
.
├── .github/workflows/release.yml   # 4-target CI release matrix (Win, Linux, macOS x64/ARM64)
├── assets/                         # App & tray icons (icon.ico, icon.png, icon-32.png)
├── build/
│   ├── license.txt                 # Privacy Policy & EULA source text
│   ├── license.rtf                 # RTF EULA rendered by Windows NSIS installer
│   └── tauri-installer.nsh         # NSIS cleanup/install hook
├── docs/                           # Technical audit, test report, release checklist, screenshots
├── scripts/                        # PowerShell build, icon & git-release helpers
├── src/                            # Zero-build vanilla HTML/CSS/JS frontend
│   ├── tauri-bridge.js             # Role-scoped window.rekzora IPC compatibility layer
│   ├── renderer/                   # Main UI (record, library, settings, player, quick share)
│   ├── floating/                   # Always-on-top mini recording control bar
│   └── region/                     # High-DPI region selection overlay
├── src-tauri/                      # Rust + Tauri v2 backend crate (`rekzora` v2.0.0)
│   ├── Cargo.toml                  # Pure-Rust deps (xcap, cpal, vp8-encoder, opus1, drag, tauri v2)
│   ├── tauri.conf.json             # Bundle identity, window config, NSIS config
│   ├── capabilities/               # Per-window ACLs (main.json, floating.json, region.json)
│   └── src/                        # capture, sources, webm_muxer, webm_check, library, guard, share, platform...
├── CONTRIBUTING.md
├── LICENSE                         # MIT License (source)
├── MIGRATION.md                    # Complete Electron -> Tauri v2 migration guide
├── RELEASE-NOTES.md
├── RELEASE.md
├── SECURITY.md
└── THIRD-PARTY-NOTICES.txt         # BSD-3-Clause RFC 6386 attribution (vp8-encoder / vp8-decoder)
```

---

## Licenses & Attributions

- Source code is licensed under the **[MIT License](LICENSE)**.
- Binary installer terms & offline privacy statement are in [`build/license.txt`](build/license.txt).
- Pure-Rust VP8 codec (`vp8-encoder` / `vp8-decoder`) BSD-3-Clause RFC 6386 notice is in [`THIRD-PARTY-NOTICES.txt`](THIRD-PARTY-NOTICES.txt).
