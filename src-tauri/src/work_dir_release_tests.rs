//! I9 (cards 13 and 60): the app deletes only a direct child of TEMP named
//! `v2t-work-*`, whoever asks. The paths here come in through the same functions
//! the commands and stages use.

use super::*;

struct Quiet;

impl crate::progress::ProgressSink for Quiet {
    fn emit(&self, _: JobEvent) {}
}

fn quiet() -> SinkHandle {
    std::sync::Arc::new(Quiet)
}

/// A directory in TEMP that is not a work directory.
fn unrelated() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("v2t-other-")
        .tempdir()
        .unwrap()
}

fn work() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("v2t-work-")
        .tempdir()
        .unwrap()
}

fn artifact(path: &Path) -> AcquiredArtifact {
    AcquiredArtifact {
        work_dir: path.to_string_lossy().into_owned(),
        wav_paths: vec![],
        source_media_files: vec![],
        source_media_files_are_audio: false,
        remote_media_info: None,
        date: String::new(),
        display_label: String::new(),
        n_tracks: 0,
        bytes_on_disk: 0,
        video_for_brief: None,
        kept_video: None,
        audio_shortfalls: vec![],
    }
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn discard_commands_refuse_a_directory_that_is_not_a_work_directory() {
    let dir = unrelated();
    assert!(crate::discard_temp_work_dir(path_text(dir.path())).is_err());
    assert!(crate::discard_artifact(artifact(dir.path())).is_err());
    assert!(dir.path().is_dir());
}

#[test]
fn discard_refuses_a_work_name_under_another_parent() {
    let parent = unrelated();
    let nested = parent.path().join("v2t-work-nested");
    fs::create_dir(&nested).unwrap();
    assert!(crate::discard_temp_work_dir(path_text(&nested)).is_err());
    assert!(nested.is_dir());
}

#[test]
fn discard_refuses_a_directory_inside_a_work_directory() {
    let dir = work();
    let nested = dir.path().join("nested");
    fs::create_dir(&nested).unwrap();
    assert!(crate::discard_temp_work_dir(path_text(&nested)).is_err());
    assert!(nested.is_dir());
}

#[test]
fn discard_removes_a_work_directory_and_accepts_a_missing_one() {
    let dir = work();
    let path = dir.path().to_path_buf();
    crate::discard_temp_work_dir(path_text(&path)).unwrap();
    assert!(!path.exists());
    crate::discard_temp_work_dir(path_text(&path)).unwrap();
}

#[test]
fn browser_finish_does_not_delete_an_unrelated_directory() {
    let dir = unrelated();
    let output = tempfile::tempdir().unwrap();
    let job_id = "i9-browser-finish";
    let registry = JobCancelRegistry::default();
    registry.register_job(job_id);
    let settings = AppSettings {
        filename_template: "{title}.{ext}".into(),
        ..AppSettings::default()
    };
    let tracks = prepare_browser_tracks(
        &OutputLaw::with_reservations(None, output_names::Reservations::new()),
        &quiet(),
        job_id,
        &settings,
        output.path(),
        "track",
        "2026-12-03",
        1,
        "https://example.com/audio",
        &[path_text(&dir.path().join("audio.wav"))],
        &CancellationToken::new(),
    )
    .unwrap();

    finish_browser_queue_job_with_sink(
        &quiet(),
        &registry,
        job_id,
        &tracks,
        &[TimedTranscript::plain_text_only("hello")],
        &path_text(dir.path()),
        false,
        output.path(),
        false,
    )
    .unwrap();
    crate::finish_browser_slot(&registry, job_id);

    assert!(dir.path().is_dir(), "unrelated directory was deleted");
}

#[tokio::test]
async fn cancelled_acquire_does_not_delete_an_unrelated_directory() {
    let dir = unrelated();
    let cancel = CancellationToken::new();
    cancel.cancel();
    let result =
        acquire_optional_step(dir.path(), &cancel, &quiet(), "i9-acquire", async {}).await;
    assert!(result.is_err());
    assert!(dir.path().is_dir());
}

#[tokio::test]
async fn brief_step_does_not_delete_an_unrelated_directory() {
    let dir = unrelated();
    with_brief_work_dir(dir.path(), BriefFailPolicy::FailJob, async { Ok(()) })
        .await
        .unwrap();
    assert!(dir.path().is_dir());
}
