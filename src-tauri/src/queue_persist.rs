//! UI queue persistence (TASK-Q2-6).
//!
//! Saves the workbench queue to SQLite under `app_data/v2t-queue.db` so closing
//! the app does not drop hundreds of pending URLs. It only stores: rows are
//! returned as saved, with facts about the disk. The restore rules live in
//! `src/lib/queueLifecycle/restore.ts`.
//!
//! A row that cannot be shown to the UI or saved back (see `read_rows`) is not
//! returned, and the next save moves it unchanged into
//! `ui_queue_unreadable_rows`. A separate table keeps it out of reach of the
//! snapshot rewrite (also the one in older builds), cannot collide with a new
//! item id, and never turns back into a queue item by itself.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use chrono::Utc;
use rusqlite::types::ValueRef;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

/// The columns copied into `ui_queue_unreadable_rows` have no declared type, so
/// SQLite keeps their storage class and bytes.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS ui_queue_items (
    id TEXT PRIMARY KEY,
    sort_index INTEGER NOT NULL,
    payload_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS ui_queue_unreadable_rows (
    id,
    sort_index,
    payload_json,
    updated_at,
    quarantined_at TEXT NOT NULL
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

/// Replace the entire queue with `items` (ordered). Empty slice clears the queue.
/// Unreadable rows are set aside first, never deleted.
pub fn save_queue(conn: &Connection, items: &[Value]) -> Result<(), String> {
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("queue tx begin: {e}"))?;
    let now = Utc::now().to_rfc3339();
    for row in read_rows(&tx)?.unreadable {
        tx.execute(
            "INSERT INTO ui_queue_unreadable_rows
                 (id, sort_index, payload_json, updated_at, quarantined_at)
             SELECT id, sort_index, payload_json, updated_at, ?1
             FROM ui_queue_items WHERE rowid = ?2",
            params![now, row.rowid],
        )
        .map_err(|e| format!("keep unreadable queue row: {e}"))?;
    }
    tx.execute("DELETE FROM ui_queue_items", [])
        .map_err(|e| format!("queue clear: {e}"))?;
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

struct UnreadableRow {
    rowid: i64,
    payload: Vec<u8>,
}

struct StoredRows {
    /// Parsed items in queue order, as saved.
    items: Vec<Value>,
    unreadable: Vec<UnreadableRow>,
}

/// Split the queue table into items and rows that must only be preserved. One
/// bad row never fails the read of the others.
fn read_rows(conn: &Connection) -> Result<StoredRows, String> {
    let mut stmt = conn
        .prepare(
            "SELECT rowid, payload_json FROM ui_queue_items
             ORDER BY sort_index ASC, id ASC",
        )
        .map_err(|e| format!("prepare load queue: {e}"))?;
    let mut rows = stmt.query([]).map_err(|e| format!("query queue: {e}"))?;

    let mut out = StoredRows {
        items: Vec::new(),
        unreadable: Vec::new(),
    };
    // A repeated item id would make the whole next save fail.
    let mut seen_ids = HashSet::new();
    while let Some(row) = rows.next().map_err(|e| format!("read queue row: {e}"))? {
        let rowid: i64 = row.get(0).map_err(|e| format!("read queue row: {e}"))?;
        let payload = row.get_ref(1).map_err(|e| format!("read queue row: {e}"))?;
        let is_text = matches!(payload, ValueRef::Text(_));
        let bytes = payload_bytes(payload);
        let item = is_text
            .then(|| serde_json::from_slice::<Value>(bytes).ok())
            .flatten()
            .filter(is_queue_item)
            .filter(|item| seen_ids.insert(item["id"].to_string()));
        match item {
            Some(item) => out.items.push(item),
            None => out.unreadable.push(UnreadableRow {
                rowid,
                payload: bytes.to_vec(),
            }),
        }
    }
    Ok(out)
}

fn payload_bytes(value: ValueRef<'_>) -> &[u8] {
    match value {
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => bytes,
        _ => &[],
    }
}

/// The fields without which an item cannot be saved back (`id`) or shown (the UI
/// reads `source` and both stage statuses without checking).
fn is_queue_item(value: &Value) -> bool {
    let string_at = |pointer: &str| value.pointer(pointer).and_then(Value::as_str);
    string_at("/id").is_some_and(|id| !id.is_empty())
        && string_at("/source").is_some()
        && string_at("/acquire/status").is_some()
        && string_at("/transcribe/status").is_some()
}

/// The stored queue for `queueLifecycle`: rows as saved, plus facts about the
/// disk by item id.
#[derive(Debug, Default, serde::Serialize)]
pub struct QueueState {
    pub items: Vec<Value>,
    pub disk: serde_json::Map<String, Value>,
}

pub fn load_queue_state(conn: &Connection) -> Result<QueueState, String> {
    let items = read_rows(conn)?.items;
    let disk = items
        .iter()
        .filter_map(|item| Some((item["id"].as_str()?.to_string(), disk_facts(item))))
        .collect();
    Ok(QueueState { items, disk })
}

fn disk_facts(item: &Value) -> Value {
    let fact = |key: &str, present: fn(Option<&Value>) -> bool| match item.get(key) {
        None | Some(Value::Null) => "none",
        stored if present(stored) => "present",
        _ => "missing",
    };
    json!({
        "artifact": fact("artifact", artifact_present),
        "browser": fact("browserPrepared", browser_prepared_present),
        "briefVideoOutsideWorkDir": brief_video_outside_work_dir(item),
    })
}

/// The same rule as `artifact::surviving_brief_video`, on a stored row.
fn brief_video_outside_work_dir(item: &Value) -> bool {
    let text = |pointer: &str| item.pointer(pointer).and_then(Value::as_str);
    match (text("/artifact/videoForBrief"), text("/artifact/workDir")) {
        (Some(video), Some(work_dir)) => {
            !Path::new(video).starts_with(work_dir) && Path::new(video).is_file()
        }
        _ => false,
    }
}

/// Payloads already moved out of the queue table.
fn quarantined_payloads(conn: &Connection) -> Result<Vec<Vec<u8>>, String> {
    let read_error = |e: rusqlite::Error| format!("read unreadable queue rows: {e}");
    let mut stmt = conn
        .prepare("SELECT payload_json FROM ui_queue_unreadable_rows")
        .map_err(read_error)?;
    let mut rows = stmt.query([]).map_err(read_error)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().map_err(read_error)? {
        out.push(payload_bytes(row.get_ref(0).map_err(read_error)?).to_vec());
    }
    Ok(out)
}

/// How many stored rows are not part of the queue because they cannot be read.
pub fn unread_row_count(conn: &Connection) -> Result<usize, String> {
    Ok(read_rows(conn)?.unreadable.len() + quarantined_payloads(conn)?.len())
}

/// Work dirs named by any stored row (for temp protect): an extra protected dir
/// is harmless, an extra deleted one loses data. Includes those an unreadable
/// row still names, if its payload is JSON.
pub fn listed_work_dirs(conn: &Connection) -> Result<Vec<PathBuf>, String> {
    let rows = read_rows(conn)?;
    let unreadable = rows
        .unreadable
        .into_iter()
        .map(|row| row.payload)
        .chain(quarantined_payloads(conn)?)
        .filter_map(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let mut dirs = Vec::new();
    for item in rows.items.into_iter().chain(unreadable) {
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

/// Start of the name of every temp dir a queue artifact can live in.
pub const WORK_DIR_PREFIX: &str = "v2t-work-";

/// Starts of work dir names found in the raw bytes of unreadable rows, which
/// need not be JSON. A name may be cut or damaged, so a dir whose name begins
/// with one of these may be the one the row refers to. A row without such a name
/// adds nothing: unreadable rows are kept for good, so treating one as "may
/// refer to anything" would end the cleanup forever.
pub fn unread_work_dir_name_starts(conn: &Connection) -> Result<Vec<String>, String> {
    let mut starts: Vec<String> = read_rows(conn)?
        .unreadable
        .into_iter()
        .map(|row| row.payload)
        .chain(quarantined_payloads(conn)?)
        .flat_map(|bytes| work_dir_name_starts(&bytes))
        .collect();
    starts.sort();
    starts.dedup();
    Ok(starts)
}

fn work_dir_name_starts(bytes: &[u8]) -> Vec<String> {
    let marker = WORK_DIR_PREFIX.as_bytes();
    bytes
        .windows(marker.len())
        .enumerate()
        .filter(|(_, window)| *window == marker)
        .map(|(at, _)| {
            let rest = bytes[at + marker.len()..]
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                .map(|&b| char::from(b));
            WORK_DIR_PREFIX.chars().chain(rest).collect()
        })
        .collect()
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
    fn work_dir_of_a_present_artifact_is_listed() {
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

        let dirs = listed_work_dirs(&conn).unwrap();
        assert!(dirs.iter().any(|p| p == &work));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// "Open file" trusts the `transcriptPath` of readable rows only (card 63): a row
    /// the window saved without the stage statuses is set aside, so it names no file.
    #[test]
    fn only_a_complete_row_can_name_the_file_of_a_record() {
        let (dir, conn) = temp_db();
        let mut complete = sample_item("complete", "done", "done");
        complete["transcriptPath"] = json!("C:\\Elsewhere\\a.txt");
        let incomplete = json!({
            "id": "incomplete", "source": "s", "status": "done",
            "transcriptPath": "C:\\Elsewhere\\b.txt",
        });
        save_queue(&conn, &[complete, incomplete]).unwrap();

        let paths: Vec<String> = load_queue_state(&conn)
            .unwrap()
            .items
            .iter()
            .filter_map(|item| item["transcriptPath"].as_str().map(str::to_string))
            .collect();
        assert_eq!(paths, ["C:\\Elsewhere\\a.txt"]);
        assert_eq!(unread_row_count(&conn).unwrap(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn empty_save_clears() {
        let (dir, conn) = temp_db();
        save_queue(&conn, &[sample_item("z", "pending", "pending")]).unwrap();
        save_queue(&conn, &[]).unwrap();
        assert!(load_queue_state(&conn).unwrap().items.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
