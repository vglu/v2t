//! Card 149: export of a record's current text. Real stores, real files in a
//! temporary folder; the system's save window is stood in for.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::*;
use crate::output_names::{OutputLaw, Reservations, REGISTRY_FILE_NAME};
use crate::record_store::{MadeBy, NewRecord, Op, PhraseText, SourceKindOfRecord, VoicesFrom};
use crate::transcript_cleanup::{RecordCue, RecordCues};

const SPEAKER: &str = "Speaker {n}";
const LOST: &str = "[Not recognised: {from}-{to}]";
const ALL: [Format; 4] = [Format::Txt, Format::Srt, Format::Vtt, Format::Json];

struct Env {
    dir: tempfile::TempDir,
    store: RecordStore,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("out")).unwrap();
        let store = RecordStore::open(&dir.path().join("data"), &dir.path().join("local")).unwrap();
        Env { dir, store }
    }

    fn out(&self, name: &str) -> PathBuf {
        self.dir.path().join("out").join(name)
    }

    /// The same, as the disk spells it: the temporary folder may stand behind a link.
    fn on_disk(&self, name: &str) -> PathBuf {
        let folder = fs::canonicalize(self.dir.path().join("out")).unwrap();
        plain_path(folder.to_str().unwrap()).unwrap().join(name)
    }

    fn registry(&self) -> PathBuf {
        self.dir.path().join("data").join(REGISTRY_FILE_NAME)
    }

    fn law(&self) -> OutputLaw {
        OutputLaw::with_reservations(Some(self.registry()), Reservations::new())
    }

    /// A record whose published `.txt` is `out/<name>.txt`.
    fn record(&self, name: &str, cues: Vec<RecordCue>) -> String {
        let txt = self.out(&format!("{name}.txt"));
        fs::write(&txt, "published text").unwrap();
        self.store.create_from_job(new_record(&txt, cues)).unwrap()
    }

    fn body(&self, id: &str, format: Format) -> Result<String, String> {
        export_body(&self.store.read(id).unwrap(), format, false, SPEAKER, LOST)
    }

    fn export(&self, id: &str, format: Format, window: &Window) -> Result<Option<PathBuf>, String> {
        let request = Request {
            record_id: id,
            format,
            stamps: false,
            speaker_label: SPEAKER,
            lost_label: LOST,
            results: None,
        };
        export_record(&self.store, &self.law(), &request, window)
    }
}

/// The save window: answers with `pick`, or with the proposed name.
#[derive(Default)]
struct Window {
    pick: Option<PathBuf>,
    cancel: bool,
    asked: RefCell<Vec<(Option<PathBuf>, String)>>,
}

impl Window {
    fn picking(path: PathBuf) -> Self {
        Window {
            pick: Some(path),
            ..Window::default()
        }
    }
}

impl SaveChooser for Window {
    fn choose(
        &self,
        folder: Option<&Path>,
        name: &str,
        _format: Format,
    ) -> Result<Option<PathBuf>, String> {
        self.asked
            .borrow_mut()
            .push((folder.map(Path::to_path_buf), name.to_string()));
        if self.cancel {
            return Ok(None);
        }
        Ok(self
            .pick
            .clone()
            .or_else(|| folder.map(|folder| folder.join(name))))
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

fn new_record(txt: &Path, cues: Vec<RecordCue>) -> NewRecord {
    NewRecord {
        queue_item_id: "row".to_string(),
        track: 1,
        title: "Team Meeting".to_string(),
        source_kind: SourceKindOfRecord::Local,
        source: "C:\\Users\\someone\\Video\\meeting.wav".to_string(),
        media_path: None,
        kept_video: None,
        txt: txt.to_path_buf(),
        language: Some("en".to_string()),
        made_by: MadeBy::Local,
        voices_from: VoicesFrom::Source,
        duration_ms: Some(3_800_000),
        engine: Some("local".to_string()),
        model: Some("base".to_string()),
        provenance_json: None,
        cues: RecordCues { cues },
        words: Vec::new(),
        collapsed: Vec::new(),
        sound: None,
    }
}

fn talk() -> Vec<RecordCue> {
    vec![
        speech(0, 1_000, "Helo there.", Some("Person 1")),
        RecordCue::Lost {
            from_ms: 1_000,
            to_ms: 2_000,
            cue_from_ms: 1_000,
            cue_to_ms: 2_000,
            unrecoverable: false,
        },
        speech(3_723_900, 3_725_000, "Fine & <b>.", Some("Person 2")),
    ]
}

#[test]
fn srt_numbers_cues_names_speakers_and_leaves_the_marker_without_one() {
    let env = Env::new();
    let id = env.record("talk", talk());
    let marker = env.store.read(&id).unwrap().phrases[1].text.clone();

    assert_eq!(
        env.body(&id, Format::Srt).unwrap(),
        format!(
            "1\n00:00:00,000 --> 00:00:01,000\nSpeaker 1: Helo there.\n\n\
             2\n00:00:01,000 --> 00:00:02,000\n{marker}\n\n\
             3\n01:02:03,900 --> 01:02:05,000\nSpeaker 2: Fine & <b>.\n"
        )
    );
    let vtt = env.body(&id, Format::Vtt).unwrap();
    assert!(vtt.starts_with("WEBVTT\n\n00:00:00.000 --> 00:00:01.000\n<v Speaker 1>Helo there."));
    assert!(vtt.contains(&format!("00:00:01.000 --> 00:00:02.000\n{marker}\n")), "{vtt}");
    assert!(vtt.contains("01:02:03.900 --> 01:02:05.000\n<v Speaker 2>Fine & "), "{vtt}");
}

#[test]
fn a_speaker_the_source_named_is_written_by_name() {
    let env = Env::new();
    let txt = env.out("subs.txt");
    fs::write(&txt, "published text").unwrap();
    let mut record = new_record(&txt, vec![speech(0, 2_000, "Morning.", Some("Maya (host)"))]);
    record.made_by = MadeBy::Subtitles;
    let id = env.store.create_from_job(record).unwrap();

    let srt = env.body(&id, Format::Srt).unwrap();
    assert!(srt.contains("\nMaya (host): Morning."), "{srt}");
    // WebVTT allows no brackets in a voice name: they are left out, not shown as broken signs.
    let vtt = env.body(&id, Format::Vtt).unwrap();
    assert!(vtt.contains("<v Maya host>Morning."), "{vtt}");
}

#[test]
fn a_blank_line_or_a_typed_voice_tag_does_not_break_a_cue() {
    let env = Env::new();
    let id = env.record("talk", talk());
    env.store
        .apply(&id, 0, set_text(1, "one\n\n<v Bob> two"))
        .unwrap();

    let srt = env.body(&id, Format::Srt).unwrap();
    assert!(srt.contains("Speaker 1: one\n<v Bob> two\n\n2\n"), "{srt}");
    let vtt = env.body(&id, Format::Vtt).unwrap();
    assert!(vtt.contains("<v Speaker 1>one\n"), "{vtt}");
    assert!(!vtt.contains("<v Bob>"), "{vtt}");
}

fn set_text(phrase_id: i64, text: &str) -> Op {
    Op::SetTexts {
        texts: vec![PhraseText {
            phrase_id,
            text: text.to_string(),
        }],
    }
}

#[test]
fn all_four_formats_contain_an_edit() {
    let env = Env::new();
    let id = env.record("talk", talk());
    env.store.apply(&id, 0, set_text(1, "Hello there, corrected.")).unwrap();

    for format in ALL {
        let body = env.body(&id, format).unwrap();
        assert!(body.contains("Hello there, corrected."), "{format:?}: {body}");
        assert!(!body.contains("Helo there."), "{format:?}: {body}");
    }
}

#[test]
fn txt_is_what_copy_text_gives_with_the_same_stamps_setting() {
    let env = Env::new();
    let id = env.record("talk", talk());
    let doc = env.store.read(&id).unwrap();
    for stamps in [false, true] {
        assert_eq!(
            export_body(&doc, Format::Txt, stamps, SPEAKER, LOST).unwrap(),
            env.store.clipboard_text(&id, stamps, SPEAKER, LOST).unwrap()
        );
    }
}

/// Card 165 (QA 149): words all deleted leave nothing to save; "Saved" over an
/// empty file would be a lie.
#[test]
fn a_record_whose_words_are_all_deleted_refuses_text_and_subtitles() {
    let env = Env::new();
    let id = env.record("talk", vec![speech(0, 1_000, "One.", None), speech(1_000, 2_000, "Two.", None)]);
    env.store
        .apply(
            &id,
            0,
            Op::SetTexts {
                texts: [1, 2]
                    .into_iter()
                    .map(|phrase_id| PhraseText { phrase_id, text: String::new() })
                    .collect(),
            },
        )
        .unwrap();
    for format in [Format::Txt, Format::Srt, Format::Vtt] {
        let window = Window::default();
        let error = env.export(&id, format, &window).unwrap_err();
        assert!(error.starts_with("record-empty-text:"), "{format:?}: {error}");
        assert!(window.asked.borrow().is_empty(), "no window for a refusal");
    }
    assert!(!env.out("talk (2).txt").exists() && !env.out("talk.srt").exists());
    // The structure of the record is still its own to give.
    assert!(env.body(&id, Format::Json).is_ok());
    // Nor is the text file in the folder blanked.
    let error = update_text_file(&env.store, &id, false, SPEAKER, LOST, false).unwrap_err();
    assert!(error.starts_with("record-empty-text:"), "{error}");
    assert_eq!(fs::read_to_string(env.out("talk.txt")).unwrap(), "published text");
}

#[test]
fn a_record_without_times_gives_txt_and_json_and_refuses_subtitles() {
    let env = Env::new();
    let id = env.record(
        "old",
        vec![RecordCue::Untimed {
            text: "Just text.".to_string(),
        }],
    );
    assert_eq!(env.body(&id, Format::Txt).unwrap(), "Just text.");
    assert!(env.body(&id, Format::Json).unwrap().contains("Just text."));
    for format in [Format::Srt, Format::Vtt] {
        let window = Window::default();
        let error = env.export(&id, format, &window).unwrap_err();
        assert!(error.starts_with("record-no-timings:"), "{error}");
        assert!(window.asked.borrow().is_empty(), "no window for a refusal");
    }
}

/// The part of JSON Schema the v2t schema uses.
fn check(value: &Value, schema: &Value, at: &str) -> Result<(), String> {
    let object = schema.as_object().unwrap();
    for key in object.keys() {
        let known = [
            "$schema", "title", "description", "type", "const", "enum", "required", "properties",
            "additionalProperties", "items",
        ];
        assert!(known.contains(&key.as_str()), "unchecked keyword {key}");
    }
    let kind = match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_u64() || n.is_i64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    };
    if let Some(types) = object.get("type") {
        let ok = match types {
            Value::String(one) => one == kind,
            Value::Array(many) => many.iter().any(|t| t == kind),
            _ => false,
        };
        if !ok {
            return Err(format!("{at}: {kind}, expected {types}"));
        }
    }
    if object.get("const").is_some_and(|c| c != value) {
        return Err(format!("{at}: not the constant"));
    }
    if let Some(Value::Array(allowed)) = object.get("enum") {
        if !allowed.contains(value) {
            return Err(format!("{at}: {value} is not one of the values"));
        }
    }
    if let Value::Object(map) = value {
        for key in object.get("required").and_then(Value::as_array).into_iter().flatten() {
            if !map.contains_key(key.as_str().unwrap()) {
                return Err(format!("{at}: {key} is missing"));
            }
        }
        for (key, inner) in map {
            match object.get("properties").and_then(|p| p.get(key)) {
                Some(schema) => check(inner, schema, &format!("{at}.{key}"))?,
                None if object.get("additionalProperties") == Some(&Value::Bool(false)) => {
                    return Err(format!("{at}: unknown {key}"));
                }
                None => {}
            }
        }
    }
    if let (Value::Array(list), Some(items)) = (value, object.get("items")) {
        for (index, inner) in list.iter().enumerate() {
            check(inner, items, &format!("{at}[{index}]"))?;
        }
    }
    Ok(())
}

fn schema() -> Value {
    serde_json::from_str(include_str!(
        "../../docs/schemas/v2t-transcript-1.schema.json"
    ))
    .unwrap()
}

#[test]
fn json_passes_its_schema_and_has_no_disk_path() {
    let env = Env::new();
    let txt = env.out("talk.txt");
    fs::write(&txt, "published text").unwrap();
    let mut record = new_record(&txt, talk());
    // A row named by its own file path.
    record.title = "C:\\Users\\someone\\Video\\meeting.wav".to_string();
    record.media_path = Some(env.out("meeting.wav"));
    record.kept_video = Some(env.out("meeting.mp4"));
    let id = env.store.create_from_job(record).unwrap();

    let body = env.body(&id, Format::Json).unwrap();
    let json: Value = serde_json::from_str(&body).unwrap();
    check(&json, &schema(), "$").unwrap();
    assert_eq!(json["schema"], "v2t-transcript/1");
    assert_eq!(json["title"], "meeting.wav");
    assert_eq!(json["language"], "en");
    assert_eq!(json["durationMs"], 3_800_000);
    assert_eq!(json["method"], "local");
    assert_eq!(json["speakers"][1]["id"], 2);
    assert_eq!(json["phrases"][0]["startMs"], 0);
    assert_eq!(json["phrases"][0]["speaker"], 1);
    assert_eq!(json["phrases"][1]["kind"], "lost");
    assert_eq!(json["phrases"][1]["speaker"], Value::Null);
    let folder = env.dir.path().file_name().unwrap().to_string_lossy().into_owned();
    for piece in [folder.as_str(), "someone", "C:\\", "C:/"] {
        assert!(!body.contains(piece), "{piece}: {body}");
    }
    // The check itself rejects what the schema does not allow.
    let mut extra = json.clone();
    extra["path"] = Value::from("x");
    assert!(check(&extra, &schema(), "$").is_err());
}

#[test]
fn export_proposes_a_free_name_beside_the_text() {
    let env = Env::new();
    let id = env.record("Team Sync", talk());
    let window = Window::default();

    let first = env.export(&id, Format::Txt, &window).unwrap().unwrap();
    let second = env.export(&id, Format::Txt, &window).unwrap().unwrap();
    let srt = env.export(&id, Format::Srt, &window).unwrap().unwrap();

    let names: Vec<String> = window.asked.borrow().iter().map(|(_, n)| n.clone()).collect();
    assert_eq!(names, ["Team Sync (2).txt", "Team Sync (3).txt", "Team Sync.srt"]);
    assert_eq!(first.file_name().unwrap(), "Team Sync (2).txt");
    assert_eq!(second.file_name().unwrap(), "Team Sync (3).txt");
    assert_eq!(fs::read_to_string(srt).unwrap(), env.body(&id, Format::Srt).unwrap());
    assert_eq!(fs::read_to_string(env.out("Team Sync.txt")).unwrap(), "published text");
}

#[test]
fn a_closed_window_writes_nothing() {
    let env = Env::new();
    let id = env.record("talk", talk());
    let window = Window {
        cancel: true,
        ..Window::default()
    };
    assert_eq!(env.export(&id, Format::Vtt, &window), Ok(None));
    assert!(!env.out("talk.vtt").exists());
}

fn refused(env: &Env, id: &str, format: Format, path: &Path) {
    let before = fs::read(path).unwrap();
    let error = env
        .export(id, format, &Window::picking(path.to_path_buf()))
        .unwrap_err();
    assert!(error.starts_with("export-would-replace-result:"), "{path:?}: {error}");
    assert_eq!(fs::read(path).unwrap(), before, "{path:?}");
}

#[test]
fn export_never_replaces_the_records_own_files() {
    let env = Env::new();
    let id = env.record("Talk", talk());
    for name in ["Talk.vtt", "Talk.srt", "Talk.info.json", "Talk.brief.json"] {
        fs::write(env.out(name), "of the record").unwrap();
    }
    refused(&env, &id, Format::Txt, &env.out("Talk.txt"));
    refused(&env, &id, Format::Vtt, &env.out("Talk.vtt"));
    refused(&env, &id, Format::Srt, &env.out("Talk.srt"));
    refused(&env, &id, Format::Json, &env.out("Talk.info.json"));
    refused(&env, &id, Format::Json, &env.out("Talk.brief.json"));
    if cfg!(windows) {
        refused(&env, &id, Format::Txt, &env.out("TALK.TXT"));
    }
    // Another record's text is not replaced either.
    let other = env.record("other", talk());
    refused(&env, &other, Format::Txt, &env.out("Talk.txt"));
}

#[test]
fn export_never_replaces_a_file_of_the_owner_registry_or_the_registry_itself() {
    let env = Env::new();
    let id = env.record("talk", talk());
    let theirs = env.out("another result.srt");
    fs::write(&theirs, "a result").unwrap();
    let registry = serde_json::json!({
        "version": 2,
        "owners": { crate::output_names::path_key(&theirs): "owner" },
    });
    fs::write(env.registry(), registry.to_string()).unwrap();

    refused(&env, &id, Format::Srt, &theirs);
    refused(&env, &id, Format::Json, &env.registry());

    // A registry that cannot be read names every file.
    fs::write(env.registry(), "not json").unwrap();
    refused(&env, &id, Format::Srt, &theirs);
}

#[test]
fn a_file_of_the_persons_own_is_replaced_as_the_window_confirmed() {
    let env = Env::new();
    let id = env.record("talk", talk());
    let mine = env.out("notes.srt");
    fs::write(&mine, "old").unwrap();

    env.export(&id, Format::Srt, &Window::picking(mine.clone())).unwrap();

    assert_eq!(fs::read_to_string(mine).unwrap(), env.body(&id, Format::Srt).unwrap());
}

/// The window confirms only the name it showed: with another ending added,
/// nothing that exists is written over.
#[test]
fn a_name_without_the_formats_ending_gets_it_and_never_replaces() {
    let env = Env::new();
    let id = env.record("talk", talk());
    fs::write(env.out("notes.txt.srt"), "old").unwrap();

    let saved = env
        .export(&id, Format::Srt, &Window::picking(env.out("notes.txt")))
        .unwrap()
        .unwrap();

    assert_eq!(saved.file_name().unwrap(), "notes.txt (2).srt");
    assert_eq!(fs::read_to_string(env.out("notes.txt.srt")).unwrap(), "old");
    assert!(!env.out("notes.txt").exists());
}

#[test]
fn a_record_that_gave_up_its_text_file_is_named_by_its_title() {
    let env = Env::new();
    let first = env.record("talk", talk());
    env.record("talk", talk());
    let window = Window {
        cancel: true,
        ..Window::default()
    };
    env.export(&first, Format::Srt, &window).unwrap();
    assert_eq!(window.asked.borrow()[0], (None, "Team Meeting.srt".to_string()));
}

#[test]
fn a_summary_takes_the_edit_and_without_one_the_files() {
    let env = Env::new();
    let id = env.record("talk", talk());
    let txt = env.out("talk.txt");
    let edited = |env: &Env| edited_input(&env.store, &txt);
    assert!(edited(&env).is_none(), "nothing was changed: the files are read");

    env.store.apply(&id, 0, set_text(1, "Corrected.")).unwrap();
    let input = edited(&env).expect("the current text");
    assert!(input.is_timed());
    assert_eq!(input.for_model(), env.body(&id, Format::Vtt).unwrap());

    // The file was rewritten outside the app: it is what the screen shows.
    fs::write(&txt, "typed in Notepad").unwrap();
    assert!(edited(&env).is_none());
}

#[test]
fn a_summary_of_an_edited_record_without_times_gets_plain_text() {
    let env = Env::new();
    let id = env.record(
        "old",
        vec![RecordCue::Untimed {
            text: "Jsut text.".to_string(),
        }],
    );
    env.store.apply(&id, 0, set_text(1, "Just text.")).unwrap();
    let input = edited_input(&env.store, &env.out("old.txt")).unwrap();
    assert!(!input.is_timed());
    assert_eq!(input.for_model(), "Just text.");
}

// --- Card 149 review. ---

#[test]
fn a_record_with_all_its_words_removed_gives_no_summary_input() {
    let env = Env::new();
    let id = env.record("talk", talk());
    let all = |text: &str| Op::SetTexts {
        texts: [1, 3]
            .iter()
            .map(|&phrase_id| PhraseText {
                phrase_id,
                text: text.to_string(),
            })
            .collect(),
    };
    env.store.apply(&id, 0, all("")).unwrap();

    // The lost span stays in the record, but it is no text to summarize.
    let input = edited_input(&env.store, &env.out("talk.txt")).expect("the record, not the file");
    assert!(!input.has_text());
}

#[test]
fn the_edited_text_is_also_read_for_the_records_own_subtitles_and_only_for_them() {
    let env = Env::new();
    let txt = env.out("talk.txt");
    let vtt = "WEBVTT\n\n00:00:00.000 --> 00:00:03.000\nHelo everyone thanks for coming\n\n00:00:03.500 --> 00:00:07.000\nlets start with the market plan\n";
    fs::write(&txt, "[00:00:00] Helo everyone thanks for coming lets start with the market plan").unwrap();
    fs::write(env.out("talk.vtt"), vtt).unwrap();
    let srt = "1\n00:00:00,000 --> 00:00:03,000\nHelo everyone thanks for coming\n\n2\n00:00:03,500 --> 00:00:07,000\nlets start with the market plan\n";
    fs::write(env.out("talk.srt"), srt).unwrap();
    let cues = vec![
        speech(0, 3_000, "Helo everyone thanks for coming", None),
        speech(3_500, 7_000, "lets start with the market plan", None),
    ];
    let id = env.store.create_from_job(new_record(&txt, cues)).unwrap();
    assert!(edited_input(&env.store, &env.out("talk.vtt")).is_none(), "nothing was changed yet");

    env.store.apply(&id, 0, set_text(1, "Hello everyone thanks for coming")).unwrap();
    for name in ["talk.vtt", "talk.srt"] {
        let input = edited_input(&env.store, &env.out(name)).expect(name);
        assert!(input.for_model().contains("Hello everyone"), "{name}");
    }
    // Subtitles of something else beside it are the file's own words.
    fs::write(env.out("talk.vtt"), "WEBVTT\n\n00:00:00.000 --> 00:00:03.000\nCompletely other words here\n").unwrap();
    assert!(edited_input(&env.store, &env.out("talk.vtt")).is_none());
}

#[test]
fn export_never_writes_into_the_apps_own_folders() {
    let env = Env::new();
    let id = env.record("talk", talk());
    let settings = env.dir.path().join("data").join("settings.json");
    fs::write(&settings, "{\"keys\":1}").unwrap();
    refused(&env, &id, Format::Json, &settings);
    // Not even a new file there.
    let fresh = env.dir.path().join("local").join("records").join("x.json");
    fs::create_dir_all(fresh.parent().unwrap()).unwrap();
    let error = env.export(&id, Format::Json, &Window::picking(fresh.clone())).unwrap_err();
    assert!(error.starts_with("export-would-replace-result:"), "{error}");
    assert!(!fresh.exists());
}

#[test]
fn a_link_to_a_file_of_another_kind_or_of_the_app_is_not_followed() {
    let env = Env::new();
    let id = env.record("talk", talk());
    let settings = env.dir.path().join("data").join("settings.json");
    fs::write(&settings, "{\"keys\":1}").unwrap();
    let link = env.out("x.txt");
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(&settings, &link);
    #[cfg(not(windows))]
    let made = std::os::unix::fs::symlink(&settings, &link);
    if let Err(e) = made {
        // Making a link needs a right this account may not have.
        eprintln!("not verified here: no link could be made ({e})");
        return;
    }
    refused(&env, &id, Format::Txt, &link);
    assert_eq!(fs::read_to_string(&settings).unwrap(), "{\"keys\":1}");
    // The same link with the ending of the file it leads to.
    let json_link = env.out("y.json");
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(&settings, &json_link).unwrap();
    #[cfg(not(windows))]
    std::os::unix::fs::symlink(&settings, &json_link).unwrap();
    refused(&env, &id, Format::Json, &json_link);
}

#[test]
fn a_title_leaves_with_no_folder_query_or_user_name() {
    for (title, shown) in [
        ("C:\\Users\\me\\Video\\talk.mp4", "talk.mp4"),
        ("\\\\server\\share\\talk.mp4", "talk.mp4"),
        ("/home/me/talk.mp4", "talk.mp4"),
        ("~/Videos/talk.mp4", "talk.mp4"),
        ("file:///C:/Users/me/talk%20one.mp4", "talk%20one.mp4"),
        ("file:///home/me/talk.mp4", "talk.mp4"),
        (
            "https://user:secret@example.com:8443/watch/v1?v=abc&token=zzz#t=5",
            "https://example.com:8443/watch/v1",
        ),
        ("HTTP://Example.com/a?b=c", "http://example.com/a"),
        ("Spring market: planning", "Spring market: planning"),
    ] {
        assert_eq!(safe_title(title), shown, "{title}");
    }
    let env = Env::new();
    let txt = env.out("t.txt");
    fs::write(&txt, "x").unwrap();
    let mut record = new_record(&txt, talk());
    record.title = "https://user:secret@example.com/watch?v=abc&token=zzz#t=5".to_string();
    let id = env.store.create_from_job(record).unwrap();
    let body = env.body(&id, Format::Json).unwrap();
    for piece in ["secret", "token", "v=abc", "#t=5"] {
        assert!(!body.contains(piece), "{piece}: {body}");
    }
}

#[test]
fn a_renamed_speaker_is_named_in_every_format() {
    let env = Env::new();
    let id = env.record("talk", talk());
    env.store
        .apply(&id, 0, Op::RenameSpeaker { speaker_id: 2, name: Some("Oleg".to_string()) })
        .unwrap();

    let txt = env.body(&id, Format::Txt).unwrap();
    assert!(txt.contains("Oleg: Fine & <b>."), "{txt}");
    assert!(txt.contains("Speaker 1: Helo there."), "{txt}");
    let srt = env.body(&id, Format::Srt).unwrap();
    assert!(srt.contains("\nOleg: Fine & <b>."), "{srt}");
    let vtt = env.body(&id, Format::Vtt).unwrap();
    assert!(vtt.contains("<v Oleg>Fine & "), "{vtt}");
    let json: Value = serde_json::from_str(&env.body(&id, Format::Json).unwrap()).unwrap();
    assert_eq!(json["speakers"][1]["name"], "Oleg");
    assert_eq!(json["speakers"][0]["name"], Value::Null);
}

/// Card 214: what a summary reads carries the speakers, a renamed one by name.
#[test]
fn a_summary_of_a_record_reads_the_speaker_names() {
    let env = Env::new();
    let id = env.record("talk", talk());
    env.store
        .apply(&id, 0, Op::RenameSpeaker { speaker_id: 2, name: Some("Oleg".to_string()) })
        .unwrap();
    let input = edited_input(&env.store, &env.out("talk.txt")).expect("the record, not the file");
    let said = input.for_model();
    assert!(said.contains("<v Oleg>Fine & "), "{said}");
    assert!(said.contains("<v Speaker 1>Helo there."), "{said}");
}

// ── Card 160: "Update the text file in the folder" ──────────────────────────

fn update(env: &Env, id: &str, save_as_new: bool) -> Result<Updated, String> {
    update_text_file(&env.store, id, false, SPEAKER, LOST, save_as_new)
}

#[test]
fn update_writes_the_current_text_into_a_file_the_app_made() {
    let env = Env::new();
    let id = env.record("talk", talk());
    let txt = env.out("talk.txt");

    let done = update(&env, &id, false).unwrap();

    assert_eq!(done, Updated::Written(env.on_disk("talk.txt")));
    let body = env.body(&id, Format::Txt).unwrap();
    assert_eq!(fs::read_to_string(&txt).unwrap(), body);
    // The new bytes are now the ones the app knows: a second update is not a refusal.
    assert_eq!(update(&env, &id, false).unwrap(), Updated::Written(env.on_disk("talk.txt")));
}

#[test]
fn update_refuses_a_text_file_changed_outside_the_app_and_offers_a_new_name() {
    let env = Env::new();
    let id = env.record("talk", talk());
    let txt = env.out("talk.txt");
    fs::write(&txt, "edited in Notepad").unwrap();

    let refused = update(&env, &id, false).unwrap();

    assert_eq!(
        refused,
        Updated::ChangedOutside {
            suggested: env.on_disk("talk (2).txt")
        }
    );
    assert_eq!(fs::read(&txt).unwrap(), b"edited in Notepad");
    assert!(!env.out("talk (2).txt").exists(), "a refusal wrote a file");
}

#[test]
fn update_under_the_offered_name_keeps_the_changed_file_and_never_takes_a_name_in_use() {
    let env = Env::new();
    let id = env.record("talk", talk());
    let txt = env.out("talk.txt");
    fs::write(&txt, "edited in Notepad").unwrap();
    fs::write(env.out("talk (2).txt"), "somebody else").unwrap();

    let done = update(&env, &id, true).unwrap();

    assert_eq!(done, Updated::Written(env.on_disk("talk (3).txt")));
    assert_eq!(fs::read(&txt).unwrap(), b"edited in Notepad");
    assert_eq!(fs::read(env.out("talk (2).txt")).unwrap(), b"somebody else");
    assert_eq!(
        fs::read_to_string(env.out("talk (3).txt")).unwrap(),
        env.body(&id, Format::Txt).unwrap()
    );
}

#[test]
fn update_of_a_record_without_a_text_file_says_so() {
    let env = Env::new();
    let id = env.record("talk", talk());
    env.store.release(&[env.out("talk.txt").as_path()]);

    let error = update(&env, &id, false).unwrap_err();

    assert!(error.starts_with("update-no-file"), "{error}");
}
