//! Ownership of the files of a queue artifact.

use std::path::{Path, PathBuf};

use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::cancel_registry::JobCancelRegistry;
use crate::job::AcquiredArtifact;
use crate::output_names;
use crate::queue_persist::WORK_DIR_PREFIX;

/// A work directory that Acquire is still filling: dropping the guard removes
/// it. The guard owns a directory this process created, so I9 is not checked.
pub(crate) struct WorkDirGuard(Option<PathBuf>);

impl WorkDirGuard {
    pub(crate) fn new(work_dir: PathBuf) -> Self {
        WorkDirGuard(Some(work_dir))
    }

    /// The artifact holds the directory from here on.
    pub(crate) fn into_kept(mut self) {
        self.0 = None;
    }
}

impl Drop for WorkDirGuard {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            if let Err(error) = std::fs::remove_dir_all(path) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    eprintln!(
                        "Failed to remove work directory {}: {error}",
                        path.display()
                    );
                }
            }
        }
    }
}

/// The cancel token of one stage (I11) and the names the job reserved (I13).
/// Dropping it frees both, however the stage ended.
pub(crate) struct StageSlot<'r> {
    registry: &'r JobCancelRegistry,
    job_id: String,
    key: String,
    token: CancellationToken,
    keep: bool,
}

impl<'r> StageSlot<'r> {
    /// `stage` is the suffix of the token key: "", ":acquire" or ":transcribe".
    pub(crate) fn register(registry: &'r JobCancelRegistry, job_id: &str, stage: &str) -> Self {
        let key = format!("{job_id}{stage}");
        StageSlot {
            registry,
            job_id: job_id.to_string(),
            token: registry.register_job(&key),
            key,
            keep: false,
        }
    }

    pub(crate) fn token(&self) -> CancellationToken {
        self.token.clone()
    }

    /// Prepared browser audio waits for the webview: the token and the names stay.
    pub(crate) fn keep_claims(mut self) {
        self.keep = true;
    }
}

impl Drop for StageSlot<'_> {
    fn drop(&mut self) {
        if !self.keep {
            self.registry.finish_job(&self.key);
            output_names::release_job_claims(&self.job_id);
        }
    }
}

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

/// The Brief video that is still there after the artifact is released: a file
/// outside the work directory. A repeat of Brief reads it.
pub(crate) fn surviving_brief_video(artifact: &AcquiredArtifact) -> Option<String> {
    let video = artifact.video_for_brief.as_deref()?;
    let path = Path::new(video);
    (!path.starts_with(&artifact.work_dir) && path.is_file()).then(|| video.to_string())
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

    fn artifact_with_video(work_dir: &Path, video: Option<&Path>) -> AcquiredArtifact {
        AcquiredArtifact {
            work_dir: work_dir.to_string_lossy().into_owned(),
            wav_paths: vec![],
            source_media_files: vec![],
            source_media_files_are_audio: false,
            remote_media_info: None,
            date: "2026-12-03".into(),
            display_label: "label".into(),
            n_tracks: 1,
            bytes_on_disk: 0,
            video_for_brief: video.map(|v| v.to_string_lossy().into_owned()),
            kept_video: None,
            audio_shortfalls: vec![],
        }
    }

    #[test]
    fn only_a_video_outside_the_work_dir_survives_the_release() {
        let root = tempfile::tempdir().unwrap();
        let work = root.path().join("v2t-work-1");
        std::fs::create_dir(&work).unwrap();
        let inside = work.join("video.mp4");
        let outside = root.path().join("video.mp4");
        std::fs::write(&inside, b"v").unwrap();
        std::fs::write(&outside, b"v").unwrap();
        let gone = root.path().join("gone.mp4");
        let survives =
            |video: Option<&Path>| surviving_brief_video(&artifact_with_video(&work, video));

        assert_eq!(
            survives(Some(&outside)),
            Some(outside.to_string_lossy().into_owned())
        );
        // Inside the work directory, even while the release has not happened.
        assert_eq!(survives(Some(&inside)), None);
        assert_eq!(survives(Some(&gone)), None);
        assert_eq!(survives(None), None);
    }

    #[test]
    fn slot_drop_releases_claims_except_prepared() {
        let registry = JobCancelRegistry::default();
        let job = "slot-drop-claims";
        let key = format!("{job}:acquire");

        let slot = StageSlot::register(&registry, job, ":acquire");
        let token = slot.token();
        output_names::hold_for_job(job, vec![]);
        registry.cancel_job(&key);
        assert!(token.is_cancelled());
        drop(slot);
        assert!(registry.token_for(&key).is_none());
        assert!(!output_names::has_job_claims(job, &[]));

        // Prepared browser audio: the slot and the names outlive the stage.
        let slot = StageSlot::register(&registry, job, ":acquire");
        output_names::hold_for_job(job, vec![]);
        slot.keep_claims();
        assert!(registry.token_for(&key).is_some());
        assert!(output_names::has_job_claims(job, &[]));
        output_names::release_job_claims(job);
    }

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
