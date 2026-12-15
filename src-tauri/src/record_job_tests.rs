//! Card 145: a window job writes a record. The chain of `run_transcribe_stage`
//! over the HTTP engine against a local stand-in server: plan, recognition
//! inside `word_log::capture`, then `publish_recognized_track`.

use super::*;
use crate::output_names::Reservations;
use crate::progress::ProgressSink;
use crate::record_store::{db_path, record_to_show, Records};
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
    /// Whether the decode of the next job counts as run with VAD.
    vad: std::cell::Cell<bool>,
}

impl Env {
    fn new() -> Self {
        let env = Env {
            dir: tempfile::tempdir().unwrap(),
            journal: Arc::default(),
            vad: std::cell::Cell::new(false),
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
        self.run_with(law, item, true).await
    }

    /// `timed: false`: recognition gave no phrase times, so no record is made
    /// (in-app recognition, untimed subtitles).
    async fn run_with(&self, law: &OutputLaw, item: &str, timed: bool) -> PathBuf {
        self.run_job(law, item, timed, None, None).await
    }

    /// `audio` and `kept_video` as the stage of a window job hands them over.
    async fn run_job(
        &self,
        law: &OutputLaw,
        item: &str,
        timed: bool,
        audio: Option<record_audio::AudioSource<'_>>,
        kept_video: Option<&str>,
    ) -> PathBuf {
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
        let recognized = Recognized {
            cues: outcome.record_cues.take().filter(|_| timed),
            transcript: outcome.transcript,
            words,
        };
        let facts = RecognizedTrack {
            queue_item_id: item,
            track: 1,
            n_tracks: 1,
            title: "meeting",
            source: &source,
            source_kind: "file",
            settings: &settings,
            decode_plan: Some(&decode_plan),
            runs: &outcome.asr_decode_runs,
            duration_ms: wav_duration_ms(&self.wav()),
            vad: self.vad.get(),
            kept_video,
            audio,
        };
        publish_recognized_track(law, &sink, plan, facts, recognized, None, None, |t| async {
            Ok(t)
        })
        .await
        .unwrap();
        txt
    }
}

/// Card 150: the step a window job publishes through keeps the audio of the WAV
/// recognition heard, and the path of the kept video.
#[tokio::test]
async fn a_window_job_keeps_the_audio_of_its_wav_and_the_kept_video() {
    use crate::record_audio::tests::{probe, tool, write_wav};
    let (Some(ffmpeg), Some(ffprobe)) = (tool("ffmpeg"), tool("ffprobe")) else {
        return;
    };
    let env = Env::new();
    write_wav(&env.wav(), 3_000);
    let video = env.dir.path().join("meeting.mp4");
    fs::write(&video, b"video").unwrap();
    let records = env.records();
    let cancel = CancellationToken::new();
    let wav = env.wav();
    let copy = record_audio::AudioSource {
        input: &wav,
        ffmpeg: &ffmpeg,
        run: &audio_save::SystemFfmpeg,
        cancel: &cancel,
    };

    env.run_job(&env.law(Some(records.clone())), "row-1", true, Some(copy), video.to_str()).await;

    let doc = env.doc(&records);
    assert!(doc.audio_bytes.is_some(), "{:?}", env.journal.0.lock().unwrap());
    let audio = env.dir.path().join("local").join("records").join(&doc.id).join("audio.m4a");
    let (stream, seconds) = probe(&ffprobe, &audio);
    assert_eq!(stream, "aac,16000,1");
    assert!((seconds - 3.0).abs() <= 0.1, "{seconds}");
    assert_eq!(
        env.value("SELECT kept_video_path FROM records").as_deref(),
        video.to_str()
    );
}

/// A failed encode is the record's loss, never the job's.
#[tokio::test]
async fn a_window_job_succeeds_when_the_audio_cannot_be_made() {
    let env = Env::new();
    let records = env.records();
    let cancel = CancellationToken::new();
    let wav = env.wav();
    let copy = record_audio::AudioSource {
        input: &wav,
        ffmpeg: Path::new("no-such-ffmpeg"),
        run: &audio_save::SystemFfmpeg,
        cancel: &cancel,
    };

    let txt =
        env.run_job(&env.law(Some(records.clone())), "row-1", true, Some(copy), None).await;

    assert!(txt.is_file());
    let doc = env.doc(&records);
    assert_eq!(doc.audio_bytes, None);
    let lines = env.journal.record_lines();
    assert!(lines.iter().any(|l| l.contains("no saved audio")), "{lines:?}");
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
    env.records().store().expect("the store is created");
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

#[test]
fn both_window_commands_hand_their_store_to_the_stages() {
    let source = include_str!("lib.rs");
    assert_eq!(source.matches("Some(records.inner().clone()),").count(), 2);
}

/// Speech, then a decoder loop that cleanup turns into a lost-span marker.
fn speech_and_a_lost_span() -> (TimedTranscript, Option<RecordCues>) {
    use crate::transcript_cleanup::{
        clean_transcript_without_redecode, ChunkBody, CleanupRequest, DecodedChunk,
    };
    let mut segments = vec![
        r#"{"offsets":{"from":0,"to":2000},"text":" Good morning."}"#.to_string(),
    ];
    segments.extend((0..10).map(|i| {
        let from = 3_000 + i * 2_000;
        format!(r#"{{"offsets":{{"from":{from},"to":{}}},"text":" Again."}}"#, from + 2_000)
    }));
    let json = format!(r#"{{"transcription":[{}]}}"#, segments.join(","));
    let cancel = CancellationToken::new();
    let clean = clean_transcript_without_redecode(
        CleanupRequest {
            chunks: vec![DecodedChunk {
                start_ms: 0,
                duration_ms: 30_000,
                body: ChunkBody::Timed(whisper_local::parse_whisper_json(&json, false).unwrap()),
                samples: Vec::new(),
            }],
            media_end_ms: 30_000,
            total_ms: 30_000,
            vad_enabled: false,
            vad_model_file: None,
            cancel: &cancel,
        },
        &mut |_| {},
    )
    .unwrap();
    (clean.render(), clean.record_cues())
}

impl Env {
    /// The step after recognition with a recognition given by the test.
    async fn publish(
        &self,
        records: &Arc<Records>,
        settings: &AppSettings,
        detected: Option<&str>,
        (transcript, cues): (TimedTranscript, Option<RecordCues>),
        speaker_added_later: Option<&str>,
    ) {
        let law = self.law(Some(records.clone()));
        let sink = self.sink();
        let source = self.source().to_string_lossy().into_owned();
        let plan = plan_transcript_track(
            &law, &sink, "row-1", settings, &self.out(), "meeting", "2026-12-14", 1, 1, 1,
            &source, false,
        )
        .unwrap();
        let decode_plan = DecodePlan::from_settings(settings, None).unwrap();
        let runs = vec![crate::timed_transcript::AsrDecodeRun {
            temperature: 0.0,
            selected: true,
            condition_on_previous_text: true,
            isolated_clip: false,
            suppress_nst: true,
            vad_enabled: false,
            vad_model: None,
            vad_min_speech_ms: None,
            detected_language: detected.map(str::to_string),
        }];
        let facts = RecognizedTrack {
            queue_item_id: "row-1",
            track: 1,
            n_tracks: 1,
            title: "meeting",
            source: &source,
            source_kind: "file",
            settings,
            decode_plan: Some(&decode_plan),
            runs: &runs,
            duration_ms: Some(30_000),
            vad: false,
            kept_video: None,
            audio: None,
        };
        let recognized = Recognized {
            transcript,
            cues,
            words: WordLog::default(),
        };
        publish_recognized_track(
            &law,
            &sink,
            plan,
            facts,
            recognized,
            None,
            None,
            |mut transcript| async move {
                if let Some(name) = speaker_added_later {
                    for segment in &mut transcript.segments {
                        segment.speaker = Some(name.to_string());
                    }
                }
                Ok(transcript)
            },
        )
        .await
        .unwrap();
    }

    fn value(&self, sql: &str) -> Option<String> {
        rusqlite::Connection::open(db_path(&self.data()))
            .unwrap()
            .query_row(sql, [], |row| row.get(0))
            .unwrap()
    }
}

/// Card 147: a window job over HTTP with WebVTT off.
impl Env {
    /// `window`: the job keeps a record, so its plan asks for times.
    async fn plain_http(
        &self,
        server: &MockServer,
        records: Option<Arc<Records>>,
    ) -> Result<PathBuf, String> {
        let settings = AppSettings {
            api_base_url: server.url.clone(),
            api_key: "test-key".to_string(),
            export_webvtt: false,
            ..http(Some("en"))
        };
        let law = self.law(records);
        let window = asks_for_times(&law);
        let sink = self.sink();
        let source = self.source().to_string_lossy().into_owned();
        let plan = plan_transcript_track(
            &law, &sink, "row-1", &settings, &self.out(), "meeting", "2026-12-14", 1, 1, 1,
            &source, false,
        )
        .unwrap();
        let txt = plan.names.txt.clone();
        let decode_plan = DecodePlan::from_settings(&settings, None)
            .unwrap()
            .keeping_timings(window);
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
        let mut outcome = outcome?;
        let recognized = Recognized {
            cues: outcome.record_cues.take(),
            transcript: outcome.transcript,
            words,
        };
        let facts = RecognizedTrack {
            queue_item_id: "row-1",
            track: 1,
            n_tracks: 1,
            title: "meeting",
            source: &source,
            source_kind: "file",
            settings: &settings,
            decode_plan: Some(&decode_plan),
            runs: &outcome.asr_decode_runs,
            duration_ms: wav_duration_ms(&self.wav()),
            vad: false,
            kept_video: None,
            audio: None,
        };
        publish_recognized_track(&law, &sink, plan, facts, recognized, None, None, |t| async {
            Ok(t)
        })
        .await?;
        Ok(txt)
    }

    fn doc(&self, records: &Records) -> crate::record_store::RecordDoc {
        let store = records.store().unwrap();
        let id = store.list("row-1").unwrap()[0].id.clone();
        store.read(&id).unwrap()
    }
}

const TIMED_ANSWER: &str = r#"{"text":"  Hello there.\nHi. ",
    "segments":[{"text":" Hello there.","start":0.0,"end":1.0},{"text":" Hi.","start":1.2,"end":2.0}]}"#;

#[tokio::test]
async fn an_http_window_job_writes_the_text_of_a_plain_request_and_keeps_times() {
    let server = MockServer::always(Reply::ok(TIMED_ANSWER));
    let rest = Env::new();
    let plain = rest.plain_http(&server, None).await.unwrap();
    let env = Env::new();
    let records = env.records();
    let window = env.plain_http(&server, Some(records.clone())).await.unwrap();

    let bytes = fs::read(&window).unwrap();
    assert_eq!(bytes, fs::read(&plain).unwrap());
    assert!(!window.with_extension("vtt").exists());
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert!(!requests[0].body.contains("verbose_json"), "a job without a record");
    for field in ["verbose_json", "\r\nsegment\r\n", "\r\nword\r\n"] {
        assert!(requests[1].body.contains(field), "{field}");
    }
    let doc = env.doc(&records);
    assert!(doc.has_times);
    let phrases: Vec<_> =
        doc.phrases.iter().map(|p| (p.start_ms, p.end_ms, p.text.as_str())).collect();
    assert_eq!(
        phrases,
        [(Some(0), Some(1_000), "Hello there."), (Some(1_200), Some(2_000), "Hi.")]
    );
    assert!(env.journal.record_lines().is_empty());
}

#[tokio::test]
async fn a_provider_that_refuses_times_still_gives_the_text_and_a_record_without_them() {
    let server = MockServer::start(|request, _| {
        if request.body.contains("verbose_json") {
            Reply::status(400, "unsupported response_format")
        } else {
            Reply::ok(r#"{"text":"Hello there.\n\nHi."}"#)
        }
    });
    let env = Env::new();
    let records = env.records();
    let txt = env.plain_http(&server, Some(records.clone())).await.unwrap();

    assert_eq!(server.requests().len(), 2);
    assert_eq!(fs::read_to_string(&txt).unwrap().trim(), "Hello there.\n\nHi.");
    let doc = env.doc(&records);
    assert!(!doc.has_times);
    let phrases: Vec<_> =
        doc.phrases.iter().map(|p| (p.start_ms, p.end_ms, p.text.as_str())).collect();
    assert_eq!(phrases, [(None, None, "Hello there."), (None, None, "Hi.")]);
    assert_eq!(doc.paragraphs.len(), 2);
    let lines = env.journal.record_lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("no phrase times"), "{lines:?}");
    assert!(lines[0].contains("HTTP 400"), "{lines:?}");
}

#[tokio::test]
async fn an_answer_without_usable_times_is_not_asked_for_twice() {
    for body in [
        r#"{"text":"Hello there."}"#,
        r#"{"text":"Hello there.","segments":[{"text":"Hello there.","start":2.0,"end":1.0}]}"#,
        r#"{"text":"Hello there.","segments":[{"text":"Hello there.","start":0.0,"end":900.0}]}"#,
    ] {
        let server = MockServer::always(Reply::ok(body));
        let env = Env::new();
        let records = env.records();
        let txt = env.plain_http(&server, Some(records.clone())).await.unwrap();

        assert_eq!(server.requests().len(), 1, "{body}");
        assert_eq!(fs::read_to_string(&txt).unwrap().trim(), "Hello there.", "{body}");
        let doc = env.doc(&records);
        assert!(!doc.has_times, "{body}");
        assert_eq!(doc.phrases[0].text, "Hello there.", "{body}");
        assert_eq!(env.journal.record_lines().len(), 1, "{body}");
    }
}

/// Runs a window job against one answer; the record's phrases and the `.txt`.
async fn recorded(body: &str) -> (Env, Arc<Records>, crate::record_store::RecordDoc, String) {
    let server = MockServer::always(Reply::ok(body));
    let env = Env::new();
    let records = env.records();
    let txt = env.plain_http(&server, Some(records.clone())).await.unwrap();
    assert_eq!(server.requests().len(), 1);
    let doc = env.doc(&records);
    let txt = fs::read_to_string(&txt).unwrap().trim().to_string();
    (env, records, doc, txt)
}

fn record_text(doc: &crate::record_store::RecordDoc) -> String {
    doc.phrases.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join(" ")
}

/// Providers give words without punctuation: the record reads the segments.
#[tokio::test]
async fn an_http_record_reads_like_the_txt_and_keeps_word_times() {
    let (env, _records, doc, txt) = recorded(
        r#"{"text":"Hi, there. Bye!",
            "segments":[{"text":" Hi, there.","start":0.0,"end":1.0},{"text":" Bye!","start":1.2,"end":2.0}],
            "words":[{"word":"Hi","start":0.0,"end":0.4},{"word":"there","start":0.5,"end":1.0},
                     {"word":"Bye","start":1.2,"end":2.0}]}"#,
    )
    .await;
    assert!(doc.has_times);
    assert_eq!(record_text(&doc), txt);
    assert_eq!(
        env.value("SELECT words_json FROM recognition_phrases WHERE seq = 0").as_deref(),
        Some(r#"[[0,400,"Hi"],[500,1000,"there"]]"#)
    );
    assert_eq!(
        env.value("SELECT words_json FROM recognition_phrases WHERE seq = 1").as_deref(),
        Some(r#"[[1200,2000,"Bye"]]"#)
    );
}

#[tokio::test]
async fn one_zero_length_word_does_not_lose_the_times() {
    let words = r#""words":[{"word":"Hi","start":0.0,"end":0.4},{"word":"a","start":0.5,"end":0.5},
                             {"word":"there.","start":0.6,"end":1.0}]"#;
    for (body, expected) in [
        (
            format!(r#"{{"text":"Hi a there.","segments":[{{"text":"Hi a there.","start":0.0,"end":1.0}}],{words}}}"#),
            "Hi a there.",
        ),
        (format!(r#"{{"text":"Hi a there.",{words}}}"#), "Hi a there."),
    ] {
        let (_env, _records, doc, _) = recorded(&body).await;
        assert!(doc.has_times, "{body}");
        assert_eq!(record_text(&doc), expected, "{body}");
    }
}

/// An empty segment is skipped; one with bad bounds loses its own times only,
/// its text stays with a neighbour.
#[tokio::test]
async fn a_bad_segment_leaves_the_others_timed_and_no_text_behind() {
    let (_env, _records, doc, txt) = recorded(
        r#"{"text":"One. Two. Three. Four.",
            "segments":[{"text":" One.","start":0.0,"end":0.0},
                        {"text":" Two.","start":0.5,"end":1.0},
                        {"text":"  ","start":1.0,"end":1.1},
                        {"text":" Three.","start":2.0,"end":1.5},
                        {"text":" Four.","start":2.0,"end":900.0}]}"#,
    )
    .await;
    assert!(doc.has_times);
    assert_eq!(record_text(&doc), txt);
    let times: Vec<_> = doc.phrases.iter().map(|p| (p.start_ms, p.end_ms)).collect();
    assert_eq!(times, [(Some(500), Some(1_000))]);
}

/// A store that did not open keeps no record, so nothing is asked for one.
#[tokio::test]
async fn a_store_that_did_not_open_asks_for_no_times() {
    let env = Env::new();
    fs::create_dir_all(env.data()).unwrap();
    fs::write(db_path(&env.data()), b"not a database, not even close to one").unwrap();
    let server = MockServer::always(Reply::ok(r#"{"text":"Hello."}"#));
    env.plain_http(&server, Some(env.records())).await.unwrap();

    assert!(!server.requests()[0].body.contains("verbose_json"));
    let lines = env.journal.record_lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("Saved records could not be opened."), "{lines:?}");
}

/// QA of card 147: a provider that breaks on `verbose_json` but answers a plain
/// request worked before times were asked for.
#[tokio::test]
async fn a_server_error_on_the_request_for_times_falls_back_to_one_plain_request() {
    let server = MockServer::start(|request, _| {
        if request.body.contains("verbose_json") {
            Reply::status(500, "boom")
        } else {
            Reply::ok(r#"{"text":"Hello there."}"#)
        }
    });
    let env = Env::new();
    let records = env.records();
    let txt = env.plain_http(&server, Some(records.clone())).await.unwrap();

    let asked: Vec<bool> =
        server.requests().iter().map(|r| r.body.contains("verbose_json")).collect();
    assert_eq!(asked, [true, true, true, false]);
    assert_eq!(fs::read_to_string(&txt).unwrap().trim(), "Hello there.");
    assert!(!env.doc(&records).has_times);
    let lines = env.journal.record_lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("HTTP 500"), "{lines:?}");
}

#[tokio::test]
async fn a_server_error_on_both_fails_with_the_plain_answer() {
    let server = MockServer::start(|request, _| {
        let which = if request.body.contains("verbose_json") { "timed" } else { "plain" };
        Reply::status(500, which)
    });
    let env = Env::new();
    let error = env.plain_http(&server, Some(env.records())).await.unwrap_err();
    assert_eq!(error, "Transcription API error 500: plain");
    assert_eq!(server.requests().len(), 4);
}

/// The plain repeat fails as the only request did before.
#[tokio::test]
async fn a_refusal_of_both_requests_fails_the_job_with_the_plain_answer() {
    let server = MockServer::always(Reply::status(401, "bad key"));
    let env = Env::new();
    let error = env.plain_http(&server, Some(env.records())).await.unwrap_err();
    assert_eq!(error, "Transcription API error 401: bad key");
    assert_eq!(server.requests().len(), 2);
}

/// Without WebVTT the files never carried times; the record now does, from
/// the shadow of the same whisper run.
#[tokio::test]
async fn a_local_plain_job_writes_the_same_txt_and_a_record_with_times() {
    use crate::whisper_local::shadow_tests::{local_run, set_12};
    let scratch = tempfile::tempdir().unwrap();
    let settings = AppSettings {
        transcription_mode: TranscriptionMode::LocalWhisper,
        export_webvtt: false,
        ..http(Some("en"))
    };
    let mut written = Vec::new();
    for window in [false, true] {
        let outcome = local_run(scratch.path(), set_12(window), window).await.outcome;
        let env = Env::new();
        let records = env.records();
        env.publish(&records, &settings, None, (outcome.transcript, outcome.record_cues), None)
            .await;
        let txt = fs::read_dir(env.out())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.extension().is_some_and(|e| e == "txt"));
        written.push(txt.map(|path| fs::read(path).unwrap()));
        let doc = records.store().unwrap().list("row-1").unwrap();
        if window {
            let doc = env.doc(&records);
            assert!(doc.has_times);
            assert!(doc.phrases.iter().all(|p| p.start_ms.is_some() && p.end_ms.is_some()));
        } else {
            assert!(doc.is_empty(), "a plan that did not ask gets no untimed record");
        }
    }
    assert!(written[0].is_some());
    assert_eq!(written[0], written[1]);
}

/// Card 149: subtitles of a record made with WebVTT off, through the chain of a
/// local window job, with labelled speakers.
#[tokio::test]
async fn a_record_made_without_webvtt_exports_subtitles_with_times_and_names() {
    use crate::record_export::{export_body, Format};
    use crate::whisper_local::shadow_tests::{local_run, set_12};
    let scratch = tempfile::tempdir().unwrap();
    let settings = AppSettings {
        transcription_mode: TranscriptionMode::LocalWhisper,
        export_webvtt: false,
        ..http(Some("en"))
    };
    let outcome = local_run(scratch.path(), set_12(true), true).await.outcome;
    let env = Env::new();
    let records = env.records();
    env.publish(&records, &settings, None, (outcome.transcript, outcome.record_cues), None)
        .await;
    assert!(fs::read_dir(env.out())
        .unwrap()
        .all(|entry| entry.unwrap().path().extension().is_none_or(|e| e != "vtt")));

    // Speakers are told apart on this computer, as the record screen does it.
    let store = records.store().unwrap();
    let doc = env.doc(&records);
    let separation = store
        .add_separation(
            &doc.id,
            &crate::record_store::NewSeparation {
                method: crate::speakers::SeparationMethod::Local,
                method_version: "test".to_string(),
                speaker_count_hint: None,
                turns: vec![crate::speakers::Turn {
                    start_ms: 0,
                    end_ms: 700_000,
                    label: "speaker_00".to_string(),
                }],
            },
        )
        .unwrap();
    store
        .apply(
            &doc.id,
            doc.revision,
            crate::record_store::Op::ApplySeparation {
                separation_id: separation,
            },
        )
        .unwrap();
    let doc = env.doc(&records);

    let srt = export_body(&doc, Format::Srt, false, "Speaker {n}", "").unwrap();
    let vtt = export_body(&doc, Format::Vtt, false, "Speaker {n}", "").unwrap();
    assert!(srt.starts_with("1\n00:00:") && srt.contains(" --> 00:"), "{srt}");
    assert!(srt.contains("\nSpeaker 1: "), "{srt}");
    assert!(vtt.starts_with("WEBVTT\n\n00:00:") && vtt.contains("<v Speaker 1>"), "{vtt}");
}

fn http(language: Option<&str>) -> AppSettings {
    AppSettings {
        transcription_mode: TranscriptionMode::HttpApi,
        export_webvtt: true,
        language: language.map(str::to_string),
        ..AppSettings::default()
    }
}

#[tokio::test]
async fn labels_added_after_recognition_reach_the_record_and_a_lost_span_gets_none() {
    let env = Env::new();
    let records = env.records();
    env.publish(&records, &http(Some("en")), None, speech_and_a_lost_span(), Some("Person 1"))
        .await;

    let store = records.store().unwrap();
    let id = store.list("row-1").unwrap()[0].id.clone();
    let doc = store.read(&id).unwrap();
    let speakers: Vec<(&str, bool)> = doc
        .phrases
        .iter()
        .map(|p| (p.kind.as_str(), p.speaker_id.is_some()))
        .collect();
    assert_eq!(speakers, [("speech", true), ("speech", true), ("lost", false)]);
    assert_eq!(env.value("SELECT method FROM separations").as_deref(), Some("pyannote"));
}

#[tokio::test]
async fn labels_the_source_gave_stay_source_voices() {
    let env = Env::new();
    let records = env.records();
    let (mut transcript, mut cues) = speech_and_a_lost_span();
    transcript.segments[0].speaker = Some("Speaker 1".to_string());
    if let Some(RecordCues { cues }) = &mut cues {
        if let RecordCue::Speech { speaker, .. } = &mut cues[0] {
            *speaker = Some("Speaker 1".to_string());
        }
    }
    env.publish(&records, &http(Some("en")), None, (transcript, cues), None)
        .await;

    assert_eq!(env.value("SELECT method FROM separations").as_deref(), Some("source-voice"));
}

#[tokio::test]
async fn the_record_language_is_what_was_decoded() {
    let local = |language: Option<&str>, label_speakers: bool| AppSettings {
        transcription_mode: TranscriptionMode::LocalWhisper,
        label_speakers,
        ..http(language)
    };
    for (settings, detected, expected) in [
        (http(Some("  de ")), None, Some("de")),
        (http(Some("   ")), None, None),
        (local(None, false), Some("uk"), Some("uk")),
        (local(Some("auto"), false), None, None),
        (local(Some("en"), true), None, Some("en")),
    ] {
        let env = Env::new();
        let records = env.records();
        env.publish(&records, &settings, detected, speech_and_a_lost_span(), None)
            .await;
        for table in ["records", "recognitions"] {
            assert_eq!(
                env.value(&format!("SELECT language FROM {table}")).as_deref(),
                expected,
                "{table}: {:?}",
                settings.language
            );
        }
    }
}

/// Site subtitles without phrase times, written with WebVTT off: the text file
/// is there, only the record is not made.
#[tokio::test]
async fn untimed_subtitles_are_not_reported_as_a_failure() {
    let env = Env::new();
    let records = env.records();
    let srt = env.dir.path().join("x.en.srt");
    fs::write(&srt, "Hello there\n\nHi\n").unwrap();
    save_subtitle_record(
        &records,
        &env.sink(),
        "row-1",
        "meeting",
        "https://example.com/v",
        "en",
        &srt,
        &env.dir.path().join("meeting.txt"),
    );

    let lines = env.journal.record_lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("no time for every phrase"), "{lines:?}");
    assert!(lines[0].contains("text file is written"), "{lines:?}");
    assert!(!lines[0].contains("not saved"), "{lines:?}");
}

/// The same row label names the record of a link, however its text was made.
#[test]
fn a_subtitle_record_is_named_like_the_row() {
    let env = Env::new();
    let records = env.records();
    let law = env.law(Some(records.clone()));
    let srt = env.dir.path().join("x.en.srt");
    fs::write(&srt, "1\n00:00:00,000 --> 00:00:01,000\nHello\n").unwrap();
    publish_subs_result(
        &law,
        &env.sink(),
        "row-1",
        1,
        "https://example.com/v",
        "row label",
        "2026-12-14",
        &http(Some("en")),
        &env.out(),
        &subs::srt_to_timed_transcript(&fs::read_to_string(&srt).unwrap(), true).unwrap(),
        &srt,
        "en",
        &subs::SubsProbe {
            id: None,
            title: Some("Title on the site".to_string()),
            subtitles: Default::default(),
            automatic_captions: Default::default(),
        },
    )
    .unwrap();

    assert_eq!(env.value("SELECT title FROM records").as_deref(), Some("row label"));
}

/// The stage that runs in the app goes through the step tested above.
#[test]
fn the_transcribe_stage_publishes_through_the_tested_step() {
    let source = include_str!("job.rs").replace("\r\n", "\n");
    let stage = &source[source.find("pub async fn run_transcribe_stage(").unwrap()..];
    let stage = &stage[..stage.find("\npub async fn ").unwrap()];
    assert!(stage.contains("publish_recognized_track("));
    assert!(stage.contains("cues: outcome.record_cues.take(),"));
    // Card 150: the copy is made of the WAV recognition heard.
    assert!(stage.contains("audio: Some(record_audio::AudioSource {"));
    assert!(stage.contains("input: wav_path,"));
    // Card 147: a job with a record asks for times; `law.records()` is `None` for REST.
    assert!(stage.contains("let keep_timings = asks_for_times(&law);"));
    assert!(stage.contains(".map(|plan| plan.keeping_timings(keep_timings));"));
}

/// Card 146: a link's row is named by the shortened link; its record is named by
/// the title the job saw.
#[test]
fn a_link_record_takes_the_site_title_only_in_place_of_the_link() {
    let label = "https://www.youtube.com/watch?v=abcdefghijklmnopqrstu…";
    assert_eq!(record_title(label, Some("How to feed a sourdough"), 1), "How to feed a sourdough");
    assert_eq!(record_title(label, Some("  "), 1), label);
    assert_eq!(record_title(label, None, 1), label);
    // A playlist's title is not the title of one of its tracks.
    assert_eq!(record_title(label, Some("My playlist"), 3), label);
    // An episode or a file already has a name.
    assert_eq!(record_title("Episode 12", Some("ep12.mp3"), 1), "Episode 12");
}

#[tokio::test]
async fn a_record_of_site_subtitles_is_named_by_the_video_title() {
    let env = Env::new();
    let records = env.records();
    let law = env.law(Some(records.clone()));
    let srt = env.dir.path().join("x.en.srt");
    fs::write(&srt, "1\n00:00:00,000 --> 00:00:01,000\nFirst video\n").unwrap();
    let settings = AppSettings {
        output_dir: Some(env.out().to_string_lossy().into_owned()),
        filename_template: "clip.{ext}".into(),
        ..AppSettings::default()
    };
    let timed = subs::srt_to_timed_transcript(&fs::read_to_string(&srt).unwrap(), false).unwrap();
    let probe = subs::parse_probe(r#"{"id":"one","title":"How to feed a sourdough"}"#).unwrap();
    let link = "https://www.youtube.com/watch?v=one";

    publish_subs_result(
        &law,
        &env.sink(),
        "row-1",
        1,
        link,
        link,
        "2026-12-14",
        &settings,
        &env.out(),
        &timed,
        &srt,
        "en",
        &probe,
    )
    .unwrap();

    let store = records.store().unwrap();
    assert_eq!(store.list("row-1").unwrap()[0].title, "How to feed a sourdough");
}

/// The user deletes the text files of one result: the name is free again.
fn delete_result(txt: &Path) {
    fs::remove_file(txt).unwrap();
    fs::remove_file(txt.with_extension("vtt")).unwrap();
}

/// What the window is told for the file a row shows.
fn shown(env: &Env, records: &Records, item: &str, txt: &Path) -> Option<String> {
    record_to_show(
        records.store().unwrap(),
        item,
        1,
        txt.to_str(),
        env.out().to_str(),
        None,
    )
    .unwrap()
}

/// "Make it again" that leaves no record: the new file is not the old record,
/// neither while it is there nor after it is deleted.
#[tokio::test]
async fn a_redo_without_a_record_under_a_new_name_never_shows_the_old_record() {
    let env = Env::new();
    let records = env.records();
    let law = env.law(Some(records.clone())).redoing(true);
    let first = env.run(&law, "row-1").await;
    assert!(shown(&env, &records, "row-1", &first).is_some());

    let second = env.run_with(&law, "row-1", false).await;
    assert_ne!(first, second);
    assert_eq!(shown(&env, &records, "row-1", &second), None);
    fs::remove_file(&second).unwrap();
    assert_eq!(shown(&env, &records, "row-1", &second), None);
}

#[tokio::test]
async fn a_redo_without_a_record_into_the_same_path_never_shows_the_old_record() {
    let env = Env::new();
    let records = env.records();
    let law = env.law(Some(records.clone())).redoing(true);
    let first = env.run(&law, "row-1").await;
    delete_result(&first);
    // The file alone went: its record is still shown.
    assert!(shown(&env, &records, "row-1", &first).is_some());

    let second = env.run_with(&law, "row-1", false).await;
    assert_eq!(first, second);
    assert_eq!(shown(&env, &records, "row-1", &second), None);
    fs::remove_file(&second).unwrap();
    assert_eq!(shown(&env, &records, "row-1", &second), None);
}

/// The store is held by another program while the job saves.
#[tokio::test]
async fn a_redo_with_a_locked_store_never_shows_the_old_record() {
    let env = Env::new();
    let records = env.records();
    let law = env.law(Some(records.clone())).redoing(true);
    let first = env.run(&law, "row-1").await;
    delete_result(&first);

    let other = rusqlite::Connection::open(db_path(&env.data())).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let second = env.run_with(&law, "row-1", false).await;
    other.execute_batch("ROLLBACK").unwrap();

    assert_eq!(first, second);
    assert_eq!(shown(&env, &records, "row-1", &second), None);
    fs::remove_file(&second).unwrap();
    assert_eq!(shown(&env, &records, "row-1", &second), None);
}

/// A new run of the app knows nothing of the locked store; the file's bytes do.
#[tokio::test]
async fn a_text_that_is_not_the_published_one_is_shown_as_the_file() {
    let env = Env::new();
    let records = env.records();
    let txt = env.run(&env.law(Some(records.clone())), "row-1").await;
    fs::write(&txt, "Changed since.").unwrap();
    assert_eq!(shown(&env, &records, "row-1", &txt), None);
}

/// Card 170: through the step a window job publishes by, a record is put to the sound of its WAV.
#[tokio::test]
async fn a_window_job_snaps_the_record_to_the_sound_of_its_wav() {
    let times = |vad: bool| {
        let env = Env::new();
        // A real header (the list chunk makes it 64 bytes), 1 s of quiet, 2 s of a tone.
        let mut wav = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        wav.extend(16u32.to_le_bytes());
        wav.extend([1, 0, 1, 0]);
        wav.extend(16_000u32.to_le_bytes());
        wav.extend(32_000u32.to_le_bytes());
        wav.extend([2, 0, 16, 0]);
        wav.extend(b"LIST");
        wav.extend(12u32.to_le_bytes());
        wav.extend([0u8; 12]);
        wav.extend(b"data");
        wav.extend(u32::MAX.to_le_bytes());
        assert_eq!(wav.len(), 64);
        wav.extend(vec![0u8; 32_000]);
        for i in 0..32_000 {
            wav.extend(((8_000.0 * (i as f32 * 0.3).sin()) as i16).to_le_bytes());
        }
        fs::write(env.wav(), wav).unwrap();
        env.vad.set(vad);
        env
    };
    for (vad, moved) in [(true, true)] {
        let env = times(vad);
        let records = env.records();
        let wav = env.wav();
        let cancel = CancellationToken::new();
        let copy = record_audio::AudioSource {
            input: &wav,
            ffmpeg: Path::new("ffmpeg-not-there"),
            run: &audio_save::SystemFfmpeg,
            cancel: &cancel,
        };
        env.run_job(&env.law(Some(records.clone())), "row-1", true, Some(copy), None).await;
        let first: i64 = env
            .value("SELECT CAST(start_ms AS TEXT) FROM phrases ORDER BY ord LIMIT 1")
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(first >= 900, moved, "vad={vad}: {first}");
    }
}
