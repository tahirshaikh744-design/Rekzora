/// Centralized window-role authorization (mirrors `lib/ipc-guard.js`).
/// Runs inside Rust IPC commands in addition to Tauri v2 Capabilities
/// so even a misconfigured capability cannot allow `floating` or `region`
/// windows to call `main`-only commands.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowRole {
    Main,
    Floating,
    Region,
}

impl WindowRole {
    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "main" => Some(Self::Main),
            "floating" => Some(Self::Floating),
            "region" => Some(Self::Region),
            _ => None,
        }
    }
}

pub fn require_role(window_label: &str, allowed: &[WindowRole]) -> Result<WindowRole, String> {
    let role = WindowRole::from_label(window_label)
        .ok_or_else(|| format!("unregistered window '{window_label}'"))?;
    if !allowed.contains(&role) {
        return Err(format!("role {role:?} is not authorized for this command"));
    }
    Ok(role)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denies_floating_on_main_only() {
        assert!(require_role("main", &[WindowRole::Main]).is_ok());
        assert!(require_role("floating", &[WindowRole::Main]).is_err());
        assert!(require_role("region", &[WindowRole::Main]).is_err());
        assert!(require_role("unknown", &[WindowRole::Main]).is_err());
    }
}
