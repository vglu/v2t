//! The record store (card 145, ADR 0010): phrase times, speakers and history of
//! the window's finished records, apart from the result files.
//!
//! One SQLite file (`<app_data>/v2t-records.db`) plus a folder per record under
//! `<app_local_data>/records/`. This module is the only writer of both. What a
//! recognition and a speaker separation produced is written once (database
//! triggers); the current document is a separate table. REST jobs write nothing.
//!
//! A store that cannot be opened (broken, or written by a newer build) is left
//! exactly as it is and stays off until the next start ([`Records`]).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, ErrorCode, OpenFlags, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use tokio::runtime::RuntimeFlavor;

use crate::api_folders::plain_path;
use crate::brief_input::TranscriptInput;
use crate::output_names::path_key;
use crate::pipeline::emit_pipeline_text;
use crate::progress::SinkHandle;
use crate::record_text::{text_file, Refusal};
use crate::subs::clean_inline_tags;
use crate::timed_transcript::{
    extract_voice_speaker, lost_loop_marker, unrecoverable_loop_marker,
};
use crate::transcript_cleanup::{RecordCue, RecordCues};

#[path = "record_edit.rs"]
mod edit;
pub(crate) use edit::Op;
#[path = "record_find.rs"]
mod find;
#[path = "record_retention.rs"]
mod retention;
pub(crate) use retention::{Listed, StoreSizes};
#[path = "record_versions.rs"]
mod versions;
pub(crate) use versions::{DocBody, VersionInfo, VersionRef};
#[path = "record_separation.rs"]
mod separation;
pub(crate) use separation::NewSeparation;
#[cfg(test)]
pub(crate) use edit::{AssignTarget, PhraseText};

/// `PRAGMA user_version` this build writes and reads.
const VERSION: i64 = 1;

/// The compact audio copy inside a record's folder.
const AUDIO_FILE: &str = "audio.m4a";

/// A pause this long starts a new paragraph.
const PARAGRAPH_GAP_MS: u64 = 2_000;
/// A paragraph longer than this is closed at the next phrase boundary.
const PARAGRAPH_MAX_MS: u64 = 45_000;

const SCHEMA_V1: &str = "
CREATE TABLE records (
    id TEXT PRIMARY KEY,
    queue_item_id TEXT,
    track INTEGER NOT NULL DEFAULT 0,
    title TEXT NOT NULL,
    source_kind TEXT NOT NULL,
    source TEXT NOT NULL,
    media_path TEXT, media_size INTEGER, media_mtime INTEGER,
    kept_video_path TEXT,
    txt_path TEXT,
    txt_sha256 TEXT,
    language TEXT,
    made_by TEXT NOT NULL,
    duration_ms INTEGER,
    current_recognition_id INTEGER,
    revision INTEGER NOT NULL DEFAULT 0,
    next_phrase_id INTEGER NOT NULL DEFAULT 1,
    next_speaker_id INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL
);
CREATE INDEX records_by_item ON records(queue_item_id, track, created_at);
CREATE UNIQUE INDEX records_by_txt ON records(txt_path) WHERE txt_path IS NOT NULL;

CREATE TABLE recognitions (
    id INTEGER PRIMARY KEY,
    record_id TEXT NOT NULL REFERENCES records(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    engine TEXT, model TEXT, language TEXT,
    has_times INTEGER NOT NULL,
    provenance_json TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX recognitions_by_record ON recognitions(record_id);
CREATE TABLE recognition_phrases (
    recognition_id INTEGER NOT NULL REFERENCES recognitions(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    kind TEXT NOT NULL,
    start_ms INTEGER, end_ms INTEGER,
    text TEXT NOT NULL,
    lost_json TEXT,
    voice TEXT,
    words_json TEXT,
    PRIMARY KEY (recognition_id, seq)
);

CREATE TABLE separations (
    id INTEGER PRIMARY KEY,
    record_id TEXT NOT NULL REFERENCES records(id) ON DELETE CASCADE,
    method TEXT NOT NULL,
    method_version TEXT, speaker_count_hint INTEGER, created_at TEXT NOT NULL
);
CREATE INDEX separations_by_record ON separations(record_id);
CREATE TABLE separation_turns (
    separation_id INTEGER NOT NULL REFERENCES separations(id) ON DELETE CASCADE,
    start_ms INTEGER NOT NULL, end_ms INTEGER NOT NULL,
    label TEXT NOT NULL, confidence REAL
);
CREATE INDEX separation_turns_by_separation ON separation_turns(separation_id);

CREATE TABLE speakers (
    record_id TEXT NOT NULL REFERENCES records(id) ON DELETE CASCADE,
    id INTEGER NOT NULL,
    name TEXT,
    ordinal INTEGER NOT NULL,
    from_separation INTEGER, from_label TEXT,
    PRIMARY KEY (record_id, id)
);
CREATE TABLE phrases (
    record_id TEXT NOT NULL REFERENCES records(id) ON DELETE CASCADE,
    id INTEGER NOT NULL,
    ord REAL NOT NULL,
    kind TEXT NOT NULL,
    start_ms INTEGER, end_ms INTEGER,
    text TEXT NOT NULL,
    speaker_id INTEGER,
    speaker_manual INTEGER NOT NULL DEFAULT 0,
    sources TEXT NOT NULL,
    time_approx INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (record_id, id)
);

CREATE TABLE ops (
    record_id TEXT NOT NULL REFERENCES records(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    kind TEXT NOT NULL, forward_json TEXT NOT NULL,
    inverse_json TEXT NOT NULL,
    undone INTEGER NOT NULL DEFAULT 0, at TEXT NOT NULL,
    PRIMARY KEY (record_id, seq)
);
CREATE TABLE versions (
    id INTEGER PRIMARY KEY,
    record_id TEXT NOT NULL REFERENCES records(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL, reason TEXT NOT NULL, label TEXT,
    body_json TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX versions_by_record ON versions(record_id);

CREATE TABLE media (
    record_id TEXT NOT NULL REFERENCES records(id) ON DELETE CASCADE,
    role TEXT NOT NULL,
    rel_path TEXT NOT NULL, bytes INTEGER NOT NULL, at_ms INTEGER, created_at TEXT NOT NULL,
    PRIMARY KEY (record_id, role, rel_path)
);

-- Recognitions and separations never change. A delete is allowed only as part of
-- deleting the whole record: by then the parent row is already gone.
CREATE TRIGGER recognitions_no_update BEFORE UPDATE ON recognitions
BEGIN SELECT RAISE(ABORT, 'recognition is immutable'); END;
CREATE TRIGGER recognitions_no_delete BEFORE DELETE ON recognitions
WHEN EXISTS (SELECT 1 FROM records WHERE id = OLD.record_id)
BEGIN SELECT RAISE(ABORT, 'recognition is immutable'); END;
CREATE TRIGGER recognition_phrases_no_update BEFORE UPDATE ON recognition_phrases
BEGIN SELECT RAISE(ABORT, 'recognition is immutable'); END;
CREATE TRIGGER recognition_phrases_no_delete BEFORE DELETE ON recognition_phrases
WHEN EXISTS (SELECT 1 FROM recognitions WHERE id = OLD.recognition_id)
BEGIN SELECT RAISE(ABORT, 'recognition is immutable'); END;
CREATE TRIGGER separations_no_update BEFORE UPDATE ON separations
BEGIN SELECT RAISE(ABORT, 'separation is immutable'); END;
CREATE TRIGGER separations_no_delete BEFORE DELETE ON separations
WHEN EXISTS (SELECT 1 FROM records WHERE id = OLD.record_id)
BEGIN SELECT RAISE(ABORT, 'separation is immutable'); END;
CREATE TRIGGER separation_turns_no_update BEFORE UPDATE ON separation_turns
BEGIN SELECT RAISE(ABORT, 'separation is immutable'); END;
CREATE TRIGGER separation_turns_no_delete BEFORE DELETE ON separation_turns
WHEN EXISTS (SELECT 1 FROM separations WHERE id = OLD.separation_id)
BEGIN SELECT RAISE(ABORT, 'separation is immutable'); END;
";

/// `{app_data}/v2t-records.db`, beside the queue database.
pub(crate) fn db_path(app_data: &Path) -> PathBuf {
    app_data.join("v2t-records.db")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StoreError {
    /// Written by a newer build (the app was downgraded).
    Newer { found: i64, known: i64 },
    /// Not a database, or a damaged one.
    Broken(String),
    /// A database of something else under our name.
    Foreign,
    NotFound,
    /// A record needs at least one phrase.
    Empty,
    /// The record was changed since the caller read it.
    Conflict,
    /// An operation that does not fit the document.
    Invalid(String),
    Failed(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Newer { found, known } => write!(
                f,
                "records database version {found} is newer than this app knows ({known})"
            ),
            StoreError::Broken(detail) => write!(f, "records database is damaged: {detail}"),
            StoreError::Foreign => f.write_str("the file is not a records database"),
            StoreError::NotFound => f.write_str("record-not-found: there is no such record"),
            StoreError::Empty => f.write_str("a record needs at least one phrase"),
            StoreError::Conflict => {
                f.write_str("record-revision-conflict: the record was changed meanwhile")
            }
            StoreError::Invalid(why) => write!(f, "record-op-invalid: {why}"),
            StoreError::Failed(detail) => f.write_str(detail),
        }
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        StoreError::Failed(format!("records database: {error}"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SourceKindOfRecord {
    Local,
    Link,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MadeBy {
    Local,
    Cloud,
    Subtitles,
    /// Read from the files of a run before 3.0 (card 148).
    Imported,
}

impl MadeBy {
    fn as_str(self) -> &'static str {
        match self {
            MadeBy::Local => "local",
            MadeBy::Cloud => "cloud",
            MadeBy::Subtitles => "subtitles",
            MadeBy::Imported => "imported",
        }
    }
}

/// Who told the speakers apart. A separation is immutable, so it is recorded as
/// it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VoicesFrom {
    /// The recognition or the subtitles named them.
    Source,
}

impl VoicesFrom {
    fn method(self) -> &'static str {
        match self {
            VoicesFrom::Source => "source-voice",
        }
    }
}

/// A word of a phrase: start, end (track timeline) and text.
pub(crate) type Word = (u64, u64, String);

/// One published transcript of one track, as a job hands it over.
pub(crate) struct NewRecord {
    pub queue_item_id: String,
    pub track: u32,
    pub title: String,
    pub source_kind: SourceKindOfRecord,
    pub source: String,
    /// The local original, to play it in place.
    pub media_path: Option<PathBuf>,
    /// The video of a link the "keep video" setting saved.
    pub kept_video: Option<PathBuf>,
    /// The published `.txt`, already written.
    pub txt: PathBuf,
    pub language: Option<String>,
    pub made_by: MadeBy,
    pub voices_from: VoicesFrom,
    pub duration_ms: Option<u64>,
    pub engine: Option<String>,
    pub model: Option<String>,
    pub provenance_json: Option<String>,
    pub cues: RecordCues,
    /// Words of each cue, by index; empty (or short) where the engine gave none.
    pub words: Vec<Vec<Word>>,
    /// Spans the decoder gave to several pieces at once (card 153).
    pub collapsed: Vec<(u64, u64)>,
    /// Where the sound has speech, to put the times right by (card 170).
    pub sound: Option<crate::phrase_snap::Sound>,
}

/// Everything about a new record that takes time, done before the database is
/// locked.
pub(crate) struct Draft {
    id: String,
    record: NewRecord,
    txt_key: String,
    txt_sha256: Option<String>,
    media_facts: Option<(String, i64, i64)>,
}

impl Draft {
    pub(crate) fn prepare(record: NewRecord) -> Draft {
        let txt_sha256 = crate::timed_transcript::sha256_file_hex(&record.txt).ok();
        Draft::of(record, txt_sha256)
    }

    /// `txt_sha256` is the hash of the text the record was made of.
    fn of(record: NewRecord, txt_sha256: Option<String>) -> Draft {
        let media_facts = record.media_path.as_deref().and_then(media_facts);
        Draft {
            id: uuid::Uuid::new_v4().to_string(),
            txt_key: path_key(&record.txt),
            txt_sha256,
            media_facts,
            record,
        }
    }
}

/// The path, size and modification time a media file is known again by.
pub(crate) fn media_facts(path: &Path) -> Option<(String, i64, i64)> {
    let meta = fs::metadata(path).ok().filter(|m| m.is_file())?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some((
        path.to_string_lossy().into_owned(),
        meta.len() as i64,
        modified.as_millis() as i64,
    ))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecordSummary {
    pub id: String,
    pub track: u32,
    pub title: String,
    pub made_by: String,
    pub created_at: String,
    pub revision: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Speaker {
    pub id: i64,
    pub name: Option<String>,
    pub ordinal: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LostFacts {
    pub from_ms: u64,
    pub to_ms: u64,
    pub unrecoverable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Phrase {
    pub id: i64,
    /// `speech` or `lost`.
    pub kind: String,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
    /// For a lost span, the marker drawn from `lost`.
    pub text: String,
    pub speaker_id: Option<i64>,
    pub lost: Option<LostFacts>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Paragraph {
    pub phrase_ids: Vec<i64>,
    pub speaker_id: Option<i64>,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecordDoc {
    pub id: String,
    pub queue_item_id: Option<String>,
    pub track: u32,
    pub title: String,
    pub source_kind: String,
    pub source: String,
    pub language: Option<String>,
    pub made_by: String,
    pub duration_ms: Option<u64>,
    pub created_at: String,
    pub revision: i64,
    pub can_undo: bool,
    pub can_redo: bool,
    pub has_times: bool,
    /// Size of the saved audio copy, when its file is there.
    pub audio_bytes: Option<u64>,
    /// The record keeps its own copy of the sound: speakers can be told apart.
    pub has_audio_copy: bool,
    pub speakers: Vec<Speaker>,
    pub phrases: Vec<Phrase>,
    pub paragraphs: Vec<Paragraph>,
    /// The blank line of an imported text, so that a copy is the file again.
    #[serde(skip)]
    pub paragraph_break: Option<String>,
}

/// The one rule of paragraphs (design I6), for the screen and for TXT: a new one
/// on another speaker, after a pause of 2 s, after 45 s and after a lost span. A
/// lost span has no speaker, so it never counts as another one.
pub(crate) fn paragraphs(phrases: &[Phrase]) -> Vec<Paragraph> {
    let mut out: Vec<Paragraph> = Vec::new();
    let mut closed = true;
    for phrase in phrases {
        let speech = phrase.kind == "speech";
        // Without times a stored phrase is already a paragraph of the text.
        let starts_new = closed
            || phrase.start_ms.is_none()
            || out.last().is_none_or(|last| {
                let paused = match (last.end_ms, phrase.start_ms) {
                    (Some(end), Some(start)) => start.saturating_sub(end) >= PARAGRAPH_GAP_MS,
                    _ => false,
                };
                paused || (speech && phrase.speaker_id != last.speaker_id)
            });
        if starts_new {
            out.push(Paragraph {
                phrase_ids: Vec::new(),
                speaker_id: phrase.speaker_id,
                start_ms: phrase.start_ms,
                end_ms: phrase.end_ms,
            });
        }
        let Some(current) = out.last_mut() else {
            continue;
        };
        current.phrase_ids.push(phrase.id);
        current.end_ms = phrase.end_ms.or(current.end_ms);
        let long = match (current.start_ms, current.end_ms) {
            (Some(start), Some(end)) => end.saturating_sub(start) > PARAGRAPH_MAX_MS,
            _ => false,
        };
        closed = !speech || long;
    }
    out
}

/// Paragraphs apart by a blank line; a lost span is a line of its own. Each
/// paragraph starts with its time, when asked, and with who spoke, when the
/// record has speakers. The window's words are filled in: `speaker_label` holds
/// `{n}` for an unnamed speaker, `lost_label` `{from}` and `{to}` of a lost span.
pub(crate) fn plain_text(doc: &RecordDoc, stamps: bool, speaker_label: &str, lost_label: &str) -> String {
    let clock = |ms: u64| {
        let seconds = ms / 1_000;
        format!(
            "{:02}:{:02}:{:02}",
            seconds / 3_600,
            seconds / 60 % 60,
            seconds % 60
        )
    };
    let phrases: HashMap<i64, &Phrase> = doc.phrases.iter().map(|p| (p.id, p)).collect();
    let paragraphs = doc.paragraphs.iter().filter_map(|paragraph| {
        // An edit may leave a phrase without text: it leaves no hole.
        let kept: Vec<&&Phrase> = paragraph
            .phrase_ids
            .iter()
            .filter_map(|id| phrases.get(id))
            .filter(|phrase| phrase.lost.is_some() || !phrase.text.is_empty())
            .collect();
        if kept.is_empty() {
            return None;
        }
        let mut out = String::new();
        if let Some(start) = paragraph.start_ms.filter(|_| stamps) {
            out = format!("[{}] ", clock(start));
        }
        let speaker = doc.speakers.iter().find(|s| Some(s.id) == paragraph.speaker_id);
        if let Some(speaker) = speaker {
            match &speaker.name {
                Some(name) => out.push_str(name),
                None => out.push_str(&speaker_label.replace("{n}", &speaker.ordinal.to_string())),
            }
            out.push_str(": ");
        }
        let mut after_speech = false;
        for (index, phrase) in kept.into_iter().enumerate() {
            let speech = phrase.kind == "speech";
            if index > 0 {
                out.push(if speech && after_speech { ' ' } else { '\n' });
            }
            match &phrase.lost {
                Some(lost) => out.push_str(
                    &lost_label
                        .replace("{from}", &clock(lost.from_ms))
                        .replace("{to}", &clock(lost.to_ms)),
                ),
                None => out.push_str(&phrase.text),
            }
            after_speech = speech;
        }
        Some(out)
    });
    let blank_line = doc.paragraph_break.as_deref().unwrap_or("\n\n");
    paragraphs.collect::<Vec<_>>().join(blank_line)
}

/// The speakers a source named itself (decoder labels, subtitle voices), in
/// order of first speech. A marker never gets one.
fn source_voices(cues: &[RecordCue]) -> Vec<String> {
    let mut labels: Vec<String> = Vec::new();
    for cue in cues {
        if let Some(label) = voice_of(cue) {
            if !labels.contains(&label) {
                labels.push(label);
            }
        }
    }
    labels
}

fn voice_of(cue: &RecordCue) -> Option<String> {
    let RecordCue::Speech { text, speaker, .. } = cue else {
        return None;
    };
    speaker.clone().or_else(|| extract_voice_speaker(text).0)
}

/// The media of a record as the store knows it.
pub(crate) struct MediaFiles {
    /// The original, with its size and modification time when it was stored.
    pub original: Option<(PathBuf, i64, i64)>,
    pub kept_video: Option<PathBuf>,
    /// The saved audio copy, and the folder of the record it must lie in.
    pub audio: Option<(PathBuf, PathBuf)>,
    /// The copy made for the window to play (card 152), and that same folder.
    pub playback: Option<(PathBuf, PathBuf)>,
}

/// What a file chosen with "Locate file…" must agree with.
pub(crate) struct OriginalFacts {
    pub path: PathBuf,
    pub size: i64,
    pub duration_ms: Option<u64>,
}

/// The store of this session, or why there is none. It is opened on first use,
/// which checks the whole database: never on the main thread. A store that could
/// not be opened stays off until the next start; jobs go on without records.
#[derive(Debug)]
pub(crate) struct Records {
    /// App data and local data.
    folders: (PathBuf, PathBuf),
    store: OnceLock<Result<RecordStore, StoreError>>,
}

pub(crate) const UNAVAILABLE: &str = "Saved records could not be opened. Nothing was deleted.";

/// Blocking work reached from async code: a multi-thread runtime moves its other
/// tasks off this thread meanwhile.
fn off_runtime<T>(work: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current() {
        Ok(runtime) if runtime.runtime_flavor() == RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(work)
        }
        _ => work(),
    }
}

impl Records {
    pub(crate) fn open(app_data: &Path, local_data: &Path) -> Records {
        Records {
            folders: (app_data.to_path_buf(), local_data.to_path_buf()),
            store: OnceLock::new(),
        }
    }

    /// No data folder to keep a store in.
    pub(crate) fn without_folder(detail: String) -> Records {
        Records {
            folders: Default::default(),
            store: OnceLock::from(Err(StoreError::Failed(detail))),
        }
    }

    pub(crate) fn store(&self) -> Result<&RecordStore, &StoreError> {
        let (app_data, local_data) = &self.folders;
        self.store
            .get_or_init(|| RecordStore::open(app_data, local_data))
            .as_ref()
    }

    /// As [`crate::record_export::edited_input`], off the async threads.
    pub(crate) fn edited_input(&self, txt: &Path) -> Option<TranscriptInput> {
        off_runtime(|| crate::record_export::edited_input(self.store().ok()?, txt))
    }

    /// The journal line of a store that did not open. Opens it on first use.
    pub(crate) fn unavailable(&self) -> Option<String> {
        off_runtime(|| {
            let reason = self.store().err()?;
            Some(format!("{UNAVAILABLE} ({reason})"))
        })
    }

    /// As [`RecordStore::text_changed_outside`]; a store that did not open knows nothing.
    pub(crate) fn text_changed_outside(&self, txt: &Path) -> bool {
        off_runtime(|| {
            self.store()
                .is_ok_and(|store| store.text_changed_outside(txt))
        })
    }

    /// The job wrote these files: no earlier record is their text any more.
    pub(crate) fn release(&self, written: &[&Path]) {
        off_runtime(|| {
            // A store that did not open shows no record.
            if let Ok(store) = self.store() {
                store.release(written);
            }
        });
    }

    /// Keeps the record of a finished track. The result files are already
    /// written, so a failure is a journal line and never the job's error.
    /// The id of the record made, when one was.
    pub(crate) fn save_from_job(
        &self,
        sink: &SinkHandle,
        job_id: &str,
        record: NewRecord,
    ) -> Option<String> {
        // A silent track has nothing to keep.
        if record.cues.cues.is_empty() {
            return None;
        }
        let saved = match self.unavailable() {
            Some(line) => Err(line),
            None => off_runtime(|| {
                let store = self.store().map_err(|e| e.to_string())?;
                store
                    .create_from_job(record)
                    .map_err(|e| format!("This record was not saved: {e}"))
            }),
        };
        saved
            .map_err(|line| emit_pipeline_text(sink, job_id, "record", &line))
            .ok()
    }

    /// As [`RecordStore::attach_audio`], off the async threads.
    pub(crate) fn attach_audio(&self, id: &str, made: &Path) -> Result<(), String> {
        off_runtime(|| {
            let store = self.store().map_err(|e| e.to_string())?;
            store.attach_audio(id, made).map_err(|e| e.to_string())
        })
    }
}

/// What `open_record_for_item` answers: the record of the `.txt` a finished row
/// shows. `path` comes from the window, so only the `.txt` of a record is looked up.
pub(crate) fn record_to_show(
    store: &RecordStore,
    item_id: &str,
    track: u32,
    path: Option<&str>,
    results: Option<&str>,
    stored: Option<&str>,
) -> Result<Option<String>, StoreError> {
    let Some(path) = path else {
        return store.open_for_item(item_id, track, None);
    };
    // A file that is gone is still looked up by its name; a path that is not
    // the text of a record shows none.
    let shown = match text_file(path, results, stored) {
        Ok(real) => Some(real),
        Err(Refusal::Missing) => plain_path(path).ok(),
        Err(_) => None,
    };
    match shown {
        Some(txt) => store.open_for_item(item_id, track, Some(&txt)),
        None => Ok(None),
    }
}

pub(crate) struct RecordStore {
    conn: Mutex<Connection>,
    media_root: PathBuf,
    app_data: PathBuf,
    /// Text files written anew that the database could not be told about.
    released: Mutex<HashSet<String>>,
    /// See [`RecordStore::audio_epoch`].
    audio_deletions: Mutex<HashMap<String, u64>>,
}

impl std::fmt::Debug for RecordStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordStore")
            .field("media_root", &self.media_root)
            .finish_non_exhaustive()
    }
}

impl RecordStore {
    /// Opens (or creates) the store. A database this build cannot use is not
    /// written to in any way.
    pub(crate) fn open(app_data: &Path, local_data: &Path) -> Result<Self, StoreError> {
        let path = db_path(app_data);
        if path.exists() {
            check_usable(&path)?;
        } else {
            fs::create_dir_all(app_data)
                .map_err(|e| StoreError::Failed(format!("create records db dir: {e}")))?;
        }
        let conn = Connection::open(&path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        // A database that cannot be written still opens for reading.
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.pragma_update(None, "recursive_triggers", true)?;
        migrate(&conn)?;
        Ok(RecordStore {
            conn: Mutex::new(conn),
            media_root: local_data.join("records"),
            app_data: app_data.to_path_buf(),
            released: Mutex::default(),
            audio_deletions: Mutex::default(),
        })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        // A poisoned lock left no half-written data: writes are transactions.
        self.conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn create_from_job(&self, record: NewRecord) -> Result<String, StoreError> {
        self.commit(Draft::prepare(record))
    }

    /// Inserts a prepared record in one transaction. An earlier record of the
    /// same `.txt` gives up the path and stays (design I8).
    pub(crate) fn commit(&self, draft: Draft) -> Result<String, StoreError> {
        if draft.record.cues.cues.is_empty() {
            return Err(StoreError::Empty);
        }
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        insert(&tx, &draft)?;
        tx.commit()?;
        self.released().remove(&draft.txt_key);
        Ok(draft.id)
    }

    /// Whether a record was published to this file, whatever became of it.
    pub(crate) fn holds_text(&self, txt: &Path) -> Result<bool, StoreError> {
        let key = path_key(txt);
        Ok(self.released().contains(&key) || holder_of(&self.conn(), &key)?.is_some())
    }

    /// The folders the app keeps its own data in: settings, queue and the
    /// records database in the first, the records' media in the second.
    pub(crate) fn own_folders(&self) -> Vec<PathBuf> {
        let mut folders = vec![self.app_data.clone()];
        folders.extend(self.media_root.parent().map(Path::to_path_buf));
        folders
    }

    /// The `.txt` a record was published to, while it is still the record's.
    pub(crate) fn text_file_of(&self, id: &str) -> Result<Option<String>, StoreError> {
        self.conn()
            .query_row("SELECT txt_path FROM records WHERE id = ?1", [id], |row| row.get(0))
            .optional()?
            .ok_or(StoreError::NotFound)
    }

    /// Whether the text file a record was published to was changed outside the
    /// app (ADR 0010). No record owns the file, or the file is gone: not known
    /// to be changed, behave as before. A record owns it but its hash differs
    /// from the one noted at publication — or none was ever noted, so we cannot
    /// prove the file is still ours — count it as changed and keep it, matching
    /// the `Update the text file` command.
    pub(crate) fn text_changed_outside(&self, txt: &Path) -> bool {
        let key = path_key(txt);
        if self.released().contains(&key) {
            return false;
        }
        let published: Option<Option<String>> = self
            .conn()
            .query_row(
                "SELECT txt_sha256 FROM records WHERE txt_path = ?1 LIMIT 1",
                [&key],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten();
        match (published, crate::timed_transcript::sha256_file_hex(txt).ok()) {
            // No record owns this file, or the file is gone: not known changed.
            (None, _) | (_, None) => false,
            // A record owns it: changed unless the file still hashes to the
            // hash noted at publication (a missing noted hash never matches).
            (Some(noted), Some(now)) => noted.as_deref() != Some(now.as_str()),
        }
    }

    /// The text file of a record and the hash noted for it at publication.
    pub(crate) fn text_file_state(
        &self,
        id: &str,
    ) -> Result<(Option<String>, Option<String>), StoreError> {
        self.conn()
            .query_row(
                "SELECT txt_path, txt_sha256 FROM records WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or(StoreError::NotFound)
    }

    /// The record's text file now holds what the app wrote: note its hash.
    pub(crate) fn note_text_hash(&self, id: &str, sha256: &str) -> Result<(), StoreError> {
        self.conn().execute(
            "UPDATE records SET txt_sha256 = ?1 WHERE id = ?2",
            params![sha256, id],
        )?;
        Ok(())
    }

    /// The record of a text file, when its text was changed in the app and the
    /// file is still the published one: the screen then shows the record's text.
    pub(crate) fn edited_doc_of(&self, txt: &Path) -> Result<Option<RecordDoc>, StoreError> {
        let key = path_key(txt);
        let now = crate::timed_transcript::sha256_file_hex(txt).ok();
        if self.released().contains(&key) {
            return Ok(None);
        }
        let found: Option<(String, Option<String>)> = self
            .conn()
            .query_row(
                "SELECT id, txt_sha256 FROM records WHERE txt_path = ?1 AND revision > 0",
                [&key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        match found {
            Some((_, published)) if now.is_some() && published.is_some() && now != published => {
                Ok(None)
            }
            Some((id, _)) => self.read(&id).map(Some),
            None => Ok(None),
        }
    }

    /// Keeps the record of a text made before 3.0, once: a file that already has
    /// one, also one made meanwhile, keeps that one. `txt_sha256` is of the
    /// bytes the record was read from: the file may have changed since.
    pub(crate) fn import_legacy(
        &self,
        record: NewRecord,
        txt_sha256: String,
    ) -> Result<String, StoreError> {
        if record.cues.cues.is_empty() {
            return Err(StoreError::Empty);
        }
        let draft = Draft::of(record, Some(txt_sha256));
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        if let Some(id) = holder_of(&tx, &draft.txt_key)? {
            return Ok(id);
        }
        insert(&tx, &draft)?;
        tx.commit()?;
        Ok(draft.id)
    }

    /// The records of a queue row, newest first.
    pub(crate) fn list(&self, queue_item_id: &str) -> Result<Vec<RecordSummary>, StoreError> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT id, track, title, made_by, created_at, revision FROM records
             WHERE queue_item_id = ?1 ORDER BY created_at DESC, rowid DESC",
        )?;
        let rows = statement.query_map([queue_item_id], |row| {
            Ok(RecordSummary {
                id: row.get(0)?,
                track: row.get(1)?,
                title: row.get(2)?,
                made_by: row.get(3)?,
                created_at: row.get(4)?,
                revision: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn released(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.released
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The records of these files give up their paths and stay (design I8).
    pub(crate) fn release(&self, written: &[&Path]) {
        for path in written {
            let txt_key = path_key(path);
            let told = self.conn().execute(
                "UPDATE records SET txt_path = NULL WHERE txt_path = ?1",
                [&txt_key],
            );
            // Kept in memory for this run; after a restart the hash of the
            // bytes still tells a changed file (see `open_for_item`).
            if told.is_err() {
                self.released().insert(txt_key);
            }
        }
    }

    /// Which record a row shows. With a file, only the record of that `.txt`,
    /// which then belongs to this row (the row was removed and added again, or
    /// the result was reused), and only while the file is the one the record
    /// published: a row's older record is never the text of another file.
    /// Without a file, the row's own newest one of the track.
    pub(crate) fn open_for_item(
        &self,
        queue_item_id: &str,
        track: u32,
        txt: Option<&Path>,
    ) -> Result<Option<String>, StoreError> {
        let Some(txt) = txt else {
            return Ok(self
                .conn()
                .query_row(
                    "SELECT id FROM records WHERE queue_item_id = ?1 AND track = ?2
                     ORDER BY created_at DESC, rowid DESC LIMIT 1",
                    params![queue_item_id, track],
                    |row| row.get(0),
                )
                .optional()?);
        };
        // Both look at the disk: done before the lock. No hash: the file is gone.
        let txt_key = path_key(txt);
        let now = crate::timed_transcript::sha256_file_hex(txt).ok();
        if self.released().contains(&txt_key) {
            return Ok(None);
        }
        let conn = self.conn();
        let holder = conn
            .query_row(
                "SELECT id, txt_sha256 FROM records WHERE txt_path = ?1",
                [&txt_key],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .optional()?;
        let Some((id, published)) = holder else {
            return Ok(None);
        };
        if now.is_some() && published.is_some() && now != published {
            return Ok(None);
        }
        // A store that cannot be written still shows the record.
        let _ = conn.execute(
            "UPDATE records SET queue_item_id = ?1 WHERE id = ?2",
            params![queue_item_id, id],
        );
        Ok(Some(id))
    }

    pub(crate) fn read(&self, id: &str) -> Result<RecordDoc, StoreError> {
        let conn = self.conn();
        // One snapshot: a second window may write meanwhile.
        let tx = conn.unchecked_transaction()?;
        let mut doc = tx
            .query_row(
                "SELECT queue_item_id, track, title, source_kind, source, language, made_by,
                        duration_ms, created_at, revision,
                        (SELECT has_times FROM recognitions WHERE id = current_recognition_id),
                        (SELECT json_extract(provenance_json, '$.paragraphBreak')
                         FROM recognitions WHERE id = current_recognition_id)
                 FROM records WHERE id = ?1",
                [id],
                |row| {
                    Ok(RecordDoc {
                        id: id.to_string(),
                        queue_item_id: row.get(0)?,
                        track: row.get(1)?,
                        title: row.get(2)?,
                        source_kind: row.get(3)?,
                        source: row.get(4)?,
                        language: row.get(5)?,
                        made_by: row.get(6)?,
                        duration_ms: row.get::<_, Option<i64>>(7)?.map(|v| v as u64),
                        created_at: row.get(8)?,
                        revision: row.get(9)?,
                        can_undo: false,
                        can_redo: false,
                        has_times: row.get::<_, Option<bool>>(10)?.unwrap_or(false),
                        audio_bytes: None,
                        has_audio_copy: false,
                        speakers: Vec::new(),
                        phrases: Vec::new(),
                        paragraphs: Vec::new(),
                        paragraph_break: row.get(11)?,
                    })
                },
            )
            .optional()?
            .ok_or(StoreError::NotFound)?;

        let mut statement = tx.prepare(
            "SELECT id, name, ordinal FROM speakers WHERE record_id = ?1 ORDER BY ordinal, id",
        )?;
        doc.speakers = statement
            .query_map([id], |row| {
                Ok(Speaker {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    ordinal: row.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;

        // A lost phrase comes from one recognised span; its facts are read there.
        let mut statement = tx.prepare(
            "SELECT p.id, p.kind, p.start_ms, p.end_ms, p.text, p.speaker_id,
                    CASE WHEN p.kind = 'lost' THEN
                        (SELECT r.lost_json FROM recognition_phrases r
                         WHERE r.recognition_id = json_extract(p.sources, '$[0][0]')
                           AND r.seq = json_extract(p.sources, '$[0][1]'))
                    END
             FROM phrases p WHERE p.record_id = ?1 ORDER BY p.ord, p.id",
        )?;
        doc.phrases = statement
            .query_map([id], |row| {
                let lost: Option<LostFacts> = row
                    .get::<_, Option<String>>(6)?
                    .and_then(|json| serde_json::from_str(&json).ok());
                let text = match &lost {
                    Some(span) if span.unrecoverable => {
                        unrecoverable_loop_marker(span.from_ms, span.to_ms)
                    }
                    Some(span) => lost_loop_marker(span.from_ms, span.to_ms),
                    None => row.get(4)?,
                };
                Ok(Phrase {
                    id: row.get(0)?,
                    kind: row.get(1)?,
                    start_ms: row.get::<_, Option<i64>>(2)?.map(|v| v as u64),
                    end_ms: row.get::<_, Option<i64>>(3)?.map(|v| v as u64),
                    text,
                    speaker_id: row.get(5)?,
                    lost,
                })
            })?
            .collect::<Result<_, _>>()?;
        doc.paragraphs = paragraphs(&doc.phrases);
        (doc.can_undo, doc.can_redo) = edit::history(&tx, id)?;
        doc.audio_bytes = self.kept_bytes(&tx, id)?;
        doc.has_audio_copy = self.media_root.join(id).join(AUDIO_FILE).is_file();
        Ok(doc)
    }

    /// The size of what the record keeps to be heard: its saved audio and its
    /// playback copy. A file removed outside the app is not counted.
    fn kept_bytes(&self, conn: &Connection, id: &str) -> Result<Option<u64>, StoreError> {
        let folder = self.media_root.join(id);
        let sizes: Vec<u64> = conn
            .prepare(
                "SELECT rel_path FROM media WHERE record_id = ?1 AND role IN ('audio', 'playback')",
            )?
            .query_map([id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter_map(|name| fs::metadata(folder.join(name)).ok())
            .map(|meta| meta.len())
            .collect();
        Ok((!sizes.is_empty()).then(|| sizes.iter().sum()))
    }

    /// As in [`RecordDoc::audio_bytes`].
    pub(crate) fn saved_bytes(&self, id: &str) -> Result<Option<u64>, StoreError> {
        self.kept_bytes(&self.conn(), id)
    }

    /// Moves a finished audio copy into the record's folder.
    pub(crate) fn attach_audio(&self, id: &str, made: &Path) -> Result<(), StoreError> {
        // Only an id that names a record becomes a folder name.
        self.exists(id)?;
        let failed = |e: std::io::Error| StoreError::Failed(format!("save audio: {e}"));
        let folder = self.media_root.join(id);
        fs::create_dir_all(&folder).map_err(failed)?;
        let target = folder.join(AUDIO_FILE);
        // Moved before the lock.
        move_file(made, &target).map_err(failed)?;
        let bytes = fs::metadata(&target).map_err(failed)?.len() as i64;
        let added = self.conn().execute(
            "INSERT OR REPLACE INTO media (record_id, role, rel_path, bytes, created_at)
             VALUES (?1, 'audio', ?2, ?3, ?4)",
            params![
                id,
                AUDIO_FILE,
                bytes,
                Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
            ],
        );
        if let Err(e) = added {
            let _ = fs::remove_file(&target);
            return Err(e.into());
        }
        Ok(())
    }

    /// Counts the deletions of a record's audio, so that a copy still being
    /// made when "Delete audio" was pressed does not come back after it.
    pub(crate) fn audio_epoch(&self, id: &str) -> u64 {
        self.deletions().get(id).copied().unwrap_or(0)
    }

    fn deletions(&self) -> MutexGuard<'_, HashMap<String, u64>> {
        self.audio_deletions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Moves a finished playback copy into the record's folder, in place of the
    /// one before it. `epoch` is [`Self::audio_epoch`] from before the work.
    pub(crate) fn attach_playback(
        &self,
        id: &str,
        made: &Path,
        name: &str,
        epoch: u64,
    ) -> Result<(), StoreError> {
        self.exists(id)?;
        let failed = |e: std::io::Error| StoreError::Failed(format!("save playback copy: {e}"));
        let folder = self.media_root.join(id);
        fs::create_dir_all(&folder).map_err(failed)?;
        // Moved before the lock, under a name no row uses yet.
        let part = folder.join(format!("{name}.part"));
        move_file(made, &part).map_err(failed)?;
        let conn = self.conn();
        if epoch != self.audio_epoch(id) {
            let _ = fs::remove_file(&part);
            return Err(StoreError::Failed("the audio was deleted meanwhile".into()));
        }
        let placed = (|| {
            remove_media(&conn, &folder, id, &["playback"])?;
            let target = folder.join(name);
            fs::rename(&part, &target).map_err(failed)?;
            let bytes = fs::metadata(&target).map_err(failed)?.len() as i64;
            conn.execute(
                "INSERT INTO media (record_id, role, rel_path, bytes, created_at)
                 VALUES (?1, 'playback', ?2, ?3, ?4)",
                params![
                    id,
                    name,
                    bytes,
                    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
                ],
            )?;
            Ok(())
        })();
        let _ = fs::remove_file(&part);
        placed
    }

    /// What a file found again must agree with; `None` when the record never
    /// had an original of its own.
    pub(crate) fn original_of(&self, id: &str) -> Result<Option<OriginalFacts>, StoreError> {
        let (path, size, duration) = self
            .conn()
            .query_row(
                "SELECT media_path, media_size, duration_ms FROM records WHERE id = ?1",
                [id],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<i64>>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                    ))
                },
            )
            .optional()?
            .ok_or(StoreError::NotFound)?;
        Ok(path.zip(size).map(|(path, size)| OriginalFacts {
            path: PathBuf::from(path),
            size,
            duration_ms: duration.map(|v| v as u64),
        }))
    }

    /// Points the record at its original where it lies now.
    pub(crate) fn relocate(&self, id: &str, path: &Path) -> Result<(), StoreError> {
        let (path, size, mtime) = media_facts(path)
            .ok_or_else(|| StoreError::Failed("the file is gone".to_string()))?;
        self.conn().execute(
            "UPDATE records SET media_path = ?1, media_size = ?2, media_mtime = ?3 WHERE id = ?4",
            params![path, size, mtime, id],
        )?;
        Ok(())
    }

    /// Removes the sound the record keeps, the playback copy included. The
    /// text and its times stay.
    /// The paths of the removed files, so that the window's allowance for them is
    /// taken back (`forbid_file`).
    pub(crate) fn delete_audio(&self, id: &str) -> Result<Vec<PathBuf>, StoreError> {
        self.exists(id)?;
        let paths = self.kept_sound_paths(id)?;
        let conn = self.conn();
        *self.deletions().entry(id.to_string()).or_default() += 1;
        remove_media(&conn, &self.media_root.join(id), id, &["audio", "playback"])?;
        Ok(paths)
    }

    /// Where the media of a record lies, as stored. Nothing is checked here:
    /// see `record_media`.
    pub(crate) fn media_files(&self, id: &str) -> Result<MediaFiles, StoreError> {
        let conn = self.conn();
        let (path, size, mtime, kept) = conn
            .query_row(
                "SELECT media_path, media_size, media_mtime, kept_video_path
                 FROM records WHERE id = ?1",
                [id],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<i64>>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                },
            )
            .optional()?
            .ok_or(StoreError::NotFound)?;
        let audio: Option<String> = conn
            .query_row(
                "SELECT rel_path FROM media WHERE record_id = ?1 AND role = 'audio'",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        let playback: Option<String> = conn
            .query_row(
                "SELECT rel_path FROM media WHERE record_id = ?1 AND role = 'playback'",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        let folder = self.media_root.join(id);
        Ok(MediaFiles {
            original: match (path, size, mtime) {
                (Some(path), Some(size), Some(mtime)) => Some((PathBuf::from(path), size, mtime)),
                _ => None,
            },
            kept_video: kept.map(PathBuf::from),
            audio: audio.map(|name| (folder.join(name), folder.clone())),
            playback: playback.map(|name| (folder.join(name), folder)),
        })
    }

    /// The local source of an imported record that got no media when it was
    /// made: ffprobe may have been missing then.
    pub(crate) fn unprobed_source(&self, id: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn()
            .query_row(
                "SELECT source FROM records WHERE id = ?1 AND made_by = 'imported'
                 AND source_kind = 'local' AND media_path IS NULL",
                [id],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Gives a record the media a later probe found.
    pub(crate) fn set_media(
        &self,
        id: &str,
        path: &Path,
        duration_ms: Option<u64>,
    ) -> Result<(), StoreError> {
        let Some((path, size, mtime)) = media_facts(path) else {
            return Ok(());
        };
        self.conn().execute(
            "UPDATE records SET media_path = ?1, media_size = ?2, media_mtime = ?3,
                 duration_ms = COALESCE(duration_ms, ?4)
             WHERE id = ?5 AND media_path IS NULL",
            params![path, size, mtime, duration_ms.map(|v| v as i64), id],
        )?;
        Ok(())
    }

    fn exists(&self, id: &str) -> Result<(), StoreError> {
        self.conn()
            .query_row("SELECT 1 FROM records WHERE id = ?1", [id], |_| Ok(()))
            .optional()?
            .ok_or(StoreError::NotFound)
    }

    /// The record as plain text for the clipboard (design §4).
    pub(crate) fn clipboard_text(
        &self,
        id: &str,
        stamps: bool,
        speaker_label: &str,
        lost_label: &str,
    ) -> Result<String, StoreError> {
        Ok(plain_text(&self.read(id)?, stamps, speaker_label, lost_label))
    }

    /// Removes the record, all its rows and its folder (card 165). The result
    /// files are not the store's and are never touched. The paths of the sound
    /// files removed, to take back the window's allowance for them.
    pub(crate) fn delete_record(&self, id: &str) -> Result<Vec<PathBuf>, StoreError> {
        let mut paths = self.kept_sound_paths(id)?;
        // The key frames go with the folder; the window's allowance for them too.
        paths.extend(frame_files(&self.media_root.join(id).join(FRAMES_DIR)));
        let removed = {
            let conn = self.conn();
            // A copy still being made must not come back after this.
            *self.deletions().entry(id.to_string()).or_default() += 1;
            conn.execute("DELETE FROM records WHERE id = ?1", [id])?
        };
        if removed == 0 {
            return Err(StoreError::NotFound);
        }
        // The id named a row, so it is one the store made.
        match fs::remove_dir_all(self.media_root.join(id)) {
            Ok(()) => Ok(paths),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(paths),
            Err(e) => Err(StoreError::Failed(format!("delete record files: {e}"))),
        }
    }
}

/// The folder of a record's key frames (card 166), inside the record's own
/// folder: it is counted in the size and removed with the record (card 165).
pub(crate) const FRAMES_DIR: &str = "frames";

/// A key frame of a record: the time in the video and the file. The time is the
/// name of the file (`000012345.jpg` = 12.345 s), so that it survives a restart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KeyFrame {
    pub ms: u64,
    pub path: String,
}

/// The `<ms>.jpg` files of a frames folder, by time.
fn frame_files(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<(u64, PathBuf)> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|e| e.file_type().is_ok_and(|kind| kind.is_file()))
                .filter_map(|e| {
                    let path = e.path();
                    let ms = path.file_stem()?.to_str()?.parse::<u64>().ok()?;
                    (path.extension()? == "jpg").then_some((ms, path))
                })
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found.into_iter().map(|(_, path)| path).collect()
}

impl RecordStore {
    /// The key frames the record has, by time. A record without any has none.
    pub(crate) fn key_frames(&self, id: &str) -> Result<Vec<KeyFrame>, StoreError> {
        self.exists(id)?;
        Ok(frame_files(&self.media_root.join(id).join(FRAMES_DIR))
            .into_iter()
            .filter_map(|path| {
                let ms = path.file_stem()?.to_str()?.parse().ok()?;
                Some(KeyFrame { ms, path: path.to_string_lossy().into_owned() })
            })
            .collect())
    }

    /// Replaces the record's key frames by the `<ms>.jpg` files of `made`. The
    /// record must still exist: one deleted meanwhile gets no folder back.
    pub(crate) fn attach_frames(&self, id: &str, made: &Path) -> Result<(), StoreError> {
        self.exists(id)?;
        let failed = |e: std::io::Error| StoreError::Failed(format!("save key frames: {e}"));
        let folder = self.media_root.join(id);
        let target = folder.join(FRAMES_DIR);
        fs::create_dir_all(&folder).map_err(failed)?;
        match fs::remove_dir_all(&target) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(failed(e)),
        }
        fs::create_dir_all(&target).map_err(failed)?;
        for path in frame_files(made) {
            let Some(name) = path.file_name() else { continue };
            if let Err(e) = move_file(&path, &target.join(name)) {
                let _ = fs::remove_dir_all(&target);
                return Err(failed(e));
            }
        }
        Ok(())
    }

    /// The video of a record that key frames can be made from.
    pub(crate) fn frames_source(
        &self,
        id: &str,
        results: Option<&str>,
    ) -> Result<Option<PathBuf>, StoreError> {
        Ok(crate::record_media::video_source(&self.media_files(id)?, results))
    }
}

/// Moves a file; a rename does not cross drives, then it is copied.
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    if let Err(e) = fs::copy(from, to) {
        let _ = fs::remove_file(to);
        return Err(e);
    }
    let _ = fs::remove_file(from);
    Ok(())
}

/// Removes the files and rows of these roles. The files first: a row whose file
/// stayed (held open) can be tried again.
fn remove_media(
    conn: &Connection,
    folder: &Path,
    id: &str,
    roles: &[&str],
) -> Result<(), StoreError> {
    for role in roles {
        let kept: Vec<String> = conn
            .prepare("SELECT rel_path FROM media WHERE record_id = ?1 AND role = ?2")?
            .query_map([id, role], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        for name in kept {
            match fs::remove_file(folder.join(name)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(StoreError::Failed(format!("delete audio: {e}"))),
            }
        }
        conn.execute(
            "DELETE FROM media WHERE record_id = ?1 AND role = ?2",
            [id, role],
        )?;
    }
    Ok(())
}

fn holder_of(conn: &Connection, txt_key: &str) -> Result<Option<String>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT id FROM records WHERE txt_path = ?1",
            [txt_key],
            |row| row.get(0),
        )
        .optional()?)
}

/// Looks at an existing database read-only, before anything (journal mode
/// included) is changed, so that one this build must not use stays byte for
/// byte as it was.
fn check_usable(path: &Path) -> Result<(), StoreError> {
    // Only what SQLite itself calls damage is damage: a locked or unreachable
    // file may well be whole.
    let failed = |e: rusqlite::Error| match e.sqlite_error_code() {
        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt) => {
            StoreError::Broken(e.to_string())
        }
        _ => StoreError::from(e),
    };
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(failed)?;
    conn.busy_timeout(Duration::from_secs(5)).map_err(failed)?;
    let found: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(failed)?;
    if found > VERSION {
        return Err(StoreError::Newer {
            found,
            known: VERSION,
        });
    }
    let (tables, ours): (i64, i64) = conn
        .query_row(
            "SELECT COUNT(*), COUNT(CASE WHEN name = 'records' THEN 1 END)
             FROM sqlite_master WHERE type = 'table'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(failed)?;
    // Version 0 is a file we have not written yet, so it must hold nothing.
    let foreign = if found == 0 { tables > 0 } else { ours == 0 };
    if foreign {
        return Err(StoreError::Foreign);
    }
    let verdict: String = conn
        .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
        .map_err(failed)?;
    if verdict != "ok" {
        return Err(StoreError::Broken(verdict));
    }
    Ok(())
}

/// Step by step to [`VERSION`], each step in its own transaction.
fn migrate(conn: &Connection) -> Result<(), StoreError> {
    let found: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if found < 1 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(SCHEMA_V1)?;
        tx.pragma_update(None, "user_version", 1)?;
        tx.commit()?;
    }
    Ok(())
}

fn insert(tx: &Transaction<'_>, draft: &Draft) -> Result<(), StoreError> {
    let record = &draft.record;
    let id = &draft.id;
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    // Card 153: a phrase keeps no time that cannot be true.
    let mut cues = record.cues.cues.clone();
    let approx = crate::phrase_times::guard(&mut cues, &record.collapsed, record.duration_ms);
    // Card 170: and the times are moved to the sound, where there is a map of it.
    let mut words = record.words.clone();
    if let Some(sound) = &record.sound {
        crate::phrase_snap::snap(&mut cues, &mut words, &approx, &sound.map, sound.vad, &sound.real);
    }
    let cues = &cues;
    let voices = source_voices(cues);
    let (media_path, media_size, media_mtime) = match &draft.media_facts {
        Some((path, size, mtime)) => (Some(path), Some(size), Some(mtime)),
        None => (None, None, None),
    };

    tx.execute(
        "UPDATE records SET txt_path = NULL WHERE txt_path = ?1",
        [&draft.txt_key],
    )?;
    tx.execute(
        "INSERT INTO records (id, queue_item_id, track, title, source_kind, source,
             media_path, media_size, media_mtime, txt_path, txt_sha256, language, made_by,
             duration_ms, next_phrase_id, next_speaker_id, created_at, kept_video_path)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
        params![
            id,
            record.queue_item_id,
            record.track,
            record.title,
            match record.source_kind {
                SourceKindOfRecord::Local => "local",
                SourceKindOfRecord::Link => "link",
            },
            record.source,
            media_path,
            media_size,
            media_mtime,
            draft.txt_key,
            draft.txt_sha256,
            record.language,
            record.made_by.as_str(),
            record.duration_ms.map(|v| v as i64),
            cues.len() as i64 + 1,
            voices.len() as i64 + 1,
            now,
            record.kept_video.as_deref().map(|p| p.to_string_lossy().into_owned()),
        ],
    )?;

    let subtitles = record.made_by == MadeBy::Subtitles;
    let imported = record.made_by == MadeBy::Imported;
    let has_times = !cues
        .iter()
        .any(|cue| matches!(cue, RecordCue::Untimed { .. }));
    let kind = match (record.made_by, has_times) {
        (MadeBy::Subtitles, _) => "subtitles",
        (MadeBy::Imported, true) => "imported-vtt",
        (MadeBy::Imported, false) => "imported-text",
        _ => "asr",
    };
    tx.execute(
        "INSERT INTO recognitions (record_id, kind, engine, model, language, has_times,
             provenance_json, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
            id,
            kind,
            record.engine,
            record.model,
            record.language,
            has_times,
            record.provenance_json,
            now,
        ],
    )?;
    let recognition = tx.last_insert_rowid();
    tx.execute(
        "UPDATE records SET current_recognition_id = ?1 WHERE id = ?2",
        params![recognition, id],
    )?;

    let separation = if voices.is_empty() {
        None
    } else {
        tx.execute(
            "INSERT INTO separations (record_id, method, created_at) VALUES (?1, ?2, ?3)",
            params![id, record.voices_from.method(), now],
        )?;
        Some(tx.last_insert_rowid())
    };
    for (index, label) in voices.iter().enumerate() {
        let number = index as i64 + 1;
        // Voices of subtitles and of a published `.vtt` are names; decoder
        // labels are not.
        tx.execute(
            "INSERT INTO speakers (record_id, id, name, ordinal, from_separation, from_label)
             VALUES (?1,?2,?3,?2,?4,?5)",
            params![id, number, (subtitles || imported).then_some(label), separation, label],
        )?;
    }

    for (index, cue) in cues.iter().enumerate() {
        let seq = index as i64;
        let number = seq + 1;
        let voice = voice_of(cue);
        let (kind, start_ms, end_ms, text, lost) = match cue {
            RecordCue::Speech {
                start_ms,
                end_ms,
                text,
                ..
            } => {
                let body = extract_voice_speaker(text).1;
                let body = if subtitles {
                    clean_inline_tags(&body)
                } else {
                    body
                };
                let text = body.trim().to_string();
                ("speech", Some(*start_ms), Some(*end_ms), text, None)
            }
            RecordCue::Untimed { text } => ("speech", None, None, text.clone(), None),
            RecordCue::Lost {
                from_ms,
                to_ms,
                cue_from_ms,
                cue_to_ms,
                unrecoverable,
            } => {
                let span = LostFacts {
                    from_ms: *from_ms,
                    to_ms: *to_ms,
                    unrecoverable: *unrecoverable,
                };
                let json = serde_json::to_string(&span)
                    .map_err(|e| StoreError::Failed(format!("lost span: {e}")))?;
                let (start, end) = (Some(*cue_from_ms), Some(*cue_to_ms));
                ("lost", start, end, String::new(), Some(json))
            }
        };
        let (start_ms, end_ms) = (start_ms.map(|v| v as i64), end_ms.map(|v| v as i64));
        // The words of a phrase whose time was made up have no true times.
        let words = words
            .get(index)
            .filter(|words| !words.is_empty() && !approx[index])
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| StoreError::Failed(format!("words: {e}")))?;
        tx.execute(
            "INSERT INTO recognition_phrases (recognition_id, seq, kind, start_ms, end_ms, text,
                 lost_json, voice, words_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                recognition,
                seq,
                kind,
                start_ms,
                end_ms,
                text,
                lost,
                voice,
                words
            ],
        )?;
        let speaker = voice
            .as_ref()
            .and_then(|label| voices.iter().position(|v| v == label))
            .map(|position| position as i64 + 1);
        tx.execute(
            "INSERT INTO phrases (record_id, id, ord, kind, start_ms, end_ms, text, speaker_id,
                 sources, time_approx) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![
                id,
                number,
                number as f64,
                kind,
                start_ms,
                end_ms,
                text,
                speaker,
                format!("[[{recognition},{seq}]]"),
                approx[index],
            ],
        )?;
        if let (Some(separation), Some(label)) = (separation, &voice) {
            tx.execute(
                "INSERT INTO separation_turns (separation_id, start_ms, end_ms, label)
                 VALUES (?1,?2,?3,?4)",
                params![separation, start_ms, end_ms, label],
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "record_store_tests.rs"]
mod tests;
