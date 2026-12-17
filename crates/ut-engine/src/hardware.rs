//! Portable planning hints. Never start a runtime, pick a GPU or change a requested backend.
use serde::{Deserialize, Serialize};
#[cfg(any(test, target_os = "linux"))]
use std::path::Path;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Memory {
    pub total: u64,
    pub limit: Option<u64>,
    pub available: Option<u64>,
}

impl Memory {
    pub fn ceiling(&self) -> u64 {
        self.limit.map_or(self.total, |n| {
            if self.total == 0 {
                n
            } else {
                n.min(self.total)
            }
        })
    }

    pub fn guidance(&self) -> String {
        let usable = self.available.unwrap_or_else(|| self.ceiling());
        if self.available.is_none() && usable == 0 {
            return "Memory unknown. Check the model requirements before loading.".into();
        }
        let tip = match usable >> 30 {
            0..=3 => "Use a small CPU model or inspect files without a model.",
            4..=7 => {
                "Start with a small quantized model. Close other applications before larger jobs."
            }
            8..=15 => "Try one 4-bit translation model at a time with a short context.",
            _ => {
                "Start with a 4-bit model. Compare quality and memory before increasing precision."
            }
        };
        if self.available.is_none() {
            format!("Available memory unknown. {tip}")
        } else {
            tip.into()
        }
    }

    #[cfg(any(test, target_os = "linux"))]
    fn constrain(&mut self, max: u64, current: Option<u64>) {
        self.limit = Some(self.limit.map_or(max, |other| other.min(max)));
        let room = max.saturating_sub(current.unwrap_or(0));
        self.available = match (self.available, current) {
            (Some(a), _) => Some(a.min(room)),
            (_, Some(_)) => Some(room),
            _ => None,
        };
    }
}

#[cfg(any(test, target_os = "linux"))]
fn linux_memory(text: &str, group: &str, root: &Path) -> Memory {
    let field = |key: &str| {
        text.lines().find_map(|s| {
            s.strip_prefix(key)?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()?
                .checked_mul(1024)
        })
    };
    let mut m = Memory {
        total: field("MemTotal:").unwrap_or(0),
        available: field("MemAvailable:"),
        limit: None,
    };
    let path = group
        .lines()
        .find_map(|line| line.strip_prefix("0::/"))
        .unwrap_or("");
    let relative = Path::new(path);
    let mut dir = if relative
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        root.join(relative)
    } else {
        root.to_owned()
    };
    loop {
        let number = |name| {
            std::fs::read_to_string(dir.join(name))
                .ok()?
                .trim()
                .parse::<u64>()
                .ok()
        };
        if let Some(max) = number("memory.max") {
            m.constrain(max, number("memory.current"));
        }
        if dir == root || !dir.pop() {
            break;
        }
    }
    m
}

#[cfg(target_os = "linux")]
pub(super) fn memory() -> Memory {
    linux_memory(
        &std::fs::read_to_string("/proc/meminfo").unwrap_or_default(),
        &std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default(),
        Path::new("/sys/fs/cgroup"),
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalModel {
    pub backend: String,
    pub file_bytes: Option<u64>,
    pub sha256_verified: Option<bool>,
    pub status: String,
    pub advice: String,
}

fn inspect(
    backend: &str,
    path: Option<PathBuf>,
    digest: &str,
    memory: Memory,
    server: bool,
    verify: bool,
) -> LocalModel {
    let file = path.filter(|p| p.is_file());
    let size = file
        .as_ref()
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|m| m.len());
    let verified = if verify {
        file.as_ref().map(|p| {
            ut_core::sha256_file(p).is_ok_and(|sha| sha.as_str().eq_ignore_ascii_case(digest))
        })
    } else {
        None
    };
    let (status, advice) = match size {
        None => ("missing", "Choose a local file from the model setup guide."),
        Some(0) => ("invalid", "The file is empty."),
        Some(_) if verified == Some(false) => (
            "invalid",
            "Digest verification failed. Check the local file.",
        ),
        Some(_) if !server => (
            "runtime_missing",
            "Install llama-server or set UT_LLAMA_SERVER.",
        ),
        Some(bytes)
            if memory.available.is_some_and(|n| bytes >= n)
                || (memory.ceiling() > 0 && bytes >= memory.ceiling()) =>
        {
            (
                "memory_pressure",
                "The file alone meets or exceeds the available system memory. Try a smaller model or check accelerator capacity.",
            )
        }
        Some(_) if verified == Some(true) => (
            "verified",
            "Digest matches. Memory use also depends on context and device.",
        ),
        Some(_) => (
            "found",
            "Verify the file before use. Runtime memory is not measured.",
        ),
    };
    LocalModel {
        backend: backend.into(),
        file_bytes: size,
        sha256_verified: verified,
        status: status.into(),
        advice: advice.into(),
    }
}

pub(super) fn models(m: Memory, server: bool, verify: bool) -> Vec<LocalModel> {
    use ut_core::index;
    let folder = index::folder().ok();
    let mut rows = Vec::new();
    for q in ["q4", "q6"] {
        if let Ok((file, digest)) = index::weights(q) {
            rows.push(inspect(
                &format!("index:{q}"),
                folder.as_ref().map(|p| p.join(file)),
                digest,
                m,
                server,
                verify,
            ));
        }
    }
    rows.push(inspect(
        "index:vision",
        folder.map(|p| p.join(index::PROJECTOR.0)),
        index::PROJECTOR.1,
        m,
        server,
        verify,
    ));
    rows.push(inspect(
        "hy-mt3:7b",
        index::hy_folder().ok().map(|p| p.join(index::HY_FILE)),
        index::HY_SHA,
        m,
        server,
        verify,
    ));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parent_container_and_free_memory_both_constrain_advice() {
        let root = std::env::temp_dir().join(format!("ut-memory-{}", ut_core::JobId::new()));
        let group = root.join("user.slice").join("demo");
        std::fs::create_dir_all(&group).expect("fixture");
        let gib = 1024u64.pow(3);
        std::fs::write(group.join("memory.max"), "max\n").expect("unlimited leaf");
        for (file, n) in [("memory.max", 6), ("memory.current", 4)] {
            std::fs::write(root.join("user.slice").join(file), (n * gib).to_string())
                .expect("parent");
        }
        let host = "MemTotal: 201326592 kB\nMemAvailable: 94371840 kB\n";
        let m = linux_memory(host, "0::/user.slice/demo\n", &root);
        assert_eq!(
            (m.total, m.ceiling(), m.available),
            (192 * gib, 6 * gib, Some(2 * gib))
        );
        assert!(m.guidance().contains("small CPU"));
        assert_eq!(
            linux_memory(host, "0::/../../user.slice", &root).limit,
            None
        );
        assert!(Memory::default().guidance().contains("unknown"));
        let mut m = Memory::default();
        m.constrain(12 * gib, None);
        assert!(m.guidance().contains("4-bit"));
        m.constrain(4096, Some(9999));
        assert_eq!(m.available, Some(0));
        std::fs::remove_dir_all(root).expect("cleanup");
    }
    #[test]
    fn files_are_distinct_from_valid_models_and_runtime_readiness() {
        let path = std::env::temp_dir().join(format!("ut-weight-{}", ut_core::JobId::new()));
        let m = Memory::default();
        let inspect_file = |mem, server, check, digest| {
            inspect("test", Some(path.clone()), digest, mem, server, check)
        };
        assert_eq!(inspect_file(m, true, false, "").status, "missing");
        std::fs::write(&path, b"abcd").expect("write");
        let sha = ut_core::sha256_bytes(b"abcd");
        assert_eq!(inspect_file(m, true, false, "").status, "found");
        assert_eq!(inspect_file(m, true, true, "bad").status, "invalid");
        assert_eq!(inspect_file(m, true, true, sha.as_str()).status, "verified");
        assert_eq!(inspect_file(m, false, false, "").status, "runtime_missing");
        assert_eq!(
            inspect_file(
                Memory {
                    available: Some(3),
                    ..m
                },
                true,
                false,
                ""
            )
            .status,
            "memory_pressure"
        );
        std::fs::remove_file(path).expect("cleanup");
    }
}
