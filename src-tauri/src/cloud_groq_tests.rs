//! Card 162: cloud recognition after `whisper-1` is turned off. Groq is
//! reached through the existing HTTP engine; a stand-in on 127.0.0.1 takes the
//! place of the service (nothing leaves the computer).

use std::cell::RefCell;
use std::path::Path;

use tokio_util::sync::CancellationToken;

use crate::cloud_service::{GROQ_BASE_URL, GROQ_MODEL};
use crate::decode_plan::{DecodePlan, HttpLaunch};
use crate::settings::{
    load_from, save_to, AppSettings, SecretSlot, SecretStore, TranscriptionMode,
};
use crate::test_http::{MockServer, Reply};
use crate::transcript_cleanup::RecordCue;
use crate::transcribe::{self, TimedTranscribeOutcome};
use crate::word_log::{self, WordLog};

const OLD_OPENAI_KEY: &str = "sk-old-openai-key";
const OPENAI_URL: &str = "https://api.openai.com/v1";

/// The answer of Groq `whisper-large-v3-turbo` to `verbose_json` with
/// `segment` and `word` granularities (shape of the Groq documentation).
const GROQ_ANSWER: &str = r#"{
  "task": "transcribe", "language": "Russian", "duration": 3.0,
  "text": "Привет, мир. Как дела?",
  "segments": [
    {"id": 0, "seek": 0, "start": 0.0, "end": 1.4, "text": " Привет, мир.",
     "tokens": [1, 2], "temperature": 0.0, "avg_logprob": -0.1,
     "compression_ratio": 0.9, "no_speech_prob": 0.01},
    {"id": 1, "seek": 0, "start": 1.6, "end": 2.8, "text": " Как дела?",
     "tokens": [3, 4], "temperature": 0.0, "avg_logprob": -0.1,
     "compression_ratio": 0.9, "no_speech_prob": 0.01}
  ],
  "words": [
    {"word": "Привет,", "start": 0.0, "end": 0.6},
    {"word": "мир.", "start": 0.7, "end": 1.4},
    {"word": "Как", "start": 1.6, "end": 2.0},
    {"word": "дела?", "start": 2.1, "end": 2.8}
  ],
  "x_groq": {"id": "req_01"}
}"#;

/// Three seconds of 16 kHz PCM behind a header the engine only skips.
fn wav(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("track.wav");
    std::fs::write(&path, vec![0u8; 64 + 3 * 32_000]).unwrap();
    path
}

async fn recognise(
    dir: &Path,
    base_url: &str,
    model: &str,
    key: &str,
) -> (Result<TimedTranscribeOutcome, String>, WordLog) {
    let launch = HttpLaunch {
        times_refused: Default::default(),
        base_url: base_url.to_string(),
        model: model.to_string(),
        language: Some("ru".to_string()),
        export_webvtt: false,
        shadow_timings: true,
    };
    word_log::capture(transcribe::transcribe_wav_maybe_split(
        &wav(dir),
        Path::new("ffmpeg-not-needed"),
        dir,
        &dir.join("checkpoints"),
        &launch,
        key,
        &CancellationToken::new(),
    ))
    .await
}

#[tokio::test]
async fn a_groq_shaped_answer_gives_a_record_with_phrase_and_word_times() {
    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::always(Reply::ok(GROQ_ANSWER));
    let base = format!("{}/openai/v1", server.url);

    let (outcome, words) = recognise(dir.path(), &base, GROQ_MODEL, "gsk-test").await;

    let outcome = outcome.unwrap();
    // The request is the one Groq documents.
    let seen = server.requests();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].request_line.contains("/openai/v1/audio/transcriptions"));
    assert_eq!(seen[0].header("authorization"), Some("Bearer gsk-test"));
    for part in [GROQ_MODEL, "verbose_json", "segment", "word", "timestamp_granularities[]"] {
        assert!(seen[0].body.contains(part), "{part}");
    }
    // The text is the `text` of the answer; the times go to the record.
    assert_eq!(outcome.transcript.text, "Привет, мир. Как дела?");
    let cues = outcome.record_cues.expect("phrase times");
    let spans: Vec<(u64, u64, String)> = cues
        .cues
        .iter()
        .map(|cue| match cue {
            RecordCue::Speech { start_ms, end_ms, text, .. } => {
                (*start_ms, *end_ms, text.trim().to_string())
            }
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        spans,
        [
            (0, 1_400, "Привет, мир.".to_string()),
            (1_600, 2_800, "Как дела?".to_string())
        ]
    );
    let per_phrase = words.words_for(&cues);
    assert_eq!(per_phrase[0].len(), 2);
    assert_eq!(per_phrase[1].len(), 2);
    assert_eq!(per_phrase[1][1], (2_100, 2_800, "дела?".to_string()));
}

#[tokio::test]
async fn a_server_that_echoes_the_key_does_not_leak_it_into_the_error() {
    let dir = tempfile::tempdir().unwrap();
    // A service (or a proxy posing as one) that reflects the Authorization
    // header back in its error body must not leak the key into the job error.
    let body = r#"{"error":"bad auth: Bearer gsk-secret-key-123"}"#;
    let server = MockServer::always(Reply::status(401, body));
    let base = format!("{}/openai/v1", server.url);

    let (outcome, _words) = recognise(dir.path(), &base, GROQ_MODEL, "gsk-secret-key-123").await;

    let err = outcome.expect_err("a 401 is an error");
    assert!(!err.contains("gsk-secret-key-123"), "key leaked: {err}");
    assert!(err.contains("[redacted]"), "key not redacted: {err}");
}

#[test]
fn new_settings_point_at_groq_and_the_preset_is_the_documented_one() {
    assert_eq!(GROQ_BASE_URL, "https://api.groq.com/openai/v1");
    assert_eq!(GROQ_MODEL, "whisper-large-v3-turbo");
    let fresh = AppSettings::default();
    assert_eq!(fresh.api_base_url, GROQ_BASE_URL);
    assert_eq!(fresh.api_model, GROQ_MODEL);
    assert!(fresh.api_key.is_empty());
}

/// An in-memory credential store.
#[derive(Default)]
struct Keys(RefCell<Option<String>>);

impl SecretStore for Keys {
    fn get(&self, slot: SecretSlot) -> Result<Option<String>, String> {
        Ok(match slot {
            SecretSlot::ApiKey => self.0.borrow().clone(),
            _ => None,
        })
    }
    fn set(&self, slot: SecretSlot, value: &str) -> Result<(), String> {
        if slot == SecretSlot::ApiKey {
            *self.0.borrow_mut() = (!value.trim().is_empty()).then(|| value.to_string());
        }
        Ok(())
    }
}

fn openai_settings() -> AppSettings {
    AppSettings {
        transcription_mode: TranscriptionMode::HttpApi,
        api_base_url: OPENAI_URL.to_string(),
        api_model: "whisper-1".to_string(),
        api_key: OLD_OPENAI_KEY.to_string(),
        ..AppSettings::default()
    }
}

/// REST (and the window) with saved settings: nothing is rewritten by the new
/// default, and the request is the one they asked for.
#[test]
fn saved_openai_settings_are_read_back_and_planned_as_they_were() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let keys = Keys::default();
    save_to(&path, &keys, &openai_settings()).unwrap();
    let file_before = std::fs::read(&path).unwrap();

    let loaded = load_from(&path, &keys).unwrap();

    assert_eq!(loaded.api_base_url, OPENAI_URL);
    assert_eq!(loaded.api_model, "whisper-1");
    assert_eq!(loaded.api_key, OLD_OPENAI_KEY);
    assert_eq!(std::fs::read(&path).unwrap(), file_before, "loading wrote the file");
    let plan = DecodePlan::from_settings(&loaded, None).unwrap();
    let launch = plan.http_launch().unwrap();
    assert_eq!((launch.base_url.as_str(), launch.model.as_str()), (OPENAI_URL, "whisper-1"));
}

/// "Switch to Groq": the screen writes the Groq address and model and an empty
/// key in one save. Afterwards no request to the Groq host carries the old key.
#[tokio::test]
async fn after_the_switch_no_request_to_the_new_host_carries_the_old_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let keys = Keys::default();
    save_to(&path, &keys, &openai_settings()).unwrap();
    assert_eq!(keys.get(SecretSlot::ApiKey).unwrap().as_deref(), Some(OLD_OPENAI_KEY));

    let server = MockServer::always(Reply::ok(GROQ_ANSWER));
    let groq = format!("{}/openai/v1", server.url);
    let mut switched = load_from(&path, &keys).unwrap();
    switched.api_base_url = groq.clone();
    switched.api_model = GROQ_MODEL.to_string();
    switched.api_key.clear();
    save_to(&path, &keys, &switched).unwrap();

    // The old key is gone from the store and from the file.
    assert_eq!(keys.get(SecretSlot::ApiKey).unwrap(), None);
    assert!(!String::from_utf8_lossy(&std::fs::read(&path).unwrap()).contains(OLD_OPENAI_KEY));
    // The task does not leave without a new key.
    let after = load_from(&path, &keys).unwrap();
    assert!(after.api_key.is_empty());
    let (refused, _) = recognise(dir.path(), &after.api_base_url, &after.api_model, &after.api_key).await;
    assert!(refused.unwrap_err().contains("API key is empty"));
    assert!(server.requests().is_empty(), "a request left without a key");

    // The user types the Groq key: that key, and only that one, goes out.
    let mut typed = after;
    typed.api_key = "gsk-new-groq-key".to_string();
    save_to(&path, &keys, &typed).unwrap();
    let ready = load_from(&path, &keys).unwrap();
    let (done, _) = recognise(dir.path(), &ready.api_base_url, &ready.api_model, &ready.api_key).await;
    assert!(done.unwrap().record_cues.is_some());
    let seen = server.requests();
    assert!(!seen.is_empty());
    for request in &seen {
        assert_eq!(request.header("authorization"), Some("Bearer gsk-new-groq-key"));
        assert!(!format!("{request:?}").contains(OLD_OPENAI_KEY));
    }
}
