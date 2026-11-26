//! Regression tests: restoring the UI queue after an app restart.
//!
//! Items are built in the exact shape `src/lib/queueRunners.ts` leaves them in,
//! and travel through `save_queue` -> `load_queue`, which is what the
//! `save_ui_queue` / `load_ui_queue` commands call.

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
