//! Card 60: a job failed by Brief (FailJob) has already written its text, so
//! the failure must carry the path. `finish_brief` is the post-step that
//! `run_transcribe_stage` runs; only the Brief pipeline itself is a fake.

use super::*;

struct Quiet;

impl crate::progress::ProgressSink for Quiet {
    fn emit(&self, _: JobEvent) {}
}

/// A work directory with one WAV, and the artifact naming it.
fn acquired() -> (tempfile::TempDir, AcquiredArtifact) {
    let work = tempfile::Builder::new()
        .prefix("v2t-work-")
        .tempdir()
        .unwrap();
    let wav = work.path().join("audio.wav");
    fs::write(&wav, b"audio").unwrap();
    let artifact = AcquiredArtifact {
        work_dir: work.path().to_string_lossy().into_owned(),
        wav_paths: vec![wav.to_string_lossy().into_owned()],
        source_media_files: vec![],
        source_media_files_are_audio: false,
        remote_media_info: None,
        date: "2026-12-03".into(),
        display_label: "label".into(),
        n_tracks: 1,
        bytes_on_disk: 5,
        video_for_brief: None,
        kept_video: None,
        audio_shortfalls: vec![],
    };
    (work, artifact)
}

async fn brief_step(
    work: &Path,
    policy: BriefFailPolicy,
    brief: Result<PathBuf, String>,
) -> (Result<(), String>, Option<PathBuf>) {
    let sink: SinkHandle = std::sync::Arc::new(Quiet);
    let mut completed = None;
    let result = finish_brief(
        &sink,
        "job",
        work,
        policy,
        Path::new("C:\\Out\\a.txt"),
        &mut completed,
        async { brief },
    )
    .await;
    (result, completed)
}

#[test]
fn a_track_takes_screenshots_only_from_its_own_video() {
    let (_work, mut files) = acquired();
    files.video_for_brief = Some("one.mp4".into());
    assert_eq!(track_video(&files, 1), Some(PathBuf::from("one.mp4")));

    files.wav_paths = vec!["normalized_1.wav".into(), "normalized_2.wav".into()];
    files.source_media_files = vec!["one.mp4".into(), "two.mp3".into()];
    assert_eq!(track_video(&files, 1), Some(PathBuf::from("one.mp4")));
    assert_eq!(track_video(&files, 2), None);

    files.video_for_brief = None;
    assert_eq!(track_video(&files, 1), None);
}

#[tokio::test]
async fn brief_fail_job_keeps_transcript_path_and_work_dir() {
    let (work, files) = acquired();
    let (result, completed) =
        brief_step(work.path(), BriefFailPolicy::FailJob, Err("boom".into())).await;
    let failure = StageFailure::new(result.unwrap_err(), completed, &files);

    assert_eq!(
        failure,
        StageFailure {
            message: "Brief generation failed: boom".into(),
            cancelled: false,
            transcript_path: Some("C:\\Out\\a.txt".into()),
            artifact: artifact::Presence::Kept,
        }
    );
}

#[tokio::test]
async fn a_cancelled_brief_keeps_the_path_and_says_cancelled() {
    let (work, files) = acquired();
    let (result, completed) = brief_step(
        work.path(),
        BriefFailPolicy::KeepTranscript,
        Err(pipeline::JOB_CANCELLED_MSG.into()),
    )
    .await;
    let failure = StageFailure::new(result.unwrap_err(), completed, &files);

    assert!(failure.cancelled);
    assert_eq!(failure.transcript_path.as_deref(), Some("C:\\Out\\a.txt"));
}

#[test]
fn a_failure_before_the_text_has_no_path_and_reports_lost_files() {
    let (work, files) = acquired();
    drop(work);
    let failure = StageFailure::new("whisper failed".into(), None, &files);

    assert_eq!(failure.transcript_path, None);
    assert_eq!(failure.artifact, artifact::Presence::Missing);
}

/// The error object `transcribe_artifact` rejects with. The panel test feeds
/// the same file through the real `invokeSafe`.
#[test]
fn the_wire_form_is_what_typescript_reads() {
    let (_work, files) = acquired();
    let failure = StageFailure::new(
        "Brief generation failed: boom".into(),
        Some(PathBuf::from("C:\\Out\\a.txt")),
        &files,
    );
    let recorded: serde_json::Value = serde_json::from_str(include_str!(
        "../../src/test-fixtures/stage-failure.json"
    ))
    .unwrap();
    assert_eq!(serde_json::to_value(failure).unwrap(), recorded);
}

/// Card 101: the stage writes no summary of a text with no speech in it.
#[test]
fn a_silent_transcript_is_not_summarized() {
    let dir = tempfile::tempdir().unwrap();
    let track = |name: &str, text: &str| {
        let transcript = dir.path().join(name);
        fs::write(&transcript, text).unwrap();
        brief_pipeline::TrackBrief {
            transcript,
            video: None,
            edited: None,
        }
    };
    let silent = || {
        vec![
            track("empty.txt", " \r\n"),
            track("marks.txt", "[BLANK_AUDIO]\n( Music ) [ тиша ]\n... "),
        ]
    };

    assert!(brief_pipeline::tracks_to_summarize(true, silent()).is_none());

    let mut mixed = silent();
    mixed.push(track("spoken.txt", "[music] Hello"));
    let left = brief_pipeline::tracks_to_summarize(true, mixed).unwrap();
    assert_eq!(left.len(), 1);
    assert!(left[0].transcript.ends_with("spoken.txt"));

    // Not asked for: nothing, whatever was said.
    assert!(brief_pipeline::tracks_to_summarize(false, vec![track("a.txt", "Hello")]).is_none());
    // A file that cannot be read is left for the summary to report.
    let gone = brief_pipeline::TrackBrief {
        transcript: dir.path().join("gone.txt"),
        video: None,
        edited: None,
    };
    assert!(brief_pipeline::tracks_to_summarize(true, vec![gone]).is_some());
}

#[tokio::test]
async fn keep_transcript_policy_succeeds_and_releases() {
    let (work, _) = acquired();
    let (result, _) = brief_step(
        work.path(),
        BriefFailPolicy::KeepTranscript,
        Err("boom".into()),
    )
    .await;

    assert_eq!(result, Ok(()));
    assert!(!work.path().exists());
}
