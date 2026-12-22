#[cfg(not(target_os = "linux"))]
use crate::hardware::Memory;
use crate::hardware::{self, LocalModel};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use ut_core::{SCHEMA_VERSION, UtResult};
use ut_registry::ModelRegistry;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeProbe {
    pub name: String,
    pub available: bool,
    pub path_or_endpoint: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledPackStatus {
    pub pack_id: String,
    pub version: String,
    pub backend: String,
    pub license_spdx: String,
    pub qualified_pairs: Vec<String>,
    pub min_ram_bytes: u64,
    pub fits_device_ram: bool,
    pub sha256_verified: Option<bool>,
}

/// Offline hardware, runtime, codec, storage, and CAS model-pack capability report
/// ("Know what each device can do" — zero outbound network, zero downloads).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceDoctorReport {
    pub schema_version: u32,
    pub os: String,
    pub arch: String,
    pub cpu_threads: usize,
    pub total_ram_bytes: u64,
    pub total_ram_gib: f64,
    #[serde(default)]
    pub available_ram_bytes: Option<u64>,
    #[serde(default)]
    pub memory_limit_bytes: Option<u64>,
    #[serde(default)]
    pub specialist_models: Vec<LocalModel>,
    #[serde(default)]
    pub recording_models_found: bool,
    pub network_egress: String,
    pub recommended_tier: String,
    pub runtimes: Vec<RuntimeProbe>,
    pub ollama_local_models: Vec<String>,
    pub registry_root: String,
    pub installed_packs: Vec<InstalledPackStatus>,
    pub db_path: String,
    pub db_writable: bool,
    pub builtin_formats: Vec<String>,
    pub tier1_audio_codecs: Vec<String>,
    pub tier2_ffmpeg_available: bool,
    #[serde(default)]
    pub worker_sandbox: ut_model_ipc::WorkerSandboxAudit,
    pub notes: Vec<String>,
}

/// Inspect local device capabilities, installed local runtimes, loopback Ollama tags (strictly 127.0.0.1),
/// and SHA-256 CAS model registry with zero outbound network egress.
pub fn run_doctor(verify_models: bool) -> UtResult<DeviceDoctorReport> {
    let cpu_threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    #[cfg(target_os = "linux")]
    let memory = hardware::memory();
    #[cfg(not(target_os = "linux"))]
    let memory = detect_memory();
    let total_ram_bytes = memory.total;
    let total_ram_gib = (total_ram_bytes as f64) / (1024.0 * 1024.0 * 1024.0);
    let recommended_tier = memory.guidance();
    let llama_server = probe_binary("llama-server", Some("UT_LLAMA_SERVER"));
    let llama_cli = probe_binary("llama-cli", Some("UT_LLAMA_CLI"));
    let whisper_cli = probe_binary("whisper-cli", Some("UT_WHISPER_CLI"));
    let ffmpeg = probe_binary("ffmpeg", Some("UT_FFMPEG_BIN"));
    let tier2_ffmpeg_available = ffmpeg.available;

    let ollama_port: u16 = std::env::var("UT_OLLAMA_PORT")
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(11434);
    let ollama_local_models = probe_loopback_ollama_models(ollama_port);
    let ollama_probe = RuntimeProbe {
        name: "ollama-loopback".into(),
        available: !ollama_local_models.is_empty() || probe_binary("ollama", None).available,
        path_or_endpoint: Some(format!("127.0.0.1:{ollama_port}")),
        detail: if !ollama_local_models.is_empty() {
            format!(
                "{} local model(s) ready on loopback",
                ollama_local_models.len()
            )
        } else {
            "Loopback daemon not responding or no local models pulled".into()
        },
    };

    let specialist_models = hardware::models(memory, llama_server.available, verify_models);
    let runtimes = vec![llama_server, llama_cli, whisper_cli, ollama_probe, ffmpeg];

    let reg_root = ModelRegistry::default_root();
    let mut installed_packs = Vec::new();
    let mut notes = Vec::new();
    if let Ok(reg) = ModelRegistry::open(&reg_root) {
        let verified_map: std::collections::HashMap<String, bool> = if verify_models {
            reg.verify_all()
                .unwrap_or_default()
                .into_iter()
                .map(|r| (format!("{}@{}", r.pack_id, r.version), r.verified))
                .collect()
        } else {
            std::collections::HashMap::new()
        };
        if let Ok(packs) = reg.list_packs() {
            for p in packs {
                let fits = memory.ceiling() > 0 && p.min_ram_bytes <= memory.ceiling();
                let key = format!("{}@{}", p.pack_id, p.version);
                installed_packs.push(InstalledPackStatus {
                    pack_id: p.pack_id,
                    version: p.version,
                    backend: p.backend,
                    license_spdx: p.license_spdx,
                    qualified_pairs: p.qualified_pairs,
                    min_ram_bytes: p.min_ram_bytes,
                    fits_device_ram: fits,
                    sha256_verified: verified_map.get(&key).copied(),
                });
            }
        }
    }

    let db_path = crate::default_db_path();
    let db_writable = ut_store::UtStore::open(&db_path).is_ok();

    if installed_packs.is_empty()
        && ollama_local_models.is_empty()
        && !specialist_models
            .iter()
            .any(|m| m.backend != "index:vision" && m.file_bytes.is_some())
    {
        notes.push(
            "No local model weights detected yet. Import a GGUF explicitly via `translator models import <pack_id> <file.gguf>` or point `--backend` to a local llama-server-gguf / ollama model."
                .into(),
        );
    }
    if !tier2_ffmpeg_available {
        notes.push(
            "Pure-Rust Tier-1 audio (WAV, FLAC, MP3, M4A, OGG Vorbis) is built-in; install `ffmpeg` only if you need opt-in `--allow-ffmpeg` for Opus/video containers."
                .into(),
        );
    }

    Ok(DeviceDoctorReport {
        schema_version: SCHEMA_VERSION,
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        cpu_threads,
        total_ram_bytes,
        available_ram_bytes: memory.available,
        memory_limit_bytes: memory.limit,
        specialist_models,
        recording_models_found: crate::speech::available(),
        total_ram_gib: (total_ram_gib * 10.0).round() / 10.0,
        network_egress: "denied".into(),
        recommended_tier,
        runtimes,
        ollama_local_models,
        registry_root: reg_root.display().to_string(),
        installed_packs,
        db_path: db_path.display().to_string(),
        db_writable,
        builtin_formats: vec![
            "docx",
            "pptx",
            "xlsx",
            "md",
            "html",
            "txt",
            "srt",
            "vtt",
            "po",
            "xcstrings",
            "android-xml",
            "ftl",
            "mf2",
            "arb",
            "xliff-2.2",
            "ut-transcript",
            "pdf (local IR & bilingual overlay)",
        ]
        .into_iter()
        .map(ToString::to_string)
        .collect(),
        tier1_audio_codecs: vec!["wav", "flac", "mp3", "m4a/aac", "ogg-vorbis"]
            .into_iter()
            .map(ToString::to_string)
            .collect(),
        tier2_ffmpeg_available,
        worker_sandbox: ut_model_ipc::worker_sandbox_audit(),
        notes,
    })
}

fn probe_binary(default_name: &str, env_override: Option<&str>) -> RuntimeProbe {
    let candidate = env_override
        .and_then(|k| std::env::var(k).ok())
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from);

    let resolved = if let Some(p) = candidate {
        if p.is_file() {
            Some(p)
        } else {
            find_in_path(&p.to_string_lossy())
        }
    } else {
        find_in_path(default_name)
    };

    match resolved {
        Some(path) => RuntimeProbe {
            name: default_name.to_string(),
            available: true,
            path_or_endpoint: Some(path.display().to_string()),
            detail: "Found on local PATH / override".into(),
        },
        None => RuntimeProbe {
            name: default_name.to_string(),
            available: false,
            path_or_endpoint: None,
            detail: "Not found on PATH".into(),
        },
    }
}

fn find_in_path(bin: &str) -> Option<PathBuf> {
    let p = Path::new(bin);
    if p.is_file() {
        return Some(p.to_path_buf());
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let direct = dir.join(bin);
        if direct.is_file() {
            return Some(direct);
        }
        #[cfg(windows)]
        {
            if !bin.to_ascii_lowercase().ends_with(".exe") {
                let exe = dir.join(format!("{bin}.exe"));
                if exe.is_file() {
                    return Some(exe);
                }
            }
        }
    }
    None
}

/// Strictly loopback (`127.0.0.1`) non-blocking probe of already-installed Ollama tags (300ms timeout, zero egress).
pub fn probe_loopback_ollama_models(port: u16) -> Vec<String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else {
        return Vec::new();
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(300)));
    let req =
        format!("GET /api/tags HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    if stream.write_all(req.as_bytes()).is_err() {
        return Vec::new();
    }
    let mut raw = Vec::new();
    let _ = stream.take(512 * 1024).read_to_end(&mut raw);
    let text = String::from_utf8_lossy(&raw);
    let Some((_, body)) = text.split_once("\r\n\r\n") else {
        return Vec::new();
    };
    // Handle chunked or plain JSON gracefully
    let json_start = body.find('{').unwrap_or(0);
    let json_end = body.rfind('}').map(|i| i + 1).unwrap_or(body.len());
    if json_end <= json_start {
        return Vec::new();
    }
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&body[json_start..json_end]) else {
        return Vec::new();
    };
    val.get("models")
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .filter(|item| {
                    item.get("remote_host").is_none_or(|v| v.is_null())
                        && item.get("remote_model").is_none_or(|v| v.is_null())
                })
                .filter_map(|item| {
                    item.get("name")
                        .and_then(|n| n.as_str())
                        .filter(|name| !name.ends_with("-cloud") && !name.ends_with(":cloud"))
                        .map(ToString::to_string)
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(windows)]
fn detect_memory() -> Memory {
    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
    }
    let mut ms = MemoryStatusEx {
        dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
        dw_memory_load: 0,
        ull_total_phys: 0,
        ull_avail_phys: 0,
        ull_total_page_file: 0,
        ull_avail_page_file: 0,
        ull_total_virtual: 0,
        ull_avail_virtual: 0,
        ull_avail_extended_virtual: 0,
    };
    // SAFETY: `ms` has exact `dw_length` set to `size_of::<MemoryStatusEx>()` as required by Win32.
    let ok = unsafe { GlobalMemoryStatusEx(&mut ms) };
    if ok != 0 {
        Memory {
            total: ms.ull_total_phys,
            available: Some(ms.ull_avail_phys),
            limit: None,
        }
    } else {
        Memory::default()
    }
}

#[cfg(target_os = "macos")]
fn detect_memory() -> Memory {
    let total = Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .trim()
                .parse::<u64>()
                .ok()
        })
        .unwrap_or(0);
    Memory {
        total,
        ..Memory::default()
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn detect_memory() -> Memory {
    Memory::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_reports_offline_capabilities_and_cpu_ram() {
        let rep = run_doctor(false).expect("doctor");
        assert_eq!(rep.schema_version, SCHEMA_VERSION);
        assert_eq!(rep.network_egress, "denied");
        assert!(rep.cpu_threads >= 1);
        assert!(rep.total_ram_bytes > 0);
        assert!(rep.builtin_formats.iter().any(|f| f == "docx"));
        assert!(rep.builtin_formats.iter().any(|f| f == "mf2"));
        assert!(rep.tier1_audio_codecs.iter().any(|c| c == "wav"));
        assert!(rep.worker_sandbox.out_of_process);
        assert_eq!(rep.worker_sandbox.proxy_env_stripped.len(), 8);
    }
}
