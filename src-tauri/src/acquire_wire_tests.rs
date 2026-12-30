//! Wire format of `AcquireOutcome`, the answer of `acquire_media_item` that
//! `src/types/job.ts` and `src/lib/queueLifecycle` read.
//!
//! `Completed` is built the way the app builds it: the subtitle fast-path and
//! vision OCR return `ProcessQueueItemOutcome::Done`, `run_acquire_stage` maps
//! it with `outcome_to_acquire`, and Tauri serializes the result with serde.

use super::*;
use serde_json::{json, Value};
use std::cell::RefCell;

struct NullSink;

impl crate::progress::ProgressSink for NullSink {
    fn emit(&self, _: JobEvent) {}
}

fn prepared_audio() -> (tempfile::TempDir, PathBuf, pipeline::PrepareAudioResult) {
    let root = tempfile::Builder::new()
        .prefix("v2t-work-")
        .tempdir()
        .unwrap();
    let work_dir = root.path().to_path_buf();
    let wav = work_dir.join("audio.wav");
    fs::write(&wav, b"audio").unwrap();
    let prep = pipeline::PrepareAudioResult {
        wav_paths: vec![wav.to_str().unwrap().to_owned()],
        summary: String::new(),
        source_media_files: vec![],
        source_media_files_are_audio: false,
        source_media_files_may_be_audio_only: false,
        audio_shortfalls: vec![],
        kept_video: None,
    };
    (root, work_dir, prep)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    AudioSave,
    MediaInfo,
    BriefVideo,
}

async fn cancelled_optional_stage(stop_at: Step, expected_steps: &[Step]) {
    let (_root, work_dir, prep) = prepared_audio();
    let settings = AppSettings {
        keep_downloaded_audio: true,
        keep_media_info: true,
        generate_brief: true,
        transcription_mode: TranscriptionMode::LocalWhisper,
        ..AppSettings::default()
    };
    let sink: SinkHandle = std::sync::Arc::new(NullSink);
    let cancel = CancellationToken::new();
    let steps = RefCell::new(Vec::new());
    let run = |step| {
        steps.borrow_mut().push(step);
        assert!(work_dir.is_dir(), "{step:?} ran after cleanup");
        if step == stop_at {
            cancel.cancel();
        }
    };
    let result = finish_acquire(
        &prep,
        &work_dir,
        &settings,
        "2026-11-26",
        "test",
        &cancel,
        &sink,
        "test-acquire",
        async { run(Step::AudioSave) },
        async {
            run(Step::MediaInfo);
            None
        },
        async { panic!("native Acquire must not prepare browser tracks") },
        async {
            run(Step::BriefVideo);
            None
        },
    )
    .await;
    assert_eq!(result.unwrap_err(), pipeline::JOB_CANCELLED_MSG);
    assert!(!work_dir.exists(), "cancelled work directory still exists");
    assert_eq!(steps.into_inner(), expected_steps);
}

use crate::api_job_registry::{ApiJob, ApiJobRegistry, ApiJobSink, ApiJobStatus};

/// Card 221: a source with less sound than it states is told to the API, and the
/// artifact carries it to the sidecar.
#[tokio::test]
async fn card221_missing_sound_reaches_the_api_job_and_the_artifact() {
    let (_root, work_dir, mut prep) = prepared_audio();
    prep.audio_shortfalls = vec![AudioShortfall::of(2_373_000, 82_000)];
    let registry = std::sync::Arc::new(ApiJobRegistry::new());
    let now = chrono::Utc::now();
    registry.insert(ApiJob {
        id: "api-1".to_string(),
        status: ApiJobStatus::Queued,
        created_at: now,
        updated_at: now,
        source: "a.mp3".to_string(),
        source_kind: "file".to_string(),
        progress: None,
        transcript_path: None,
        files: Vec::new(),
        error: None,
        batch_id: None,
        callback: None,
        reasons: Vec::new(),
        display_label: String::new(),
    });
    let sink: SinkHandle =
        std::sync::Arc::new(ApiJobSink::new(registry.clone(), "api-1".to_string()));
    let outcome = finish_acquire(
        &prep,
        &work_dir,
        &AppSettings {
            transcription_mode: TranscriptionMode::LocalWhisper,
            ..AppSettings::default()
        },
        "2026-11-26",
        "test",
        &CancellationToken::new(),
        &sink,
        "api-1",
        async {},
        async { None },
        async { panic!("native Acquire must not prepare browser tracks") },
        async { None },
    )
    .await
    .unwrap();
    let AcquireOutcome::Ready(artifact) = outcome else {
        panic!("not ready");
    };
    assert_eq!(artifact.audio_shortfalls, prep.audio_shortfalls);
    assert_eq!(
        serde_json::to_value(registry.get("api-1").unwrap()).unwrap()["reasons"],
        serde_json::json!([{
            "field": "audio",
            "requested": 2373,
            "effective": 82,
            "reasonCode": "audioShorterThanHeader"
        }])
    );
}

#[tokio::test]
async fn stop_during_audio_save_cleans_acquire() {
    cancelled_optional_stage(Step::AudioSave, &[Step::AudioSave]).await;
}

#[tokio::test]
async fn stop_during_media_info_cleans_acquire() {
    cancelled_optional_stage(Step::MediaInfo, &[Step::AudioSave, Step::MediaInfo]).await;
}

#[tokio::test]
async fn stop_during_brief_video_cleans_acquire() {
    cancelled_optional_stage(
        Step::BriefVideo,
        &[Step::AudioSave, Step::MediaInfo, Step::BriefVideo],
    )
    .await;
}

struct StopOnBrowserProgress(CancellationToken);

impl crate::progress::ProgressSink for StopOnBrowserProgress {
    fn emit(&self, event: JobEvent) {
        if matches!(event, JobEvent::QueueJobProgress(progress) if progress.phase == "browser") {
            self.0.cancel();
        }
    }
}

#[tokio::test]
async fn stop_at_browser_progress_cleans_acquire() {
    let (_root, work_dir, prep) = prepared_audio();
    let settings = AppSettings {
        keep_downloaded_audio: false,
        transcription_mode: TranscriptionMode::BrowserWhisper,
        ..AppSettings::default()
    };
    let cancel = CancellationToken::new();
    let sink: SinkHandle = std::sync::Arc::new(StopOnBrowserProgress(cancel.clone()));
    let result = finish_acquire(
        &prep,
        &work_dir,
        &settings,
        "2026-11-26",
        "test",
        &cancel,
        &sink,
        "test-acquire-browser",
        async { panic!("audio saving is disabled") },
        async { None },
        async { Ok(vec![]) },
        async { panic!("browser Acquire must not prepare Brief video") },
    )
    .await;
    assert_eq!(result.unwrap_err(), pipeline::JOB_CANCELLED_MSG);
    assert!(!work_dir.exists(), "cancelled work directory still exists");
}

#[tokio::test]
async fn failed_browser_prepare_removes_work_dir() {
    let (_root, work_dir, prep) = prepared_audio();
    let settings = AppSettings {
        keep_downloaded_audio: false,
        transcription_mode: TranscriptionMode::BrowserWhisper,
        ..AppSettings::default()
    };
    let sink: SinkHandle = std::sync::Arc::new(NullSink);
    let result = finish_acquire(
        &prep,
        &work_dir,
        &settings,
        "2026-11-26",
        "test",
        &CancellationToken::new(),
        &sink,
        "test-acquire-browser-error",
        async { panic!("audio saving is disabled") },
        async { None },
        async { Err("no free name".to_string()) },
        async { panic!("browser Acquire must not prepare Brief video") },
    )
    .await;
    assert_eq!(result.unwrap_err(), "no free name");
    assert!(!work_dir.exists(), "nothing holds this work directory");
}

/// The JSON that Rust puts on the wire. `QueuePanel.completedWire.test.tsx`
/// feeds the same file to the real queue panel.
const COMPLETED_WIRE: &str =
    include_str!("../../src/test-fixtures/acquire-outcome-completed.json");

fn completed_wire() -> Value {
    serde_json::to_value(outcome_to_acquire(ProcessQueueItemOutcome::Done {
        transcript_path: "C:\\Out\\a.txt".to_string(),
        summary: "Saved: C:\\Out\\a.txt".to_string(),
    }))
    .unwrap()
}

fn keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value
        .as_object()
        .expect("JSON object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

#[test]
fn completed_uses_the_field_names_typescript_reads() {
    assert_eq!(
        completed_wire(),
        json!({
            "kind": "completed",
            "transcriptPath": "C:\\Out\\a.txt",
            "summary": "Saved: C:\\Out\\a.txt",
        })
    );
}

#[test]
fn completed_fixture_for_the_frontend_test_is_what_rust_emits() {
    let recorded: Value = serde_json::from_str(COMPLETED_WIRE).unwrap();
    assert_eq!(completed_wire(), recorded);
}

#[test]
fn ready_uses_the_field_names_typescript_reads() {
    let wire = serde_json::to_value(AcquireOutcome::Ready(AcquiredArtifact {
        work_dir: "w".to_string(),
        wav_paths: vec![],
        source_media_files: vec![],
        source_media_files_are_audio: false,
        remote_media_info: None,
        date: "2026-11-26".to_string(),
        display_label: "l".to_string(),
        n_tracks: 1,
        bytes_on_disk: 0,
        video_for_brief: None,
        kept_video: None,
        audio_shortfalls: vec![],
    }))
    .unwrap();

    assert_eq!(wire["kind"], "ready");
    assert_eq!(
        keys(&wire),
        [
            "bytesOnDisk",
            "date",
            "displayLabel",
            "kind",
            "nTracks",
            "remoteMediaInfo",
            "sourceMediaFiles",
            "sourceMediaFilesAreAudio",
            "videoForBrief",
            "wavPaths",
            "workDir",
        ]
    );
}

/// One answer of each kind; the Tauri adapter tests of `queueLifecycle` decode
/// the same file.
const STAGE_WIRE: &str = include_str!("../../src/types/stage-wire.fixtures.json");

#[test]
fn every_wire_envelope_is_what_the_adapter_decodes() {
    let ready = AcquireOutcome::Ready(AcquiredArtifact {
        work_dir: "C:\\Temp\\v2t-work-1".to_string(),
        wav_paths: vec!["C:\\Temp\\v2t-work-1\\a.wav".to_string()],
        source_media_files: vec!["C:\\Temp\\v2t-work-1\\a.mp4".to_string()],
        source_media_files_are_audio: false,
        remote_media_info: None,
        date: "2026-12-03".to_string(),
        display_label: "a".to_string(),
        n_tracks: 1,
        bytes_on_disk: 4,
        video_for_brief: Some("C:\\Temp\\v2t-work-1\\brief_video.mp4".to_string()),
        kept_video: None,
        audio_shortfalls: vec![],
    });
    let browser = outcome_to_acquire(ProcessQueueItemOutcome::BrowserPrepared {
        tracks: vec![BrowserTrackInfo {
            wav_path: "C:\\Temp\\v2t-work-2\\a.wav".to_string(),
            transcript_path: "C:\\Out\\a.txt".to_string(),
            skip_transcribe: false,
        }],
        work_dir: "C:\\Temp\\v2t-work-2".to_string(),
        delete_audio_after: true,
        language: None,
        whisper_model_id: "base".to_string(),
        export_webvtt: false,
    });
    let failure = StageFailure {
        message: "Brief generation failed: boom".to_string(),
        cancelled: false,
        transcript_path: Some("C:\\Out\\a.txt".to_string()),
        artifact: artifact::Presence::Kept,
    };

    let recorded: Value = serde_json::from_str(STAGE_WIRE).unwrap();

    assert_eq!(
        json!({
            "ready": serde_json::to_value(ready).unwrap(),
            "completed": completed_wire(),
            "browserPrepared": serde_json::to_value(browser).unwrap(),
            "stageFailure": serde_json::to_value(failure).unwrap(),
        }),
        recorded
    );
}

#[test]
fn browser_prepared_uses_the_field_names_typescript_reads() {
    let wire = serde_json::to_value(outcome_to_acquire(
        ProcessQueueItemOutcome::BrowserPrepared {
            tracks: vec![BrowserTrackInfo {
                wav_path: "a.wav".to_string(),
                transcript_path: "a.txt".to_string(),
                skip_transcribe: false,
            }],
            work_dir: "w".to_string(),
            delete_audio_after: true,
            language: None,
            whisper_model_id: "base".to_string(),
            export_webvtt: false,
        },
    ))
    .unwrap();

    assert_eq!(wire["kind"], "browserPrepared");
    assert_eq!(
        keys(&wire),
        [
            "deleteAudioAfter",
            "exportWebVtt",
            "kind",
            "language",
            "tracks",
            "whisperModelId",
            "workDir",
        ]
    );
    assert_eq!(
        keys(&wire["tracks"][0]),
        ["skipTranscribe", "transcriptPath", "wavPath"]
    );
}
