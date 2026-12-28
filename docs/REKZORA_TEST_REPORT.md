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
| **Rust Unit & Security Suite** | `cargo test --manifest-path src-tauri\Cargo.toml` | Core backend, codecs, protocols, security guards, DPI geometry | **25 passed · 0 failed · 0 skipped** (`0.70s`) |
| **Formatting (`rustfmt`)** | `cargo fmt --manifest-path src-tauri\Cargo.toml -- --check` | Code formatting across `src-tauri/` | **PASS — 0 diffs** |
| **Lint (`clippy`)** | `cargo clippy --manifest-path src-tauri\Cargo.toml --all-targets -- -D warnings` | Static analysis (all targets, warnings denied) | **PASS — 0 warnings, 0 errors** |
| **Supply-Chain Audit** | `cargo audit --file src-tauri\Cargo.lock` | 571 crates vs 1,695 RustSec advisories | **0 vulnerabilities** (4 informational `unmaintained` warnings: `chrono`, `zbus_names`, `zvariant`, `zvariant_derive`) |
| **Windows Setup + Portable Build** | `scripts\build.ps1 -StopRunning` | Full optimized binary (`opt-level = 3`, `lto = "thin"`, `strip = true`) + NSIS installer | **PASS — 0 warnings** (`Rekzora-Portable-2.0.0.exe` **14.62 MB**, `Rekzora-Setup-2.0.0.exe` **3.55 MB**) |
| **Interactive Windows Runtime** | Manual user + dev test sessions on Windows | Window controls, record/pause/resume/stop, crash recovery playback, inbuilt player seek, Show in Folder, Quick Share, floating toolbar | **Verified fixed on Windows host** |
| **Linux & macOS CI Targets** | `.github/workflows/release.yml` (`cargo test` + `tauri-action@v0`) | `ubuntu-22.04`, `macos-latest` (`aarch64` + `x64`) | **Configured for CI runners (NOT executed locally — no Linux/macOS hardware)** |

---

## 2. Rust Unit & Security Test Inventory (25 Tests)

Executed via `cargo test --manifest-path src-tauri\Cargo.toml`:

1. `guard::tests::denies_floating_on_main_only` — verifies floating/region window role guards reject main-window-only commands.
2. `share::tests::rejects_newline_and_nul_executables` — validates launcher path sanitization against injection characters.
3. `share::tests::filters_helper_exes_and_prioritizes_launchers` — verifies helper/updater EXEs (e.g., uninstallers, `.vbs` helpers) are filtered and primary Quick Share / sharing launchers rank first.
4. `settings_schema::tests::rejects_invalid_and_unknown_fields` — confirms unknown config keys and out-of-range settings are dropped/rejected.
5. `settings_schema::tests::accepts_windows_and_unix_absolute_save_dirs` — confirms Windows/Unix absolute save folders validate and rejects `..` / relative / NUL paths.
6. `settings_schema::tests::sanitizes_corrupt_stored_values_to_defaults` — confirms corrupted config fields fall back safely to schema defaults.
7. `webm_check::tests::rejects_header_only_webm` — confirms empty/header-only `.webm` files fail structural validation.
8. `webm_check::tests::validates_minimal_webm_with_cluster` — confirms valid EBML + Cluster `.webm` containers pass validation.
9. `webm_muxer::tests::muxer_output_passes_webm_check_and_monotonic_clusters` — verifies `WebmMuxer` emits valid WebM clusters with monotonic timestamps.
10. `webm_muxer::tests::muxer_encodes_large_vint_and_patches_duration` — verifies 5-byte EBML VINT encoding (>256 MB) and in-place `Duration` (`0x4489`) float64 patching.
11. `recording_session::tests::enforces_state_machine_and_owner` — validates recording session lifecycle transitions (including `Stopping -> Discarded`) and ownership guards.
12. `manifest::tests::roundtrip_and_corrupt_skip` — verifies atomic crash-manifest persistence and graceful skipping of corrupted manifests.
13. `manifest::tests::rejects_traversal_and_non_webm_temp_names` — blocks `..`, leading `.`, and non-`.webm` manifest filenames.
14. `library::tests::sanitize_name_and_library_id_validation` — validates filename sanitization and opaque `r_*` library ID grammar.
15. `library::tests::canonical_containment_and_copy_verification` — verifies canonical directory/symlink containment and byte-for-byte file comparison.
16. `library::tests::finalize_move_preserves_exact_content` — verifies `finalize_move` copies and preserves exact bytes across directories.
17. `json_store::tests::seeds_backup_and_recovers_corrupt_primary` — validates `.bak` creation and automatic recovery when primary JSON is corrupted.
18. `capture::tests::vp8_and_opus_encode_mux_and_decode_roundtrip` — end-to-end pure-Rust VP8 (`vp8-encoder` -> `vp8-decoder`) + Opus (`opus1`) encode, `WebmMuxer` container write, and structural/frame decode verification.
19. `capture::tests::strict_source_id_and_fps_validation` — enforces strict `screen:<u32>`/`window:<u32>` IDs, `24/30/60` FPS, and safe crop clamping on resolution shrink.
20. `capture::tests::linear_resampling_handles_44k1_and_mono_without_clipping` — verifies 44.1→48 kHz linear interpolation and mono→stereo duplication with `[-1.0, 1.0]` clamping.
21. `lib::tests::video_protocol_never_returns_206_without_content_range` — verifies `build_video_http_response` never emits HTTP `206` without a `Content-Range` header.
22. `lib::tests::video_protocol_rejects_malformed_ranges` — confirms malformed/out-of-bounds `Range` headers return `416 Range Not Satisfiable`.
23. `lib::tests::video_uri_parser_handles_windows_localhost_and_unix_forms` — validates parsing for both `http://rekzora-video.localhost/<id>/video` and `rekzora-video://<id>/video`.
24. `lib::tests::validates_source_ids_urls_and_region_rects` — verifies IPC validation on source IDs, external `https://` URLs, and region rects.
25. `lib::tests::float_position_clamps_inside_high_dpi_work_area` — confirms floating bar logical positioning clamps inside high-DPI multi-monitor work-area boundaries.

---

## 3. Platform Coverage Notes (Honesty Statement)

- **Windows:** Compiled, formatted (`rustfmt`), linted (`clippy -D warnings`), audited (`cargo audit`: 0 vulnerabilities), tested (`25/25`), and built into `dist\Rekzora-Portable-2.0.0.exe` (`14.62 MB`) and `dist\Rekzora-Setup-2.0.0.exe` (`3.55 MB`). Only independent media inspection (`ffprobe` / VLC / WMP) and 15–30 minute A/V drift measurements remain pending.
- **macOS & Linux:** Cross-platform APIs (`xcap`, `cpal`, `drag`, Tauri v2, Unix path handling, `/Applications` / `PATH` launcher scanning) were wired into `.github/workflows/release.yml`, but live capture UI tests on physical macOS and Linux desktops have **not** been executed locally and depend on GitHub Actions CI + community testing.
