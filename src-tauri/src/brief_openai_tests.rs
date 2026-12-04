//! Card 83: Brief through an OpenAI-compatible service, a local one included.
//! The service is a stand-in on 127.0.0.1; the credential store is in memory.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::brief_openai::{is_local_address, OpenAiProvider};
use crate::brief_pipeline::{build_provider, check_service, run_pipeline_with_provider};
use crate::brief_provider::{BriefDoc, BriefFrame, BriefProvider};
use crate::progress::{JobEvent, ProgressSink, SinkHandle};
use crate::settings::{
    load_from, save_to, AppSettings, BriefDocMode, BriefProviderKind, SecretSlot, SecretStore,
};
use crate::test_http::{MockServer, Reply};

const KEY: &str = "sk-ZQXFAKE-brief-marker-83";

#[derive(Default)]
struct Store(Mutex<HashMap<&'static str, String>>);

fn name(slot: SecretSlot) -> &'static str {
    match slot {
        SecretSlot::BriefApiKey => "brief",
        SecretSlot::ApiKey => "api",
        SecretSlot::GeminiApiKey => "gemini",
        SecretSlot::HfToken => "hf",
        SecretSlot::ApiBearerToken => "rest",
    }
}

impl SecretStore for Store {
    fn get(&self, slot: SecretSlot) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(name(slot)).cloned())
    }

    fn set(&self, slot: SecretSlot, value: &str) -> Result<(), String> {
        let mut all = self.0.lock().unwrap();
        if value.is_empty() {
            all.remove(name(slot));
        } else {
            all.insert(name(slot), value.to_string());
        }
        Ok(())
    }
}

#[derive(Default)]
struct Log(Mutex<Vec<String>>);

impl ProgressSink for Log {
    fn emit(&self, event: JobEvent) {
        if let JobEvent::QueueJobProgress(p) = event {
            self.0.lock().unwrap().push(format!("{}: {}", p.phase, p.message));
        }
    }
}

fn chat(content: &str) -> Reply {
    Reply::ok(serde_json::json!({
        "choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": content}}]
    }))
}

const DOC: &str = r#"{"title":"Call","summary":"done"}"#;

fn settings_for(url: &str) -> AppSettings {
    AppSettings {
        brief_provider: BriefProviderKind::OpenAiCompatible,
        brief_base_url: format!("{url}/v1"),
        brief_openai_model: "small-model".to_string(),
        ..AppSettings::default()
    }
}

/// Settings as the application holds them after they were saved and read back.
fn saved(settings: &AppSettings, store: &Store, dir: &std::path::Path) -> AppSettings {
    let path = dir.join("settings.json");
    save_to(&path, store, settings).unwrap();
    load_from(&path, store).unwrap()
}

struct Run {
    result: Result<PathBuf, String>,
    log: Vec<String>,
    dir: tempfile::TempDir,
}

impl Run {
    fn everything_said(&self) -> String {
        format!("{:?}\n{}", self.result, self.log.join("\n"))
    }

    fn markdown(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("call.brief.md")).unwrap()
    }
}

async fn brief(
    settings: &AppSettings,
    provider: Box<dyn BriefProvider>,
    cancel: CancellationToken,
) -> Run {
    let dir = tempfile::tempdir().unwrap();
    let transcript = dir.path().join("call.txt");
    std::fs::write(&transcript, "We agreed to ship on Friday.").unwrap();
    let log = Arc::new(Log::default());
    let sink: SinkHandle = log.clone();
    let result = run_pipeline_with_provider(
        &sink, "job", &transcript, None, None, settings, &cancel, provider,
    )
    .await;
    let log = log.0.lock().unwrap().clone();
    Run { result, log, dir }
}

/// The way the application starts a Brief: the provider comes from the settings.
async fn brief_with(settings: &AppSettings, store: &Store) -> Run {
    let provider = build_provider(settings, store).unwrap().provider;
    brief(settings, provider, CancellationToken::new()).await
}

fn direct(server: &MockServer, key: Option<&str>) -> OpenAiProvider {
    OpenAiProvider::new(
        &format!("{}/v1", server.url),
        "small-model",
        key.map(str::to_string),
        BriefDocMode::Brief,
    )
    .unwrap()
    .with_retry_delay(Duration::from_millis(1))
}

#[tokio::test]
async fn a_brief_is_made_through_the_chosen_service() {
    let server = MockServer::always(chat(DOC));
    let store = Store::default();
    let dir = tempfile::tempdir().unwrap();
    let mut asked = settings_for(&server.url);
    asked.brief_api_key = KEY.to_string();
    let settings = saved(&asked, &store, dir.path());

    let run = brief_with(&settings, &store).await;

    assert!(run.result.is_ok(), "{:?}", run.result);
    assert!(run.markdown().contains("done"));
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert!(
        requests[0].request_line.starts_with("POST /v1/chat/completions "),
        "{}",
        requests[0].request_line
    );
    assert_eq!(
        requests[0].header("authorization"),
        Some(format!("Bearer {KEY}").as_str())
    );
    let body = requests[0].json();
    assert_eq!(body["model"], "small-model");
    assert!(body.to_string().contains("We agreed to ship on Friday."));
    // 127.0.0.1 does not leave the computer.
    assert!(
        run.log.iter().any(|l| l.contains("does not leave this computer")),
        "{:?}",
        run.log
    );
    assert!(!run.everything_said().contains("ZQXFA"));
}

#[tokio::test]
async fn without_a_key_no_authorization_is_sent() {
    let server = MockServer::always(chat(DOC));
    let run = brief_with(&settings_for(&server.url), &Store::default()).await;
    assert!(run.result.is_ok(), "{:?}", run.result);
    assert_eq!(server.requests()[0].header("authorization"), None);
}

#[tokio::test]
async fn failures_of_the_service_are_named_without_the_key() {
    let echo = format!(r#"{{"error":{{"message":"bad key {KEY}"}}}}"#);
    for (reply, expected, requests) in [
        (Reply::status(401, &echo), "401", 1),
        (Reply::status(429, &echo), "rate limit", 3),
        (Reply::ok(""), "not JSON", 1),
        (Reply::ok(format!("<html>{KEY}</html>")), "not JSON", 1),
        (Reply::ok(r#"{"choices":[]}"#), "no text", 1),
        (chat(""), "no text", 1),
        (chat(&format!("Sorry, {KEY}")), "not JSON", 1),
        (chat("{}"), "empty design document", 1),
        (
            Reply::ok(r#"{"choices":[{"finish_reason":"length","message":{"content":"{"}}]}"#),
            "length",
            1,
        ),
    ] {
        let server = MockServer::always(reply);
        let settings = settings_for(&server.url);
        let run = brief(
            &settings,
            Box::new(direct(&server, Some(KEY))),
            CancellationToken::new(),
        )
        .await;
        let error = run.result.clone().unwrap_err();
        assert!(error.contains(expected), "{expected}: {error}");
        assert!(!run.everything_said().contains("ZQXFA"), "{}", run.everything_said());
        assert_eq!(server.requests().len(), requests, "{expected}");
    }
}

#[tokio::test]
async fn a_service_that_does_not_answer_times_out() {
    let server = MockServer::always(Reply::Silence);
    let settings = settings_for(&server.url);
    let provider = direct(&server, None).with_timeout(Duration::from_millis(500));
    let run = tokio::time::timeout(
        Duration::from_secs(20),
        brief(&settings, Box::new(provider), CancellationToken::new()),
    )
    .await
    .expect("the request has no time limit");
    let error = run.result.unwrap_err();
    assert!(error.contains("did not answer"), "{error}");
    assert!(!error.contains("127.0.0.1"), "{error}");
}

#[tokio::test]
async fn stop_during_a_request_is_cancelled() {
    let server = MockServer::always(Reply::Silence);
    let settings = settings_for(&server.url);
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        stop.cancel();
    });
    let run = tokio::time::timeout(
        Duration::from_secs(20),
        brief(&settings, Box::new(direct(&server, None)), cancel),
    )
    .await
    .expect("Stop did not end the request");
    assert_eq!(run.result.unwrap_err(), crate::pipeline::JOB_CANCELLED_MSG);
}

#[tokio::test]
async fn a_model_that_takes_no_images_gets_the_text_alone() {
    let server = MockServer::start(|request, _| {
        if request.body.contains("image_url") {
            Reply::status(400, r#"{"error":{"message":"this model does not support images"}}"#)
        } else {
            chat(DOC)
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let frame = BriefFrame {
        index: 0,
        seconds: 5.0,
        label: "screen".to_string(),
        path: dir.path().join("frame.png"),
        caption: String::new(),
    };
    std::fs::write(&frame.path, b"pixels").unwrap();

    let doc = direct(&server, None)
        .generate_doc("text", std::slice::from_ref(&frame), "call.mp4", &CancellationToken::new())
        .await
        .unwrap();

    assert!(doc.without_frames);
    assert_eq!(doc.summary, "done");
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].body.contains("data:image/png;base64,"));
    assert!(!requests[1].body.contains("image_url"));

    // The document says it, in the result the user reads.
    let doc = crate::brief_result::BriefResult::from_doc(&doc, Default::default(), false);
    let md = crate::brief_md::stage_design_markdown(&doc, &[], dir.path(), "call")
        .unwrap()
        .commit()
        .unwrap();
    assert!(std::fs::read_to_string(md).unwrap().contains("Without frames"));
}

#[tokio::test]
async fn another_error_with_images_is_not_taken_for_a_refusal_of_images() {
    let server = MockServer::always(Reply::status(400, r#"{"error":"context length exceeded"}"#));
    let frame = BriefFrame {
        index: 0,
        seconds: 5.0,
        label: "screen".to_string(),
        path: PathBuf::from("missing.png"),
        caption: String::new(),
    };
    let error = direct(&server, None)
        .generate_doc("text", &[frame], "call.mp4", &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(error.contains("context length exceeded"), "{error}");
    assert_eq!(server.requests().len(), 1);
}

// ── The key ─────────────────────────────────────────────────────────────────

#[tokio::test]
async fn the_key_stays_out_of_the_settings_file_and_with_its_address() {
    let first = MockServer::always(chat(DOC));
    let second = MockServer::always(chat(DOC));
    let store = Store::default();
    let dir = tempfile::tempdir().unwrap();
    let mut asked = settings_for(&first.url);
    asked.brief_api_key = KEY.to_string();
    let settings = saved(&asked, &store, dir.path());
    assert_eq!(settings.brief_api_key, KEY);
    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
        assert!(!text.contains("ZQXFA"), "{text}");
    }

    // Another host in the draft, not saved yet.
    let mut moved = settings.clone();
    moved.brief_base_url = format!("{}/v1", second.url);
    brief_with(&moved, &store).await;
    // The same after it was saved, twice.
    let moved = saved(&moved, &store, dir.path());
    let moved = saved(&moved, &store, dir.path());
    let run = brief_with(&moved, &store).await;

    let requests = second.requests();
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|r| r.header("authorization").is_none()));
    assert!(
        run.log.iter().any(|l| l.contains("was not sent")),
        "{:?}",
        run.log
    );

    // Back at its own address the key goes again.
    brief_with(&settings, &store).await;
    assert!(first.requests()[0].header("authorization").is_some());

    // A new key belongs to the address it was saved with.
    let mut renewed = moved.clone();
    renewed.brief_api_key = format!("{KEY}-new");
    let renewed = saved(&renewed, &store, dir.path());
    brief_with(&renewed, &store).await;
    let last = second.requests().pop().unwrap();
    assert_eq!(
        last.header("authorization"),
        Some(format!("Bearer {KEY}-new").as_str())
    );

    // An emptied key leaves the store.
    let mut removed = renewed.clone();
    removed.brief_api_key.clear();
    saved(&removed, &store, dir.path());
    assert_eq!(store.get(SecretSlot::BriefApiKey).unwrap(), None);
}

/// Answers one request with a 307 to `location`; the receiver gets the head of
/// that request. The body echoes the key, as a service might.
fn redirecting_server(location: String) -> (String, std::sync::mpsc::Receiver<String>) {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (sent, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut data = Vec::new();
        let mut chunk = [0u8; 4096];
        // The whole request, so that closing the socket does not reset it.
        loop {
            let n = stream.read(&mut chunk).unwrap();
            data.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&data).to_ascii_lowercase();
            let complete = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                let length = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                body.len() >= length
            });
            if n == 0 || complete {
                break;
            }
        }
        sent.send(String::from_utf8_lossy(&data).into_owned()).unwrap();
        let body = format!("moved, key {KEY}");
        let response = format!(
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: {location}\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).unwrap();
    });
    (url, received)
}

#[tokio::test]
async fn the_key_does_not_follow_a_redirect_to_another_origin() {
    // Another port is another origin; `localhost` is another host name on top.
    for host in ["localhost", "127.0.0.1"] {
        let target = MockServer::always(chat(DOC));
        let location = target.url.replace("127.0.0.1", host) + "/v1/elsewhere";
        let (url, origin) = redirecting_server(location);
        let provider = OpenAiProvider::new(
            &format!("{url}/v1"),
            "small-model",
            Some(KEY.to_string()),
            BriefDocMode::Brief,
        )
        .unwrap();

        let error = provider
            .check(&CancellationToken::new())
            .await
            .unwrap_err();

        let first = origin.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(first.contains(KEY), "the key was not sent to its own address");
        // Neither the key nor the text goes on.
        assert!(target.requests().is_empty(), "{host}: the redirect was followed");
        assert!(error.contains("307"), "{error}");
        assert!(!error.contains("ZQXFA"), "{error}");
    }
}

#[test]
fn only_these_addresses_stay_on_the_computer() {
    for local in [
        "http://127.0.0.1:11434/v1",
        "http://localhost:11434/v1",
        "http://LOCALHOST/v1",
        "http://[::1]:8080/v1",
    ] {
        assert!(is_local_address(local), "{local}");
    }
    for external in [
        "https://api.openai.com/v1",
        "http://192.168.1.10:11434/v1",
        "http://10.0.0.2/v1",
        "http://host.local/v1",
        "http://localhost.example.com/v1",
        "http://127.0.0.1.example.com/v1",
        "http://0.0.0.0:11434/v1",
        "not an address",
        "",
    ] {
        assert!(!is_local_address(external), "{external}");
    }
}

#[test]
fn an_address_that_cannot_be_used_is_refused() {
    for url in ["", "api.openai.com", "file:///tmp/x", "http://user:secret@127.0.0.1/v1"] {
        let error = OpenAiProvider::new(url, "m", None, BriefDocMode::Brief)
            .err()
            .unwrap_or_else(|| panic!("{url} accepted"));
        assert!(!error.contains("secret"), "{error}");
    }
}

#[tokio::test]
async fn the_service_can_be_checked() {
    let server = MockServer::always(chat("ok"));
    let checked = check_service(&settings_for(&server.url), &Store::default())
        .await
        .unwrap();
    assert!(checked.local);
    assert_eq!(server.requests().len(), 1);
    assert!(!server.requests()[0].body.contains("transcript"));

    let server = MockServer::always(Reply::status(401, "no"));
    let error = check_service(&settings_for(&server.url), &Store::default())
        .await
        .unwrap_err();
    assert!(error.contains("401"), "{error}");
}

// ── Which service ───────────────────────────────────────────────────────────

#[test]
fn a_new_installation_has_no_service_and_old_settings_stay_with_gemini() {
    let dir = tempfile::tempdir().unwrap();
    let new = load_from(&dir.path().join("settings.json"), &Store::default()).unwrap();
    assert_eq!(new.brief_provider, BriefProviderKind::NotChosen);
    let error = build_provider(&new, &Store::default()).err().unwrap();
    assert!(error.contains("Choose"), "{error}");

    // A file saved before the field existed.
    let path = dir.path().join("old.json");
    let mut doc = serde_json::to_value(AppSettings::default()).unwrap();
    let fields = doc.as_object_mut().unwrap();
    for field in ["briefProvider", "briefBaseUrl", "briefOpenaiModel", "briefApiKey"] {
        fields.remove(field);
    }
    std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
    let old = load_from(&path, &Store::default()).unwrap();
    assert_eq!(old.brief_provider, BriefProviderKind::Gemini);
    let error = build_provider(&old, &Store::default()).err().unwrap();
    assert!(error.contains("Gemini API key"), "{error}");

    let store = Store::default();
    store.set(SecretSlot::GeminiApiKey, "gm-made-up").unwrap();
    assert!(build_provider(&old, &store).is_ok());
}

#[test]
fn a_brief_document_without_the_field_has_frames() {
    assert!(!BriefDoc::default().without_frames);
}
