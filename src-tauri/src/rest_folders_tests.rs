//! Card 46, part B: which folders REST may use, the note about a forced WebVTT
//! export, and the webhook secret in the job database.
//!
//! The chain is the application's own: settings file → `load_from`, HTTP request
//! → router → handler → real job registry (with its SQLite file). Everything is
//! in a temporary folder, the credential store is empty and in memory, and the
//! pipeline is fake, so no external tool starts. No request leaves the machine:
//! network paths name a host under `.invalid`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::api_job_registry::ApiJobRegistry;
use crate::api_server::{router, ApiHost, ApiJobRun, ApiServerState};
use crate::cancel_registry::JobCancelRegistry;
use crate::job::ProcessQueueItemOutcome;
use crate::pipeline::JOB_CANCELLED_MSG;
use crate::settings::{load_from, save_to, AppSettings, SecretSlot, SecretStore};

const TOKEN: &str = "card46b-token";
const SECRET: &str = "card46b-webhook-secret-5e0c1f";

struct EmptySecrets;

impl SecretStore for EmptySecrets {
    fn get(&self, _: SecretSlot) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn set(&self, _: SecretSlot, _: &str) -> Result<(), String> {
        Ok(())
    }
}

struct FakeHost {
    settings_path: PathBuf,
    cancel: JobCancelRegistry,
    /// Sources handed to the pipeline.
    runs: Mutex<Vec<String>>,
    /// `transcriptPath` of every finished job.
    transcript: PathBuf,
}

#[async_trait]
impl ApiHost for FakeHost {
    fn load_settings(&self) -> Result<AppSettings, String> {
        load_from(&self.settings_path, &EmptySecrets)
    }

    fn cancel_registry(&self) -> &JobCancelRegistry {
        &self.cancel
    }

    fn log(&self, _: Option<&str>, _: &str, _: &str) {}

    /// A source with `held` in it runs until cancelled; any other is done at once.
    async fn run_job(&self, run: ApiJobRun) -> Result<ProcessQueueItemOutcome, String> {
        self.runs.lock().unwrap().push(run.source.clone());
        if run.source.contains("held") {
            run.cancel.cancelled().await;
            return Err(JOB_CANCELLED_MSG.to_string());
        }
        let transcript_path = self.transcript.to_string_lossy().into_owned();
        Ok(ProcessQueueItemOutcome::Done {
            summary: format!("Saved: {transcript_path}"),
            transcript_path,
        })
    }
}

struct Api {
    dir: tempfile::TempDir,
    host: Arc<FakeHost>,
    registry: Arc<ApiJobRegistry>,
    state: Arc<ApiServerState>,
}

impl Drop for Api {
    fn drop(&mut self) {
        self.host.cancel.cancel_all();
    }
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl Api {
    /// `<root>/out` is the results folder; `allowed` are names of folders under
    /// the root listed in the REST settings.
    fn new(allowed: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for name in ["out", "output", "other", "extra"] {
            fs::create_dir_all(dir.path().join(name)).unwrap();
        }
        let settings = AppSettings {
            output_dir: Some(text(&dir.path().join("out"))),
            ..AppSettings::default()
        };
        let mut doc = serde_json::to_value(&settings).unwrap();
        let allowed: Vec<String> = allowed.iter().map(|n| text(&dir.path().join(n))).collect();
        doc["apiServer"]["allowedFolders"] = json!(allowed);
        let settings_path = dir.path().join("settings.json");
        fs::write(&settings_path, doc.to_string()).unwrap();

        let transcript = dir.path().join("out").join("done.txt");
        fs::write(&transcript, "the words").unwrap();
        let host = Arc::new(FakeHost {
            settings_path,
            cancel: JobCancelRegistry::default(),
            runs: Mutex::default(),
            transcript,
        });
        let registry = Arc::new(ApiJobRegistry::new());
        let state = Arc::new(ApiServerState::new(
            host.clone(),
            registry.clone(),
            TOKEN.to_string(),
        ));
        Self {
            dir,
            host,
            registry,
            state,
        }
    }

    fn path(&self, relative: &str) -> String {
        let mut path = self.dir.path().to_path_buf();
        path.extend(relative.split('/'));
        text(&path)
    }

    /// A file that exists, so that a refusal is about the folder only.
    fn file(&self, relative: &str) -> String {
        let path = self.path(relative);
        fs::create_dir_all(Path::new(&path).parent().unwrap()).unwrap();
        fs::write(&path, "media").unwrap();
        path
    }

    async fn send(&self, request: Request<Body>) -> (StatusCode, String) {
        let response = router(self.state.clone()).oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        let request = Request::post(path)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, body) = self.send(request).await;
        (status, serde_json::from_str(&body).unwrap_or(Value::String(body)))
    }

    async fn get(&self, path: &str) -> (StatusCode, String) {
        let request = Request::get(path)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .body(Body::empty())
            .unwrap();
        self.send(request).await
    }

    async fn submit(&self, body: Value) -> (StatusCode, Value) {
        self.post("/v1/jobs", body).await
    }

    async fn accepted(&self, body: Value) -> Value {
        let (status, reply) = self.submit(body.clone()).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}: {reply}");
        reply
    }

    /// The request is refused with 400 and the message holds every `part`.
    async fn refused(&self, body: Value, parts: &[&str]) {
        let (status, reply) = self.submit(body.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {reply}");
        let message = reply["error"].as_str().unwrap_or_default();
        for part in parts {
            assert!(message.contains(part), "{body}: no {part:?} in {message:?}");
        }
    }

    async fn done(&self, id: &str) -> Value {
        for _ in 0..3_000 {
            let (status, body) = self.get(&format!("/v1/jobs/{id}")).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let job: Value = serde_json::from_str(&body).unwrap();
            if job["status"] == "done" {
                return job;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("job {id} never finished");
    }
}

const HINT: &str = "Settings → REST API → Allowed folders";

// ---------- Folders ----------

#[tokio::test]
async fn an_input_file_outside_the_results_folder_is_refused_and_says_what_to_add() {
    let api = Api::new(&[]);
    let outside = api.file("other/talk.mp3");
    let folder = api.path("other");
    for kind in ["file", "auto"] {
        api.refused(
            json!({ "source": outside, "sourceKind": kind }),
            &["source", &format!("Add \"{folder}\""), HINT],
        )
        .await;
    }
    assert!(api.host.runs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_file_inside_the_results_folder_works_as_before() {
    let api = Api::new(&[]);
    for source in [api.file("out/talk.mp3"), api.file("out/sub/deeper/talk.mp3")] {
        let reply = api.accepted(json!({ "source": source })).await;
        api.done(reply["jobId"].as_str().unwrap()).await;
        assert!(api.host.runs.lock().unwrap().contains(&source));
    }
    // A missing file inside is still the pipeline's business, not a 400.
    api.accepted(json!({ "source": api.path("out/missing.mp3") }))
        .await;
}

#[tokio::test]
async fn an_output_dir_outside_is_refused_and_inside_is_accepted() {
    let api = Api::new(&[]);
    let source = "https://example.invalid/a.mp3";
    let outside = api.path("other/results");
    api.refused(
        json!({ "source": source, "options": { "outputDir": outside } }),
        &["options.outputDir", &format!("Add \"{outside}\""), HINT],
    )
    .await;
    api.refused(
        json!({ "source": source, "options": { "outputDir": api.path("") } }),
        &["options.outputDir"],
    )
    .await;
    for inside in [api.path("out"), api.path("out/new/not-yet-there")] {
        api.accepted(json!({ "source": source, "options": { "outputDir": inside } }))
            .await;
    }
}

#[tokio::test]
async fn a_listed_folder_is_allowed_for_both_besides_the_results_folder() {
    let api = Api::new(&["extra"]);
    api.accepted(json!({ "source": api.file("extra/a.mp3"),
        "options": { "outputDir": api.path("extra/results") } }))
        .await;
    api.accepted(json!({ "source": api.file("out/b.mp3") })).await;
    api.refused(json!({ "source": api.file("other/c.mp3") }), &[HINT])
        .await;
}

#[tokio::test]
async fn parent_segments_and_look_alike_prefixes_do_not_pass() {
    let api = Api::new(&[]);
    api.file("other/secret.mp3");
    api.file("output/secret.mp3");
    let sep = std::path::MAIN_SEPARATOR;
    let climbing = format!("{}{sep}..{sep}other{sep}secret.mp3", api.path("out"));
    for source in [climbing.clone(), api.path("output/secret.mp3")] {
        api.refused(json!({ "source": source }), &["source"]).await;
    }
    for dir in [
        format!("{}{sep}..{sep}other", api.path("out")),
        api.path("output"),
    ] {
        api.refused(
            json!({ "source": "https://example.invalid/a", "options": { "outputDir": dir } }),
            &["options.outputDir"],
        )
        .await;
    }
}

#[tokio::test]
async fn a_relative_path_is_judged_where_it_would_be_opened() {
    let api = Api::new(&[]);
    api.refused(json!({ "source": "talk.mp3" }), &["source", HINT])
        .await;
}

/// The same file asked for as a link (`url`) is still read from disk by the
/// document and image path; a `file` source that looks like a link is opened as
/// a path.
#[tokio::test]
async fn the_source_kind_does_not_open_a_way_around() {
    let api = Api::new(&[]);
    let document = api.file("other/secret.pdf");
    api.refused(
        json!({ "source": document, "sourceKind": "url" }),
        &["source", HINT],
    )
    .await;
    for source in [
        "https://../../secret.pdf".to_string(),
        "https://x/..\\..\\secret.docx".to_string(),
        format!("file:///{}", api.path("other/secret.mp3").replace('\\', "/")),
    ] {
        for kind in ["file", "url", "auto"] {
            if kind != "file" && source.ends_with(".mp3") {
                continue;
            }
            api.refused(json!({ "source": source, "sourceKind": kind }), &["source"])
                .await;
        }
    }
    // Ordinary links are not paths.
    api.accepted(json!({ "source": "https://example.invalid/page.pdf?x=1" }))
        .await;
    api.accepted(json!({ "source": "https://example.invalid/a", "sourceKind": "file" }))
        .await;
}

#[cfg(windows)]
fn link_folder(link: &str, target: &str) {
    // A junction needs no special rights, unlike a symbolic link.
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J", link, target])
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "mklink /J {link} {target}");
}

#[cfg(unix)]
fn link_folder(link: &str, target: &str) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[tokio::test]
async fn a_link_inside_an_allowed_folder_does_not_lead_out() {
    let api = Api::new(&[]);
    api.file("other/secret.mp3");
    link_folder(&api.path("out/door"), &api.path("other"));
    api.refused(
        json!({ "source": api.path("out/door/secret.mp3") }),
        &["source", HINT],
    )
    .await;
    for dir in [api.path("out/door"), api.path("out/door/new")] {
        api.refused(
            json!({ "source": "https://example.invalid/a", "options": { "outputDir": dir } }),
            &["options.outputDir"],
        )
        .await;
    }
    // A link whose target is gone would still be followed when written to.
    link_folder(&api.path("out/dangling"), &api.path("extra"));
    fs::remove_dir(api.path("extra")).unwrap();
    api.refused(
        json!({ "source": "https://example.invalid/a",
            "options": { "outputDir": api.path("out/dangling/new") } }),
        &["options.outputDir"],
    )
    .await;
}

#[tokio::test]
async fn a_link_that_stays_inside_or_a_linked_allowed_folder_works() {
    let api = Api::new(&["extra/alias"]);
    api.file("out/real/talk.mp3");
    link_folder(&api.path("out/shortcut"), &api.path("out/real"));
    api.accepted(json!({ "source": api.path("out/shortcut/talk.mp3") }))
        .await;

    api.file("other/talk.mp3");
    link_folder(&api.path("extra/alias"), &api.path("other"));
    for source in [api.path("extra/alias/talk.mp3"), api.path("other/talk.mp3")] {
        api.accepted(json!({ "source": source })).await;
    }
}

#[cfg(windows)]
#[tokio::test]
async fn windows_spellings_of_a_path() {
    let api = Api::new(&[]);
    let inside = api.file("out/talk.mp3");
    let outside = api.file("other/talk.mp3");
    for source in [
        inside.to_uppercase(),
        inside.replace('\\', "/"),
        format!("\\\\?\\{inside}"),
    ] {
        api.accepted(json!({ "source": source })).await;
    }
    for source in [
        format!("\\\\?\\{outside}"),
        format!("\\\\.\\{inside}"),
        format!("\\\\?\\GLOBALROOT\\{inside}"),
        "\\\\v2t-test.invalid\\share\\talk.mp3".to_string(),
        "//v2t-test.invalid/share/talk.mp3".to_string(),
        "\\\\?\\UNC\\v2t-test.invalid\\share\\talk.mp3".to_string(),
        format!("{inside}:stream"),
        format!("{}\\.. \\other\\talk.mp3", api.path("out")),
        format!("{}\\talk.mp3.", api.path("out")),
    ] {
        api.refused(json!({ "source": source }), &["source"]).await;
    }
    api.refused(
        json!({ "source": "https://example.invalid/a",
            "options": { "outputDir": "\\\\v2t-test.invalid\\share" } }),
        &["options.outputDir"],
    )
    .await;
}

/// What yt-dlp would do with a path given as a link is its business; REST does
/// not hand it one from outside.
#[tokio::test]
async fn a_path_given_as_a_link_is_checked_like_a_path() {
    let api = Api::new(&[]);
    let mut sources = vec![api.file("other/secret.mp4")];
    if cfg!(windows) {
        sources.push("\\\\v2t-test.invalid\\share\\secret.mp4".to_string());
    }
    for source in sources {
        api.refused(json!({ "source": source, "sourceKind": "url" }), &["source"])
            .await;
    }
    // Links without a scheme stay links.
    api.accepted(json!({ "source": "youtu.be/abc", "sourceKind": "url" }))
        .await;
}

/// NTFS keeps `Kits` and the Kelvin-sign `Kits` apart; Unicode lowercasing does
/// not.
#[cfg(windows)]
#[tokio::test]
async fn a_look_alike_folder_name_is_another_folder() {
    let api = Api::new(&["extra/Kits"]);
    api.file("extra/Kits/a.mp3");
    api.accepted(json!({ "source": api.path("extra/kits/a.mp3") }))
        .await;
    let look_alike = api.file("extra/\u{212A}its/secret.mp3");
    api.refused(json!({ "source": look_alike }), &[HINT]).await;
}

#[tokio::test]
async fn a_relative_path_is_not_offered_as_a_folder_to_add() {
    let api = Api::new(&[]);
    let (status, reply) = api.submit(json!({ "source": "talk.mp3" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{reply}");
    let message = reply["error"].as_str().unwrap();
    assert!(!message.contains("Add \"talk.mp3\""), "{message}");
    assert!(message.contains("full path"), "{message}");
}

#[tokio::test]
async fn one_forbidden_item_refuses_the_whole_batch() {
    let api = Api::new(&[]);
    let (status, reply) = api
        .post(
            "/v1/batches",
            json!({ "items": [
                { "source": api.file("out/a.mp3") },
                { "source": api.file("other/b.mp3") },
            ] }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{reply}");
    assert!(reply["error"].as_str().unwrap().contains(HINT), "{reply}");
    assert!(api.host.runs.lock().unwrap().is_empty());
}

#[test]
fn the_folder_list_survives_load_and_save_and_old_settings_are_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut doc = serde_json::to_value(AppSettings::default()).unwrap();
    doc["apiServer"] = json!({ "enabled": true, "port": 9000, "bearerToken": "" });
    fs::write(&path, doc.to_string()).unwrap();
    let old = load_from(&path, &EmptySecrets).unwrap();
    assert_eq!(old.api_server.port, 9000);
    let saved = serde_json::to_value(&old).unwrap();
    assert_eq!(saved["apiServer"]["allowedFolders"], json!([]));

    doc["apiServer"]["allowedFolders"] = json!(["D:/media"]);
    fs::write(&path, doc.to_string()).unwrap();
    let loaded = load_from(&path, &EmptySecrets).unwrap();
    save_to(&path, &EmptySecrets, &loaded).unwrap();
    let written: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(written["apiServer"]["allowedFolders"], json!(["D:/media"]));
}

// ---------- The note about WebVTT ----------

#[tokio::test]
async fn the_answer_says_that_speaker_labels_turned_webvtt_on() {
    let api = Api::new(&[]);
    let source = "https://example.invalid/held";
    let reply = api
        .accepted(json!({ "source": source,
            "options": { "labelSpeakers": true, "exportWebVtt": false } }))
        .await;
    assert_eq!(reply["status"], "queued");
    assert!(reply["location"].is_string() && reply["jobId"].is_string());
    let notes = reply["notes"].as_array().expect("notes");
    assert_eq!(notes.len(), 1);
    assert!(notes[0].as_str().unwrap().contains("WebVTT"), "{reply}");
    assert!(notes[0].as_str().unwrap().contains("labelSpeakers"), "{reply}");

    for options in [json!({}), json!({ "labelSpeakers": false })] {
        let reply = api
            .accepted(json!({ "source": source, "options": options }))
            .await;
        assert!(reply.get("notes").is_none(), "{reply}");
    }

    let (status, reply) = api
        .post(
            "/v1/batches",
            json!({ "items": [
                { "source": source, "options": { "labelSpeakers": false } },
                { "source": source },
            ], "defaults": { "options": { "labelSpeakers": true } } }),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{reply}");
    let notes = reply["notes"].as_array().expect("notes");
    assert_eq!(notes.len(), 1, "{reply}");
    assert!(notes[0].as_str().unwrap().starts_with("Item 2:"), "{reply}");
}

// ---------- The list of result files ----------

#[tokio::test]
async fn a_done_job_lists_its_files_also_after_a_restart_and_the_text_is_unchanged() {
    let api = Api::new(&[]);
    let db = api.dir.path().join("api.db");
    api.registry.init_db(&db).unwrap();
    let reply = api
        .accepted(json!({ "source": "https://example.invalid/a" }))
        .await;
    let id = reply["jobId"].as_str().unwrap();
    let job = api.done(id).await;
    let transcript = text(&api.host.transcript);
    assert_eq!(job["transcriptPath"], transcript);
    let files = job["files"].as_array().expect("files");
    assert_eq!(files.len(), 1, "{job}");
    assert_eq!(files[0]["kind"], "text");

    let (status, body) = api.get(&format!("/v1/jobs/{id}/transcript")).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "the words"));
    let (status, body) = api
        .get(&format!("/v1/jobs/{id}/transcript?format=json"))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body: Value = serde_json::from_str(&body).expect("JSON");
    assert_eq!(body["text"], "the words");
    assert_eq!(body["transcriptPath"], transcript);
    assert_eq!(body["files"], job["files"]);

    let restarted = ApiJobRegistry::new();
    restarted.init_db(&db).unwrap();
    let stored = serde_json::to_value(restarted.get(id).unwrap()).unwrap();
    assert_eq!(stored["files"], job["files"]);
}

// ---------- The webhook secret ----------

/// The database file and its journals.
fn database_bytes(db: &Path) -> Vec<u8> {
    let mut all = Vec::new();
    for suffix in ["", "-wal", "-journal"] {
        let mut name = db.as_os_str().to_os_string();
        name.push(suffix);
        all.extend(fs::read(PathBuf::from(name)).unwrap_or_default());
    }
    all
}

fn holds(bytes: &[u8], needle: &str) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[tokio::test]
async fn the_webhook_secret_is_never_written_to_the_database() {
    let api = Api::new(&[]);
    let db = api.dir.path().join("api.db");
    api.registry.init_db(&db).unwrap();
    let reply = api
        .accepted(json!({ "source": "https://example.invalid/held",
            "callback": { "url": "http://127.0.0.1:9/hook", "secret": SECRET } }))
        .await;
    let id = reply["jobId"].as_str().unwrap();

    let bytes = database_bytes(&db);
    assert!(holds(&bytes, "http://127.0.0.1:9/hook"), "the job is not stored");
    assert!(!holds(&bytes, SECRET), "the secret is in the database");
    let job = api.registry.get(id).unwrap();
    assert_eq!(job.callback.unwrap().url, "http://127.0.0.1:9/hook");
}

#[test]
fn secrets_stored_by_earlier_versions_are_removed_on_open() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("api.db");
    ApiJobRegistry::new().init_db(&db).unwrap();
    let url = "http://127.0.0.1:9/old-hook";
    {
        let conn = Connection::open(&db).unwrap();
        for (id, status, callback) in [
            ("old-done", "done", json!({ "url": url, "secret": SECRET }).to_string()),
            ("old-run", "running", json!({ "url": url, "secret": SECRET }).to_string()),
            ("old-broken", "failed", format!("{{\"secret\":\"{SECRET}")),
        ] {
            conn.execute(
                "INSERT INTO api_jobs (id, status, created_at, updated_at, source,
                     source_kind, callback_json)
                 VALUES (?1, ?2, '2026-11-01T00:00:00Z', '2026-11-01T00:00:00Z',
                     'https://example.invalid/a', 'url', ?3)",
                params![id, status, callback],
            )
            .unwrap();
        }
    }
    assert!(holds(&database_bytes(&db), SECRET));

    let registry = ApiJobRegistry::new();
    registry.init_db(&db).unwrap();

    let bytes = database_bytes(&db);
    assert!(!holds(&bytes, SECRET), "an old secret is still on disk");
    for id in ["old-done", "old-run"] {
        let callback = registry.get(id).unwrap().callback.expect("callback");
        assert_eq!(callback.url, url);
        assert_eq!(callback.secret, None);
    }
    assert!(registry.get("old-broken").is_some());
}
