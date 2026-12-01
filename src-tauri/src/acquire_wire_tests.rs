//! Wire format of `AcquireOutcome`, the answer of `acquire_media_item` that
//! `src/types/job.ts` and `src/lib/queueRunners.ts` read.
//!
//! `Completed` is built the way the app builds it: the subtitle fast-path and
//! vision OCR return `ProcessQueueItemOutcome::Done`, `run_acquire_stage` maps
//! it with `outcome_to_acquire`, and Tauri serializes the result with serde.

use super::*;
use serde_json::{json, Value};

struct NullSink;

impl crate::progress::ProgressSink for NullSink {
    fn emit(&self, _: JobEvent) {}
}

async fn cancelled_optional_stage(stage: usize) {
    let root = tempfile::tempdir().unwrap();
    let work_dir = root.path().join("work");
    fs::create_dir(&work_dir).unwrap();
    fs::write(work_dir.join("audio.wav"), b"audio").unwrap();
    let sink: SinkHandle = std::sync::Arc::new(NullSink);
    let cancel = CancellationToken::new();
    let result: Result<(), String> = async {
        for current in 0..3 {
            acquire_optional_step(&work_dir, &cancel, &sink, "job", async {
                if current == stage {
                    cancel.cancel();
                }
            })
            .await?;
        }
        Ok(())
    }
    .await;
    assert_eq!(result, Err(pipeline::JOB_CANCELLED_MSG.to_string()));
    assert!(!work_dir.exists(), "cancelled work directory still exists");
}

#[tokio::test]
async fn stop_during_audio_save_cleans_acquire() {
    cancelled_optional_stage(0).await;
}

#[tokio::test]
async fn stop_during_media_info_cleans_acquire() {
    cancelled_optional_stage(1).await;
}

#[tokio::test]
async fn stop_during_brief_video_cleans_acquire() {
    cancelled_optional_stage(2).await;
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
