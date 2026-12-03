//! Card 46, part A: where the REST bearer token lives, and where a webhook may go.
//!
//! The chain is the application's own: settings file → `load_from` / `save_to`,
//! HTTP request → router → real job registry → webhook delivery. Settings live in
//! a temporary folder, the credential store is in memory, the pipeline is fake and
//! the only sockets are on 127.0.0.1.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::routing::post;
use axum::Router;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::api_job_registry::ApiJobRegistry;
use crate::api_server::{ensure_bearer_token, router, ApiHost, ApiJobRun, ApiServerState};
use crate::cancel_registry::JobCancelRegistry;
use crate::job::ProcessQueueItemOutcome;
use crate::pipeline::JOB_CANCELLED_MSG;
use crate::settings::{load_from, save_to, AppSettings, SecretSlot, SecretStore};

const TOKEN: &str = "card46-rest-token";

// ---------- Settings ----------

#[derive(Default)]
struct MemoryStore {
    /// Keyed by the slot's name, so that every secret the app knows has a place.
    entries: Mutex<HashMap<String, String>>,
    set_fails: bool,
    /// `set` reports success but nothing is stored.
    set_is_lost: bool,
}

impl MemoryStore {
    fn holds(&self, value: &str) -> bool {
        self.entries.lock().unwrap().values().any(|v| v == value)
    }
}

impl SecretStore for MemoryStore {
    fn get(&self, slot: SecretSlot) -> Result<Option<String>, String> {
        Ok(self
            .entries
            .lock()
            .unwrap()
            .get(&format!("{slot:?}"))
            .cloned())
    }

    fn set(&self, slot: SecretSlot, value: &str) -> Result<(), String> {
        let mut entries = self.entries.lock().unwrap();
        if value.trim().is_empty() {
            entries.remove(&format!("{slot:?}"));
            return Ok(());
        }
        if self.set_fails {
            return Err("credential store unavailable".into());
        }
        if !self.set_is_lost {
            entries.insert(format!("{slot:?}"), value.to_string());
        }
        Ok(())
    }
}

struct SettingsDir {
    dir: tempfile::TempDir,
}

impl SettingsDir {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn path(&self) -> PathBuf {
        self.dir.path().join("settings.json")
    }

    /// A file as an older build leaves it: the token in plain text.
    fn write_plaintext_token(&self) {
        let mut s = AppSettings::default();
        s.api_server.bearer_token = TOKEN.into();
        fs::write(self.path(), serde_json::to_string_pretty(&s).unwrap()).unwrap();
    }

    fn files_containing(&self, needle: &str) -> Vec<String> {
        fs::read_dir(self.dir.path())
            .unwrap()
            .map(|e| e.unwrap())
            .filter(|e| {
                String::from_utf8_lossy(&fs::read(e.path()).unwrap()).contains(needle)
            })
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    }
}

#[test]
fn a_plaintext_token_moves_from_the_file_to_the_credential_store() {
    let dir = SettingsDir::new();
    dir.write_plaintext_token();
    let store = MemoryStore::default();

    let loaded = load_from(&dir.path(), &store).unwrap();

    assert_eq!(loaded.api_server.bearer_token, TOKEN);
    assert!(store.holds(TOKEN), "the token is not in the credential store");
    assert_eq!(dir.files_containing(TOKEN), Vec::<String>::new());
    // Once moved, it is still there on the next start.
    let again = load_from(&dir.path(), &store).unwrap();
    assert_eq!(again.api_server.bearer_token, TOKEN);
}

#[test]
fn a_new_token_is_never_written_to_the_file() {
    let dir = SettingsDir::new();
    let store = MemoryStore::default();
    let mut s = AppSettings::default();
    s.api_server.bearer_token = TOKEN.into();

    save_to(&dir.path(), &store, &s).unwrap();
    save_to(&dir.path(), &store, &s).unwrap();

    assert_eq!(dir.files_containing(TOKEN), Vec::<String>::new());
    let loaded = load_from(&dir.path(), &store).unwrap();
    assert_eq!(loaded.api_server.bearer_token, TOKEN);
}

#[test]
fn the_token_stays_in_the_file_until_the_store_confirms_it() {
    for store in [
        MemoryStore {
            set_fails: true,
            ..MemoryStore::default()
        },
        MemoryStore {
            set_is_lost: true,
            ..MemoryStore::default()
        },
    ] {
        let dir = SettingsDir::new();
        dir.write_plaintext_token();

        let loaded = load_from(&dir.path(), &store).unwrap();
        assert_eq!(loaded.api_server.bearer_token, TOKEN);
        // A save with the store still broken must not lose it either.
        save_to(&dir.path(), &store, &loaded).unwrap();

        let after = load_from(&dir.path(), &store).unwrap();
        assert_eq!(after.api_server.bearer_token, TOKEN);
    }
}

#[test]
fn the_allowed_webhook_hosts_survive_load_and_save() {
    let dir = SettingsDir::new();
    let store = MemoryStore::default();
    let mut doc = serde_json::to_value(AppSettings::default()).unwrap();
    doc["apiServer"]["webhookAllowedHosts"] = json!(["hooks.example.invalid"]);
    fs::write(dir.path(), doc.to_string()).unwrap();

    let loaded = load_from(&dir.path(), &store).unwrap();
    save_to(&dir.path(), &store, &loaded).unwrap();

    let saved: Value = serde_json::from_slice(&fs::read(dir.path()).unwrap()).unwrap();
    assert_eq!(
        saved["apiServer"]["webhookAllowedHosts"],
        json!(["hooks.example.invalid"])
    );
}

#[test]
fn settings_saved_before_the_list_existed_are_read() {
    let dir = SettingsDir::new();
    let mut doc = serde_json::to_value(AppSettings::default()).unwrap();
    doc["apiServer"] = json!({ "enabled": true, "port": 9000, "bearerToken": "" });
    fs::write(dir.path(), doc.to_string()).unwrap();

    let loaded = load_from(&dir.path(), &MemoryStore::default()).unwrap();

    assert!(loaded.api_server.enabled);
    assert_eq!(loaded.api_server.port, 9000);
}

// ---------- Requests ----------

struct FakeHost {
    settings_path: PathBuf,
    store: MemoryStore,
    cancel: JobCancelRegistry,
    runs: AtomicUsize,
    logs: Mutex<Vec<String>>,
}

#[async_trait]
impl ApiHost for FakeHost {
    fn load_settings(&self) -> Result<AppSettings, String> {
        load_from(&self.settings_path, &self.store)
    }

    fn cancel_registry(&self) -> &JobCancelRegistry {
        &self.cancel
    }

    fn log(&self, _job_id: Option<&str>, phase: &str, message: &str) {
        self.logs.lock().unwrap().push(format!("{phase}: {message}"));
    }

    /// Source `done` finishes at once; any other runs until cancelled.
    async fn run_job(&self, run: ApiJobRun) -> Result<ProcessQueueItemOutcome, String> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        if run.source == "done" {
            return Ok(ProcessQueueItemOutcome::Done {
                transcript_path: "done.txt".into(),
                summary: "Saved: done.txt".into(),
            });
        }
        run.cancel.cancelled().await;
        Err(JOB_CANCELLED_MSG.to_string())
    }
}

struct Api {
    _dir: SettingsDir,
    host: Arc<FakeHost>,
    state: Arc<ApiServerState>,
}

impl Api {
    fn allowing(hosts: &[&str]) -> Self {
        let dir = SettingsDir::new();
        let s = AppSettings {
            output_dir: Some(dir.dir.path().join("out").to_string_lossy().into_owned()),
            ..AppSettings::default()
        };
        let mut doc = serde_json::to_value(&s).unwrap();
        doc["apiServer"]["webhookAllowedHosts"] = json!(hosts);
        // Card 46b: `done` and `held` are relative paths in the working folder.
        doc["apiServer"]["allowedFolders"] = json!([std::env::current_dir().unwrap()]);
        fs::write(dir.path(), doc.to_string()).unwrap();
        let host = Arc::new(FakeHost {
            settings_path: dir.path(),
            store: MemoryStore::default(),
            cancel: JobCancelRegistry::default(),
            runs: AtomicUsize::new(0),
            logs: Mutex::default(),
        });
        let state = Arc::new(ApiServerState::new(
            host.clone(),
            Arc::new(ApiJobRegistry::new()),
            TOKEN.to_string(),
        ));
        Self {
            _dir: dir,
            host,
            state,
        }
    }

    async fn post(&self, path: &str, body: Value) -> (StatusCode, String) {
        let request = Request::post(path)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = router(self.state.clone()).oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn submit(&self, source: &str, callback: &str) -> (StatusCode, String) {
        self.post(
            "/v1/jobs",
            json!({ "source": source, "callback": { "url": callback } }),
        )
        .await
    }
}

impl Drop for Api {
    fn drop(&mut self) {
        self.host.cancel.cancel_all();
    }
}

#[tokio::test]
async fn a_callback_outside_the_list_is_refused_and_says_what_to_add() {
    let api = Api::allowing(&[]);
    for (url, host) in [
        ("http://hooks.example.invalid/x", "hooks.example.invalid"),
        ("https://192.0.2.7:8443/x", "192.0.2.7"),
        // User info must not pass for the host.
        ("http://localhost@evil.example.invalid/x", "evil.example.invalid"),
        ("http://localhost.evil.example.invalid/x", "localhost.evil.example.invalid"),
    ] {
        let (status, body) = api.submit("held", url).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{url}: {body}");
        assert!(body.contains(&format!("Add \\\"{host}\\\"")), "{url}: {body}");
        assert!(body.contains("Webhook allowed hosts"), "{body}");
    }
    assert_eq!(api.host.runs.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_callback_that_is_not_http_is_refused() {
    let api = Api::allowing(&["hooks.example.invalid"]);
    for url in ["ftp://hooks.example.invalid/x", "file:///etc/passwd", "not a url"] {
        let (status, body) = api.submit("held", url).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{url}: {body}");
        assert!(body.contains("callback.url"), "{body}");
    }
}

#[tokio::test]
async fn local_addresses_and_listed_hosts_are_accepted() {
    let api = Api::allowing(&["Hooks.Example.Invalid", "", "  192.0.2.7 "]);
    for url in [
        "http://127.0.0.1:9/x",
        "http://localhost:9/x",
        "http://[::1]:9/x",
        "http://hooks.example.invalid/x",
        "https://192.0.2.7/x",
    ] {
        let (status, body) = api.submit("held", url).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{url}: {body}");
    }
}

#[tokio::test]
async fn a_batch_with_a_refused_callback_is_rejected_as_a_whole() {
    let api = Api::allowing(&[]);
    for body in [
        json!({ "items": [{ "source": "held" }],
                "defaults": { "callback": { "url": "http://hooks.example.invalid/x" } } }),
        json!({ "items": [{ "source": "held" },
                          { "source": "held", "callback": { "url": "http://hooks.example.invalid/x" } }] }),
    ] {
        let (status, text) = api.post("/v1/batches", body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
        assert!(text.contains("hooks.example.invalid"), "{text}");
    }
}

#[tokio::test]
async fn a_request_without_a_callback_is_accepted_as_before() {
    let api = Api::allowing(&[]);
    let (status, body) = api.post("/v1/jobs", json!({ "source": "held" })).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
}

#[test]
fn a_token_the_store_did_not_return_is_not_replaced() {
    struct Unreadable;
    impl SecretStore for Unreadable {
        fn get(&self, _slot: SecretSlot) -> Result<Option<String>, String> {
            Err("credential store unavailable".into())
        }
        fn set(&self, _slot: SecretSlot, _value: &str) -> Result<(), String> {
            panic!("nothing may be written");
        }
    }
    let dir = SettingsDir::new();

    let mut loaded = load_from(&dir.path(), &Unreadable).unwrap();

    assert!(loaded.unread_secrets.contains(&SecretSlot::ApiBearerToken));
    assert!(ensure_bearer_token(&mut loaded).is_err());
    assert!(loaded.api_server.bearer_token.is_empty());
}

#[test]
fn a_token_is_generated_once() {
    let mut s = AppSettings::default();
    assert_eq!(ensure_bearer_token(&mut s), Ok(true));
    let first = s.api_server.bearer_token.clone();
    assert_eq!(first.len(), 64);
    assert_eq!(ensure_bearer_token(&mut s), Ok(false));
    assert_eq!(s.api_server.bearer_token, first);
}

/// A local endpoint that counts hits and answers `status`, with `Location` if given.
async fn endpoint(status: StatusCode, location: Option<String>) -> (String, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let seen = hits.clone();
    let app = Router::new().route(
        "/",
        post(move || {
            seen.fetch_add(1, Ordering::SeqCst);
            let location = location.clone();
            async move {
                let mut headers = axum::http::HeaderMap::new();
                if let Some(location) = location {
                    headers.insert(header::LOCATION, location.parse().unwrap());
                }
                (status, headers)
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, hits)
}

#[tokio::test]
async fn a_webhook_redirect_is_not_followed() {
    let (target, target_hits) = endpoint(StatusCode::OK, None).await;
    let (redirect, redirect_hits) =
        endpoint(StatusCode::TEMPORARY_REDIRECT, Some(target)).await;
    let api = Api::allowing(&[]);

    let (status, body) = api.submit("done", &redirect).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let failed = api
            .host
            .logs
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("delivery failed"));
        if failed || target_hits.load(Ordering::SeqCst) > 0 {
            break;
        }
        assert!(Instant::now() < deadline, "no delivery outcome");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(target_hits.load(Ordering::SeqCst), 0, "the redirect was followed");
    assert_eq!(redirect_hits.load(Ordering::SeqCst), 1, "a redirect is not retried");
}
