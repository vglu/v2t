//! Ownership of the files of a queue artifact.

use std::path::Path;

use serde::Serialize;

use crate::job::AcquiredArtifact;
use crate::queue_persist::WORK_DIR_PREFIX;

/// Whether an artifact's files can still be transcribed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Presence {
    Kept,
    Missing,
}

/// The same rule as the queue restore: the directory and every WAV are there.
pub(crate) fn presence(artifact: &AcquiredArtifact) -> Presence {
    let wavs = &artifact.wav_paths;
    if Path::new(&artifact.work_dir).is_dir()
        && !wavs.is_empty()
        && wavs.iter().all(|wav| Path::new(wav).is_file())
    {
        Presence::Kept
    } else {
        Presence::Missing
    }
}

/// Delete an artifact's work directory. Only a direct child of the system temp
/// directory named `v2t-work-*` is ever deleted (I9); a missing directory is
/// already released.
pub(crate) fn release(work_dir: &Path) -> Result<(), String> {
    release_in(work_dir, &std::env::temp_dir())
}

fn release_in(work_dir: &Path, temp_root: &Path) -> Result<(), String> {
    if work_dir.as_os_str().is_empty() {
        return Ok(());
    }
    let canonical = match work_dir.canonicalize() {
        Ok(path) => path,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("canonicalize work_dir: {e}")),
    };
    let temp = temp_root
        .canonicalize()
        .map_err(|e| format!("canonicalize temp_dir: {e}"))?;
    let named_as_work_dir = canonical
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix(WORK_DIR_PREFIX))
        .is_some_and(|rest| !rest.is_empty());
    if canonical.parent() != Some(temp.as_path()) || !named_as_work_dir {
        return Err(format!(
            "not a {WORK_DIR_PREFIX}* directory in system temp, refusing to delete"
        ));
    }
    match std::fs::remove_dir_all(&canonical) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("remove work_dir: {e}")),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in for TEMP, so that a failing check cannot touch the real one.
    #[test]
    fn temp_itself_a_sibling_and_a_foreign_parent_are_refused() {
        let root = tempfile::tempdir().unwrap();
        let temp = root.path().join("temp");
        let sibling = root.path().join("v2t-work-sibling");
        let other = temp.join("other");
        let foreign = other.join("v2t-work-foreign");
        let bare_prefix = temp.join(WORK_DIR_PREFIX);
        for dir in [&temp, &sibling, &foreign, &bare_prefix] {
            std::fs::create_dir_all(dir).unwrap();
        }
        for refused in [&temp, &sibling, &other, &foreign, &bare_prefix] {
            assert!(release_in(refused, &temp).is_err(), "{refused:?}");
            assert!(refused.is_dir(), "{refused:?}");
        }
        let own = temp.join("v2t-work-1");
        std::fs::create_dir(&own).unwrap();
        release_in(&own, &temp).unwrap();
        assert!(!own.exists());
    }
}
