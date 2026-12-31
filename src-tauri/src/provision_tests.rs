//! Card 219: a REST job downloads what it lacks, then runs. No network and no tool: the fetcher and
//! the process launch are fake, everything lives in a temporary folder. The chain of the last tests
//! is the application's own: HTTP request → router → job → `ApiHost::prepare` → `provision::fetch`.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

use crate::api_job_registry::ApiJobRegistry;
use crate::api_server::{router, ApiHost, ApiJobRun, ApiServerState};
use crate::cancel_registry::JobCancelRegistry;
use crate::components::{
    ArchiveKind, BusyRegistry, ComponentEntry, ComponentError, ComponentManager, Fetch, Launch,
    Manifest,
};
use crate::job::ProcessQueueItemOutcome;
use crate::model_store::{FreeSpace, ModelStore};
use crate::pipeline::JOB_CANCELLED_MSG;
use crate::progress::{JobEvent, ProgressSink, SinkHandle};
use crate::provision::{fetch, wanted, Wanted};
use crate::settings::{AppSettings, TranscriptionMode, WhisperAcceleration};
use crate::whisper_catalog::WhisperModelCatalogEntry;

// ---------- fakes ----------

#[derive(Default)]
struct Net {
    /// url → body.
    files: HashMap<String, Vec<u8>>,
    /// url → how many times it was asked for.
    asked: Mutex<HashMap<String, usize>>,
    /// Urls whose download waits until it is cancelled.
    held: Vec<String>,
    /// A url whose download waits until a permit is given.
    gate: Mutex<Option<(String, Arc<tokio::sync::Semaphore>)>>,
    /// How many downloads are waiting now.
    waiting: AtomicUsize,
}

impl Net {
    fn asked(&self, url: &str) -> usize {
        self.asked.lock().unwrap().get(url).copied().unwrap_or(0)
    }
}

#[derive(Clone, Default)]
struct FakeFetch(Arc<Net>);

#[async_trait]
impl Fetch for FakeFetch {
    async fn download(
        &self,
        url: &str,
        dest: &Path,
        _: u64,
        cancel: &CancellationToken,
    ) -> Result<(), ComponentError> {
        *self.0.asked.lock().unwrap().entry(url.to_string()).or_default() += 1;
        if self.0.held.iter().any(|h| h == url) {
            self.0.waiting.fetch_add(1, Ordering::SeqCst);
            cancel.cancelled().await;
            return Err(ComponentError::Cancelled);
        }
        let gate = self.0.gate.lock().unwrap().clone();
        if let Some((_, gate)) = gate.filter(|(held, _)| held == url) {
            self.0.waiting.fetch_add(1, Ordering::SeqCst);
            tokio::select! {
                _ = cancel.cancelled() => return Err(ComponentError::Cancelled),
                permit = gate.acquire() => permit.unwrap().forget(),
            }
        }
        // Long enough for a second job to come while this one downloads.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let body = self.0.files.get(url).ok_or_else(|| ComponentError::Network("HTTP 404".into()))?;
        std::fs::write(dest, body).map_err(|e| ComponentError::Io(e.to_string()))
    }
}

#[derive(Clone)]
struct Starts;

impl Launch for Starts {
    fn probe(&self, _: &Path, _: &[String], _: &Path, _: Duration) -> Result<(), String> {
        Ok(())
    }
}

struct Plenty;

impl FreeSpace for Plenty {
    fn free_bytes(&self, _: &Path) -> Option<u64> {
        None
    }
}

#[derive(Default)]
struct Messages(Mutex<Vec<String>>);

impl ProgressSink for Messages {
    fn emit(&self, event: JobEvent) {
        if let JobEvent::QueueJobProgress(p) = event {
            self.0.lock().unwrap().push(p.message);
        }
    }
}

// ---------- a machine with nothing on it ----------

const NAMES: [&str; 5] = ["ffmpeg", "yt-dlp", "deno", "whisper-cli", "whisper-cli-vulkan"];
const MODEL_URL: &str = "https://example.invalid/model.bin";

fn url_of(name: &str) -> String {
    format!("https://example.invalid/{name}.zip")
}

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn zip_of(name: &str) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    w.start_file("tool.exe", zip::write::SimpleFileOptions::default()).unwrap();
    w.write_all(name.as_bytes()).unwrap();
    w.finish().unwrap().into_inner()
}

fn entry(name: &str) -> ComponentEntry {
    let bytes = zip_of(name);
    ComponentEntry {
        name: name.to_string(),
        version: "1.0".to_string(),
        url: url_of(name),
        size: bytes.len() as u64,
        sha256: sha(&bytes),
        archive: ArchiveKind::Zip,
        files: vec!["tool.exe".to_string()],
        entry: "tool.exe".to_string(),
        probe_args: vec!["--version".to_string()],
        min_app_version: None,
        bundled_version: None,
        license: None,
        license_file: None,
        source_url: None,
        // Offered on the platform the test runs on.
        platform: crate::components::current_platform().map(str::to_string),
        bundle: None,
        parts: Vec::new(),
    }
}

const MODEL_BYTES: &[u8] = b"a speech model of a few bytes";

fn model() -> &'static WhisperModelCatalogEntry {
    static MODEL: std::sync::OnceLock<WhisperModelCatalogEntry> = std::sync::OnceLock::new();
    MODEL.get_or_init(|| WhisperModelCatalogEntry {
        id: "test-model",
        file_name: "ggml-test.bin",
        url: MODEL_URL,
        size_bytes: MODEL_BYTES.len() as u64,
        sha256_hex: Box::leak(sha(MODEL_BYTES).into_boxed_str()),
        min_memory_mb: 1,
        ..WhisperModelCatalogEntry::EMPTY
    })
}

const VAD_URL: &str = "https://example.invalid/vad.bin";
const VAD_BYTES: &[u8] = b"finds speech";

fn vad() -> &'static WhisperModelCatalogEntry {
    static VAD: std::sync::OnceLock<WhisperModelCatalogEntry> = std::sync::OnceLock::new();
    VAD.get_or_init(|| WhisperModelCatalogEntry {
        id: crate::whisper_catalog::SILERO_VAD_MODEL.id,
        file_name: "ggml-test-vad.bin",
        url: VAD_URL,
        size_bytes: VAD_BYTES.len() as u64,
        sha256_hex: Box::leak(sha(VAD_BYTES).into_boxed_str()),
        min_memory_mb: 1,
        ..WhisperModelCatalogEntry::EMPTY
    })
}

struct Machine {
    dir: tempfile::TempDir,
    net: Arc<Net>,
    manager: ComponentManager<FakeFetch, Starts>,
}

impl Machine {
    fn new() -> Self {
        Self::with(&[], &[])
    }

    /// `broken`: urls that answer 404. `held`: urls that wait until cancelled.
    fn with(broken: &[&str], held: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut files: HashMap<String, Vec<u8>> =
            NAMES.iter().map(|n| (url_of(n), zip_of(n))).collect();
        files.insert(MODEL_URL.to_string(), MODEL_BYTES.to_vec());
        files.insert(VAD_URL.to_string(), VAD_BYTES.to_vec());
        for url in broken {
            files.remove(*url);
        }
        let net = Arc::new(Net {
            files,
            held: held.iter().map(|s| s.to_string()).collect(),
            ..Net::default()
        });
        let manager = ComponentManager::new(
            dir.path().join("data"),
            Manifest { components: NAMES.iter().map(|n| entry(n)).collect() },
            "3.0.0",
            FakeFetch(net.clone()),
            Starts,
            BusyRegistry::default(),
        );
        Self { dir, net, manager }
    }

    fn models_dir(&self) -> PathBuf {
        self.dir.path().join("models")
    }

    fn models(&self) -> ModelStore<FakeFetch, Plenty> {
        ModelStore::new(self.models_dir(), FakeFetch(self.net.clone()), Plenty)
    }

    fn present(&self, name: &str) -> bool {
        self.manager.resolve(name).is_some()
    }

    fn wanted(&self, source: &str, kind: &str, settings: &AppSettings) -> Wanted {
        let mut w = wanted(source, kind, settings, &|n| self.present(n), &self.models_dir());
        // The catalog entries, replaced by ones the fake server holds.
        if w.model.is_some() {
            w.model = (!self.models_dir().join(model().file_name).is_file()).then(model);
        }
        // The real pack is looked for under its own name.
        if w.vad.is_some() {
            w.vad = (!self.models_dir().join(vad().file_name).is_file()).then(vad);
        }
        w
    }

    async fn run(&self, w: &Wanted, sink: &SinkHandle, cancel: &CancellationToken) -> Result<(), String> {
        fetch(w, &self.manager, &self.models(), &|n| self.present(n), sink, "job", cancel).await
    }
}

fn local() -> AppSettings {
    AppSettings {
        transcription_mode: TranscriptionMode::LocalWhisper,
        whisper_model: "base".into(),
        ..AppSettings::default()
    }
}

fn names(w: &Wanted) -> Vec<(&str, bool)> {
    w.components.iter().map(|c| (c.name, c.essential)).collect()
}

fn silent() -> SinkHandle {
    Arc::new(Messages::default())
}

// ---------- what a job lacks ----------

#[test]
fn a_file_on_a_clean_machine_lacks_ffmpeg_whisper_cli_and_the_model() {
    let m = Machine::new();
    let w = m.wanted("C:\\a.mp4", "file", &local());
    assert_eq!(names(&w), [("ffmpeg", true), ("whisper-cli", true)]);
    assert!(w.model.is_some());
}

#[test]
fn a_link_lacks_the_downloader_too() {
    let m = Machine::new();
    let w = m.wanted("https://example.invalid/v", "url", &local());
    assert_eq!(
        names(&w),
        [("ffmpeg", true), ("yt-dlp", true), ("deno", false), ("whisper-cli", true)]
    );
}

#[test]
fn an_online_service_needs_no_speech_parts_and_a_document_needs_nothing() {
    let m = Machine::new();
    let http = AppSettings { transcription_mode: TranscriptionMode::HttpApi, ..local() };
    let w = m.wanted("C:\\a.mp4", "file", &http);
    assert_eq!(names(&w), [("ffmpeg", true)]);
    assert!(w.model.is_none());
    let w = m.wanted("C:\\a.pdf", "file", &local());
    assert!(names(&w).is_empty() && w.model.is_none());
}

#[test]
fn a_path_of_ones_own_is_never_replaced() {
    let m = Machine::new();
    let own = AppSettings {
        ffmpeg_path: Some("X:\\ffmpeg.exe".into()),
        yt_dlp_path: Some("X:\\yt-dlp.exe".into()),
        whisper_cli_path: Some("X:\\whisper-cli.exe".into()),
        yt_dlp_js_runtimes: Some("node".into()),
        whisper_acceleration: WhisperAcceleration::Vulkan,
        ..local()
    };
    assert!(names(&m.wanted("https://example.invalid/v", "url", &own)).is_empty());
}

#[test]
fn the_vulkan_build_is_an_extra_that_is_taken_when_chosen() {
    let m = Machine::new();
    let s = AppSettings { whisper_acceleration: WhisperAcceleration::Vulkan, ..local() };
    let w = m.wanted("C:\\a.mp4", "file", &s);
    assert_eq!(
        names(&w),
        [("ffmpeg", true), ("whisper-cli", true), ("whisper-cli-vulkan", false)]
    );
}

#[test]
fn a_model_that_is_there_is_not_wanted() {
    let m = Machine::new();
    std::fs::create_dir_all(m.models_dir()).unwrap();
    let file = crate::whisper_catalog::catalog_entry("base").unwrap().file_name;
    std::fs::write(m.models_dir().join(file), "x").unwrap();
    assert!(m.wanted("C:\\a.mp4", "file", &local()).model.is_none());
}

#[test]
fn the_speech_finding_pack_is_wanted_without_a_model_too() {
    let m = Machine::new();
    std::fs::create_dir_all(m.models_dir()).unwrap();
    let file = crate::whisper_catalog::catalog_entry("base").unwrap().file_name;
    std::fs::write(m.models_dir().join(file), "x").unwrap();
    let w = m.wanted("C:\\a.mp4", "file", &local());
    assert!(w.model.is_none() && w.vad.is_some());
    let http = AppSettings { transcription_mode: TranscriptionMode::HttpApi, ..local() };
    assert!(m.wanted("C:\\a.mp4", "file", &http).vad.is_none());
}

// ---------- the download ----------

#[tokio::test]
async fn a_job_after_a_cancel_brings_the_pack_that_was_left_out() {
    let m = Machine::with(&[], &[VAD_URL]);
    let w = m.wanted("C:\\a.mp4", "file", &local());
    let (sink, cancel) = (silent(), CancellationToken::new());
    let stop = async {
        while m.net.waiting.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        cancel.cancel();
    };
    let (ended, ()) = tokio::join!(m.run(&w, &sink, &cancel), stop);
    assert_eq!(ended, Err(JOB_CANCELLED_MSG.to_string()));
    assert!(m.models_dir().join("ggml-test.bin").is_file());

    let again = m.wanted("C:\\a.mp4", "file", &local());
    assert!(again.model.is_none() && again.vad.is_some(), "the next job takes the pack alone");
}

#[tokio::test]
async fn a_second_job_waits_for_the_pack_the_first_is_downloading() {
    let m = Machine::new();
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    *m.net.gate.lock().unwrap() = Some((VAD_URL.to_string(), gate.clone()));
    let first = m.wanted("C:\\a.mp4", "file", &local());
    let (sink, cancel) = (silent(), CancellationToken::new());
    let second = async {
        while m.net.waiting.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // The model is there by now, the pack is not.
        let w = m.wanted("C:\\a.mp4", "file", &local());
        let run = m.run(&w, &sink, &cancel);
        tokio::pin!(run);
        let early = tokio::time::timeout(Duration::from_millis(300), &mut run).await;
        assert!(early.is_err(), "the second job ran without the pack");
        gate.add_permits(2);
        run.await
    };
    let (a, b) = tokio::join!(m.run(&first, &sink, &cancel), second);
    assert_eq!((a, b), (Ok(()), Ok(())));
    assert!(m.models_dir().join(vad().file_name).is_file());
    assert_eq!(m.net.asked(VAD_URL), 1);
}

#[tokio::test]
#[cfg_attr(not(any(windows, target_os = "macos")), ignore = "no component builds for this platform")]
async fn what_is_lacking_is_downloaded_and_said() {
    let m = Machine::new();
    let w = m.wanted("C:\\a.mp4", "file", &local());
    let messages = Arc::new(Messages::default());
    let sink: SinkHandle = messages.clone();
    m.run(&w, &sink, &CancellationToken::new()).await.unwrap();
    assert!(m.present("ffmpeg") && m.present("whisper-cli"));
    assert!(m.models_dir().join("ggml-test.bin").is_file());
    let said = messages.0.lock().unwrap().join("\n");
    assert!(said.contains("Downloading whisper-cli"), "{said}");
    assert!(said.contains("test-model"), "{said}");
}

#[tokio::test]
#[cfg_attr(not(any(windows, target_os = "macos")), ignore = "no component builds for this platform")]
async fn two_jobs_at_once_download_each_thing_once() {
    let m = Machine::new();
    let w = m.wanted("C:\\a.mp4", "file", &local());
    let (sink, cancel) = (silent(), CancellationToken::new());
    let (a, b) = tokio::join!(m.run(&w, &sink, &cancel), m.run(&w, &sink, &cancel));
    assert_eq!((a, b), (Ok(()), Ok(())));
    assert_eq!(m.net.asked(&url_of("ffmpeg")), 1);
    assert_eq!(m.net.asked(&url_of("whisper-cli")), 1);
    assert_eq!(m.net.asked(MODEL_URL), 1);
}

#[tokio::test]
#[cfg_attr(not(any(windows, target_os = "macos")), ignore = "no component builds for this platform")]
async fn a_failed_download_names_what_could_not_be_downloaded() {
    let broken = url_of("whisper-cli");
    let m = Machine::with(&[&broken], &[]);
    let w = m.wanted("C:\\a.mp4", "file", &local());
    let e = m.run(&w, &silent(), &CancellationToken::new()).await.unwrap_err();
    assert!(e.contains("Could not download whisper-cli") && e.contains("404"), "{e}");

    let m = Machine::with(&[MODEL_URL], &[]);
    let w = m.wanted("C:\\a.mp4", "file", &local());
    let e = m.run(&w, &silent(), &CancellationToken::new()).await.unwrap_err();
    assert!(e.contains("Could not download the speech model test-model"), "{e}");
}

#[tokio::test]
async fn a_failed_extra_does_not_fail_the_job() {
    let broken = url_of("deno");
    let m = Machine::with(&[&broken], &[]);
    let w = m.wanted("https://example.invalid/v", "url", &local());
    assert_eq!(m.run(&w, &silent(), &CancellationToken::new()).await, Ok(()));
}

#[tokio::test]
#[cfg_attr(not(any(windows, target_os = "macos")), ignore = "no component builds for this platform")]
async fn a_cancel_stops_the_download_and_the_job_that_waits_for_it() {
    let held = url_of("ffmpeg");
    let m = Machine::with(&[], &[&held]);
    let w = m.wanted("C:\\a.mp4", "file", &local());
    let sink = silent();
    let (first, second) = (CancellationToken::new(), CancellationToken::new());
    let cancel_both = async {
        while m.net.waiting.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // The one that only waits for its turn goes first.
        second.cancel();
        tokio::time::sleep(Duration::from_millis(20)).await;
        first.cancel();
    };
    let (a, b, ()) = tokio::time::timeout(
        Duration::from_secs(10),
        async { tokio::join!(m.run(&w, &sink, &first), m.run(&w, &sink, &second), cancel_both) },
    )
    .await
    .expect("a cancel did not reach the download");
    assert_eq!(a, Err(JOB_CANCELLED_MSG.to_string()));
    assert_eq!(b, Err(JOB_CANCELLED_MSG.to_string()));
    assert_eq!(m.net.asked(&held), 1);
}

// ---------- through REST ----------

struct Host {
    machine: Machine,
    cancel: JobCancelRegistry,
    out: String,
    runs: AtomicUsize,
}

#[async_trait]
impl ApiHost for Host {
    fn load_settings(&self) -> Result<AppSettings, String> {
        Ok(AppSettings { output_dir: Some(self.out.clone()), ..local() })
    }

    fn cancel_registry(&self) -> &JobCancelRegistry {
        &self.cancel
    }

    fn log(&self, _: Option<&str>, _: &str, _: &str) {}

    async fn prepare(&self, run: &ApiJobRun) -> Result<(), String> {
        let w = self.machine.wanted(&run.source, &run.source_kind, &run.settings);
        self.machine.run(&w, &run.sink, &run.cancel).await
    }

    async fn run_job(&self, _: ApiJobRun) -> Result<ProcessQueueItemOutcome, String> {
        // The pipeline finds what it needs, or says so.
        if !self.machine.present("whisper-cli") {
            return Err("whisper-cli not found".to_string());
        }
        self.runs.fetch_add(1, Ordering::SeqCst);
        Ok(ProcessQueueItemOutcome::Done { transcript_path: self.out.clone(), summary: String::new() })
    }
}

fn rest(machine: Machine) -> (Arc<Host>, Arc<ApiServerState>, String) {
    let source = machine.dir.path().join("a.mp4");
    std::fs::write(&source, "media").unwrap();
    let host = Arc::new(Host {
        out: machine.dir.path().to_string_lossy().into_owned(),
        machine,
        cancel: JobCancelRegistry::default(),
        runs: AtomicUsize::new(0),
    });
    let state = Arc::new(ApiServerState::new(
        host.clone(),
        Arc::new(ApiJobRegistry::new()),
        "t".to_string(),
    ));
    (host, state, source.to_string_lossy().into_owned())
}

async fn send(state: &Arc<ApiServerState>, request: axum::http::request::Builder, body: Body) -> (StatusCode, Value) {
    let request = request.header(header::AUTHORIZATION, "Bearer t").body(body).unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn submit(state: &Arc<ApiServerState>, source: &str) -> String {
    let request = Request::post("/v1/jobs").header(header::CONTENT_TYPE, "application/json");
    let (status, reply) = send(state, request, Body::from(json!({ "source": source }).to_string())).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{reply}");
    reply["jobId"].as_str().unwrap().to_string()
}

async fn ended(state: &Arc<ApiServerState>, id: &str) -> Value {
    for _ in 0..2_000 {
        let (_, job) = send(state, Request::get(format!("/v1/jobs/{id}")), Body::empty()).await;
        if ["done", "failed", "cancelled"].contains(&job["status"].as_str().unwrap_or_default()) {
            return job;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("job {id} did not end");
}

#[tokio::test]
#[cfg_attr(not(any(windows, target_os = "macos")), ignore = "no component builds for this platform")]
async fn the_first_rest_job_downloads_what_it_lacks_and_runs() {
    let (host, state, source) = rest(Machine::new());
    let (a, b) = (submit(&state, &source).await, submit(&state, &source).await);
    for id in [a, b] {
        let job = ended(&state, &id).await;
        assert_eq!(job["status"], "done", "{job}");
    }
    assert_eq!(host.runs.load(Ordering::SeqCst), 2);
    assert_eq!(host.machine.net.asked(&url_of("whisper-cli")), 1);
}

#[tokio::test]
#[cfg_attr(not(any(windows, target_os = "macos")), ignore = "no component builds for this platform")]
async fn a_rest_job_fails_with_the_reason_of_the_download() {
    let broken = url_of("whisper-cli");
    let (host, state, source) = rest(Machine::with(&[&broken], &[]));
    let id = submit(&state, &source).await;
    let job = ended(&state, &id).await;
    assert_eq!(job["status"], "failed", "{job}");
    let error = job["error"].as_str().unwrap();
    assert!(error.contains("Could not download whisper-cli"), "{error}");
    assert_eq!(host.runs.load(Ordering::SeqCst), 0);
}

#[tokio::test]
#[cfg_attr(not(any(windows, target_os = "macos")), ignore = "no component builds for this platform")]
async fn a_rest_job_can_be_cancelled_while_it_downloads() {
    let held = url_of("ffmpeg");
    let (host, state, source) = rest(Machine::with(&[], &[&held]));
    let id = submit(&state, &source).await;
    for _ in 0..2_000 {
        if host.machine.net.waiting.load(Ordering::SeqCst) > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let (status, reply) =
        send(&state, Request::post(format!("/v1/jobs/{id}/cancel")), Body::empty()).await;
    assert!(status.is_success(), "{status} {reply}");
    let job = ended(&state, &id).await;
    assert_eq!(job["status"], "cancelled", "{job}");
    assert_eq!(host.runs.load(Ordering::SeqCst), 0);
}
