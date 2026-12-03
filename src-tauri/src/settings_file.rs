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

/// The file of 2.x, from before the numbered format first replaced it.
pub fn pre_schema_path(path: &Path) -> PathBuf {
    sibling(path, ".pre-3.0")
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
    let target = resolve_target(path)?;
    let temp = sibling(&target, &format!(".{}.tmp", uuid::Uuid::new_v4()));
    stage_at(temp, target, bytes)?.commit()
}

/// New content written next to its target but not yet put in place.
/// Dropping it without [`Staged::commit`] leaves the target untouched.
pub struct Staged {
    temp: PathBuf,
    target: PathBuf,
}

impl Staged {
    /// Rename the temp file over the target.
    pub fn commit(self) -> io::Result<()> {
        rename_over(&self.temp, &self.target)
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        // Nothing is left under this name after a successful rename.
        let _ = fs::remove_file(&self.temp);
    }
}

/// First half of [`write_atomic`] for callers that decide later whether to
/// replace `path`. The temp name does not grow with the target name, so a
/// target close to the file name length limit can still be staged.
pub fn stage(path: &Path, bytes: &[u8]) -> io::Result<Staged> {
    let target = resolve_target(path)?;
    let temp = target.with_file_name(format!(".v2t-{}.tmp", uuid::Uuid::new_v4()));
    stage_at(temp, target, bytes)
}

/// Keep a symlinked target a symlink.
fn resolve_target(path: &Path) -> io::Result<PathBuf> {
    let is_link = fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    if is_link {
        fs::canonicalize(path)
    } else {
        Ok(path.to_path_buf())
    }
}

fn stage_at(temp: PathBuf, target: PathBuf, bytes: &[u8]) -> io::Result<Staged> {
    let mut file = create_new(&temp)?;
    // From here on the temp file is removed on every early return.
    let staged = Staged { temp, target };
    #[cfg(unix)]
    if let Ok(meta) = fs::metadata(&staged.target) {
        file.set_permissions(meta.permissions())?;
    }
    write_and_sync(&mut file, bytes)?;
    Ok(staged)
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
