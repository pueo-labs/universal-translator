use serde::{Deserialize, Serialize};

/// Explicit runtime isolation inventory for `ut-worker`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerSandboxAudit {
    pub os: String,
    pub out_of_process: bool,
    pub parent_death_bound: String,
    pub proxy_env_stripped: Vec<String>,
    pub core_dumps_disabled_on_worker: bool,
    pub windows_job_ui_restrictions: bool,
    #[serde(default)]
    pub windows_job_active_process_limit: Option<u32>,
    pub linux_seccomp_offline_net_deny: bool,
    #[serde(default)]
    pub linux_landlock_supported: bool,
    pub kernel_network_sandbox: String,
    #[serde(default)]
    pub kernel_filesystem_sandbox: String,
}

impl Default for WorkerSandboxAudit {
    fn default() -> Self {
        worker_sandbox_audit()
    }
}

/// Active kernel/OS hardening state applied inside the worker child process itself.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerHardeningStatus {
    pub core_dumps_disabled: bool,
    pub linux_no_new_privs: bool,
    pub linux_seccomp_net_denied: bool,
    #[serde(default)]
    pub linux_landlock_fs_confined: bool,
}

/// Return `true` only for purely local offline worker backends that require zero sockets.
/// Loopback HTTP backends (`ollama:*`, `index:*`, `hy-mt3:7b`, `llama-server*`) intentionally
/// return `false` so local `127.0.0.1` model connections continue functioning.
pub fn is_offline_worker_backend(backend_spec: &str) -> bool {
    let trimmed = backend_spec.trim();
    trimmed == "fake" || trimmed.starts_with("fake:") || trimmed.starts_with("llama-cli:")
}

/// Inspect active out-of-process worker isolation guarantees on the current OS without overclaiming.
pub fn worker_sandbox_audit() -> WorkerSandboxAudit {
    let parent_death_bound = if cfg!(windows) {
        "job_object_kill_on_close"
    } else if cfg!(target_os = "linux") {
        "pr_set_pdeathsig_sigkill"
    } else {
        "setpgid_pipe_eof"
    };
    let linux_seccomp_offline_net_deny = cfg!(all(
        target_os = "linux",
        target_endian = "little",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ));
    let kernel_network_sandbox = if linux_seccomp_offline_net_deny {
        "linux_seccomp_bpf_offline_af_inet_deny"
    } else if cfg!(target_os = "windows") {
        "windows_job_ui_limits_appcontainer_planned"
    } else if cfg!(target_os = "macos") {
        "unix_rlimit_core_app_sandbox_planned"
    } else {
        "unconfigured"
    };
    let linux_landlock_supported = {
        #[cfg(all(
            target_os = "linux",
            target_endian = "little",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ))]
        {
            probe_linux_landlock_abi().is_some()
        }
        #[cfg(not(all(
            target_os = "linux",
            target_endian = "little",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )))]
        {
            false
        }
    };
    let kernel_filesystem_sandbox = if cfg!(all(
        target_os = "linux",
        target_endian = "little",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )) {
        if linux_landlock_supported {
            "linux_landlock_offline_ro"
        } else {
            "linux_landlock_unsupported_kernel"
        }
    } else if cfg!(target_os = "windows") {
        "windows_job_process_ui_limits_appcontainer_planned"
    } else if cfg!(target_os = "macos") {
        "unix_rlimit_core_app_sandbox_planned"
    } else {
        "unconfigured"
    };
    WorkerSandboxAudit {
        os: std::env::consts::OS.to_string(),
        out_of_process: true,
        parent_death_bound: parent_death_bound.to_string(),
        proxy_env_stripped: vec![
            "HTTP_PROXY".to_string(),
            "HTTPS_PROXY".to_string(),
            "ALL_PROXY".to_string(),
            "NO_PROXY".to_string(),
            "http_proxy".to_string(),
            "https_proxy".to_string(),
            "all_proxy".to_string(),
            "no_proxy".to_string(),
        ],
        core_dumps_disabled_on_worker: cfg!(unix),
        windows_job_ui_restrictions: cfg!(windows),
        windows_job_active_process_limit: cfg!(windows).then_some(4),
        linux_seccomp_offline_net_deny,
        linux_landlock_supported,
        kernel_network_sandbox: kernel_network_sandbox.to_string(),
        kernel_filesystem_sandbox: kernel_filesystem_sandbox.to_string(),
    }
}

#[cfg(all(
    target_os = "linux",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn probe_linux_landlock_abi() -> Option<i32> {
    const SYS_LANDLOCK_CREATE_RULESET: libc::c_long = 444;
    const LANDLOCK_CREATE_RULESET_VERSION: libc::c_uint = 1;
    // SAFETY: ABI version query passes null attribute pointer, 0 size, and version flag.
    let abi = unsafe {
        libc::syscall(
            SYS_LANDLOCK_CREATE_RULESET,
            std::ptr::null::<libc::c_void>(),
            0usize,
            LANDLOCK_CREATE_RULESET_VERSION,
        )
    };
    (abi >= 1).then_some(abi as i32)
}

#[cfg(all(
    target_os = "linux",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn install_linux_landlock_fs_sandbox(backend_spec: &str) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;

    // Never confine filesystem writes during instrumented coverage profiling runs.
    if std::env::var_os("LLVM_PROFILE_FILE").is_some() {
        return false;
    }

    let Some(abi) = probe_linux_landlock_abi() else {
        return false;
    };

    const SYS_LANDLOCK_CREATE_RULESET: libc::c_long = 444;
    const SYS_LANDLOCK_ADD_RULE: libc::c_long = 445;
    const SYS_LANDLOCK_RESTRICT_SELF: libc::c_long = 446;
    const LANDLOCK_RULE_PATH_BENEATH: libc::c_uint = 1;
    const PR_SET_NO_NEW_PRIVS: libc::c_int = 38;

    const ACCESS_EXECUTE: u64 = 1 << 0;
    const ACCESS_WRITE_FILE: u64 = 1 << 1;
    const ACCESS_READ_FILE: u64 = 1 << 2;
    const ACCESS_READ_DIR: u64 = 1 << 3;
    const ACCESS_TRUNCATE: u64 = 1 << 14;

    #[repr(C)]
    struct LandlockRulesetAttr {
        handled_access_fs: u64,
    }

    #[repr(C, packed)]
    struct LandlockPathBeneathAttr {
        allowed_access: u64,
        parent_fd: libc::c_int,
    }

    struct OwnedRawFd(libc::c_int);
    impl Drop for OwnedRawFd {
        fn drop(&mut self) {
            if self.0 >= 0 {
                // SAFETY: closes a valid file descriptor solely owned by `OwnedRawFd`.
                unsafe {
                    libc::close(self.0);
                }
            }
        }
    }

    let mut handled_fs: u64 = (1u64 << 13) - 1;
    if abi >= 3 {
        handled_fs |= ACCESS_TRUNCATE;
    }
    let attr = LandlockRulesetAttr {
        handled_access_fs: handled_fs,
    };
    // SAFETY: valid pointer and byte size to stack-allocated `LandlockRulesetAttr`.
    let raw_ruleset = unsafe {
        libc::syscall(
            SYS_LANDLOCK_CREATE_RULESET,
            &attr as *const LandlockRulesetAttr,
            std::mem::size_of::<LandlockRulesetAttr>(),
            0u32,
        )
    };
    if raw_ruleset < 0 {
        return false;
    }
    let ruleset_fd = OwnedRawFd(raw_ruleset as libc::c_int);

    let add_path_rule = |path: &std::path::Path, allow_write: bool| -> bool {
        let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let Ok(meta) = std::fs::metadata(&resolved) else {
            return true;
        };
        let Ok(cpath) = CString::new(resolved.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: `cpath` is NUL-terminated; `O_PATH | O_CLOEXEC` acquires a path fd cleanly.
        let raw_fd = unsafe { libc::open(cpath.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
        if raw_fd < 0 {
            return true;
        }
        let fd = OwnedRawFd(raw_fd);
        let mut access = if meta.is_dir() {
            ACCESS_READ_FILE | ACCESS_READ_DIR | ACCESS_EXECUTE
        } else {
            ACCESS_READ_FILE | ACCESS_EXECUTE
        };
        if allow_write && !meta.is_dir() {
            access |= ACCESS_WRITE_FILE;
        }
        let rule = LandlockPathBeneathAttr {
            allowed_access: access & handled_fs,
            parent_fd: fd.0,
        };
        // SAFETY: valid ruleset fd and packed `LandlockPathBeneathAttr` struct.
        let rc = unsafe {
            libc::syscall(
                SYS_LANDLOCK_ADD_RULE,
                ruleset_fd.0,
                LANDLOCK_RULE_PATH_BENEATH,
                &rule as *const LandlockPathBeneathAttr,
                0u32,
            )
        };
        rc == 0
    };

    let ro_paths: Vec<PathBuf> = [
        "/usr",
        "/lib",
        "/lib64",
        "/etc",
        "/proc/self",
        "/dev/urandom",
        "/dev/zero",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect();
    for p in &ro_paths {
        if !add_path_rule(p, false) {
            return false;
        }
    }
    if !add_path_rule(std::path::Path::new("/dev/null"), true) {
        return false;
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
        && !add_path_rule(parent, false)
    {
        return false;
    }
    if let Some(model_path) = backend_spec.strip_prefix("llama-cli:") {
        let mp = std::path::Path::new(model_path);
        if let Some(parent) = mp.parent()
            && !parent.as_os_str().is_empty()
            && !add_path_rule(parent, false)
        {
            return false;
        }
    }
    if let Some(cli_bin) = std::env::var_os("UT_LLAMA_CLI") {
        let cp = PathBuf::from(cli_bin);
        if let Some(parent) = cp.parent()
            && !parent.as_os_str().is_empty()
            && !add_path_rule(parent, false)
        {
            return false;
        }
    }

    // SAFETY: scalar `PR_SET_NO_NEW_PRIVS` drop before restricting Landlock ruleset.
    let no_new_privs = unsafe {
        libc::prctl(
            PR_SET_NO_NEW_PRIVS,
            1 as libc::c_ulong,
            0 as libc::c_ulong,
            0 as libc::c_ulong,
            0 as libc::c_ulong,
        )
    } == 0;
    if !no_new_privs {
        return false;
    }
    // SAFETY: restricts current worker thread/process with the constructed Landlock ruleset.
    unsafe { libc::syscall(SYS_LANDLOCK_RESTRICT_SELF, ruleset_fd.0, 0u32) == 0 }
}

#[cfg(all(
    target_os = "linux",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn install_linux_seccomp_net_deny() -> (bool, bool) {
    #[repr(C)]
    struct SockFilter {
        code: u16,
        jt: u8,
        jf: u8,
        k: u32,
    }

    #[repr(C)]
    struct SockFprog {
        len: u16,
        filter: *const SockFilter,
    }

    const BPF_LD_W_ABS: u16 = 0x20;
    const BPF_JMP_JEQ_K: u16 = 0x15;
    const BPF_RET_K: u16 = 0x06;
    const SECCOMP_RET_KILL_THREAD: u32 = 0x0000_0000;
    const SECCOMP_RET_ALLOW: u32 = 0x7FFF_0000;
    const SECCOMP_RET_ERRNO: u32 = 0x0005_0000;
    const PR_SET_NO_NEW_PRIVS: libc::c_int = 38;
    const PR_SET_SECCOMP: libc::c_int = 22;
    const SECCOMP_MODE_FILTER: libc::c_ulong = 2;

    #[cfg(target_arch = "x86_64")]
    const EXPECTED_ARCH: u32 = 0xC000_003E;
    #[cfg(target_arch = "aarch64")]
    const EXPECTED_ARCH: u32 = 0xC000_00B7;

    // SAFETY: `PR_SET_NO_NEW_PRIVS` with scalar integer arguments takes no pointers and irreversibly
    // drops privilege escalation inside the current worker child process only.
    let no_new_privs = unsafe {
        libc::prctl(
            PR_SET_NO_NEW_PRIVS,
            1 as libc::c_ulong,
            0 as libc::c_ulong,
            0 as libc::c_ulong,
            0 as libc::c_ulong,
        )
    } == 0;
    if !no_new_privs {
        return (false, false);
    }

    let filter: [SockFilter; 10] = [
        // 0: load seccomp_data.arch (offset 4)
        SockFilter {
            code: BPF_LD_W_ABS,
            jt: 0,
            jf: 0,
            k: 4,
        },
        // 1: verify native arch to avoid compat ABI confusion
        SockFilter {
            code: BPF_JMP_JEQ_K,
            jt: 1,
            jf: 0,
            k: EXPECTED_ARCH,
        },
        // 2: kill thread on non-native ABI
        SockFilter {
            code: BPF_RET_K,
            jt: 0,
            jf: 0,
            k: SECCOMP_RET_KILL_THREAD,
        },
        // 3: load seccomp_data.nr (offset 0)
        SockFilter {
            code: BPF_LD_W_ABS,
            jt: 0,
            jf: 0,
            k: 0,
        },
        // 4: intercept SYS_socket; allow all other syscalls cleanly
        SockFilter {
            code: BPF_JMP_JEQ_K,
            jt: 0,
            jf: 4,
            k: libc::SYS_socket as u32,
        },
        // 5: load socket(domain, ...) first arg (low 32 bits on little-endian at offset 16)
        SockFilter {
            code: BPF_LD_W_ABS,
            jt: 0,
            jf: 0,
            k: 16,
        },
        // 6: deny AF_INET
        SockFilter {
            code: BPF_JMP_JEQ_K,
            jt: 1,
            jf: 0,
            k: libc::AF_INET as u32,
        },
        // 7: deny AF_INET6; otherwise allow (e.g. AF_UNIX)
        SockFilter {
            code: BPF_JMP_JEQ_K,
            jt: 0,
            jf: 1,
            k: libc::AF_INET6 as u32,
        },
        // 8: return EPERM
        SockFilter {
            code: BPF_RET_K,
            jt: 0,
            jf: 0,
            k: SECCOMP_RET_ERRNO | ((libc::EPERM as u32) & 0xFFFF),
        },
        // 9: allow
        SockFilter {
            code: BPF_RET_K,
            jt: 0,
            jf: 0,
            k: SECCOMP_RET_ALLOW,
        },
    ];

    let prog = SockFprog {
        len: filter.len() as u16,
        filter: filter.as_ptr(),
    };
    // SAFETY: `prog` points to the stack-pinned 10-instruction classic BPF filter for this call.
    let seccomp_rc = unsafe {
        libc::prctl(
            PR_SET_SECCOMP,
            SECCOMP_MODE_FILTER,
            &prog as *const SockFprog as libc::c_ulong,
            0 as libc::c_ulong,
            0 as libc::c_ulong,
        )
    };
    (true, seccomp_rc == 0)
}

/// Apply OS-level child process hardening inside `translator __worker` (never in the parent GUI/CLI).
/// - On Unix: sets `RLIMIT_CORE = 0` so sensitive source/translation text never dumps to core files.
/// - On Linux x86_64/aarch64 for offline backends (`fake*`, `llama-cli:*`): enables `PR_SET_NO_NEW_PRIVS`
///   and a classic `seccomp-bpf` filter denying `socket(AF_INET|AF_INET6, ...)` with `EPERM`.
pub fn apply_worker_process_hardening(backend_spec: &str) -> WorkerHardeningStatus {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut status = WorkerHardeningStatus::default();

    #[cfg(unix)]
    {
        let zero = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `zero` is a valid stack `libc::rlimit` struct disabling core dumps in this child process.
        status.core_dumps_disabled = unsafe { libc::setrlimit(libc::RLIMIT_CORE, &zero) } == 0;
    }

    #[cfg(all(
        target_os = "linux",
        target_endian = "little",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    if is_offline_worker_backend(backend_spec) {
        status.linux_landlock_fs_confined = install_linux_landlock_fs_sandbox(backend_spec);
        let (no_new_privs, seccomp_ok) = install_linux_seccomp_net_deny();
        status.linux_no_new_privs = no_new_privs;
        status.linux_seccomp_net_denied = seccomp_ok;
    }

    let _ = backend_spec;
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_backend_classification_preserves_loopback_http_workers() {
        assert!(is_offline_worker_backend("fake"));
        assert!(is_offline_worker_backend("fake:expand"));
        assert!(is_offline_worker_backend("llama-cli:/models/qwen.gguf"));

        assert!(!is_offline_worker_backend("ollama:qwen2.5:14b"));
        assert!(!is_offline_worker_backend("ollama-cli:qwen2.5"));
        assert!(!is_offline_worker_backend("llama-server:8080"));
        assert!(!is_offline_worker_backend(
            "llama-server-gguf:/models/m.gguf"
        ));
        assert!(!is_offline_worker_backend("index:q4"));
        assert!(!is_offline_worker_backend("hy-mt3:7b"));
    }

    #[test]
    fn sandbox_audit_matches_platform_capabilities() {
        let audit = worker_sandbox_audit();
        assert!(audit.out_of_process);
        assert_eq!(audit.proxy_env_stripped.len(), 8);
        assert!(audit.proxy_env_stripped.iter().any(|k| k == "HTTPS_PROXY"));
        assert!(!audit.kernel_network_sandbox.is_empty());
        assert!(!audit.kernel_filesystem_sandbox.is_empty());
        assert_eq!(audit.windows_job_ui_restrictions, cfg!(windows));
        assert_eq!(
            audit.windows_job_active_process_limit,
            cfg!(windows).then_some(4)
        );
        assert_eq!(audit.core_dumps_disabled_on_worker, cfg!(unix));
    }
}
