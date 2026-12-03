//! Card 67: the startup sweep must not delete a work dir the queue may refer to.
//!
//! The sweep is run through `prepare_startup_cleanup`, the call `setup` makes.
//! The app data folder and the temp root are temp directories of the test.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rusqlite::{params, Connection};
use serde_json::{json, Value};
use tempfile::TempDir;

use crate::queue_persist::{db_path, load_queue_state, open_db, save_queue};
use crate::temp_cleanup::prepare_startup_cleanup;

struct Fixture {
    app_data: TempDir,
    temp: TempDir,
}

impl Fixture {
    fn new() -> Self {
        Self {
            app_data: tempfile::tempdir().unwrap(),
            temp: tempfile::tempdir().unwrap(),
        }
    }

    fn dir(&self, name: &str) -> PathBuf {
        let path = self.temp.path().join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("a.wav"), b"RIFF").unwrap();
        path
    }

    fn db(&self) -> PathBuf {
        db_path(self.app_data.path())
    }

    fn queue(&self) -> Connection {
        open_db(&self.db()).unwrap()
    }

    /// Start the app two days later, when every dir is old enough to be removed.
    fn start_app(&self) {
        sweep(Some(self.app_data.path()), self.temp.path());
    }
}

fn sweep(app_data: Option<&Path>, temp_root: &Path) {
    let later = SystemTime::now() + Duration::from_secs(48 * 3600);
    prepare_startup_cleanup(app_data, temp_root.to_path_buf()).run(later);
}

fn plant(conn: &Connection, id: &str, payload: &dyn rusqlite::ToSql) {
    conn.execute(
        "INSERT INTO ui_queue_items (id, sort_index, payload_json, updated_at)
         VALUES (?1, 0, ?2, '2026-11-01T00:00:00Z')",
        params![id, payload],
    )
    .unwrap();
}

fn item_with_work_dir(work: &Path) -> Value {
    json!({
        "id": "row",
        "kind": "url",
        "source": "https://example.com/a",
        "displayLabel": "a",
        "language": null,
        "acquire": { "status": "done", "attempts": 1 },
        "transcribe": { "status": "pending", "attempts": 0 },
        "artifact": {
            "workDir": work.to_string_lossy(),
            "wavPaths": [work.join("a.wav").to_string_lossy()],
        },
    })
}

/// The stored text of `item`, cut right after the first occurrence of `end`.
fn cut_after(item: &Value, end: &str) -> String {
    let text = item.to_string();
    let at = text.find(end).unwrap() + end.len();
    let cut = text[..at].to_string();
    assert!(serde_json::from_str::<Value>(&cut).is_err());
    cut
}

/// The stored text of `item`, cut after its artifact: not JSON any more, but the
/// whole name of `work` is still there. (Keys are serialized in sorted order.)
fn cut_after_artifact(item: &Value, work: &Path) -> String {
    let cut = cut_after(item, "displayLabel");
    let name = work.file_name().unwrap().to_str().unwrap();
    assert!(cut.contains(name));
    cut
}

#[test]
fn a_file_that_is_not_a_database_keeps_every_work_dir() {
    let fx = Fixture::new();
    fs::write(fx.db(), b"this is not an SQLite file, but it is long enough").unwrap();
    let work = fx.dir("v2t-work-1000");
    let subs = fx.dir("v2t-subs-2000");

    fx.start_app();

    assert!(work.exists(), "the queue may refer to this dir");
    assert!(!subs.exists(), "the queue never refers to a subtitles dir");
}

#[test]
fn a_queue_table_that_cannot_be_read_keeps_every_work_dir() {
    for table in ["ui_queue_items", "ui_queue_unreadable_rows"] {
        let fx = Fixture::new();
        Connection::open(fx.db())
            .unwrap()
            .execute_batch(&format!("CREATE TABLE {table} (other TEXT)"))
            .unwrap();
        let work = fx.dir("v2t-work-1000");

        fx.start_app();

        assert!(work.exists(), "unreadable table: {table}");
    }
}

#[test]
fn an_unknown_app_data_folder_keeps_every_work_dir() {
    let fx = Fixture::new();
    let work = fx.dir("v2t-work-1000");

    sweep(None, fx.temp.path());

    assert!(work.exists());
}

#[test]
fn a_broken_row_keeps_the_work_dir_it_names() {
    let fx = Fixture::new();
    let named = fx.dir("v2t-work-1700000000000000001");
    let orphan = fx.dir("v2t-work-1700000000000000002");
    let broken = cut_after_artifact(&item_with_work_dir(&named), &named);
    plant(&fx.queue(), "broken", &broken);

    fx.start_app();

    assert!(named.exists(), "the broken row names this dir");
    assert!(!orphan.exists(), "one broken row must not stop the cleanup");
}

#[test]
fn a_row_set_aside_keeps_the_work_dir_it_names() {
    let fx = Fixture::new();
    let named = fx.dir("v2t-work-1700000000000000001");
    let orphan = fx.dir("v2t-work-1700000000000000002");
    // Stored as a blob, which the queue cannot read either.
    let broken = cut_after_artifact(&item_with_work_dir(&named), &named);
    {
        let conn = fx.queue();
        plant(&conn, "broken", &broken.into_bytes());
        // What the UI does after a start; it moves the row out of the queue.
        let loaded = load_queue_state(&conn).unwrap().items;
        save_queue(&conn, &loaded).unwrap();
    }

    fx.start_app();

    assert!(named.exists());
    assert!(!orphan.exists());
}

#[test]
fn a_row_cut_inside_a_name_keeps_every_dir_the_name_may_be() {
    let fx = Fixture::new();
    let first = fx.dir("v2t-work-1700000000000000001");
    let second = fx.dir("v2t-work-1700000000000000002");
    let other = fx.dir("v2t-work-1800000000000000003");
    let broken = cut_after(&item_with_work_dir(&first), "v2t-work-17000");
    plant(&fx.queue(), "broken", &broken);

    fx.start_app();

    assert!(first.exists());
    assert!(second.exists(), "the cut name may be this one too");
    assert!(!other.exists(), "the cut name cannot be this one");
}

// Unchanged behaviour: these pass before and after the fix.

#[test]
fn a_broken_row_that_names_no_work_dir_does_not_stop_the_cleanup() {
    let fx = Fixture::new();
    plant(&fx.queue(), "broken", &"{oops");
    let orphan = fx.dir("v2t-work-1000");

    fx.start_app();

    assert!(!orphan.exists());
}

#[test]
fn a_readable_queue_keeps_its_work_dirs_only() {
    let fx = Fixture::new();
    let queued = fx.dir("v2t-work-1000");
    let orphan = fx.dir("v2t-work-10000");
    let subs = fx.dir("v2t-subs-2000");
    save_queue(&fx.queue(), &[item_with_work_dir(&queued)]).unwrap();

    fx.start_app();

    assert!(queued.exists());
    assert!(!orphan.exists());
    assert!(!subs.exists());
}

#[test]
fn without_a_database_every_orphan_is_removed_and_none_is_created() {
    let fx = Fixture::new();
    let work = fx.dir("v2t-work-1000");
    let subs = fx.dir("v2t-subs-2000");

    fx.start_app();

    assert!(!work.exists());
    assert!(!subs.exists());
    assert!(!fx.db().exists());
}
