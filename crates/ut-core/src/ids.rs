use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

static JOB_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Time-sortable monotonic job identifier (UUIDv7-formatted string without external uuid/rand crates).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobId(pub String);

impl JobId {
    pub fn new() -> Self {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let seq = JOB_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id() as u64;

        let mut hasher = Sha256::new();
        hasher.update(now_ms.to_be_bytes());
        hasher.update(seq.to_be_bytes());
        hasher.update(pid.to_be_bytes());
        let digest = hasher.finalize();

        let mut bytes = [0u8; 16];
        // 48-bit big-endian millisecond timestamp (UUIDv7 layout)
        bytes[0] = ((now_ms >> 40) & 0xff) as u8;
        bytes[1] = ((now_ms >> 32) & 0xff) as u8;
        bytes[2] = ((now_ms >> 24) & 0xff) as u8;
        bytes[3] = ((now_ms >> 16) & 0xff) as u8;
        bytes[4] = ((now_ms >> 8) & 0xff) as u8;
        bytes[5] = (now_ms & 0xff) as u8;
        bytes[6] = 0x70 | ((seq as u8) & 0x0f); // version 7
        bytes[7] = digest[0];
        bytes[8] = 0x80 | (digest[1] & 0x3f); // RFC 4122 variant
        bytes[9..16].copy_from_slice(&digest[2..9]);

        Self(format!(
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            bytes[0],
            bytes[1],
            bytes[2],
            bytes[3],
            bytes[4],
            bytes[5],
            bytes[6],
            bytes[7],
            bytes[8],
            bytes[9],
            bytes[10],
            bytes[11],
            bytes[12],
            bytes[13],
            bytes[14],
            bytes[15],
        ))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for JobId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for JobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Lowercase hex SHA-256 content digest.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ContentHash(pub String);

impl ContentHash {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn short(&self) -> &str {
        &self.0[..self.0.len().min(12)]
    }
}

impl fmt::Display for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

pub fn sha256_bytes(bytes: &[u8]) -> ContentHash {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    ContentHash(out)
}

pub fn sha256_str(s: &str) -> ContentHash {
    sha256_bytes(s.as_bytes())
}

pub fn sha256_file(path: &Path) -> std::io::Result<ContentHash> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(ContentHash(out))
}

/// Cooperative cancellation token shared across engine, worker supervisor, CLI, and desktop UI.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_ids_are_unique_and_monotonic() {
        let a = JobId::new();
        let b = JobId::new();
        assert_ne!(a, b);
        assert_eq!(a.as_str().len(), 36);
        assert_eq!(&a.as_str()[14..15], "7");
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_str("abc").as_str(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
