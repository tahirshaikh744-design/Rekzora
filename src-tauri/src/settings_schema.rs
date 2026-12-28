use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::OnceLock;

pub const RESOLUTIONS: &[&str] = &[
    "auto", "240p", "360p", "480p", "720p", "1080p", "1440p", "2160p",
];

fn hotkey_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^(F[1-9]|F1[0-9]|F2[0-4]|Ctrl\+Shift\+[A-Z0-9]|Alt\+Shift\+[A-Z0-9]|Ctrl\+Alt\+[A-Z0-9])$")
            .expect("valid hotkey regex")
    })
}

fn abs_path_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-zA-Z]:[\\/]|^/").expect("valid path regex"))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub theme: String,
    pub theme_migrated: bool,
    pub mode: String,
    pub fps: i64,
    pub quality: String,
    pub resolution: String,
    pub countdown: i64,
    pub mic: bool,
    pub sys_audio: bool,
    pub webcam: bool,
    pub save_dir: Option<String>,
    pub hotkey_toggle: String,
    pub hotkey_pause: String,
    pub close_to_tray: bool,
    pub eula_accepted: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "light".into(),
            theme_migrated: false,
            mode: "fullscreen".into(),
            fps: 30,
            quality: "high".into(),
            resolution: "auto".into(),
            countdown: 3,
            mic: true,
            sys_audio: true,
            webcam: false,
            save_dir: None,
            hotkey_toggle: "F9".into(),
            hotkey_pause: "F10".into(),
            close_to_tray: true,
            eula_accepted: false,
        }
    }
}

pub fn valid_save_dir(v: &Value) -> Result<Option<String>, &'static str> {
    if v.is_null() {
        return Ok(None);
    }
    let Some(s) = v.as_str() else {
        return Err("saveDir must be a string or null");
    };
    if s.is_empty() {
        return Ok(None);
    }
    if s.contains('\0') || s.len() > 1024 {
        return Err("saveDir contains invalid characters or exceeds length limit");
    }
    if std::path::Path::new(s)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err("saveDir must not contain parent-directory traversal");
    }
    if abs_path_re().is_match(s) {
        return Ok(Some(s.to_string()));
    }
    Err("saveDir must be an absolute path")
}

pub fn check_value(field: &str, value: &Value) -> Result<Value, &'static str> {
    match field {
        "theme" => match value.as_str() {
            Some("dark") | Some("light") => Ok(value.clone()),
            _ => Err("invalid theme"),
        },
        "themeMigrated" | "mic" | "sysAudio" | "webcam" | "closeToTray" | "eulaAccepted" => {
            if value.is_boolean() {
                Ok(value.clone())
            } else {
                Err("expected boolean")
            }
        }
        "mode" => match value.as_str() {
            Some("fullscreen") | Some("window") | Some("region") => Ok(value.clone()),
            _ => Err("invalid mode"),
        },
        "fps" => match value.as_i64() {
            Some(24) | Some(30) | Some(60) => Ok(value.clone()),
            _ => Err("invalid fps"),
        },
        "quality" => match value.as_str() {
            Some("low") | Some("medium") | Some("high") | Some("ultra") => Ok(value.clone()),
            _ => Err("invalid quality"),
        },
        "resolution" => match value.as_str() {
            Some(s) if RESOLUTIONS.contains(&s) => Ok(value.clone()),
            _ => Err("invalid resolution"),
        },
        "countdown" => match value.as_i64() {
            Some(0) | Some(3) | Some(5) => Ok(value.clone()),
            _ => Err("invalid countdown"),
        },
        "hotkeyToggle" | "hotkeyPause" => match value.as_str() {
            Some(s) if s.len() <= 24 && hotkey_re().is_match(s) => Ok(value.clone()),
            _ => Err("invalid hotkey"),
        },
        "saveDir" => match valid_save_dir(value) {
            Ok(Some(s)) => Ok(Value::String(s)),
            Ok(None) => Ok(Value::Null),
            Err(msg) => Err(msg),
        },
        _ => Err("unknown field"),
    }
}

pub struct PatchResult {
    pub ok: bool,
    pub data: Map<String, Value>,
    pub errors: Vec<String>,
}

const KNOWN_KEYS: &[&str] = &[
    "theme",
    "themeMigrated",
    "mode",
    "fps",
    "quality",
    "resolution",
    "countdown",
    "mic",
    "sysAudio",
    "webcam",
    "saveDir",
    "hotkeyToggle",
    "hotkeyPause",
    "closeToTray",
    "eulaAccepted",
];

pub fn validate_patch(patch: &Value) -> PatchResult {
    let mut out = PatchResult {
        ok: false,
        data: Map::new(),
        errors: Vec::new(),
    };
    let Some(obj) = patch.as_object() else {
        out.errors.push("patch must be an object".into());
        return out;
    };
    for (k, v) in obj {
        if !KNOWN_KEYS.contains(&k.as_str()) {
            out.errors
                .push(format!("unknown setting \"{k}\" — dropped"));
            continue;
        }
        match check_value(k, v) {
            Ok(clean) => {
                out.data.insert(k.clone(), clean);
            }
            Err(_) => {
                out.errors.push(format!(
                    "invalid value for \"{k}\" — dropped (use one of the schema's valid values)"
                ));
            }
        }
    }
    out.ok = !out.data.is_empty();
    out
}

pub fn sanitize_stored(raw: &Value) -> Settings {
    let defaults_val = serde_json::to_value(Settings::default()).expect("default settings");
    let defaults_map = defaults_val.as_object().expect("defaults object");
    let mut clean = Map::new();
    let base = raw.as_object();
    for &key in KNOWN_KEYS {
        let def = defaults_map.get(key).cloned().unwrap_or(Value::Null);
        let picked = match base.and_then(|m| m.get(key)) {
            Some(v) => check_value(key, v).unwrap_or(def),
            None => def,
        };
        clean.insert(key.to_string(), picked);
    }
    serde_json::from_value(Value::Object(clean)).unwrap_or_default()
}

pub fn apply_patch(settings: &mut Settings, patch: &Map<String, Value>) {
    if let Ok(mut val) = serde_json::to_value(&*settings) {
        if let Some(obj) = val.as_object_mut() {
            for (k, v) in patch {
                obj.insert(k.clone(), v.clone());
            }
            *settings = sanitize_stored(&val);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rejects_invalid_and_unknown_fields() {
        let res = validate_patch(&json!({
            "fps": "banana",
            "countdown": -1,
            "unknownKey": 123,
            "theme": "dark"
        }));
        assert!(res.ok);
        assert_eq!(res.data.len(), 1);
        assert_eq!(res.data["theme"], "dark");
        assert_eq!(res.errors.len(), 3);
    }

    #[test]
    fn sanitizes_corrupt_stored_values_to_defaults() {
        let s = sanitize_stored(&json!({
            "theme": "neon",
            "fps": 999,
            "saveDir": "relative/path",
            "hotkeyToggle": "F8"
        }));
        assert_eq!(s.theme, "light");
        assert_eq!(s.fps, 30);
        assert_eq!(s.save_dir, None);
        assert_eq!(s.hotkey_toggle, "F8");
    }

    #[test]
    fn accepts_windows_and_unix_absolute_save_dirs() {
        assert!(valid_save_dir(&json!("C:\\Users\\test\\Videos")).is_ok());
        assert!(valid_save_dir(&json!("/home/test/Videos")).is_ok());
        assert!(valid_save_dir(&json!("C:\\Users\\test\\..\\escape")).is_err());
        assert!(valid_save_dir(&json!("/home/test/../escape")).is_err());
        assert!(valid_save_dir(&json!("relative/dir")).is_err());
        assert!(valid_save_dir(&json!("C:\\bad\0path")).is_err());
    }
}
