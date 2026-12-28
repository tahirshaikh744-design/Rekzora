use std::path::Path;
use std::process::Command;

/// Set Windows AppUserModelID so all Rekzora windows group under one taskbar icon.
pub fn set_app_user_model_id() {
    #[cfg(target_os = "windows")]
    {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
        let wide: Vec<u16> = "com.neurontslabs.rekzora\0".encode_utf16().collect();
        unsafe {
            let _ = SetCurrentProcessExplicitAppUserModelID(PCWSTR(wide.as_ptr()));
        }
    }
}

/// Reveal a recording file in the OS file manager (Explorer / Finder / Linux file manager).
pub fn reveal_in_folder(file_path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use std::os::windows::process::CommandExt;
        use windows::core::PCWSTR;
        use windows::Win32::System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};

        // Preferred: native Shell API — immune to Explorer CLI quoting quirks with spaces.
        let wide: Vec<u16> = file_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let shell_ok = unsafe {
            let hr_com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let pidl = ILCreateFromPathW(PCWSTR(wide.as_ptr()));
            let ok = if !pidl.is_null() {
                let res = SHOpenFolderAndSelectItems(pidl, None, 0);
                ILFree(Some(pidl));
                res.is_ok()
            } else {
                false
            };
            if hr_com.is_ok() {
                CoUninitialize();
            }
            ok
        };
        if shell_ok {
            return Ok(());
        }

        // Fallback: raw_arg keeps `/select,"..."` outside quotes so Explorer parses it properly.
        Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{}\"", file_path.display()))
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg("-R")
            .arg(file_path)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        let target = file_path.parent().unwrap_or(file_path);
        Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = file_path;
        Ok(())
    }
}

/// Open a directory in the OS file manager.
pub fn open_folder(dir: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer.exe")
            .arg(dir)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(dir)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open")
            .arg(dir)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = dir;
        Ok(())
    }
}

/// Open the OS "Open With" picker for a recording file.
pub fn open_with_dialog(file_path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        Command::new("OpenWith.exe")
            .arg(file_path)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(file_path)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open")
            .arg(file_path)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = file_path;
        Ok(())
    }
}

/// Resolve the Rekzora user-data directory, preserving `%APPDATA%\Rekzora` on Windows
/// so existing Electron v1.1 users retain settings, EULA consent, and library metadata.
pub fn user_data_dir() -> std::path::PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(roaming) = dirs::config_dir() {
            return roaming.join("Rekzora");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(app_sup) = dirs::data_dir() {
            return app_sup.join("Rekzora");
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(cfg) = dirs::config_dir() {
            return cfg.join("rekzora");
        }
    }
    std::env::temp_dir().join("Rekzora")
}

pub fn default_save_dir() -> std::path::PathBuf {
    if let Some(v) = dirs::video_dir() {
        return v.join("Rekzora Recordings");
    }
    if let Some(d) = dirs::document_dir() {
        return d.join("Rekzora Recordings");
    }
    user_data_dir().join("Recordings")
}
