//! Card 145: a window job writes a record. The chain of `run_transcribe_stage`
//! over the HTTP engine against a local stand-in server: plan, recognition
//! inside `word_log::capture`, `write_planned_track`, `save_track_record`.

use super::*;
use crate::output_names::Reservations;
use crate::progress::ProgressSink;
use crate::record_store::{db_path, Records};
use crate::test_http::{MockServer, Reply};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Journal(Mutex<Vec<(String, String)>>);

impl ProgressSink for Journal {
    fn emit(&self, event: JobEvent) {
        if let JobEvent::PipelineLog(line) = event {
            self.0.lock().unwrap().push((line.label, line.message));
        }
    }
}

impl Journal {
    fn record_lines(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|(label, _)| label == "record")
            .map(|(_, message)| message.clone())
            .collect()
    }
}

struct Env {
    dir: tempfile::TempDir,
    journal: Arc<Journal>,
}

impl Env {
    fn new() -> Self {
        let env = Env {
            dir: tempfile::tempdir().unwrap(),
            journal: Arc::default(),
        };
        fs::create_dir_all(env.out()).unwrap();
        // Three seconds of 16 kHz PCM behind a header the engine only skips.
        fs::write(env.wav(), vec![0u8; 64 + 3 * 32_000]).unwrap();
        fs::write(env.source(), b"the original").unwrap();
        env
    }
    fn out(&self) -> PathBuf {
        self.dir.path().join("out")
    }
    fn wav(&self) -> PathBuf {
        self.dir.path().join("track.wav")
    }
    fn source(&self) -> PathBuf {
        self.dir.path().join("meeting.mp3")
    }
    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }
    fn records(&self) -> Arc<Records> {
        Arc::new(Records::open(&self.data(), &self.dir.path().join("local")))
    }
    fn law(&self, records: Option<Arc<Records>>) -> OutputLaw {
        OutputLaw::with_reservations(None, Reservations::new()).recording(records)
    }
    fn sink(&self) -> SinkHandle {
        self.journal.clone()
    }

    /// One track from recognition to the record, as `run_transcribe_stage` does it.
    async fn run(&self, law: &OutputLaw, item: &str) -> PathBuf {
        let server = MockServer::always(Reply::ok(
            r#"{"text":"Hello there. Hi.",
                "words":[{"word":"Hello","start":0.0,"end":0.4},
                         {"word":"there.","start":0.5,"end":1.0},
                         {"word":"Hi.","start":1.2,"end":2.0}]}"#,
        ));
        let settings = AppSettings {
            transcription_mode: TranscriptionMode::HttpApi,
            api_base_url: server.url.clone(),
            api_key: "test-key".to_string(),
            export_webvtt: true,
            language: Some("en".to_string()),
            ..AppSettings::default()
        };
        let sink = self.sink();
        let source = self.source().to_string_lossy().into_owned();
        let plan = plan_transcript_track(
            law, &sink, item, &settings, &self.out(), "meeting", "2026-12-14", 1, 1, 1, &source,
            false,
        )
        .unwrap();
        let txt = plan.names.txt.clone();
        assert!(!plan.skip);
        let decode_plan = DecodePlan::from_settings(&settings, None).unwrap();
        let (outcome, words) = crate::word_log::capture(transcribe::transcribe_wav_maybe_split(
            &self.wav(),
            Path::new("ffmpeg-not-needed"),
            self.dir.path(),
            &self.dir.path().join("checkpoints"),
            &decode_plan.http_launch().unwrap(),
            &settings.api_key,
            &CancellationToken::new(),
        ))
        .await;
        let mut outcome = outcome.unwrap();
        let cues = outcome.record_cues.take();
        write_planned_track(&sink, item, 1, plan, &outcome.transcript, true, None).unwrap();
        save_track_record(
            law,
            &sink,
            TrackRun {
                queue_item_id: item,
                track: 1,
                title: "meeting",
                source: &source,
                source_kind: "file",
                language: settings.language.as_deref(),
                duration_ms: wav_duration_ms(&self.wav()),
                provenance: Some(decode_plan.provenance(&outcome.asr_decode_runs)),
                txt: &txt,
                transcript: &outcome.transcript,
                cues,
                words,
            },
        );
        txt
    }
}

#[tokio::test]
async fn a_window_job_with_webvtt_writes_a_record_with_times_and_words() {
    let env = Env::new();
    let records = env.records();
    let txt = env.run(&env.law(Some(records.clone())), "row-1").await;

    assert_eq!(env.journal.record_lines(), Vec::<String>::new());
    let store = records.store().unwrap();
    let id = store.open_for_item("row-1", 1, Some(&txt)).unwrap().expect("a record");
    let doc = store.read(&id).unwrap();
    let phrases: Vec<_> = doc.phrases.iter().map(|p| (p.start_ms, p.end_ms, p.text.as_str())).collect();
    assert_eq!(
        phrases,
        vec![(Some(0), Some(1_000), "Hello there."), (Some(1_200), Some(2_000), "Hi.")]
    );
    assert_eq!(doc.paragraphs.len(), 1);
    assert_eq!(doc.made_by, "cloud");
    assert_eq!(doc.duration_ms, Some(3_000));
    assert_eq!(doc.source_kind, "local");

    let sql = rusqlite::Connection::open(db_path(&env.data())).unwrap();
    let words: String = sql
        .query_row("SELECT words_json FROM recognition_phrases WHERE seq = 0", [], |r| r.get(0))
        .unwrap();
    assert_eq!(words, r#"[[0,400,"Hello"],[500,1000,"there."]]"#);
    let (media, hash): (String, String) = sql
        .query_row("SELECT media_path, txt_sha256 FROM records", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!(Path::new(&media), env.source());
    assert_eq!(hash, sha256_file_hex(&txt).unwrap());
}

/// REST hands no store to the stages, so its law has none.
#[tokio::test]
async fn a_job_without_a_store_writes_no_record() {
    let env = Env::new();
    let records = env.records();
    env.run(&env.law(None), "rest-job").await;
    assert!(records.store().unwrap().list("rest-job").unwrap().is_empty());
    assert!(env.journal.record_lines().is_empty());
}

#[test]
fn the_rest_composition_passes_no_store_to_either_stage() {
    let source = include_str!("job.rs").replace([' ', '\r', '\n'], "");
    let body = &source[source.find("pubasyncfnrun_process_queue_item(").unwrap()..];
    let body = &body[..body.find("compose_process_queue_item(acquire").unwrap()];
    assert!(body.contains("pacing,None,);"), "acquire takes no store");
    assert!(body.contains("&mutNone,None,)"), "transcribe takes no store");
}

#[tokio::test]
async fn a_read_only_database_is_a_journal_line_and_the_track_is_still_written() {
    let env = Env::new();
    drop(env.records());
    let db = db_path(&env.data());
    let set_read_only = |read_only: bool| {
        let mut permissions = fs::metadata(&db).unwrap().permissions();
        permissions.set_readonly(read_only);
        fs::set_permissions(&db, permissions).unwrap();
    };
    set_read_only(true);
    let records = env.records();
    let txt = env.run(&env.law(Some(records)), "row-1").await;
    set_read_only(false);

    assert!(txt.is_file());
    let lines = env.journal.record_lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("readonly"), "{lines:?}");
}

#[tokio::test]
async fn an_unusable_database_is_named_in_the_journal_and_the_track_is_written() {
    let env = Env::new();
    fs::create_dir_all(env.data()).unwrap();
    fs::write(db_path(&env.data()), b"not a database, not even close to one").unwrap();
    let records = env.records();
    let txt = env.run(&env.law(Some(records)), "row-1").await;

    assert!(txt.is_file());
    let lines = env.journal.record_lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("Saved records could not be opened. Nothing was deleted."));
    assert_eq!(fs::read(db_path(&env.data())).unwrap(), b"not a database, not even close to one");
}

/// The local path: words are noted while the decoder's JSON is parsed
/// (chunk-relative), then cleanup moves the cues onto the track timeline.
#[tokio::test]
async fn local_whisper_words_follow_their_cue_onto_the_track_timeline() {
    use crate::transcript_cleanup::{
        clean_transcript_without_redecode, ChunkBody, CleanupRequest, DecodedChunk,
    };

    let json = r#"{"transcription":[{"offsets":{"from":100,"to":900},"text":" Good day.",
        "tokens":[{"text":" Good","offsets":{"from":100,"to":400}},
                  {"text":" day.","offsets":{"from":500,"to":900}}]}]}"#;
    let (piece, words) = crate::word_log::capture(async {
        whisper_local::parse_whisper_json(json, false).unwrap()
    })
    .await;
    let cancel = CancellationToken::new();
    let clean = clean_transcript_without_redecode(
        CleanupRequest {
            // The same words decoded in a second piece that starts at 10 min.
            chunks: [0, 600_000]
                .map(|start_ms| DecodedChunk {
                    start_ms,
                    duration_ms: 5_000,
                    body: ChunkBody::Timed(piece.clone()),
                    samples: Vec::new(),
                })
                .into(),
            media_end_ms: 605_000,
            total_ms: 605_000,
            vad_enabled: false,
            vad_model_file: None,
            cancel: &cancel,
        },
        &mut |_| {},
    )
    .unwrap();

    let words = words.words_for(&clean.record_cues().unwrap());
    assert_eq!(
        words,
        [0, 600_000]
            .map(|at| vec![
                (at + 100, at + 400, "Good".to_string()),
                (at + 500, at + 900, "day.".to_string()),
            ])
            .to_vec()
    );
}

#[test]
fn both_window_commands_hand_their_store_to_the_stages() {
    let source = include_str!("lib.rs");
    assert_eq!(source.matches("Some(records.inner().clone()),").count(), 2);
}
