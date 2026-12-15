//! Card 156: a separation run through the seam, stored and applied, on a real
//! database file and a real audio file in a temporary folder.

use std::fs;
use std::sync::Arc;

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use super::super::{MadeBy, NewRecord, Op, RecordDoc, Records, SourceKindOfRecord, VoicesFrom};
use crate::send_consent::{ConsentStore, Gate, Outgoing, SendKind};
use crate::speakers::{
    separate_record, SeparationError, SeparationInput, SeparationMethod, SpeakerSeparator, Turn,
};
use crate::transcript_cleanup::{RecordCue, RecordCues};

struct Fake {
    turns: Vec<Turn>,
    outgoing: Option<Outgoing>,
}

#[async_trait]
impl SpeakerSeparator for Fake {
    fn method(&self) -> SeparationMethod {
        SeparationMethod::Local
    }
    fn version(&self) -> String {
        "fake 1".to_string()
    }
    fn outgoing(&self) -> Option<Outgoing> {
        self.outgoing.clone()
    }
    async fn separate(
        &self,
        input: SeparationInput<'_>,
        _cancel: &CancellationToken,
        _progress: &(dyn Fn(f32) + Send + Sync),
    ) -> Result<Vec<Turn>, SeparationError> {
        assert!(input.audio.is_file(), "the adapter gets the record's audio");
        Ok(self.turns.clone())
    }
}

fn turns(list: &[(u64, u64, &str)]) -> Fake {
    let turns = list
        .iter()
        .map(|&(start_ms, end_ms, label)| Turn { start_ms, end_ms, label: label.to_string() })
        .collect();
    Fake { turns, outgoing: None }
}

struct Env {
    dir: tempfile::TempDir,
    records: Arc<Records>,
}

/// Each word of each phrase takes one second.
const PHRASES: [(u64, &str); 3] = [
    (0, "one two three"),
    (3_000, "four five six seven eight nine"),
    (9_000, "ten eleven twelve"),
];

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let records = Arc::new(Records::open(&dir.path().join("data"), &dir.path().join("local")));
        Env { dir, records }
    }

    /// A record with words; with the audio copy unless `silent`.
    fn record(&self, silent: bool) -> String {
        let txt = self.dir.path().join("a.txt");
        fs::write(&txt, "text").unwrap();
        let mut cues = Vec::new();
        let mut words = Vec::new();
        for (start, text) in PHRASES {
            let own: Vec<_> = text
                .split(' ')
                .enumerate()
                .map(|(i, w)| (start + i as u64 * 1_000, start + (i as u64 + 1) * 1_000, w.to_string()))
                .collect();
            cues.push(RecordCue::Speech {
                start_ms: start,
                end_ms: own.last().unwrap().1,
                text: text.to_string(),
                speaker: None,
            });
            words.push(own);
        }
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
                duration_ms: Some(12_000),
                engine: Some("local".to_string()),
                model: Some("base".to_string()),
                provenance_json: None,
                cues: RecordCues { cues },
                words,
                collapsed: Vec::new(),
                sound: None,
            })
            .unwrap();
        if !silent {
            let made = self.dir.path().join("made.m4a");
            fs::write(&made, b"sound").unwrap();
            store.attach_audio(&id, &made).unwrap();
        }
        id
    }

    fn doc(&self, id: &str) -> RecordDoc {
        self.records.store().unwrap().read(id).unwrap()
    }

    fn sql(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(super::super::db_path(&self.dir.path().join("data"))).unwrap()
    }

    fn count(&self, table: &str) -> i64 {
        self.sql().query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap()
    }

    async fn run(&self, id: &str, fake: &Fake) -> Result<i64, SeparationError> {
        let consents = self.dir.path().join("consents.json");
        separate_record(
            self.records.clone(),
            fake,
            || Ok(Gate::new(ConsentStore::open(consents, false))),
            id,
            Some(2),
            &CancellationToken::new(),
            &|_| {},
        )
        .await
    }

    /// Runs and applies, as the window does.
    async fn separate(&self, id: &str, fake: &Fake) {
        let separation = self.run(id, fake).await.unwrap();
        let store = self.records.store().unwrap();
        let revision = store.read(id).unwrap().revision;
        store.apply(id, revision, Op::ApplySeparation { separation_id: separation }).unwrap();
    }
}

/// `(speaker ordinal, start, end, text)` of each phrase.
fn said(doc: &RecordDoc) -> Vec<(Option<i64>, u64, u64, &str)> {
    doc.phrases
        .iter()
        .map(|p| {
            let ordinal = doc.speakers.iter().find(|s| Some(s.id) == p.speaker_id).map(|s| s.ordinal);
            (ordinal, p.start_ms.unwrap(), p.end_ms.unwrap(), p.text.as_str())
        })
        .collect()
}

/// The first voice to 6 s, the second from there.
const TWO: [(u64, u64, &str); 2] = [(0, 6_000, "speaker_00"), (6_000, 12_000, "speaker_01")];

#[tokio::test]
async fn an_applied_separation_names_the_speakers_and_splits_at_the_word() {
    let env = Env::new();
    let id = env.record(false);
    let before = env.doc(&id);
    let separation = env.run(&id, &turns(&TWO)).await.unwrap();
    // The run stores its result and leaves the document alone.
    assert_eq!(env.doc(&id), before);
    assert_eq!((env.count("separations"), env.count("separation_turns")), (1, 2));

    let store = env.records.store().unwrap();
    store.apply(&id, 0, Op::ApplySeparation { separation_id: separation }).unwrap();

    let doc = env.doc(&id);
    assert_eq!(
        said(&doc),
        [
            (Some(1), 0, 3_000, "one two three"),
            (Some(1), 3_000, 6_000, "four five six"),
            (Some(2), 6_000, 9_000, "seven eight nine"),
            (Some(2), 9_000, 12_000, "ten eleven twelve"),
        ]
    );
    assert_eq!(doc.paragraphs.len(), 2);
    assert!(doc.can_undo);

    store.undo(&id).unwrap();
    let back = env.doc(&id);
    assert_eq!(said(&back), said(&before));
    assert!(back.speakers.is_empty());
    store.redo(&id).unwrap();
    assert_eq!(said(&env.doc(&id)), said(&doc));
}

#[tokio::test]
async fn a_repeat_keeps_speakers_set_by_hand_and_takes_a_snapshot() {
    let env = Env::new();
    let id = env.record(false);
    env.separate(&id, &turns(&TWO)).await;
    // The person gives the first phrase a speaker of their own (card 157 does it
    // through an operation).
    env.sql()
        .execute_batch(&format!(
            "INSERT INTO speakers (record_id, id, name, ordinal) VALUES ('{id}', 90, 'Olena', 1);
             UPDATE speakers SET ordinal = 3 WHERE record_id = '{id}' AND id <> 90 AND ordinal = 1;
             UPDATE phrases SET speaker_id = 90, speaker_manual = 1 WHERE record_id = '{id}' AND id = 1;"
        ))
        .unwrap();
    let versions = env.count("versions");

    env.separate(&id, &turns(&[(0, 12_000, "speaker_00")])).await;

    let doc = env.doc(&id);
    let first = &doc.phrases[0];
    assert_eq!(first.speaker_id, Some(90));
    let kept = doc.speakers.iter().find(|s| s.id == 90).unwrap();
    assert_eq!((kept.name.as_deref(), kept.ordinal), (Some("Olena"), 1));
    // Every other phrase has the one new voice, under a free number.
    let others: Vec<_> = said(&doc)[1..].iter().map(|p| p.0).collect();
    assert_eq!(others, [Some(2); 3]);
    assert_eq!(doc.speakers.len(), 2);
    assert_eq!(env.count("versions"), versions + 1);
    let (reason, body): (String, String) = env
        .sql()
        .query_row("SELECT reason, body_json FROM versions ORDER BY id DESC LIMIT 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(reason, "before-separation");
    assert!(body.contains("Olena") && body.contains("seven eight nine"), "{body}");
}

#[tokio::test]
async fn an_edited_phrase_is_not_split() {
    let env = Env::new();
    let id = env.record(false);
    let store = env.records.store().unwrap();
    let text = "four five SIX seven eight nine".to_string();
    store
        .apply(
            &id,
            0,
            Op::SetTexts { texts: vec![super::super::edit::PhraseText { phrase_id: 2, text: text.clone() }] },
        )
        .unwrap();

    env.separate(&id, &turns(&TWO)).await;

    let doc = env.doc(&id);
    assert_eq!(doc.phrases.len(), 3);
    assert_eq!(doc.phrases[1].text, text);
}

/// Times that came in the wrong way round (a service, an old file) do not stop the run.
#[tokio::test]
async fn a_phrase_that_ends_before_it_starts_is_still_separated() {
    let env = Env::new();
    let id = env.record(false);
    env.sql()
        .execute_batch(&format!(
            "UPDATE phrases SET start_ms = 9000, end_ms = 3000 WHERE record_id = '{id}' AND id = 2;"
        ))
        .unwrap();

    env.separate(&id, &turns(&TWO)).await;

    let doc = env.doc(&id);
    assert_eq!(doc.speakers.len(), 2);
    assert!(doc.phrases.iter().all(|p| p.speaker_id.is_some()));
}

#[tokio::test]
async fn without_the_records_audio_nothing_is_run() {
    let env = Env::new();
    let id = env.record(true);
    let error = env.run(&id, &turns(&TWO)).await.unwrap_err();
    assert_eq!(error, SeparationError::NoAudio);
    assert!(error.to_string().contains("Separating speakers needs the record's audio. Make the record again."));
    assert_eq!(env.count("separations"), 0);
    assert!(!env.doc(&id).has_audio_copy);
}

#[tokio::test]
async fn audio_that_would_leave_the_computer_needs_a_consent_first() {
    let env = Env::new();
    let id = env.record(false);
    assert!(env.doc(&id).has_audio_copy);
    let mut fake = turns(&TWO);
    fake.outgoing = Some(Outgoing {
        kind: SendKind::Recognition,
        host: "speakers.example".to_string(),
        local: false,
        parts: Vec::new(),
    });
    let error = env.run(&id, &fake).await.unwrap_err();
    assert!(matches!(error, SeparationError::Consent(_)), "{error}");
    assert_eq!(env.count("separations"), 0);
}

#[tokio::test]
async fn no_voice_found_is_said_and_stores_nothing() {
    let env = Env::new();
    let id = env.record(false);
    assert_eq!(env.run(&id, &turns(&[])).await.unwrap_err(), SeparationError::NoSpeech);
    assert_eq!(env.count("separations"), 0);
}
