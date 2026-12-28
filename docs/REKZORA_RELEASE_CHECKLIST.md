# Rekzora — GitHub Release Checklist (v2.0.0 Tauri v2)

**Product:** Rekzora — Open-Source Screen Recorder (NEURON TS LABS)  
**Target Version:** `2.0.0` (`com.neurontslabs.rekzora`)  
**Migration Scope:** Full Electron → Tauri v2 + Rust rewrite with Windows, macOS, and Linux CI targets

---

## A. Migration & Repository Cleanup Gates

| Gate | Status | Evidence / Notes |
|---|---|---|
| Legacy Electron & Node files removed | ✅ | Deleted `main.js`, `preload.js`, `lib/`, `tests/`, `package.json`, `package-lock.json`, `Start-Rekzora.bat`, `build.cmd`, `build/installer.nsh`, and obsolete `.bat`/`.js`/`.cjs` Node scripts |
| Version parity (`Cargo.toml` ↔ `tauri.conf.json` ↔ UI fallback) | ✅ | `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`, and `src/renderer/index.html` all read `2.0.0` |
| Format label updated in UI About card | ✅ | `src/renderer/index.html` shows `WebM (VP8 / Opus)` |
| Third-party codec license notice included | ✅ | `THIRD-PARTY-NOTICES.txt` includes BSD-3-Clause RFC 6386 notice for `vp8-encoder` / `vp8-decoder` |
| Migration documentation complete across repo | ✅ | `MIGRATION.md`, `README.md`, `RELEASE-NOTES.md`, `RELEASE.md`, `CONTRIBUTING.md`, `SECURITY.md`, and `docs/*` updated accurately |
| `.gitignore` & `.gitattributes` clean for Tauri/Rust | ✅ | `src-tauri/target/`, `dist/`, `logs/`, secrets ignored; CRLF enforced for `.ps1`/`.nsh` |

## B. Build & Verification Gates

| Gate | Status | Notes |
|---|---|---|
| Rust unit & security suite (`cargo test`) | ✅ Verified on Windows | **25/25 pass · 0 fail · 0 skipped** (`cargo test --manifest-path src-tauri\Cargo.toml`, `1.02s`) |
| Windows Setup + Portable build (`scripts\build.ps1`) | ✅ Verified on Windows | **0 warnings** · `Rekzora-Portable-2.0.0.exe` (**14.62 MB**), `Rekzora-Setup-2.0.0.exe` (**3.55 MB**), `SHA256SUMS.txt` |
| GitHub Actions 4-target CI workflow ready | ✅ Configured | `.github/workflows/release.yml` (`windows-latest`, `ubuntu-22.04`, `macos-latest` ARM64 + x64) with version guard + `cargo test` + `tauri-action@v0` |
| Live Windows VM clean-install test of NSIS bundle | ⬜ Pending CI / Release artifact | Requires running `tauri build` or pushing tag `v2.0.0` |
| Physical macOS & Linux runtime smoke test | ⬜ Not executed locally | Cross-platform crates & CI matrix configured; requires CI / target hardware testing |

## C. Publish Steps

1. Initialize & stage git repo if publishing fresh (e.g., `scripts\prepare-release.ps1`).
2. Push `main` and confirm CI builds cleanly across Windows, Linux, and macOS.
3. Tag `v2.0.0` (`git tag v2.0.0 && git push origin v2.0.0`) to trigger GitHub Release publication via `.github/workflows/release.yml`.
4. Verify attached release installers/binaries and release notes on GitHub Releases.
