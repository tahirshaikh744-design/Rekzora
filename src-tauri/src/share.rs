use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const KNOWN_APP_IDS: &[&str] = &[
    "quickshare",
    "shareit",
    "sendanywhere",
    "localsend",
    "xender",
    "telegram",
];

#[derive(Debug, Clone)]
pub struct DiscoveredApp {
    pub id: String,
    pub name: String,
    pub ico: String,
    pub exe: PathBuf,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicShareApp {
    pub id: String,
    pub name: String,
    pub ico: String,
    pub available: bool,
}

impl DiscoveredApp {
    pub fn to_public(&self) -> PublicShareApp {
        PublicShareApp {
            id: self.id.clone(),
            name: self.name.clone(),
            ico: self.ico.clone(),
            available: self.exe.exists(),
        }
    }
}

fn icon_for(id: &str) -> &'static str {
    match id {
        "quickshare" => "📡",
        "shareit" => "⚡",
        "sendanywhere" => "🚀",
        "localsend" => "💻",
        "xender" => "🔁",
        "telegram" => "✈️",
        _ => "📤",
    }
}

fn args_for(id: &str) -> Vec<String> {
    if id == "telegram" {
        vec!["send".into()]
    } else {
        Vec::new()
    }
}

pub fn is_plausible_executable(p: &Path) -> bool {
    let s = p.to_string_lossy();
    if s.is_empty() || s.len() > 1040 || s.contains('\0') || s.contains('\n') || s.contains('\r') {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        if p.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("exe"))
            != Some(true)
        {
            return false;
        }
    }
    p.exists()
}

/// Filter out non-launcher helper binaries (config tools, crash reporters, updaters, uninstallers).
pub fn is_helper_exe_name(file_name: &str) -> bool {
    let lower = file_name.to_lowercase();
    [
        "config", "crashpad", "service", "uninst", "update", "elevat", "setup", "helper",
    ]
    .iter()
    .any(|bad| lower.contains(bad))
}

pub fn classify_share_name(name: &str) -> Option<&'static str> {
    let n = name.to_lowercase();
    if n.contains("quick share")
        || n.contains("quickshare")
        || n.contains("nearby share")
        || n.contains("nearby_share")
    {
        Some("quickshare")
    } else if n.contains("shareit") {
        Some("shareit")
    } else if n.contains("localsend") {
        Some("localsend")
    } else if n.contains("send anywhere") || n.contains("sendanywhere") {
        Some("sendanywhere")
    } else if n.contains("xender") {
        Some("xender")
    } else if n.contains("telegram") {
        Some("telegram")
    } else {
        None
    }
}

pub fn detect_share_apps() -> Vec<DiscoveredApp> {
    #[cfg(target_os = "windows")]
    {
        detect_windows()
    }
    #[cfg(target_os = "macos")]
    {
        detect_macos()
    }
    #[cfg(target_os = "linux")]
    {
        detect_linux()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        Vec::new()
    }
}

#[cfg(target_os = "windows")]
const QUICK_SHARE_LAUNCHERS: &[&str] = &[
    "quicksharelauncher.exe",
    "quickshare.exe",
    "googlequickshare.exe",
    "nearby_share_launcher.exe",
    "nearbysharelauncher.exe",
    "nearby_share.exe",
    "nearbyshare.exe",
];

#[cfg(target_os = "windows")]
fn resolve_lnk_target(lnk_path: &Path) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED, STGM_READ,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

    let wide: Vec<u16> = lnk_path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let hr_com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let res = (|| -> Option<PathBuf> {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let persist: IPersistFile = link.cast().ok()?;
            persist.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;
            let mut buf = [0u16; 1024];
            link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            let s = String::from_utf16_lossy(&buf[..end]);
            let pb = PathBuf::from(s.trim());
            if is_plausible_executable(&pb)
                && !is_helper_exe_name(&pb.file_name()?.to_string_lossy())
            {
                Some(pb)
            } else {
                None
            }
        })();
        if hr_com.is_ok() {
            CoUninitialize();
        }
        res
    }
}

#[cfg(target_os = "windows")]
fn scan_start_menu_lnks(dir: &Path, depth: usize, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() && depth > 0 {
            scan_start_menu_lnks(&p, depth - 1, out);
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("lnk"))
            == Some(true)
        {
            let name = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            if classify_share_name(&name).is_some() {
                if let Some(target) = resolve_lnk_target(&p) {
                    out.push((name, target));
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn find_exact_exe(dir: &Path, exact_lower: &str, depth: usize) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() && depth > 0 {
            if let Some(found) = find_exact_exe(&p, exact_lower, depth - 1) {
                return Some(found);
            }
        } else if let Some(fname) = p.file_name().and_then(|n| n.to_str()) {
            if fname.eq_ignore_ascii_case(exact_lower) && is_plausible_executable(&p) {
                return Some(p);
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn detect_windows() -> Vec<DiscoveredApp> {
    use winreg::enums::*;
    use winreg::RegKey;

    let mut apps = Vec::new();
    let mut seen = HashSet::new();

    fn push_app(
        apps: &mut Vec<DiscoveredApp>,
        seen: &mut HashSet<String>,
        id: &str,
        name: String,
        exe: PathBuf,
    ) {
        if !is_plausible_executable(&exe) || !seen.insert(id.to_string()) {
            return;
        }
        apps.push(DiscoveredApp {
            id: id.to_string(),
            name,
            ico: icon_for(id).to_string(),
            exe,
            args: args_for(id),
        });
    }

    // 1. Start Menu shortcuts (exact launcher targets)
    let mut lnk_hits = Vec::new();
    if let Some(roaming) = dirs::data_dir() {
        scan_start_menu_lnks(
            &roaming.join("Microsoft\\Windows\\Start Menu\\Programs"),
            3,
            &mut lnk_hits,
        );
    }
    if let Ok(pd) = std::env::var("ProgramData") {
        scan_start_menu_lnks(
            &PathBuf::from(pd).join("Microsoft\\Windows\\Start Menu\\Programs"),
            3,
            &mut lnk_hits,
        );
    }
    for (name, target) in lnk_hits {
        if let Some(id) = classify_share_name(&name) {
            push_app(&mut apps, &mut seen, id, name, target);
        }
    }

    // 2. Prioritized Google Quick Share / Nearby Share launcher scan
    if !seen.contains("quickshare") {
        let mut roots = Vec::new();
        if let Ok(pf) = std::env::var("ProgramFiles") {
            roots.push(PathBuf::from(pf).join("Google"));
        }
        if let Some(la) = dirs::data_local_dir() {
            roots.push(la.join("Google"));
        }
        'outer: for exe_name in QUICK_SHARE_LAUNCHERS {
            for root in &roots {
                if let Some(exe) = find_exact_exe(root, exe_name, 2) {
                    push_app(
                        &mut apps,
                        &mut seen,
                        "quickshare",
                        "Quick Share".into(),
                        exe,
                    );
                    break 'outer;
                }
            }
        }
    }

    // 3. Registry Uninstall entries
    let hives = [
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_CURRENT_USER,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
    ];

    for (root, sub) in hives {
        let Ok(key) = RegKey::predef(root).open_subkey(sub) else {
            continue;
        };
        for subname in key.enum_keys().flatten() {
            let Ok(item) = key.open_subkey(&subname) else {
                continue;
            };
            let Ok(display_name) = item.get_value::<String, _>("DisplayName") else {
                continue;
            };
            let Some(id) = classify_share_name(&display_name) else {
                continue;
            };
            if seen.contains(id) {
                continue;
            }
            if let Ok(icon_val) = item.get_value::<String, _>("DisplayIcon") {
                let candidate = PathBuf::from(
                    icon_val
                        .split(',')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .trim_matches('"'),
                );
                if is_plausible_executable(&candidate)
                    && !is_helper_exe_name(
                        &candidate
                            .file_name()
                            .map(|n| n.to_string_lossy())
                            .unwrap_or_default(),
                    )
                {
                    push_app(&mut apps, &mut seen, id, display_name, candidate);
                    continue;
                }
            }
            if let Ok(loc) = item.get_value::<String, _>("InstallLocation") {
                if let Some(found) = find_exe_matching(Path::new(loc.trim_matches('"')), id, 2) {
                    push_app(&mut apps, &mut seen, id, display_name, found);
                }
            }
        }
    }

    // 4. Google Quick Share generic fallback (still excluding helper exes)
    if !seen.contains("quickshare") {
        let mut roots = Vec::new();
        if let Ok(pf) = std::env::var("ProgramFiles") {
            roots.push(PathBuf::from(pf).join("Google"));
        }
        if let Some(la) = dirs::data_local_dir() {
            roots.push(la.join("Google"));
        }
        for root in roots {
            if let Some(exe) = find_exe_matching(&root, "quickshare", 2) {
                push_app(
                    &mut apps,
                    &mut seen,
                    "quickshare",
                    "Quick Share".into(),
                    exe,
                );
                break;
            }
        }
    }

    apps
}

#[cfg(target_os = "windows")]
fn find_exe_matching(dir: &Path, id: &str, depth: usize) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() && depth > 0 {
            if let Some(found) = find_exe_matching(&p, id, depth - 1) {
                return Some(found);
            }
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("exe"))
            == Some(true)
        {
            let fname = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_lowercase();
            if is_helper_exe_name(&fname) {
                continue;
            }
            let matched = match id {
                "quickshare" => fname.contains("quickshare") || fname.contains("nearby"),
                other => fname.contains(other),
            };
            if matched {
                return Some(p);
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn detect_macos() -> Vec<DiscoveredApp> {
    let candidates = [
        ("localsend", "LocalSend", "/Applications/LocalSend.app"),
        ("telegram", "Telegram", "/Applications/Telegram.app"),
        (
            "sendanywhere",
            "Send Anywhere",
            "/Applications/Send Anywhere.app",
        ),
    ];
    let mut out = Vec::new();
    for (id, name, path) in candidates {
        let p = PathBuf::from(path);
        if p.exists() {
            out.push(DiscoveredApp {
                id: id.into(),
                name: name.into(),
                ico: icon_for(id).into(),
                exe: p,
                args: Vec::new(),
            });
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn detect_linux() -> Vec<DiscoveredApp> {
    let candidates = [
        ("localsend", "LocalSend", "localsend_app"),
        ("telegram", "Telegram", "telegram-desktop"),
    ];
    let mut out = Vec::new();
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    for (id, name, bin) in candidates {
        for dir in std::env::split_paths(&path_var) {
            let full = dir.join(bin);
            if full.is_file() {
                out.push(DiscoveredApp {
                    id: id.into(),
                    name: name.into(),
                    ico: icon_for(id).into(),
                    exe: full,
                    args: args_for(id),
                });
                break;
            }
        }
    }
    out
}

pub fn launch_share_app(app: &DiscoveredApp, file_path: &Path) -> Result<(), String> {
    if !KNOWN_APP_IDS.contains(&app.id.as_str()) {
        return Err("unknown share application id".into());
    }
    if !is_plausible_executable(&app.exe) {
        return Err(format!("{} is not installed", app.id));
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg("-a")
            .arg(&app.exe)
            .arg(file_path)
            .spawn()
            .map_err(|e| format!("could not start {}: {e}", app.id))?;
        return Ok(());
    }

    #[cfg(not(target_os = "macos"))]
    {
        let mut cmd = Command::new(&app.exe);
        cmd.args(&app.args);
        // Google Quick Share launcher expects drag-and-drop (and can reject/ignore raw file args).
        if app.id != "quickshare" {
            cmd.arg(file_path);
        }
        cmd.spawn()
            .map_err(|e| format!("could not start {}: {e}", app.id))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_newline_and_nul_executables() {
        assert!(!is_plausible_executable(Path::new("C:\\bad\n.exe")));
        assert!(!is_plausible_executable(Path::new("C:\\bad\0.exe")));
        assert!(!is_plausible_executable(Path::new("")));
    }

    #[test]
    fn filters_helper_exes_and_prioritizes_launchers() {
        assert!(is_helper_exe_name("nearby_config.exe"));
        assert!(is_helper_exe_name("crashpad_handler.exe"));
        assert!(is_helper_exe_name("Intel_PIE_Service.exe"));
        assert!(!is_helper_exe_name("nearby_share_launcher.exe"));
        assert!(!is_helper_exe_name("nearby_share.exe"));
        assert!(!is_helper_exe_name("quicksharelauncher.exe"));
        assert_eq!(classify_share_name("Quick Share"), Some("quickshare"));
    }
}
