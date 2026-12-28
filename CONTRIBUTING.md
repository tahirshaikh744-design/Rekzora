# Contributing to Rekzora

Thanks for wanting to improve **Rekzora** (NEURON TS LABS).

Rekzora v2.0.0 runs on **Tauri v2 + Rust** (`src-tauri/`) with a zero-framework vanilla HTML/CSS/JS frontend (`src/`). Node.js is **not** required to develop, test, or build Rekzora.

---

## Prerequisites

1. **Rust stable toolchain** (`rustup` / `cargo`) — verified with `rustc 1.101.0` / `cargo 1.101.0`.
2. **Platform prerequisites:**
   - **Windows 10/11:** Microsoft Edge WebView2 Runtime (built into Windows 11 and modern Windows 10) + MSVC Build Tools (`Desktop development with C++`).
   - **Linux (Ubuntu/Debian):**
     ```bash
     sudo apt-get install -y \
       build-essential pkg-config libclang-dev \
       libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf \
       xdg-utils libfuse2 squashfs-tools libxdo-dev libssl-dev \
       libasound2-dev libx11-dev libxcb1-dev libxrandr-dev \
       libwayland-dev libgbm-dev libegl-dev libpipewire-0.3-dev libspa-0.2-dev libdbus-1-dev
     ```
   - **macOS:** Xcode Command Line Tools (`xcode-select --install`).
3. Optional Tauri CLI for bundling installers locally: `cargo install tauri-cli`

---

## Running & Testing Locally

```powershell
# Run Rust unit & security test suite (25 tests)
cargo test --manifest-path src-tauri\Cargo.toml

# Run in development mode (with cargo-tauri installed)
cd src-tauri; cargo tauri dev

# Build optimized release binary (Windows)
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build.ps1
```

---

## Style & Architecture Rules

- **Frontend (`src/`):** Pure vanilla HTML, CSS, and JavaScript. Keep `src/renderer/`, `src/floating/`, `src/region/` free of build steps or third-party JS dependencies, and keep all IPC routed through `src/tauri-bridge.js`.
- **Security Boundaries (`src-tauri/`):**
  - Never accept raw filesystem paths or arbitrary executable paths from frontend JavaScript; derive disk paths from opaque `r_<12-char>` recording IDs (`library.rs`) and `ShareRegistry` IDs (`share.rs`).
  - Keep window-role enforcement synchronized across `src-tauri/capabilities/{main,floating,region}.json`, `src-tauri/src/guard.rs`, and `src/tauri-bridge.js`.
- **Media & Encoding:** Keep `capture.rs` and `webm_muxer.rs` pure-Rust and self-contained without shipping GPL/external `ffmpeg` binaries unless discussed first.
- **Line Endings:** Keep `.gitattributes` defaults (`LF` in git, `CRLF` for `.ps1` and `.nsh` scripts).

---

## Submitting Changes

1. Fork the repository and create a branch from `main`.
2. Ensure `cargo test --manifest-path src-tauri\Cargo.toml` passes completely (all tests green, zero skipped assertions).
3. Ensure `cargo clippy` / `cargo build --release --manifest-path src-tauri\Cargo.toml` builds cleanly with zero warnings.
4. Open a pull request describing what changed, why, and which OS targets were tested.
