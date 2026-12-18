//! Card 158: the split of one speaker in two, on a real database file and stand-in programs.
//! The "voices" are loudness: the stand-in decoder makes a track in which the phrases of one
//! voice are quiet and those of the other are loud, and the stand-in extractor gives a vector by
//! listening to the very sound of the phrase it is given. So the cutting of the phrases is
//! tested too. The real vectors (fbank and the model) are tested in `voice_embed_tests`.

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::record_store::{MadeBy, NewRecord, RecordDoc, SourceKindOfRecord, VoicesFrom};
use crate::transcript_cleanup::{RecordCue, RecordCues};

const QUIET: i16 = 1_000;
const LOUD: i16 = 9_000;
/// Each phrase is 2 s, one every 3 s: phrases 2, 5 and 8 (by place) are the other voice, in
/// three turns.
const OTHER: [usize; 3] = [2, 5, 8];
const COUNT: usize = 9;

fn track(other: &[usize]) -> Vec<i16> {
    let mut samples = vec![0i16; (COUNT * 3) * 16_000];
    for i in 0..COUNT {
        let level = if other.contains(&i) { LOUD } else { QUIET };
        for s in &mut samples[i * 48_000..i * 48_000 + 32_000] {
            *s = level;
        }
    }
    samples
}

struct Decoder {
    other: Vec<usize>,
}

fn decoder() -> Decoder {
    Decoder { other: OTHER.to_vec() }
}

#[async_trait]
impl super::Decoder for Decoder {
    async fn to_wav(&self, audio: &Path, dest: &Path, _cancel: &CancellationToken) -> Result<(), SeparationError> {
        assert!(audio.is_file(), "the decoder gets the record's audio");
        crate::wav16::write(dest, &track(&self.other)).map_err(SeparationError::Failed)
    }
}

/// Listens to the sound of each phrase: the loud voice is the first axis of a vector, the quiet
/// one the second.
struct Ears {
    asked: Mutex<Vec<Vec<(u64, u64)>>>,
}

#[async_trait]
impl EmbeddingExtractor for Ears {
    async fn embed(
        &self,
        samples: Arc<Vec<i16>>,
        spans: &[Span],
        _cancel: &CancellationToken,
        progress: &(dyn Fn(f32) + Send + Sync),
    ) -> Result<Vec<Option<Vec<f32>>>, SeparationError> {
        self.asked.lock().unwrap().push(spans.iter().map(|s| (s.start_ms, s.end_ms)).collect());
        progress(100.0);
        Ok(spans
            .iter()
            .map(|s| {
                let from = (s.start_ms * 16) as usize;
                let to = ((s.end_ms * 16) as usize).min(samples.len());
                let peak = samples[from..to].iter().map(|v| v.abs()).max().unwrap_or(0);
                Some(if peak > 5_000 { vec![1.0, 0.0] } else { vec![0.0, 1.0] })
            })
            .collect())
    }
}

struct Env {
    dir: tempfile::TempDir,
    records: Arc<Records>,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let records = Arc::new(Records::open(&dir.path().join("data"), &dir.path().join("local")));
        Env { dir, records }
    }

    /// A record of nine phrases of one speaker; with the audio copy unless `silent`.
    fn record(&self, silent: bool) -> (String, RecordDoc) {
        self.record_of(silent, &[2_000; COUNT])
    }

    /// The same, with the length of each phrase (they start 3 s apart).
    fn record_of(&self, silent: bool, lengths: &[u64]) -> (String, RecordDoc) {
        let txt = self.dir.path().join("a.txt");
        fs::write(&txt, "text").unwrap();
        let cues = (0..COUNT as u64)
            .map(|i| RecordCue::Speech {
                start_ms: i * 3_000,
                end_ms: i * 3_000 + lengths[i as usize],
                text: format!("phrase {i}"),
                speaker: Some("A".into()),
            })
            .collect();
        let store = self.records.store().expect("the store opens");
        let id = store
            .create_from_job(NewRecord {
                queue_item_id: "A".to_string(),
                track: 1,
                title: "Meeting".to_string(),
                source_kind: SourceKindOfRecord::Local,
                source: "C:/media/meeting.wav".to_string(),
                media_path: None,
                kept_video: None,
                txt,
                language: Some("en".to_string()),
                made_by: MadeBy::Local,
                voices_from: VoicesFrom::Source,
                duration_ms: Some(27_000),
                engine: Some("local".to_string()),
                model: Some("base".to_string()),
                provenance_json: None,
                cues: RecordCues { cues },
                words: Vec::new(),
                collapsed: Vec::new(),
                sound: None,
            })
            .unwrap();
        if !silent {
            let made = self.dir.path().join("made.m4a");
            fs::write(&made, b"sound").unwrap();
            store.attach_audio(&id, &made).unwrap();
        }
        let doc = store.read(&id).unwrap();
        (id, doc)
    }

    fn db_file(&self) -> std::path::PathBuf {
        crate::record_store::db_path(&self.dir.path().join("data"))
    }

    async fn propose(&self, id: &str, speaker: i64, ears: &Ears) -> Result<Vec<i64>, SplitError> {
        self.propose_with(&decoder(), id, speaker, ears).await
    }

    async fn propose_with(&self, decoder: &Decoder, id: &str, speaker: i64, ears: &Ears) -> Result<Vec<i64>, SplitError> {
        propose_split(self.records.clone(), decoder, ears, id, speaker, &CancellationToken::new(), &|_| {}).await
    }
}

fn ears() -> Ears {
    Ears { asked: Mutex::new(Vec::new()) }
}

/// The ids of the phrases by their places.
fn ids(doc: &RecordDoc, places: &[usize]) -> Vec<i64> {
    places.iter().map(|&i| doc.phrases[i].id).collect()
}

#[tokio::test]
async fn the_proposal_is_exactly_the_phrases_of_the_other_voice() {
    let env = Env::new();
    let (id, doc) = env.record(false);
    let speaker = doc.speakers[0].id;
    assert!(doc.phrases.iter().all(|p| p.speaker_id == Some(speaker)), "one speaker to start with");
    let ears = ears();
    let offered = env.propose(&id, speaker, &ears).await.unwrap();
    assert_eq!(offered, ids(&doc, &OTHER));
    // The extractor got every phrase of the speaker once, in the order of time, and nothing else.
    let asked = ears.asked.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].len(), COUNT);
    assert_eq!(asked[0][1], (3_000, 5_000));
}

#[tokio::test]
async fn the_minority_is_offered_whichever_voice_comes_first() {
    let env = Env::new();
    let (id, doc) = env.record(false);
    // Now the first phrase is the loud one, and it is the smaller group.
    let first = Decoder { other: vec![0, 3, 6] };
    let offered = env.propose_with(&first, &id, doc.speakers[0].id, &ears()).await.unwrap();
    assert_eq!(offered, ids(&doc, &[0, 3, 6]));
}

#[tokio::test]
async fn one_voice_or_a_single_turn_has_no_second_voice() {
    let env = Env::new();
    let (id, doc) = env.record(false);
    let speaker = doc.speakers[0].id;
    // Nobody is loud: one voice.
    let none = Decoder { other: vec![] };
    assert_eq!(env.propose_with(&none, &id, speaker, &ears()).await, Err(SplitError::NoSecondVoice));
    // One phrase of another voice: the 99 / 1 case, not offered.
    let one = Decoder { other: vec![4] };
    assert_eq!(env.propose_with(&one, &id, speaker, &ears()).await, Err(SplitError::NoSecondVoice));
    // Two turns only: too few.
    let two = Decoder { other: vec![1, 6] };
    assert_eq!(env.propose_with(&two, &id, speaker, &ears()).await, Err(SplitError::NoSecondVoice));
}

#[tokio::test]
async fn a_phrase_shorter_than_a_second_is_not_told_apart_and_not_offered() {
    let env = Env::new();
    // Phrase 1 lasts 900 ms and phrase 0 exactly a second.
    let mut lengths = [2_000u64; COUNT];
    lengths[1] = 900;
    lengths[0] = 1_000;
    let (id, doc) = env.record_of(false, &lengths);
    let speaker = doc.speakers[0].id;
    let ears = ears();
    let offered = env.propose(&id, speaker, &ears).await.unwrap();
    assert_eq!(offered, ids(&doc, &OTHER));
    {
        let asked = ears.asked.lock().unwrap();
        assert_eq!(asked[0].len(), COUNT - 1, "the short phrase is not given to the extractor");
        assert!(asked[0].iter().all(|(s, e)| e - s >= 1_000));
    }
    // A short phrase of the other voice is never offered; what is left is two turns: nothing.
    let mut lengths = [2_000u64; COUNT];
    lengths[5] = 900;
    let (id, doc) = env.record_of(false, &lengths);
    assert_eq!(env.propose(&id, doc.speakers[0].id, &ears).await, Err(SplitError::NoSecondVoice));
}

#[tokio::test]
async fn a_speaker_with_one_long_phrase_only_has_too_few() {
    let env = Env::new();
    let mut lengths = [900u64; COUNT];
    lengths[3] = 2_000;
    let (id, doc) = env.record_of(false, &lengths);
    assert_eq!(env.propose(&id, doc.speakers[0].id, &ears()).await, Err(SplitError::TooFew));
}

#[tokio::test]
async fn nothing_is_stored_or_changed_by_a_proposal() {
    let env = Env::new();
    let (id, doc) = env.record(false);
    let before = env.records.store().unwrap().read(&id).unwrap();
    let tables = |conn: &rusqlite::Connection| -> Vec<(String, i64)> {
        let names: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        names
            .into_iter()
            .map(|n| {
                let count = conn.query_row(&format!("SELECT COUNT(*) FROM \"{n}\""), [], |r| r.get(0)).unwrap();
                (n, count)
            })
            .collect()
    };
    let conn = rusqlite::Connection::open(env.db_file()).unwrap();
    let rows_before = tables(&conn);
    env.propose(&id, doc.speakers[0].id, &ears()).await.unwrap();
    assert_eq!(tables(&conn), rows_before, "no row was added, in any table");
    assert_eq!(env.records.store().unwrap().read(&id).unwrap(), before);
}

/// Criterion 2: no vector in the schema of the database, none in the file, none in the journal.
#[tokio::test]
async fn voice_vectors_are_not_in_the_database_or_in_the_journal() {
    let env = Env::new();
    let (id, doc) = env.record(false);
    let result = env.propose(&id, doc.speakers[0].id, &ears()).await;

    // The schema has no place for a vector.
    let conn = rusqlite::Connection::open(env.db_file()).unwrap();
    let schema: String = conn
        .prepare("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL")
        .unwrap()
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase();
    for word in ["embedding", "vector", "voiceprint", "centroid", "x-vector", "xvector", "d-vector"] {
        assert!(!schema.contains(word), "the schema has `{word}`");
    }
    // Nor is there a blob column that could hold one in the tables of speakers and separations.
    for table in ["speakers", "separations", "separation_turns"] {
        let has_blob = conn
            .prepare(&format!("SELECT type FROM pragma_table_info('{table}')"))
            .unwrap()
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .any(|t| t.unwrap().eq_ignore_ascii_case("blob"));
        assert!(!has_blob, "`{table}` has a blob column");
    }
    drop(conn);
    // The files of the database hold no word of one either.
    for entry in fs::read_dir(env.dir.path().join("data")).unwrap() {
        let bytes = fs::read(entry.unwrap().path()).unwrap_or_default().to_ascii_lowercase();
        assert!(!bytes.windows(9).any(|w| w == b"embedding"), "the database file names an embedding");
    }

    // The line of the journal is the outcome and the time, whatever the outcome is.
    let ok = journal_line(&result, 7);
    assert_eq!(ok, "speaker split: 3 phrases offered after 7 s");
    let failed = journal_line(&Err(SplitError::NoSecondVoice), 1);
    assert!(failed.starts_with("speaker split: split-one-voice:"), "{failed}");
    for line in [ok, failed] {
        assert!(!line.contains('['), "a list of numbers is not told: {line}");
    }

    // And the source of the module that is asked to write: the only journal call of the command
    // takes `journal_line` and nothing else of the work.
    let command = include_str!("speaker_split_commands.rs");
    assert_eq!(command.matches("try_append").count(), 1);
    assert!(command.contains("journal_line(&result"));
}

#[tokio::test]
async fn too_few_phrases_and_a_missing_audio_are_told() {
    let env = Env::new();
    let (id, doc) = env.record(false);
    // A speaker the record does not have: no phrase.
    assert_eq!(env.propose(&id, doc.speakers[0].id + 99, &ears()).await, Err(SplitError::TooFew));
    let silent = Env::new();
    let (id, doc) = silent.record(true);
    let error = silent.propose(&id, doc.speakers[0].id, &ears()).await.unwrap_err();
    assert_eq!(error, SplitError::Separation(SeparationError::NoAudio));
    assert!(error.to_string().starts_with("speakers-no-audio"));
}

#[tokio::test]
async fn a_stop_before_the_program_runs_gives_nothing() {
    let env = Env::new();
    let (id, doc) = env.record(false);
    let cancel = CancellationToken::new();
    cancel.cancel();
    let error = propose_split(env.records.clone(), &decoder(), &ears(), &id, doc.speakers[0].id, &cancel, &|_| {})
        .await
        .unwrap_err();
    assert_eq!(error, SplitError::Separation(SeparationError::Cancelled));
}

#[test]
fn only_speech_with_times_of_the_speaker_is_cut() {
    let phrase = |id, kind: &str, start: Option<u64>, end: Option<u64>, speaker| Phrase {
        id,
        kind: kind.into(),
        start_ms: start,
        end_ms: end,
        text: String::new(),
        speaker_id: speaker,
        lost: None,
    };
    let phrases = [
        phrase(1, "speech", Some(5_000), Some(6_000), Some(7)),
        phrase(2, "speech", Some(1_000), Some(2_000), Some(7)),
        phrase(3, "speech", Some(1_000), Some(2_000), Some(8)),
        phrase(4, "lost", Some(3_000), Some(4_000), None),
        phrase(5, "speech", None, None, Some(7)),
        phrase(6, "speech", Some(9_000), Some(9_000), Some(7)),
        phrase(7, "speech", Some(10_000), Some(400_000), Some(7)),
    ];
    let spans = spans_of(&phrases, 7);
    assert_eq!(spans.iter().map(|s| s.id).collect::<Vec<_>>(), [2, 1, 7]);
    assert_eq!(spans[2].end_ms, 10_000 + MAX_PHRASE_MS, "a long phrase is cut short");
}
