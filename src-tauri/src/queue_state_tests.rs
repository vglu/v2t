//! Cards 12/13, B1: `load_queue_state` returns the stored rows as they are and
//! only reports what is on disk. The restore rules live in `queueLifecycle`.

use serde_json::{json, Value};

use crate::queue_persist::{load_queue_state, open_db, save_queue};

fn item(id: &str, extra: Value) -> Value {
    let mut item = json!({
        "id": id,
        "kind": "url",
        "source": "https://example.com/a",
        "displayLabel": id,
        "language": null,
        "acquire": { "status": "running", "attempts": 1 },
        "transcribe": { "status": "pending", "attempts": 0 },
    });
    for (key, value) in extra.as_object().unwrap() {
        item[key] = value.clone();
    }
    item
}

#[test]
fn rows_come_back_unchanged_with_facts_about_the_disk() {
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("v2t-work-1");
    std::fs::create_dir(&work).unwrap();
    let wav = work.join("a.wav");
    let inside = work.join("inside.mp4");
    let outside = root.path().join("outside.mp4");
    for file in [&wav, &inside, &outside] {
        std::fs::write(file, b"x").unwrap();
    }
    let gone = root.path().join("v2t-work-gone");
    let artifact = |video: &std::path::Path| {
        json!({ "workDir": work, "wavPaths": [wav], "videoForBrief": video })
    };
    let items = vec![
        item("present", json!({ "artifact": artifact(&outside) })),
        item("inside", json!({ "artifact": artifact(&inside) })),
        item(
            "missing",
            json!({ "artifact": { "workDir": gone, "wavPaths": [gone.join("a.wav")] } }),
        ),
        item(
            "browser",
            json!({ "browserPrepared": { "workDir": work, "tracks": [{ "wavPath": wav }] } }),
        ),
        item("bare", json!({})),
    ];
    let conn = open_db(&root.path().join("queue.db")).unwrap();
    save_queue(&conn, &items).unwrap();

    let state = serde_json::to_value(load_queue_state(&conn).unwrap()).unwrap();

    assert_eq!(state["items"], Value::Array(items));
    let facts = |artifact: &str, browser: &str, video: bool| {
        json!({ "artifact": artifact, "browser": browser, "briefVideoOutsideWorkDir": video })
    };
    assert_eq!(
        state["disk"],
        json!({
            "present": facts("present", "none", true),
            "inside": facts("present", "none", false),
            "missing": facts("missing", "none", false),
            "browser": facts("none", "present", false),
            "bare": facts("none", "none", false),
        })
    );
}

/// Card 91: the record's scenario is stored with the row; a row without one is
/// returned without one (the window reads it as "text").
#[test]
fn the_scenario_of_a_record_is_stored_as_given() {
    let root = tempfile::tempdir().unwrap();
    let conn = open_db(&root.path().join("queue.db")).unwrap();
    let items = vec![
        item("old", json!({})),
        item("summary", json!({ "scenario": "summary", "summaryIssue": "summaryNotConfigured" })),
    ];
    save_queue(&conn, &items).unwrap();

    assert_eq!(load_queue_state(&conn).unwrap().items, items);
}

/// Card 91: REST has no scenario; it keeps deciding by its settings alone.
#[test]
fn the_rest_chain_does_not_read_the_scenario_of_a_record() {
    for source in [
        include_str!("api_server.rs"),
        include_str!("api_job_registry.rs"),
        include_str!("api_folders.rs"),
        include_str!("job.rs"),
        include_str!("settings.rs"),
    ] {
        assert!(!source.contains("scenario"));
    }
}
