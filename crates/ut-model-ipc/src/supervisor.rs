use std::io::{BufRead, BufReader, Read, Write};
#[cfg(windows)]
use std::os::windows::io::AsRawHandle;
#[cfg(windows)]
use std::os::windows::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use ut_core::{
    CancelToken, ModelExecutionInfo, PromptConfig, TranslationRequest, UtError, UtResult,
};

use crate::protocol::{WorkerRequest, WorkerResponse};

const STRIPPED_PROXY_ENVS: &[&str] = &[
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
];

const MAX_IPC_LINE_BYTES: usize = 16 * 1024 * 1024;

fn read_bounded_line(reader: &mut impl BufRead, max_bytes: usize) -> UtResult<Option<String>> {
    let mut buf = Vec::new();
    let mut limited = reader.take((max_bytes + 1) as u64);
    let n = limited
        .read_until(b'\n', &mut buf)
        .map_err(|e| UtError::Worker(format!("worker pipe read failed: {e}")))?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > max_bytes {
        return Err(UtError::SecurityRefusal {
            code: "IPC_LINE_TOO_LARGE".into(),
            message: format!("Worker IPC response exceeded {max_bytes} byte limit"),
        });
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|e| UtError::Worker(format!("non-UTF-8 worker IPC response: {e}")))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerConfig {
    pub worker_exe: PathBuf,
    pub backend_spec: String,
    pub extra_args: Vec<String>,
    pub expected_model_sha256: Option<String>,
}

// PR_SET_PDEATHSIG follows the particular thread that forked the child.
// A warm worker crosses GUI callbacks and can outlive any requesting thread.
// Give it a dedicated spawning thread that exits when its supervisor drops.
// The process group, cancellation and crash guard all stay in force.
#[cfg(target_os = "linux")]
fn spawn_owned(mut cmd: Command) -> UtResult<(Child, std::sync::mpsc::Sender<()>)> {
    let (ready, child) = std::sync::mpsc::sync_channel(0);
    let (owner, dropped) = std::sync::mpsc::channel();
    thread::Builder::new()
        .name("ut-worker-parent".into())
        .spawn(move || match ready.send(cmd.spawn()) {
            Ok(()) => {
                let _ = dropped.recv();
            }
            Err(std::sync::mpsc::SendError(Ok(mut child))) => {
                let _ = child.kill();
                let _ = child.wait();
            }
            Err(_) => {}
        })?;
    let child = child
        .recv()
        .map_err(|_| UtError::Worker("Worker parent stopped during startup.".into()))?
        .map_err(|e| UtError::Worker(format!("failed to spawn isolated worker: {e}")))?;
    Ok((child, owner))
}

enum WorkerChild {
    Std(Child),
    #[cfg(windows)]
    AppContainer {
        process: Arc<std::os::windows::io::OwnedHandle>,
        pid: u32,
    },
}

impl WorkerChild {
    #[cfg(windows)]
    fn windows_process_handle(&self) -> Option<Arc<std::os::windows::io::OwnedHandle>> {
        match self {
            Self::Std(_) => None,
            Self::AppContainer { process, .. } => Some(Arc::clone(process)),
        }
    }

    fn kill_and_wait(&mut self) {
        match self {
            Self::Std(child) => {
                let _ = child.kill();
                let _ = child.wait();
            }
            #[cfg(windows)]
            Self::AppContainer { process, pid } => {
                let handle = process.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE;
                // SAFETY: valid owned Win32 process handle (`PROCESS_ALL_ACCESS`) from `CreateProcessW`.
                unsafe {
                    windows_sys::Win32::System::Threading::TerminateProcess(handle, 130);
                }
                terminate_windows_pid(*pid);
                // SAFETY: valid owned Win32 process handle waiting briefly for exit cleanup.
                unsafe {
                    windows_sys::Win32::System::Threading::WaitForSingleObject(handle, 5000);
                }
            }
        }
    }

    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        match self {
            Self::Std(child) => child.try_wait(),
            #[cfg(windows)]
            Self::AppContainer { process, .. } => {
                let handle = process.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE;
                // SAFETY: polling owned Win32 process handle with timeout `0`.
                let wait = unsafe {
                    windows_sys::Win32::System::Threading::WaitForSingleObject(handle, 0)
                };
                if wait != windows_sys::Win32::Foundation::WAIT_OBJECT_0 {
                    return Ok(None);
                }
                let mut code: u32 = 1;
                // SAFETY: `handle` is an owned signaled Win32 process handle.
                if unsafe {
                    windows_sys::Win32::System::Threading::GetExitCodeProcess(handle, &mut code)
                } == 0
                {
                    code = 1;
                }
                Ok(Some(ExitStatus::from_raw(code)))
            }
        }
    }
}

enum WorkerStdin {
    Std(ChildStdin),
    #[cfg(windows)]
    Pipe(std::fs::File),
}

impl Write for WorkerStdin {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Std(s) => s.write(buf),
            #[cfg(windows)]
            Self::Pipe(f) => f.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::Std(s) => s.flush(),
            #[cfg(windows)]
            Self::Pipe(f) => f.flush(),
        }
    }
}

enum WorkerStdout {
    Std(ChildStdout),
    #[cfg(windows)]
    Pipe(std::fs::File),
}

impl Read for WorkerStdout {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Std(s) => s.read(buf),
            #[cfg(windows)]
            Self::Pipe(f) => f.read(buf),
        }
    }
}

/// Manages an out-of-process, crash-isolated inference worker over anonymous stdin/stdout pipes.
/// Uses a Windows AppContainer (offline backends) + Job Object (`KILL_ON_JOB_CLOSE`) on Windows
/// and `PR_SET_PDEATHSIG` on Linux so parent crashes or mid-generation cancels terminate the
/// entire worker tree immediately.
pub struct WorkerSupervisor {
    #[cfg(target_os = "linux")]
    _parent: std::sync::mpsc::Sender<()>,
    child: WorkerChild,
    child_pid: u32,
    stdin: WorkerStdin,
    stdout: Option<BufReader<WorkerStdout>>,
    pub model_info: ModelExecutionInfo,
    #[cfg(windows)]
    job_guard: Option<Arc<WinJobGuard>>,
}

impl WorkerSupervisor {
    pub fn spawn(cfg: &WorkerConfig) -> UtResult<Self> {
        Self::spawn_cancellable(cfg, &CancelToken::new())
    }

    pub fn spawn_cancellable(cfg: &WorkerConfig, cancel: &CancelToken) -> UtResult<Self> {
        if cancel.is_cancelled() {
            return Err(UtError::Cancelled);
        }

        let parallel_env = cfg
            .extra_args
            .iter()
            .position(|a| a == "--parallel")
            .and_then(|pos| cfg.extra_args.get(pos + 1))
            .map(String::as_str);

        #[cfg(windows)]
        if crate::sandbox::is_offline_worker_backend(&cfg.backend_spec)
            && let Some(res) = Self::try_spawn_windows_appcontainer(cfg, parallel_env, cancel)
        {
            return res;
        }

        let mut cmd = Command::new(&cfg.worker_exe);
        cmd.arg("__worker")
            .arg("--backend")
            .arg(&cfg.backend_spec)
            .args(&cfg.extra_args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());

        if let Some(sha) = &cfg.expected_model_sha256 {
            cmd.arg("--expected-sha256").arg(sha);
        }
        if let Some(slots) = parallel_env {
            cmd.env("UT_LLAMA_PARALLEL", slots);
        }

        for key in STRIPPED_PROXY_ENVS {
            cmd.env_remove(key);
        }
        cmd.env("UT_NETWORK_EGRESS", "denied");

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            #[cfg(target_os = "linux")]
            // SAFETY: `getpid` is always safe to call on Linux.
            let parent_pid = unsafe { libc::getpid() };
            // SAFETY: async-signal-safe `setpgid` (and `prctl`/`getppid`/`_exit` on Linux) before exec.
            unsafe {
                cmd.pre_exec(move || {
                    // Place worker in its own process group so cancel/drop reaps grandchild sidecars too!
                    libc::setpgid(0, 0);
                    #[cfg(target_os = "linux")]
                    {
                        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                        if libc::getppid() != parent_pid {
                            libc::_exit(1);
                        }
                    }
                    Ok(())
                });
            }
        }

        #[cfg(target_os = "linux")]
        let (mut child, parent) = spawn_owned(cmd)?;
        #[cfg(not(target_os = "linux"))]
        let mut child = cmd
            .spawn()
            .map_err(|e| UtError::Worker(format!("failed to spawn isolated worker: {e}")))?;
        let child_pid = child.id();

        #[cfg(windows)]
        let job_guard = attach_windows_kill_on_close_job(
            child.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE
        )
        .map(Arc::new);

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| UtError::Worker("worker stdin pipe missing".into()))?;
        let stdout = BufReader::new(WorkerStdout::Std(
            child
                .stdout
                .take()
                .ok_or_else(|| UtError::Worker("worker stdout pipe missing".into()))?,
        ));

        let mut sup = Self {
            #[cfg(target_os = "linux")]
            _parent: parent,
            child: WorkerChild::Std(child),
            child_pid,
            stdin: WorkerStdin::Std(stdin),
            stdout: Some(stdout),
            model_info: ModelExecutionInfo {
                backend_id: cfg.backend_spec.clone(),
                model_id: cfg.backend_spec.clone(),
                model_sha256: cfg.expected_model_sha256.clone().map(ut_core::ContentHash),
                execution_mode: "local_isolated_worker".into(),
                network_egress: "denied".into(),
            },
            #[cfg(windows)]
            job_guard,
        };

        sup.finish_handshake(cancel)?;
        Ok(sup)
    }

    #[cfg(windows)]
    fn try_spawn_windows_appcontainer(
        cfg: &WorkerConfig,
        parallel_env: Option<&str>,
        cancel: &CancelToken,
    ) -> Option<UtResult<Self>> {
        let mut args: Vec<&std::ffi::OsStr> = Vec::with_capacity(4 + cfg.extra_args.len() + 2);
        args.push(std::ffi::OsStr::new("__worker"));
        args.push(std::ffi::OsStr::new("--backend"));
        args.push(std::ffi::OsStr::new(&cfg.backend_spec));
        for a in &cfg.extra_args {
            args.push(std::ffi::OsStr::new(a));
        }
        if let Some(sha) = &cfg.expected_model_sha256 {
            args.push(std::ffi::OsStr::new("--expected-sha256"));
            args.push(std::ffi::OsStr::new(sha));
        }

        let mut env_overrides = vec![("UT_NETWORK_EGRESS", "denied")];
        if let Some(slots) = parallel_env {
            env_overrides.push(("UT_LLAMA_PARALLEL", slots));
        }

        let spawn = crate::sandbox::spawn_windows_appcontainer_worker(
            &cfg.worker_exe,
            &args,
            STRIPPED_PROXY_ENVS,
            &env_overrides,
        )?;
        let job_guard = attach_windows_kill_on_close_job(
            spawn.process.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE
        )
        .map(Arc::new);

        let mut sup = Self {
            child: WorkerChild::AppContainer {
                process: Arc::new(spawn.process),
                pid: spawn.pid,
            },
            child_pid: spawn.pid,
            stdin: WorkerStdin::Pipe(spawn.stdin),
            stdout: Some(BufReader::new(WorkerStdout::Pipe(spawn.stdout))),
            model_info: ModelExecutionInfo {
                backend_id: cfg.backend_spec.clone(),
                model_id: cfg.backend_spec.clone(),
                model_sha256: cfg.expected_model_sha256.clone().map(ut_core::ContentHash),
                execution_mode: "local_isolated_worker".into(),
                network_egress: "denied".into(),
            },
            job_guard,
        };

        match sup.finish_handshake(cancel) {
            Ok(()) => Some(Ok(sup)),
            Err(UtError::Cancelled) => {
                sup.kill_now();
                Some(Err(UtError::Cancelled))
            }
            // Pre-handshake worker crash in AppContainer (e.g. directory missing
            // `ALL APPLICATION PACKAGES` execute ACL): terminate and fall back cleanly.
            Err(UtError::Worker(_)) => {
                sup.kill_now();
                None
            }
            Err(other) => {
                sup.kill_now();
                Some(Err(other))
            }
        }
    }

    fn finish_handshake(&mut self, cancel: &CancelToken) -> UtResult<()> {
        match self.roundtrip_cancellable(&WorkerRequest::Ping, cancel)? {
            WorkerResponse::Pong {
                backend_id,
                model_id,
                execution_mode,
            } => {
                self.model_info.backend_id = backend_id;
                self.model_info.model_id = model_id;
                self.model_info.execution_mode = execution_mode;
                Ok(())
            }
            WorkerResponse::Error { code, message } => map_worker_error(code, message),
            other => Err(UtError::Worker(format!(
                "unexpected handshake response: {other:?}"
            ))),
        }
    }

    pub fn translate(
        &mut self,
        request: TranslationRequest,
        prompt_config: PromptConfig,
        cancel: &CancelToken,
    ) -> UtResult<(String, String, u64)> {
        if cancel.is_cancelled() {
            self.kill_now();
            return Err(UtError::Cancelled);
        }
        match self.roundtrip_cancellable(
            &WorkerRequest::Translate {
                request: Box::new(request),
                prompt_config,
            },
            cancel,
        )? {
            WorkerResponse::Translated {
                output_wire,
                prompt_hash,
                elapsed_ms,
            } => {
                if cancel.is_cancelled() {
                    self.kill_now();
                    return Err(UtError::Cancelled);
                }
                Ok((output_wire, prompt_hash, elapsed_ms))
            }
            WorkerResponse::Error { code, message } => map_worker_error(code, message),
            other => Err(UtError::Worker(format!(
                "unexpected translate response: {other:?}"
            ))),
        }
    }

    pub fn translate_many(
        &mut self,
        items: Vec<(TranslationRequest, PromptConfig)>,
        max_concurrency: usize,
        cancel: &CancelToken,
    ) -> UtResult<Vec<(String, String, u64)>> {
        if cancel.is_cancelled() {
            self.kill_now();
            return Err(UtError::Cancelled);
        }
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let expected = items.len();
        let packed = items
            .into_iter()
            .map(
                |(request, prompt_config)| crate::protocol::TranslateManyItem {
                    request,
                    prompt_config,
                },
            )
            .collect();
        match self.roundtrip_cancellable(
            &WorkerRequest::TranslateMany {
                items: packed,
                max_concurrency: max_concurrency.clamp(1, 8),
            },
            cancel,
        )? {
            WorkerResponse::TranslatedMany { items } => {
                if cancel.is_cancelled() {
                    self.kill_now();
                    return Err(UtError::Cancelled);
                }
                if items.len() != expected {
                    return Err(UtError::Worker(format!(
                        "worker returned {} item(s) for {expected}-item batch",
                        items.len()
                    )));
                }
                Ok(items
                    .into_iter()
                    .map(|it| (it.output_wire, it.prompt_hash, it.elapsed_ms))
                    .collect())
            }
            WorkerResponse::Error { code, message } => map_worker_error(code, message),
            other => Err(UtError::Worker(format!(
                "unexpected translate_many response: {other:?}"
            ))),
        }
    }

    pub fn assist(
        &mut self,
        req: crate::AssistantRequest,
        cancel: &CancelToken,
    ) -> UtResult<crate::AssistantReply> {
        if cancel.is_cancelled() {
            return Err(UtError::Cancelled);
        }
        let request = WorkerRequest::Assist(Box::new(req));
        match self.roundtrip_cancellable(&request, cancel)? {
            WorkerResponse::Answer(reply) if !cancel.is_cancelled() => Ok(reply),
            WorkerResponse::Answer(_) => Err(UtError::Cancelled),
            WorkerResponse::Error { code, message } => map_worker_error(code, message),
            _ => Err(UtError::Worker("Expected an assistant response.".into())),
        }
    }

    pub fn translate_image(
        &mut self,
        png: String,
        from: &str,
        to: &str,
        cancel: &CancelToken,
    ) -> UtResult<String> {
        if cancel.is_cancelled() {
            return Err(UtError::Cancelled);
        }
        let request = WorkerRequest::Image {
            png,
            from: from.into(),
            to: to.into(),
        };
        match self.roundtrip_cancellable(&request, cancel)? {
            WorkerResponse::Translated { output_wire, .. } if !cancel.is_cancelled() => {
                Ok(output_wire)
            }
            WorkerResponse::Translated { .. } => Err(UtError::Cancelled),
            WorkerResponse::Error { code, message } => map_worker_error(code, message),
            _ => Err(UtError::Worker("Unexpected response to image.".into())),
        }
    }

    pub fn flush_state(&mut self) -> UtResult<()> {
        match self.roundtrip(&WorkerRequest::FlushState)? {
            WorkerResponse::Flushed => Ok(()),
            WorkerResponse::Error { code, message } => {
                Err(UtError::Worker(format!("flush failed ({code}): {message}")))
            }
            other => Err(UtError::Worker(format!(
                "unexpected flush response: {other:?}"
            ))),
        }
    }

    pub fn shutdown(self) {
        // Drop has a bounded wait before it terminates an unresponsive worker.
        drop(self);
    }

    pub fn kill_now(&mut self) {
        #[cfg(windows)]
        if let Some(job) = &self.job_guard {
            job.terminate_tree();
        }
        #[cfg(unix)]
        {
            // Kill the entire worker process group (-pid) to reap grandchild sidecars like llama-server!
            // SAFETY: terminating our own spawned worker process group.
            unsafe {
                libc::kill(-(self.child_pid as libc::pid_t), libc::SIGKILL);
            }
        }
        self.child.kill_and_wait();
    }

    fn send_raw(&mut self, req: &WorkerRequest) -> UtResult<()> {
        let mut line = serde_json::to_string(req)?;
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).map_err(|e| {
            UtError::Worker(format!("worker pipe write failed (worker crashed?): {e}"))
        })?;
        self.stdin
            .flush()
            .map_err(|e| UtError::Worker(format!("worker pipe flush failed: {e}")))?;
        Ok(())
    }

    fn roundtrip(&mut self, req: &WorkerRequest) -> UtResult<WorkerResponse> {
        let write_err = self.send_raw(req).err();
        let stdout = self
            .stdout
            .as_mut()
            .ok_or_else(|| UtError::Worker("worker stdout pipe already closed".into()))?;
        // Even if write_all hit BrokenPipe (e.g. fast worker init error), still read buffered Error JSON from stdout!
        match read_bounded_line(stdout, MAX_IPC_LINE_BYTES)? {
            Some(line) => serde_json::from_str(&line)
                .map_err(|e| UtError::Worker(format!("malformed worker response JSON: {e}"))),
            None => {
                if let Some(err) = write_err {
                    return Err(err);
                }
                let status = self.child.try_wait().ok().flatten();
                Err(UtError::Worker(format!(
                    "isolated worker exited unexpectedly (status: {status:?}) — completed segments remain safely persisted"
                )))
            }
        }
    }

    /// Blocking IPC round-trip armed with an immediate mid-generation cancellation watcher:
    /// if `cancel` fires while a model is decoding, the entire worker process tree is terminated
    /// within ~15 ms so stdout closes immediately and RAM/VRAM are freed at once.
    fn roundtrip_cancellable(
        &mut self,
        req: &WorkerRequest,
        cancel: &CancelToken,
    ) -> UtResult<WorkerResponse> {
        enum RoundtripOutcome {
            Read {
                stdout: BufReader<WorkerStdout>,
                res: UtResult<Option<String>>,
            },
            Cancelled,
        }

        if cancel.is_cancelled() {
            self.kill_now();
            return Err(UtError::Cancelled);
        }

        let write_err = self.send_raw(req).err();
        let mut stdout = self
            .stdout
            .take()
            .ok_or_else(|| UtError::Worker("worker stdout pipe already closed".into()))?;

        let (tx, rx) = std::sync::mpsc::channel::<RoundtripOutcome>();
        let tx_reader = tx.clone();
        let reader = thread::spawn(move || {
            let res = read_bounded_line(&mut stdout, MAX_IPC_LINE_BYTES);
            let _ = tx_reader.send(RoundtripOutcome::Read { stdout, res });
        });

        let done = Arc::new(AtomicBool::new(false));
        let done_watch = Arc::clone(&done);
        let cancel_watch = cancel.clone();
        let pid = self.child_pid;
        #[cfg(windows)]
        let job_watch = self.job_guard.clone();
        #[cfg(windows)]
        let proc_watch = self.child.windows_process_handle();

        let watcher = thread::spawn(move || {
            while !done_watch.load(Ordering::Acquire) {
                if cancel_watch.is_cancelled() {
                    #[cfg(windows)]
                    {
                        if let Some(job) = &job_watch {
                            job.terminate_tree();
                        }
                        if let Some(proc_handle) = &proc_watch {
                            let h = proc_handle.as_raw_handle()
                                as windows_sys::Win32::Foundation::HANDLE;
                            // SAFETY: valid owned Win32 process handle (`PROCESS_ALL_ACCESS`).
                            unsafe {
                                windows_sys::Win32::System::Threading::TerminateProcess(h, 130);
                                windows_sys::Win32::System::Threading::WaitForSingleObject(h, 500);
                            }
                        } else if job_watch.is_none() {
                            terminate_windows_pid(pid);
                        }
                    }
                    #[cfg(unix)]
                    {
                        // Kill entire process group (-pid) first, then direct pid fallback
                        // SAFETY: terminating our own spawned worker process group on explicit cancellation.
                        unsafe {
                            libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
                            libc::kill(pid as libc::pid_t, libc::SIGKILL);
                        }
                    }
                    let _ = tx.send(RoundtripOutcome::Cancelled);
                    break;
                }
                thread::park_timeout(Duration::from_millis(15));
            }
        });

        let outcome = rx
            .recv()
            .map_err(|_| UtError::Worker("worker IPC channel closed unexpectedly".into()))?;
        done.store(true, Ordering::Release);
        watcher.thread().unpark();
        let _ = watcher.join();

        match outcome {
            RoundtripOutcome::Cancelled => {
                // Do not block on `reader.join()`: on Windows, concurrent `Command::spawn` calls in
                // other test threads can inherit a write-end copy of the anonymous pipe and keep
                // `ReadFile` open briefly even after the worker process itself has exited.
                self.kill_now();
                Err(UtError::Cancelled)
            }
            RoundtripOutcome::Read { stdout, res } => {
                self.stdout = Some(stdout);
                let _ = reader.join();
                if cancel.is_cancelled() {
                    self.kill_now();
                    return Err(UtError::Cancelled);
                }
                match res? {
                    Some(line) => serde_json::from_str(&line).map_err(|e| {
                        UtError::Worker(format!("malformed worker response JSON: {e}"))
                    }),
                    None => {
                        if let Some(err) = write_err {
                            return Err(err);
                        }
                        let status = self.child.try_wait().ok().flatten();
                        Err(UtError::Worker(format!(
                            "isolated worker exited unexpectedly (status: {status:?}) — completed segments remain safely persisted"
                        )))
                    }
                }
            }
        }
    }
}

fn map_worker_error<T>(code: String, message: String) -> UtResult<T> {
    match code.as_str() {
        "MODEL_NOT_INSTALLED" => Err(UtError::ModelNotInstalled(message)),
        "MODEL_DIGEST_MISMATCH"
        | "INVALID_REGISTRY_IDENTIFIER"
        | "INVALID_BLOB_DIGEST"
        | "IPC_LINE_TOO_LARGE" => Err(UtError::SecurityRefusal { code, message }),
        _ => Err(UtError::Worker(format!("{code}: {message}"))),
    }
}

impl Drop for WorkerSupervisor {
    fn drop(&mut self) {
        let _ = self.send_raw(&WorkerRequest::Shutdown);
        // Give worker up to 250ms to run backend Drop cleanup (e.g. shutting down managed llama-server)
        let deadline = Instant::now() + Duration::from_millis(250);
        while Instant::now() < deadline {
            if self.child.try_wait().ok().flatten().is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(15));
        }
        self.kill_now();
    }
}

#[cfg(windows)]
struct WinJobGuard {
    handle: usize,
}

#[cfg(windows)]
impl WinJobGuard {
    fn terminate_tree(&self) {
        // SAFETY: valid Win32 Job Object handle owned by this supervisor.
        unsafe {
            windows_sys::Win32::System::JobObjects::TerminateJobObject(
                self.handle as windows_sys::Win32::Foundation::HANDLE,
                130,
            );
        }
    }
}

#[cfg(windows)]
impl Drop for WinJobGuard {
    fn drop(&mut self) {
        // SAFETY: valid Job Object handle owned solely by this guard.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(
                self.handle as windows_sys::Win32::Foundation::HANDLE,
            );
        }
    }
}

#[cfg(windows)]
fn terminate_windows_pid(pid: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
    // SAFETY: terminating our own spawned worker child PID if Job Object wasn't available.
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !h.is_null() {
            TerminateProcess(h, 130);
            CloseHandle(h);
        }
    }
}

#[cfg(windows)]
fn attach_windows_kill_on_close_job(
    proc_handle: windows_sys::Win32::Foundation::HANDLE,
) -> Option<WinJobGuard> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_UILIMIT_EXITWINDOWS,
        JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_READCLIPBOARD,
        JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS, JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
        JOBOBJECT_BASIC_UI_RESTRICTIONS, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectBasicUIRestrictions, JobObjectExtendedLimitInformation, SetInformationJobObject,
    };

    // SAFETY: standard Win32 Job Object creation & assignment on our spawned child process.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        info.BasicLimitInformation.ActiveProcessLimit = 4;
        let ok_set = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if ok_set == 0 {
            CloseHandle(job);
            return None;
        }
        let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
            UIRestrictionsClass: JOB_OBJECT_UILIMIT_READCLIPBOARD
                | JOB_OBJECT_UILIMIT_WRITECLIPBOARD
                | JOB_OBJECT_UILIMIT_EXITWINDOWS
                | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
                | JOB_OBJECT_UILIMIT_GLOBALATOMS,
        };
        let _ = SetInformationJobObject(
            job,
            JobObjectBasicUIRestrictions,
            &ui as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32,
        );
        if AssignProcessToJobObject(job, proc_handle) == 0 {
            CloseHandle(job);
            return None;
        }
        Some(WinJobGuard {
            handle: job as usize,
        })
    }
}
