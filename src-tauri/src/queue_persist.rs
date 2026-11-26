//! UI queue persistence (TASK-Q2-6).
//!
//! Saves the workbench queue to SQLite under `app_data/v2t-queue.db` so closing
//! the app does not drop hundreds of pending URLs. On load:
//! - stages left `running` become `pending` (the process is gone);
//! - `waiting` with an expired `nextAttemptAt` becomes `pending`;
//! - with `transcribe=done`, an unfinished `acquire` (damage saved by older
//!   builds) becomes `done`;
//! - `acquire=done` artifacts are checked on disk; missing files clear the
//!   artifact / browserPrepared payload and demote acquire back to `pending`,
//!   unless `transcribe=done` (a successful job removes its own work dir).

use std::path::{Path, PathBuf};

use chrono::Utc;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS ui_queue_items (
    id TEXT PRIMARY KEY,
    sort_index INTEGER NOT NULL,
    payload_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
";

/// Open (or create) the queue DB at `path` and ensure the schema exists.
pub fn open_db(path: &Path) -> Result<Connection, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create queue db dir: {e}"))?;
    }
    let conn = Connection::open(path).map_err(|e| format!("open queue db: {e}"))?;
    let _ = conn.pragma_update(None, "journal_mode", "WAL");
    conn.execute_batch(SCHEMA)
        .map_err(|e| format!("create queue tables: {e}"))?;
    Ok(conn)
}

/// Default DB path: `{app_data}/v2t-queue.db`.
pub fn db_path(app_data: &Path) -> PathBuf {
    app_data.join("v2t-queue.db")
}

/// Replace the entire queue with `items` (ordered). Empty slice clears the table.
pub fn save_queue(conn: &Connection, items: &[Value]) -> Result<(), String> {
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("queue tx begin: {e}"))?;
    tx.execute("DELETE FROM ui_queue_items", [])
        .map_err(|e| format!("queue clear: {e}"))?;
    let now = Utc::now().to_rfc3339();
    for (i, item) in items.iter().enumerate() {
        let id = item
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("queue item at index {i} missing id"))?
            .to_string();
        let payload = serde_json::to_string(item)
            .map_err(|e| format!("serialize queue item {id}: {e}"))?;
        tx.execute(
            "INSERT INTO ui_queue_items (id, sort_index, payload_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![id, i as i64, payload, now],
        )
        .map_err(|e| format!("insert queue item: {e}"))?;
    }
    tx.commit()
        .map_err(|e| format!("queue tx commit: {e}"))?;
    Ok(())
}

/// Load queue items in sort order, sanitize in-flight stages, verify artifacts.
pub fn load_queue(conn: &Connection) -> Result<Vec<Value>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT payload_json FROM ui_queue_items
             ORDER BY sort_index ASC, id ASC",
        )
        .map_err(|e| format!("prepare load queue: {e}"))?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| format!("query queue: {e}"))?;

    let mut out = Vec::new();
    for row in rows {
        let raw = row.map_err(|e| format!("read queue row: {e}"))?;
        let Ok(value) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        out.push(sanitize_item(value));
    }
    Ok(out)
}

/// Work dirs still referenced by a saved `acquire=done` artifact (for temp protect).
pub fn listed_work_dirs(conn: &Connection) -> Result<Vec<PathBuf>, String> {
    let items = load_queue(conn)?;
    let mut dirs = Vec::new();
    for item in items {
        if let Some(wd) = item
            .pointer("/artifact/workDir")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            dirs.push(PathBuf::from(wd));
        }
        if let Some(wd) = item
            .pointer("/browserPrepared/workDir")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            dirs.push(PathBuf::from(wd));
        }
    }
    dirs.sort();
    dirs.dedup();
    Ok(dirs)
}

fn sanitize_item(mut item: Value) -> Value {
    demote_stage(item.get_mut("acquire"));
    demote_stage(item.get_mut("transcribe"));
    repair_finished_acquire(&mut item);

    let acquire_done = item
        .pointer("/acquire/status")
        .and_then(|v| v.as_str())
        == Some("done");

    if acquire_done {
        let artifact_ok = artifact_present(item.get("artifact"));
        let browser_ok = browser_prepared_present(item.get("browserPrepared"));
        // A successful job deletes its work dir, so a finished item has no files.
        let transcribe_done = item
            .pointer("/transcribe/status")
            .and_then(|v| v.as_str())
            == Some("done");
        if !artifact_ok && !browser_ok && transcribe_done {
            // Nothing left to acquire; only drop stale payloads.
            if let Some(obj) = item.as_object_mut() {
                obj.remove("artifact");
                obj.remove("browserPrepared");
            }
        } else if !artifact_ok && !browser_ok {
            // Re-acquire from source; drop stale payloads.
            if let Some(acq) = item.get_mut("acquire") {
                set_status(acq, "pending");
                if let Some(obj) = acq.as_object_mut() {
                    obj.remove("detail");
                    obj.remove("failureKind");
                    obj.remove("nextAttemptAt");
                }
            }
            if let Some(obj) = item.as_object_mut() {
                obj.remove("artifact");
                obj.remove("browserPrepared");
            }
            // Transcribe was waiting on the lost artifact — reset unless already terminal.
            let tr_status = item
                .pointer("/transcribe/status")
                .and_then(|v| v.as_str())
                .unwrap_or("pending");
            if matches!(tr_status, "pending" | "waiting" | "running") {
                if let Some(tr) = item.get_mut("transcribe") {
                    set_status(tr, "pending");
                }
            }
        } else if !artifact_ok {
            if let Some(obj) = item.as_object_mut() {
                obj.remove("artifact");
            }
        } else if !browser_ok {
            if let Some(obj) = item.as_object_mut() {
                obj.remove("browserPrepared");
            }
        }
    }

    // Subtasks left mid-run: demote running → pending so playlist resume is safe.
    if let Some(Value::Array(subs)) = item.get_mut("subtasks") {
        for sub in subs {
            if sub.get("status").and_then(|v| v.as_str()) == Some("running") {
                if let Some(obj) = sub.as_object_mut() {
                    obj.insert("status".into(), json!("pending"));
                }
            }
        }
    }

    item
}

/// Older builds demoted `acquire` of a finished item to `pending` and saved it;
/// a later Start could leave it `waiting`, `running`, `cancelled` or `error`.
/// The UI sets `transcribe=done` only together with or after `acquire=done`, and
/// its acquire retry resets `transcribe`, so a finished transcription proves the
/// acquire stage is done. `unsupported` never follows from that damage.
fn repair_finished_acquire(item: &mut Value) {
    let transcribe_done = item
        .pointer("/transcribe/status")
        .and_then(|v| v.as_str())
        == Some("done");
    if !transcribe_done {
        return;
    }
    let Some(acq) = item.get_mut("acquire") else {
        return;
    };
    let status = acq.get("status").and_then(|v| v.as_str()).unwrap_or("");
    if !matches!(status, "pending" | "waiting" | "cancelled" | "error") {
        return;
    }
    set_status(acq, "done");
    if let Some(obj) = acq.as_object_mut() {
        obj.remove("detail");
        obj.remove("failureKind");
        obj.remove("nextAttemptAt");
    }
}

fn demote_stage(stage: Option<&mut Value>) {
    let Some(stage) = stage else { return };
    let status = stage.get("status").and_then(|v| v.as_str()).unwrap_or("");
    match status {
        "running" => {
            set_status(stage, "pending");
            if let Some(obj) = stage.as_object_mut() {
                obj.remove("nextAttemptAt");
            }
        }
        "waiting" => {
            let now_ms = Utc::now().timestamp_millis();
            let next = stage
                .get("nextAttemptAt")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            if next <= now_ms {
                set_status(stage, "pending");
                if let Some(obj) = stage.as_object_mut() {
                    obj.remove("nextAttemptAt");
                }
            }
        }
        _ => {}
    }
}

fn set_status(stage: &mut Value, status: &str) {
    if let Some(obj) = stage.as_object_mut() {
        obj.insert("status".into(), json!(status));
    }
}

fn artifact_present(artifact: Option<&Value>) -> bool {
    let Some(artifact) = artifact else { return false };
    let work_dir = artifact
        .get("workDir")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if work_dir.is_empty() || !Path::new(work_dir).is_dir() {
        return false;
    }
    let Some(wavs) = artifact.get("wavPaths").and_then(|v| v.as_array()) else {
        return false;
    };
    if wavs.is_empty() {
        return false;
    }
    wavs.iter().all(|w| {
        w.as_str()
            .map(|p| Path::new(p).is_file())
            .unwrap_or(false)
    })
}

fn browser_prepared_present(prep: Option<&Value>) -> bool {
    let Some(prep) = prep else { return false };
    let work_dir = prep.get("workDir").and_then(|v| v.as_str()).unwrap_or("");
    if work_dir.is_empty() || !Path::new(work_dir).is_dir() {
        return false;
    }
    let Some(tracks) = prep.get("tracks").and_then(|v| v.as_array()) else {
        return false;
    };
    if tracks.is_empty() {
        return false;
    }
    tracks.iter().all(|t| {
        t.get("wavPath")
            .and_then(|v| v.as_str())
            .map(|p| Path::new(p).is_file())
            .unwrap_or(false)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_db() -> (PathBuf, Connection) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("v2t-queue-test-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("v2t-queue.db");
        let conn = open_db(&path).unwrap();
        (dir, conn)
    }

    fn sample_item(id: &str, acquire: &str, transcribe: &str) -> Value {
        json!({
            "id": id,
            "kind": "url",
            "source": "https://example.com/a",
            "displayLabel": id,
            "language": null,
            "acquire": { "status": acquire, "attempts": 1 },
            "transcribe": { "status": transcribe, "attempts": 0 },
        })
    }

    #[test]
    fn save_load_round_trip_and_running_demotion() {
        let (dir, conn) = temp_db();
        let items = vec![
            sample_item("a", "running", "pending"),
            sample_item("b", "done", "running"),
            sample_item("c", "done", "done"),
        ];
        save_queue(&conn, &items).unwrap();

        let loaded = load_queue(&conn).unwrap();
        assert_eq!(loaded.len(), 3);
        assert_eq!(loaded[0]["acquire"]["status"], "pending");
        assert_eq!(loaded[1]["transcribe"]["status"], "pending");
        assert_eq!(loaded[2]["transcribe"]["status"], "done");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_artifact_demotes_acquire() {
        let (dir, conn) = temp_db();
        let mut item = sample_item("x", "done", "pending");
        item["artifact"] = json!({
            "workDir": dir.join("missing-work").to_string_lossy(),
            "wavPaths": [dir.join("missing.wav").to_string_lossy()],
            "sourceMediaFiles": [],
            "sourceMediaFilesAreAudio": false,
            "date": "2026-11-25",
            "displayLabel": "x",
            "nTracks": 1,
            "bytesOnDisk": 0,
        });
        save_queue(&conn, &[item]).unwrap();

        let loaded = load_queue(&conn).unwrap();
        assert_eq!(loaded[0]["acquire"]["status"], "pending");
        assert!(loaded[0].get("artifact").is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn present_artifact_kept() {
        let (dir, conn) = temp_db();
        let work = dir.join("v2t-work-keep");
        std::fs::create_dir_all(&work).unwrap();
        let wav = work.join("a.wav");
        std::fs::write(&wav, b"RIFF").unwrap();

        let mut item = sample_item("y", "done", "pending");
        item["artifact"] = json!({
            "workDir": work.to_string_lossy(),
            "wavPaths": [wav.to_string_lossy()],
            "sourceMediaFiles": [],
            "sourceMediaFilesAreAudio": false,
            "date": "2026-11-25",
            "displayLabel": "y",
            "nTracks": 1,
            "bytesOnDisk": 4,
        });
        save_queue(&conn, &[item]).unwrap();

        let loaded = load_queue(&conn).unwrap();
        assert_eq!(loaded[0]["acquire"]["status"], "done");
        assert!(loaded[0].get("artifact").is_some());

        let dirs = listed_work_dirs(&conn).unwrap();
        assert!(dirs.iter().any(|p| p == &work));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_save_clears() {
        let (dir, conn) = temp_db();
        save_queue(&conn, &[sample_item("z", "pending", "pending")]).unwrap();
        save_queue(&conn, &[]).unwrap();
        assert!(load_queue(&conn).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
