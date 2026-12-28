# Rekzora Release Notes

## v2.0.0 — Tauri v2 Migration & Reliability Release

**Brand:** NEURON TS LABS · **Author:** Mohd Tahir Shaikh (`tahirshaikh744@gmail.com`)  
**Platforms:** Windows (`x86_64`), Linux (`x86_64`), macOS (`arm64` & `x64`)

---

### Major Changes: Electron → Tauri v2 + Rust Migration

Rekzora v2.0.0 replaces the Electron + Node.js runtime (`v1.0.x`) with a **pure-Rust Tauri v2 backend (`src-tauri/`)** while preserving the vanilla HTML/CSS/JS frontend (`src/`) and existing Windows user data:

- **Massive Size Reduction:** Standalone Windows executable dropped from ~106–116 MB to **14.62 MB** (`Rekzora-Setup-2.0.0.exe` NSIS installer is **3.55 MB**).
- **Zero Node.js Runtime Dependency:** All screen capture, audio capture, video/audio encoding, container muxing, file management, and platform integrations execute natively in Rust.
- **Cross-Platform Support:** Added Linux (`x86_64-unknown-linux-gnu`) and Apple Silicon/Intel macOS (`aarch64-apple-darwin`, `x86_64-apple-darwin`) CI targets alongside Windows via `.github/workflows/release.yml`.
- **Role-Scoped Compatibility Bridge:** `src/tauri-bridge.js` + per-window Tauri capabilities (`capabilities/{main,floating,region}.json`) + runtime `WindowRole` guards (`guard.rs`) preserve `window.rekzora` without exposing raw file paths or arbitrary commands to frontend scripts.
- **Seamless Windows Upgrade Path:** Settings, library metadata (`%APPDATA%\Rekzora`), default output folder (`%USERPROFILE%\Videos\Rekzora Recordings`), and playback of legacy Electron-era VP9 `.webm` files all continue working out of the box.

> Full architectural comparison and file-by-file mapping: [MIGRATION.md](MIGRATION.md).

---

### Native Capture, Encoding & Runtime Bug Fixes Included in v2.0.0

1. **Responsive Window Controls & Capture Threading (`lib.rs`, `capture.rs`):**
   - Converted window control commands and long-running native stop/finalize operations to non-blocking `async` commands so minimize, maximize, close-to-tray, pause, resume, and stop never freeze the UI.
2. **Reliable Stop/Save & Playable Crash Recovery (`capture.rs`, `webm_muxer.rs`):**
   - Fixed pause/resume clock offsets so WebM timestamps remain strictly monotonic across pause/resume cycles instead of jumping or breaking playback.
   - Added periodic `BufWriter` flushes + `sync_data()` + finalized Duration/EBML checks so both finished recordings and crash-recovered takes open cleanly and seek reliably.
3. **Inbuilt Player Seeking, Show in Folder & Quick Share (`lib.rs`, `platform.rs`, `share.rs`):**
   - Fixed Windows WebView2 protocol parsing (`http://rekzora-video.localhost/<id>/video`) and enforced strict `200`/`206` Byte Range responses for smooth seeking in the inbuilt player.
   - Replaced path-mismatch reveal calls with Win32 `SHOpenFolderAndSelectItems` in `platform.rs` so **Show in Folder** highlights the exact video file in Explorer.
   - Hardened Quick Share discovery (`share.rs`) by filtering helper/updater binaries and prioritizing actual app launchers (Quick Share / Nearby Share / LocalSend / SHAREit / Telegram / etc.).
4. **High-DPI Floating Toolbar & Drag-Out (`lib.rs`, `sources.rs`, `capture.rs`):**
   - Converted monitor/region physical pixels cleanly via monitor `scale_factor`, and clamped the always-on-top mini floating toolbar inside the target monitor's work area (`compute_float_logical_pos`) so `Pause / Resume / Stop` stays visible across DPI-scaled and multi-monitor setups.

---

### Verification Summary

- `cargo test --manifest-path src-tauri\Cargo.toml`: **25 passed · 0 failed · 0 skipped** (`1.02s`) — covering guard ACLs, share filtering, settings schema validation (`..` rejection), atomic `.bak` store, canonical symlink containment & byte-for-byte copy verification, `WebmMuxer` (`Duration` patch + 8-byte VINT) + `webm_check`, recording state machine, crash manifest validation, strict source ID / FPS / crop bounds, linear 44.1→48 kHz mono/stereo resampling, live VP8 + Opus encode/mux/decode roundtrip, `200`/`206`/`416` video range protocol, Windows `localhost` URI parser, HTTPS/region validation, and high-DPI float clamping.
- `scripts\build.ps1 -StopRunning`: **0 warnings**, produced:
  - `dist\Rekzora-Portable-2.0.0.exe` (`14.62 MB`, SHA-256: `4c8dbd129b8ddb06e4e7f88b945a415c962127602155e2b113b4d2f086390525`)
  - `dist\Rekzora-Setup-2.0.0.exe` (`3.55 MB`, SHA-256: `36f5cfe5cdeac2984f252b6b3e4a2e29bf702633c41f04754dd1eb7509e549f9`)
- Cross-platform Linux & macOS targets compile and run tests via `.github/workflows/release.yml` on GitHub Actions runners (locally verified on Windows host).

---

## v1.0.0 — Initial Electron Release (Superseded)

- First public Electron 38.8.6 release for Windows (now superseded by Tauri v2 v2.0.0).
