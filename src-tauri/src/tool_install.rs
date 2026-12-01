//! Replacing installed tools without ever damaging the working copy.
//!
//! Everything new is first built in a staging file or folder next to its destination (same file
//! system, so a rename is enough to put it in place). A single file is replaced by one rename.
//! A folder cannot be replaced atomically: the old one is renamed to a backup, the staged one is
//! renamed into place, and only then the backup is removed. If the process dies between the two
//! renames, the backup is the only working copy; [`recover_dir`] brings it back.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

const PART_PREFIX: &str = ".v2t-part-";
const BACKUP_PREFIX: &str = ".v2t-backup-";
/// Width of the zero-padded timestamp in a backup name; it makes names sortable by age.
const STAMP_DIGITS: usize = 20;

// One lock per tool: a second install of the same tool waits for the first one. Waiting (instead
// of failing) keeps the UI behaviour: the second button stays busy and then reports its result.
pub(crate) static MEDIA_TOOLS_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
pub(crate) static WHISPER_CLI_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
pub(crate) static DENO_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A temporary file or folder next to the destination, removed on drop unless it was renamed away.
pub(crate) struct Staging {
    path: PathBuf,
}

impl Staging {
    /// Only reserves a unique name; the caller creates the file or folder.
    pub(crate) fn new(parent: &Path, tool: &str, suffix: &str) -> Self {
        let id = uuid::Uuid::new_v4().simple();
        Self {
            path: parent.join(format!("{PART_PREFIX}{tool}-{id}{suffix}")),
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn matches_file_name(name: &std::ffi::OsStr, tool: &str, suffix: &str) -> bool {
        name.to_str()
            .and_then(|name| name.strip_prefix(PART_PREFIX))
            .and_then(|name| name.strip_prefix(tool))
            .and_then(|name| name.strip_prefix('-'))
            .and_then(|name| name.strip_suffix(suffix))
            .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        remove_any(&self.path);
    }
}

/// Best-effort removal of a file or a folder.
fn remove_any(path: &Path) {
    if path.is_dir() {
        let _ = std::fs::remove_dir_all(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

fn entries_starting_with(dir: &Path, prefix: &str) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let rest = name.strip_prefix(prefix)?.to_string();
            Some((rest, e.path()))
        })
        .collect()
}

/// Remove staging leftovers of a killed install. Call only while holding the lock of `tool`.
pub(crate) fn remove_stale_parts(parent: &Path, tool: &str) {
    for (_, path) in entries_starting_with(parent, &format!("{PART_PREFIX}{tool}-")) {
        remove_any(&path);
    }
}

/// Rename, retrying for about 1.5 s: antivirus scanners briefly hold freshly written executables.
fn rename_with_retry(from: &Path, to: &Path) -> io::Result<()> {
    let mut delay = Duration::from_millis(100);
    for _ in 0..4 {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(e),
            Err(_) => {
                std::thread::sleep(delay);
                delay *= 2;
            }
        }
    }
    std::fs::rename(from, to)
}

fn busy_message(dest: &Path, error: &io::Error) -> String {
    format!(
        "Could not replace {}: {error}. It may be in use: stop running v2t jobs and close other programs using it, then retry. The previous installation was left unchanged.",
        dest.display()
    )
}

/// Put a complete, verified `staged` file at `dest` with a single rename.
pub(crate) fn replace_file(staged: &Path, dest: &Path) -> Result<(), String> {
    rename_with_retry(staged, dest).map_err(|e| busy_message(dest, &e))
}

fn dir_name(dir: &Path) -> Result<(&Path, &str), String> {
    match (dir.parent(), dir.file_name().and_then(|n| n.to_str())) {
        (Some(parent), Some(name)) => Ok((parent, name)),
        _ => Err(format!("invalid install folder: {}", dir.display())),
    }
}

/// Backups of the folder `dest`, newest first.
fn backups_of(dest: &Path) -> Result<Vec<PathBuf>, String> {
    let (parent, name) = dir_name(dest)?;
    let mut found: Vec<(String, PathBuf)> =
        entries_starting_with(parent, &format!("{BACKUP_PREFIX}{name}-"))
            .into_iter()
            // "whisper-cpp" must not claim the backups of "whisper-cpp-cpu".
            .filter(|(rest, _)| {
                rest.len() > STAMP_DIGITS
                    && rest.bytes().take(STAMP_DIGITS).all(|b| b.is_ascii_digit())
            })
            .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(found.into_iter().map(|(_, path)| path).collect())
}

fn new_backup_path(dest: &Path) -> Result<PathBuf, String> {
    let (parent, name) = dir_name(dest)?;
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let id = uuid::Uuid::new_v4().simple();
    Ok(parent.join(format!(
        "{BACKUP_PREFIX}{name}-{millis:0width$}-{id}",
        width = STAMP_DIGITS
    )))
}

/// Finish or undo a folder swap that never completed. Backups are removed only while `dest`
/// holds `required_exe`; otherwise the newest backup that has it is moved back to `dest`.
/// Call only while holding the lock of the tool.
pub(crate) fn recover_dir(dest: &Path, required_exe: &str) -> Result<(), String> {
    let backups = backups_of(dest)?;
    if !dest.join(required_exe).is_file() {
        let Some(good) = backups.iter().find(|b| b.join(required_exe).is_file()) else {
            return Ok(());
        };
        if dest.exists() {
            // Without the executable this folder is not a working installation.
            std::fs::remove_dir_all(dest)
                .map_err(|e| format!("remove broken {}: {e}", dest.display()))?;
        }
        rename_with_retry(good, dest).map_err(|e| {
            format!(
                "Could not restore the previous installation from {}: {e}",
                good.display()
            )
        })?;
    }
    // The ones that cannot be removed now (still in use) are retried next time.
    for backup in backups_of(dest)? {
        remove_any(&backup);
    }
    Ok(())
}

/// Replace the folder `dest` with the complete `staged` folder. On failure the old folder stays
/// (or is put back). Call only while holding the lock of the tool.
pub(crate) fn swap_dir(staged: &Path, dest: &Path, required_exe: &str) -> Result<(), String> {
    swap_dir_with(staged, dest, required_exe, rename_with_retry)
}

fn swap_dir_with(
    staged: &Path,
    dest: &Path,
    required_exe: &str,
    rename: impl Fn(&Path, &Path) -> io::Result<()>,
) -> Result<(), String> {
    if !staged.join(required_exe).is_file() {
        return Err(format!(
            "{required_exe} is missing from the new installation of {}",
            dest.display()
        ));
    }
    recover_dir(dest, required_exe)?;

    let backup = if dest.exists() {
        let backup = new_backup_path(dest)?;
        rename(dest, &backup).map_err(|e| busy_message(dest, &e))?;
        Some(backup)
    } else {
        None
    };

    if let Err(error) = rename(staged, dest) {
        let Some(backup) = backup else {
            return Err(format!("Could not install into {}: {error}", dest.display()));
        };
        return Err(match rename(&backup, dest) {
            Ok(()) => busy_message(dest, &error),
            Err(restore) => format!(
                "Could not install into {}: {error}. Restoring the previous installation failed too ({restore}); it is kept in {} and the next install restores it.",
                dest.display(),
                backup.display()
            ),
        });
    }

    if let Some(backup) = backup {
        remove_any(&backup);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = "tool.exe";

    fn folder(root: &Path, name: &str, content: &str) -> PathBuf {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(EXE), content).unwrap();
        dir
    }

    fn backup_name(dir: &str, stamp: u32) -> String {
        format!("{BACKUP_PREFIX}{dir}-{stamp:020}-test")
    }

    fn exe_of(dir: &Path) -> String {
        std::fs::read_to_string(dir.join(EXE)).unwrap()
    }

    fn names(root: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(root)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_failed_second_rename_puts_the_old_folder_back() {
        let root = tempfile::tempdir().unwrap();
        let dest = folder(root.path(), "tool", "old");
        let staged = folder(root.path(), "staged", "new");

        let result = swap_dir_with(&staged, &dest, EXE, |from, to| {
            if from == staged {
                Err(io::Error::from(io::ErrorKind::PermissionDenied))
            } else {
                std::fs::rename(from, to)
            }
        });

        assert!(result.unwrap_err().contains("left unchanged"));
        assert_eq!(exe_of(&dest), "old");
        assert_eq!(names(root.path()), ["staged", "tool"]);
    }

    #[test]
    fn if_even_the_rollback_fails_the_backup_stays_and_is_recovered_later() {
        let root = tempfile::tempdir().unwrap();
        let dest = folder(root.path(), "tool", "old");
        let staged = folder(root.path(), "staged", "new");

        let result = swap_dir_with(&staged, &dest, EXE, |from, to| {
            if to == dest {
                Err(io::Error::from(io::ErrorKind::PermissionDenied))
            } else {
                std::fs::rename(from, to)
            }
        });

        assert!(result.unwrap_err().contains("it is kept in"));
        let backups = backups_of(&dest).unwrap();
        assert_eq!(backups.len(), 1);
        assert_eq!(exe_of(&backups[0]), "old");

        recover_dir(&dest, EXE).unwrap();
        assert_eq!(exe_of(&dest), "old");
        assert_eq!(names(root.path()), ["staged", "tool"]);
    }

    #[test]
    fn staging_without_the_executable_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        let dest = folder(root.path(), "tool", "old");
        let staged = root.path().join("staged");
        std::fs::create_dir_all(&staged).unwrap();

        assert!(swap_dir(&staged, &dest, EXE).is_err());
        assert_eq!(exe_of(&dest), "old");
    }

    #[test]
    fn recovery_takes_the_newest_working_backup() {
        let root = tempfile::tempdir().unwrap();
        folder(root.path(), &backup_name("tool", 1), "older");
        folder(root.path(), &backup_name("tool", 2), "newer");
        std::fs::create_dir_all(root.path().join(backup_name("tool", 3))).unwrap();
        let dest = root.path().join("tool");
        // An empty destination folder is not a working installation.
        std::fs::create_dir_all(&dest).unwrap();

        recover_dir(&dest, EXE).unwrap();

        assert_eq!(exe_of(&dest), "newer");
        assert_eq!(names(root.path()), ["tool"]);
    }

    #[test]
    fn recovery_keeps_backups_when_none_of_them_works() {
        let root = tempfile::tempdir().unwrap();
        let name = backup_name("tool", 1);
        std::fs::create_dir_all(root.path().join(&name)).unwrap();

        recover_dir(&root.path().join("tool"), EXE).unwrap();

        assert_eq!(names(root.path()), [name]);
    }

    #[test]
    fn a_folder_does_not_claim_the_backups_of_a_longer_name() {
        let root = tempfile::tempdir().unwrap();
        let other = backup_name("whisper-cpp-cpu", 1);
        folder(root.path(), &other, "cpu");

        recover_dir(&root.path().join("whisper-cpp"), EXE).unwrap();

        assert_eq!(names(root.path()), [other]);
    }

    #[test]
    fn stale_parts_of_one_tool_only_are_removed() {
        let root = tempfile::tempdir().unwrap();
        drop(folder(root.path(), ".v2t-part-deno-killed", "x"));
        folder(root.path(), ".v2t-part-ffmpeg-running", "y");

        remove_stale_parts(root.path(), "deno");

        assert_eq!(names(root.path()), [".v2t-part-ffmpeg-running"]);
    }
}
