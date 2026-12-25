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
    #[serde(default)]
    pub windows_appcontainer_supported: bool,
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
    #[serde(default)]
    pub windows_appcontainer_active: bool,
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
    let windows_appcontainer_supported = {
        #[cfg(windows)]
        {
            probe_windows_appcontainer_support()
        }
        #[cfg(not(windows))]
        {
            false
        }
    };
    let kernel_network_sandbox = if linux_seccomp_offline_net_deny {
        "linux_seccomp_bpf_offline_af_inet_deny"
    } else if cfg!(target_os = "windows") {
        if windows_appcontainer_supported {
            "windows_appcontainer_zero_cap_with_job_fallback"
        } else {
            "windows_job_ui_limits_fallback"
        }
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
        if windows_appcontainer_supported {
            "windows_appcontainer_profile_with_job_ui_fallback"
        } else {
            "windows_job_process_ui_limits_fallback"
        }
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
        windows_appcontainer_supported,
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
    #[cfg_attr(not(any(unix, windows)), allow(unused_mut))]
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

    #[cfg(windows)]
    {
        status.windows_appcontainer_active = is_current_process_appcontainer();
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

#[cfg(windows)]
pub(crate) struct AppContainerSpawn {
    pub(crate) process: std::os::windows::io::OwnedHandle,
    pub(crate) pid: u32,
    pub(crate) stdin: std::fs::File,
    pub(crate) stdout: std::fs::File,
}

#[cfg(windows)]
mod win_appcontainer {
    use super::AppContainerSpawn;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::{
        CloseHandle, GENERIC_WRITE, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
        SetHandleInformation,
    };
    use windows_sys::Win32::Security::{
        FreeSid, GetTokenInformation, PSID, SECURITY_ATTRIBUTES, SECURITY_CAPABILITIES,
        TOKEN_QUERY, TokenIsAppContainer,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Threading::{
        CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
        EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, InitializeProcThreadAttributeList,
        LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcessToken, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
        PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, PROCESS_INFORMATION, STARTF_USESTDHANDLES,
        STARTUPINFOEXW, UpdateProcThreadAttribute,
    };

    const PROFILE_NAME: &str = "PueoLabs.UniversalTranslator.OfflineWorker";
    const HRESULT_ALREADY_EXISTS: i32 = 0x8007_00B7u32 as i32;

    #[link(name = "userenv")]
    unsafe extern "system" {
        fn CreateAppContainerProfile(
            psz_app_container_name: *const u16,
            psz_display_name: *const u16,
            psz_description: *const u16,
            p_capabilities: *const std::ffi::c_void,
            dw_capability_count: u32,
            pp_sid_app_container_sid: *mut PSID,
        ) -> i32;
        fn DeriveAppContainerSidFromAppContainerName(
            psz_app_container_name: *const u16,
            ppsid_app_container_sid: *mut PSID,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreatePipe(
            h_read_pipe: *mut HANDLE,
            h_write_pipe: *mut HANDLE,
            lp_pipe_attributes: *const SECURITY_ATTRIBUTES,
            n_size: u32,
        ) -> i32;
    }

    fn to_wide_z(s: &OsStr) -> Option<Vec<u16>> {
        let mut out: Vec<u16> = s.encode_wide().collect();
        if out.contains(&0) {
            return None;
        }
        out.push(0);
        Some(out)
    }

    struct AppContainerSidGuard(PSID);
    impl Drop for AppContainerSidGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was allocated by `CreateAppContainerProfile` or `DeriveAppContainerSidFromAppContainerName`.
                unsafe {
                    FreeSid(self.0);
                }
            }
        }
    }

    struct ProcAttrListGuard {
        buf: Vec<u8>,
        initialized: bool,
    }
    impl ProcAttrListGuard {
        fn as_mut_ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
            self.buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST
        }
    }
    impl Drop for ProcAttrListGuard {
        fn drop(&mut self) {
            if self.initialized {
                // SAFETY: `buf` holds an initialized Win32 proc-thread attribute list.
                unsafe {
                    DeleteProcThreadAttributeList(self.as_mut_ptr());
                }
            }
        }
    }

    fn acquire_profile_sid() -> Option<AppContainerSidGuard> {
        let name = to_wide_z(OsStr::new(PROFILE_NAME))?;
        let display = to_wide_z(OsStr::new("Universal Translator Offline Worker"))?;
        let desc = to_wide_z(OsStr::new("Zero-capability network-denied worker sandbox"))?;
        let mut sid: PSID = std::ptr::null_mut();
        // SAFETY: NUL-terminated UTF-16 strings; null/zero capabilities for offline isolation.
        let hr = unsafe {
            CreateAppContainerProfile(
                name.as_ptr(),
                display.as_ptr(),
                desc.as_ptr(),
                std::ptr::null(),
                0,
                &mut sid,
            )
        };
        if hr == 0 && !sid.is_null() {
            return Some(AppContainerSidGuard(sid));
        }
        if hr == HRESULT_ALREADY_EXISTS {
            let mut derived: PSID = std::ptr::null_mut();
            // SAFETY: NUL-terminated profile name for deriving deterministic AppContainer SID.
            let hr_derive =
                unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut derived) };
            if hr_derive == 0 && !derived.is_null() {
                return Some(AppContainerSidGuard(derived));
            }
        }
        None
    }

    pub(super) fn probe_support() -> bool {
        let Some(name) = to_wide_z(OsStr::new(PROFILE_NAME)) else {
            return false;
        };
        let mut sid: PSID = std::ptr::null_mut();
        // SAFETY: valid NUL-terminated profile string; SID released via `AppContainerSidGuard`.
        let hr = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid) };
        if hr == 0 && !sid.is_null() {
            let _guard = AppContainerSidGuard(sid);
            true
        } else {
            false
        }
    }

    pub(super) fn is_current_process_appcontainer() -> bool {
        let mut raw_token: HANDLE = std::ptr::null_mut();
        // SAFETY: querying current process token with read-only `TOKEN_QUERY`.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw_token) } == 0
            || raw_token.is_null()
        {
            return false;
        }
        // SAFETY: `raw_token` is an owned Win32 token handle from `OpenProcessToken`.
        let token = unsafe { OwnedHandle::from_raw_handle(raw_token as _) };
        let mut is_ac: u32 = 0;
        let mut returned: u32 = 0;
        // SAFETY: valid token handle and stack `u32` buffer matching `TokenIsAppContainer`.
        let ok = unsafe {
            GetTokenInformation(
                token.as_raw_handle() as HANDLE,
                TokenIsAppContainer,
                &mut is_ac as *mut u32 as *mut _,
                std::mem::size_of::<u32>() as u32,
                &mut returned,
            )
        };
        ok != 0 && is_ac != 0
    }

    pub(super) fn quote_windows_arg(arg: &OsStr) -> Option<String> {
        let s = arg.to_str()?;
        if !s.is_empty() && !s.bytes().any(|b| matches!(b, b' ' | b'\t' | b'"')) {
            return Some(s.to_string());
        }
        let mut out = String::with_capacity(s.len() + 2);
        out.push('"');
        let mut backslashes = 0usize;
        for ch in s.chars() {
            match ch {
                '\\' => backslashes += 1,
                '"' => {
                    for _ in 0..backslashes * 2 + 1 {
                        out.push('\\');
                    }
                    backslashes = 0;
                    out.push('"');
                }
                _ => {
                    for _ in 0..backslashes {
                        out.push('\\');
                    }
                    backslashes = 0;
                    out.push(ch);
                }
            }
        }
        for _ in 0..backslashes * 2 {
            out.push('\\');
        }
        out.push('"');
        Some(out)
    }

    fn build_unicode_env(stripped_keys: &[&str], overrides: &[(&str, &str)]) -> Option<Vec<u16>> {
        let mut pairs: std::collections::BTreeMap<String, String> = std::env::vars()
            .filter(|(k, _)| {
                !k.contains('\0')
                    && !k.is_empty()
                    && !stripped_keys.iter().any(|s| k.eq_ignore_ascii_case(s))
            })
            .collect();
        for (k, v) in overrides {
            // Remove case-insensitive existing keys first so overrides replace cleanly.
            let existing: Vec<String> = pairs
                .keys()
                .filter(|ek| ek.eq_ignore_ascii_case(k))
                .cloned()
                .collect();
            for ek in existing {
                pairs.remove(&ek);
            }
            pairs.insert((*k).to_string(), (*v).to_string());
        }
        let mut block = Vec::new();
        for (k, v) in pairs {
            if v.contains('\0') {
                return None;
            }
            block.extend(k.encode_utf16());
            block.push(b'=' as u16);
            block.extend(v.encode_utf16());
            block.push(0);
        }
        block.push(0);
        Some(block)
    }

    pub(super) fn spawn_worker(
        exe: &std::path::Path,
        args: &[&OsStr],
        stripped_env: &[&str],
        env_overrides: &[(&str, &str)],
    ) -> Option<AppContainerSpawn> {
        let sid_guard = acquire_profile_sid()?;
        let exe_w = to_wide_z(exe.as_os_str())?;

        let mut cmd_str = quote_windows_arg(exe.as_os_str())?;
        for arg in args {
            cmd_str.push(' ');
            cmd_str.push_str(&quote_windows_arg(arg)?);
        }
        let mut cmd_w = to_wide_z(OsStr::new(&cmd_str))?;
        let mut env_w = build_unicode_env(stripped_env, env_overrides)?;

        let sa_no_inherit = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: 0,
        };
        let (mut in_r, mut in_w): (HANDLE, HANDLE) = (std::ptr::null_mut(), std::ptr::null_mut());
        // SAFETY: valid stack `HANDLE` outputs and `SECURITY_ATTRIBUTES`.
        if unsafe { CreatePipe(&mut in_r, &mut in_w, &sa_no_inherit, 0) } == 0 {
            return None;
        }
        // SAFETY: newly created pipe handles from `CreatePipe`.
        let (stdin_read, stdin_write) = unsafe {
            (
                OwnedHandle::from_raw_handle(in_r as _),
                OwnedHandle::from_raw_handle(in_w as _),
            )
        };

        let (mut out_r, mut out_w): (HANDLE, HANDLE) = (std::ptr::null_mut(), std::ptr::null_mut());
        // SAFETY: valid stack `HANDLE` outputs and `SECURITY_ATTRIBUTES`.
        if unsafe { CreatePipe(&mut out_r, &mut out_w, &sa_no_inherit, 0) } == 0 {
            return None;
        }
        // SAFETY: newly created pipe handles from `CreatePipe`.
        let (stdout_read, stdout_write) = unsafe {
            (
                OwnedHandle::from_raw_handle(out_r as _),
                OwnedHandle::from_raw_handle(out_w as _),
            )
        };

        // Mark only child pipe ends inheritable.
        // SAFETY: valid handles owned in this function.
        if unsafe {
            SetHandleInformation(
                stdin_read.as_raw_handle() as HANDLE,
                HANDLE_FLAG_INHERIT,
                HANDLE_FLAG_INHERIT,
            )
        } == 0
            || unsafe {
                SetHandleInformation(
                    stdout_write.as_raw_handle() as HANDLE,
                    HANDLE_FLAG_INHERIT,
                    HANDLE_FLAG_INHERIT,
                )
            } == 0
        {
            return None;
        }

        let sa_inherit = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: 1,
        };
        let nul_w = to_wide_z(OsStr::new("NUL"))?;
        // SAFETY: opening Win32 NUL device write-only for isolated child stderr.
        let raw_nul = unsafe {
            CreateFileW(
                nul_w.as_ptr(),
                GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                &sa_inherit,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if raw_nul == INVALID_HANDLE_VALUE || raw_nul.is_null() {
            return None;
        }
        // SAFETY: `raw_nul` is a valid non-null handle returned by `CreateFileW`.
        let stderr_nul = unsafe { OwnedHandle::from_raw_handle(raw_nul as _) };

        let mut attr_size: usize = 0;
        // SAFETY: query size for 2 proc-thread attributes (`SECURITY_CAPABILITIES` + `HANDLE_LIST`).
        unsafe {
            InitializeProcThreadAttributeList(std::ptr::null_mut(), 2, 0, &mut attr_size);
        }
        if attr_size == 0 {
            return None;
        }
        let mut attr_list = ProcAttrListGuard {
            buf: vec![0u8; attr_size],
            initialized: false,
        };
        // SAFETY: `attr_list.buf` is sized from the first `InitializeProcThreadAttributeList` query.
        if unsafe {
            InitializeProcThreadAttributeList(attr_list.as_mut_ptr(), 2, 0, &mut attr_size)
        } == 0
        {
            return None;
        }
        attr_list.initialized = true;

        let mut sec_caps = SECURITY_CAPABILITIES {
            AppContainerSid: sid_guard.0,
            Capabilities: std::ptr::null_mut(),
            CapabilityCount: 0,
            Reserved: 0,
        };
        // SAFETY: `sec_caps` stays pinned on stack until `CreateProcessW` returns.
        if unsafe {
            UpdateProcThreadAttribute(
                attr_list.as_mut_ptr(),
                0,
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
                &mut sec_caps as *mut _ as *const _,
                std::mem::size_of::<SECURITY_CAPABILITIES>(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } == 0
        {
            return None;
        }

        let mut inherit_handles: [HANDLE; 3] = [
            stdin_read.as_raw_handle() as HANDLE,
            stdout_write.as_raw_handle() as HANDLE,
            stderr_nul.as_raw_handle() as HANDLE,
        ];
        // SAFETY: `inherit_handles` contains valid inheritable kernel handles kept alive through `CreateProcessW`.
        if unsafe {
            UpdateProcThreadAttribute(
                attr_list.as_mut_ptr(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                inherit_handles.as_mut_ptr() as *const _,
                std::mem::size_of::<[HANDLE; 3]>(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } == 0
        {
            return None;
        }

        // SAFETY: zero-initialized Win32 `STARTUPINFOEXW` and `PROCESS_INFORMATION`.
        let mut si: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
        si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdInput = inherit_handles[0];
        si.StartupInfo.hStdOutput = inherit_handles[1];
        si.StartupInfo.hStdError = inherit_handles[2];
        si.lpAttributeList = attr_list.as_mut_ptr();

        // SAFETY: zeroed out-parameter filled by `CreateProcessW`.
        let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: valid UTF-16 exe/cmdline/env buffers and `STARTUPINFOEXW` with AppContainer security caps.
        let ok = unsafe {
            CreateProcessW(
                exe_w.as_ptr(),
                cmd_w.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                env_w.as_mut_ptr() as *const _,
                std::ptr::null(),
                &si.StartupInfo,
                &mut pi,
            )
        };
        if ok == 0 || pi.hProcess.is_null() {
            return None;
        }
        if !pi.hThread.is_null() {
            // SAFETY: closing unused primary thread handle returned by `CreateProcessW`.
            unsafe {
                CloseHandle(pi.hThread);
            }
        }
        // SAFETY: `pi.hProcess` is a live owned process handle returned by `CreateProcessW`.
        let process = unsafe { OwnedHandle::from_raw_handle(pi.hProcess as _) };
        drop(stdin_read);
        drop(stdout_write);
        drop(stderr_nul);
        Some(AppContainerSpawn {
            process,
            pid: pi.dwProcessId,
            stdin: std::fs::File::from(stdin_write),
            stdout: std::fs::File::from(stdout_read),
        })
    }
}

#[cfg(windows)]
fn probe_windows_appcontainer_support() -> bool {
    win_appcontainer::probe_support()
}

#[cfg(windows)]
fn is_current_process_appcontainer() -> bool {
    win_appcontainer::is_current_process_appcontainer()
}

#[cfg(windows)]
pub(crate) fn spawn_windows_appcontainer_worker(
    exe: &std::path::Path,
    args: &[&std::ffi::OsStr],
    stripped_env: &[&str],
    env_overrides: &[(&str, &str)],
) -> Option<AppContainerSpawn> {
    win_appcontainer::spawn_worker(exe, args, stripped_env, env_overrides)
}

/// Spawn a short-lived Windows AppContainer probe process (`CapabilityCount = 0`) and return its
/// bounded UTF-8 stdout when the executable is readable by `ALL APPLICATION PACKAGES` and exits 0.
#[cfg(windows)]
pub fn run_windows_appcontainer_probe(exe: &std::path::Path, args: &[&str]) -> Option<String> {
    use std::io::Read;
    use std::os::windows::io::AsRawHandle;

    let os_args: Vec<&std::ffi::OsStr> = args.iter().map(std::ffi::OsStr::new).collect();
    let stripped = [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "no_proxy",
    ];
    let mut spawn = win_appcontainer::spawn_worker(
        exe,
        &os_args,
        &stripped,
        &[("UT_NETWORK_EGRESS", "denied")],
    )?;
    drop(spawn.stdin);
    let mut buf = Vec::new();
    let _ = spawn.stdout.by_ref().take(65_536).read_to_end(&mut buf);
    let handle = spawn.process.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE;
    // SAFETY: waiting on owned child process handle returned by `spawn_worker`.
    let wait =
        unsafe { windows_sys::Win32::System::Threading::WaitForSingleObject(handle, 10_000) };
    let mut code: u32 = 1;
    // SAFETY: querying exit status of waited child process handle.
    let ok_code =
        unsafe { windows_sys::Win32::System::Threading::GetExitCodeProcess(handle, &mut code) };
    if wait != windows_sys::Win32::Foundation::WAIT_OBJECT_0 || ok_code == 0 || code != 0 {
        // SAFETY: terminating timed-out probe child if wait expired.
        unsafe {
            windows_sys::Win32::System::Threading::TerminateProcess(handle, 1);
        }
        return None;
    }
    String::from_utf8(buf).ok()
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
        assert_eq!(audit.windows_appcontainer_supported, cfg!(windows));
        assert_eq!(audit.core_dumps_disabled_on_worker, cfg!(unix));
    }

    #[cfg(windows)]
    #[test]
    fn windows_cmdline_quoting_and_host_token_probe_are_sound() {
        assert_eq!(
            win_appcontainer::quote_windows_arg(std::ffi::OsStr::new("plain")).as_deref(),
            Some("plain")
        );
        assert_eq!(
            win_appcontainer::quote_windows_arg(std::ffi::OsStr::new("")).as_deref(),
            Some("\"\"")
        );
        assert_eq!(
            win_appcontainer::quote_windows_arg(std::ffi::OsStr::new("a \"quoted\" path\\"))
                .as_deref(),
            Some("\"a \\\"quoted\\\" path\\\\\"")
        );
        // Unit test host runs outside AppContainer; canary inside AppContainer tests the `true` case.
        assert!(!is_current_process_appcontainer());
    }
}
