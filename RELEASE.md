# Releasing Rekzora (v2.0.0 — Tauri v2)

This repository builds and releases automatically via GitHub Actions (`.github/workflows/release.yml`) using Rust + Tauri v2 across Windows, Linux, and macOS.

---

## Single Source of Truth for Version Numbers

Update **both** manifests so CI's tag check and bundled metadata match:
1. `src-tauri/Cargo.toml` → `version = "x.y.z"`
2. `src-tauri/tauri.conf.json` → `"version": "x.y.z"`
3. Optional fallback label in `src/renderer/index.html` (`#set-version`)

> `.github/workflows/release.yml` enforces that any `v*` tag matches the `version` field in `src-tauri/Cargo.toml` before packaging begins.

---

## Local Pre-Release Verification (Windows)

```powershell
# 1. Run all 25 Rust unit & security tests
cargo test --manifest-path src-tauri\Cargo.toml

# 2. Build Setup + Portable EXEs and SHA256SUMS.txt into dist\
#    (Add -CleanTarget to clean src-tauri\target after producing dist\ outputs)
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build.ps1
```

Outputs:
- Setup installer (NSIS per-user): `dist\Rekzora-Setup-<version>.exe`
- Portable standalone binary: `dist\Rekzora-Portable-<version>.exe`
- Checksums: `dist\SHA256SUMS.txt`

If regenerating installer RTF or app icons:
- Icons: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\make-icons.ps1` (regenerates `assets\icon*.png` and `assets\icon.ico`)
- License/EULA: `build\license.txt` (plain text) and `build\license.rtf` (shown in Windows NSIS installer via `src-tauri\tauri.conf.json`)

---

## Publishing a GitHub Release

### First-Time Git Setup (if not already initialized)

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\prepare-release.ps1 `
  -RepoUrl https://github.com/tahirshaikh744-design/rekzora.git
```

### Tag & Trigger Multi-Platform Release CI

```powershell
git add -A
git commit -m "Release v2.0.0: Electron to Tauri v2 migration"
git push origin main

git tag v2.0.0
git push origin v2.0.0
```

GitHub Actions (`.github/workflows/release.yml`) then runs `cargo test` and `tauri-apps/tauri-action@v0` across all 4 targets:
- `windows-latest` (`x86_64-pc-windows-msvc`)
- `ubuntu-22.04` (`x86_64-unknown-linux-gnu`)
- `macos-latest` (`aarch64-apple-darwin`)
- `macos-latest` (`x86_64-apple-darwin`)

And attaches the generated installers/bundles to the GitHub Release for tag `v2.0.0`.

---

## Windows Code Signing (Optional)

By default, Windows builds are unsigned (`per-user` / `currentUser` NSIS mode, no UAC elevation required). To sign releases on GitHub Actions, add repository secrets (`TAURI_SIGNING_PRIVATE_KEY` / Windows EV or OV certificate secrets per Tauri v2 docs) or sign the released artifacts locally with `signtool.exe`.
