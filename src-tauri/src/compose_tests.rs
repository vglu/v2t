//! Golden tests of the Acquire → Transcribe composition that REST and
//! `process_queue_item` run (cards 12, 13, 60): the exact Ok/Err values and what
//! happens to the temporary work directory. The stages are fakes; the
//! composition is the production one.

use super::*;
use serde_json::{json, Value};
use std::cell::Cell;

fn work() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("v2t-work-")
        .tempdir()
        .unwrap()
}

fn ready(work_dir: &Path) -> AcquireOutcome {
    AcquireOutcome::Ready(AcquiredArtifact {
        work_dir: work_dir.to_string_lossy().into_owned(),
        wav_paths: vec![],
        source_media_files: vec![],
        source_media_files_are_audio: false,
        remote_media_info: None,
        date: "2026-12-03".into(),
        display_label: "label".into(),
        n_tracks: 1,
        bytes_on_disk: 0,
        video_for_brief: None,
        kept_video: None,
        audio_shortfalls: vec![],
    })
}

fn wire(outcome: Result<ProcessQueueItemOutcome, String>) -> Result<Value, String> {
    outcome.map(|o| serde_json::to_value(o).unwrap())
}

/// Runs the composition; the flag tells whether `release` was asked for.
async fn compose(
    acquire: Result<AcquireOutcome, String>,
    transcribe: Option<Result<ProcessQueueItemResult, String>>,
) -> (Result<Value, String>, bool) {
    let released = Cell::new(false);
    let out = compose_process_queue_item(
        async { acquire },
        |_artifact| async { transcribe.expect("this path must not transcribe") },
        |_work_dir: &Path| released.set(true),
    )
    .await;
    (wire(out), released.get())
}

fn saved() -> ProcessQueueItemResult {
    ProcessQueueItemResult {
        transcript_path: "C:\\Out\\a.txt".into(),
        summary: "Saved: C:\\Out\\a.txt".into(),
        brief_video: None,
        detected_language: None,
    }
}

fn done_wire() -> Value {
    json!({
        "kind": "done",
        "transcriptPath": "C:\\Out\\a.txt",
        "summary": "Saved: C:\\Out\\a.txt",
    })
}

#[tokio::test]
async fn success_is_done_and_releases_the_work_directory() {
    let dir = work();
    let (out, released) = compose(Ok(ready(dir.path())), Some(Ok(saved()))).await;
    assert_eq!(out, Ok(done_wire()));
    assert!(released);
}

#[tokio::test]
async fn transcribe_errors_keep_their_exact_text() {
    for message in [
        "Brief generation failed: boom",
        pipeline::JOB_CANCELLED_MSG,
        "whisper-cli exited with 1",
    ] {
        let dir = work();
        let (out, _) = compose(Ok(ready(dir.path())), Some(Err(message.to_string()))).await;
        assert_eq!(out, Err(message.to_string()));
    }
}

/// REST has no retry, so nothing may stay behind whatever the outcome.
#[tokio::test]
async fn a_failed_or_cancelled_transcription_releases_the_work_directory() {
    for message in ["whisper-cli exited with 1", pipeline::JOB_CANCELLED_MSG] {
        let dir = work();
        let (_, released) = compose(Ok(ready(dir.path())), Some(Err(message.to_string()))).await;
        assert!(released, "{message}");
    }
}

#[tokio::test]
async fn acquire_error_keeps_its_exact_text() {
    let (out, released) = compose(Err("yt-dlp failed".into()), None).await;
    assert_eq!(out, Err("yt-dlp failed".to_string()));
    assert!(!released);
}

#[tokio::test]
async fn completed_acquire_is_done_without_transcription() {
    let completed = AcquireOutcome::Completed {
        transcript_path: "C:\\Out\\a.txt".into(),
        summary: "Saved: C:\\Out\\a.txt".into(),
    };
    let (out, released) = compose(Ok(completed), None).await;
    assert_eq!(out, Ok(done_wire()));
    assert!(!released);
}

#[tokio::test]
async fn browser_prepared_is_passed_on_with_its_work_directory() {
    let prepared = AcquireOutcome::BrowserPrepared {
        tracks: vec![],
        work_dir: "C:\\Temp\\v2t-work-1".into(),
        delete_audio_after: true,
        language: Some("uk".into()),
        whisper_model_id: "base".into(),
        export_webvtt: false,
    };
    let (out, released) = compose(Ok(prepared), None).await;
    assert_eq!(
        out,
        Ok(json!({
            "kind": "browserPrepared",
            "tracks": [],
            "workDir": "C:\\Temp\\v2t-work-1",
            "deleteAudioAfter": true,
            "language": "uk",
            "whisperModelId": "base",
            "exportWebVtt": false,
        }))
    );
    assert!(!released);
}

/// Cards 12/13: a template made of `{index}` alone gives two sources the same
/// name; neither a running job nor a written file of one is taken by the other.
#[test]
fn two_sources_with_the_same_index_never_share_a_name() {
    struct Quiet;
    impl crate::progress::ProgressSink for Quiet {
        fn emit(&self, _: JobEvent) {}
    }
    let out = tempfile::tempdir().unwrap();
    let registry = out.path().join("owners.json");
    let sink: SinkHandle = std::sync::Arc::new(Quiet);
    let settings = AppSettings {
        filename_template: "{index}.{ext}".into(),
        export_webvtt: false,
        ..AppSettings::default()
    };
    let law = OutputLaw::with_reservations(Some(registry), output_names::Reservations::new());
    let plan = |source| {
        plan_transcript_track(
            &law,
            &sink,
            "job",
            &settings,
            out.path(),
            "title",
            "2026-12-03",
            2,
            1,
            1,
            source,
            false,
        )
        .unwrap()
    };
    let write = |planned, text: &str| {
        write_planned_track(
            &sink,
            "job",
            1,
            planned,
            &TimedTranscript::plain_text_only(text),
            false,
            None,
        )
        .unwrap();
    };

    let first = plan("https://example.com/a");
    let first_name = first.names.txt.clone();
    let second = plan("https://example.com/b");
    let second_name = second.names.txt.clone();
    assert_ne!(second_name, first_name, "the name is reserved by a running job");
    write(first, "first");
    write(second, "second");

    let third = plan("https://example.com/c");
    assert!(!third.skip);
    assert_ne!(third.names.txt, first_name);
    assert_ne!(third.names.txt, second_name);
    assert!(std::fs::read_to_string(first_name).unwrap().contains("first"));
    assert!(std::fs::read_to_string(second_name).unwrap().contains("second"));
}

/// Card 12 / design C6: `{index}` follows `jobIndex`. Another index asks for
/// another name and the finished transcript is not found there, which is why a
/// row keeps its index.
#[test]
fn index_in_the_template_changes_the_name_when_the_job_index_shifts() {
    struct Quiet;
    impl crate::progress::ProgressSink for Quiet {
        fn emit(&self, _: JobEvent) {}
    }
    let out = tempfile::tempdir().unwrap();
    let sink: SinkHandle = std::sync::Arc::new(Quiet);
    let settings = AppSettings {
        filename_template: "{index}_{title}.{ext}".into(),
        export_webvtt: false,
        ..AppSettings::default()
    };
    let law = OutputLaw::with_reservations(None, output_names::Reservations::new());
    let plan = |job_index| {
        plan_transcript_track(
            &law,
            &sink,
            "job",
            &settings,
            out.path(),
            "title",
            "2026-12-03",
            job_index,
            1,
            1,
            "https://example.com/a",
            false,
        )
        .unwrap()
    };

    let first = plan(2);
    let first_name = first.names.txt.clone();
    write_planned_track(
        &sink,
        "job",
        1,
        first,
        &TimedTranscript::plain_text_only("done"),
        false,
        None,
    )
    .unwrap();
    assert!(plan(2).skip, "the same index finds the finished transcript");

    let shifted = plan(1);
    assert!(!shifted.skip);
    assert_ne!(shifted.names.txt, first_name);
}
