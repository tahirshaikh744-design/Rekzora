# Rekzora — Technical Audit (v2.0.0 Tauri v2 Migration)

**Project:** Rekzora — Open-Source Screen Recorder (NEURON TS LABS)  
**Maintainer:** Mohd Tahir Shaikh (`tahirshaikh744@gmail.com`)  
**Current Runtime:** **Tauri v2 + Rust** (`src-tauri/`, crate `rekzora` v2.0.0) · Vanilla HTML/CSS/JS Frontend (`src/`)  
**Targets:** Windows (`x86_64-pc-windows-msvc`), Linux (`x86_64-unknown-linux-gnu`), macOS (`aarch64-apple-darwin`, `x86_64-apple-darwin`)

---

## 1. Architecture Overview (Post-Migration)

Rekzora v2.0.0 completely retires the legacy Electron runtime (`main.js`, `preload.js`, `lib/`, `tests/`, `electron-builder`, Node.js) in favor of a self-contained Rust + Tauri v2 core while preserving the vanilla UI/UX in `src/`:

| Layer | Implementation |
|---|---|
| **Desktop Shell & Lifecycle** | `src-tauri/src/lib.rs` & `main.rs` — single-instance enforcement, system tray + close-to-tray, global hotkeys, async window controls, `floating` & `region` child windows |
| **Capability & IPC Guard** | `src-tauri/capabilities/{main,floating,region}.json` + `src-tauri/src/guard.rs` (`WindowRole::{Main, Floating, Region}`) + `src/tauri-bridge.js` |
| **Capture & Audio Engine** | `src-tauri/src/capture.rs` — `xcap` 0.11 screen/window/region capture, `cpal` 0.18 mic + Windows WASAPI loopback, RGBA→I420 conversion, pure-Rust `vp8-encoder` + `opus1` |
| **WebM Muxer & Integrity** | `src-tauri/src/webm_muxer.rs` & `webm_check.rs` — streaming `V_VP8` + `A_OPUS` Clusters with monotonic pause-adjusted timestamps, `sync_data()` flush, and EBML structure verification |
| **Library & Crash Recovery** | `src-tauri/src/library.rs`, `manifest.rs`, `recording_session.rs` — opaque `r_[a-z0-9]{12}` IDs, cross-volume `finalize_move`, disk manifests for crash-recovered takes |
| **Settings & Atomic Persistence** | `src-tauri/src/settings_schema.rs` & `json_store.rs` — strict schema validation, coerce-to-default on corruption, atomic `.tmp` writes with `.bak` recovery |
| **OS Integration & Sharing** | `src-tauri/src/platform.rs`, `share.rs`, `sources.rs` — `SHOpenFolderAndSelectItems` reveal, Quick Share / desktop launcher discovery, high-DPI logical `DisplayBounds` |
| **Custom Streaming Protocol** | `rekzora-video` scheme (`http://rekzora-video.localhost/<id>/video` on Windows, `rekzora-video://<id>/video` elsewhere) with strict `200`/`206` Byte Range handling |

---

## 2. Trust Boundary & Security Verification

1. **Zero Renderer Filesystem/Process Control:** Frontend JavaScript only exchanges opaque `r_[a-z0-9]{12}` recording IDs, opaque manifest IDs, and `ShareRegistry` app IDs. Raw paths and arbitrary executable strings never traverse IPC into filesystem or `Command::new` sinks.
2. **Least-Privilege Window Roles:** `guard.rs` enforces that `floating` and `region` windows can only invoke their narrow actions (`float_action`, `region_done`/`region_cancel`, `app_log`), matching `capabilities/{floating,region}.json`.
3. **Launcher Injection Mitigation (`share.rs`):** Launcher binaries are discovered and stored server-side during OS scanning (`Start Menu .lnk` + Registry on Windows, `/Applications` on macOS, `PATH` on Linux), stripped of helper/updater EXEs (e.g. `.vbs`, uninstallers, updaters), checked for NUL/newline injection, and prioritized cleanly.
4. **Atomic Persistence & Input Validation (`settings_schema.rs`, `json_store.rs`):** Invalid or unknown config keys are stripped; save paths reject NUL bytes and relative paths; corrupt primary JSON falls back cleanly to `.bak`.
5. **Strict Media Streaming (`lib.rs`):** Video playback handles only library-owned IDs and rejects invalid Byte Ranges properly (returning full `200` when no Range is requested and valid `206` with `Content-Range` when ranged).

---

## 3. Reliability & Bug Fixes Verified in Tauri Migration

- **Non-Blocking UI Commands:** Window minimize/maximize/close and capture stop/finalize commands execute asynchronously so UI threads remain responsive under active encoding.
- **Playable Recordings & Crash Recovery:** Synchronized monotonic presentation clock across pause/resume (`capture.rs`) + valid `WebmMuxer` Clusters + periodic `sync_data()` flush ensure saved and crash-recovered `.webm` files play cleanly without corrupt seeking or stalled frames.
- **Windows Path Reveal & WebView2 Playback:** Explicit `SHOpenFolderAndSelectItems` highlighting (`platform.rs`) and `http://rekzora-video.localhost/<id>/video` URI handling resolved broken Show in Folder / player seeking paths.
- **High-DPI Floating Toolbar & Region Picker:** Physical-to-logical pixel scaling (`sources.rs`) and monitor work-area clamping (`compute_float_logical_pos` in `lib.rs`) keep region overlays aligned and ensure the floating control bar always spawns visibly on screen.

---

## 4. Third-Party Licensing Audit

- Root source: **MIT License** (`LICENSE`).
- Bundled pure-Rust codec (`vp8-encoder` / `vp8-decoder` 0.1.x): **BSD-3-Clause (RFC 6386)** copyright attribution explicitly included in `THIRD-PARTY-NOTICES.txt`.
- Windows NSIS installer displays `build/license.rtf` (`build/license.txt`) and runs `build/tauri-installer.nsh`.
