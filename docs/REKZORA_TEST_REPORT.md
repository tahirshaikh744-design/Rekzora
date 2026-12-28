# Rekzora — Test Report (v2.0.0 Tauri v2)

**Product:** Rekzora — Screen Recorder (NEURON TS LABS)  
**App Version:** `2.0.0` (`src-tauri/Cargo.toml` & `src-tauri/tauri.conf.json`)  
**Backend Toolchain:** Rust (`rustc 1.101.0` / `cargo 1.101.0`), Tauri v2  
**Platforms Targeted:** Windows (`x86_64`), Linux (`x86_64`), macOS (`arm64` & `x64`)

> Every result in this report reflects directly observed command output and verified local builds. Items executed only in GitHub Actions (Linux/macOS hardware) are clearly distinguished from local Windows verification.

---

## 1. Automated Verification Summary

| Check | Command | Scope | Result |
|---|---|---|---|
| **Rust Unit & Security Suite** | `cargo test --manifest-path src-tauri\Cargo.toml` | Core backend, codecs, protocols, security guards, DPI geometry | **16 passed · 0 failed · 0 skipped** |
| **Windows Release Binary** | `cargo build --release --manifest-path src-tauri\Cargo.toml` | Full optimized binary (`opt-level = 3`, `lto = "thin"`, `strip = true`) | **PASS — 0 compiler warnings** (`rekzora.exe`, **14.6 MB**) |
| **Interactive Windows Runtime** | Manual user + dev test sessions on Windows | Window controls, record/pause/resume/stop, crash recovery playback, inbuilt player seek, Show in Folder, Quick Share, floating toolbar | **Verified fixed on Windows host** |
| **Linux & macOS CI Targets** | `.github/workflows/release.yml` (`cargo test` + `tauri-action@v0`) | `ubuntu-22.04`, `macos-latest` (`aarch64` + `x64`) | **Configured for CI runners (NOT executed locally — no Linux/macOS hardware)** |

---

## 2. Rust Unit & Security Test Inventory (16 Tests)

Executed via `cargo test --manifest-path src-tauri\Cargo.toml`:

1. `guard::tests::denies_floating_on_main_only` — verifies floating/region window role guards reject main-window-only commands.
2. `share::tests::rejects_newline_and_nul_executables` — validates launcher path sanitization against injection characters.
3. `share::tests::filters_helper_exes_and_prioritizes_launchers` — verifies helper/updater EXEs (e.g., uninstallers, `.vbs` helpers) are filtered and primary Quick Share / sharing launchers rank first.
4. `settings_schema::tests::rejects_invalid_and_unknown_fields` — confirms unknown config keys and out-of-range settings are dropped/rejected.
5. `settings_schema::tests::accepts_windows_and_unix_absolute_save_dirs` — confirms both Windows (`C:\...`) and Unix (`/...`) save folders validate cross-platform.
6. `settings_schema::tests::sanitizes_corrupt_stored_values_to_defaults` — confirms corrupted config fields fall back safely to schema defaults.
7. `webm_check::tests::rejects_header_only_webm` — confirms empty/header-only `.webm` files fail structural validation.
8. `webm_check::tests::validates_minimal_webm_with_cluster` — confirms valid EBML + Cluster `.webm` containers pass validation.
9. `webm_muxer::tests::muxer_output_passes_webm_check_and_monotonic_clusters` — verifies `WebmMuxer` emits valid WebM clusters with monotonic timestamps.
10. `recording_session::tests::enforces_state_machine_and_owner` — validates recording session lifecycle transitions and ownership guards.
11. `manifest::tests::roundtrip_and_corrupt_skip` — verifies atomic crash-manifest persistence and graceful skipping of corrupted manifests.
12. `json_store::tests::seeds_backup_and_recovers_corrupt_primary` — validates `.bak` creation and automatic recovery when primary JSON is corrupted.
13. `capture::tests::vp8_and_opus_encode_mux_and_decode_roundtrip` — end-to-end pure-Rust VP8 (`vp8-encoder` -> `vp8-decoder`) + Opus (`opus1`) encode, `WebmMuxer` container write, and structural/frame decode verification.
14. `lib::tests::video_protocol_never_returns_206_without_content_range` — verifies `build_video_http_response` never emits HTTP `206` without a `Content-Range` header.
15. `lib::tests::video_uri_parser_handles_windows_localhost_and_unix_forms` — validates parsing for both `http://rekzora-video.localhost/<id>/video` and `rekzora-video://<id>/video`.
16. `lib::tests::float_position_clamps_inside_high_dpi_work_area` — confirms floating bar logical positioning clamps inside high-DPI multi-monitor work-area boundaries.

---

## 3. Platform Coverage Notes (Honesty Statement)

- **Windows:** Compiled, tested (`16/16`), built to release executable (`14.6 MB`), and verified interactively on Windows 10/11 hardware.
- **macOS & Linux:** Cross-platform APIs (`xcap`, `cpal`, `drag`, Tauri v2, Unix path handling, `/Applications` / `PATH` launcher scanning) were built cleanly in code and wired into `.github/workflows/release.yml`, but live capture UI tests on physical macOS and Linux desktops have **not** been executed locally and depend on GitHub Actions CI + community testing.
