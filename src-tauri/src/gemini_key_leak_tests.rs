//! Card 32: the Gemini API key must not travel in the URL and must not show up in error texts.
//!
//! Every test drives the same functions the app calls, pointed at a local address:
//! `vision::ocr_via_gemini` (image OCR), `vision::validate_model_at` and the
//! `BriefProvider` methods of `GeminiProvider`. The key is a fake marker.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use tokio::net::TcpSocket;
use tokio_util::sync::CancellationToken;

use crate::brief_provider::{BriefFrame, BriefProvider, GeminiProvider};
use crate::progress::{JobEvent, ProgressSink, SinkHandle};
use crate::settings::{AppSettings, BriefDocMode, VisionMode};

/// Fake key. `KEY_HEAD` is short enough to survive a truncation that cuts the key in two.
const KEY: &str = "ZQXFAKE-GEMINI-KEY-MARKER-7f3a9c2e1b";
const KEY_HEAD: &str = "ZQXFA";
const MODEL: &str = "gemini-test-model";

const OCR_EXCERPT_CHARS: usize = 300;
const BRIEF_EXCERPT_CHARS: usize = 400;

struct NullSink;

impl ProgressSink for NullSink {
    fn emit(&self, _event: JobEvent) {}
}

// ── Local HTTP server ─────────────────────────────────────────────────────────

/// A base URL on a local port nobody listens on. The socket is bound but never listens:
/// hold it for as long as the URL is in use, so that a parallel test cannot get the port.
fn closed_base_url() -> (TcpSocket, String) {
    let socket = TcpSocket::new_v4().expect("socket");
    socket
        .bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .expect("bind");
    let port = socket.local_addr().expect("addr").port();
    (socket, format!("http://127.0.0.1:{port}/v1beta"))
}

/// One request as the server saw it.
struct Seen {
    request_line: String,
    headers: Vec<(String, String)>,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

fn read_request(stream: &mut TcpStream) -> Seen {
    let mut data = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        let n = stream.read(&mut chunk).expect("read request head");
        assert!(n > 0, "connection closed before the request head ended");
        data.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&data[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or_default().to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().to_string(), v.trim().to_string()))
        .collect();
    let seen = Seen {
        request_line,
        headers,
    };

    // Drain the body, so that closing the socket does not reset the connection.
    let body_len: usize = seen
        .header("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut left = body_len.saturating_sub(data.len() - head_end - 4);
    while left > 0 {
        let n = stream.read(&mut chunk).expect("read request body");
        assert!(n > 0, "connection closed before the request body ended");
        left = left.saturating_sub(n);
    }
    seen
}

/// Serve exactly one request with the given status line and body.
fn serve_once(status: &str, body: &str) -> (String, mpsc::Receiver<Seen>) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    serve_raw(response)
}

fn serve_raw(response: String) -> (String, mpsc::Receiver<Seen>) {
    let (listener, port) = bind_local();
    let base = format!("http://127.0.0.1:{port}/v1beta");
    (base, serve_on(listener, vec![response]))
}

fn bind_local() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    (listener, port)
}

/// Answer one connection per response, in order.
fn serve_on(listener: TcpListener, responses: Vec<String>) -> mpsc::Receiver<Seen> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for response in responses {
            let (mut stream, _) = listener.accept().expect("accept");
            let seen = read_request(&mut stream);
            stream.write_all(response.as_bytes()).expect("write response");
            let _ = stream.flush();
            let _ = tx.send(seen);
        }
    });
    rx
}

fn received(rx: &mpsc::Receiver<Seen>) -> Seen {
    rx.recv_timeout(Duration::from_secs(10))
        .expect("the local server got no request")
}

fn assert_key_in_header_only(seen: &Seen) {
    assert!(
        !seen.request_line.contains(KEY) && !seen.request_line.contains("key="),
        "the key is in the request line: {}",
        seen.request_line
    );
    assert_eq!(seen.header("x-goog-api-key"), Some(KEY));
}

fn assert_no_key(error: &str) {
    assert!(!error.contains(KEY_HEAD), "the key leaked into: {error}");
}

/// An error body of the kind Google sends, echoing the key.
fn echoing_body() -> String {
    format!(r#"{{"error":{{"message":"Consumer 'api_key:{KEY}' has been suspended."}}}}"#)
}

/// A body where only the first `KEY_HEAD.len()` characters of the key fit into the excerpt.
fn boundary_body(excerpt_chars: usize) -> String {
    format!("{}{KEY} tail", "x".repeat(excerpt_chars - KEY_HEAD.len()))
}

// ── The two entry points ──────────────────────────────────────────────────────

/// Image OCR the way `run_vision_job` calls it.
async fn run_ocr(base: &str, key: &str) -> Result<String, String> {
    let dir = tempfile::tempdir().expect("temp dir");
    let image = dir.path().join("page.png");
    std::fs::write(&image, b"not a real png").expect("write image");

    let settings = AppSettings {
        vision_mode: VisionMode::Gemini,
        gemini_api_key: key.to_string(),
        gemini_model: MODEL.to_string(),
        ..AppSettings::default()
    };
    let sink: SinkHandle = Arc::new(NullSink);

    crate::vision::ocr_via_gemini(
        base,
        &sink,
        "job-1",
        image.to_str().expect("utf-8 path"),
        &image,
        &settings,
        &CancellationToken::new(),
    )
    .await
}

#[tokio::test]
async fn ocr_stop_interrupts_a_silent_server() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1beta", listener.local_addr().unwrap());
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("page.png");
    std::fs::write(&image, b"image").unwrap();
    let settings = AppSettings {
        vision_mode: VisionMode::Gemini,
        gemini_api_key: KEY.to_string(),
        gemini_model: MODEL.to_string(),
        ..AppSettings::default()
    };
    let sink: SinkHandle = Arc::new(NullSink);
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let server = tokio::spawn(async move {
        let (_connection, _) = listener.accept().await.unwrap();
        stop.cancel();
        std::future::pending::<()>().await;
    });
    let result = tokio::time::timeout(
        Duration::from_secs(2),
        crate::vision::ocr_via_gemini(
            &base, &sink, "job-1", image.to_str().unwrap(), &image, &settings, &cancel,
        ),
    )
    .await;
    server.abort();
    assert_eq!(
        result.expect("OCR did not stop after cancellation"),
        Err(crate::pipeline::JOB_CANCELLED_MSG.to_string())
    );
}

#[tokio::test(start_paused = true)]
async fn ocr_times_out_on_a_silent_server() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1beta", listener.local_addr().unwrap());
    let (connected, seen) = std::sync::mpsc::channel();
    let server = tokio::spawn(async move {
        let (_connection, _) = listener.accept().await.unwrap();
        let _ = connected.send(());
        std::future::pending::<()>().await;
    });
    // The paused clock does not jump while a blocking task runs: without this it may
    // reach the timeout before the socket is connected (seen on macOS).
    let seen = tokio::task::spawn_blocking(move || seen.recv_timeout(Duration::from_secs(10)));
    let result = tokio::time::timeout(Duration::from_secs(121), run_ocr(&base, KEY)).await;
    server.abort();
    seen.await.unwrap().expect("OCR did not connect");
    assert_eq!(
        result.expect("OCR had no request timeout"),
        Err("Gemini OCR timed out".to_string())
    );
}

#[tokio::test]
async fn ocr_rejects_empty_and_blocked_responses() {
    for body in [
        r#"{"candidates":[{"content":{"parts":[{"text":"  "}]}, "finishReason":"STOP"}]}"#,
        r#"{"promptFeedback":{"blockReason":"SAFETY"}}"#,
        r#"{"candidates":[{"finishReason":"SAFETY","content":{"parts":[{"text":"partial"}]}}]}"#,
    ] {
        let (base, _rx) = serve_once("200 OK", body);
        assert!(run_ocr(&base, KEY).await.is_err(), "response was accepted: {body}");
    }
}

#[tokio::test]
async fn ocr_preserves_all_text_parts() {
    let body = r#"{"candidates":[{"content":{"parts":[{"text":"Internal analysis","thought":true},{"text":"first"},{"text":" second","thought":false}]},"finishReason":"STOP"}]}"#;
    let (base, _rx) = serve_once("200 OK", body);
    assert_eq!(run_ocr(&base, KEY).await.unwrap(), "first second");
}

#[tokio::test]
async fn ocr_rejects_thought_only_response() {
    let body = r#"{"candidates":[{"content":{"parts":[{"text":"No visible text","thought":true}]},"finishReason":"STOP"}]}"#;
    let (base, _rx) = serve_once("200 OK", body);
    assert_eq!(
        run_ocr(&base, KEY).await.unwrap_err(),
        "Gemini OCR returned no text"
    );
}

#[derive(Debug, Clone, Copy)]
enum Pass {
    DetectMoments,
    GenerateDoc,
    GateFrames,
}

const PASSES: [Pass; 3] = [Pass::DetectMoments, Pass::GenerateDoc, Pass::GateFrames];

#[tokio::test]
async fn card47_brief_stop_interrupts_stalled_response_bodies() {
    use tokio::io::AsyncWriteExt;

    let dir = tempfile::tempdir().unwrap();
    let transcript = dir.path().join("recording.txt");
    std::fs::write(&transcript, "A discussion about the release.").unwrap();
    let settings = AppSettings::default();
    let sink: SinkHandle = Arc::new(NullSink);
    for status in ["200 OK", "403 Forbidden"] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1beta", listener.local_addr().unwrap());
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let server = tokio::spawn(async move {
            let (mut connection, _) = listener.accept().await.unwrap();
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: 100\r\n\r\n{{"
            );
            connection.write_all(response.as_bytes()).await.unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
            stop.cancel();
            std::future::pending::<()>().await;
        });
        let provider = GeminiProvider::new(KEY.into(), MODEL.into(), settings.brief_doc_mode)
            .with_base_url(&base);
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            crate::brief_pipeline::run_pipeline_with_provider(
                &sink, "card47", &transcript, None, None, &settings, &cancel, Box::new(provider),
            ),
        )
        .await;
        server.abort();
        assert!(cancel.is_cancelled(), "the server never requested Stop");
        assert_eq!(
            result
                .expect("Brief did not stop reading the response body")
                .unwrap_err(),
            crate::pipeline::JOB_CANCELLED_MSG
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

struct StopBriefOnProgress {
    registry: crate::cancel_registry::JobCancelRegistry,
    stop_phase: &'static str,
    phases: std::sync::Mutex<Vec<String>>,
}

impl ProgressSink for StopBriefOnProgress {
    fn emit(&self, event: JobEvent) {
        if let JobEvent::QueueJobProgress(progress) = event {
            if progress.phase == self.stop_phase {
                self.registry.cancel_job_and_stages(&progress.job_id);
            }
            self.phases.lock().unwrap().push(progress.phase);
        }
    }
}

const PREVIOUS_MD: &[u8] = b"previous markdown";
const PREVIOUS_PDF: &[u8] = b"previous pdf";

fn dir_names(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Re-export over an existing document pair and press Stop at `stop_phase`.
/// `written` says whether the export is already on disk at that moment.
async fn assert_brief_stop_during_export(stop_phase: &'static str, written: bool) {
    let dir = tempfile::tempdir().unwrap();
    let transcript = dir.path().join("recording.txt");
    std::fs::write(&transcript, "A discussion about the release.").unwrap();
    let md = transcript.with_extension("fdd.md");
    let pdf = transcript.with_extension("fdd.pdf");
    std::fs::write(&md, PREVIOUS_MD).unwrap();
    std::fs::write(&pdf, PREVIOUS_PDF).unwrap();
    let names_before = dir_names(dir.path());
    let settings = AppSettings {
        brief_doc_mode: BriefDocMode::Fdd,
        ..AppSettings::default()
    };
    let progress = Arc::new(StopBriefOnProgress {
        registry: crate::cancel_registry::JobCancelRegistry::default(),
        stop_phase,
        phases: Default::default(),
    });
    let sink: SinkHandle = progress.clone();
    let cancel = progress.registry.register_brief_retry("card47").unwrap();
    let response = serde_json::json!({
        "candidates": [{"content": {"parts": [{"text": r#"{"purpose":"Document the release"}"#}]}}]
    });
    let (base, _rx) = serve_once("200 OK", &response.to_string());
    let provider =
        GeminiProvider::new(KEY.into(), MODEL.into(), settings.brief_doc_mode).with_base_url(&base);

    let result = crate::brief_pipeline::run_pipeline_with_provider(
        &sink, "card47", &transcript, None, None, &settings, &cancel, Box::new(provider),
    )
    .await;

    assert!(cancel.is_cancelled(), "Stop was not reached: {result:?}");
    let phases = progress.phases.lock().unwrap();
    let mut expected = names_before;
    if written {
        // The saved result appears with the documents.
        expected.push("recording.fdd.brief.json".to_string());
        expected.sort();
    }
    assert_eq!(dir_names(dir.path()), expected, "Stop at {stop_phase} left files behind");
    if written {
        assert_eq!(
            result,
            Ok(pdf.clone()),
            "Stop at {stop_phase} came after the export was written"
        );
        assert!(phases.iter().any(|phase| phase == "brief-done"));
        assert!(std::fs::read_to_string(&md).unwrap().contains("Document the release"));
        assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF-"));
    } else {
        assert_eq!(
            result,
            Err(crate::pipeline::JOB_CANCELLED_MSG.to_string()),
            "Stop at {stop_phase} must not report a successful export"
        );
        assert!(
            std::fs::read(&md).unwrap() == PREVIOUS_MD,
            "Stop at {stop_phase} changed the previous Markdown"
        );
        assert!(
            std::fs::read(&pdf).unwrap() == PREVIOUS_PDF,
            "Stop at {stop_phase} changed the previous PDF"
        );
        assert!(!phases.iter().any(|phase| phase == "brief-done"));
        assert!(!phases.iter().any(|phase| phase == "brief-md-done"));
    }
}

#[tokio::test]
async fn card47_brief_stop_during_export_markdown() {
    assert_brief_stop_during_export("brief-md", false).await;
}

#[tokio::test]
async fn card47_brief_stop_during_export_pdf() {
    assert_brief_stop_during_export("brief-pdf", false).await;
}

#[tokio::test]
async fn card47_brief_stop_after_export_is_written_reports_success() {
    assert_brief_stop_during_export("brief-md-done", true).await;
}

async fn generate_fdd(json: serde_json::Value) -> Result<crate::brief_provider::BriefDoc, String> {
    let response = serde_json::json!({
        "candidates": [{"content": {"parts": [{"text": json.to_string()}]}}]
    });
    let (base, _rx) = serve_once("200 OK", &response.to_string());
    GeminiProvider::new(KEY.into(), MODEL.into(), BriefDocMode::Fdd)
        .with_base_url(&base)
        .generate_doc("transcript", &[], "rec.mp4", &CancellationToken::new())
        .await
}

#[tokio::test]
async fn card47_brief_rejects_empty_generated_documents() {
    for json in [
        serde_json::json!({}),
        serde_json::json!({"title": "Design", "purpose": "  ", "business_rules": []}),
    ] {
        assert_eq!(
            generate_fdd(json).await.unwrap_err(),
            "Gemini returned an empty design document"
        );
    }
}

#[tokio::test]
async fn card47_brief_preserves_numeric_ids() {
    let doc = generate_fdd(serde_json::json!({
        "business_rules": [{"id": 13, "text": "Allow manual approval"}],
        "work_items": [{"id": 1129017, "title": "Approval workflow", "source": "screenshot"}]
    }))
    .await
    .unwrap();
    assert_eq!(doc.business_rules[0].id, "13");
    assert_eq!(doc.work_items.len(), 1);
    assert_eq!(doc.work_items[0].id, "1129017");
    assert_eq!(doc.work_items[0].title, "Approval workflow");
}

/// One `BriefProvider` call that must fail; returns the error text.
async fn brief_error(base: &str, pass: Pass) -> String {
    let provider: Box<dyn BriefProvider> = Box::new(
        GeminiProvider::new(KEY.to_string(), MODEL.to_string(), BriefDocMode::Brief)
            .with_base_url(base),
    );
    let cancel = CancellationToken::new();
    let result = match pass {
        Pass::DetectMoments => provider
            .detect_moments("transcript", 1, 2, &cancel)
            .await
            .map(|_| ()),
        Pass::GenerateDoc => provider
            .generate_doc("transcript", &[], "rec.mp4", &cancel)
            .await
            .map(|_| ()),
        Pass::GateFrames => {
            let frames = [BriefFrame {
                index: 0,
                seconds: 1.0,
                label: "frame".to_string(),
                path: std::path::PathBuf::from("missing-frame.png"),
                caption: String::new(),
            }];
            provider.gate_frames(&frames, &cancel).await.map(|_| ())
        }
    };
    result.expect_err("the call must fail")
}

async fn malformed_brief_response(pass: Pass, limit: usize) {
    let raw = format!("{}яtail", "x".repeat(limit - 1));
    let body = serde_json::json!({
        "candidates": [{"content": {"parts": [{"text": raw}]}}]
    }).to_string();
    let (base, rx) = serve_once("200 OK", &body);
    let error = brief_error(&base, pass).await;
    received(&rx);
    assert!(error.contains(&format!("Raw: {}", "x".repeat(limit - 1))), "{error}");
    assert!(!error.contains('я'), "{error}");
}

#[tokio::test]
async fn card33_doc_invalid_json_at_unicode_boundary() {
    malformed_brief_response(Pass::GenerateDoc, 500).await;
}

#[tokio::test]
async fn card33_gate_invalid_json_at_unicode_boundary() {
    malformed_brief_response(Pass::GateFrames, 400).await;
}

// ── Unreachable address ───────────────────────────────────────────────────────

#[tokio::test]
async fn ocr_network_error_does_not_contain_the_key() {
    let (_port, base) = closed_base_url();
    let error = run_ocr(&base, KEY)
        .await
        .expect_err("nobody listens");

    assert!(error.starts_with("Gemini request failed: "), "{error}");
    assert_no_key(&error);
    assert!(!error.contains("127.0.0.1"), "the URL is still there: {error}");
}

#[tokio::test]
async fn brief_network_error_does_not_contain_the_key() {
    let (_port, base) = closed_base_url();
    for pass in PASSES {
        let error = brief_error(&base, pass).await;

        assert!(error.starts_with("Gemini request failed: "), "{pass:?}: {error}");
        assert_no_key(&error);
        assert!(!error.contains("127.0.0.1"), "{pass:?}: the URL is still there: {error}");
    }
}

#[tokio::test]
async fn model_validation_still_fails_open_on_a_network_error() {
    let (_port, base) = closed_base_url();
    let result = crate::vision::validate_model_at(
        &base,
        &crate::gemini_http::client(),
        KEY,
        MODEL,
    )
    .await;

    assert!(result.is_valid);
    assert_eq!(result.error, None);
}

// ── How the key travels ───────────────────────────────────────────────────────

#[tokio::test]
async fn ocr_sends_the_key_in_a_header() {
    let ok = r#"{"candidates":[{"content":{"parts":[{"text":"hello"}]}}]}"#;
    let (base, rx) = serve_once("200 OK", ok);

    let result = run_ocr(&base, KEY).await;

    assert_key_in_header_only(&received(&rx));
    assert_eq!(result, Ok("hello".to_string()));
}

/// A pasted key with a trailing line break worked in the query string; it must keep working.
#[tokio::test]
async fn ocr_accepts_a_key_with_surrounding_whitespace() {
    let ok = r#"{"candidates":[{"content":{"parts":[{"text":"hello"}]}}]}"#;
    let (base, rx) = serve_once("200 OK", ok);

    let result = run_ocr(&base, &format!("{KEY}\r\n")).await;

    assert_eq!(result, Ok("hello".to_string()));
    assert_key_in_header_only(&received(&rx));
}

#[tokio::test]
async fn brief_sends_the_key_in_a_header() {
    for pass in PASSES {
        let (base, rx) = serve_once("500 Internal Server Error", "{}");

        brief_error(&base, pass).await;

        assert_key_in_header_only(&received(&rx));
    }
}

#[tokio::test]
async fn model_validation_sends_the_key_in_a_header() {
    let (base, rx) = serve_once("404 Not Found", "{}");

    let result = crate::vision::validate_model_at(
        &base,
        &crate::gemini_http::client(),
        KEY,
        "gemini-pro",
    )
    .await;

    assert_key_in_header_only(&received(&rx));
    assert!(!result.is_valid);
    assert_eq!(result.suggested_replacement.as_deref(), Some("gemini-2.0-flash"));
}

// ── Error responses that echo the key ─────────────────────────────────────────

#[tokio::test]
async fn ocr_error_body_has_the_key_cut_out() {
    let (base, _rx) = serve_once("403 Forbidden", &echoing_body());

    let error = run_ocr(&base, KEY).await.expect_err("403");

    assert_no_key(&error);
    assert!(error.starts_with("Gemini error 403 Forbidden: "), "{error}");
    assert!(error.contains("has been suspended."), "{error}");
}

#[tokio::test]
async fn ocr_error_body_is_redacted_before_it_is_truncated() {
    let (base, _rx) = serve_once("400 Bad Request", &boundary_body(OCR_EXCERPT_CHARS));

    let error = run_ocr(&base, KEY).await.expect_err("400");

    assert_no_key(&error);
}

/// The server sees the trimmed key, so that is the form it can echo.
#[tokio::test]
async fn ocr_error_body_is_redacted_for_a_key_with_surrounding_whitespace() {
    let (base, _rx) = serve_once("403 Forbidden", &echoing_body());

    let error = run_ocr(&base, &format!(" {KEY}\n")).await.expect_err("403");

    assert_no_key(&error);
}

/// With no key set there is nothing to cut out: the body stays as it was.
#[tokio::test]
async fn ocr_error_body_is_untouched_when_the_key_is_empty() {
    let (base, _rx) = serve_once("403 Forbidden", "API key missing");

    let error = run_ocr(&base, "").await.expect_err("403");

    assert_eq!(error, "Gemini error 403 Forbidden: API key missing");
}

#[tokio::test]
async fn brief_error_body_has_the_key_cut_out() {
    for pass in PASSES {
        let (base, _rx) = serve_once("403 Forbidden", &echoing_body());

        let error = brief_error(&base, pass).await;

        assert_no_key(&error);
        assert!(error.starts_with("Gemini error 403 Forbidden: "), "{pass:?}: {error}");
        assert!(error.contains("has been suspended."), "{pass:?}: {error}");
    }
}

#[tokio::test]
async fn brief_error_body_is_redacted_before_it_is_truncated() {
    let (base, _rx) = serve_once("400 Bad Request", &boundary_body(BRIEF_EXCERPT_CHARS));

    let error = brief_error(&base, Pass::DetectMoments).await;

    assert_no_key(&error);
}

#[tokio::test]
async fn rate_limit_messages_are_unchanged() {
    let (base, _rx) = serve_once("429 Too Many Requests", &echoing_body());
    assert_eq!(
        run_ocr(&base, KEY).await,
        Err("Gemini rate limit hit (free tier). Wait and retry, or enable billing.".to_string())
    );

    // Card 49: Brief tries a rate-limited request three times before it gives up.
    let server = crate::test_http::MockServer::always(crate::test_http::Reply::status(
        429,
        echoing_body(),
    ));
    let base = format!("{}/v1beta", server.url);
    assert_eq!(
        brief_error(&base, Pass::DetectMoments).await,
        "Gemini rate limit hit. Wait and retry, or enable billing."
    );
}

// ── Redirects ─────────────────────────────────────────────────────────────────

const REDIRECTS: [&str; 2] = ["302 Found", "307 Temporary Redirect"];

/// Another port is another origin; `localhost` is another host name on top of that.
const FOREIGN_HOSTS: [&str; 2] = ["localhost", "127.0.0.1"];

const OK_BODY: &str = r#"{"candidates":[{"content":{"parts":[{"text":"hello"}]}}]}"#;

fn redirect_to(status: &str, location: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
}

fn ok_response(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// A server that redirects to a second server of another origin.
fn foreign_redirect(status: &str, host: &str) -> (String, mpsc::Receiver<Seen>, mpsc::Receiver<Seen>) {
    let (listener, port) = bind_local();
    let target = serve_on(listener, vec![ok_response(OK_BODY)]);
    let location = format!("http://{host}:{port}/v1beta/elsewhere");
    let (base, origin) = serve_raw(redirect_to(status, &location));
    (base, origin, target)
}

/// Call it after the client call has returned.
fn assert_key_did_not_follow(
    origin: &mpsc::Receiver<Seen>,
    target: &mpsc::Receiver<Seen>,
    case: &str,
) {
    assert_key_in_header_only(&received(origin));
    if let Ok(seen) = target.recv_timeout(Duration::from_secs(1)) {
        assert_eq!(
            seen.header("x-goog-api-key"),
            None,
            "{case}: the key reached another origin"
        );
        panic!("{case}: the redirect to another origin was followed");
    }
}

#[test]
fn the_key_header_is_marked_sensitive() {
    let request = crate::gemini_http::with_key(
        crate::gemini_http::client().get("http://127.0.0.1/"),
        KEY,
    )
    .build()
    .expect("request");

    let value = &request.headers()["x-goog-api-key"];
    assert!(value.is_sensitive());
    assert!(!format!("{request:?}").contains(KEY_HEAD));
}

#[tokio::test]
async fn ocr_key_does_not_follow_a_redirect_to_another_origin() {
    for status in REDIRECTS {
        for host in FOREIGN_HOSTS {
            let (base, origin, target) = foreign_redirect(status, host);

            let _ = run_ocr(&base, KEY).await;

            assert_key_did_not_follow(&origin, &target, &format!("OCR {status} {host}"));
        }
    }
}

#[tokio::test]
async fn brief_key_does_not_follow_a_redirect_to_another_origin() {
    for status in REDIRECTS {
        for host in FOREIGN_HOSTS {
            let (base, origin, target) = foreign_redirect(status, host);
            let provider =
                GeminiProvider::new(KEY.to_string(), MODEL.to_string(), BriefDocMode::Brief)
                    .with_base_url(&base);

            let _ = provider
                .detect_moments("transcript", 1, 2, &CancellationToken::new())
                .await;

            assert_key_did_not_follow(&origin, &target, &format!("Brief {status} {host}"));
        }
    }
}

#[tokio::test]
async fn model_validation_key_does_not_follow_a_redirect_to_another_origin() {
    for status in REDIRECTS {
        for host in FOREIGN_HOSTS {
            let (base, origin, target) = foreign_redirect(status, host);

            crate::vision::validate_model_at(&base, &crate::gemini_http::client(), KEY, MODEL)
                .await;

            assert_key_did_not_follow(&origin, &target, &format!("validate {status} {host}"));
        }
    }
}

#[tokio::test]
async fn redirects_within_the_same_origin_are_followed() {
    for absolute in [false, true] {
        let (listener, port) = bind_local();
        let base = format!("http://127.0.0.1:{port}/v1beta");
        let location = if absolute {
            format!("{base}/moved")
        } else {
            "/v1beta/moved".to_string()
        };
        let rx = serve_on(
            listener,
            vec![
                redirect_to("307 Temporary Redirect", &location),
                ok_response(OK_BODY),
            ],
        );

        let result = run_ocr(&base, KEY).await;

        assert_eq!(result, Ok("hello".to_string()), "absolute: {absolute}");
        assert_key_in_header_only(&received(&rx));
        let second = received(&rx);
        assert!(
            second.request_line.starts_with("POST /v1beta/moved "),
            "{}",
            second.request_line
        );
        assert_key_in_header_only(&second);
    }
}

/// How many requests a client makes against an endless redirect before it gives up.
async fn requests_in_a_redirect_loop(client: reqwest::Client) -> usize {
    let (listener, port) = bind_local();
    let rx = serve_on(
        listener,
        vec![redirect_to("307 Temporary Redirect", "/loop"); 30],
    );

    let error = client
        .get(format!("http://127.0.0.1:{port}/loop"))
        .send()
        .await
        .expect_err("an endless redirect must fail");

    assert!(error.is_redirect(), "{error}");
    std::iter::from_fn(|| rx.recv_timeout(Duration::from_secs(1)).ok()).count()
}

#[tokio::test]
async fn the_redirect_limit_is_the_reqwest_default() {
    let expected = requests_in_a_redirect_loop(reqwest::Client::new()).await;

    assert_eq!(
        requests_in_a_redirect_loop(crate::gemini_http::client()).await,
        expected
    );
}

// ── Errors while reading a successful response ────────────────────────────────

#[tokio::test]
async fn unreadable_response_errors_do_not_contain_the_key() {
    let not_json = "HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nnot json";
    let cut_short = "HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n{\"a\":";

    for response in [not_json, cut_short] {
        let (base, _rx) = serve_raw(response.to_string());
        let ocr = run_ocr(&base, KEY).await.expect_err("unreadable");

        let (base, _rx) = serve_raw(response.to_string());
        let brief = brief_error(&base, Pass::DetectMoments).await;

        for error in [ocr, brief] {
            assert!(error.starts_with("Failed to parse Gemini response: "), "{error}");
            assert_no_key(&error);
            assert!(!error.contains("127.0.0.1"), "the URL is still there: {error}");
        }
    }
}
