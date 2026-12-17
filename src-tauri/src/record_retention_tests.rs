//! Card 165: what the records keep on disk and how it goes. Real database files
//! and real folders in a temporary folder.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::record_store::{
    Listed, MadeBy, NewRecord, RecordStore, SourceKindOfRecord, StoreError, VoicesFrom,
};
use crate::transcript_cleanup::{RecordCue, RecordCues};

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        Env { dir: tempfile::tempdir().unwrap() }
    }
    fn store(&self) -> RecordStore {
        RecordStore::open(&self.dir.path().join("data"), &self.dir.path().join("local")).unwrap()
    }
    fn records_dir(&self) -> PathBuf {
        self.dir.path().join("local").join("records")
    }
    /// A result folder with a `.txt` and its `.vtt`, as the job left them.
    fn results(&self, name: &str) -> (PathBuf, PathBuf) {
        let folder = self.dir.path().join("results");
        fs::create_dir_all(&folder).unwrap();
        let txt = folder.join(format!("{name}.txt"));
        let vtt = folder.join(format!("{name}.vtt"));
        fs::write(&txt, format!("text of {name}\r\n")).unwrap();
        fs::write(&vtt, format!("WEBVTT\n\n00:00.000 --> 00:01.000\nhello {name}\n")).unwrap();
        (txt, vtt)
    }
    fn record(&self, store: &RecordStore, item: &str, name: &str, kind: SourceKindOfRecord) -> String {
        let (txt, _) = self.results(name);
        store
            .create_from_job(NewRecord {
                queue_item_id: item.to_string(),
                track: 1,
                title: name.to_string(),
                source_kind: kind,
                source: "https://example.com/watch?v=1".to_string(),
                media_path: None,
                kept_video: None,
                txt,
                language: Some("en".to_string()),
                made_by: MadeBy::Local,
                voices_from: VoicesFrom::Source,
                duration_ms: Some(60_000),
                engine: None,
                model: None,
                provenance_json: None,
                cues: RecordCues {
                    cues: vec![RecordCue::Speech {
                        start_ms: 0,
                        end_ms: 1_000,
                        text: "Hello there.".to_string(),
                        speaker: None,
                    }],
                },
                words: Vec::new(),
                collapsed: Vec::new(),
                sound: None,
            })
            .unwrap()
    }
    fn keep_audio(&self, store: &RecordStore, id: &str, bytes: usize) {
        let made = self.dir.path().join(format!("made-{id}.m4a"));
        fs::write(&made, vec![7u8; bytes]).unwrap();
        store.attach_audio(id, &made).unwrap();
    }
}

fn local() -> SourceKindOfRecord {
    SourceKindOfRecord::Local
}

/// Every file under `dir`, by path, with its bytes.
fn tree(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(tree(&path));
        } else {
            out.insert(path.clone(), fs::read(&path).unwrap());
        }
    }
    out
}

#[test]
fn the_size_is_the_sum_of_the_files_of_records_within_one_percent() {
    let env = Env::new();
    let store = env.store();
    let a = env.record(&store, "A", "a", local());
    let b = env.record(&store, "B", "b", local());
    env.keep_audio(&store, &a, 40_000);
    env.keep_audio(&store, &b, 9_000);
    // A frame the audio rows do not know of: it is on the disk, so it counts.
    let frames = env.records_dir().join(&b).join("frames");
    fs::create_dir_all(&frames).unwrap();
    fs::write(frames.join("1.jpg"), vec![1u8; 3_000]).unwrap();
    // Not under records/: never counted.
    fs::write(env.dir.path().join("elsewhere.bin"), vec![0u8; 500_000]).unwrap();

    let truth: u64 = tree(&env.records_dir()).values().map(|b| b.len() as u64).sum();
    let sizes = store.sizes().unwrap();

    assert_eq!(truth, 52_000);
    let off = sizes.bytes.abs_diff(truth) as f64 / truth as f64;
    assert!(off <= 0.01, "{} against {truth}", sizes.bytes);
    assert_eq!((sizes.records, sizes.with_audio), (2, 2));
}

#[test]
fn a_store_that_keeps_nothing_is_zero() {
    let env = Env::new();
    let store = env.store();
    let sizes = store.sizes().unwrap();
    assert_eq!((sizes.bytes, sizes.records, sizes.with_audio), (0, 0, 0));
}

#[test]
fn delete_record_removes_rows_and_folder_and_leaves_the_result_files_byte_for_byte() {
    let env = Env::new();
    let store = env.store();
    let gone = env.record(&store, "A", "a", local());
    let kept = env.record(&store, "B", "b", local());
    env.keep_audio(&store, &gone, 1_000);
    env.keep_audio(&store, &kept, 2_000);
    let results = env.dir.path().join("results");
    let before = tree(&results);
    let other_media = tree(&env.records_dir().join(&kept));

    let files = store.delete_record(&gone).unwrap();

    assert_eq!(files.len(), 1, "the sound file is named, to take back its allowance");
    assert!(files[0].ends_with("audio.m4a"));
    assert!(!env.records_dir().join(&gone).exists());
    assert!(matches!(store.read(&gone), Err(StoreError::NotFound)));
    assert_eq!(tree(&results), before, "the result files are untouched");
    assert_eq!(tree(&env.records_dir().join(&kept)), other_media);
    assert!(store.read(&kept).is_ok());
    assert!(matches!(store.delete_record(&gone), Err(StoreError::NotFound)));
}

#[test]
fn the_record_of_a_deleted_one_is_not_brought_back_by_a_playback_copy_made_meanwhile() {
    let env = Env::new();
    let store = env.store();
    let id = env.record(&store, "A", "a", local());
    let epoch = store.audio_epoch(&id);
    store.delete_record(&id).unwrap();
    assert_ne!(store.audio_epoch(&id), epoch);
    let made = env.dir.path().join("late.mp4");
    fs::write(&made, b"late").unwrap();
    assert!(store.attach_playback(&id, &made, "playback.mp4", epoch).is_err());
    assert!(!env.records_dir().join(&id).exists());
}

fn queue(rows: serde_json::Value) -> Listed {
    Listed::from_rows(rows.as_array().unwrap())
}

#[test]
fn delete_unlisted_does_not_touch_records_whose_row_is_in_the_queue() {
    let env = Env::new();
    let store = env.store();
    let listed_by_row = env.record(&store, "row-1", "one", local());
    let listed_by_text = env.record(&store, "old-id", "two", local());
    let subtask = env.record(&store, "row-3-sub", "three", local());
    let left_over = env.record(&store, "row-gone", "four", local());
    let also_left_over = env.record(&store, "row-gone-2", "five", local());
    for id in [&listed_by_row, &left_over] {
        env.keep_audio(&store, id, 100);
    }
    let (two_txt, _) = env.results("two");
    let results = env.dir.path().join("results");
    let before = tree(&results);
    let rows = queue(json!([
        { "id": "row-1" },
        // The same file added again: a new row id, the file names the record.
        { "id": "row-2", "transcriptPath": two_txt.to_string_lossy() },
        { "id": "row-3", "subtasks": [{ "id": "row-3-sub" }] },
    ]));

    assert_eq!(store.count_unlisted(&rows).unwrap(), 2);
    let (files, count) = store.delete_unlisted(&rows).unwrap();

    assert_eq!(count, 2);
    assert_eq!(files.len(), 1);
    for id in [&listed_by_row, &listed_by_text, &subtask] {
        assert!(store.read(id).is_ok(), "{id} has a row in the queue");
    }
    for id in [&left_over, &also_left_over] {
        assert!(matches!(store.read(id), Err(StoreError::NotFound)));
        assert!(!env.records_dir().join(id).exists());
    }
    assert!(env.records_dir().join(&listed_by_row).join("audio.m4a").is_file());
    assert_eq!(tree(&results), before);
    assert_eq!(store.count_unlisted(&rows).unwrap(), 0);
}

#[test]
fn an_empty_queue_lists_nothing_so_every_record_is_left_over() {
    let env = Env::new();
    let store = env.store();
    env.record(&store, "A", "a", local());
    assert_eq!(store.count_unlisted(&queue(json!([]))).unwrap(), 1);
}

#[test]
fn delete_all_audio_keeps_every_text_and_names_the_files() {
    let env = Env::new();
    let store = env.store();
    let a = env.record(&store, "A", "a", local());
    let b = env.record(&store, "B", "b", local());
    let silent = env.record(&store, "C", "c", local());
    env.keep_audio(&store, &a, 100);
    env.keep_audio(&store, &b, 200);
    let results = env.dir.path().join("results");
    let before = tree(&results);

    let (files, count) = store.delete_all_audio().unwrap();

    assert_eq!((files.len(), count), (2, 2));
    for id in [&a, &b, &silent] {
        let doc = store.read(id).unwrap();
        assert_eq!(doc.audio_bytes, None);
        assert!(!doc.has_audio_copy);
        assert_eq!(doc.phrases.len(), 1);
    }
    assert_eq!(store.sizes().unwrap().bytes, 0);
    assert_eq!(tree(&results), before);
    assert_eq!(store.delete_all_audio().unwrap().1, 0);
}

#[test]
fn the_sweep_removes_a_folder_without_a_row_and_keeps_every_record() {
    let env = Env::new();
    let store = env.store();
    let id = env.record(&store, "A", "a", local());
    env.keep_audio(&store, &id, 300);
    let orphan = env.records_dir().join("no-such-record");
    fs::create_dir_all(orphan.join("frames")).unwrap();
    fs::write(orphan.join("audio.m4a"), b"left behind").unwrap();
    let stray = env.records_dir().join("note.txt");
    fs::write(&stray, b"not a record's").unwrap();

    let report = store.sweep().unwrap();

    assert_eq!(report.orphans_removed, 1);
    assert!(report.missing_audio.is_empty());
    assert!(!orphan.exists());
    assert!(env.records_dir().join(&id).join("audio.m4a").is_file());
    assert!(stray.is_file(), "a file that is no folder is not the store's to judge");
    assert_eq!(store.sweep().unwrap(), Default::default());
}

#[test]
fn a_record_whose_sound_went_missing_is_marked_and_not_deleted() {
    let env = Env::new();
    let store = env.store();
    let id = env.record(&store, "A", "a", local());
    env.keep_audio(&store, &id, 300);
    fs::remove_file(env.records_dir().join(&id).join("audio.m4a")).unwrap();
    let (txt, _) = env.results("a");

    let report = store.sweep().unwrap();

    assert_eq!(report.missing_audio, vec![id.clone()]);
    let doc = store.read(&id).expect("the record is still there");
    assert_eq!(doc.phrases.len(), 1, "its text is intact");
    assert!(!doc.has_audio_copy);
    assert_eq!(doc.audio_bytes, None, "it now says that it keeps no audio");
    assert!(txt.is_file());
    assert_eq!(store.sizes().unwrap().with_audio, 0);
}

#[test]
fn a_sweep_of_a_store_without_a_records_folder_is_empty() {
    let env = Env::new();
    let store = env.store();
    assert_eq!(store.sweep().unwrap(), Default::default());
}

#[test]
fn only_a_link_record_without_audio_can_fetch_its_sound_again() {
    let env = Env::new();
    let store = env.store();
    let link = env.record(&store, "A", "a", SourceKindOfRecord::Link);
    let file = env.record(&store, "B", "b", local());
    assert_eq!(
        store.link_without_audio(&link).unwrap().as_deref(),
        Some("https://example.com/watch?v=1")
    );
    assert_eq!(store.link_without_audio(&file).unwrap(), None);
    env.keep_audio(&store, &link, 10);
    assert_eq!(store.link_without_audio(&link).unwrap(), None);
    assert!(matches!(store.link_without_audio("nope"), Err(StoreError::NotFound)));
}

#[test]
fn the_sound_copy_is_kept_unless_the_switch_is_off_also_in_an_older_settings_file() {
    use crate::settings::AppSettings;
    assert!(AppSettings::default().keep_record_audio);
    let mut file = serde_json::to_value(AppSettings::default()).unwrap();
    file.as_object_mut().unwrap().remove("keepRecordAudio");
    let older: AppSettings = serde_json::from_value(file).unwrap();
    assert!(older.keep_record_audio, "a file without the field keeps the sound");
    let mut file = serde_json::to_value(AppSettings::default()).unwrap();
    file["keepRecordAudio"] = json!(false);
    let off: AppSettings = serde_json::from_value(file).unwrap();
    assert!(!off.keep_record_audio);
    assert_eq!(serde_json::to_value(&off).unwrap()["keepRecordAudio"], json!(false));
}

#[test]
fn clearing_the_queue_deletes_nothing_and_the_same_file_added_again_opens_the_edited_record() {
    use crate::record_store::{Op, PhraseText};
    let env = Env::new();
    let store = env.store();
    let id = env.record(&store, "row-1", "talk", local());
    env.keep_audio(&store, &id, 500);
    store
        .apply(
            &id,
            0,
            Op::SetTexts {
                texts: vec![PhraseText { phrase_id: 1, text: "Hello, corrected.".to_string() }],
            },
        )
        .unwrap();
    let (txt, vtt) = env.results("talk");
    let before = fs::read(&txt).unwrap();

    // "Remove done" and "Remove all" are the window's own: they reach no store
    // command, so the store sees nothing. The row comes back with a new id:
    let again = store.open_for_item("row-2", 1, Some(&txt)).unwrap();

    assert_eq!(again, Some(id.clone()), "the earlier record, not a new one");
    let doc = store.read(&id).unwrap();
    assert_eq!(doc.revision, 1);
    assert_eq!(doc.phrases[0].text, "Hello, corrected.");
    assert!(env.records_dir().join(&id).join("audio.m4a").is_file());
    assert_eq!(fs::read(&txt).unwrap(), before);
    assert!(vtt.is_file());
    assert_eq!(store.sizes().unwrap().records, 1);
}
