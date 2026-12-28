use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub const SCHEMA_VERSION: u32 = 1;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn is_valid_session_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub v: u32,
    pub session_id: String,
    pub start_time: u64,
    pub last_write_at: u64,
    pub temp_file_name: String,
    pub state: String,
    pub video_info: Option<Value>,
    pub audio_info: Option<Value>,
    pub bytes_committed: u64,
    pub chunks_committed: u64,
    pub write_failures: u64,
    pub finalization: String,
    pub recovery_eligible: bool,
}

impl Manifest {
    pub fn new(session_id: String, temp_file_name: String) -> Self {
        let now = now_ms();
        Self {
            v: SCHEMA_VERSION,
            session_id,
            start_time: now,
            last_write_at: now,
            temp_file_name,
            state: "RECORDING".into(),
            video_info: None,
            audio_info: None,
            bytes_committed: 0,
            chunks_committed: 0,
            write_failures: 0,
            finalization: "pending".into(),
            recovery_eligible: true,
        }
    }
}

fn sanitize_manifest(raw: &Value, expected_id: &str) -> Option<Manifest> {
    let obj = raw.as_object()?;
    if obj.get("v")?.as_u64()? != SCHEMA_VERSION as u64 {
        return None;
    }
    if obj.get("sessionId")?.as_str()? != expected_id {
        return None;
    }
    let temp_file_name = obj.get("tempFileName")?.as_str()?;
    if temp_file_name.is_empty()
        || temp_file_name.starts_with('.')
        || temp_file_name.contains("..")
        || !temp_file_name.ends_with(".webm")
        || !temp_file_name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        return None;
    }
    let state = match obj.get("state").and_then(|v| v.as_str()) {
        Some(s @ ("CREATED" | "RECORDING" | "STOPPING" | "FINALIZING" | "FAILED")) => s.to_string(),
        _ => "RECORDING".into(),
    };
    let finalization = match obj.get("finalization").and_then(|v| v.as_str()) {
        Some(s @ ("pending" | "completed" | "partial" | "failed" | "discarded")) => s.to_string(),
        _ => "pending".into(),
    };
    Some(Manifest {
        v: SCHEMA_VERSION,
        session_id: expected_id.to_string(),
        start_time: obj.get("startTime").and_then(|v| v.as_u64()).unwrap_or(0),
        last_write_at: obj.get("lastWriteAt").and_then(|v| v.as_u64()).unwrap_or(0),
        temp_file_name: temp_file_name.to_string(),
        state,
        video_info: obj.get("videoInfo").filter(|v| v.is_object()).cloned(),
        audio_info: obj.get("audioInfo").filter(|v| v.is_object()).cloned(),
        bytes_committed: obj
            .get("bytesCommitted")
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        chunks_committed: obj
            .get("chunksCommitted")
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        write_failures: obj
            .get("writeFailures")
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        finalization,
        recovery_eligible: obj
            .get("recoveryEligible")
            .and_then(|v| v.as_bool())
            .unwrap_or(true),
    })
}

pub struct ManifestStore {
    dir: PathBuf,
}

impl ManifestStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn file_for(&self, session_id: &str) -> PathBuf {
        self.dir.join(format!("{session_id}.json"))
    }

    pub fn save_now(&self, manifest: &Manifest) -> std::io::Result<()> {
        if !is_valid_session_id(&manifest.session_id) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "manifest: invalid session id",
            ));
        }
        fs::create_dir_all(&self.dir)?;
        let mut rand_bytes = [0u8; 6];
        rand::rng().fill_bytes(&mut rand_bytes);
        let suffix: String = rand_bytes.iter().map(|b| format!("{b:02x}")).collect();
        let tmp = self
            .dir
            .join(format!(".{}.{suffix}.tmp", manifest.session_id));
        let body = serde_json::to_string(manifest).map_err(std::io::Error::other)?;

        {
            let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
            f.write_all(body.as_bytes())?;
            f.sync_all()?;
        }

        if let Err(e) = fs::rename(&tmp, self.file_for(&manifest.session_id)) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        Ok(())
    }

    pub fn load(&self, session_id: &str) -> Option<Manifest> {
        if !is_valid_session_id(session_id) {
            return None;
        }
        let txt = fs::read_to_string(self.file_for(session_id)).ok()?;
        let raw: Value = serde_json::from_str(&txt).ok()?;
        sanitize_manifest(&raw, session_id)
    }

    pub fn list_all(&self) -> Vec<Manifest> {
        let Ok(rd) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in rd.flatten() {
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if let Some(session_id) = name_str.strip_suffix(".json") {
                if is_valid_session_id(session_id) {
                    if let Some(m) = self.load(session_id) {
                        out.push(m);
                    }
                }
            }
        }
        out
    }

    pub fn remove(&self, session_id: &str) {
        if is_valid_session_id(session_id) {
            let _ = fs::remove_file(self.file_for(session_id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn roundtrip_and_corrupt_skip() {
        let dir = tempdir().unwrap();
        let store = ManifestStore::new(dir.path().to_path_buf());
        let id = "0123456789abcdef0123456789abcdef".to_string();
        let mut m = Manifest::new(id.clone(), format!("rec-{id}.webm"));
        m.bytes_committed = 1024;
        store.save_now(&m).unwrap();

        // Corrupt neighbor must not crash list_all
        fs::write(
            dir.path().join("fedcba9876543210fedcba9876543210.json"),
            "{corrupt",
        )
        .unwrap();

        let all = store.list_all();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].bytes_committed, 1024);

        store.remove(&id);
        assert!(store.load(&id).is_none());
    }

    #[test]
    fn rejects_traversal_and_non_webm_temp_names() {
        let id = "0123456789abcdef0123456789abcdef";
        for bad in [
            "..",
            "../escape.webm",
            ".hidden.webm",
            "rec..1.webm",
            "notes.txt",
            "",
        ] {
            let raw = serde_json::json!({
                "v": SCHEMA_VERSION,
                "sessionId": id,
                "tempFileName": bad
            });
            assert!(
                sanitize_manifest(&raw, id).is_none(),
                "should reject {bad:?}"
            );
        }
        let ok = serde_json::json!({
            "v": SCHEMA_VERSION,
            "sessionId": id,
            "tempFileName": format!("rec-{id}.webm")
        });
        assert!(sanitize_manifest(&ok, id).is_some());
    }
}
