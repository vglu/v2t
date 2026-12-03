//! Card 54: one bad row must neither be lost nor fail the whole queue.
//!
//! Rows are planted with plain SQL; everything else goes through the same
//! `open_db` / `save_queue` / `load_queue_state` calls the Tauri commands use. Only
//! temp directories are touched.

use std::path::{Path, PathBuf};

use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::queue_persist::{
    db_path, listed_work_dirs, load_queue_state, open_db, save_queue, unread_row_count,
};

fn item(id: &str) -> Value {
    json!({
        "id": id,
        "kind": "url",
        "source": format!("https://example.com/{id}"),
        "displayLabel": id,
        "language": null,
        "acquire": { "status": "pending", "attempts": 0 },
        "transcribe": { "status": "pending", "attempts": 0 },
    })
}

fn plant(conn: &Connection, id: &str, sort_index: i64, payload: &dyn rusqlite::ToSql) {
    conn.execute(
        "INSERT INTO ui_queue_items (id, sort_index, payload_json, updated_at)
         VALUES (?1, ?2, ?3, '2026-11-01T00:00:00Z')",
        params![id, sort_index, payload],
    )
    .unwrap();
}

/// Storage class and bytes of the payload of every stored row with this id, in
/// whichever table of the database it lives.
fn stored_payloads(conn: &Connection, id: &str) -> Vec<(String, String)> {
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut found = Vec::new();
    for table in tables {
        let sql = format!(
            "SELECT typeof(payload_json), hex(payload_json) FROM \"{table}\" WHERE id = ?1"
        );
        let mut stmt = conn.prepare(&sql).unwrap();
        let rows = stmt
            .query_map(params![id], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap();
        found.extend(rows.map(Result::unwrap));
    }
    found
}

fn ids(items: &[Value]) -> Vec<&str> {
    items.iter().map(|it| it["id"].as_str().unwrap()).collect()
}

/// What the UI does after a start: load, then save the snapshot it got.
fn load_then_save(root: &Path) -> Vec<Value> {
    let conn = open_db(&db_path(root)).unwrap();
    let loaded = load_queue_state(&conn).unwrap().items;
    save_queue(&conn, &loaded).unwrap();
    loaded
}

fn temp_db() -> (tempfile::TempDir, Connection) {
    let root = tempfile::tempdir().unwrap();
    let conn = open_db(&db_path(root.path())).unwrap();
    save_queue(&conn, &[item("good-1"), item("good-2")]).unwrap();
    (root, conn)
}

/// A bad row survives repeated load + save byte for byte, exactly once, while the
/// good rows around it keep loading and saving.
fn assert_row_survives(bad_id: &str, payload: &dyn rusqlite::ToSql) {
    let (root, conn) = temp_db();
    plant(&conn, bad_id, 1, payload);
    let before = stored_payloads(&conn, bad_id);
    assert_eq!(before.len(), 1);

    for _ in 0..3 {
        let loaded = load_then_save(root.path());
        assert_eq!(ids(&loaded), ["good-1", "good-2"]);
        assert_eq!(stored_payloads(&conn, bad_id), before);
    }
}

#[test]
fn broken_json_survives_load_and_save() {
    assert_row_survives("broken", &r#"{"id":"broken","acquire":{"stat"#);
}

#[test]
fn blob_payload_survives_load_and_save() {
    assert_row_survives("blob", &vec![0u8, 159, 146, 150]);
}

#[test]
fn invalid_utf8_text_survives_load_and_save() {
    let (root, conn) = temp_db();
    conn.execute_batch(
        "INSERT INTO ui_queue_items (id, sort_index, payload_json, updated_at)
         VALUES ('latin1', 1, CAST(X'7B22FF227D' AS TEXT), 'x')",
    )
    .unwrap();
    let before = stored_payloads(&conn, "latin1");
    assert_eq!(before, [("text".to_string(), "7B22FF227D".to_string())]);

    let loaded = load_then_save(root.path());

    assert_eq!(ids(&loaded), ["good-1", "good-2"]);
    assert_eq!(stored_payloads(&conn, "latin1"), before);
}

#[test]
fn row_without_id_survives_and_does_not_block_saving() {
    let mut no_id = item("x");
    no_id.as_object_mut().unwrap().remove("id");
    assert_row_survives("no-id", &no_id.to_string());
}

#[test]
fn rows_the_interface_cannot_show_survive() {
    let mut no_stages = item("no-stages");
    no_stages.as_object_mut().unwrap().remove("transcribe");
    assert_row_survives("no-stages", &no_stages.to_string());

    let mut no_source = item("no-source");
    no_source.as_object_mut().unwrap().remove("source");
    assert_row_survives("no-source", &no_source.to_string());

    assert_row_survives("array", &"[1, 2]");
}

#[test]
fn second_row_with_the_same_item_id_survives() {
    assert_row_survives("other-column-id", &item("good-1").to_string());
}

#[test]
fn bad_row_does_not_collide_with_a_new_item_of_the_same_id() {
    let (root, conn) = temp_db();
    plant(&conn, "reused", 2, &"not json");
    let before = stored_payloads(&conn, "reused");

    save_queue(&conn, &[item("reused")]).unwrap();

    let loaded = load_then_save(root.path());
    assert_eq!(ids(&loaded), ["reused"]);
    assert!(stored_payloads(&conn, "reused").contains(&before[0]));
}

#[test]
fn clear_keeps_bad_rows_and_does_not_bring_them_back_as_items() {
    let (root, conn) = temp_db();
    plant(&conn, "broken", 1, &"{oops");
    let before = stored_payloads(&conn, "broken");

    save_queue(&conn, &[]).unwrap();
    save_queue(&conn, &[]).unwrap();

    assert!(load_then_save(root.path()).is_empty());
    assert_eq!(stored_payloads(&conn, "broken"), before);
}

#[test]
fn unread_rows_are_counted_before_and_after_they_are_set_aside() {
    let (root, conn) = temp_db();
    assert_eq!(unread_row_count(&conn).unwrap(), 0);
    plant(&conn, "broken", 1, &"{oops");
    plant(&conn, "number", 3, &vec![1u8]);
    assert_eq!(unread_row_count(&conn).unwrap(), 2);

    load_then_save(root.path());
    load_then_save(root.path());

    assert_eq!(unread_row_count(&conn).unwrap(), 2);
}

#[test]
fn every_work_dir_a_row_names_is_listed_until_a_save_drops_it() {
    let (root, conn) = temp_db();
    // A finished row of an older build, still naming a dir whose files are gone.
    let dir = root.path().join("v2t-work-old");
    let mut old = item("old");
    old["acquire"]["status"] = json!("done");
    old["transcribe"]["status"] = json!("done");
    old["artifact"] = json!({
        "workDir": dir.to_string_lossy(),
        "wavPaths": [dir.join("a.wav").to_string_lossy()],
    });
    save_queue(&conn, &[old.clone()]).unwrap();
    assert_eq!(listed_work_dirs(&conn).unwrap(), [dir]);

    // `queueLifecycle` forgets the artifact on load and saves the row.
    old.as_object_mut().unwrap().remove("artifact");
    save_queue(&conn, &[old]).unwrap();

    assert!(listed_work_dirs(&conn).unwrap().is_empty());
}

#[test]
fn work_dirs_of_good_and_readable_bad_rows_stay_listed() {
    let root = tempfile::tempdir().unwrap();
    let conn = open_db(&db_path(root.path())).unwrap();
    let good_dir = root.path().join("v2t-work-good");
    std::fs::create_dir_all(&good_dir).unwrap();
    let wav = good_dir.join("a.wav");
    std::fs::write(&wav, b"RIFF").unwrap();
    let mut good = item("good");
    good["acquire"]["status"] = json!("done");
    good["artifact"] = json!({
        "workDir": good_dir.to_string_lossy(),
        "wavPaths": [wav.to_string_lossy()],
    });
    save_queue(&conn, &[good]).unwrap();
    // No id, but the work dir it refers to can still be learned.
    let orphan_dir = PathBuf::from(root.path()).join("v2t-work-no-id");
    let no_id = json!({ "browserPrepared": { "workDir": orphan_dir.to_string_lossy() } });
    plant(&conn, "no-id", 1, &no_id.to_string());

    let expected = {
        let mut dirs = vec![good_dir.clone(), orphan_dir.clone()];
        dirs.sort();
        dirs
    };
    assert_eq!(listed_work_dirs(&conn).unwrap(), expected);

    // Still listed after the UI saved its snapshot without the bad row.
    load_then_save(root.path());
    assert_eq!(listed_work_dirs(&conn).unwrap(), expected);
}
