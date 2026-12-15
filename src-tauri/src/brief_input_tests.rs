//! Card 85: a summary from any finished transcript file (TXT, SRT, VTT), without
//! the recording. The service is a stand-in on 127.0.0.1.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use crate::brief_input::TranscriptInput;
use crate::brief_pipeline::run_brief_from_file;
use crate::progress::{JobEvent, ProgressSink, SinkHandle};
use crate::send_consent::{ConsentStore, Gate};
use crate::settings::{AppSettings, BriefProviderKind, SecretSlot, SecretStore};
use crate::test_http::{MockServer, Reply};

struct NoSecrets;

impl SecretStore for NoSecrets {
    fn get(&self, _: SecretSlot) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn set(&self, _: SecretSlot, _: &str) -> Result<(), String> {
        Ok(())
    }
}

struct Silent;

impl ProgressSink for Silent {
    fn emit(&self, _: JobEvent) {}
}

/// The model claims a time for its decision, whatever it was given.
const DOC: &str = r#"{"title":"Call","summary":"done","decisions":[{"text":"Ship it","timestamp":"00:12:34"}]}"#;

fn service() -> MockServer {
    MockServer::always(Reply::ok(serde_json::json!({
        "choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": DOC}}]
    })))
}

async fn summarize(server: &MockServer, input: &Path) -> Result<PathBuf, String> {
    summarize_edited(server, input, None).await
}

async fn summarize_edited(
    server: &MockServer,
    input: &Path,
    edited: Option<TranscriptInput>,
) -> Result<PathBuf, String> {
    let settings = AppSettings {
        brief_provider: BriefProviderKind::OpenAiCompatible,
        brief_base_url: format!("{}/v1", server.url),
        brief_openai_model: "small-model".to_string(),
        ..AppSettings::default()
    };
    let sink: SinkHandle = Arc::new(Silent);
    run_brief_from_file(
        &sink,
        "job",
        input,
        None,
        &settings,
        &CancellationToken::new(),
        &NoSecrets,
        // The stand-in is on this computer: no consent is asked.
        &Gate::new(ConsentStore::open(
            input.with_file_name("send-consent.json"),
            false,
        )),
        edited,
    )
    .await
}

/// Card 149: a text changed in the app is what the service gets; the file
/// keeps its own words.
#[tokio::test]
async fn the_edited_text_is_summarized_in_place_of_the_file() {
    let server = service();
    let dir = tempfile::tempdir().unwrap();
    let input = file(dir.path(), "talk.txt", "We agreed to shop on Friday.\n");
    let vtt = "WEBVTT\n\n00:12:34.000 --> 00:12:40.000\nWe agreed to ship on Friday.\n";
    let edited = TranscriptInput {
        text: vtt.to_string(),
        vtt: Some(vtt.to_string()),
    };

    let pdf = summarize_edited(&server, &input, Some(edited)).await.unwrap();

    assert!(sent(&server).contains("ship on Friday"));
    assert!(!sent(&server).contains("shop on Friday"));
    assert!(markdown_of(&pdf).contains("12:34"));
}

fn file(dir: &Path, name: &str, content: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, content).unwrap();
    path
}

fn markdown_of(pdf: &Path) -> String {
    std::fs::read_to_string(pdf.with_extension("md")).unwrap()
}

fn sent(server: &MockServer) -> String {
    format!("{:?}", server.requests())
}

#[tokio::test]
async fn plain_text_without_times_gets_no_invented_marks_and_stays_as_it_was() {
    let server = service();
    let dir = tempfile::tempdir().unwrap();
    let input = file(dir.path(), "talk.txt", "\u{feff}We agreed to ship on Friday.\n");

    let pdf = summarize(&server, &input).await.unwrap();

    assert!(!markdown_of(&pdf).contains("12:34"), "{}", markdown_of(&pdf));
    assert!(sent(&server).contains("ship on Friday"));
    assert!(!sent(&server).contains('\u{feff}'));
    assert_eq!(
        std::fs::read_to_string(&input).unwrap(),
        "\u{feff}We agreed to ship on Friday.\n"
    );
}

#[tokio::test]
async fn text_with_times_keeps_the_marks() {
    let server = service();
    let dir = tempfile::tempdir().unwrap();
    let input = file(dir.path(), "talk.txt", "[00:12:34] We agreed to ship on Friday.\n");

    let pdf = summarize(&server, &input).await.unwrap();

    assert!(markdown_of(&pdf).contains("12:34"), "{}", markdown_of(&pdf));
}

#[tokio::test]
async fn srt_and_vtt_are_read_with_their_times() {
    for (name, content) in [
        (
            "talk.srt",
            "1\r\n00:12:30,000 --> 00:12:40,000\r\nShip on Friday.\r\n",
        ),
        (
            "talk.vtt",
            "\u{feff}WEBVTT\n\n00:12:30.000 --> 00:12:40.000\nShip on Friday.\n",
        ),
    ] {
        let server = service();
        let dir = tempfile::tempdir().unwrap();
        let input = file(dir.path(), name, content);

        let pdf = summarize(&server, &input).await.unwrap();

        assert!(markdown_of(&pdf).contains("12:34"), "{name}");
        assert!(sent(&server).contains("00:12:30.000 --> 00:12:40.000"), "{name}");
        assert_eq!(std::fs::read_to_string(&input).unwrap(), content, "{name}");
    }
}

#[tokio::test]
async fn an_empty_input_fails_before_any_request() {
    for (name, content) in [
        ("a.txt", "\u{feff}  \n\n"),
        ("b.vtt", "WEBVTT\n\n"),
        ("c.srt", "1\n00:00:01,000 --> 00:00:02,000\n\n"),
    ] {
        let server = service();
        let dir = tempfile::tempdir().unwrap();
        let input = file(dir.path(), name, content);

        let error = summarize(&server, &input).await.unwrap_err();

        assert!(error.contains("no text"), "{name}: {error}");
        assert!(server.requests().is_empty(), "{name}");
    }
}

#[tokio::test]
async fn bytes_that_are_not_utf8_are_refused_with_a_code_the_window_translates() {
    let server = service();
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("talk.txt");
    std::fs::write(&input, [0xff, 0xfe, 0x41]).unwrap();

    let error = summarize(&server, &input).await.unwrap_err();

    assert!(error.starts_with("transcript-not-utf8: "), "{error}");
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn a_file_over_the_limit_is_refused_before_any_request() {
    let server = service();
    let dir = tempfile::tempdir().unwrap();
    let input = file(dir.path(), "talk.txt", &"a".repeat(5 * 1024 * 1024 + 1));

    let error = summarize(&server, &input).await.unwrap_err();

    assert!(error.starts_with("transcript-too-large: "), "{error}");
    assert!(error.contains("5 MB"), "{error}");
    assert!(server.requests().is_empty());
}

/// Subtitles that merely share the name (another language, another take) are
/// neither sent nor taken for the times of this text.
#[tokio::test]
async fn a_neighbouring_vtt_of_other_words_is_not_mixed_into_a_txt() {
    let server = service();
    let dir = tempfile::tempdir().unwrap();
    let input = file(dir.path(), "talk.txt", "We agreed to ship on Friday.");
    file(
        dir.path(),
        "talk.vtt",
        "WEBVTT\n\n00:12:30.000 --> 00:12:40.000\nCompletely unrelated subtitles here.\n",
    );

    let pdf = summarize(&server, &input).await.unwrap();

    assert!(sent(&server).contains("ship on Friday"));
    assert!(!sent(&server).contains("unrelated subtitles"));
    assert!(!markdown_of(&pdf).contains("12:34"));
}

/// The timed pair of our own transcripts says the same words.
#[tokio::test]
async fn the_timed_pair_of_a_txt_is_used() {
    let server = service();
    let dir = tempfile::tempdir().unwrap();
    let input = file(dir.path(), "talk.txt", "We agreed to ship on Friday.");
    file(
        dir.path(),
        "talk.vtt",
        "WEBVTT\n\n00:12:30.000 --> 00:12:40.000\n<v Ann>We agreed to ship on Friday.</v>\n",
    );

    let pdf = summarize(&server, &input).await.unwrap();

    assert!(sent(&server).contains("00:12:30.000 --> 00:12:40.000"));
    assert!(markdown_of(&pdf).contains("12:34"));
}

#[tokio::test]
async fn files_already_there_are_never_written_over() {
    let server = service();
    let dir = tempfile::tempdir().unwrap();
    let input = file(dir.path(), "talk.txt", "We agreed.");
    let theirs = file(dir.path(), "talk.brief.md", "my own notes");

    let pdf = summarize(&server, &input).await.unwrap();

    assert_eq!(std::fs::read_to_string(theirs).unwrap(), "my own notes");
    assert_eq!(pdf, dir.path().join("talk (2).brief.pdf"));
    let again = summarize(&server, &input).await.unwrap();
    assert_eq!(again, dir.path().join("talk (3).brief.pdf"));
}

/// Card 149: a record whose words were all removed is not summarized, as an
/// empty file is not.
#[tokio::test]
async fn an_edited_text_without_words_makes_no_request() {
    let server = service();
    let dir = tempfile::tempdir().unwrap();
    let input = file(dir.path(), "talk.txt", "We agreed to ship on Friday.\n");
    let nothing = TranscriptInput {
        text: String::new(),
        vtt: None,
    };

    let error = summarize_edited(&server, &input, Some(nothing)).await.unwrap_err();

    assert!(error.contains("no text"), "{error}");
    assert!(server.requests().is_empty());
}
