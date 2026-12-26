//! Atomic file writes: unique sibling temp file, fsync, then rename into place.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::StoreError;

/// Backoff delays (milliseconds) before each retry of a transient rename failure.
const RENAME_RETRY_BACKOFF_MS: [u64; 3] = [50, 150, 400];

/// Writes `bytes` to `path` atomically.
///
/// Parent directories are created when missing. Data is written to a unique
/// sibling temp file (`<name>.<uuid>.part`, opened with `create_new`), flushed
/// with `sync_all`, and renamed over `path`. Transient Windows sharing/permission
/// failures on rename are retried up to three times (50/150/400 ms backoff).
/// On any failure the temp file is removed, so no `.part` file is left behind.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let parent = path.parent().filter(|dir| !dir.as_os_str().is_empty());
    if let Some(dir) = parent {
        fs::create_dir_all(dir)?;
    }
    let file_name = path.file_name().ok_or_else(|| {
        StoreError::InvalidInput(format!(
            "atomic_write destination has no file name: {}",
            path.display()
        ))
    })?;

    let (temp_path, mut file) = create_temp_sibling(parent, file_name)?;
    let write_result = write_and_sync(&mut file, bytes);
    // Close the handle before renaming: Windows refuses to rename open files.
    drop(file);
    if let Err(err) = write_result {
        let _ = fs::remove_file(&temp_path);
        return Err(err.into());
    }

    rename_with_retry(&temp_path, path)
}

fn create_temp_sibling(
    parent: Option<&Path>,
    file_name: &std::ffi::OsStr,
) -> Result<(PathBuf, File), StoreError> {
    for _ in 0..4 {
        let mut temp_name = OsString::from(file_name);
        temp_name.push(".");
        temp_name.push(uuid::Uuid::new_v4().to_string());
        temp_name.push(".part");
        let temp_path = match parent {
            Some(dir) => dir.join(temp_name),
            None => PathBuf::from(temp_name),
        };
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
        {
            Ok(file) => return Ok((temp_path, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err.into()),
        }
    }
    Err(StoreError::Io(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a unique temporary file name",
    )))
}

fn write_and_sync(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.sync_all()
}

fn rename_with_retry(temp_path: &Path, destination: &Path) -> Result<(), StoreError> {
    let mut retry_index = 0;
    loop {
        match fs::rename(temp_path, destination) {
            Ok(()) => return Ok(()),
            Err(err)
                if retry_index < RENAME_RETRY_BACKOFF_MS.len()
                    && is_transient_rename_error(&err) =>
            {
                std::thread::sleep(Duration::from_millis(RENAME_RETRY_BACKOFF_MS[retry_index]));
                retry_index += 1;
            }
            Err(err) => {
                let _ = fs::remove_file(temp_path);
                return Err(err.into());
            }
        }
    }
}

/// Windows reports sharing violations and pending deletes as access-denied style
/// errors; only those are worth retrying (a bounded number of times).
fn is_transient_rename_error(err: &io::Error) -> bool {
    if matches!(
        err.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::WouldBlock
    ) {
        return true;
    }
    #[cfg(windows)]
    {
        // 5 = access denied, 32 = sharing violation, 33 = lock violation.
        if matches!(err.raw_os_error(), Some(5 | 32 | 33)) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part_files(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .expect("read dir")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".part"))
            .collect()
    }

    #[test]
    fn writes_new_file_without_leaving_temp() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("new.txt");
        atomic_write(&target, b"hello world").expect("atomic write");
        assert_eq!(fs::read(&target).expect("read"), b"hello world");
        assert!(part_files(dir.path()).is_empty());
    }

    #[test]
    fn replaces_existing_content_completely() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("replace.bin");
        fs::write(&target, vec![7u8; 4096]).expect("seed file");
        atomic_write(&target, b"short").expect("replace");
        assert_eq!(fs::read(&target).expect("read"), b"short");
        assert!(part_files(dir.path()).is_empty());
    }

    #[test]
    fn creates_missing_parent_directories() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("a").join("b").join("c").join("file.dat");
        atomic_write(&target, b"nested").expect("atomic write nested");
        assert_eq!(fs::read(&target).expect("read"), b"nested");
        assert!(part_files(target.parent().expect("parent")).is_empty());
    }

    #[test]
    fn writes_empty_payload_and_unicode_names() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("informe final ñandú.json");
        atomic_write(&target, b"a").expect("first write");
        atomic_write(&target, b"").expect("empty write");
        assert!(fs::read(&target).expect("read").is_empty());
        assert!(part_files(dir.path()).is_empty());
    }

    #[test]
    fn failed_rename_removes_temp_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        // Renaming a file over an existing non-empty directory must fail.
        let target = dir.path().join("occupied");
        fs::create_dir(&target).expect("create dir");
        fs::write(target.join("keep.txt"), b"keep").expect("seed dir");
        let result = atomic_write(&target, b"data");
        assert!(result.is_err(), "rename onto a directory must fail");
        assert!(
            part_files(dir.path()).is_empty(),
            "temp file must be removed"
        );
        assert_eq!(
            fs::read(target.join("keep.txt")).expect("dir untouched"),
            b"keep"
        );
    }
}
