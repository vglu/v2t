//! Card 145: the record store. Real database files in a temporary folder.

use std::sync::atomic::{AtomicUsize, Ordering};
use super::*;
use crate::transcript_cleanup::{RecordCue, RecordCues};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        Env { dir: tempfile::tempdir().unwrap() }
    }

    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn local(&self) -> PathBuf {
        self.dir.path().join("local")
    }

    fn open(&self) -> Result<RecordStore, StoreError> {
        RecordStore::open(&self.data(), &self.local())
    }

    fn store(&self) -> RecordStore {
        self.open().expect("the store opens")
    }

    fn sql(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(db_path(&self.data())).unwrap()
    }

    fn count(&self, table: &str) -> i64 {
        self.sql()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    fn txt(&self, name: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        fs::write(&path, "published text").unwrap();
        path
    }
}

fn speech(start_ms: u64, end_ms: u64, text: &str, speaker: Option<&str>) -> RecordCue {
    RecordCue::Speech {
        start_ms,
        end_ms,
        text: text.to_string(),
        speaker: speaker.map(str::to_string),
    }
}

fn lost(from_ms: u64, to_ms: u64) -> RecordCue {
    RecordCue::Lost {
        from_ms,
        to_ms,
        cue_from_ms: from_ms,
        cue_to_ms: to_ms,
        unrecoverable: false,
    }
}

fn record(item: &str, txt: &Path, cues: Vec<RecordCue>) -> NewRecord {
    NewRecord {
        queue_item_id: item.to_string(),
        track: 1,
        title: "Meeting".to_string(),
        source_kind: SourceKindOfRecord::Local,
        source: "C:/media/meeting.wav".to_string(),
        media_path: None,
        kept_video: None,
        txt: txt.to_path_buf(),
        language: Some("en".to_string()),
        made_by: MadeBy::Local,
        voices_from: VoicesFrom::Source,
        duration_ms: Some(60_000),
        engine: Some("local".to_string()),
        model: Some("base".to_string()),
        provenance_json: None,
        cues: RecordCues { cues },
        words: Vec::new(),
        collapsed: Vec::new(),
        sound: None,
    }
}

fn two_phrases() -> Vec<RecordCue> {
    vec![speech(0, 1_000, "Hello there.", None), speech(1_200, 2_000, "Hi.", None)]
}

#[test]
fn a_record_reads_back_with_phrases_words_and_revision_zero() {
    let env = Env::new();
    let store = env.store();
    let txt = env.txt("a.txt");
    let mut new = record("A", &txt, two_phrases());
    new.words = vec![vec![(0, 400, "Hello".into()), (500, 1_000, "there.".into())], Vec::new()];
    let id = store.create_from_job(new).unwrap();

    let doc = store.read(&id).unwrap();
    assert_eq!(doc.revision, 0);
    assert!(doc.has_times);
    let texts: Vec<_> = doc.phrases.iter().map(|p| (p.start_ms, p.end_ms, p.text.as_str())).collect();
    assert_eq!(
        texts,
        vec![(Some(0), Some(1_000), "Hello there."), (Some(1_200), Some(2_000), "Hi.")]
    );
    assert_eq!(doc.phrases[0].id, 1);
    assert_eq!(doc.phrases[1].id, 2);
    let words: Vec<Option<String>> = env
        .sql()
        .prepare("SELECT words_json FROM recognition_phrases ORDER BY seq")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(words, vec![Some(r#"[[0,400,"Hello"],[500,1000,"there."]]"#.to_string()), None]);
    assert_eq!(store.list("A").unwrap().len(), 1);
    assert!(store.list("B").unwrap().is_empty());
}

#[test]
fn paragraphs_follow_the_speaker_the_pause_the_length_and_a_lost_span() {
    let env = Env::new();
    let store = env.store();
    let cues = vec![
        speech(0, 1_000, "one", Some("Person 1")),
        speech(1_000, 2_000, "two", Some("Person 1")),
        // another speaker
        speech(2_000, 3_000, "three", Some("Person 2")),
        // a pause of 2 s
        speech(5_000, 6_000, "four", Some("Person 2")),
        // longer than 45 s: closed after this phrase
        speech(6_000, 51_000, "five", Some("Person 2")),
        speech(51_000, 52_000, "six", Some("Person 2")),
        // a lost span ends its paragraph
        lost(52_000, 53_000),
        speech(53_000, 54_000, "seven", Some("Person 2")),
    ];
    let id = store.create_from_job(record("A", &env.txt("a.txt"), cues)).unwrap();
    let doc = store.read(&id).unwrap();
    let paragraphs: Vec<Vec<i64>> = doc.paragraphs.iter().map(|p| p.phrase_ids.clone()).collect();
    assert_eq!(paragraphs, vec![vec![1, 2], vec![3], vec![4, 5], vec![6, 7], vec![8]]);
    assert_eq!(doc.paragraphs[0].start_ms, Some(0));
    assert_eq!(doc.paragraphs[0].end_ms, Some(2_000));
    assert_eq!(doc.paragraphs[0].speaker_id, Some(1));
    assert_eq!(doc.paragraphs[1].speaker_id, Some(2));
}

#[test]
fn a_marker_has_no_speaker_and_speech_that_reads_like_one_stays_speech() {
    let env = Env::new();
    let store = env.store();
    let lookalike = "[lost 00:00:01–00:00:02 — ASR loop collapsed]";
    let cues = vec![
        speech(0, 1_000, lookalike, Some("Person 1")),
        lost(1_000, 4_000),
    ];
    let id = store.create_from_job(record("A", &env.txt("a.txt"), cues)).unwrap();
    let doc = store.read(&id).unwrap();

    assert_eq!(doc.phrases[0].kind, "speech");
    assert_eq!(doc.phrases[0].text, lookalike);
    assert_eq!(doc.phrases[0].speaker_id, Some(1));
    assert!(doc.phrases[0].lost.is_none());

    assert_eq!(doc.phrases[1].kind, "lost");
    assert_eq!(doc.phrases[1].speaker_id, None);
    let span = doc.phrases[1].lost.as_ref().unwrap();
    assert_eq!((span.from_ms, span.to_ms, span.unrecoverable), (1_000, 4_000, false));
    assert_eq!(doc.phrases[1].text, crate::timed_transcript::lost_loop_marker(1_000, 4_000));

    // Labels of a decoder are not names; the list counts speakers from 1.
    assert_eq!(doc.speakers.len(), 1);
    assert_eq!((doc.speakers[0].id, doc.speakers[0].ordinal, doc.speakers[0].name.as_deref()), (1, 1, None));
}

#[test]
fn subtitle_voices_are_names_and_their_tags_leave_the_text() {
    let env = Env::new();
    let store = env.store();
    let mut new = record(
        "A",
        &env.txt("a.txt"),
        vec![speech(0, 1_000, "<i>Good morning</i>", Some("Oleg"))],
    );
    new.made_by = MadeBy::Subtitles;
    let id = store.create_from_job(new).unwrap();
    let doc = store.read(&id).unwrap();
    assert_eq!(doc.phrases[0].text, "Good morning");
    assert_eq!(doc.speakers[0].name.as_deref(), Some("Oleg"));
    assert_eq!(env.count("separations"), 1);
    assert_eq!(env.count("separation_turns"), 1);
}

#[test]
fn a_recognition_cannot_be_updated_or_deleted_on_its_own() {
    let env = Env::new();
    let store = env.store();
    store
        .create_from_job(record("A", &env.txt("a.txt"), vec![speech(0, 1_000, "x", Some("P"))]))
        .unwrap();
    let sql = env.sql();
    sql.pragma_update(None, "recursive_triggers", true).unwrap();
    for statement in [
        "UPDATE recognition_phrases SET text = 'changed'",
        "UPDATE recognitions SET kind = 'changed'",
        "UPDATE separations SET method = 'changed'",
        "UPDATE separation_turns SET label = 'changed'",
        "DELETE FROM recognition_phrases",
        "DELETE FROM recognitions",
        "DELETE FROM separations",
        "DELETE FROM separation_turns",
    ] {
        let refused = sql.execute(statement, []).unwrap_err().to_string();
        assert!(refused.contains("immutable"), "{statement}: {refused}");
    }
}

#[test]
fn deleting_a_record_removes_all_its_rows_and_its_folder() {
    let env = Env::new();
    let store = env.store();
    let cues = vec![speech(0, 1_000, "x", Some("P"))];
    let id = store.create_from_job(record("A", &env.txt("a.txt"), cues)).unwrap();
    let other = store.create_from_job(record("B", &env.txt("b.txt"), two_phrases())).unwrap();
    let folder = env.local().join("records").join(&id);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("audio.m4a"), b"sound").unwrap();

    store.delete_record(&id).unwrap();

    assert!(!folder.exists());
    for (table, left) in [
        ("records", 1),
        ("recognitions", 1),
        ("recognition_phrases", 2),
        ("phrases", 2),
        ("speakers", 0),
        ("separations", 0),
        ("separation_turns", 0),
    ] {
        assert_eq!(env.count(table), left, "{table}");
    }
    assert!(store.read(&id).is_err());
    assert!(store.read(&other).is_ok());
}

#[test]
fn a_removed_rows_record_is_opened_again_by_its_text_file() {
    let env = Env::new();
    let store = env.store();
    let txt = env.txt("a.txt");
    let id = store.create_from_job(record("A", &txt, two_phrases())).unwrap();

    // Row B is the same file, reused as "already done": no record of its own.
    assert_eq!(store.open_for_item("B", 1, Some(&txt)).unwrap(), Some(id.clone()));
    assert_eq!(env.count("records"), 1);
    assert_eq!(store.list("B").unwrap()[0].id, id);
    assert!(store.list("A").unwrap().is_empty());
    // Now it is found by the row alone.
    assert_eq!(store.open_for_item("B", 1, None).unwrap(), Some(id));
    assert_eq!(store.open_for_item("C", 1, None).unwrap(), None);
}

#[test]
fn the_newest_record_of_a_row_and_track_wins() {
    let env = Env::new();
    let store = env.store();
    store.create_from_job(record("A", &env.txt("a.txt"), two_phrases())).unwrap();
    let newer = store.create_from_job(record("A", &env.txt("a (2).txt"), two_phrases())).unwrap();
    assert_eq!(store.open_for_item("A", 1, None).unwrap(), Some(newer.clone()));
    assert_eq!(store.list("A").unwrap()[0].id, newer);
    assert_eq!(store.open_for_item("A", 2, None).unwrap(), None);
}

#[test]
fn a_second_record_of_one_text_file_takes_its_path_and_both_stay() {
    let env = Env::new();
    let store = env.store();
    let txt = env.txt("a.txt");
    let first = store.create_from_job(record("A", &txt, two_phrases())).unwrap();
    let second = store.create_from_job(record("A", &txt, two_phrases())).unwrap();

    assert_eq!(env.count("records"), 2);
    let paths: Vec<(String, Option<String>)> = env
        .sql()
        .prepare("SELECT id, txt_path FROM records")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for (id, path) in paths {
        assert_eq!(path.is_some(), id == second, "{id}");
    }
    assert!(store.read(&first).is_ok());
    assert_eq!(store.open_for_item("B", 1, Some(&txt)).unwrap(), Some(second));
}

/// The bytes of a database that the store must not touch.
fn left_as_it_is(env: &Env) -> StoreError {
    let before = fs::read(db_path(&env.data())).unwrap();
    let error = env.open().expect_err("the store stays off");
    assert_eq!(fs::read(db_path(&env.data())).unwrap(), before);
    error
}

#[test]
fn a_database_of_a_newer_build_is_left_untouched() {
    let env = Env::new();
    drop(env.store());
    env.sql().pragma_update(None, "user_version", 99).unwrap();
    assert!(matches!(left_as_it_is(&env), StoreError::Newer { found: 99, .. }));
}

#[test]
fn a_broken_database_is_left_untouched() {
    let env = Env::new();
    fs::create_dir_all(env.data()).unwrap();
    fs::write(db_path(&env.data()), b"this is not a database at all, not even close").unwrap();
    assert!(matches!(left_as_it_is(&env), StoreError::Broken(_)));
}

/// The long work of a record (reading its text file now, encoding the sound in
/// card 150) is done before the database is locked. Seen through the real call:
/// the file changes while the call waits for the lock, and the record still
/// holds what was read before that.
#[test]
fn creating_a_record_prepares_it_before_it_locks_the_database() {
    let env = Env::new();
    let store = env.store();
    let txt = env.txt("a.txt");

    std::thread::scope(|scope| {
        let held = store.conn();
        let creating = scope.spawn(|| store.create_from_job(record("A", &txt, two_phrases())));
        std::thread::sleep(Duration::from_secs(1));
        fs::write(&txt, "changed while the database was locked").unwrap();
        drop(held);
        creating.join().unwrap().unwrap();
    });

    let stored: String = env
        .sql()
        .query_row("SELECT txt_sha256 FROM records", [], |r| r.get(0))
        .unwrap();
    fs::write(&txt, "published text").unwrap();
    assert_eq!(stored, crate::timed_transcript::sha256_file_hex(&txt).unwrap());
}

#[test]
fn a_record_can_be_read_while_another_is_being_prepared() {
    let env = Env::new();
    let store = env.store();
    let id = store.create_from_job(record("A", &env.txt("a.txt"), two_phrases())).unwrap();
    let draft = Draft::prepare(record("B", &env.txt("b.txt"), two_phrases()));

    assert!(store.read(&id).is_ok());
    store.commit(draft).unwrap();
}

#[test]
fn opening_the_records_touches_no_database_until_they_are_used() {
    let env = Env::new();
    let records = Records::open(&env.data(), &env.local());
    assert!(!db_path(&env.data()).exists(), "the check of the database belongs off the main thread");
    assert!(records.store().is_ok());
    assert!(db_path(&env.data()).exists());
}

struct Quiet;

impl crate::progress::ProgressSink for Quiet {
    fn emit(&self, _: crate::progress::JobEvent) {}
}

/// A save that waits for the database must not stop the other work of the runtime.
#[test]
fn saving_a_record_does_not_stall_the_async_runtime() {
    let env = Env::new();
    let records = std::sync::Arc::new(Records::open(&env.data(), &env.local()));
    assert!(records.store().is_ok());
    let txt = env.txt("a.txt");
    let other = env.sql();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();

    let ticks = std::sync::Arc::new(AtomicUsize::new(0));
    let counted = ticks.clone();
    runtime.spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(10)).await;
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });
    let saving = runtime.spawn(async move {
        let sink: crate::progress::SinkHandle = std::sync::Arc::new(Quiet);
        records.save_from_job(&sink, "job", record("A", &txt, two_phrases()));
    });
    std::thread::sleep(Duration::from_millis(200));
    let before = ticks.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(500));
    let during = ticks.load(Ordering::SeqCst) - before;
    other.execute_batch("COMMIT").unwrap();
    runtime.block_on(saving).unwrap();

    assert!(during > 5, "the runtime made {during} steps while the save waited");
    assert_eq!(env.count("records"), 1);
}

#[test]
fn a_record_without_phrases_is_refused() {
    let env = Env::new();
    let store = env.store();
    assert!(store.create_from_job(record("A", &env.txt("a.txt"), Vec::new())).is_err());
    assert_eq!(env.count("records"), 0);
}

/// Card 145 asks for the size of one hour: 1200 phrases of 8 words with times.
#[test]
fn size_of_an_hour_of_speech() {
    let env = Env::new();
    let store = env.store();
    let mut cues = Vec::new();
    let mut words = Vec::new();
    for i in 0..1_200u64 {
        let start = i * 3_000;
        let text: Vec<String> = (0..8).map(|w| format!("word{}", (i * 8 + w) % 4_000)).collect();
        words.push(
            text.iter()
                .enumerate()
                .map(|(w, t)| (start + w as u64 * 300, start + w as u64 * 300 + 250, t.clone()))
                .collect(),
        );
        cues.push(speech(start, start + 2_600, &text.join(" "), None));
    }
    let mut new = record("A", &env.txt("a.txt"), cues);
    new.words = words;
    store.create_from_job(new).unwrap();
    drop(store);
    let sql = env.sql();
    sql.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;").unwrap();
    drop(sql);
    let bytes = fs::metadata(db_path(&env.data())).unwrap().len();
    println!("records db with one hour: {bytes} bytes");
    assert!(bytes < 2_000_000, "{bytes}");
}

#[test]
fn the_record_of_the_rows_text_file_wins_over_the_rows_older_record() {
    let env = Env::new();
    let store = env.store();
    let txt = env.txt("a.txt");
    let first = store.create_from_job(record("A", &txt, two_phrases())).unwrap();
    // Another row wrote the same file again: it shows the second record's text.
    let second = store.create_from_job(record("B", &txt, two_phrases())).unwrap();

    assert_eq!(store.open_for_item("B", 1, Some(&txt)).unwrap(), Some(second.clone()));
    assert_eq!(store.open_for_item("A", 1, Some(&txt)).unwrap(), Some(second.clone()));
    assert_eq!(env.count("records"), 2);
    // Without a file the row still finds what it has.
    assert_eq!(store.open_for_item("A", 1, None).unwrap(), Some(second));
    assert!(store.read(&first).is_ok());
}

/// A database of some other program (or a damaged install) under our name.
fn foreign_database(env: &Env, user_version: i64) {
    fs::create_dir_all(env.data()).unwrap();
    let sql = env.sql();
    sql.execute_batch("CREATE TABLE notes (body TEXT); INSERT INTO notes VALUES ('mine');")
        .unwrap();
    sql.pragma_update(None, "user_version", user_version).unwrap();
}

#[test]
fn a_foreign_database_is_left_untouched() {
    for user_version in [0, 1] {
        let env = Env::new();
        foreign_database(&env, user_version);
        let error = left_as_it_is(&env).to_string();
        assert!(error.contains("not a records database"), "{user_version}: {error}");
    }
}

#[test]
fn a_database_that_is_only_busy_is_not_called_damaged() {
    let env = Env::new();
    drop(env.store());
    let holder = env.sql();
    holder
        .execute_batch(
            "PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE;
             CREATE TABLE held (x); COMMIT;",
        )
        .unwrap();

    let error = env.open().expect_err("locked by another process").to_string();

    assert!(!error.contains("damaged"), "{error}");
}

/// Card 146: what "Copy text" puts on the clipboard.
#[test]
fn clipboard_text_is_the_paragraphs_with_speakers_and_stamps_only_when_asked() {
    let env = Env::new();
    let store = env.store();
    let cues = vec![
        speech(0, 1_000, "one", Some("Person 1")),
        speech(1_000, 2_000, "two", Some("Person 1")),
        lost(2_000, 4_000),
        speech(3_723_900, 3_724_000, "three", Some("Person 2")),
    ];
    let id = store.create_from_job(record("A", &env.txt("a.txt"), cues)).unwrap();
    // The window's words stand for the lost span and for a speaker without a name.
    let lost_words = "[Not recognised: {from}-{to}]";
    let line = "[Not recognised: 00:00:02-00:00:04]";

    assert_eq!(
        store.clipboard_text(&id, false, "Speaker {n}", lost_words).unwrap(),
        format!("Speaker 1: one two\n{line}\n\nSpeaker 2: three")
    );
    assert_eq!(
        store.clipboard_text(&id, true, "{n}. Говорящий", lost_words).unwrap(),
        format!("[00:00:00] 1. Говорящий: one two\n{line}\n\n[01:02:03] 2. Говорящий: three")
    );
}

#[test]
fn clipboard_text_of_a_record_without_speakers_has_no_labels_and_uses_names_where_given() {
    let env = Env::new();
    let store = env.store();
    let id = store
        .create_from_job(record("A", &env.txt("a.txt"), two_phrases()))
        .unwrap();
    assert_eq!(store.clipboard_text(&id, false, "Speaker {n}", "").unwrap(), "Hello there. Hi.");

    let mut named = record("B", &env.txt("b.txt"), vec![speech(0, 1_000, "Morning", Some("Oleg"))]);
    named.made_by = MadeBy::Subtitles;
    let id = store.create_from_job(named).unwrap();
    assert_eq!(store.clipboard_text(&id, false, "Speaker {n}", "").unwrap(), "Oleg: Morning");
    assert_eq!(
        store.clipboard_text("no-such", false, "Speaker {n}", ""),
        Err(StoreError::NotFound)
    );
}

// --- Card 154: editing the text, undo and redo. ---

fn set_texts(texts: &[(i64, &str)]) -> Op {
    Op::SetTexts {
        texts: texts
            .iter()
            .map(|(phrase_id, text)| PhraseText { phrase_id: *phrase_id, text: text.to_string() })
            .collect(),
    }
}

fn three_phrases() -> Vec<RecordCue> {
    vec![
        speech(0, 1_000, "Helo there.", None),
        speech(1_200, 2_000, "How are you?", None),
        speech(2_100, 3_000, "Fine.", None),
    ]
}

fn texts(doc: &RecordDoc) -> Vec<&str> {
    doc.phrases.iter().map(|p| p.text.as_str()).collect()
}

fn times(doc: &RecordDoc) -> Vec<(Option<u64>, Option<u64>)> {
    doc.phrases.iter().map(|p| (p.start_ms, p.end_ms)).collect()
}

/// Every file under `dir` with its bytes, but not the database.
fn files_of(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let mut left = vec![dir.to_path_buf()];
    while let Some(folder) = left.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                left.push(path);
            } else if !path.to_string_lossy().contains("v2t-records.db") {
                out.insert(path.clone(), fs::read(path).unwrap());
            }
        }
    }
    out
}

fn edited(env: &Env, store: &RecordStore, cues: Vec<RecordCue>) -> String {
    store.create_from_job(record("A", &env.txt("a.txt"), cues)).unwrap()
}

#[test]
fn an_edit_keeps_the_times_survives_a_new_store_and_writes_no_file() {
    let env = Env::new();
    let store = env.store();
    let id = edited(&env, &store, three_phrases());
    let audio = env.dir.path().join("made.m4a");
    fs::write(&audio, b"sound").unwrap();
    store.attach_audio(&id, &audio).unwrap();
    let before = store.read(&id).unwrap();
    assert!(!before.can_undo && !before.can_redo);
    let files = files_of(env.dir.path());

    assert_eq!(store.apply(&id, 0, set_texts(&[(1, "Hello there.")])), Ok(1));
    drop(store);
    let after = env.store().read(&id).unwrap();

    assert_eq!(texts(&after), vec!["Hello there.", "How are you?", "Fine."]);
    assert_eq!(times(&after), times(&before));
    assert_eq!(after.revision, 1);
    assert!(after.can_undo && !after.can_redo);
    assert_eq!(files_of(env.dir.path()), files);
}

#[test]
fn undo_returns_the_original_and_a_new_edit_drops_what_could_be_redone() {
    let env = Env::new();
    let store = env.store();
    let id = edited(&env, &store, three_phrases());
    let original = store.read(&id).unwrap();
    store.apply(&id, 0, set_texts(&[(1, "Hello there.")])).unwrap();
    store.apply(&id, 1, set_texts(&[(2, "How are we?"), (3, "Good.")])).unwrap();
    store.apply(&id, 2, set_texts(&[(1, "Hello, there.")])).unwrap();

    // Undo and redo change the revision too.
    assert_eq!(store.undo(&id), Ok(4));
    assert_eq!(store.undo(&id), Ok(5));
    assert_eq!(store.undo(&id), Ok(6));
    let back = store.read(&id).unwrap();
    assert_eq!(back.phrases, original.phrases);
    assert!(!back.can_undo && back.can_redo);
    // Nothing left to undo: nothing changes.
    assert_eq!(store.undo(&id), Ok(6));

    assert_eq!(store.redo(&id), Ok(7));
    assert_eq!(store.read(&id).unwrap().phrases[0].text, "Hello there.");
    store.apply(&id, 7, set_texts(&[(3, "Well.")])).unwrap();
    let doc = store.read(&id).unwrap();
    assert!(doc.can_undo && !doc.can_redo);
    assert_eq!(store.redo(&id), Ok(8));
    assert_eq!(env.count("ops"), 2);
}

#[test]
fn an_edit_on_a_stale_revision_is_refused_and_changes_nothing() {
    let env = Env::new();
    let store = env.store();
    let id = edited(&env, &store, three_phrases());
    store.apply(&id, 0, set_texts(&[(1, "Hello there.")])).unwrap();
    let before = store.read(&id).unwrap();

    let refused = store.apply(&id, 0, set_texts(&[(2, "Lost.")])).unwrap_err();

    assert_eq!(refused, StoreError::Conflict);
    assert!(refused.to_string().starts_with("record-revision-conflict"));
    assert_eq!(store.read(&id).unwrap(), before);
    assert_eq!(env.count("ops"), 1);
}

#[test]
fn undo_redo_undo_gives_the_same_document_and_the_log_does_not_grow() {
    let env = Env::new();
    let store = env.store();
    let id = edited(&env, &store, three_phrases());
    store.apply(&id, 0, set_texts(&[(1, "Hello there.")])).unwrap();
    store.undo(&id).unwrap();
    let first = store.read(&id).unwrap();
    store.redo(&id).unwrap();
    store.undo(&id).unwrap();
    let again = store.read(&id).unwrap();

    assert_eq!(again.phrases, first.phrases);
    assert_eq!(env.count("ops"), 1);
    // The stack outlives the process.
    drop(store);
    let store = env.store();
    store.redo(&id).unwrap();
    assert_eq!(store.read(&id).unwrap().phrases[0].text, "Hello there.");
}

#[test]
fn an_edit_that_changes_nothing_is_not_logged_and_a_wrong_one_is_refused() {
    let env = Env::new();
    let store = env.store();
    let mut cues = three_phrases();
    cues.push(lost(3_000, 4_000));
    let id = edited(&env, &store, cues);
    let before = store.read(&id).unwrap();

    assert_eq!(store.apply(&id, 0, set_texts(&[(1, "Helo there.")])), Ok(0));
    for op in [
        set_texts(&[(99, "x")]),
        // A span that was not recognised is data.
        set_texts(&[(4, "x")]),
        // All or nothing.
        set_texts(&[(1, "Changed."), (99, "x")]),
        Op::JoinPhrases { a: 1, b: 3 },
        Op::JoinPhrases { a: 3, b: 4 },
        Op::SplitPhrase { phrase_id: 1, at_char: 0 },
        Op::SplitPhrase { phrase_id: 1, at_char: 100 },
        Op::SplitPhrase { phrase_id: 4, at_char: 1 },
    ] {
        assert!(matches!(store.apply(&id, 0, op), Err(StoreError::Invalid(_))));
    }
    assert_eq!(store.read(&id).unwrap(), before);
    assert_eq!(env.count("ops"), 0);
    assert_eq!(store.apply("nothing", 0, set_texts(&[(1, "x")])), Err(StoreError::NotFound));
    assert_eq!(store.undo("nothing"), Err(StoreError::NotFound));
}

#[test]
fn a_split_takes_the_word_time_only_while_the_phrase_is_as_recognised() {
    let env = Env::new();
    let store = env.store();
    let mut new = record(
        "A",
        &env.txt("a.txt"),
        vec![speech(0, 2_000, "Hello there.", None), speech(3_000, 4_000, "abcd efgh", None)],
    );
    new.words = vec![vec![(0, 400, "Hello".into()), (900, 2_000, "there.".into())], Vec::new()];
    let id = store.create_from_job(new).unwrap();
    let before = store.read(&id).unwrap();

    // By words: the second part starts where its first word does.
    store.apply(&id, 0, Op::SplitPhrase { phrase_id: 1, at_char: 6 }).unwrap();
    let split = store.read(&id).unwrap();
    assert_eq!(texts(&split), vec!["Hello", "there.", "abcd efgh"]);
    assert_eq!(times(&split)[..2], [(Some(0), Some(900)), (Some(900), Some(2_000))]);
    assert_eq!(split.phrases[1].id, 3);

    // No words: by the share of the characters, and marked.
    store.apply(&id, 1, Op::SplitPhrase { phrase_id: 2, at_char: 4 }).unwrap();
    let halves = store.read(&id).unwrap();
    assert_eq!(texts(&halves)[2..], ["abcd", "efgh"]);
    assert_eq!(times(&halves)[2..], [(Some(3_000), Some(3_500)), (Some(3_500), Some(4_000))]);
    let approx: i64 = env
        .sql()
        .query_row("SELECT SUM(time_approx) FROM phrases", [], |r| r.get(0))
        .unwrap();
    assert_eq!(approx, 2);

    store.undo(&id).unwrap();
    store.undo(&id).unwrap();
    assert_eq!(store.read(&id).unwrap().phrases, before.phrases);
    store.redo(&id).unwrap();
    assert_eq!(store.read(&id).unwrap().phrases, split.phrases);
    // A number once given is not given to another phrase.
    let revision = store.read(&id).unwrap().revision;
    store.apply(&id, revision, Op::SplitPhrase { phrase_id: 2, at_char: 2 }).unwrap();
    assert!(store.read(&id).unwrap().phrases.iter().all(|p| p.id != 4));

}

#[test]
fn a_split_of_an_edited_phrase_goes_by_the_characters() {
    let env = Env::new();
    let store = env.store();
    let mut new = record("A", &env.txt("a.txt"), vec![speech(0, 1_200, "Helo there.", None)]);
    new.words = vec![vec![(0, 400, "Helo".into()), (900, 1_200, "there.".into())]];
    let id = store.create_from_job(new).unwrap();
    store.apply(&id, 0, set_texts(&[(1, "Hello there.")])).unwrap();

    store.apply(&id, 1, Op::SplitPhrase { phrase_id: 1, at_char: 6 }).unwrap();

    let doc = store.read(&id).unwrap();
    // 5 of the 11 letters stand before the place.
    assert_eq!(times(&doc), vec![(Some(0), Some(545)), (Some(545), Some(1_200))]);
}

#[test]
fn joined_neighbours_are_one_phrase_until_undone() {
    let env = Env::new();
    let store = env.store();
    let id = edited(&env, &store, three_phrases());
    let before = store.read(&id).unwrap();

    store.apply(&id, 0, Op::JoinPhrases { a: 1, b: 2 }).unwrap();
    let joined = store.read(&id).unwrap();
    assert_eq!(texts(&joined), vec!["Helo there. How are you?", "Fine."]);
    assert_eq!(times(&joined)[0], (Some(0), Some(2_000)));
    let sources: String = env
        .sql()
        .query_row("SELECT sources FROM phrases WHERE id = 1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(sources.matches('[').count(), 3);

    store.undo(&id).unwrap();
    assert_eq!(store.read(&id).unwrap().phrases, before.phrases);
}

#[test]
fn an_emptied_phrase_leaves_no_hole_in_the_copied_text() {
    let env = Env::new();
    let store = env.store();
    let id = edited(&env, &store, three_phrases());
    store.apply(&id, 0, set_texts(&[(2, "")])).unwrap();

    assert_eq!(store.clipboard_text(&id, false, "Speaker {n}", "lost").unwrap(), "Helo there. Fine.");
}

// --- Card 157: names of speakers, merging and moving. ---

/// `(id, name, ordinal)` of every speaker, as the database holds them.
fn speaker_rows(env: &Env) -> Vec<(i64, Option<String>, i64)> {
    env.sql()
        .prepare("SELECT id, name, ordinal FROM speakers ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// `(speaker_id, speaker_manual)` of every phrase, in the order of the document.
fn phrase_speakers(env: &Env) -> Vec<(Option<i64>, bool)> {
    env.sql()
        .prepare("SELECT speaker_id, speaker_manual FROM phrases ORDER BY ord, id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// Six phrases that alternate between two voices, then a third one.
fn voices() -> Vec<RecordCue> {
    vec![
        speech(0, 1_000, "one", Some("Person 1")),
        speech(1_000, 2_000, "two", Some("Person 2")),
        speech(2_000, 3_000, "three", Some("Person 1")),
        speech(3_000, 4_000, "four", Some("Person 2")),
        speech(4_000, 5_000, "five", Some("Person 1")),
        speech(5_000, 6_000, "six", Some("Person 3")),
    ]
}

fn rename(speaker_id: i64, name: Option<&str>) -> Op {
    Op::RenameSpeaker { speaker_id, name: name.map(str::to_string) }
}

#[test]
fn a_rename_changes_one_row_shows_everywhere_and_is_taken_back_by_one_undo() {
    let env = Env::new();
    let store = env.store();
    let id = edited(&env, &store, voices());
    let rows = speaker_rows(&env);
    let phrases = store.read(&id).unwrap().phrases;

    assert_eq!(store.apply(&id, 0, rename(2, Some("  Oleg "))), Ok(1));

    let after = speaker_rows(&env);
    assert_eq!(after[1], (2, Some("Oleg".to_string()), 2));
    assert_eq!([&after[0], &after[2]], [&rows[0], &rows[2]]);
    assert_eq!(store.read(&id).unwrap().phrases, phrases);
    assert_eq!(
        store.clipboard_text(&id, false, "Speaker {n}", "").unwrap(),
        "Speaker 1: one\n\nOleg: two\n\nSpeaker 1: three\n\nOleg: four\n\nSpeaker 1: five\n\nSpeaker 3: six"
    );

    // Nothing to change: not logged. An empty name is the number again.
    assert_eq!(store.apply(&id, 1, rename(2, Some("Oleg"))), Ok(1));
    assert_eq!(store.apply(&id, 1, rename(2, Some("   "))), Ok(2));
    assert_eq!(speaker_rows(&env), rows);
    assert_eq!(env.count("ops"), 2);

    store.undo(&id).unwrap();
    assert_eq!(speaker_rows(&env)[1].1.as_deref(), Some("Oleg"));
    store.undo(&id).unwrap();
    assert_eq!(speaker_rows(&env), rows);

    // A speaker that is not there, a name too long.
    assert!(matches!(store.apply(&id, 4, rename(9, Some("x"))), Err(StoreError::Invalid(_))));
    assert!(matches!(
        store.apply(&id, 4, rename(1, Some(&"x".repeat(200)))),
        Err(StoreError::Invalid(_))
    ));
}

#[test]
fn a_merge_moves_every_phrase_drops_the_second_speaker_and_one_undo_returns_both() {
    let env = Env::new();
    let store = env.store();
    let id = edited(&env, &store, voices());
    let rows = speaker_rows(&env);
    let before = store.read(&id).unwrap();
    let before_rows = phrase_speakers(&env);

    store.apply(&id, 0, Op::MergeSpeakers { from: 2, into: 1 }).unwrap();

    let merged = store.read(&id).unwrap();
    assert_eq!(merged.speakers.iter().map(|s| s.id).collect::<Vec<_>>(), vec![1, 3]);
    let speakers: Vec<_> = merged.phrases.iter().map(|p| p.speaker_id).collect();
    assert_eq!(speakers, vec![Some(1), Some(1), Some(1), Some(1), Some(1), Some(3)]);
    // One voice now: one paragraph for the first five phrases.
    assert_eq!(merged.paragraphs.len(), 2);

    store.undo(&id).unwrap();
    assert_eq!(speaker_rows(&env), rows);
    assert_eq!(phrase_speakers(&env), before_rows);
    assert_eq!(store.read(&id).unwrap().phrases, before.phrases);
    store.redo(&id).unwrap();
    assert_eq!(store.read(&id).unwrap().speakers.len(), 2);
    assert_eq!(env.count("ops"), 1);

    for op in [
        Op::MergeSpeakers { from: 1, into: 1 },
        Op::MergeSpeakers { from: 9, into: 1 },
        Op::MergeSpeakers { from: 1, into: 9 },
    ] {
        assert!(matches!(store.apply(&id, 3, op), Err(StoreError::Invalid(_))));
    }
}

#[test]
fn moving_three_paragraphs_to_a_new_speaker_gives_it_a_new_number_and_leaves_the_rest() {
    let env = Env::new();
    let store = env.store();
    let id = edited(&env, &store, voices());
    let rows = speaker_rows(&env);
    let before = phrase_speakers(&env);

    store
        .apply(&id, 0, Op::AssignSpeaker { phrases: vec![1, 3, 5], to: AssignTarget::New })
        .unwrap();

    let after = speaker_rows(&env);
    assert_eq!(after.len(), 4);
    assert_eq!(after[..3], rows[..]);
    assert_eq!(after[3], (4, None, 4));
    let moved = phrase_speakers(&env);
    assert_eq!(
        moved,
        vec![(Some(4), true), before[1], (Some(4), true), before[3], (Some(4), true), before[5]]
    );

    store.undo(&id).unwrap();
    assert_eq!(speaker_rows(&env), rows);
    assert_eq!(phrase_speakers(&env), before);
    // A number once given to a speaker is not given to another one.
    store
        .apply(&id, 2, Op::AssignSpeaker { phrases: vec![2], to: AssignTarget::New })
        .unwrap();
    assert_eq!(speaker_rows(&env)[3], (5, None, 4));
}

#[test]
fn a_phrase_is_given_to_an_existing_speaker_by_hand_and_only_a_speech_may_be() {
    let env = Env::new();
    let store = env.store();
    let mut cues = voices();
    cues.push(lost(6_000, 7_000));
    let id = edited(&env, &store, cues);
    let before = phrase_speakers(&env);

    store
        .apply(&id, 0, Op::AssignSpeaker { phrases: vec![2, 4], to: AssignTarget::Existing { speaker_id: 3 } })
        .unwrap();
    assert_eq!(
        phrase_speakers(&env)[..6],
        [before[0], (Some(3), true), before[2], (Some(3), true), before[4], before[5]]
    );
    store.undo(&id).unwrap();
    assert_eq!(phrase_speakers(&env), before);

    for op in [
        Op::AssignSpeaker { phrases: vec![7], to: AssignTarget::New },
        Op::AssignSpeaker { phrases: vec![99], to: AssignTarget::New },
        Op::AssignSpeaker { phrases: vec![1], to: AssignTarget::Existing { speaker_id: 9 } },
        Op::AssignSpeaker { phrases: Vec::new(), to: AssignTarget::New },
    ] {
        assert!(matches!(store.apply(&id, 2, op), Err(StoreError::Invalid(_))));
    }
    assert_eq!(phrase_speakers(&env), before);
    assert_eq!(speaker_rows(&env).len(), 3);
}

#[test]
fn sixty_splits_of_one_place_keep_every_phrase_in_its_order_with_its_own_number() {
    let env = Env::new();
    let store = env.store();
    let chunks: Vec<String> = (0..61).map(|n| format!("w{n:02}")).collect();
    let id = edited(&env, &store, vec![speech(0, 61_000, &chunks.join(" "), None), speech(70_000, 71_000, "tail", None)]);

    for done in 0..60 {
        // The first phrase gives its last word to the place just after it.
        let kept = 60 - done;
        let at_char = chunks[..kept].join(" ").chars().count() + 1;
        store
            .apply(&id, done as i64, Op::SplitPhrase { phrase_id: 1, at_char })
            .unwrap();
    }

    let doc = store.read(&id).unwrap();
    let mut expected: Vec<&str> = chunks.iter().map(String::as_str).collect();
    expected.push("tail");
    assert_eq!(texts(&doc), expected);
    let ords: Vec<f64> = env
        .sql()
        .prepare("SELECT ord FROM phrases ORDER BY ord, id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(ords.windows(2).all(|w| w[0] < w[1]), "{ords:?}");
    // The whole run is taken back, and the old numbers come with it.
    for _ in 0..60 {
        store.undo(&id).unwrap();
    }
    assert_eq!(texts(&store.read(&id).unwrap()), vec![chunks.join(" ").as_str(), "tail"]);
    assert_eq!(env.count("phrases"), 2);
}

#[test]
fn a_split_in_the_middle_of_a_word_or_by_an_empty_word_does_not_take_the_wrong_word_time() {
    let env = Env::new();
    let store = env.store();
    let mut new = record(
        "A",
        &env.txt("a.txt"),
        vec![speech(0, 2_000, "Hello there.", None), speech(3_000, 5_000, "Hello there.", None)],
    );
    new.words = vec![
        vec![(0, 400, "Hello".into()), (900, 2_000, "there.".into())],
        // A word of no letters stands between the two.
        vec![(3_000, 3_400, "Hello".into()), (3_450, 3_450, "".into()), (3_900, 5_000, "there.".into())],
    ];
    let id = store.create_from_job(new).unwrap();

    // Inside "Hello": no word starts there.
    store.apply(&id, 0, Op::SplitPhrase { phrase_id: 1, at_char: 3 }).unwrap();
    let doc = store.read(&id).unwrap();
    assert_eq!(texts(&doc)[..2], ["Hel", "lo there."]);
    assert_ne!(doc.phrases[0].end_ms, Some(900));
    let approx: Vec<bool> = env
        .sql()
        .prepare("SELECT time_approx FROM phrases ORDER BY ord, id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(approx, vec![true, true, false]);

    // After "Hello": the next word with letters starts the second part.
    store.apply(&id, 1, Op::SplitPhrase { phrase_id: 2, at_char: 6 }).unwrap();
    let doc = store.read(&id).unwrap();
    assert_eq!(texts(&doc)[2..], ["Hello", "there."]);
    assert_eq!(times(&doc)[2..], [(Some(3_000), Some(3_900)), (Some(3_900), Some(5_000))]);
}

// --- Card 155: find and replace in all the phrases. ---

fn replace_all(find: &str, replace: &str, case_sensitive: bool, whole_word: bool) -> Op {
    Op::ReplaceAll {
        find: find.to_string(),
        replace: replace.to_string(),
        case_sensitive,
        whole_word,
    }
}

/// 40 phrases that name "Oleg", one that does not, and a span that was not recognised.
fn phrases_with_a_name() -> Vec<RecordCue> {
    let mut cues: Vec<RecordCue> = (0..40)
        .map(|i| speech(i * 1_000, i * 1_000 + 900, &format!("Said Olge number {i}, then Olge left."), None))
        .collect();
    cues.push(speech(40_000, 40_900, "Nobody else.", None));
    cues.push(lost(41_000, 42_000));
    cues
}

#[test]
fn replace_all_on_40_phrases_is_one_revision_one_snapshot_and_one_undo() {
    let env = Env::new();
    let store = env.store();
    let id = edited(&env, &store, phrases_with_a_name());
    let original = store.read(&id).unwrap();

    assert_eq!(store.apply(&id, 0, replace_all("olge", "Oleg", false, true)), Ok(1));
    let doc = store.read(&id).unwrap();
    assert_eq!(doc.revision, 1);
    assert_eq!(doc.phrases[0].text, "Said Oleg number 0, then Oleg left.");
    assert_eq!(doc.phrases[39].text, "Said Oleg number 39, then Oleg left.");
    assert_eq!(doc.phrases[40].text, "Nobody else.");
    assert_eq!(times(&doc), times(&original));
    // One row in the log, whatever the number of phrases.
    assert_eq!(env.count("ops"), 1);
    let (kind, forward, inverse): (String, String, String) = env
        .sql()
        .query_row("SELECT kind, forward_json, inverse_json FROM ops", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert_eq!(kind, "replaceAll");
    // The snapshot before holds the old texts of the 40 phrases and no others.
    assert_eq!(inverse.matches("Olge").count(), 80);
    assert_eq!(forward.matches("Oleg").count(), 80);
    assert!(inverse.contains("Said Olge number 17, then Olge left."));

    // One undo takes all of it back, one redo does all again.
    assert_eq!(store.undo(&id), Ok(2));
    assert_eq!(store.read(&id).unwrap().phrases, original.phrases);
    assert_eq!(store.redo(&id), Ok(3));
    assert_eq!(store.read(&id).unwrap().phrases[17].text, "Said Oleg number 17, then Oleg left.");
}

#[test]
fn replace_all_that_finds_nothing_is_not_logged_and_does_not_touch_a_lost_span() {
    let env = Env::new();
    let store = env.store();
    let id = edited(&env, &store, phrases_with_a_name());
    let before = store.read(&id).unwrap();

    assert_eq!(store.apply(&id, 0, replace_all("", "x", false, false)), Ok(0));
    assert_eq!(store.apply(&id, 0, replace_all("zebra", "x", false, false)), Ok(0));
    // Same text in and out: nothing changes either.
    assert_eq!(store.apply(&id, 0, replace_all("olge", "Olge", false, false)), Ok(0));
    assert_eq!(store.apply(&id, 0, replace_all("Olge", "Olge", true, false)), Ok(0));
    assert_eq!(env.count("ops"), 0);
    assert_eq!(store.read(&id).unwrap(), before);

    // A span that was not recognised is data: a search that takes every "e"
    // leaves it as it is.
    assert_eq!(store.apply(&id, 0, replace_all("e", "E", false, false)), Ok(1));
    let doc = store.read(&id).unwrap();
    assert_eq!(doc.phrases[41], before.phrases[41]);
    assert_eq!(doc.phrases[40].text, "Nobody ElsE.");
}

#[test]
fn replace_all_after_a_stale_revision_is_refused_and_a_new_edit_ends_redo() {
    let env = Env::new();
    let store = env.store();
    let id = edited(&env, &store, three_phrases());
    store.apply(&id, 0, set_texts(&[(1, "Hello there.")])).unwrap();
    assert_eq!(
        store.apply(&id, 0, replace_all("Fine", "Good", false, true)),
        Err(StoreError::Conflict)
    );
    store.undo(&id).unwrap();
    store.apply(&id, 2, replace_all("fine", "Good", false, true)).unwrap();
    let doc = store.read(&id).unwrap();
    assert!(doc.can_undo && !doc.can_redo);
    assert_eq!(texts(&doc)[2], "Good.");
}

#[test]
fn replace_all_comes_from_the_window_as_json() {
    let op: Op = serde_json::from_str(
        r#"{"kind":"replaceAll","find":"a","replace":"b","caseSensitive":true,"wholeWord":false}"#,
    )
    .unwrap();
    assert_eq!(op, replace_all("a", "b", true, false));
}
