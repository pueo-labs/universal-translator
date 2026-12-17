use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use ut_core::{CollisionPolicy, JobId, UtError, UtResult};

/// Holds a fully written, fsynced temporary file in the EXACT destination directory
/// (never `/tmp` or `%TEMP%` so commit is guaranteed atomic on the same filesystem).
#[derive(Debug, Clone)]
pub struct StagedOutput {
    pub staged_path: PathBuf,
    pub target_path: PathBuf,
}

impl StagedOutput {
    /// Create and atomically sync a staged copy alongside `target_path`.
    pub fn write_bytes(target_path: &Path, job_id: &JobId, bytes: &[u8]) -> UtResult<Self> {
        let (staged, mut f) = Self::open_writer(target_path, job_id)?;
        if let Err(e) = f.write_all(bytes).and_then(|()| f.sync_all()) {
            drop(f);
            let _ = fs::remove_file(&staged.staged_path);
            return Err(UtError::Io(e));
        }
        Ok(staged)
    }

    pub fn open_writer(target_path: &Path, _job_id: &JobId) -> UtResult<(Self, File)> {
        let parent = target_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;

        // Recovery records the exact path. Do not duplicate a long destination
        // name or interpret a caller-supplied job identifier as a path.
        let staged_path = parent.join(format!(".ut-tmp.{}", ut_core::csprng_hex(16)));

        let f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged_path)?;
        Ok((
            Self {
                staged_path,
                target_path: target_path.to_path_buf(),
            },
            f,
        ))
    }
}

/// Derive default translated copy path beside original: `Quarterly plan.docx` -> `Quarterly plan.de.docx`.
pub fn derive_output_path(source: &Path, target_lang: &str) -> PathBuf {
    let parent = source.parent().unwrap_or_else(|| Path::new("."));
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("translated");
    match source.extension().and_then(|e| e.to_str()) {
        Some(ext) => parent.join(format!("{stem}.{target_lang}.{ext}")),
        None => parent.join(format!("{stem}.{target_lang}")),
    }
}

/// Probe `Quarterly plan.de (2).docx`, `(3)`, ... for non-clobbering desktop drops.
pub fn next_available_path(base: &Path, attempt: u32) -> PathBuf {
    if attempt == 0 {
        return base.to_path_buf();
    }
    let parent = base.parent().unwrap_or_else(|| Path::new("."));
    let stem = base
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("translated");
    let suffix = attempt + 1;
    match base.extension().and_then(|e| e.to_str()) {
        Some(ext) => parent.join(format!("{stem} ({suffix}).{ext}")),
        None => parent.join(format!("{stem} ({suffix})")),
    }
}

/// Commit a staged file atomically honoring `CollisionPolicy` and preserving the staged copy
/// on Windows Office open-file locks (`ERROR_ACCESS_DENIED` / `ERROR_SHARING_VIOLATION`).
pub fn commit_staged_file(
    staged_path: &Path,
    dest_path: &Path,
    policy: CollisionPolicy,
) -> UtResult<PathBuf> {
    let result = commit_recoverable(staged_path, dest_path, policy);
    if result.is_err() && !matches!(result, Err(UtError::OutputFileLocked { .. })) {
        let _ = fs::remove_file(staged_path);
    }
    result
}

/// File jobs retain validated bytes on collision so a different destination can be picked.
pub fn commit_recoverable(
    staged_path: &Path,
    dest_path: &Path,
    policy: CollisionPolicy,
) -> UtResult<PathBuf> {
    match policy {
        CollisionPolicy::Fail => match atomic_move_no_replace(staged_path, dest_path) {
            Ok(()) => Ok(dest_path.to_path_buf()),
            Err(e) if is_already_exists(&e) => {
                Err(UtError::OutputCollision(dest_path.display().to_string()))
            }
            Err(e) if is_windows_lock_error(&e) => Err(UtError::OutputFileLocked {
                path: dest_path.display().to_string(),
                staged_path: staged_path.display().to_string(),
            }),
            Err(e) => Err(UtError::Io(e)),
        },
        CollisionPolicy::NextAvailable => {
            for attempt in 0..10_000u32 {
                let candidate = next_available_path(dest_path, attempt);
                match atomic_move_no_replace(staged_path, &candidate) {
                    Ok(()) => return Ok(candidate),
                    Err(e) if is_already_exists(&e) => continue,
                    Err(e) if is_windows_lock_error(&e) => {
                        return Err(UtError::OutputFileLocked {
                            path: candidate.display().to_string(),
                            staged_path: staged_path.display().to_string(),
                        });
                    }
                    Err(e) => return Err(UtError::Io(e)),
                }
            }
            Err(UtError::OutputCollision(dest_path.display().to_string()))
        }
        CollisionPolicy::Overwrite => {
            // Bounded 3x retry (100ms, 250ms, 500ms) for transient Defender / OneDrive locks;
            // if still locked by Word/PowerPoint, KEEP `staged_path` intact for retry-save!
            let delays = [100u64, 250, 500];
            for (idx, &delay_ms) in delays.iter().enumerate() {
                match atomic_move_replace(staged_path, dest_path) {
                    Ok(()) => return Ok(dest_path.to_path_buf()),
                    Err(e) if is_windows_lock_error(&e) => {
                        if idx + 1 < delays.len() {
                            thread::sleep(Duration::from_millis(delay_ms));
                            continue;
                        }
                        return Err(UtError::OutputFileLocked {
                            path: dest_path.display().to_string(),
                            staged_path: staged_path.display().to_string(),
                        });
                    }
                    Err(e) => return Err(UtError::Io(e)),
                }
            }
            Err(UtError::OutputFileLocked {
                path: dest_path.display().to_string(),
                staged_path: staged_path.display().to_string(),
            })
        }
    }
}

fn is_already_exists(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::AlreadyExists || err.raw_os_error() == Some(183)
}

#[cfg(windows)]
fn is_windows_lock_error(err: &std::io::Error) -> bool {
    matches!(err.raw_os_error(), Some(5 | 32 | 33))
        || err.kind() == std::io::ErrorKind::PermissionDenied
}

#[cfg(not(windows))]
fn is_windows_lock_error(_err: &std::io::Error) -> bool {
    false
}

#[cfg(windows)]
fn to_wide_null(path: &Path) -> std::io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    if path.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    // MoveFileExW needs extended-length syntax even when Rust's File::create
    // succeeded. Resolve only the existing directory, never the final entry.
    let full = std::path::absolute(path)?;
    let normalized = if full.as_os_str().encode_wide().count() >= 260 {
        let parent = full.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
        let name = full.file_name().ok_or(std::io::ErrorKind::InvalidInput)?;
        fs::canonicalize(parent)?.join(name)
    } else {
        full
    };
    Ok(normalized
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect())
}

#[cfg(windows)]
fn atomic_move_no_replace(src: &Path, dst: &Path) -> std::io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    let src_w = to_wide_null(src)?;
    let dst_w = to_wide_null(dst)?;
    // SAFETY: valid null-terminated UTF-16 paths passed to Win32 MoveFileExW.
    let ok = unsafe { MoveFileExW(src_w.as_ptr(), dst_w.as_ptr(), MOVEFILE_WRITE_THROUGH) };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(windows)]
fn atomic_move_replace(src: &Path, dst: &Path) -> std::io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    let src_w = to_wide_null(src)?;
    let dst_w = to_wide_null(dst)?;
    // SAFETY: valid null-terminated UTF-16 paths passed to Win32 MoveFileExW.
    let ok = unsafe {
        MoveFileExW(
            src_w.as_ptr(),
            dst_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
fn atomic_move_no_replace(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::hard_link(src, dst)?;
    fs::remove_file(src)?;
    Ok(())
}

#[cfg(not(windows))]
fn atomic_move_replace(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::rename(src, dst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_checkpoint_paths_commit_without_exposing_the_target_name() {
        let root = std::env::temp_dir().join(format!("ut_paths_{}", JobId::new()));
        let dir = root
            .join("study ".repeat(18) + "資料")
            .join("observations".repeat(9));
        let dest = dir.join(format!("{}.json", "a".repeat(220)));
        let job = JobId::new();
        let first = StagedOutput::write_bytes(&dest, &job, b"first").expect("write long path");
        let (next, mut stream) =
            StagedOutput::open_writer(&dest, &job).expect("stage concurrently");
        assert_eq!(first.staged_path.parent(), Some(dir.as_path()));
        assert_ne!(first.staged_path, next.staged_path);
        assert!(first.staged_path.file_name().expect("stage name").len() <= 48);
        stream.write_all(b"second").expect("write stream");
        stream.sync_all().expect("flush stream");
        drop(stream);
        commit_staged_file(&first.staged_path, &dest, CollisionPolicy::Fail).expect("create");
        assert_eq!(fs::read(&dest).expect("first contents"), b"first");
        commit_staged_file(&next.staged_path, &dest, CollisionPolicy::Overwrite).expect("replace");
        assert_eq!(fs::read(&dest).expect("replacement contents"), b"second");
        assert_eq!(fs::read_dir(&dir).expect("remaining files").count(), 1);
        fs::remove_dir_all(&root).expect("clean up long path");
    }

    #[cfg(windows)]
    #[test]
    fn windows_move_rejects_embedded_nul() {
        assert_eq!(
            to_wide_null(Path::new("before\0after"))
                .expect_err("nul")
                .kind(),
            std::io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn collision_policies_never_silently_overwrite_and_next_available_increments() {
        let dir = std::env::temp_dir().join(format!("ut_atomic_{}", JobId::new()));
        fs::create_dir_all(&dir).expect("mkdir");
        let dest = dir.join("plan.de.docx");
        fs::write(&dest, b"original-1").expect("write existing");

        let staged1 = StagedOutput::write_bytes(&dest, &JobId::new(), b"new-2").expect("stage1");
        let err = commit_staged_file(&staged1.staged_path, &dest, CollisionPolicy::Fail);
        assert!(matches!(err, Err(UtError::OutputCollision(_))));
        assert_eq!(fs::read(&dest).expect("read"), b"original-1");

        let staged2 = StagedOutput::write_bytes(&dest, &JobId::new(), b"new-3").expect("stage2");
        let committed =
            commit_staged_file(&staged2.staged_path, &dest, CollisionPolicy::NextAvailable)
                .expect("next avail");
        assert!(committed.ends_with("plan.de (2).docx"));
        assert_eq!(fs::read(&committed).expect("read2"), b"new-3");

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn windows_locked_destination_preserves_staged_file_for_retry() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("ut_lock_{}", JobId::new()));
        fs::create_dir_all(&dir).expect("mkdir");
        let dest = dir.join("locked.de.docx");
        fs::write(&dest, b"old").expect("seed");

        // Hold exclusive Windows file lock simulating Microsoft Word having the file open
        let lock_handle = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&dest)
            .expect("open exclusive");

        let staged =
            StagedOutput::write_bytes(&dest, &JobId::new(), b"translated-ok").expect("stage");
        let res = commit_staged_file(&staged.staged_path, &dest, CollisionPolicy::Overwrite);
        assert!(
            matches!(res, Err(UtError::OutputFileLocked { ref staged_path, .. }) if Path::new(staged_path).exists()),
            "expected OutputFileLocked keeping staged copy alive: {res:?}"
        );

        // User closes Word -> retry-save succeeds without re-translating!
        drop(lock_handle);
        let final_path = commit_staged_file(&staged.staged_path, &dest, CollisionPolicy::Overwrite)
            .expect("retry");
        assert_eq!(fs::read(&final_path).expect("read"), b"translated-ok");
        let _ = fs::remove_dir_all(&dir);
    }
}
