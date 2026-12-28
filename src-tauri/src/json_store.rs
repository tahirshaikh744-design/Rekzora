use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

const RETRIES: usize = 4;

fn rename_with_retry(tmp: &Path, target: &Path) -> std::io::Result<()> {
    for attempt in 0..RETRIES {
        match fs::rename(tmp, target) {
            Ok(()) => return Ok(()),
            Err(e) => {
                let transient = matches!(
                    e.kind(),
                    std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::WouldBlock
                ) || matches!(e.raw_os_error(), Some(5) | Some(32) | Some(33));
                if !transient || attempt >= RETRIES - 1 {
                    let _ = fs::remove_file(tmp);
                    return Err(e);
                }
                thread::sleep(Duration::from_millis(15 * (attempt as u64 + 1)));
            }
        }
    }
    Ok(())
}

fn parse_carefully(text: &str) -> Result<Value, bool> {
    if text.trim().is_empty() {
        return Err(true); // empty
    }
    serde_json::from_str::<Value>(text).map_err(|_| false) // corrupt
}

/// Atomic JSON store with `.bak` rotation, first-write backup seeding,
/// and corrupt-primary recovery from `.bak` (1:1 port of `lib/json-store.js`).
pub struct JsonStore {
    file: PathBuf,
    bak: PathBuf,
    tmp: PathBuf,
    bak_seeded: bool,
    pub data: Value,
}

impl JsonStore {
    pub fn open<F>(file: PathBuf, default_val: Value, sanitize: F) -> Self
    where
        F: Fn(&Value) -> Value,
    {
        let bak = PathBuf::from(format!("{}.bak", file.display()));
        let tmp = PathBuf::from(format!("{}.tmp", file.display()));
        let mut store = Self {
            file,
            bak,
            tmp,
            bak_seeded: false,
            data: default_val.clone(),
        };
        store.data = store.load_internal(&default_val, &sanitize);
        store
    }

    fn load_internal<F>(&mut self, default_val: &Value, sanitize: &F) -> Value
    where
        F: Fn(&Value) -> Value,
    {
        if let Some(parent) = self.file.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let primary = match fs::read_to_string(&self.file) {
            Ok(txt) => parse_carefully(&txt),
            Err(_) => Err(true),
        };
        if let Ok(val) = primary {
            return sanitize(&val);
        }

        // Primary unreadable: recover from .bak
        let bak_res = match fs::read_to_string(&self.bak) {
            Ok(txt) => parse_carefully(&txt),
            Err(_) => Err(true),
        };
        if let Ok(val) = bak_res {
            let recovered = sanitize(&val);
            eprintln!(
                "[store] {} unreadable — recovered previous state from backup",
                self.file.display()
            );
            let _ = self.write_raw(&recovered, false);
            return recovered;
        }

        sanitize(default_val)
    }

    fn rotate_backup(&self) {
        if self.file.exists() {
            let _ = fs::copy(&self.file, &self.bak);
        }
    }

    fn write_raw(&mut self, value: &Value, rotate: bool) -> bool {
        if let Some(parent) = self.file.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if rotate {
            self.rotate_backup();
        }
        let Ok(body) = serde_json::to_string_pretty(value) else {
            return false;
        };
        if let Err(e) = fs::write(&self.tmp, body) {
            eprintln!("[store] write tmp failed: {e}");
            return false;
        }
        if let Err(e) = rename_with_retry(&self.tmp, &self.file) {
            eprintln!("[store] rename failed: {e}");
            return false;
        }
        if rotate && !self.bak_seeded {
            if !self.bak.exists() {
                let _ = fs::copy(&self.file, &self.bak);
            }
            self.bak_seeded = true;
        }
        true
    }

    pub fn save(&mut self) -> bool {
        let snapshot = self.data.clone();
        self.write_raw(&snapshot, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    #[test]
    fn seeds_backup_and_recovers_corrupt_primary() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("settings.json");

        let mut store = JsonStore::open(file.clone(), json!({ "a": 1 }), |v| v.clone());
        store.data = json!({ "a": 42 });
        assert!(store.save());

        // Corrupt primary after first write
        fs::write(&file, "{not valid json!!!").unwrap();

        // Reloading must recover { "a": 42 } from .bak
        let recovered = JsonStore::open(file.clone(), json!({ "a": 1 }), |v| v.clone());
        assert_eq!(recovered.data["a"], 42);
    }
}
