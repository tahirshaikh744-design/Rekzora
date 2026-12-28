use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum RecState {
    Created,
    Recording,
    Stopping,
    Finalizing,
    Completed,
    Partial,
    Failed,
    Discarded,
}

impl RecState {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Partial | Self::Failed | Self::Discarded
        )
    }

    pub fn accepts_chunks(self) -> bool {
        matches!(self, Self::Created | Self::Recording)
    }

    pub fn can_transit_to(self, to: Self) -> bool {
        use RecState::*;
        matches!(
            (self, to),
            (Created, Recording | Discarded | Failed)
                | (Recording, Recording | Stopping | Discarded | Failed)
                | (Stopping, Finalizing | Discarded | Failed)
                | (Finalizing, Completed | Partial | Failed)
        )
    }
}

#[derive(Debug, Error)]
pub enum RegistryError {
    #[error("recordingId is malformed")]
    BadId,
    #[error("too many live recording sessions")]
    TooManySessions,
    #[error("no such recording session")]
    NotFound,
    #[error("session belongs to another window")]
    OwnerMismatch,
    #[error("illegal state transition from {0:?} to {1:?}")]
    IllegalTransition(RecState, RecState),
    #[error("chunks not accepted in state {0:?}")]
    ChunkState(RecState),
    #[error("chunk exceeds maximum allowed size")]
    ChunkTooLarge,
}

#[derive(Debug, Clone)]
pub struct RecordingSession {
    pub recording_id: String,
    pub owner_label: String,
    pub state: RecState,
    pub created_at: u64,
    pub started_at: Option<u64>,
    pub ended_at: Option<u64>,
    pub last_write_at: Option<u64>,
    pub bytes: u64,
    pub chunks: u64,
    pub write_errors: u64,
    pub temp_target: PathBuf,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub struct RecordingRegistry {
    sessions: HashMap<String, RecordingSession>,
    max_sessions: usize,
    max_chunk_bytes: usize,
}

impl Default for RecordingRegistry {
    fn default() -> Self {
        Self {
            sessions: HashMap::new(),
            max_sessions: 8,
            max_chunk_bytes: 64 * 1024 * 1024,
        }
    }
}

impl RecordingRegistry {
    fn next_id(&self) -> String {
        for _ in 0..8 {
            let mut b = [0u8; 16];
            rand::rng().fill_bytes(&mut b);
            let id: String = b.iter().map(|x| format!("{x:02x}")).collect();
            if !self.sessions.contains_key(&id) {
                return id;
            }
        }
        unreachable!("128-bit random collision")
    }

    pub fn create(
        &mut self,
        owner_label: &str,
        tmp_dir: &std::path::Path,
    ) -> Result<RecordingSession, RegistryError> {
        let live = self
            .sessions
            .values()
            .filter(|s| !s.state.is_terminal())
            .count();
        if live >= self.max_sessions {
            return Err(RegistryError::TooManySessions);
        }
        let id = self.next_id();
        let temp_target = tmp_dir.join(format!("rec-{id}.webm"));
        let sess = RecordingSession {
            recording_id: id.clone(),
            owner_label: owner_label.to_string(),
            state: RecState::Created,
            created_at: now_ms(),
            started_at: None,
            ended_at: None,
            last_write_at: None,
            bytes: 0,
            chunks: 0,
            write_errors: 0,
            temp_target,
        };
        self.sessions.insert(id, sess.clone());
        Ok(sess)
    }

    pub fn authorize_mut(
        &mut self,
        id: &str,
        owner_label: &str,
    ) -> Result<&mut RecordingSession, RegistryError> {
        if !crate::manifest::is_valid_session_id(id) {
            return Err(RegistryError::BadId);
        }
        let s = self.sessions.get_mut(id).ok_or(RegistryError::NotFound)?;
        if s.owner_label != owner_label {
            return Err(RegistryError::OwnerMismatch);
        }
        Ok(s)
    }

    pub fn transit(&mut self, id: &str, to: RecState) -> Result<(), RegistryError> {
        let s = self.sessions.get_mut(id).ok_or(RegistryError::NotFound)?;
        if !s.state.can_transit_to(to) {
            return Err(RegistryError::IllegalTransition(s.state, to));
        }
        s.state = to;
        if to == RecState::Recording && s.started_at.is_none() {
            s.started_at = Some(now_ms());
        }
        if to.is_terminal() {
            s.ended_at = Some(now_ms());
        }
        Ok(())
    }

    pub fn record_chunk(
        &mut self,
        id: &str,
        owner_label: &str,
        byte_len: usize,
        failed: bool,
    ) -> Result<RecordingSession, RegistryError> {
        if byte_len > self.max_chunk_bytes {
            return Err(RegistryError::ChunkTooLarge);
        }
        let s = self.authorize_mut(id, owner_label)?;
        if !s.state.accepts_chunks() {
            return Err(RegistryError::ChunkState(s.state));
        }
        if s.state == RecState::Created {
            s.state = RecState::Recording;
            s.started_at = Some(now_ms());
        }
        if failed {
            s.write_errors += 1;
        } else {
            s.bytes += byte_len as u64;
            s.chunks += 1;
            s.last_write_at = Some(now_ms());
        }
        Ok(s.clone())
    }

    pub fn forget(&mut self, id: &str) {
        if let Some(s) = self.sessions.get(id) {
            if s.state.is_terminal() {
                self.sessions.remove(id);
            }
        }
    }

    pub fn get(&self, id: &str) -> Option<&RecordingSession> {
        self.sessions.get(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn enforces_state_machine_and_owner() {
        let dir = tempdir().unwrap();
        let mut reg = RecordingRegistry::default();
        let s = reg.create("main", dir.path()).unwrap();

        // Wrong owner rejected
        assert!(matches!(
            reg.record_chunk(&s.recording_id, "floating", 10, false),
            Err(RegistryError::OwnerMismatch)
        ));

        // Valid chunk auto-promotes Created -> Recording
        let updated = reg
            .record_chunk(&s.recording_id, "main", 512, false)
            .unwrap();
        assert_eq!(updated.state, RecState::Recording);
        assert_eq!(updated.bytes, 512);

        // Legal finish transitions
        reg.transit(&s.recording_id, RecState::Stopping).unwrap();
        reg.transit(&s.recording_id, RecState::Finalizing).unwrap();
        reg.transit(&s.recording_id, RecState::Completed).unwrap();
        reg.forget(&s.recording_id);
        assert!(reg.get(&s.recording_id).is_none());

        // Discard transition from Stopping is legal
        let s2 = reg.create("main", dir.path()).unwrap();
        reg.transit(&s2.recording_id, RecState::Recording).unwrap();
        reg.transit(&s2.recording_id, RecState::Stopping).unwrap();
        reg.transit(&s2.recording_id, RecState::Discarded).unwrap();
        reg.forget(&s2.recording_id);
        assert!(reg.get(&s2.recording_id).is_none());
    }
}
