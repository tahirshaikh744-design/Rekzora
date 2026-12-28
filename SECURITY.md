# Security Policy

## Supported Versions

| Version | Supported | Architecture |
|---|---|---|
| `2.0.x` | Yes | Tauri v2 + Rust (`x86_64` Windows/Linux, `arm64`/`x64` macOS) |
| `1.0.x` | Security fixes backported no longer; upgrade to `2.0.x` | Legacy Electron 38 runtime (EOL) |

---

## Security Model in Rekzora v2.0

Rekzora is an offline-first desktop screen recorder with strict IPC privilege separation:

- **Tauri v2 Capabilities + Runtime `WindowRole` Guard (`guard.rs`):** Every window (`main`, `floating`, `region`) has dedicated least-privilege capability scopes (`src-tauri/capabilities/{main,floating,region}.json`) reinforced by server-side `guard::authorize` checks.
- **Opaque IDs Everywhere:** Frontend JavaScript never supplies raw filesystem paths or arbitrary executable commands. Recordings are referenced by opaque `r_[a-z0-9]{12}` IDs (`library.rs`), crash manifests by opaque hex IDs (`manifest.rs`), and share targets by registry IDs (`share.rs`).
- **Atomic Config & Library Persistence (`json_store.rs`):** Settings and library databases write atomically via `.tmp` files and maintain `.bak` backups with strict schema validation (`settings_schema.rs`).
- **Bounded Streaming Protocol:** `rekzora-video` streams local files owned by the library using validated `200`/`206` HTTP Byte Ranges with zero directory traversal or arbitrary file access.
- **Zero Telemetry / Zero Network Calls:** Rekzora opens zero outbound network connections of its own.

---

## Reporting a Vulnerability

Please do **not** open a public GitHub issue for security bugs.

Email **Mohd Tahir Shaikh** (`tahirshaikh744@gmail.com`) with:
- A clear description of the issue and potential impact
- Steps to reproduce or a minimal proof of concept
- Affected OS, Tauri/WebView version, and Rekzora version

We aim to acknowledge reports within 5 business days and provide a status update or fix timeline within 15 business days.
