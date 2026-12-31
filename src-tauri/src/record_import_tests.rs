//! Card 148: a text made before 3.0 gets a record on its first opening. Each
//! test asks the way the window does, through `record_for_item`.

use super::*;
use crate::record_store::{db_path, RecordDoc};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;

const TEXT: &str = "Fish & chips <now> please and bring salt, vinegar, lemon, bread, butter, napkins, plates, forks, knives, glasses and water";
const TXT: &str = "Good morning to everyone here.\nWe start with the budget.\n";
const VTT: &str = "WEBVTT\n\n\
    00:00:01.000 --> 00:00:03.500\n<v Anna>Good morning to everyone here.</v>\n\n\
    00:00:04.000 --> 00:00:06.000\n<v Oleh>We start with the budget.</v>\n";

struct Env {
    dir: tempfile::TempDir,
    records: Arc<Records>,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let records = Arc::new(Records::open(
            &dir.path().join("data"),
            &dir.path().join("local"),
        ));
        fs::create_dir(dir.path().join("out")).unwrap();
        Env { dir, records }
    }

    fn file(&self, name: &str, text: &str) -> String {
        let path = self.dir.path().join("out").join(name);
        fs::write(&path, text).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn path(&self, name: &str) -> String {
        let path = self.dir.path().join("out").join(name);
        path.to_string_lossy().into_owned()
    }

    async fn ask_with(&self, row: Value, path: &str, ffprobe: Option<PathBuf>) -> Option<String> {
        let ask = Ask {
            item_id: row["id"].as_str().unwrap().to_string(),
            track: 1,
            path: Some(path.to_string()),
            results: Some(self.path("")),
            row: Some(row),
        };
        record_for_item(self.records.clone(), ask, ffprobe)
            .await
            .expect("the record is looked up")
    }

    async fn ask(&self, row: Value, path: &str) -> Option<String> {
        self.ask_with(row, path, ffprobe()).await
    }

    fn read(&self, id: &str) -> RecordDoc {
        self.records.store().unwrap().read(id).unwrap()
    }

    fn copied(&self, id: &str) -> String {
        let store = self.records.store().unwrap();
        store
            .clipboard_text(id, false, "Speaker {n}", "lost")
            .unwrap()
    }

    fn column<T: rusqlite::types::FromSql>(&self, sql: &str) -> Vec<T> {
        let conn = rusqlite::Connection::open(db_path(&self.dir.path().join("data"))).unwrap();
        let mut statement = conn.prepare(sql).unwrap();
        let rows = statement.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    fn count(&self, table: &str) -> i64 {
        self.records.store().unwrap();
        self.column(&format!("SELECT COUNT(*) FROM {table}"))[0]
    }

    /// Every file of the results folder with its bytes.
    fn results(&self) -> BTreeMap<String, Vec<u8>> {
        fs::read_dir(self.dir.path().join("out"))
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let name = entry.file_name().to_string_lossy().into_owned();
                (name, fs::read(entry.path()).unwrap())
            })
            .collect()
    }
}

fn row(id: &str, source: &str, txt: &str) -> Value {
    json!({
        "id": id,
        "kind": "file",
        "source": source,
        "displayLabel": "meeting.wav",
        "language": "en",
        "transcriptPath": txt,
    })
}

fn ffprobe() -> Option<PathBuf> {
    which::which("ffprobe").ok()
}

/// One second of silence, PCM 16-bit mono 8 kHz.
fn wav() -> Vec<u8> {
    let data = 16_000u32;
    let mut out = Vec::new();
    out.extend(b"RIFF");
    out.extend((36 + data).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(8_000u32.to_le_bytes());
    out.extend(16_000u32.to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(data.to_le_bytes());
    out.resize(out.len() + data as usize, 0);
    out
}

#[tokio::test]
async fn a_text_with_its_vtt_gets_times_and_two_named_speakers() {
    let env = Env::new();
    let txt = env.file("a.txt", TXT);
    env.file("a.vtt", VTT);

    let id = env
        .ask(row("A", "C:/gone/meeting.wav", &txt), &txt)
        .await
        .unwrap();

    let doc = env.read(&id);
    assert!(doc.has_times);
    assert_eq!(doc.made_by, "imported");
    assert_eq!(doc.title, "meeting.wav");
    assert_eq!(doc.language.as_deref(), Some("en"));
    let names: Vec<_> = doc.speakers.iter().map(|s| s.name.as_deref()).collect();
    assert_eq!(names, vec![Some("Anna"), Some("Oleh")]);
    let phrases: Vec<_> = doc
        .phrases
        .iter()
        .map(|p| (p.start_ms, p.end_ms, p.speaker_id, p.text.as_str()))
        .collect();
    assert_eq!(
        phrases,
        vec![
            (
                Some(1_000),
                Some(3_500),
                Some(1),
                "Good morning to everyone here."
            ),
            (
                Some(4_000),
                Some(6_000),
                Some(2),
                "We start with the budget."
            ),
        ]
    );
    assert_eq!(
        env.column::<String>("SELECT kind FROM recognitions"),
        ["imported-vtt"]
    );
    assert_eq!(
        env.column::<String>("SELECT method FROM separations"),
        ["source-voice"]
    );
}

#[tokio::test]
async fn a_vtt_in_the_short_form_with_entities_and_ids_is_read() {
    let env = Env::new();
    let txt = env.file("a.txt", TEXT);
    env.file(
        "a.vtt",
        "\u{feff}WEBVTT\r\n\r\nNOTE made elsewhere\r\n\r\n1\r\n00:01.000 --> 00:02.000 align:start\r\n\
         <i>Fish &amp; chips</i>\r\n&lt;now> please\r\nand bring salt, vinegar, lemon, bread, butter, napkins, plates, forks, knives, glasses and water\r\n",
    );

    let id = env.ask(row("A", "x", &txt), &txt).await.unwrap();

    let doc = env.read(&id);
    assert_eq!(doc.phrases.len(), 1);
    assert_eq!(doc.phrases[0].start_ms, Some(1_000));
    assert_eq!(doc.phrases[0].text, TEXT);
}

#[tokio::test]
async fn a_text_alone_stays_byte_for_byte_without_times_and_markers_are_not_read() {
    for text in [
        "\n[SPEAKER 1]: hello <v Anna>there</v>\n[lost 00:01:00\u{2013}00:02:00]\n\n\n\n  Second.  \n\nThird\n",
        "One line.\r\nTwo.\r\n\r\n[lost 00:00:00\u{2013}00:00:09]\r\n\r\n\r\nThree.\r\n",
    ] {
        let env = Env::new();
        let txt = env.file("a.txt", &format!("\u{feff}{text}"));

        let id = env.ask(row("A", "x", &txt), &txt).await.unwrap();

        let doc = env.read(&id);
        assert!(!doc.has_times);
        assert!(doc.speakers.is_empty());
        assert!(doc.phrases.iter().all(|p| p.kind == "speech"
            && p.start_ms.is_none()
            && p.end_ms.is_none()
            && !p.text.trim().is_empty()));
        assert_eq!(env.copied(&id), text);
        assert_eq!(env.column::<String>("SELECT kind FROM recognitions"), ["imported-text"]);
    }
}

#[tokio::test]
async fn a_vtt_of_other_words_is_left_alone() {
    let env = Env::new();
    let txt = env.file("a.txt", "Nothing of this is in the other file at all.");
    env.file("a.vtt", VTT);

    let id = env.ask(row("A", "x", &txt), &txt).await.unwrap();

    assert!(!env.read(&id).has_times);
}

#[tokio::test]
async fn it_is_imported_once_and_the_result_files_are_not_touched() {
    let env = Env::new();
    let txt = env.file("a.txt", TXT);
    env.file("a.vtt", VTT);
    let before = env.results();

    let row_a = row("A", "x", &txt);
    // The screen may ask twice at once.
    let (first, twin) = tokio::join!(env.ask(row_a.clone(), &txt), env.ask(row_a.clone(), &txt));
    let again = env.ask(row_a, &txt).await;
    // The row was removed and the file added again.
    let other_row = env.ask(row("B", "x", &txt), &txt).await;

    assert!(first.is_some());
    assert_eq!(
        [twin, again, other_row],
        [first.clone(), first.clone(), first]
    );
    assert_eq!((env.count("records"), env.count("recognitions")), (1, 1));
    assert_eq!(env.results(), before);
}

#[tokio::test]
async fn a_text_changed_by_hand_is_shown_as_the_file_and_not_imported_again() {
    let env = Env::new();
    let txt = env.file("a.txt", TXT);
    assert!(env.ask(row("A", "x", &txt), &txt).await.is_some());

    env.file("a.txt", "Typed over in Notepad.");

    assert_eq!(env.ask(row("A", "x", &txt), &txt).await, None);
    assert_eq!(env.count("records"), 1);
}

#[tokio::test]
async fn without_the_text_file_there_is_no_record() {
    let env = Env::new();
    let txt = env.path("gone.txt");
    env.file("gone.vtt", VTT);

    assert_eq!(env.ask(row("A", "x", &txt), &txt).await, None);
    assert_eq!(env.count("records"), 0);
}

#[tokio::test]
async fn only_the_text_the_stored_row_names_is_imported() {
    let env = Env::new();
    let named = env.file("a.txt", TXT);
    let neighbour = env.file("b.txt", TXT);
    let silent = env.file("silent.txt", " \n\n ");

    assert_eq!(env.ask(row("A", "x", &named), &neighbour).await, None);
    assert_eq!(env.ask(row("S", "x", &silent), &silent).await, None);
    let unsaved = Ask {
        item_id: "A".into(),
        track: 1,
        path: Some(named),
        results: Some(env.path("")),
        row: None,
    };
    let found = record_for_item(env.records.clone(), unsaved, None).await;
    assert_eq!(found, Ok(None));
    assert_eq!(env.count("records"), 0);
}

#[tokio::test]
async fn the_source_is_kept_for_the_player_only_when_it_is_media() {
    let Some(probe) = crate::record_audio::tests::tool("ffprobe") else {
        return;
    };
    let env = Env::new();
    let sound = env.path("talk.wav");
    fs::write(&sound, wav()).unwrap();
    let pdf = env.path("scan.pdf");
    fs::write(&pdf, wav()).unwrap();
    let cases = [
        // A media name and a sound stream.
        (sound.clone(), "file", true),
        // Not a media name, whatever is inside.
        (pdf, "file", false),
        // A media name without a sound stream.
        (env.file("fake.mp4", "not a video"), "file", false),
        (env.path("gone.mp3"), "file", false),
        (r"\\server\share\talk.wav".to_string(), "file", false),
        ("https://example.com/talk.wav".to_string(), "url", false),
    ];
    for (number, (source, kind, kept)) in cases.into_iter().enumerate() {
        let txt = env.file(&format!("{number}.txt"), TXT);
        let mut item = row(&number.to_string(), &source, &txt);
        item["kind"] = json!(kind);

        let id = env.ask_with(item, &txt, Some(probe.clone())).await.unwrap();

        let stored: Vec<Option<String>> =
            env.column(&format!("SELECT media_path FROM records WHERE id = '{id}'"));
        assert_eq!(stored[0].is_some(), kept, "{source}");
        if kept {
            assert_eq!(env.read(&id).duration_ms, Some(1_000));
        }
    }
}

#[tokio::test]
async fn a_link_without_a_name_is_called_by_its_text_file() {
    let env = Env::new();
    let txt = env.file("Spring planning.txt", TXT);
    let mut item = row("A", "https://example.com/v", &txt);
    item["kind"] = json!("url");
    item["displayLabel"] = json!("https://example.com/v");

    let id = env.ask(item, &txt).await.unwrap();

    let doc = env.read(&id);
    assert_eq!(
        (doc.title.as_str(), doc.source_kind.as_str()),
        ("Spring planning", "link")
    );
}

/// The second of two calls may look for the record before the first has made it
/// and look at who holds the file after.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_screen_that_asks_twice_at_once_gets_the_same_record_both_times() {
    let env = Env::new();
    for number in 0..300 {
        let txt = env.file(&format!("{number}.txt"), TXT);
        let item = row(&number.to_string(), "x", &txt);
        let delayed = async {
            tokio::time::sleep(std::time::Duration::from_micros(number % 100 * 40)).await;
            env.ask_with(item.clone(), &txt, None).await
        };
        let (first, second) = tokio::join!(env.ask_with(item.clone(), &txt, None), delayed);
        assert!(first.is_some(), "{number}");
        assert_eq!(second, first, "{number}");
    }
}

/// A stand-in for ffprobe that types over the text while the source is probed.
fn editing_probe(env: &Env, txt: &str) -> PathBuf {
    let facts = r#"{"streams":[{"codec_type":"audio"}],"format":{"duration":"1.0"}}"#;
    if cfg!(windows) {
        let script = env.dir.path().join("probe.cmd");
        let body = format!("@echo off\r\necho changed>>\"{txt}\"\r\necho {facts}\r\n");
        fs::write(&script, body).unwrap();
        script
    } else {
        let script = env.dir.path().join("probe.sh");
        let body = format!("#!/bin/sh\necho changed >> '{txt}'\necho '{facts}'\n");
        crate::test_files::write_program(&script, &body);
        script
    }
}

#[tokio::test]
async fn a_text_typed_over_during_the_import_is_shown_as_the_file() {
    let env = Env::new();
    let txt = env.file("a.txt", TXT);
    let sound = env.path("talk.wav");
    fs::write(&sound, wav()).unwrap();
    let probe = editing_probe(&env, &txt);

    let id = env
        .ask_with(row("A", &sound, &txt), &txt, Some(probe))
        .await
        .unwrap();

    assert_ne!(
        fs::read_to_string(&txt).unwrap(),
        TXT,
        "the probe edited it"
    );
    assert_eq!(env.copied(&id), TXT);
    // The record is of the text as read, so the file is not it.
    assert_eq!(env.ask(row("A", &sound, &txt), &txt).await, None);
}

#[tokio::test]
async fn a_text_saved_after_its_vtt_is_imported_alone() {
    for (seconds, kind) in [(3, "imported-text"), (1, "imported-vtt")] {
        let env = Env::new();
        let txt = env.file("a.txt", TXT);
        env.file("a.vtt", VTT);
        let written = std::time::SystemTime::now();
        let stamp = |path: &str, time| {
            let file = fs::File::options().write(true).open(path).unwrap();
            file.set_modified(time).unwrap();
        };
        stamp(&env.path("a.vtt"), written);
        stamp(&txt, written + std::time::Duration::from_secs(seconds));

        env.ask(row("A", "x", &txt), &txt).await.unwrap();

        assert_eq!(
            env.column::<String>("SELECT kind FROM recognitions"),
            [kind],
            "{seconds} s"
        );
    }
}

#[tokio::test]
async fn a_cue_ends_at_the_next_timing_line_without_a_blank_one() {
    let env = Env::new();
    let txt = env.file("a.txt", TXT);
    env.file("a.vtt", &VTT.replace("\n\n00:00:04", "\n00:00:04"));

    let id = env.ask(row("A", "x", &txt), &txt).await.unwrap();

    let texts: Vec<_> = env.read(&id).phrases.into_iter().map(|p| p.text).collect();
    assert_eq!(
        texts,
        [
            "Good morning to everyone here.",
            "We start with the budget."
        ]
    );
}

/// Card 151: ffprobe may be missing on the first opening; the next one finds the
/// source, so the record can be played.
#[tokio::test]
async fn a_source_not_probed_at_the_import_is_found_on_a_later_opening() {
    let env = Env::new();
    let source = env.path("meeting.wav");
    fs::write(&source, wav()).unwrap();
    let txt = env.file("meeting.txt", TXT);
    let id = env
        .ask_with(row("row-1", &source, &txt), &txt, None)
        .await
        .expect("imported");
    let media = "SELECT COALESCE(media_path, '') FROM records";
    assert_eq!(env.column::<String>(media), [""]);
    assert_eq!(env.read(&id).duration_ms, None);

    let probe = Some(sound_probe(&env));
    let again = env.ask_with(row("row-1", &source, &txt), &txt, probe).await;
    assert_eq!(again, Some(id.clone()));
    assert_eq!(env.column::<String>(media), std::slice::from_ref(&source));
    assert_eq!(env.read(&id).duration_ms, Some(1_000));
    assert_eq!(env.count("records"), 1);
}

/// A stand-in for ffprobe that counts its runs and finds no sound.
fn counting_probe(env: &Env, log: &str) -> PathBuf {
    let facts = r#"{"streams":[],"format":{}}"#;
    if cfg!(windows) {
        let count = format!("echo x>>\"{log}\"\r\n");
        fake_probe(env, "count", &count, facts)
    } else {
        fake_probe(env, "count", &format!("echo x >> '{log}'\n"), facts)
    }
}

/// A stand-in for ffprobe that finds one second of sound.
fn sound_probe(env: &Env) -> PathBuf {
    let facts = r#"{"streams":[{"codec_type":"audio"}],"format":{"duration":"1.000000"}}"#;
    fake_probe(env, "sound", "", facts)
}

/// A script that runs `before`, then prints `facts`.
fn fake_probe(env: &Env, name: &str, before: &str, facts: &str) -> PathBuf {
    if cfg!(windows) {
        let script = env.dir.path().join(format!("{name}.cmd"));
        let body = format!("@echo off\r\n{before}echo {facts}\r\n");
        fs::write(&script, body).unwrap();
        script
    } else {
        let script = env.dir.path().join(format!("{name}.sh"));
        let body = format!("#!/bin/sh\n{before}echo '{facts}'\n");
        crate::test_files::write_program(&script, &body);
        script
    }
}

/// Card 165 (security 151): a probe that found nothing is not repeated at every
/// opening, and two openings at once start one probe.
#[tokio::test]
async fn a_source_is_probed_again_once_per_run_and_not_in_parallel() {
    let env = Env::new();
    let source = env.path("meeting.wav");
    fs::write(&source, wav()).unwrap();
    let txt = env.file("meeting.txt", TXT);
    let id = env
        .ask_with(row("row-1", &source, &txt), &txt, None)
        .await
        .expect("imported");
    let log = env.path("runs.log");
    let probe = counting_probe(&env, &log);

    let (a, b, c) = tokio::join!(
        env.ask_with(row("row-1", &source, &txt), &txt, Some(probe.clone())),
        env.ask_with(row("row-1", &source, &txt), &txt, Some(probe.clone())),
        env.ask_with(row("row-1", &source, &txt), &txt, Some(probe.clone())),
    );
    assert_eq!((a, b, c), (Some(id.clone()), Some(id.clone()), Some(id.clone())));
    env.ask_with(row("row-1", &source, &txt), &txt, Some(probe)).await;

    let runs = fs::read_to_string(&log).unwrap().lines().count();
    assert_eq!(runs, 1, "one probe for four openings");
}

/// Card 224: the results folder itself stands behind a link, and the row spells it so.
#[tokio::test]
async fn an_old_text_in_a_linked_results_folder_is_imported() {
    let env = Env::new();
    env.file("a.txt", TXT);
    env.file("a.vtt", VTT);
    let door = env.dir.path().join("door");
    crate::test_files::link_folder(&door, Path::new(&env.path("")));
    let txt = door.join("a.txt").to_string_lossy().into_owned();

    let id = env.ask(row("A", "x", &txt), &txt).await.expect("imported");

    assert!(env.read(&id).has_times, "with the .vtt beside it");
    assert_eq!(env.ask(row("A", "x", &txt), &txt).await, Some(id));
}

/// Card 224, review: a record of such a file would let "Update the text file" write there.
#[tokio::test]
async fn an_old_text_behind_a_link_that_leads_out_of_the_results_is_not_imported() {
    let env = Env::new();
    let other = env.dir.path().join("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("a.txt"), TXT).unwrap();
    crate::test_files::link_folder(Path::new(&env.path("door")), &other);
    let around = env.dir.path().join("around");
    crate::test_files::link_folder(&around, Path::new(&env.path("door")));
    for folder in [PathBuf::from(env.path("door")), around] {
        let txt = folder.join("a.txt").to_string_lossy().into_owned();
        for results in [Some(env.path("")), Some(env.path("gone")), None] {
            let ask = Ask {
                item_id: "A".into(),
                track: 1,
                path: Some(txt.clone()),
                results: results.clone(),
                row: Some(row("A", "x", &txt)),
            };
            let found = record_for_item(env.records.clone(), ask, None).await;
            assert_eq!(found, Ok(None), "{txt} {results:?}");
        }
    }
    assert_eq!(env.count("records"), 0);
}

/// Card 224, review: a short name in a row may have come to name a neighbour.
#[tokio::test]
async fn a_row_with_a_short_file_name_imports_nothing() {
    let env = Env::new();
    let txt = env.file("a text with a long name.txt", TXT);
    let Some(short) = crate::test_files::short_name(Path::new(&txt)) else { return };
    let short = short.to_string_lossy().into_owned();
    assert_eq!(env.ask(row("A", "x", &short), &short).await, None);
    // The row as the app writes it, whatever the window calls the file.
    let stored = crate::test_files::on_disk(Path::new(&txt)).to_string_lossy().into_owned();
    assert!(env.ask(row("A", "x", &stored), &short).await.is_some());
}
