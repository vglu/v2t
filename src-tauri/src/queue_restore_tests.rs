//! Regression tests: restoring the UI queue after an app restart.
//!
//! Items are built in the shape the UI leaves them in (`src/lib/queueRunners.ts`,
//! `src/components/QueuePanel.tsx`). The tests call `save_queue` / `load_queue`
//! directly; the `save_ui_queue` / `load_ui_queue` Tauri commands, which wrap
//! these functions, are not exercised here.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::queue_persist::{db_path, listed_work_dirs, load_queue, open_db, save_queue};

fn temp_root(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "v2t-queue-restore-{label}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Save, close the connection (app exit), then reopen and load (app start).
fn restart(root: &Path, items: &[Value]) -> Vec<Value> {
    let path = db_path(root);
    {
        let conn = open_db(&path).unwrap();
        save_queue(&conn, items).unwrap();
    }
    let conn = open_db(&path).unwrap();
    load_queue(&conn).unwrap()
}

fn work_dir_with_wav(root: &Path, name: &str) -> (PathBuf, PathBuf) {
    let work = root.join(name);
    std::fs::create_dir_all(&work).unwrap();
    let wav = work.join("a.wav");
    std::fs::write(&wav, b"RIFF").unwrap();
    (work, wav)
}

fn base_item(id: &str, acquire: &str, transcribe: &str) -> Value {
    json!({
        "id": id,
        "kind": "url",
        "source": "https://example.com/watch?v=abc",
        "displayLabel": id,
        "language": null,
        "acquire": { "status": acquire, "attempts": 1 },
        "transcribe": { "status": transcribe, "attempts": 1 },
    })
}

fn with_artifact(mut item: Value, work: &Path, wav: &Path) -> Value {
    item["artifact"] = json!({
        "workDir": work.to_string_lossy(),
        "wavPaths": [wav.to_string_lossy()],
        "sourceMediaFiles": [],
        "sourceMediaFilesAreAudio": false,
        "remoteMediaInfo": null,
        "date": "2026-11-26",
        "displayLabel": "ready",
        "nTracks": 1,
        "bytesOnDisk": 4,
    });
    item
}

fn with_browser_prepared(mut item: Value, work: &Path, wav: &Path) -> Value {
    item["browserPrepared"] = json!({
        "tracks": [{
            "wavPath": wav.to_string_lossy(),
            "transcriptPath": "C:/out/a.txt",
            "skipTranscribe": false,
        }],
        "workDir": work.to_string_lossy(),
        "deleteAudioAfter": true,
        "language": null,
        "whisperModelId": "base",
        "exportWebVtt": false,
    });
    item
}

fn assert_stays_done(loaded: &Value) {
    assert_eq!(loaded["acquire"]["status"], "done", "acquire: {loaded}");
    assert_eq!(loaded["transcribe"]["status"], "done", "transcribe: {loaded}");
    assert!(loaded.get("artifact").is_none(), "stale artifact: {loaded}");
    assert!(
        loaded.get("browserPrepared").is_none(),
        "stale browserPrepared: {loaded}"
    );
}

#[test]
fn finished_ready_item_is_not_reacquired_after_restart() {
    let root = temp_root("ready");
    let (work, wav) = work_dir_with_wav(&root, "v2t-work-ready");
    let mut item = with_artifact(base_item("ready", "done", "done"), &work, &wav);
    item["transcriptPath"] = json!("C:/out/a.txt");
    item["transcribe"]["detail"] = json!("Saved: C:/out/a.txt");
    // run_transcribe_stage removes the work dir on success.
    std::fs::remove_dir_all(&work).unwrap();

    let loaded = restart(&root, &[item]);

    assert_stays_done(&loaded[0]);
    assert_eq!(loaded[0]["transcriptPath"], "C:/out/a.txt");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn finished_browser_prepared_item_is_not_reacquired_after_restart() {
    let root = temp_root("browser");
    let (work, wav) = work_dir_with_wav(&root, "v2t-work-browser");
    let mut item = with_browser_prepared(base_item("browser", "done", "done"), &work, &wav);
    item["transcriptPath"] = json!("C:/out/a.txt");
    // browser_queue_job_finish removes the work dir on success.
    std::fs::remove_dir_all(&work).unwrap();

    let loaded = restart(&root, &[item]);

    assert_stays_done(&loaded[0]);
    assert_eq!(loaded[0]["transcriptPath"], "C:/out/a.txt");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn finished_completed_item_without_payload_is_not_reacquired_after_restart() {
    let root = temp_root("completed");
    // Subtitle fast-path / OCR: queueRunners never creates a payload.
    let mut item = base_item("completed", "done", "done");
    item["transcribe"]["attempts"] = json!(0);
    item["transcribe"]["detail"] = json!("Saved (subs en): C:/out/a.txt");

    let loaded = restart(&root, &[item]);

    assert_stays_done(&loaded[0]);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn finished_items_stay_done_over_repeated_restarts() {
    let root = temp_root("repeat");
    let (work, wav) = work_dir_with_wav(&root, "v2t-work-repeat");
    let ready = with_artifact(base_item("ready", "done", "done"), &work, &wav);
    let completed = base_item("completed", "done", "done");
    std::fs::remove_dir_all(&work).unwrap();

    let first = restart(&root, &[ready, completed]);
    let second = restart(&root, &first);

    assert_eq!(second.len(), 2);
    for item in &second {
        assert_stays_done(item);
    }
    let conn = open_db(&db_path(&root)).unwrap();
    assert!(listed_work_dirs(&conn).unwrap().is_empty());

    let _ = std::fs::remove_dir_all(&root);
}

/// A row damaged by an older build: a finished item whose `acquire` was demoted
/// to `pending` on restore (payload dropped) and then saved back to SQLite.
fn damaged_item(id: &str, acquire: &str) -> Value {
    let mut item = base_item(id, acquire, "done");
    item["transcriptPath"] = json!("C:/out/a.txt");
    item["transcribe"]["detail"] = json!("Saved: C:/out/a.txt");
    item
}

fn assert_repaired(loaded: &Value) {
    assert_stays_done(loaded);
    let acquire = &loaded["acquire"];
    assert!(acquire.get("detail").is_none(), "stale detail: {loaded}");
    assert!(
        acquire.get("failureKind").is_none(),
        "stale failureKind: {loaded}"
    );
    assert!(
        acquire.get("nextAttemptAt").is_none(),
        "stale nextAttemptAt: {loaded}"
    );
    assert_eq!(loaded["transcriptPath"], "C:/out/a.txt");
    assert_eq!(loaded["transcribe"]["detail"], "Saved: C:/out/a.txt");
}

#[test]
fn saved_pending_done_item_is_repaired_on_restore() {
    let root = temp_root("damaged-pending");

    let loaded = restart(&root, &[damaged_item("pending", "pending")]);

    assert_repaired(&loaded[0]);

    let _ = std::fs::remove_dir_all(&root);
}

/// Start in the older build picked the damaged row up again: it could then be
/// saved while held by backpressure, mid-download, stopped, or failed.
#[test]
fn damaged_item_restarted_by_older_build_is_repaired_on_restore() {
    let root = temp_root("damaged-restarted");
    let mut waiting = damaged_item("waiting", "waiting");
    waiting["acquire"]["detail"] = json!("transcription is behind");
    let running = damaged_item("running", "running");
    let mut cancelled = damaged_item("cancelled", "cancelled");
    cancelled["acquire"]["detail"] = json!("Cancelled");
    let mut error = damaged_item("error", "error");
    error["acquire"]["detail"] = json!("HTTP Error 429: Too Many Requests");
    error["acquire"]["failureKind"] = json!("rateLimited");

    let loaded = restart(&root, &[waiting, running, cancelled, error]);

    assert_eq!(loaded.len(), 4);
    for item in &loaded {
        assert_repaired(item);
    }

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn unsupported_acquire_is_left_untouched() {
    let root = temp_root("unsupported");
    // No UI path pairs `unsupported` with a finished transcription.
    let item = base_item("unsupported", "unsupported", "done");

    let loaded = restart(&root, &[item.clone()]);

    assert_eq!(loaded[0], item);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn unfinished_acquire_is_not_marked_done() {
    let root = temp_root("not-done");
    let acquire_cases = [
        ("pending", "pending"),
        ("waiting", "pending"),
        ("running", "pending"),
        ("error", "error"),
        ("cancelled", "cancelled"),
    ];
    let mut items = Vec::new();
    let mut expected = Vec::new();
    for transcribe in ["pending", "error", "cancelled"] {
        for (saved, restored) in acquire_cases {
            let mut item = base_item(&format!("{saved}-{transcribe}"), saved, transcribe);
            item["acquire"]["detail"] = json!("keep me");
            items.push(item.clone());
            item["acquire"]["status"] = json!(restored);
            expected.push(item);
        }
    }

    let loaded = restart(&root, &items);

    assert_eq!(loaded, expected);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn unfinished_items_without_files_are_still_reacquired() {
    let root = temp_root("unfinished");
    let missing = root.join("v2t-work-missing");
    let wav = missing.join("a.wav");
    let cases = [
        ("pending", "pending"),
        ("running", "pending"),
        ("error", "error"),
        ("cancelled", "cancelled"),
    ];
    let mut items = Vec::new();
    for (saved, _) in cases {
        items.push(with_artifact(
            base_item(&format!("artifact-{saved}"), "done", saved),
            &missing,
            &wav,
        ));
        items.push(with_browser_prepared(
            base_item(&format!("browser-{saved}"), "done", saved),
            &missing,
            &wav,
        ));
        items.push(base_item(&format!("bare-{saved}"), "done", saved));
    }

    let loaded = restart(&root, &items);

    assert_eq!(loaded.len(), items.len());
    for (i, item) in loaded.iter().enumerate() {
        let (_, expected_transcribe) = cases[i / 3];
        assert_eq!(item["acquire"]["status"], "pending", "{item}");
        assert_eq!(item["transcribe"]["status"], expected_transcribe, "{item}");
        assert!(item.get("artifact").is_none(), "{item}");
        assert!(item.get("browserPrepared").is_none(), "{item}");
    }

    let _ = std::fs::remove_dir_all(&root);
}
