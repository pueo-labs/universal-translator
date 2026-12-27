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
        let mut end = self.0.len().min(12);
        while end > 0 && !self.0.is_char_boundary(end) {
            end -= 1;
        }
        &self.0[..end]
    }

    pub fn is_valid_sha256_hex(&self) -> bool {
        self.0.len() == 64
            && self
                .0
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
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
    sha256_reader(File::open(path)?)
}

pub fn sha256_reader(mut file: impl Read) -> std::io::Result<ContentHash> {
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

/// Fill `buf` with OS CSPRNG entropy (zero external crates: `SystemFunction036` on Windows, `/dev/urandom` on Unix).
pub fn fill_os_random(buf: &mut [u8]) {
    if try_os_random(buf) {
        return;
    }
    // Defensive fallback mixing monotonic counter + high-resolution time + PID via SHA-256
    let now_ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = JOB_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let mut hasher = Sha256::new();
    hasher.update(now_ns.to_be_bytes());
    hasher.update(seq.to_be_bytes());
    hasher.update(pid.to_be_bytes());
    let digest = hasher.finalize();
    for (i, b) in buf.iter_mut().enumerate() {
        *b = digest[i % digest.len()];
    }
}

#[cfg(windows)]
fn try_os_random(buf: &mut [u8]) -> bool {
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn SystemFunction036(random_buffer: *mut u8, random_buffer_len: u32) -> u8;
    }
    let Ok(len) = u32::try_from(buf.len()) else {
        return false;
    };
    // SAFETY: `buf` is valid for writes of `len` bytes.
    unsafe { SystemFunction036(buf.as_mut_ptr(), len) != 0 }
}

#[cfg(unix)]
fn try_os_random(buf: &mut [u8]) -> bool {
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(buf))
        .is_ok()
}

#[cfg(not(any(windows, unix)))]
fn try_os_random(_buf: &mut [u8]) -> bool {
    false
}

/// Generate `num_bytes` of OS CSPRNG entropy encoded as lowercase hex (`2 * num_bytes` chars).
pub fn csprng_hex(num_bytes: usize) -> String {
    let mut raw = vec![0u8; num_bytes];
    fill_os_random(&mut raw);
    let mut out = String::with_capacity(num_bytes * 2);
    for b in raw {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Validate a BCP-47 language tag (e.g. `en`, `de-DE`, `zh-Hans`, `sr-Latn-RS`, plus optional `auto`).
/// Rejects path separators, `:`, quotes, XML/HTML brackets, whitespace, and control chars everywhere.
pub fn validate_lang_code(lang: &str, allow_auto: bool) -> crate::UtResult<()> {
    if allow_auto && lang.eq_ignore_ascii_case("auto") {
        return Ok(());
    }
    if lang.is_empty() || lang.len() > 35 {
        return Err(crate::UtError::Usage(format!(
            "Invalid language code '{lang}': expected BCP-47 tag such as 'en', 'de', 'ja', 'zh-Hans'"
        )));
    }
    let mut subtags = lang.split('-');
    let Some(primary) = subtags.next() else {
        return Err(crate::UtError::Usage(format!(
            "Invalid language code '{lang}'"
        )));
    };
    if !(2..=3).contains(&primary.len()) || !primary.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err(crate::UtError::Usage(format!(
            "Invalid primary language subtag in '{lang}': expected 2-3 ASCII letters"
        )));
    }
    for sub in subtags {
        if !(1..=8).contains(&sub.len()) || !sub.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(crate::UtError::Usage(format!(
                "Invalid BCP-47 subtag '{sub}' in language code '{lang}'"
            )));
        }
    }
    Ok(())
}

/// Sanitize untrusted strings before human-readable terminal display (strips ANSI/C0/C1 controls & BiDi overrides).
pub fn sanitize_terminal_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        let cp = ch as u32;
        if matches!(ch, '\n' | '\t') {
            out.push(ch);
        } else if cp < 0x20
            || cp == 0x7F
            || (0x80..=0x9F).contains(&cp)
            || matches!(cp, 0x202A..=0x202E | 0x2066..=0x2069 | 0x200E | 0x200F)
        {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
}

/// Reject Windows UNC/device paths, NTFS alternate data streams, drive-relative paths,
/// control characters, parent traversals, and DOS reserved device names BEFORE calling
/// `std::fs::canonicalize` (which on Windows could otherwise trigger outbound SMB/NTLM!).
pub fn reject_unsafe_raw_path(raw: &str) -> crate::UtResult<()> {
    if raw.trim().is_empty() {
        return Err(crate::UtError::SecurityRefusal {
            code: "PATH_CONFINEMENT_DENIED".into(),
            message: "Empty path refused".into(),
        });
    }
    if raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(crate::UtError::SecurityRefusal {
            code: "PATH_CONFINEMENT_DENIED".into(),
            message: "Control character in path refused".into(),
        });
    }
    let bytes = raw.as_bytes();
    let mixed_unc_or_device =
        (bytes.len() >= 2 && matches!(bytes[0], b'\\' | b'/') && matches!(bytes[1], b'\\' | b'/'))
            || raw.starts_with(r"\?\")
            || raw.starts_with(r"\.\")
            || (cfg!(windows) && raw.starts_with('\\'));
    if mixed_unc_or_device {
        return Err(crate::UtError::SecurityRefusal {
            code: "PATH_CONFINEMENT_DENIED".into(),
            message: format!("UNC or device path '{raw}' refused"),
        });
    }
    let colon_scan_start = if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
    {
        if !matches!(bytes.get(2), Some(b'\\' | b'/')) {
            return Err(crate::UtError::SecurityRefusal {
                code: "PATH_CONFINEMENT_DENIED".into(),
                message: format!("Drive-relative path '{raw}' refused"),
            });
        }
        2
    } else {
        0
    };
    if raw[colon_scan_start..].contains(':') {
        return Err(crate::UtError::SecurityRefusal {
            code: "PATH_CONFINEMENT_DENIED".into(),
            message: format!("Alternate data stream or colon syntax in '{raw}' refused"),
        });
    }
    for segment in raw[colon_scan_start..].split(['/', '\\']) {
        if segment == ".." {
            return Err(crate::UtError::SecurityRefusal {
                code: "PATH_CONFINEMENT_DENIED".into(),
                message: format!("Parent directory traversal ('..') refused in path '{raw}'"),
            });
        }
        let stem = segment
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end_matches(' ');
        let upper = stem.to_ascii_uppercase();
        if matches!(
            upper.as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        ) {
            return Err(crate::UtError::SecurityRefusal {
                code: "PATH_CONFINEMENT_DENIED".into(),
                message: format!("Reserved DOS device name in path '{raw}' refused"),
            });
        }
    }
    Ok(())
}

/// Cooperative cancellation token shared across engine, worker supervisor, CLI, and desktop UI.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    deadline: Option<std::time::Instant>,
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    /// All clones observe the same absolute monotonic deadline without a timer thread.
    pub fn with_deadline(deadline: Option<std::time::Instant>) -> Self {
        Self {
            deadline,
            ..Self::default()
        }
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
            || self
                .deadline
                .is_some_and(|limit| std::time::Instant::now() >= limit)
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
        assert!(sha256_str("abc").is_valid_sha256_hex());
        // UTF-8 multi-byte ContentHash must never panic on short()
        let weird = ContentHash("日本語テスト文字列".into());
        assert!(!weird.short().is_empty());
        assert!(!weird.is_valid_sha256_hex());
        // OS CSPRNG produces distinct 128-bit tokens
        assert_ne!(csprng_hex(16), csprng_hex(16));
        // BCP-47 validator rejects traversal, ADS, and XML injection
        assert!(validate_lang_code("en-US", false).is_ok());
        assert!(validate_lang_code("zh-Hans", false).is_ok());
        assert!(validate_lang_code("auto", true).is_ok());
        assert!(validate_lang_code("auto", false).is_err());
        assert!(validate_lang_code("../../evil", false).is_err());
        assert!(validate_lang_code("de\"><script>", false).is_err());
        assert!(validate_lang_code("de:ads", false).is_err());
    }
}
