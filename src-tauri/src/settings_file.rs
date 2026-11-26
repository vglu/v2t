//! File operations behind settings persistence: strict reads, atomic writes
//! and the copies kept next to the settings file.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const RENAME_ATTEMPTS: u32 = 5;
const MAX_BROKEN_COPIES: u32 = 1_000;

/// `Ok(None)` only when the file does not exist. Every other failure is an error:
/// `Path::exists` would report an unreadable file as absent.
pub fn read_optional(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// `settings.json` → `settings.json{suffix}` in the same directory.
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// Copy of the version that preceded the last write.
pub fn backup_path(path: &Path) -> PathBuf {
    sibling(path, ".bak")
}

fn write_and_sync(file: &mut fs::File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.sync_all()
}

fn create_new(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new().write(true).create_new(true).open(path)
}

/// Replace `path` with `bytes` so that readers see either the old or the new
/// content: temp file in the same directory, sync, rename over the target.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // Keep a symlinked settings file a symlink.
    let is_link = fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    let target = if is_link {
        fs::canonicalize(path)?
    } else {
        path.to_path_buf()
    };
    let temp = sibling(&target, &format!(".{}.tmp", uuid::Uuid::new_v4()));
    let result = create_new(&temp).and_then(|mut file| {
        #[cfg(unix)]
        if let Ok(meta) = fs::metadata(&target) {
            file.set_permissions(meta.permissions())?;
        }
        write_and_sync(&mut file, bytes)?;
        drop(file);
        rename_over(&temp, &target)
    });
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Windows refuses the replacement while another program (antivirus, indexer,
/// sync client) briefly holds the target open, so retry a few times.
fn rename_over(from: &Path, to: &Path) -> io::Result<()> {
    let mut attempt = 1;
    loop {
        match fs::rename(from, to) {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied && attempt < RENAME_ATTEMPTS => {
                std::thread::sleep(Duration::from_millis(20 * u64::from(attempt)));
                attempt += 1;
            }
            other => return other,
        }
    }
}

/// Keep a byte-for-byte copy of an unparsable settings file. Earlier copies of
/// other broken versions are never overwritten.
pub fn keep_broken_copy(path: &Path, bytes: &[u8]) -> io::Result<()> {
    for n in 1..=MAX_BROKEN_COPIES {
        let candidate = sibling(path, &format!(".corrupt-{n}"));
        match create_new(&candidate) {
            Ok(mut file) => return write_and_sync(&mut file, bytes),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if fs::read(&candidate)? == bytes {
                    return Ok(());
                }
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "too many copies of broken settings files next to the settings file",
    ))
}
