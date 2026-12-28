use crate::json_store::JsonStore;
use crate::manifest::ManifestStore;
use crate::webm_check::check_webm;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryItem {
    pub id: String,
    pub file_name: String,
    pub title: String,
    pub size: u64,
    pub created: u64,
    pub duration_ms: u64,
    pub thumb: Option<String>,
    #[serde(rename = "type")]
    pub kind: String,
    pub source_name: Option<String>,
    pub fps: Option<u32>,
    pub quality: Option<String>,
    pub resolution: Option<String>,
    pub mic: bool,
    pub system_audio: bool,
    pub webcam: bool,
    pub partial: bool,
    pub recovered: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryEntry {
    pub id: String,
    pub bytes: u64,
    pub chunks: u64,
    pub write_failures: u64,
    pub started_at: u64,
    pub last_write_at: u64,
    pub playable: bool,
    pub webm_reason: String,
}

pub fn is_library_id(val: &str) -> bool {
    val.len() == 14
        && val.starts_with("r_")
        && val[2..]
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'z'))
}

pub fn sanitize_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Untitled".into()
    } else {
        trimmed.chars().take(120).collect()
    }
}

pub fn unique_path(dir: &Path, base: &str, ext: &str) -> PathBuf {
    let mut candidate = dir.join(format!("{base}{ext}"));
    let mut i = 2u32;
    while candidate.exists() {
        candidate = dir.join(format!("{base} ({i}){ext}"));
        i += 1;
    }
    candidate
}

pub fn is_inside_dir(file_path: &Path, dir: &Path) -> bool {
    file_path.starts_with(dir) && file_path != dir
}

/// Strict containment check defending against symlinks and path traversal:
/// verifies `file_path` is a regular file (not a symlink) whose canonical parent
/// directory matches canonical `dir`.
pub fn is_inside_dir_canonical(file_path: &Path, dir: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(file_path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return false;
    }
    let (Ok(canon_file), Ok(canon_dir)) = (fs::canonicalize(file_path), fs::canonicalize(dir))
    else {
        return false;
    };
    canon_file.starts_with(&canon_dir) && canon_file.parent() == Some(canon_dir.as_path())
}

fn files_equal(a: &Path, b: &Path) -> std::io::Result<bool> {
    let mut fa = File::open(a)?;
    let mut fb = File::open(b)?;
    if fa.metadata()?.len() != fb.metadata()?.len() {
        return Ok(false);
    }
    let mut buf_a = vec![0u8; 64 * 1024];
    let mut buf_b = vec![0u8; 64 * 1024];
    loop {
        let na = fa.read(&mut buf_a)?;
        if na == 0 {
            return Ok(fb.read(&mut buf_b)? == 0);
        }
        fb.read_exact(&mut buf_b[..na])?;
        if buf_a[..na] != buf_b[..na] {
            return Ok(false);
        }
    }
}

pub fn provision_save_dir(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let probe = dir.join(format!(".rekzora-write-test-{}", std::process::id()));
    fs::write(&probe, ".").map_err(|e| e.to_string())?;
    let _ = fs::remove_file(&probe);
    Ok(())
}

pub fn finalize_move(temp_path: &Path, final_path: &Path) -> std::io::Result<()> {
    let mut delay = 150u64;
    for _ in 0..4 {
        match fs::rename(temp_path, final_path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                // EXDEV (17 on Windows / 18 on Unix) -> cross-volume copy
                if matches!(e.raw_os_error(), Some(17) | Some(18)) {
                    break;
                }
                let transient = matches!(
                    e.kind(),
                    std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::WouldBlock
                ) || matches!(e.raw_os_error(), Some(5) | Some(32) | Some(33));
                if !transient {
                    return Err(e);
                }
                thread::sleep(Duration::from_millis(delay));
                delay *= 2;
            }
        }
    }
    // Cross-volume fallback: copy -> sync -> byte-for-byte verify -> rename
    let mut rb = [0u8; 4];
    rand::rng().fill_bytes(&mut rb);
    let hex: String = rb.iter().map(|b| format!("{b:02x}")).collect();
    let part = PathBuf::from(format!("{}.part-{hex}", final_path.display()));
    fs::copy(temp_path, &part)?;
    if let Ok(pf) = File::open(&part) {
        let _ = pf.sync_all();
    }
    let verified = files_equal(temp_path, &part).unwrap_or(false);
    if !verified {
        let _ = fs::remove_file(&part);
        return Err(std::io::Error::other("copy integrity verification failed"));
    }
    if let Err(e) = fs::rename(&part, final_path) {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    let _ = fs::remove_file(temp_path);
    Ok(())
}

pub fn read_head(path: &Path, max_bytes: usize) -> std::io::Result<Vec<u8>> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len().min(max_bytes as u64) as usize;
    let mut buf = vec![0u8; len];
    let n = f.read(&mut buf)?;
    buf.truncate(n);
    Ok(buf)
}

pub fn date_stamp() -> String {
    chrono::Local::now()
        .format("%Y-%m-%d at %H.%M.%S")
        .to_string()
}

fn sanitize_lib_db(raw: &Value) -> Value {
    let Some(obj) = raw.as_object() else {
        return Value::Object(Map::new());
    };
    let mut out = Map::new();
    for (k, v) in obj {
        let Some(mut meta) = v.as_object().cloned() else {
            continue;
        };
        if let Some(thumb) = meta.get("thumb").and_then(|t| t.as_str()) {
            if !(thumb.starts_with("data:image/jpeg;base64,") && thumb.len() <= 512 * 1024) {
                meta.insert("thumb".into(), Value::Null);
            }
        }
        out.insert(k.clone(), Value::Object(meta));
    }
    Value::Object(out)
}

pub struct LibraryManager {
    pub db: JsonStore,
    pub id_to_path: HashMap<String, PathBuf>,
    pub path_to_id: HashMap<PathBuf, String>,
    pub dismissed_recovery: HashSet<String>,
}

impl LibraryManager {
    pub fn open(user_data_dir: &Path) -> Self {
        let db = JsonStore::open(
            user_data_dir.join("library.json"),
            Value::Object(Map::new()),
            sanitize_lib_db,
        );
        let mut mgr = Self {
            db,
            id_to_path: HashMap::new(),
            path_to_id: HashMap::new(),
            dismissed_recovery: HashSet::new(),
        };
        mgr.rebuild_index();
        mgr
    }

    pub fn rebuild_index(&mut self) {
        self.id_to_path.clear();
        self.path_to_id.clear();
        let keys: Vec<String> = self
            .db
            .data
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        for key in keys {
            let existing_id = self
                .db
                .data
                .get(&key)
                .and_then(|m| m.get("id"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let pb = PathBuf::from(&key);
            if let Some(id) =
                existing_id.filter(|i| is_library_id(i) && !self.id_to_path.contains_key(i))
            {
                self.id_to_path.insert(id.clone(), pb.clone());
                self.path_to_id.insert(pb, id);
            } else {
                let id = self.grant_id(&pb);
                if let Some(obj) = self.db.data.get_mut(&key).and_then(|v| v.as_object_mut()) {
                    obj.insert("id".into(), Value::String(id));
                }
            }
        }
        self.db.save();
    }

    pub fn grant_id(&mut self, path: &Path) -> String {
        if let Some(existing) = self.path_to_id.get(path) {
            return existing.clone();
        }
        const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
        let mut id = String::new();
        for _ in 0..16 {
            let mut rb = [0u8; 12];
            rand::rng().fill_bytes(&mut rb);
            let mut cand = String::from("r_");
            for b in rb {
                cand.push(ALPHABET[(b as usize) % ALPHABET.len()] as char);
            }
            if !self.id_to_path.contains_key(&cand) {
                id = cand;
                break;
            }
        }
        self.id_to_path.insert(id.clone(), path.to_path_buf());
        self.path_to_id.insert(path.to_path_buf(), id.clone());
        id
    }

    pub fn revoke_path(&mut self, path: &Path) -> Option<String> {
        let id = self.path_to_id.remove(path)?;
        self.id_to_path.remove(&id);
        Some(id)
    }

    pub fn resolve_id(&self, id: &str) -> Option<PathBuf> {
        if !is_library_id(id) {
            return None;
        }
        let p = self.id_to_path.get(id)?;
        if p.exists() {
            Some(p.clone())
        } else {
            None
        }
    }

    pub fn set_meta(&mut self, path: &Path, meta: Value) {
        let key = path.to_string_lossy().to_string();
        if let Some(obj) = self.db.data.as_object_mut() {
            obj.insert(key, meta);
        }
        self.db.save();
    }

    pub fn get_meta(&self, path: &Path) -> Option<Value> {
        let key = path.to_string_lossy().to_string();
        self.db.data.get(&key).cloned()
    }

    pub fn remove_meta(&mut self, path: &Path) {
        let key = path.to_string_lossy().to_string();
        if let Some(obj) = self.db.data.as_object_mut() {
            obj.remove(&key);
        }
        self.db.save();
    }

    pub fn list_recordings(&mut self, save_dir: &Path) -> Vec<LibraryItem> {
        let mut entries = Vec::new();
        let Ok(rd) = fs::read_dir(save_dir) else {
            return entries;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("webm"))
                != Some(true)
            {
                continue;
            }
            let Ok(st) = fs::metadata(&p) else { continue };
            if !st.is_file() {
                continue;
            }
            let file_name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("recording.webm")
                .to_string();
            let id = self.grant_id(&p);
            let meta = self.get_meta(&p).unwrap_or_else(|| json!({}));
            if meta.get("id").and_then(|v| v.as_str()).is_none() {
                let mut patched = meta.as_object().cloned().unwrap_or_default();
                patched.insert("id".into(), Value::String(id.clone()));
                self.set_meta(&p, Value::Object(patched));
            }
            let default_created = st
                .created()
                .or_else(|_| st.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);

            entries.push(LibraryItem {
                id,
                title: meta
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| {
                        p.file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Recording")
                            .to_string()
                    }),
                file_name,
                size: st.len(),
                created: meta
                    .get("created")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(default_created),
                duration_ms: meta.get("durationMs").and_then(|v| v.as_u64()).unwrap_or(0),
                thumb: meta
                    .get("thumb")
                    .and_then(|v| v.as_str())
                    .filter(|t| t.starts_with("data:image/jpeg;base64,") && t.len() <= 512 * 1024)
                    .map(|s| s.to_string()),
                kind: meta
                    .get("type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("screen")
                    .to_string(),
                source_name: meta
                    .get("sourceName")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                fps: meta.get("fps").and_then(|v| v.as_u64()).map(|n| n as u32),
                quality: meta
                    .get("quality")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                resolution: meta
                    .get("resolution")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                mic: meta.get("mic").and_then(|v| v.as_bool()).unwrap_or(false),
                system_audio: meta
                    .get("systemAudio")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                webcam: meta
                    .get("webcam")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                partial: meta
                    .get("partial")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                recovered: meta
                    .get("recovered")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            });
        }
        entries.sort_by_key(|a| std::cmp::Reverse(a.created));

        // Prune stale DB keys ONLY inside the active save_dir so temporarily
        // disconnected external drives / previous folders keep their metadata.
        let stale: Vec<PathBuf> = self
            .db
            .data
            .as_object()
            .map(|m| {
                m.keys()
                    .map(PathBuf::from)
                    .filter(|p| {
                        p.parent() == Some(save_dir)
                            && p.extension()
                                .and_then(|e| e.to_str())
                                .map(|e| e.eq_ignore_ascii_case("webm"))
                                == Some(true)
                            && !p.exists()
                    })
                    .collect()
            })
            .unwrap_or_default();
        for p in stale {
            self.revoke_path(&p);
            self.remove_meta(&p);
        }

        entries
    }

    pub fn scan_recoverables(
        &self,
        tmp_dir: &Path,
        manifests: &ManifestStore,
    ) -> Vec<RecoveryEntry> {
        let mut out = Vec::new();
        for m in manifests.list_all() {
            if matches!(m.finalization.as_str(), "completed" | "partial") {
                continue;
            }
            if self.dismissed_recovery.contains(&m.session_id) {
                continue;
            }
            let temp_path = tmp_dir.join(&m.temp_file_name);
            if !is_inside_dir(&temp_path, tmp_dir) || !temp_path.exists() {
                manifests.remove(&m.session_id);
                continue;
            }
            let Ok(st) = fs::metadata(&temp_path) else {
                continue;
            };
            if !st.is_file() {
                continue;
            }
            if st.len() == 0 {
                let _ = fs::remove_file(&temp_path);
                manifests.remove(&m.session_id);
                continue;
            }
            let (playable, webm_reason) = match read_head(&temp_path, 4 * 1024 * 1024) {
                Ok(head) => {
                    let chk = check_webm(&head);
                    (chk.has_cluster && chk.webm, chk.reason)
                }
                Err(e) => (false, e.to_string()),
            };
            out.push(RecoveryEntry {
                id: m.session_id,
                bytes: st.len(),
                chunks: m.chunks_committed,
                write_failures: m.write_failures,
                started_at: m.start_time,
                last_write_at: m.last_write_at,
                playable,
                webm_reason,
            });
        }
        out
    }

    pub fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn sanitize_name_and_library_id_validation() {
        assert_eq!(
            sanitize_name("a/b\\c:d*e?f\"g<h>i|j"),
            "a-b-c-d-e-f-g-h-i-j"
        );
        assert_eq!(sanitize_name("   "), "Untitled");
        assert!(is_library_id("r_012345abcdef"));
        assert!(!is_library_id("../secret"));
        assert!(!is_library_id("r_ABCDEF012345"));
    }

    #[test]
    fn canonical_containment_and_copy_verification() {
        let dir = tempdir().unwrap();
        let other = tempdir().unwrap();
        let valid = dir.path().join("take.webm");
        let outside = other.path().join("outside.webm");
        fs::write(&valid, b"hello webm data").unwrap();
        fs::write(&outside, b"hello webm data").unwrap();

        assert!(is_inside_dir_canonical(&valid, dir.path()));
        assert!(!is_inside_dir_canonical(&outside, dir.path()));
        assert!(!is_inside_dir_canonical(
            &dir.path().join("..\\outside.webm"),
            dir.path()
        ));
        assert!(files_equal(&valid, &outside).unwrap());

        fs::write(&outside, b"different bytes").unwrap();
        assert!(!files_equal(&valid, &outside).unwrap());
    }

    #[test]
    fn finalize_move_preserves_exact_content() {
        let src_dir = tempdir().unwrap();
        let dst_dir = tempdir().unwrap();
        let src = src_dir.path().join("rec.webm");
        let dst = dst_dir.path().join("saved.webm");
        let payload: Vec<u8> = (0..150_000).map(|i| (i % 251) as u8).collect();
        fs::write(&src, &payload).unwrap();
        finalize_move(&src, &dst).unwrap();
        assert!(!src.exists());
        assert_eq!(fs::read(&dst).unwrap(), payload);
    }
}
