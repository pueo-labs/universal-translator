//! One newline-framed RPC per local connection. Never falls back to TCP.
use super::*;

fn announce(transport: &str, endpoint: &str) -> io::Result<()> {
    writeln!(
        io::stdout().lock(),
        "{}",
        json!({
            "schema_version": ut_core::SCHEMA_VERSION,
            "status":"listening", "transport":transport, "addr":endpoint,
            "network_egress":"denied"
        })
    )
}

fn exchange(engine: &mut ServiceEngine, mut stream: impl Read + Write) -> io::Result<()> {
    let mut reader = io::BufReader::new(&mut stream);
    if let Some(response) = read_request(engine, &mut reader)? {
        writeln!(stream, "{response}")?;
        stream.flush()?;
    }
    Ok(())
}

#[cfg(unix)]
pub(super) fn serve(
    engine: &mut ServiceEngine,
    endpoint: &str,
    limit: Option<usize>,
) -> UtResult<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::os::unix::net::UnixListener;

    // Protect the interval between bind and chmod as well as the directory entry.
    let path = Path::new(endpoint);
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let dir = fs::symlink_metadata(parent)?;
    // SAFETY: geteuid takes no arguments and has no preconditions.
    if !dir.is_dir() || dir.uid() != unsafe { libc::geteuid() } || dir.mode() & 0o077 != 0 {
        return Err(UtError::Usage(
            "Use an owner-only socket directory (chmod 700)".into(),
        ));
    }
    struct SocketGuard<'a>(&'a Path, fs::Metadata);
    impl Drop for SocketGuard<'_> {
        fn drop(&mut self) {
            if let Ok(meta) = fs::symlink_metadata(self.0)
                && (meta.dev(), meta.ino()) == (self.1.dev(), self.1.ino())
            {
                let _ = fs::remove_file(self.0);
            }
        }
    }
    // Never unlink an existing path, even when it looks like a stale socket.
    let listener = UnixListener::bind(path)?;
    let _guard = SocketGuard(path, fs::symlink_metadata(path)?);
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    announce("unix", endpoint)?;
    for conn in listener.incoming().take(limit.unwrap_or(usize::MAX)) {
        let stream = conn?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        let _ = exchange(engine, stream);
    }
    Ok(())
}

#[cfg(windows)]
pub(super) fn serve(
    engine: &mut ServiceEngine,
    endpoint: &str,
    limit: Option<usize>,
) -> UtResult<()> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::ptr::{addr_of_mut, null_mut};
    use windows_sys::Win32::{
        Foundation::{ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE},
        Security::{
            ACL_REVISION, AddAccessAllowedAce, GetTokenInformation, InitializeAcl,
            InitializeSecurityDescriptor, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR,
            SetSecurityDescriptorDacl, TOKEN_QUERY, TOKEN_USER, TokenUser,
        },
        Storage::FileSystem::{
            FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, PIPE_ACCESS_DUPLEX,
        },
        System::{
            Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_REJECT_REMOTE_CLIENTS,
            },
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    };

    if endpoint.is_empty()
        || endpoint.len() > 128
        || !endpoint
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(UtError::Usage(
            "Provide a local pipe name (1-128 ASCII letters, digits, dots, '-' or '_')".into(),
        ));
    }
    let name = format!(r"\\.\pipe\{endpoint}");
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    // SAFETY: the owned token stays live while querying its SID. The aligned buffers
    // hold TOKEN_USER plus a maximum-sized SID and an ACL with one ACE respectively.
    // CreateNamedPipeW copies the descriptor before any of these locals are dropped.
    let mut pipe = unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let token = OwnedHandle::from_raw_handle(token);
        let mut user = [0u64; 32];
        let mut length = 0;
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            user.as_mut_ptr().cast(),
            size_of_val(&user) as u32,
            &mut length,
        ) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let sid = (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let mut storage = [0u64; 32];
        let acl = storage.as_mut_ptr().cast();
        let mut sd: SECURITY_DESCRIPTOR = std::mem::zeroed();
        let descriptor = addr_of_mut!(sd).cast();
        if InitializeAcl(acl, size_of_val(&storage) as u32, ACL_REVISION) == 0
            || AddAccessAllowedAce(acl, ACL_REVISION, GENERIC_READ | GENERIC_WRITE, sid) == 0
            || InitializeSecurityDescriptor(descriptor, 1) == 0
            || SetSecurityDescriptorDacl(descriptor, 1, acl, 0) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let handle = CreateNamedPipeW(
            wide.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_REJECT_REMOTE_CLIENTS,
            1,
            65536,
            65536,
            5000,
            &attributes,
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error().into());
        }
        fs::File::from_raw_handle(handle)
    };
    announce("named_pipe", &name)?;
    for _ in 0..limit.unwrap_or(usize::MAX) {
        let handle = pipe.as_raw_handle();
        // SAFETY: synchronous pipe owned by 'pipe' for the entire connection.
        if unsafe { ConnectNamedPipe(handle, null_mut()) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_PIPE_CONNECTED as i32) {
                return Err(error.into());
            }
        }
        let result = exchange(engine, &mut pipe);
        // SAFETY: finish the reply before disconnecting and reusing the same instance.
        unsafe {
            if result.is_ok() {
                FlushFileBuffers(handle);
            }
            DisconnectNamedPipe(handle);
        }
    }
    Ok(())
}
