//! Card 44: baseline of the CURRENT behaviour of the REST API and the webhook.
//!
//! The reference table is `research/18-review-rest-api.md`. A test here pins
//! what the server does today so that later work cannot change it unnoticed.
//! Behaviour that card 45 or 46 calls a defect is NOT asserted as correct: such
//! places carry a `Card 45 defect` / `Card 46 defect` comment, and the
//! assertions around them hold both before and after a fix.
//!
//! Nothing here reaches the user's data: settings live in a temporary folder with
//! an empty in-memory secret store, the job database (where one is needed) is a
//! temporary file, and the pipeline is a script, so no external tool starts. The
//! only sockets are on 127.0.0.1 with a port chosen by the system.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::body::{Body, Bytes};
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use axum::Router;
use futures_util::StreamExt;
use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use uuid::Uuid;

use crate::api_job_registry::{ApiJob, ApiJobRegistry, ApiJobStatus};
use crate::api_server::{
    generate_bearer_token, router, serve, ApiHost, ApiJobRun, ApiServerState, ApiServerSupervisor,
};
use crate::cancel_registry::JobCancelRegistry;
use crate::job::ProcessQueueItemOutcome;
use crate::pipeline::JOB_CANCELLED_MSG;
use crate::progress::{JobEvent, QueueJobProgressEvent};
use crate::settings::{self, AppSettings, SecretSlot, SecretStore, TranscriptionMode};
use crate::webhook::{self, WebhookTarget};

const TOKEN: &str = "baseline-token";
const UNAUTHORIZED: &str = "Missing or invalid Authorization: Bearer <token>";
/// Upper bound for anything a test waits for.
const PATIENCE: Duration = Duration::from_secs(30);

// ---------- Fake application ----------

struct EmptySecrets;

impl SecretStore for EmptySecrets {
    fn get(&self, _slot: SecretSlot) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn set(&self, _slot: SecretSlot, _value: &str) -> Result<(), String> {
        Ok(())
    }
}

/// What the fake pipeline does with one source.
#[derive(Clone)]
enum Script {
    Done {
        transcript_path: String,
    },
    Fail(String),
    BrowserPrepared,
    /// Reports one progress event if asked to, then runs until the test opens
    /// the gate (the job is done) or the job is cancelled.
    Hold {
        gate: CancellationToken,
        progress: bool,
    },
}

#[derive(Clone)]
struct SeenRun {
    job_id: String,
    job_index: u32,
    source: String,
    source_kind: String,
    display_label: String,
    settings: AppSettings,
}

struct FakeHost {
    settings_path: PathBuf,
    cancel: JobCancelRegistry,
    scripts: Mutex<HashMap<String, Script>>,
    /// For sources without a script of their own: held until cancelled.
    idle_gate: CancellationToken,
    runs: Mutex<Vec<SeenRun>>,
    logs: Mutex<Vec<(Option<String>, String, String)>>,
}

#[async_trait]
impl ApiHost for FakeHost {
    fn load_settings(&self) -> Result<AppSettings, String> {
        settings::load_from(&self.settings_path, &EmptySecrets)
    }

    fn cancel_registry(&self) -> &JobCancelRegistry {
        &self.cancel
    }

    fn log(&self, job_id: Option<&str>, phase: &str, message: &str) {
        self.logs.lock().unwrap().push((
            job_id.map(str::to_string),
            phase.to_string(),
            message.to_string(),
        ));
    }

    async fn run_job(&self, run: ApiJobRun) -> Result<ProcessQueueItemOutcome, String> {
        self.runs.lock().unwrap().push(SeenRun {
            job_id: run.job_id.clone(),
            job_index: run.job_index,
            source: run.source.clone(),
            source_kind: run.source_kind.clone(),
            display_label: run.display_label.clone(),
            settings: run.settings.clone(),
        });
        let script = self.scripts.lock().unwrap().get(&run.source).cloned();
        let script = script.unwrap_or_else(|| Script::Hold {
            gate: self.idle_gate.clone(),
            progress: false,
        });
        match script {
            Script::Done { transcript_path } => Ok(done(transcript_path)),
            Script::Fail(error) => Err(error),
            Script::BrowserPrepared => Ok(ProcessQueueItemOutcome::BrowserPrepared {
                tracks: Vec::new(),
                work_dir: String::new(),
                delete_audio_after: false,
                language: None,
                whisper_model_id: String::new(),
                export_webvtt: false,
            }),
            Script::Hold { gate, progress } => {
                if progress {
                    run.sink
                        .emit(JobEvent::QueueJobProgress(QueueJobProgressEvent {
                            job_id: run.job_id.clone(),
                            phase: "download".to_string(),
                            message: "halfway".to_string(),
                            subtask_index: Some(1),
                            subtask_total: Some(2),
                            subtask_percent: Some(50),
                        }));
                }
                tokio::select! {
                    _ = run.cancel.cancelled() => Err(JOB_CANCELLED_MSG.to_string()),
                    _ = gate.cancelled() => Ok(done("held.txt".to_string())),
                }
            }
        }
    }
}

fn done(transcript_path: String) -> ProcessQueueItemOutcome {
    ProcessQueueItemOutcome::Done {
        summary: format!("Saved: {transcript_path}"),
        transcript_path,
    }
}

// ---------- Harness ----------

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Bytes,
}

impl Reply {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("not JSON ({e}): {} {}", self.status, self.text()))
    }

    #[track_caller]
    fn assert_error(&self, status: StatusCode, message: &str) {
        assert_eq!(self.status, status, "{}", self.text());
        assert_eq!(self.json(), json!({ "error": message }));
    }
}

struct Api {
    dir: tempfile::TempDir,
    host: Arc<FakeHost>,
    registry: Arc<ApiJobRegistry>,
    state: Arc<ApiServerState>,
}

impl Api {
    fn new() -> Self {
        Self::with_settings(|_| {})
    }

    fn with_settings(change: impl FnOnce(&mut AppSettings)) -> Self {
        Self::build(TOKEN, ApiJobRegistry::new(), change)
    }

    fn build(
        token: &str,
        registry: ApiJobRegistry,
        change: impl FnOnce(&mut AppSettings),
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let settings_path = dir.path().join("settings.json");
        let mut s = AppSettings {
            output_dir: Some(dir.path().join("out").to_string_lossy().into_owned()),
            ..AppSettings::default()
        };
        // Card 46b: REST accepts local paths only in allowed folders. These are
        // where the made-up sources and output folders of this file lie.
        s.api_server.allowed_folders = vec![
            std::env::current_dir().unwrap().to_string_lossy().into_owned(),
            "Z:/".to_string(),
            "C:/media".to_string(),
        ];
        change(&mut s);
        settings::save_to(&settings_path, &EmptySecrets, &s).unwrap();
        let host = Arc::new(FakeHost {
            settings_path,
            cancel: JobCancelRegistry::default(),
            scripts: Mutex::default(),
            idle_gate: CancellationToken::new(),
            runs: Mutex::default(),
            logs: Mutex::default(),
        });
        let registry = Arc::new(registry);
        let state = Arc::new(ApiServerState::new(
            host.clone(),
            registry.clone(),
            token.to_string(),
        ));
        Self {
            dir,
            host,
            registry,
            state,
        }
    }

    fn router(&self) -> Router {
        router(self.state.clone())
    }

    fn script(&self, source: &str, script: Script) {
        self.host
            .scripts
            .lock()
            .unwrap()
            .insert(source.to_string(), script);
    }

    /// Script `source` to run until the returned gate is opened.
    fn hold(&self, source: &str) -> CancellationToken {
        let gate = CancellationToken::new();
        self.script(
            source,
            Script::Hold {
                gate: gate.clone(),
                progress: false,
            },
        );
        gate
    }

    fn runs(&self) -> Vec<SeenRun> {
        self.host.runs.lock().unwrap().clone()
    }

    async fn run_of(&self, job_id: &str) -> SeenRun {
        wait_for("the job to reach the pipeline", || {
            self.runs().into_iter().find(|r| r.job_id == job_id)
        })
        .await
    }

    async fn send(&self, request: Request<Body>) -> Reply {
        let response = self.router().oneshot(request).await.unwrap();
        let (parts, body) = response.into_parts();
        let body = tokio::time::timeout(PATIENCE, axum::body::to_bytes(body, usize::MAX))
            .await
            .expect("response body did not end")
            .unwrap();
        Reply {
            status: parts.status,
            headers: parts.headers,
            body,
        }
    }

    async fn get(&self, path: &str) -> Reply {
        self.send(request(Method::GET, path, Some(TOKEN))).await
    }

    async fn post_empty(&self, path: &str) -> Reply {
        self.send(request(Method::POST, path, Some(TOKEN))).await
    }

    async fn post_json(&self, path: &str, body: Value) -> Reply {
        self.send(raw_post(
            path,
            Some(TOKEN),
            Some("application/json"),
            body.to_string(),
        ))
        .await
    }

    /// Submit a job that must be accepted; returns its id.
    async fn submit(&self, body: Value) -> String {
        let reply = self.post_json("/v1/jobs", body).await;
        assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.text());
        reply.json()["jobId"].as_str().unwrap().to_string()
    }

    async fn submit_source(&self, source: &str) -> String {
        self.submit(json!({ "source": source })).await
    }

    fn status_of(&self, job_id: &str) -> ApiJobStatus {
        self.registry.get(job_id).expect("job").status
    }

    async fn wait_status(&self, job_id: &str, status: ApiJobStatus) {
        wait_for(&format!("{job_id} to become {status:?}"), || {
            (self.status_of(job_id) == status).then_some(())
        })
        .await
    }

    /// Open a live event stream.
    async fn events(&self, job_id: &str) -> EventStream {
        let response = self
            .router()
            .oneshot(request(
                Method::GET,
                &format!("/v1/jobs/{job_id}/events"),
                Some(TOKEN),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "text/event-stream");
        EventStream(response.into_body().into_data_stream())
    }
}

/// Held and queued jobs live on the process-wide async runtime: end them.
impl Drop for Api {
    fn drop(&mut self) {
        self.host.cancel.cancel_all();
        self.host.idle_gate.cancel();
    }
}

async fn wait_for<T>(what: &str, mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Some(value) = probe() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn request(method: Method, path: &str, token: Option<&str>) -> Request<Body> {
    let mut b = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        b = b.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    b.body(Body::empty()).unwrap()
}

fn raw_post(
    path: &str,
    token: Option<&str>,
    content_type: Option<&str>,
    body: String,
) -> Request<Body> {
    let mut b = Request::builder().method(Method::POST).uri(path);
    if let Some(token) = token {
        b = b.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(content_type) = content_type {
        b = b.header(header::CONTENT_TYPE, content_type);
    }
    b.body(Body::from(body)).unwrap()
}

struct EventStream(axum::body::BodyDataStream);

impl EventStream {
    /// The next raw frame, or `None` when the server closed the stream.
    async fn frame(&mut self) -> Option<String> {
        tokio::time::timeout(PATIENCE, self.0.next())
            .await
            .expect("no event and no end of stream")
            .map(|chunk| String::from_utf8(chunk.unwrap().to_vec()).unwrap())
    }

    /// The next event as `(name, data)`.
    async fn event(&mut self) -> Option<(String, Value)> {
        self.frame().await.map(|f| parse_event(&f))
    }
}

fn parse_event(frame: &str) -> (String, Value) {
    let field = |name: &str| {
        frame
            .lines()
            .find_map(|l| l.strip_prefix(name))
            .unwrap_or_else(|| panic!("no `{name}` in {frame:?}"))
            .trim()
            .to_string()
    };
    (
        field("event:"),
        serde_json::from_str(&field("data:")).unwrap(),
    )
}

fn keys(value: &Value) -> BTreeSet<&str> {
    value
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect()
}

fn plain_job(id: &str, status: ApiJobStatus) -> ApiJob {
    let now = chrono::Utc::now();
    ApiJob {
        id: id.to_string(),
        status,
        created_at: now,
        updated_at: now,
        source: "https://example.invalid/a.mp3".to_string(),
        source_kind: "url".to_string(),
        progress: None,
        transcript_path: None,
        files: Vec::new(),
        error: None,
        batch_id: None,
        callback: None,
        reasons: Vec::new(),
        display_label: String::new(),
    }
}

/// Every route that needs the token, with a body its extractor accepts.
fn protected_requests(token: Option<&str>) -> Vec<(&'static str, Request<Body>)> {
    let get = |path: &'static str| (path, request(Method::GET, path, token));
    let post = |path: &'static str, body: Value| {
        (
            path,
            raw_post(path, token, Some("application/json"), body.to_string()),
        )
    };
    vec![
        post("/v1/jobs", json!({ "source": "a.mp3" })),
        get("/v1/jobs"),
        get("/v1/jobs/some-id"),
        get("/v1/jobs/some-id/transcript"),
        (
            "/v1/jobs/some-id/cancel",
            request(Method::POST, "/v1/jobs/some-id/cancel", token),
        ),
        get("/v1/jobs/some-id/events"),
        post("/v1/batches", json!({ "items": [{ "source": "a.mp3" }] })),
        get("/v1/batches/some-id"),
    ]
}

// ---------- Discovery routes, routing, headers ----------

#[tokio::test]
async fn health_answers_without_a_token() {
    let api = Api::new();
    let reply = api.send(request(Method::GET, "/v1/health", None)).await;
    assert_eq!(reply.status, StatusCode::OK);
    // Card 46 notes that the version is visible without a token (research 18, №13).
    assert_eq!(
        reply.json(),
        json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") })
    );
}

#[tokio::test]
async fn openapi_and_swagger_answer_without_a_token() {
    let api = Api::new();

    let spec = api
        .send(request(Method::GET, "/v1/openapi.json", None))
        .await;
    assert_eq!(spec.status, StatusCode::OK);
    let spec = spec.json();
    assert_eq!(
        keys(&spec["paths"]),
        BTreeSet::from([
            "/v1/health",
            "/v1/jobs",
            "/v1/jobs/{id}",
            "/v1/jobs/{id}/transcript",
            "/v1/jobs/{id}/cancel",
            "/v1/jobs/{id}/events",
            "/v1/batches",
            "/v1/batches/{id}",
        ])
    );

    let bare = api.send(request(Method::GET, "/v1/docs", None)).await;
    assert_eq!(bare.status, StatusCode::SEE_OTHER, "{}", bare.text());
    assert_eq!(bare.headers[header::LOCATION], "/v1/docs/");

    let page = api.send(request(Method::GET, "/v1/docs/", None)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.text().contains("swagger-ui"), "{}", page.text());
}

#[tokio::test]
async fn unknown_route_is_404_and_wrong_method_is_405() {
    let api = Api::new();
    for path in ["/", "/v1", "/v1/nope", "/v2/health", "/v1/jobs/a/nope"] {
        let reply = api.get(path).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{path}");
        assert!(reply.body.is_empty(), "{path}: {}", reply.text());
    }
    for (method, path) in [
        (Method::POST, "/v1/health"),
        (Method::DELETE, "/v1/jobs"),
        (Method::DELETE, "/v1/jobs/a"),
        (Method::POST, "/v1/jobs/a/transcript"),
        (Method::GET, "/v1/jobs/a/cancel"),
        (Method::POST, "/v1/jobs/a/events"),
        (Method::GET, "/v1/batches"),
        (Method::DELETE, "/v1/batches/a"),
    ] {
        // The same with and without a token: the router answers before the handler.
        for token in [None, Some(TOKEN)] {
            let reply = api.send(request(method.clone(), path, token)).await;
            assert_eq!(
                reply.status,
                StatusCode::METHOD_NOT_ALLOWED,
                "{method} {path}"
            );
        }
    }
}

#[tokio::test]
async fn there_is_no_cors_and_the_host_header_is_not_checked() {
    let api = Api::new();
    let foreign = Request::builder()
        .uri("/v1/health")
        .header(header::HOST, "attacker.example")
        .header(header::ORIGIN, "https://attacker.example")
        .body(Body::empty())
        .unwrap();
    let reply = api.send(foreign).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(!reply
        .headers
        .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));

    let preflight = Request::builder()
        .method(Method::OPTIONS)
        .uri("/v1/jobs")
        .header(header::ORIGIN, "https://attacker.example")
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
        .body(Body::empty())
        .unwrap();
    let reply = api.send(preflight).await;
    assert_eq!(reply.status, StatusCode::METHOD_NOT_ALLOWED);
    assert!(!reply
        .headers
        .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
}

// ---------- Token ----------

#[tokio::test]
async fn every_protected_route_answers_401_without_the_right_token() {
    let api = Api::new();
    for token in [None, Some("wrong"), Some("")] {
        for (path, req) in protected_requests(token) {
            let reply = api.send(req).await;
            assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{path} {token:?}");
            assert_eq!(reply.json(), json!({ "error": UNAUTHORIZED }), "{path}");
        }
    }
    for authorization in [TOKEN.to_string(), format!("Basic {TOKEN}")] {
        let req = Request::builder()
            .uri("/v1/jobs/a")
            .header(header::AUTHORIZATION, authorization)
            .body(Body::empty())
            .unwrap();
        api.send(req)
            .await
            .assert_error(StatusCode::UNAUTHORIZED, UNAUTHORIZED);
    }
    assert!(api.runs().is_empty());
}

#[tokio::test]
async fn every_protected_route_answers_503_when_the_server_has_no_token() {
    for empty in ["", "   "] {
        let api = Api::build(empty, ApiJobRegistry::new(), |_| {});
        for (path, req) in protected_requests(Some(TOKEN)) {
            let reply = api.send(req).await;
            assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE, "{path}");
            assert_eq!(
                reply.json(),
                json!({ "error": "API server token is not set (configure in Settings)" })
            );
        }
        assert!(api.runs().is_empty());
    }
}

#[test]
fn a_generated_token_is_64_hex_characters() {
    let a = generate_bearer_token();
    assert_eq!(a.len(), 64);
    assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(a, generate_bearer_token());
}

// ---------- Body extraction (happens before the token check) ----------

#[tokio::test]
async fn a_body_is_parsed_before_the_token_is_checked() {
    let api = Api::new();
    for path in ["/v1/jobs", "/v1/batches"] {
        for token in [None, Some(TOKEN)] {
            let cases = [
                (None, "{}", StatusCode::UNSUPPORTED_MEDIA_TYPE),
                (Some("text/plain"), "{}", StatusCode::UNSUPPORTED_MEDIA_TYPE),
                (Some("application/json"), "{", StatusCode::BAD_REQUEST),
                (
                    Some("application/json"),
                    r#"{"unrelated":1}"#,
                    StatusCode::UNPROCESSABLE_ENTITY,
                ),
            ];
            for (content_type, body, status) in cases {
                let reply = api
                    .send(raw_post(path, token, content_type, body.to_string()))
                    .await;
                assert_eq!(reply.status, status, "{path} {body} {token:?}");
                // Plain text from the extractor, not the `{"error": …}` shape.
                assert!(
                    reply.headers[header::CONTENT_TYPE]
                        .to_str()
                        .unwrap()
                        .starts_with("text/plain"),
                    "{path} {body}"
                );
                assert!(serde_json::from_slice::<Value>(&reply.body).is_err());
            }
        }
    }
    assert!(api.runs().is_empty());
}

#[tokio::test]
async fn a_body_over_two_megabytes_is_413() {
    let api = Api::new();
    let big = json!({ "source": "a".repeat(2 * 1024 * 1024) }).to_string();
    for path in ["/v1/jobs", "/v1/batches"] {
        for token in [None, Some(TOKEN)] {
            let reply = api
                .send(raw_post(
                    path,
                    token,
                    Some("application/json"),
                    big.clone(),
                ))
                .await;
            assert_eq!(reply.status, StatusCode::PAYLOAD_TOO_LARGE, "{path}");
        }
    }
    assert!(api.runs().is_empty());
}

// ---------- POST /v1/jobs ----------

#[tokio::test]
async fn an_accepted_job_answers_202_with_id_status_and_location() {
    let api = Api::new();
    let reply = api
        .post_json("/v1/jobs", json!({ "source": "a.mp3" }))
        .await;
    assert_eq!(reply.status, StatusCode::ACCEPTED);
    let body = reply.json();
    assert_eq!(keys(&body), BTreeSet::from(["jobId", "status", "location"]));
    let id = body["jobId"].as_str().unwrap();
    Uuid::parse_str(id.strip_prefix("api-").expect("api- prefix")).expect("uuid");
    assert_eq!(body["status"], "queued");
    assert_eq!(body["location"], format!("/v1/jobs/{id}"));
}

#[tokio::test]
async fn source_kind_and_label_have_defaults() {
    let api = Api::new();
    let cases = [
        (json!({ "source": "  https://example.invalid/a  " }), "https://example.invalid/a", "url"),
        (json!({ "source": "http://example.invalid/b", "sourceKind": "auto" }), "http://example.invalid/b", "url"),
        (json!({ "source": "C:/media/c.mp4", "sourceKind": "" }), "C:/media/c.mp4", "file"),
        (json!({ "source": "ftp://example.invalid/d" }), "ftp://example.invalid/d", "file"),
        // An explicit kind wins over the look of the source.
        (json!({ "source": "https://example.invalid/e", "sourceKind": "file" }), "https://example.invalid/e", "file"),
        (json!({ "source": "not an address", "sourceKind": " url " }), "not an address", "url"),
        // Card 31: only a URL source may not start with `-`.
        (json!({ "source": "-f.mp3", "sourceKind": "file" }), "-f.mp3", "file"),
        (json!({ "source": "-g.mp3" }), "-g.mp3", "file"),
    ];
    for (body, source, kind) in cases {
        // A free slot for every case.
        api.script(source, Script::Fail("stop".to_string()));
        let id = api.submit(body).await;
        let run = api.run_of(&id).await;
        assert_eq!(run.source, source);
        assert_eq!(run.source_kind, kind, "{source}");
        assert_eq!(run.display_label, source);
        assert_eq!(run.job_index, 1);
        let job = api.get(&format!("/v1/jobs/{id}")).await.json();
        assert_eq!(job["source"], source);
        assert_eq!(job["sourceKind"], kind);
    }

    for (label, expected) in [("  My talk  ", "My talk"), ("   ", "h.mp3")] {
        api.script("h.mp3", Script::Fail("stop".to_string()));
        let id = api
            .submit(json!({ "source": "h.mp3", "displayLabel": label }))
            .await;
        assert_eq!(api.run_of(&id).await.display_label, expected);
    }
}

#[tokio::test]
async fn omitted_options_come_from_the_settings() {
    let api = Api::with_settings(|s| {
        s.language = Some("uk".to_string());
        s.transcription_mode = TranscriptionMode::LocalWhisper;
        s.whisper_model = "small".to_string();
        s.export_webvtt = true;
        s.label_speakers = true;
    });
    let stored = api.host.load_settings().unwrap();
    let id = api
        .submit(json!({ "source": "a.mp3", "options": { "outputDir": "   " } }))
        .await;
    // A blank outputDir is ignored, so nothing differs from the settings.
    assert_eq!(api.run_of(&id).await.settings, stored);
}

#[tokio::test]
async fn request_options_override_the_settings_for_this_job_only() {
    let api = Api::new();
    let stored = api.host.load_settings().unwrap();
    let id = api
        .submit(json!({ "source": "a.mp3", "options": {
            "language": "de",
            "outputDir": "  Z:/elsewhere  ",
            "transcriptionMode": "localWhisper",
            "whisperModel": "tiny",
            "exportWebVtt": true,
            "labelSpeakers": false,
        }}))
        .await;
    let used = api.run_of(&id).await.settings;
    assert_eq!(used.language.as_deref(), Some("de"));
    // Card 46: any folder is accepted today (research 18, №10); this only pins the override.
    assert_eq!(used.output_dir.as_deref(), Some("Z:/elsewhere"));
    assert_eq!(used.transcription_mode, TranscriptionMode::LocalWhisper);
    assert_eq!(used.whisper_model, "tiny");
    assert!(used.export_webvtt);
    assert!(!used.label_speakers);
    assert_eq!(api.host.load_settings().unwrap(), stored);
}

#[tokio::test]
async fn card52_a_forced_webvtt_is_in_the_job_state_and_the_log() {
    let api = Api::new();
    let forced = api
        .submit(json!({ "source": "a.mp3", "options": {
            "labelSpeakers": true, "exportWebVtt": false,
        }}))
        .await;
    assert_eq!(
        api.get(&format!("/v1/jobs/{forced}")).await.json()["reasons"],
        json!([{
            "field": "exportWebVtt",
            "requested": false,
            "effective": true,
            "reasonCode": "restSpeakerLabelsNeedWebvtt",
        }])
    );
    let logged = api.host.logs.lock().unwrap().clone();
    assert!(
        logged.iter().any(|(job, _, message)| job.as_deref() == Some(forced.as_str())
            && message.contains("restSpeakerLabelsNeedWebvtt")),
        "{logged:?}"
    );

    // A job that does what was asked has no such field.
    let plain = api.submit_source("b.mp3").await;
    let state = api.get(&format!("/v1/jobs/{plain}")).await.json();
    assert!(state.get("reasons").is_none(), "{state}");
}

#[tokio::test]
async fn only_an_explicit_label_speakers_forces_webvtt_on() {
    // (settings labelSpeakers, request options, expected exportWebVtt, expected labelSpeakers)
    let cases = [
        (false, json!({ "labelSpeakers": true, "exportWebVtt": false, "language": "ru" }), true, true),
        (false, json!({ "labelSpeakers": true }), true, true),
        (false, json!({ "labelSpeakers": false }), false, false),
        (true, json!({}), false, true),
    ];
    for (stored, options, webvtt, speakers) in cases {
        let api = Api::with_settings(|s| s.label_speakers = stored);
        let id = api
            .submit(json!({ "source": "a.mp3", "options": options.clone() }))
            .await;
        let used = api.run_of(&id).await.settings;
        assert_eq!(used.export_webvtt, webvtt, "{options}");
        assert_eq!(used.label_speakers, speakers, "{options}");
    }
}

#[tokio::test]
async fn bad_requests_for_a_job_answer_400() {
    let api = Api::new();
    let cases = [
        (json!({ "source": "" }), "source must be non-empty"),
        (json!({ "source": " \t " }), "source must be non-empty"),
        (
            json!({ "source": "a.mp3", "sourceKind": "ftp" }),
            "sourceKind must be 'url', 'file', or 'auto' (got 'ftp')",
        ),
        (
            json!({ "source": "a.mp3", "sourceKind": "URL" }),
            "sourceKind must be 'url', 'file', or 'auto' (got 'URL')",
        ),
        // New with card 31.
        (
            json!({ "source": " --exec=calc", "sourceKind": "url" }),
            "source is not a URL: a link must not start with '-'",
        ),
        (
            json!({ "source": "a.mp3", "options": { "transcriptionMode": "browserWhisper" } }),
            "browserWhisper requires the webview UI and is not available over REST",
        ),
    ];
    for (body, message) in cases {
        api.post_json("/v1/jobs", body)
            .await
            .assert_error(StatusCode::BAD_REQUEST, message);
    }
    assert!(api.runs().is_empty());
}

#[tokio::test]
async fn browser_whisper_from_the_settings_needs_a_mode_in_the_request() {
    let api = Api::with_settings(|s| s.transcription_mode = TranscriptionMode::BrowserWhisper);
    api.post_json("/v1/jobs", json!({ "source": "a.mp3" }))
        .await
        .assert_error(
            StatusCode::BAD_REQUEST,
            "Current settings use browserWhisper. Set transcriptionMode in the request body (e.g. 'localWhisper' or 'httpApi').",
        );
    assert!(api.runs().is_empty());
    let id = api
        .submit(json!({ "source": "a.mp3", "options": { "transcriptionMode": "httpApi" } }))
        .await;
    assert_eq!(
        api.run_of(&id).await.settings.transcription_mode,
        TranscriptionMode::HttpApi
    );
}

#[tokio::test]
async fn a_job_without_an_output_folder_answers_400() {
    for stored in [None, Some("   ".to_string())] {
        let api = Api::with_settings(|s| s.output_dir = stored);
        api.post_json("/v1/jobs", json!({ "source": "a.mp3" }))
            .await
            .assert_error(
                StatusCode::BAD_REQUEST,
                "outputDir not set in settings; pass options.outputDir in the request body",
            );
        assert!(api.runs().is_empty());
        api.submit(json!({ "source": "a.mp3", "options": { "outputDir": "Z:/out" } }))
            .await;
    }
}

#[tokio::test]
async fn unreadable_settings_answer_500() {
    let api = Api::new();
    std::fs::write(&api.host.settings_path, "not json").unwrap();
    let reply = api
        .post_json("/v1/jobs", json!({ "source": "a.mp3" }))
        .await;
    assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR);
    let error = reply.json()["error"].as_str().unwrap().to_string();
    assert!(error.starts_with("Invalid settings JSON: "), "{error}");
    // The REST answer does not name the settings file.
    assert!(!error.contains("settings.json"), "{error}");
    assert!(api.runs().is_empty());
}

// ---------- GET /v1/jobs/{id}, lifecycle ----------

#[tokio::test]
async fn a_job_record_has_fixed_fields_and_never_the_callback_secret() {
    let api = Api::new();
    let plain = api.submit_source("a.mp3").await;
    api.wait_status(&plain, ApiJobStatus::Running).await;
    let reply = api.get(&format!("/v1/jobs/{plain}")).await;
    assert_eq!(reply.status, StatusCode::OK);
    let job = reply.json();
    assert_eq!(
        keys(&job),
        BTreeSet::from([
            "id",
            "status",
            "createdAt",
            "updatedAt",
            "source",
            "sourceKind",
            "displayLabel",
        ])
    );
    assert_eq!(job["id"], plain.as_str());
    assert_eq!(job["status"], "running");
    for stamp in ["createdAt", "updatedAt"] {
        chrono::DateTime::parse_from_rfc3339(job[stamp].as_str().unwrap()).expect(stamp);
    }

    let hooked = api
        .submit(json!({ "source": "b.mp3", "callback": {
            "url": "http://127.0.0.1:9/hook", "secret": "top-secret-value"
        }}))
        .await;
    // Card 46: the secret is stored in clear text in the database (research 18, №4).
    let reply = api.get(&format!("/v1/jobs/{hooked}")).await;
    assert_eq!(
        reply.json()["callback"],
        json!({ "url": "http://127.0.0.1:9/hook" })
    );
    assert!(!reply.text().contains("top-secret-value"));
}

#[tokio::test]
async fn an_unknown_job_answers_404_on_read_routes() {
    let api = Api::new();
    for path in [
        "/v1/jobs/nope",
        "/v1/jobs/nope/transcript",
        "/v1/jobs/nope/events",
    ] {
        api.get(path)
            .await
            .assert_error(StatusCode::NOT_FOUND, "Unknown job: nope");
    }
}

#[tokio::test]
async fn progress_from_the_pipeline_shows_in_the_job_record() {
    let api = Api::new();
    api.script(
        "a.mp3",
        Script::Hold {
            gate: CancellationToken::new(),
            progress: true,
        },
    );
    let id = api.submit_source("a.mp3").await;
    wait_for("progress", || api.registry.get(&id).unwrap().progress).await;
    assert_eq!(
        api.get(&format!("/v1/jobs/{id}")).await.json()["progress"],
        json!({
            "phase": "download",
            "message": "halfway",
            "subtaskIndex": 1,
            "subtaskTotal": 2,
            "subtaskPercent": 50,
        })
    );
}

#[tokio::test]
async fn two_jobs_run_at_a_time_and_the_rest_wait_as_queued() {
    let api = Api::new();
    let gates: Vec<_> = ["a", "b", "c"].iter().map(|s| api.hold(s)).collect();
    let mut ids = Vec::new();
    for source in ["a", "b", "c"] {
        ids.push(api.submit_source(source).await);
    }
    wait_for("two running jobs", || (api.runs().len() == 2).then_some(())).await;
    // Time for a third one to start if the limit did not hold it.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(api.runs().len(), 2);

    let started: BTreeSet<String> = api.runs().into_iter().map(|r| r.source).collect();
    let waiting: Vec<usize> = (0..3)
        .filter(|i| !started.contains(["a", "b", "c"][*i]))
        .collect();
    assert_eq!(waiting.len(), 1);
    let waiting = &ids[waiting[0]];
    assert_eq!(api.status_of(waiting), ApiJobStatus::Queued);
    // The 409 text carries the Debug form of the status.
    api.get(&format!("/v1/jobs/{waiting}/transcript"))
        .await
        .assert_error(
            StatusCode::CONFLICT,
            &format!("Job {waiting} is not done (status: Queued)"),
        );
    let running = ids.iter().find(|id| *id != waiting).unwrap();
    api.wait_status(running, ApiJobStatus::Running).await;
    api.get(&format!("/v1/jobs/{running}/transcript"))
        .await
        .assert_error(
            StatusCode::CONFLICT,
            &format!("Job {running} is not done (status: Running)"),
        );

    for gate in gates {
        gate.cancel();
    }
    for id in &ids {
        api.wait_status(id, ApiJobStatus::Done).await;
        let job = api.get(&format!("/v1/jobs/{id}")).await.json();
        assert_eq!(job["transcriptPath"], "held.txt");
    }
}

#[tokio::test]
async fn pipeline_results_become_final_statuses() {
    let api = Api::new();
    let bug = "browserWhisper outcome reached an API job — this is a bug; reject earlier.";
    let cases = [
        ("a", Script::Fail("boom".to_string()), "failed", "boom"),
        // Cancelled only when the text is exactly this one.
        ("b", Script::Fail("Job cancelled".to_string()), "cancelled", "Job cancelled"),
        ("c", Script::Fail("Job cancelled.".to_string()), "failed", "Job cancelled."),
        ("d", Script::BrowserPrepared, "failed", bug),
    ];
    for (source, script, status, error) in cases {
        api.script(source, script);
        let id = api.submit_source(source).await;
        wait_for("a final status", || {
            api.registry.get(&id).unwrap().error.map(|_| ())
        })
        .await;
        let job = api.get(&format!("/v1/jobs/{id}")).await.json();
        assert_eq!(job["status"], status, "{source}");
        assert_eq!(job["error"], error, "{source}");
        assert!(job.get("transcriptPath").is_none());
    }
}

// ---------- GET /v1/jobs/{id}/transcript ----------

#[tokio::test]
async fn the_transcript_of_a_done_job_is_returned_as_plain_text() {
    let api = Api::new();
    let path = api.dir.path().join("talk.txt");
    std::fs::write(&path, "Привіт\nsecond line\n").unwrap();
    // One path per job: the record keeps what the pipeline returned. For a
    // playlist the pipeline returns the last track only (research 18, №11 —
    // the baseline; `job.rs` is not run here).
    api.script(
        "a.mp3",
        Script::Done {
            transcript_path: path.to_string_lossy().into_owned(),
        },
    );
    let id = api.submit_source("a.mp3").await;
    api.wait_status(&id, ApiJobStatus::Done).await;
    let reply = api.get(&format!("/v1/jobs/{id}/transcript")).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.headers[header::CONTENT_TYPE],
        "text/plain; charset=utf-8"
    );
    assert_eq!(reply.text(), "Привіт\nsecond line\n");

    std::fs::remove_file(&path).unwrap();
    let reply = api.get(&format!("/v1/jobs/{id}/transcript")).await;
    assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR);
    let error = reply.json()["error"].as_str().unwrap().to_string();
    assert!(error.starts_with("Failed to read transcript file: "), "{error}");
}

#[tokio::test]
async fn the_transcript_of_a_failed_job_answers_409() {
    let api = Api::new();
    api.registry.insert(plain_job("j", ApiJobStatus::Queued));
    api.registry.mark_failed("j", "boom".to_string());
    api.get("/v1/jobs/j/transcript").await.assert_error(
        StatusCode::CONFLICT,
        "Job j is not done (status: Failed)",
    );
}

#[tokio::test]
async fn a_done_job_without_a_transcript_path_answers_500() {
    // Only a damaged database row can be in this state.
    let db_dir = tempfile::tempdir().unwrap();
    let db = db_dir.path().join("api.db");
    {
        let first = ApiJobRegistry::new();
        first.init_db(&db).unwrap();
        first.insert(plain_job("j", ApiJobStatus::Done));
    }
    let registry = ApiJobRegistry::new();
    registry.init_db(&db).unwrap();
    let api = Api::build(TOKEN, registry, |_| {});
    api.get("/v1/jobs/j/transcript").await.assert_error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Job marked done but transcript path is missing",
    );
}

// ---------- After a restart ----------

#[tokio::test]
async fn unfinished_jobs_are_interrupted_after_a_restart() {
    let db_dir = tempfile::tempdir().unwrap();
    let db = db_dir.path().join("api.db");
    {
        let first = ApiJobRegistry::new();
        first.init_db(&db).unwrap();
        first.insert(plain_job("waiting", ApiJobStatus::Queued));
        first.insert(plain_job("working", ApiJobStatus::Queued));
        first.mark_running("working");
        first.insert_batch("batch-x".into(), vec!["waiting".into(), "working".into()]);
    }
    let registry = ApiJobRegistry::new();
    registry.init_db(&db).unwrap();
    let api = Api::build(TOKEN, registry, |_| {});

    for id in ["waiting", "working"] {
        let job = api.get(&format!("/v1/jobs/{id}")).await.json();
        assert_eq!(job["status"], "interrupted");
        api.get(&format!("/v1/jobs/{id}/transcript"))
            .await
            .assert_error(
                StatusCode::CONFLICT,
                &format!("Job {id} is not done (status: Interrupted)"),
            );
        api.post_empty(&format!("/v1/jobs/{id}/cancel"))
            .await
            .assert_error(StatusCode::NOT_FOUND, &format!("No active job with id: {id}"));
    }
    let batch = api.get("/v1/batches/batch-x").await.json();
    assert_eq!(batch["total"], 2);
    // Interrupted jobs are counted as failed.
    assert_eq!(batch["failed"], 2);

    // The card 44 baseline only asserts the first event.
    let mut events = api.events("waiting").await;
    let (name, data) = events.event().await.expect("snapshot");
    assert_eq!(name, "snapshot");
    assert_eq!(data["status"], "interrupted");
}

// ---------- POST /v1/jobs/{id}/cancel ----------

#[tokio::test]
async fn cancelling_a_running_job_answers_202_and_ends_it_as_cancelled() {
    let api = Api::new();
    let id = api.submit_source("a.mp3").await;
    api.run_of(&id).await;
    let cancel = format!("/v1/jobs/{id}/cancel");
    let reply = api.post_empty(&cancel).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED);
    assert_eq!(reply.json(), json!({ "cancelled": true }));
    api.wait_status(&id, ApiJobStatus::Cancelled).await;
    assert_eq!(
        api.get(&format!("/v1/jobs/{id}")).await.json()["error"],
        "Job cancelled"
    );
    // A finished job is no longer active.
    api.post_empty(&cancel)
        .await
        .assert_error(StatusCode::NOT_FOUND, &format!("No active job with id: {id}"));
    api.post_empty("/v1/jobs/nope/cancel")
        .await
        .assert_error(StatusCode::NOT_FOUND, "No active job with id: nope");
}

#[tokio::test]
async fn a_job_cancelled_while_waiting_never_reaches_the_pipeline() {
    let api = Api::new();
    let first = api.hold("a");
    let second = api.hold("b");
    api.submit_source("a").await;
    api.submit_source("b").await;
    wait_for("both slots taken", || (api.runs().len() == 2).then_some(())).await;
    let waiting = api.submit_source("c").await;
    let reply = api
        .post_empty(&format!("/v1/jobs/{waiting}/cancel"))
        .await;
    assert_eq!(reply.status, StatusCode::ACCEPTED);
    // Card 220: it gets its final status without waiting for a slot.
    api.wait_status(&waiting, ApiJobStatus::Cancelled).await;
    first.cancel();
    second.cancel();
    assert!(api.runs().iter().all(|r| r.job_id != waiting));
    // Callback delivery is covered separately.
}

#[tokio::test]
async fn the_cancel_registry_is_shared_with_the_interface() {
    let api = Api::new();
    let interface_job = api.host.cancel.register_job("queue-row-7");
    let reply = api.post_empty("/v1/jobs/queue-row-7/cancel").await;
    assert_eq!(reply.status, StatusCode::ACCEPTED);
    assert!(interface_job.is_cancelled());
}

// ---------- GET /v1/jobs/{id}/events ----------

#[tokio::test]
async fn events_send_a_snapshot_then_changes_then_terminal() {
    let api = Api::new();
    api.registry.insert(plain_job("j", ApiJobStatus::Queued));
    let mut events = api.events("j").await;

    let (name, data) = events.event().await.unwrap();
    assert_eq!(name, "snapshot");
    assert_eq!(data["kind"], "snapshot");
    assert_eq!(data["id"], "j");
    assert_eq!(data["status"], "queued");

    api.registry.mark_running("j");
    let (name, data) = events.event().await.unwrap();
    assert_eq!((name.as_str(), &data["status"]), ("snapshot", &json!("running")));

    api.registry.mark_done("j", "out.txt".to_string());
    let (name, data) = events.event().await.unwrap();
    assert_eq!((name.as_str(), &data["status"]), ("snapshot", &json!("done")));
    assert_eq!(data["transcriptPath"], "out.txt");
    assert_eq!(
        events.event().await,
        Some(("terminal".to_string(), json!({ "kind": "terminal" })))
    );
    assert_eq!(events.event().await, None);
}

#[tokio::test]
async fn events_of_a_finished_job_start_with_a_snapshot_and_end() {
    let api = Api::new();
    for (id, status) in [("d", "done"), ("f", "failed"), ("c", "cancelled")] {
        api.registry.insert(plain_job(id, ApiJobStatus::Queued));
        match status {
            "done" => api.registry.mark_done(id, "out.txt".to_string()),
            "failed" => api.registry.mark_failed(id, "boom".to_string()),
            _ => api.registry.mark_failed(id, JOB_CANCELLED_MSG.to_string()),
        }
        let mut events = api.events(id).await;
        let (name, data) = events.event().await.unwrap();
        assert_eq!(name, "snapshot");
        assert_eq!(data["status"], status);
        // The card 44 baseline permits a terminal event before the end.
        while let Some((name, _)) = events.event().await {
            assert_eq!(name, "terminal");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn an_idle_event_stream_is_kept_alive_every_15_seconds() {
    let api = Api::new();
    api.registry.insert(plain_job("j", ApiJobStatus::Queued));
    let mut events = api.events("j").await;
    events.event().await.expect("snapshot");
    let started = tokio::time::Instant::now();
    let frame = tokio::time::timeout(Duration::from_secs(20), events.0.next())
        .await
        .expect("keep-alive")
        .unwrap()
        .unwrap();
    assert!(frame.starts_with(b":"), "a comment line: {frame:?}");
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_secs(14) && waited <= Duration::from_secs(16),
        "{waited:?}"
    );
}

// ---------- Batches ----------

#[tokio::test]
async fn an_accepted_batch_answers_202_and_numbers_its_jobs() {
    let api = Api::new();
    for source in ["a", "b"] {
        api.script(source, Script::Fail("stop".to_string()));
    }
    let reply = api
        .post_json(
            "/v1/batches",
            json!({ "items": [{ "source": "a" }, { "source": "b" }] }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::ACCEPTED);
    let body = reply.json();
    assert_eq!(keys(&body), BTreeSet::from(["batchId", "jobIds", "location"]));
    let batch_id = body["batchId"].as_str().unwrap();
    Uuid::parse_str(batch_id.strip_prefix("batch-").expect("batch- prefix")).expect("uuid");
    assert_eq!(body["location"], format!("/v1/batches/{batch_id}"));
    let ids: Vec<&str> = body["jobIds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 2);
    for (position, (id, source)) in ids.iter().zip(["a", "b"]).enumerate() {
        let run = api.run_of(id).await;
        assert_eq!(run.source, source);
        assert_eq!(run.job_index, position as u32 + 1);
        let job = api.get(&format!("/v1/jobs/{id}")).await.json();
        assert_eq!(job["batchId"], batch_id);
    }
}

#[tokio::test]
async fn batch_defaults_merge_field_by_field_and_the_item_wins() {
    let api = Api::new();
    let reply = api
        .post_json(
            "/v1/batches",
            json!({
                "defaults": {
                    "options": {
                        "language": "de", "outputDir": "Z:/default", "whisperModel": "medium",
                        "transcriptionMode": "localWhisper", "exportWebVtt": false,
                        "labelSpeakers": true
                    },
                    "callback": { "url": "http://127.0.0.1:9/default", "secret": "batch-secret" }
                },
                "items": [
                    { "source": "a" },
                    {
                        "source": "b",
                        "options": { "language": "fr", "labelSpeakers": false },
                        "callback": { "url": "http://127.0.0.1:9/own" }
                    }
                ]
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.text());
    let body = reply.json();
    let first = body["jobIds"][0].as_str().unwrap();
    let second = body["jobIds"][1].as_str().unwrap();

    let a = api.run_of(first).await.settings;
    assert_eq!(a.language.as_deref(), Some("de"));
    assert_eq!(a.output_dir.as_deref(), Some("Z:/default"));
    assert_eq!(a.whisper_model, "medium");
    assert_eq!(a.transcription_mode, TranscriptionMode::LocalWhisper);
    // `labelSpeakers` from the defaults also forces WebVTT on.
    assert!(a.label_speakers && a.export_webvtt);

    let b = api.run_of(second).await.settings;
    assert_eq!(b.language.as_deref(), Some("fr"));
    assert_eq!(b.output_dir.as_deref(), Some("Z:/default"));
    assert_eq!(b.whisper_model, "medium");
    assert!(!b.label_speakers && !b.export_webvtt);

    for (id, url) in [
        (first, "http://127.0.0.1:9/default"),
        (second, "http://127.0.0.1:9/own"),
    ] {
        let job = api.get(&format!("/v1/jobs/{id}")).await.json();
        assert_eq!(job["callback"], json!({ "url": url }));
    }
    // Unlike the options, a callback is replaced as a whole: the item's own one
    // does not inherit the secret of the default one.
    let secret_of = |id: &str| api.registry.get(id).unwrap().callback.unwrap().secret;
    assert_eq!(secret_of(first).as_deref(), Some("batch-secret"));
    assert_eq!(secret_of(second), None);
}

#[tokio::test]
async fn a_batch_takes_1_to_1000_items() {
    let api = Api::new();
    let items = |n: usize| json!({ "items": vec![json!({ "source": "a" }); n] });
    api.post_json("/v1/batches", items(0))
        .await
        .assert_error(StatusCode::BAD_REQUEST, "items must not be empty");
    api.post_json("/v1/batches", items(1001))
        .await
        .assert_error(StatusCode::BAD_REQUEST, "batch size 1001 exceeds max 1000");
    assert!(api.runs().is_empty());

    for n in [1, 1000] {
        let reply = api.post_json("/v1/batches", items(n)).await;
        assert_eq!(reply.status, StatusCode::ACCEPTED, "{n}");
        assert_eq!(reply.json()["jobIds"].as_array().unwrap().len(), n);
    }
}

#[tokio::test]
async fn one_bad_item_rejects_the_batch_and_cancels_the_prepared_ones() {
    let db_dir = tempfile::tempdir().unwrap();
    let db = db_dir.path().join("api.db");
    let registry = ApiJobRegistry::new();
    registry.init_db(&db).unwrap();
    let api = Api::build(TOKEN, registry, |_| {});

    api.post_json(
        "/v1/batches",
        json!({ "items": [
            { "source": "a" },
            { "source": "b" },
            { "source": "c", "sourceKind": "nope" },
            { "source": "" }
        ]}),
    )
    .await
    // The answer is the error of the first bad item.
    .assert_error(
        StatusCode::BAD_REQUEST,
        "sourceKind must be 'url', 'file', or 'auto' (got 'nope')",
    );

    // The registry has no list call; the database shows what was registered.
    let conn = rusqlite::Connection::open(&db).unwrap();
    let mut stmt = conn
        .prepare("SELECT id, source, status, error FROM api_jobs ORDER BY source")
        .unwrap();
    let rows: Vec<(String, String, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(rows.len(), 2);
    for ((id, source, status, error), expected) in rows.iter().zip(["a", "b"]) {
        assert_eq!(source, expected);
        assert_eq!(status, "cancelled");
        assert_eq!(error, "Job cancelled");
        let job = api.get(&format!("/v1/jobs/{id}")).await.json();
        assert_eq!(job["status"], "cancelled");
    }
    assert!(api.runs().is_empty());
    // The rows still name a batch that was never created.
}

#[tokio::test]
async fn a_batch_snapshot_counts_its_jobs_by_status() {
    let api = Api::new();
    let ids: Vec<String> = ["q", "r", "d", "f", "c"].map(String::from).to_vec();
    for id in &ids {
        api.registry.insert(plain_job(id, ApiJobStatus::Queued));
    }
    api.registry.mark_running("r");
    api.registry.mark_done("d", "out.txt".to_string());
    api.registry.mark_failed("f", "boom".to_string());
    api.registry
        .mark_failed("c", JOB_CANCELLED_MSG.to_string());
    api.registry.insert_batch("batch-x".to_string(), ids.clone());

    let reply = api.get("/v1/batches/batch-x").await;
    assert_eq!(reply.status, StatusCode::OK);
    let mut body = reply.json();
    let created = body.as_object_mut().unwrap().remove("createdAt").unwrap();
    chrono::DateTime::parse_from_rfc3339(created.as_str().unwrap()).unwrap();
    assert_eq!(
        body,
        json!({
            "id": "batch-x", "total": 5, "queued": 1, "running": 1, "done": 1,
            "failed": 1, "cancelled": 1, "jobIds": ids,
        })
    );
    api.get("/v1/batches/nope")
        .await
        .assert_error(StatusCode::NOT_FOUND, "Unknown batch: nope");
}

// ---------- Real socket ----------

#[tokio::test]
async fn serve_answers_over_a_loopback_socket() {
    let api = Api::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = AbortOnDrop(tokio::spawn({
        let state = api.state.clone();
        async move {
            let _ = serve(state, listener).await;
        }
    }));
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(PATIENCE)
        .build()
        .unwrap();

    let health = client.get(format!("{base}/v1/health")).send().await.unwrap();
    assert_eq!(health.status(), 200);
    let denied = client.get(format!("{base}/v1/jobs/a")).send().await.unwrap();
    assert_eq!(denied.status(), 401);
    let accepted = client
        .post(format!("{base}/v1/jobs"))
        .bearer_auth(TOKEN)
        .json(&json!({ "source": "a.mp3" }))
        .send()
        .await
        .unwrap();
    assert_eq!(accepted.status(), 202);
    drop(server);
}

// ---------- Webhook ----------

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Clone)]
struct Delivery {
    method: Method,
    headers: HeaderMap,
    body: Bytes,
    at: Instant,
}

impl Delivery {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(|v| v.to_str().unwrap())
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

/// A webhook endpoint on 127.0.0.1. It answers with `statuses` in order and
/// repeats the last one.
struct Receiver {
    url: String,
    deliveries: Arc<Mutex<Vec<Delivery>>>,
    _server: AbortOnDrop,
}

impl Receiver {
    async fn start(statuses: &[u16]) -> Self {
        let deliveries: Arc<Mutex<Vec<Delivery>>> = Arc::default();
        let statuses = statuses.to_vec();
        let seen = deliveries.clone();
        let app = Router::new().fallback(move |method: Method, headers: HeaderMap, body: Bytes| {
            let mut seen = seen.lock().unwrap();
            let status = statuses[seen.len().min(statuses.len() - 1)];
            seen.push(Delivery {
                method,
                headers,
                body,
                at: Instant::now(),
            });
            async move { StatusCode::from_u16(status).unwrap() }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/hook", listener.local_addr().unwrap());
        let server = AbortOnDrop(tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        }));
        Self {
            url,
            deliveries,
            _server: server,
        }
    }

    fn deliveries(&self) -> Vec<Delivery> {
        self.deliveries.lock().unwrap().clone()
    }

    async fn first(&self) -> Delivery {
        wait_for("a webhook delivery", || {
            self.deliveries().into_iter().next()
        })
        .await
    }

    fn target(&self, secret: Option<&str>) -> WebhookTarget {
        WebhookTarget {
            allowed_hosts: Vec::new(),
            url: self.url.clone(),
            secret: secret.map(str::to_string),
        }
    }
}

fn hmac_hex(secret: &str, body: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(body);
    hex::encode(mac.finalize().into_bytes())
}

#[tokio::test]
async fn card45_terminal_events_cover_finished_and_interrupted_jobs() {
    let api = Api::new();
    for status in [
        ApiJobStatus::Done,
        ApiJobStatus::Failed,
        ApiJobStatus::Cancelled,
        ApiJobStatus::Interrupted,
    ] {
        let id = format!("{status:?}");
        api.registry.insert(plain_job(&id, status));
        let mut events = api.events(&id).await;
        assert_eq!(events.event().await.unwrap().0, "snapshot");
        let terminal = tokio::time::timeout(Duration::from_secs(2), events.event())
            .await
            .expect("terminal event timed out");
        assert_eq!(
            terminal,
            Some(("terminal".into(), json!({"kind": "terminal"})))
        );
        assert_eq!(events.event().await, None);
    }
}

#[tokio::test]
async fn card45_lagged_events_recover_terminal_status() {
    let api = Api::new();
    api.registry
        .insert(plain_job("lagged", ApiJobStatus::Queued));
    let mut events = api.events("lagged").await;
    api.registry.mark_done("lagged", "out.txt".into());
    for _ in 0..100 {
        api.registry.update_progress(
            "lagged",
            crate::api_job_registry::ApiJobProgress {
                phase: "late".into(),
                message: "late".into(),
                subtask_index: None,
                subtask_total: None,
                subtask_percent: None,
            },
        );
    }
    assert_eq!(events.event().await.unwrap().0, "snapshot");
    let snapshot = events.event().await.unwrap();
    assert_eq!(snapshot.1["status"], "done");
    assert_eq!(events.event().await.unwrap().0, "terminal");
    assert_eq!(events.event().await, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn card45_subscribing_during_completion_always_terminates() {
    let api = Api::new();
    for i in 0..200 {
        let id = format!("race-{i}");
        api.registry.insert(plain_job(&id, ApiJobStatus::Queued));
        let registry = api.registry.clone();
        let job_id = id.clone();
        let done = tokio::spawn(async move { registry.mark_done(&job_id, "out.txt".into()) });
        let mut events = api.events(&id).await;
        done.await.unwrap();
        let frames = tokio::time::timeout(Duration::from_secs(2), async {
            let mut names = Vec::new();
            while let Some((name, _)) = events.event().await {
                names.push(name);
            }
            names
        })
        .await
        .expect("completion race left stream open");
        assert_eq!(frames.first().map(String::as_str), Some("snapshot"));
        assert_eq!(frames.last().map(String::as_str), Some("terminal"));
    }
}

#[tokio::test]
async fn card45_aborted_server_does_not_accept_old_authenticated_connections() {
    let api = Api::new();
    api.registry.insert(plain_job("open", ApiJobStatus::Queued));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn({
        let state = api.state.clone();
        async move { serve(state, listener).await.unwrap() }
    });
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let url = format!("{base}/v1/jobs/missing");
    let first = client.get(&url).bearer_auth(TOKEN).send().await.unwrap();
    assert_eq!(first.status(), StatusCode::NOT_FOUND);
    first.bytes().await.unwrap();
    let mut events = api.events("open").await;
    assert_eq!(events.event().await.unwrap().0, "snapshot");
    server.abort();
    let _ = server.await;
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), events.event())
            .await
            .unwrap(),
        None
    );
    let next = client.get(&url).bearer_auth(TOKEN).send().await;
    if let Ok(response) = next {
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
}

#[tokio::test]
async fn card45_restarted_server_shares_slots_with_old_jobs() {
    let api = Api::new();
    let supervisor = ApiServerSupervisor::new();
    let old = Arc::new(supervisor.state_for(api.host.clone(), TOKEN.into()));
    let new = Arc::new(supervisor.state_for(api.host.clone(), "new-token".into()));
    for source in ["old-a", "old-b"] {
        let response = router(old.clone())
            .oneshot(raw_post(
                "/v1/jobs",
                Some(TOKEN),
                Some("application/json"),
                json!({ "source": source }).to_string(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
    }
    wait_for("old jobs to occupy both slots", || (api.runs().len() == 2).then_some(())).await;
    let response = router(new.clone())
        .oneshot(raw_post(
            "/v1/jobs",
            Some("new-token"),
            Some("application/json"),
            json!({ "source": "new" }).to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let id = serde_json::from_slice::<Value>(&body).unwrap()["jobId"]
        .as_str()
        .unwrap()
        .to_string();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        new.job_registry.get(&id).unwrap().status,
        ApiJobStatus::Queued
    );
    assert_eq!(api.runs().len(), 2);
}

#[tokio::test]
async fn card45_webhook_delivery_does_not_hold_a_job_slot() {
    let api = Api::new();
    let receiver = Receiver::start(&[500]).await;
    api.script(
        "done",
        Script::Done {
            transcript_path: "out.txt".into(),
        },
    );
    let held = api.hold("held");
    let held_id = api.submit_source("held").await;
    api.run_of(&held_id).await;
    api.submit(json!({ "source": "done", "callback": { "url": receiver.url } }))
        .await;
    receiver.first().await;
    assert_eq!(api.state.concurrency.available_permits(), 1);
    let next = api.submit_source("next").await;
    tokio::time::timeout(Duration::from_secs(1), api.run_of(&next))
        .await
        .expect("next job blocked by webhook retries");
    held.cancel();
}

#[tokio::test]
async fn card45_cancelled_queued_job_delivers_webhook_and_cleans_token() {
    let api = Api::new();
    let receiver = Receiver::start(&[200]).await;
    let first = api.hold("a");
    let second = api.hold("b");
    api.submit_source("a").await;
    api.submit_source("b").await;
    wait_for("both slots taken", || (api.runs().len() == 2).then_some(())).await;
    let id = api
        .submit(json!({ "source": "c", "callback": { "url": receiver.url } }))
        .await;
    assert_eq!(
        api.post_empty(&format!("/v1/jobs/{id}/cancel")).await.status,
        StatusCode::ACCEPTED
    );
    first.cancel();
    second.cancel();
    api.wait_status(&id, ApiJobStatus::Cancelled).await;
    let delivery = tokio::time::timeout(Duration::from_secs(2), receiver.first())
        .await
        .expect("cancel webhook");
    assert_eq!(
        delivery.json(),
        json!({ "event": "job.cancelled", "jobId": id, "data": { "status": "cancelled", "error": JOB_CANCELLED_MSG } })
    );
    assert!(api.host.cancel.token_for(&id).is_none());
    assert!(api.runs().iter().all(|r| r.job_id != id));
}

#[tokio::test]
async fn card45_batch_rollback_delivers_webhook_and_cleans_token() {
    let db_dir = tempfile::tempdir().unwrap();
    let db = db_dir.path().join("api.db");
    let registry = ApiJobRegistry::new();
    registry.init_db(&db).unwrap();
    let api = Api::build(TOKEN, registry, |_| {});
    let receiver = Receiver::start(&[200]).await;
    let reply = api
        .post_json(
            "/v1/batches",
            json!({
                "items": [
                    { "source": "a", "callback": { "url": receiver.url } },
                    { "source": "b", "sourceKind": "nope" }
                ]
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    let conn = rusqlite::Connection::open(&db).unwrap();
    let id: String = conn
        .query_row("SELECT id FROM api_jobs WHERE source = 'a'", [], |r| r.get(0))
        .unwrap();
    assert!(
        api.host.cancel.token_for(&id).is_none(),
        "rollback retained cancellation token"
    );
    let delivery = tokio::time::timeout(Duration::from_secs(2), receiver.first())
        .await
        .expect("rollback webhook");
    assert_eq!(
        delivery.json(),
        json!({ "event": "job.cancelled", "jobId": id, "data": { "status": "cancelled", "error": JOB_CANCELLED_MSG } })
    );
    assert!(api.runs().is_empty());
}

#[tokio::test]
async fn a_delivery_has_the_payload_headers_and_signature() {
    let receiver = Receiver::start(&[204]).await;
    webhook::deliver(
        &receiver.target(Some("s3cret")),
        "job.completed",
        "api-1",
        json!({ "status": "done" }),
    )
    .await
    .unwrap();
    let all = receiver.deliveries();
    assert_eq!(all.len(), 1);
    let d = &all[0];
    assert_eq!(d.method, Method::POST);
    assert_eq!(
        d.json(),
        json!({ "event": "job.completed", "jobId": "api-1", "data": { "status": "done" } })
    );
    assert_eq!(d.header("content-type"), Some("application/json"));
    assert_eq!(d.header("x-v2t-event"), Some("job.completed"));
    Uuid::parse_str(d.header("x-v2t-delivery-id").unwrap()).unwrap();
    assert_eq!(
        d.header("x-v2t-signature"),
        Some(hmac_hex("s3cret", &d.body).as_str())
    );
}

#[tokio::test]
async fn a_delivery_without_a_secret_is_not_signed() {
    for secret in [None, Some("")] {
        let receiver = Receiver::start(&[200]).await;
        webhook::deliver(&receiver.target(secret), "job.failed", "api-1", json!({}))
            .await
            .unwrap();
        assert_eq!(receiver.first().await.header("x-v2t-signature"), None);
    }
}

#[tokio::test]
async fn a_server_error_is_tried_three_times_with_growing_pauses() {
    let receiver = Receiver::start(&[500]).await;
    let error = webhook::deliver(&receiver.target(Some("k")), "e", "api-1", json!({}))
        .await
        .unwrap_err();
    assert_eq!(error, "webhook HTTP 500 Internal Server Error");
    let all = receiver.deliveries();
    assert_eq!(all.len(), 3);
    // Lower bounds only: a busy machine may be late, never early.
    assert!(all[1].at - all[0].at >= Duration::from_millis(450));
    assert!(all[2].at - all[1].at >= Duration::from_millis(950));
    for later in &all[1..] {
        assert_eq!(
            later.header("x-v2t-delivery-id"),
            all[0].header("x-v2t-delivery-id")
        );
        assert_eq!(later.body, all[0].body);
    }
}

#[tokio::test]
async fn a_later_success_ends_the_retries() {
    let receiver = Receiver::start(&[503, 200]).await;
    webhook::deliver(&receiver.target(None), "e", "api-1", json!({}))
        .await
        .unwrap();
    assert_eq!(receiver.deliveries().len(), 2);
}

#[tokio::test]
async fn a_client_error_is_not_retried() {
    let receiver = Receiver::start(&[404]).await;
    let error = webhook::deliver(&receiver.target(None), "e", "api-1", json!({}))
        .await
        .unwrap_err();
    assert_eq!(error, "webhook HTTP 404 Not Found");
    assert_eq!(receiver.deliveries().len(), 1);
}

#[tokio::test]
async fn a_dropped_connection_is_tried_three_times() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/hook", listener.local_addr().unwrap());
    let accepted = Arc::new(Mutex::new(0u32));
    let count = accepted.clone();
    let _server = AbortOnDrop(tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            *count.lock().unwrap() += 1;
            drop(socket);
        }
    }));
    let target = WebhookTarget {
        url,
        secret: None,
        allowed_hosts: Vec::new(),
    };
    let error = webhook::deliver(&target, "e", "api-1", json!({}))
        .await
        .unwrap_err();
    assert!(error.starts_with("webhook transport: "), "{error}");
    assert_eq!(*accepted.lock().unwrap(), 3);
}

#[tokio::test]
async fn a_finished_job_sends_the_event_for_its_result() {
    let api = Api::new();
    let bug = "browserWhisper outcome reached an API job — this is a bug; reject earlier.";
    let cases = [
        (
            "a",
            Script::Done {
                transcript_path: "out.txt".to_string(),
            },
            "job.completed",
            json!({ "status": "done", "transcriptPath": "out.txt", "summary": "Saved: out.txt" }),
        ),
        (
            "b",
            Script::Fail("boom".to_string()),
            "job.failed",
            json!({ "status": "failed", "error": "boom" }),
        ),
        (
            "c",
            Script::Fail(JOB_CANCELLED_MSG.to_string()),
            "job.cancelled",
            json!({ "status": "cancelled", "error": "Job cancelled" }),
        ),
        (
            "d",
            Script::BrowserPrepared,
            "job.failed",
            json!({ "status": "failed", "error": bug }),
        ),
    ];
    for (source, script, event, data) in cases {
        let receiver = Receiver::start(&[200]).await;
        api.script(source, script);
        let id = api
            .submit(json!({ "source": source, "callback": {
                "url": receiver.url, "secret": "k"
            }}))
            .await;
        let d = receiver.first().await;
        assert_eq!(d.json(), json!({ "event": event, "jobId": id, "data": data }));
        assert_eq!(d.header("x-v2t-event"), Some(event));
        assert_eq!(
            d.header("x-v2t-signature"),
            Some(hmac_hex("k", &d.body).as_str())
        );
    }
}

#[tokio::test]
async fn a_failed_delivery_is_only_written_to_the_session_log() {
    let api = Api::new();
    let receiver = Receiver::start(&[400]).await;
    api.script(
        "a",
        Script::Done {
            transcript_path: "out.txt".to_string(),
        },
    );
    let id = api
        .submit(json!({ "source": "a", "callback": { "url": receiver.url } }))
        .await;
    let line = wait_for("the log line", || {
        api.host.logs.lock().unwrap().first().cloned()
    })
    .await;
    assert_eq!(
        line,
        (
            Some(id.clone()),
            "webhook".to_string(),
            "delivery failed: webhook HTTP 400 Bad Request".to_string()
        )
    );
    // The job itself is untouched, and progress of REST jobs is not logged.
    assert_eq!(api.status_of(&id), ApiJobStatus::Done);
    assert!(api.registry.get(&id).unwrap().error.is_none());
    assert_eq!(api.host.logs.lock().unwrap().len(), 1);
}

/// Card 64: the Swagger UI of `/v1/docs` comes from the locked `utoipa-swagger-ui-vendored` crate,
/// not from a download the build script makes from GitHub (no sum was checked there).
#[test]
fn card64_swagger_ui_is_vendored_not_downloaded_during_the_build() {
    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap();
    let line = manifest.lines().find(|l| l.starts_with("utoipa-swagger-ui")).expect("the dependency");
    assert!(line.contains("\"vendored\""), "{line}");
    let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.lock")).unwrap();
    let at = lock.find("name = \"utoipa-swagger-ui-vendored\"").expect("locked");
    assert!(lock[at..].lines().take(4).any(|l| l.starts_with("checksum = ")), "no checksum");
}

// ---------- Card 220: the jobs as the window and `GET /v1/jobs` see them ----------

#[tokio::test]
async fn card220_the_job_list_holds_every_job_oldest_first_without_the_secret() {
    let api = Api::new();
    let first = api
        .submit(json!({
            "source": "a.mp3",
            "displayLabel": "Monday call",
            "callback": { "url": "http://localhost:9/hook", "secret": "hush-hush" },
        }))
        .await;
    let second = api.submit_source("b.mp3").await;

    let reply = api.get("/v1/jobs").await;

    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert!(!reply.text().contains("hush-hush"), "{}", reply.text());
    assert!(!reply.text().contains(TOKEN), "{}", reply.text());
    let jobs = reply.json()["jobs"].as_array().unwrap().clone();
    let ids: Vec<&str> = jobs.iter().map(|j| j["id"].as_str().unwrap()).collect();
    assert_eq!(ids, [first.as_str(), second.as_str()]);
    assert_eq!(jobs[0]["displayLabel"], "Monday call");
}

#[tokio::test]
async fn card220_the_window_is_told_of_a_job_and_gets_no_callback() {
    let api = Api::new();
    let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
    let into = seen.clone();
    api.registry.set_listener(move |job| {
        into.lock().unwrap().push(serde_json::to_value(job).unwrap());
    });
    let gate = api.hold("a.mp3");

    let id = api
        .submit(json!({
            "source": "a.mp3",
            "callback": { "url": "http://localhost:9/hook?key=abc", "secret": "hush-hush" },
        }))
        .await;
    api.wait_status(&id, ApiJobStatus::Running).await;
    gate.cancel();
    api.wait_status(&id, ApiJobStatus::Done).await;

    let seen = wait_for("the done state to be told", || {
        let seen = seen.lock().unwrap().clone();
        seen.iter().any(|v| v["status"] == "done").then_some(seen)
    })
    .await;
    assert_eq!(seen[0]["id"], id.as_str());
    assert_eq!(seen[0]["status"], "queued");
    for view in &seen {
        let text = view.to_string();
        assert!(view.get("callback").is_none(), "{text}");
        assert!(!text.contains("hush-hush") && !text.contains("/hook"), "{text}");
    }
    let listed = serde_json::to_value(api.registry.views()).unwrap().to_string();
    assert!(!listed.contains("hush-hush") && !listed.contains("/hook"), "{listed}");
}

#[tokio::test]
async fn card220_a_cancelled_waiting_job_is_cancelled_at_once() {
    let api = Api::new();
    // Two slots are taken for good.
    let busy = [api.submit_source("a.mp3").await, api.submit_source("b.mp3").await];
    for id in &busy {
        api.wait_status(id, ApiJobStatus::Running).await;
    }
    let waiting = api.submit_source("c.mp3").await;

    // What the window's "Stop" calls (`cancel_queue_job`).
    api.host.cancel.cancel_job_and_stages(&waiting);

    api.wait_status(&waiting, ApiJobStatus::Cancelled).await;
    assert_eq!(
        api.get(&format!("/v1/jobs/{waiting}")).await.json()["status"],
        "cancelled"
    );
    assert!(api.runs().iter().all(|r| r.job_id != waiting), "it was run");
}

/// What `read_record_text`, `open_result_file` and the summary commands ask, after
/// a REST job wrote its result outside the results folder.
#[tokio::test]
async fn card220_a_result_outside_the_results_folder_is_read_and_opened() {
    use crate::result_access::Known;

    let api = Api::new();
    // A job answers with the resolved path of what it wrote.
    let root = crate::test_files::on_disk(api.dir.path());
    let results = root.join("out");
    let elsewhere = root.join("elsewhere");
    std::fs::create_dir_all(&results).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let txt = elsewhere.join("talk.txt");
    std::fs::write(&txt, "hello").unwrap();
    std::fs::write(elsewhere.join("private.txt"), "not a result").unwrap();
    let brief = elsewhere.join("talk.brief.json");
    crate::brief_result_tests::saved_as(&brief, crate::settings::BriefDocMode::Brief, 0);
    api.script(
        "a.mp3",
        Script::Done {
            transcript_path: txt.to_string_lossy().into_owned(),
        },
    );
    let id = api
        .submit(json!({ "source": "a.mp3", "options": { "outputDir": elsewhere } }))
        .await;
    api.wait_status(&id, ApiJobStatus::Done).await;

    // The stored queue of the window holds nothing of an API job.
    let known = Known::new(Vec::new(), &api.registry);
    let results = results.to_str();
    let (txt, brief) = (txt.to_str().unwrap(), brief.to_str().unwrap());

    assert_eq!(known.text(&id, txt, results).as_deref(), Ok("hello"));
    known.openable(txt, results).unwrap();
    assert_eq!(known.brief_files(txt, results).expect("summary").data, brief);
    known.brief(brief, results).unwrap();
    known.brief_clipboard(brief, results, false).unwrap();
    // `open_record_for_item` takes the row for the stored text of the job.
    let row = known.row(&id).expect("row");
    assert_eq!(row["transcriptPath"], txt);
    assert_eq!(row["source"], "a.mp3");
    assert_eq!(row["kind"], "file");

    let other = elsewhere.join("private.txt");
    let other = other.to_str().unwrap();
    assert!(known.text(&id, other, results).is_err());
    assert!(known.openable(other, results).is_err());
}
