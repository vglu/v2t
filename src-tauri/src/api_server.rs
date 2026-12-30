//! REST API server (M2 wave).
//!
//! Binds **only** to `127.0.0.1:<port>` per the project decision — never on
//! `0.0.0.0`, never on a public interface. Auth is a single static bearer token
//! from `AppSettings.api_server.bearer_token`.
//!
//! Endpoints:
//! - `GET  /v1/health`                — liveness, no auth
//! - `POST /v1/jobs`                  — submit a single job (JSON body;
//!   `options.exportWebVtt` / `options.labelSpeakers` override Settings)
//! - `GET  /v1/jobs`                  — every job, oldest first
//! - `GET  /v1/jobs/{id}`             — job state
//! - `GET  /v1/jobs/{id}/transcript`  — transcript text (when done)
//! - `POST /v1/jobs/{id}/cancel`      — cooperative cancel

use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::{
    extract::{Path, RawQuery, State},
    http::{header, HeaderMap, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use chrono::Utc;
use futures_util::stream::Stream;
use futures_util::StreamExt;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use utoipa::{Modify, OpenApi, ToSchema};
use uuid::Uuid;

/// Maximum jobs running concurrently (API + batch combined). M2/M3 hardcoded;
/// can be made configurable later if needed.
const API_MAX_CONCURRENT_JOBS: usize = 2;
/// Max items per batch — guards against runaway clients.
const API_MAX_BATCH_SIZE: usize = 1000;

use tauri::Manager;

use crate::api_folders::{check_output_dir, check_source};
use crate::api_job_registry::{
    ApiBatchSnapshot, ApiJob, ApiJobCallback, ApiJobEvent, ApiJobProgress, ApiJobReason,
    ApiJobRegistry, ApiJobSink, ApiJobStatus, ApiResultFile,
};
use crate::cancel_registry::JobCancelRegistry;
use crate::effective_settings::apply_rest_output_options;
use crate::job::{self, ProcessQueueItemOutcome};
use crate::pipeline;
use crate::progress::{reason_log_line, ResultFileKind, SinkHandle};
use crate::session_log;
use crate::settings::{self, AppSettings, SecretSlot, TranscriptionMode};
use crate::webhook::{self, WebhookTarget};
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa_swagger_ui::SwaggerUi;

#[derive(Clone)]
pub struct ApiServerState {
    pub host: Arc<dyn ApiHost>,
    pub job_registry: Arc<ApiJobRegistry>,
    pub bearer_token: String,
    pub concurrency: Arc<Semaphore>,
    shutdown: CancellationToken,
}

impl ApiServerState {
    /// State of one server run. Supervisors share job slots across runs.
    pub fn new(
        host: Arc<dyn ApiHost>,
        job_registry: Arc<ApiJobRegistry>,
        bearer_token: String,
    ) -> Self {
        Self {
            host,
            job_registry,
            bearer_token,
            concurrency: Arc::new(Semaphore::new(API_MAX_CONCURRENT_JOBS)),
            shutdown: CancellationToken::new(),
        }
    }
}

// ---------- Host: what the server needs from the application ----------

/// One job handed to the pipeline.
pub struct ApiJobRun {
    pub sink: SinkHandle,
    pub job_id: String,
    pub job_index: u32,
    pub source: String,
    pub source_kind: String,
    pub display_label: String,
    pub settings: AppSettings,
    pub cancel: CancellationToken,
}

/// The parts of the running application used by the REST handlers. The server
/// runs on [`TauriApiHost`]; tests substitute temporary settings and a fake
/// pipeline, so they never reach the user's data or start external tools.
#[async_trait]
pub trait ApiHost: Send + Sync + 'static {
    fn load_settings(&self) -> Result<AppSettings, String>;
    /// Cancel tokens, shared with the interface.
    fn cancel_registry(&self) -> &JobCancelRegistry;
    /// Session log.
    fn log(&self, job_id: Option<&str>, phase: &str, message: &str);
    /// Card 219: brings what the job lacks, before it is run. An error fails the job.
    async fn prepare(&self, _run: &ApiJobRun) -> Result<(), String> {
        Ok(())
    }
    async fn run_job(&self, run: ApiJobRun) -> Result<ProcessQueueItemOutcome, String>;
}

struct TauriApiHost {
    app: tauri::AppHandle,
}

#[async_trait]
impl ApiHost for TauriApiHost {
    fn load_settings(&self) -> Result<AppSettings, String> {
        settings::load(&self.app)
    }

    fn cancel_registry(&self) -> &JobCancelRegistry {
        self.app.state::<JobCancelRegistry>().inner()
    }

    fn log(&self, job_id: Option<&str>, phase: &str, message: &str) {
        session_log::try_append(&self.app, job_id, phase, message);
    }

    async fn prepare(&self, run: &ApiJobRun) -> Result<(), String> {
        let settings = &run.settings;
        let components = crate::components_commands::manager(
            &self.app,
            self.app.state::<crate::components::BusyRegistry>().inner(),
        )
        .map_err(|e| e.message)?;
        let models_dir = crate::model_download::resolve_models_dir(
            &self.app,
            settings.whisper_models_dir.as_deref(),
        )?;
        // The same search the pipeline makes.
        let present = |name: &str| match name {
            "ffmpeg" => crate::deps::resolve_tool_path(settings.ffmpeg_path.as_deref(), name).is_some(),
            "yt-dlp" => crate::deps::resolve_tool_path(settings.yt_dlp_path.as_deref(), name).is_some(),
            "whisper-cli" => crate::deps::resolve_whisper_cli_path_for(
                settings.whisper_cli_path.as_deref(),
                settings.whisper_acceleration,
            )
            .is_some(),
            _ => crate::components::pipeline_tool(name).is_some(),
        };
        let wanted =
            crate::provision::wanted(&run.source, &run.source_kind, settings, &present, &models_dir);
        let models = crate::model_store::ModelStore::new(
            models_dir,
            crate::components::HttpFetch::for_models(),
            crate::model_store::OsFreeSpace,
        );
        crate::provision::fetch(
            &wanted,
            &components,
            &models,
            &present,
            &run.sink,
            &run.job_id,
            &run.cancel,
        )
        .await
    }

    async fn run_job(&self, run: ApiJobRun) -> Result<ProcessQueueItemOutcome, String> {
        let gate = self.app.state::<crate::net_pacing::HostGate>();
        let pacing_cfg = crate::net_pacing::PacingConfig::from_settings(&run.settings);
        let ffmpeg_override = run.settings.ffmpeg_path.clone();
        let yt_dlp_override = run.settings.yt_dlp_path.clone();
        job::run_process_queue_item(
            self.app.clone(),
            run.sink,
            run.job_id,
            run.job_index,
            run.source,
            run.source_kind,
            run.display_label,
            run.settings,
            ffmpeg_override,
            yt_dlp_override,
            run.cancel,
            Some(&gate),
            Some(&pacing_cfg),
        )
        .await
    }
}

/// Build the axum router. Public so tests can drive it without binding a real socket.
pub fn router(state: Arc<ApiServerState>) -> Router {
    let api_routes = Router::new()
        .route("/v1/health", get(health))
        .route("/v1/jobs", get(list_jobs).post(submit_job))
        .route("/v1/jobs/:id", get(get_job))
        .route("/v1/jobs/:id/transcript", get(get_transcript))
        .route("/v1/jobs/:id/cancel", post(cancel_job))
        .route("/v1/jobs/:id/events", get(job_events_sse))
        .route("/v1/batches", post(submit_batch))
        .route("/v1/batches/:id", get(get_batch))
        .with_state(state);

    // Swagger UI is intentionally unauthenticated — discovery only. The OpenAPI
    // spec holds no user data. The bearer token is still required for any actual API call.
    Router::new()
        .merge(SwaggerUi::new("/v1/docs").url("/v1/openapi.json", ApiDoc::openapi()))
        .merge(api_routes)
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "v2t REST API",
        description = "Local REST API for v2t. Binds only to 127.0.0.1 while the desktop app is running.",
    ),
    paths(
        health,
        submit_job,
        list_jobs,
        get_job,
        get_transcript,
        cancel_job,
        job_events_sse,
        submit_batch,
        get_batch,
    ),
    components(schemas(
        HealthResponse,
        ApiErrorBody,
        SubmitJobRequest,
        SubmitJobOptions,
        SubmitJobCallback,
        SubmitJobResponse,
        JobListResponse,
        SubmitBatchRequest,
        BatchDefaults,
        SubmitBatchResponse,
        ApiJob,
        ApiJobStatus,
        ApiJobProgress,
        ApiJobCallback,
        ApiJobEvent,
        ApiBatchSnapshot,
        ApiResultFile,
        ApiJobReason,
        ResultFileKind,
        TranscriptResponse,
        TranscriptionMode,
    )),
    modifiers(&BearerAuthAddon),
    tags(
        (name = "system", description = "Server liveness & metadata"),
        (name = "jobs", description = "Single-job lifecycle"),
        (name = "batches", description = "Bulk job submission"),
    ),
)]
pub struct ApiDoc;

struct BearerAuthAddon;

impl Modify for BearerAuthAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi
            .components
            .as_mut()
            .expect("utoipa always builds components when schemas are declared");
        components.add_security_scheme(
            "bearer",
            SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()),
        );
    }
}

// ---------- Supervisor ----------

/// Owns the long-lived API job registry (persists across enable/disable cycles)
/// and the task handle of the running `axum::serve` future. `apply_settings`
/// reads the current `AppSettings` and reconciles the running state with it.
pub struct ApiServerSupervisor {
    job_registry: Arc<ApiJobRegistry>,
    concurrency: Arc<Semaphore>,
    task: Mutex<Option<(tauri::async_runtime::JoinHandle<()>, CancellationToken)>>,
    last_port: Mutex<Option<u16>>,
}

impl ApiServerSupervisor {
    pub fn new() -> Self {
        Self {
            job_registry: Arc::new(ApiJobRegistry::new()),
            concurrency: Arc::new(Semaphore::new(API_MAX_CONCURRENT_JOBS)),
            task: Mutex::new(None),
            last_port: Mutex::new(None),
        }
    }

    /// `(running, port_if_running)`. Running means the task is alive (axum is bound).
    /// In practice the task only exits on `stop()` or on a fatal serve error.
    pub fn status(&self) -> (bool, Option<u16>) {
        let port = self.last_port.lock().ok().and_then(|g| *g);
        let running = self.task.lock().ok().is_some_and(|g| g.is_some()) && port.is_some();
        (running, port)
    }

    pub fn stop(&self) {
        if let Ok(mut g) = self.task.lock() {
            if let Some((h, shutdown)) = g.take() {
                shutdown.cancel();
                h.abort();
            }
        }
        if let Ok(mut g) = self.last_port.lock() {
            *g = None;
        }
    }

    /// Card 220: the window asks for the jobs and is told of each change.
    pub fn jobs(&self) -> &ApiJobRegistry {
        &self.job_registry
    }

    pub(crate) fn state_for(&self, host: Arc<dyn ApiHost>, bearer_token: String) -> ApiServerState {
        let mut state = ApiServerState::new(host, self.job_registry.clone(), bearer_token);
        state.concurrency = self.concurrency.clone();
        state
    }

    /// Open the SQLite persistence DB and restore jobs/batches into memory.
    /// Best-effort — failure leaves the registry in pure in-memory mode.
    pub fn init_persistence(&self, app: &tauri::AppHandle) {
        let dir = match app.path().app_data_dir() {
            Ok(d) => d,
            Err(e) => {
                session_log::try_append(
                    app,
                    None,
                    "api-server",
                    &format!("db init skipped (no app_data_dir): {e}"),
                );
                return;
            }
        };
        let _ = std::fs::create_dir_all(&dir);
        let db_path = dir.join("v2t-api.db");
        if let Err(e) = self.job_registry.init_db(&db_path) {
            session_log::try_append(app, None, "api-server", &format!("db init failed: {e}"));
        }
    }

    /// Read current settings from disk and reconcile the server with them.
    /// Generates a bearer token on first enable and persists it back.
    pub fn apply_settings(&self, app: &tauri::AppHandle) -> Result<(), String> {
        self.stop();
        let mut s = settings::load(app)?;
        if !s.api_server.enabled {
            return Ok(());
        }
        if ensure_bearer_token(&mut s)? {
            settings::save(app, &s)?;
            session_log::try_append(
                app,
                None,
                "api-server",
                "generated bearer token on first enable",
            );
        }
        let port = s.api_server.port;
        let state = Arc::new(self.state_for(
            Arc::new(TauriApiHost { app: app.clone() }),
            s.api_server.bearer_token.clone(),
        ));
        let shutdown = state.shutdown.clone();

        // Bind synchronously *here* so a busy port (or any bind failure) surfaces
        // immediately to the caller (`api_server_apply` → UI) instead of dying
        // silently inside the spawned task. Status is then truthful: we only mark
        // the server "running" after a successful bind.
        let addr = format!("127.0.0.1:{port}");
        let std_listener = std::net::TcpListener::bind(&addr)
            .map_err(|e| format!("bind {addr}: {e} (is the port already in use?)"))?;
        std_listener
            .set_nonblocking(true)
            .map_err(|e| format!("set_nonblocking: {e}"))?;
        session_log::try_append(
            app,
            None,
            "api-server",
            &format!("listening on http://{addr}"),
        );

        let app_for_log = app.clone();
        let handle = tauri::async_runtime::spawn(async move {
            let listener = match tokio::net::TcpListener::from_std(std_listener) {
                Ok(l) => l,
                Err(e) => {
                    session_log::try_append(
                        &app_for_log,
                        None,
                        "api-server",
                        &format!("failed to adopt listener: {e}"),
                    );
                    return;
                }
            };
            if let Err(e) = serve(state, listener).await {
                session_log::try_append(&app_for_log, None, "api-server", &format!("stopped: {e}"));
            }
        });
        if let Ok(mut g) = self.task.lock() {
            *g = Some((handle, shutdown));
        }
        if let Ok(mut g) = self.last_port.lock() {
            *g = Some(port);
        }
        Ok(())
    }
}

impl Default for ApiServerSupervisor {
    fn default() -> Self {
        Self::new()
    }
}

/// Give `s` a token if it has none; `true` when one was generated and must be
/// saved. A token the credential store failed to return still exists there, so
/// it is not replaced.
pub(crate) fn ensure_bearer_token(s: &mut AppSettings) -> Result<bool, String> {
    if !s.api_server.bearer_token.trim().is_empty() {
        return Ok(false);
    }
    if s.unread_secrets.contains(&SecretSlot::ApiBearerToken) {
        return Err(
            "The REST API token could not be read from the system credential store; \
             the server was not started."
                .to_string(),
        );
    }
    s.api_server.bearer_token = generate_bearer_token();
    Ok(true)
}

pub(crate) fn generate_bearer_token() -> String {
    let mut buf = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

/// Serve on an already-bound listener. Returns only on shutdown / fatal error.
pub async fn serve(
    state: Arc<ApiServerState>,
    listener: tokio::net::TcpListener,
) -> Result<(), String> {
    let _shutdown_guard = state.shutdown.clone().drop_guard();
    let router = router(state);
    axum::serve(listener, router)
        .await
        .map_err(|e| format!("axum serve: {e}"))
}

// ---------- Request/response DTOs ----------

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SubmitJobRequest {
    /// URL or absolute local file path. Required.
    source: String,
    /// `url` | `file` | `auto` (default).
    #[serde(default)]
    source_kind: Option<String>,
    /// Human-readable label used in output template (`{title}` etc.). Defaults
    /// to the source when omitted.
    #[serde(default)]
    display_label: Option<String>,
    #[serde(default)]
    options: SubmitJobOptions,
    #[serde(default)]
    callback: Option<SubmitJobCallback>,
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SubmitJobOptions {
    language: Option<String>,
    /// Override `outputDir` for this job only. Falls back to settings when omitted.
    output_dir: Option<String>,
    /// `httpApi` | `localWhisper`. `browserWhisper` is rejected — it requires a webview.
    transcription_mode: Option<TranscriptionMode>,
    whisper_model: Option<String>,
    /// Override Settings → Export WebVTT for this job. Omitted → keep app settings.
    /// Explicit rename: serde camelCase would emit `exportWebvtt`, UI/API use `exportWebVtt`.
    #[serde(default, rename = "exportWebVtt")]
    export_webvtt: Option<bool>,
    /// Override Settings → Label speakers (Person 1 / Person 2). Requires Local Whisper +
    /// tinydiarize model. When set to `true`, also enables WebVTT export for the job.
    #[serde(default)]
    label_speakers: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SubmitJobCallback {
    /// http(s) URL on localhost, 127.0.0.1, ::1 or a host listed in Settings.
    url: String,
    secret: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SubmitJobResponse {
    job_id: String,
    status: ApiJobStatus,
    /// Relative URL the caller can poll.
    location: String,
    /// What the server changed in the request.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    notes: Vec<String>,
}

/// Said when `labelSpeakers: true` turned the WebVTT export on.
const WEBVTT_NOTE: &str =
    "WebVTT export is on because speaker labels are on (labelSpeakers=true).";

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HealthResponse {
    ok: bool,
    version: &'static str,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct ApiErrorBody {
    error: String,
}

// ---------- Handlers ----------

#[utoipa::path(
    get,
    path = "/v1/health",
    tag = "system",
    responses(
        (status = 200, body = HealthResponse, description = "Server is up"),
    )
)]
async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        ok: true,
        version: env!("CARGO_PKG_VERSION"),
    })
}

fn check_auth(state: &ApiServerState, headers: &HeaderMap) -> Result<(), Response> {
    if state.shutdown.is_cancelled() {
        return Err(error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "API server stopped",
        ));
    }
    let want = state.bearer_token.trim();
    if want.is_empty() {
        return Err(error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "API server token is not set (configure in Settings)",
        ));
    }
    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let got = auth.strip_prefix("Bearer ").unwrap_or("").trim();
    // Constant time; hashing first keeps the token's length out of the timing too.
    let matches: bool = Sha256::digest(got.as_bytes())
        .ct_eq(&Sha256::digest(want.as_bytes()))
        .into();
    if !matches {
        return Err(error_response(
            StatusCode::UNAUTHORIZED,
            "Missing or invalid Authorization: Bearer <token>",
        ));
    }
    Ok(())
}

fn error_response(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(ApiErrorBody { error: msg.into() })).into_response()
}

#[utoipa::path(
    post,
    path = "/v1/jobs",
    tag = "jobs",
    request_body = SubmitJobRequest,
    responses(
        (status = 202, body = SubmitJobResponse, description = "Job accepted"),
        (status = 400, body = ApiErrorBody, description = "Bad request"),
        (status = 401, body = ApiErrorBody, description = "Missing/invalid bearer token"),
    ),
    security(("bearer" = []))
)]
async fn submit_job(
    State(state): State<Arc<ApiServerState>>,
    headers: HeaderMap,
    Json(req): Json<SubmitJobRequest>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }

    let prepared = match prepare_job(&state, &req, None) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let job_id = prepared.job_id.clone();
    let notes = prepared.note.map(str::to_string).into_iter().collect();
    spawn_api_job(state.clone(), prepared);

    let body = SubmitJobResponse {
        job_id: job_id.clone(),
        status: ApiJobStatus::Queued,
        location: format!("/v1/jobs/{job_id}"),
        notes,
    };
    (StatusCode::ACCEPTED, Json(body)).into_response()
}

/// Everything `submit_job` resolves before spawning. Lets `submit_batch` reuse
/// the same validation + registry-insert path per item.
struct PreparedJob {
    job_id: String,
    job_index: u32,
    source: String,
    source_kind: String,
    display_label: String,
    effective: AppSettings,
    callback: Option<ApiJobCallback>,
    cancel: CancellationToken,
    note: Option<&'static str>,
}

impl PreparedJob {
    /// The callback with the allowed hosts as they were when the job was accepted.
    fn webhook(&self) -> Option<WebhookTarget> {
        self.callback.as_ref().map(|c| WebhookTarget {
            url: c.url.clone(),
            secret: c.secret.clone(),
            allowed_hosts: self.effective.api_server.webhook_allowed_hosts.clone(),
        })
    }
}

/// The trimmed source and its effective kind (`url` | `file`), or the 400 answer.
pub(crate) fn validate_job_source(
    source: &str,
    source_kind: Option<&str>,
) -> Result<(String, String), Response> {
    let source = source.trim().to_string();
    if source.is_empty() {
        return Err(error_response(
            StatusCode::BAD_REQUEST,
            "source must be non-empty",
        ));
    }

    let source_kind = match source_kind.map(str::trim) {
        Some("url") => "url".to_string(),
        Some("file") => "file".to_string(),
        Some("auto") | None | Some("") => {
            if pipeline::is_http_url(&source) {
                "url".to_string()
            } else {
                "file".to_string()
            }
        }
        Some(other) => {
            return Err(error_response(
                StatusCode::BAD_REQUEST,
                format!("sourceKind must be 'url', 'file', or 'auto' (got '{other}')"),
            ));
        }
    };
    crate::yt_dlp_args::check_url_source(&source, &source_kind)
        .map_err(|e| error_response(StatusCode::BAD_REQUEST, e))?;

    Ok((source, source_kind))
}

fn prepare_job(
    state: &ApiServerState,
    req: &SubmitJobRequest,
    batch: Option<&BatchContext>,
) -> Result<PreparedJob, Response> {
    let (source, source_kind) = validate_job_source(&req.source, req.source_kind.as_deref())?;

    let display_label = req
        .display_label
        .as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| source.clone());

    let mut effective = state
        .host
        .load_settings()
        .map_err(|e| error_response(StatusCode::INTERNAL_SERVER_ERROR, e))?;

    let options = merge_options(
        batch.and_then(|b| b.default_options.as_ref()),
        Some(&req.options),
    );

    let mut requested_dir = None;
    let mut note = None;

    if let Some(lang) = options.language {
        effective.language = Some(lang);
    }
    if let Some(dir) = options.output_dir {
        let t = dir.trim().to_string();
        if !t.is_empty() {
            requested_dir = Some(t.clone());
            effective.output_dir = Some(t);
        }
    }
    if let Some(mode) = options.transcription_mode {
        if matches!(mode, TranscriptionMode::BrowserWhisper) {
            return Err(error_response(
                StatusCode::BAD_REQUEST,
                "browserWhisper requires the webview UI and is not available over REST",
            ));
        }
        effective.transcription_mode = mode;
    } else if matches!(
        effective.transcription_mode,
        TranscriptionMode::BrowserWhisper
    ) {
        return Err(error_response(
            StatusCode::BAD_REQUEST,
            "Current settings use browserWhisper. Set transcriptionMode in the request body (e.g. 'localWhisper' or 'httpApi').",
        ));
    }
    if let Some(model) = options.whisper_model {
        effective.whisper_model = model;
    }
    // The note is sent whenever speaker labels are asked for, forced or not.
    let forced =
        apply_rest_output_options(&mut effective, options.export_webvtt, options.label_speakers);
    if options.label_speakers == Some(true) {
        note = Some(WEBVTT_NOTE);
    }
    if effective
        .output_dir
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        return Err(error_response(
            StatusCode::BAD_REQUEST,
            "outputDir not set in settings; pass options.outputDir in the request body",
        ));
    }

    // Before the job is registered, like the callback check below.
    if let Some(dir) = &requested_dir {
        check_output_dir(dir).map_err(|e| error_response(StatusCode::BAD_REQUEST, e))?;
    }
    check_source(&source, &source_kind)
        .map_err(|e| error_response(StatusCode::BAD_REQUEST, e))?;

    let callback = req
        .callback
        .clone()
        .map(|c| ApiJobCallback {
            url: c.url,
            secret: c.secret,
        })
        .or_else(|| batch.and_then(|b| b.default_callback.clone()));
    // Before the job is registered: a refused callback leaves nothing behind.
    if let Some(cb) = &callback {
        webhook::validate_url(&cb.url, &effective.api_server.webhook_allowed_hosts)
            .map_err(|e| error_response(StatusCode::BAD_REQUEST, e))?;
    }

    let job_id = format!("api-{}", Uuid::new_v4());
    let job_index = batch.map(|b| b.next_index).unwrap_or(1);

    let now = Utc::now();
    let job = ApiJob {
        id: job_id.clone(),
        status: ApiJobStatus::Queued,
        created_at: now,
        updated_at: now,
        source: source.clone(),
        source_kind: source_kind.clone(),
        progress: None,
        transcript_path: None,
        files: Vec::new(),
        error: None,
        batch_id: batch.map(|b| b.batch_id.clone()),
        callback: callback.clone(),
        reasons: forced.iter().map(ApiJobReason::from).collect(),
        display_label: display_label.clone(),
    };
    state.job_registry.insert(job);
    if let Some(reason) = &forced {
        state
            .host
            .log(Some(&job_id), "settings", &reason_log_line(reason));
    }

    let cancel = state.host.cancel_registry().register_job(&job_id);

    Ok(PreparedJob {
        job_id,
        job_index,
        source,
        source_kind,
        display_label,
        effective,
        callback,
        cancel,
        note,
    })
}

struct BatchContext {
    batch_id: String,
    next_index: u32,
    default_options: Option<SubmitJobOptions>,
    default_callback: Option<ApiJobCallback>,
}

fn merge_options(
    default: Option<&SubmitJobOptions>,
    item: Option<&SubmitJobOptions>,
) -> SubmitJobOptions {
    let d = default;
    let i = item;
    SubmitJobOptions {
        language: i
            .and_then(|o| o.language.clone())
            .or_else(|| d.and_then(|o| o.language.clone())),
        output_dir: i
            .and_then(|o| o.output_dir.clone())
            .or_else(|| d.and_then(|o| o.output_dir.clone())),
        transcription_mode: i
            .and_then(|o| o.transcription_mode.clone())
            .or_else(|| d.and_then(|o| o.transcription_mode.clone())),
        whisper_model: i
            .and_then(|o| o.whisper_model.clone())
            .or_else(|| d.and_then(|o| o.whisper_model.clone())),
        export_webvtt: i
            .and_then(|o| o.export_webvtt)
            .or_else(|| d.and_then(|o| o.export_webvtt)),
        label_speakers: i
            .and_then(|o| o.label_speakers)
            .or_else(|| d.and_then(|o| o.label_speakers)),
    }
}

fn spawn_api_job(state: Arc<ApiServerState>, prepared: PreparedJob) {
    let webhook = prepared.webhook();
    let PreparedJob {
        job_id,
        job_index,
        source,
        source_kind,
        display_label,
        effective,
        callback: _,
        cancel,
        note: _,
    } = prepared;
    let host = state.host.clone();
    let registry = state.job_registry.clone();
    let concurrency = state.concurrency.clone();

    tauri::async_runtime::spawn(async move {
        // Wait for a permit before doing anything heavy. Batches of 1000 items
        // queue up here; cancelled jobs are finalized when a slot is available.
        // A job cancelled while it waits is finalized at once, without a slot.
        let permit = tokio::select! {
            biased;
            _ = cancel.cancelled() => None,
            p = concurrency.acquire_owned() => match p {
                Ok(p) => Some(p),
                Err(_) => return, // semaphore closed → app shutting down
            },
        };
        let outcome = if cancel.is_cancelled() {
            Err(pipeline::JOB_CANCELLED_MSG.to_string())
        } else {
            let sink: SinkHandle = Arc::new(ApiJobSink::new(registry.clone(), job_id.clone()));
            registry.mark_running(&job_id);
            let run = ApiJobRun {
                sink,
                job_id: job_id.clone(),
                job_index,
                source,
                source_kind,
                display_label,
                settings: effective,
                cancel,
            };
            match host.prepare(&run).await {
                Ok(()) => host.run_job(run).await,
                Err(e) => Err(e),
            }
        };

        host.cancel_registry().finish_job(&job_id);
        drop(permit);

        let webhook_event;
        let webhook_data: serde_json::Value;
        match outcome {
            Ok(ProcessQueueItemOutcome::Done {
                transcript_path,
                summary,
            }) => {
                registry.mark_done(&job_id, transcript_path.clone());
                webhook_event = "job.completed";
                webhook_data = serde_json::json!({
                    "status": "done",
                    "transcriptPath": transcript_path,
                    "summary": summary,
                });
            }
            Ok(ProcessQueueItemOutcome::BrowserPrepared { .. }) => {
                let msg =
                    "browserWhisper outcome reached an API job — this is a bug; reject earlier."
                        .to_string();
                registry.mark_failed(&job_id, msg.clone());
                webhook_event = "job.failed";
                webhook_data = serde_json::json!({ "status": "failed", "error": msg });
            }
            Err(e) => {
                registry.mark_failed(&job_id, e.clone());
                let is_cancel = e == pipeline::JOB_CANCELLED_MSG;
                webhook_event = if is_cancel {
                    "job.cancelled"
                } else {
                    "job.failed"
                };
                webhook_data = serde_json::json!({
                    "status": if is_cancel { "cancelled" } else { "failed" },
                    "error": e,
                });
            }
        }

        deliver_callback(host, webhook, webhook_event, job_id, webhook_data).await;
    });
}

async fn deliver_callback(
    host: Arc<dyn ApiHost>,
    webhook: Option<WebhookTarget>,
    event: &str,
    job_id: String,
    data: serde_json::Value,
) {
    if let Some(target) = webhook {
        if let Err(err) = webhook::deliver(&target, event, &job_id, &data).await {
            host.log(Some(&job_id), "webhook", &format!("delivery failed: {err}"));
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct JobListResponse {
    jobs: Vec<ApiJob>,
}

#[utoipa::path(
    get,
    path = "/v1/jobs",
    tag = "jobs",
    responses(
        (status = 200, body = JobListResponse, description = "Every job the app knows, oldest first"),
        (status = 401, body = ApiErrorBody),
    ),
    security(("bearer" = []))
)]
async fn list_jobs(State(state): State<Arc<ApiServerState>>, headers: HeaderMap) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    Json(JobListResponse {
        jobs: state.job_registry.list(),
    })
    .into_response()
}

#[utoipa::path(
    get,
    path = "/v1/jobs/{id}",
    tag = "jobs",
    params(("id" = String, Path, description = "Job id (api-<uuid>)")),
    responses(
        (status = 200, body = ApiJob),
        (status = 401, body = ApiErrorBody),
        (status = 404, body = ApiErrorBody),
    ),
    security(("bearer" = []))
)]
async fn get_job(
    State(state): State<Arc<ApiServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    match state.job_registry.get(&id) {
        Some(job) => (StatusCode::OK, Json(job)).into_response(),
        None => error_response(StatusCode::NOT_FOUND, format!("Unknown job: {id}")),
    }
}

/// `GET /v1/jobs/{id}/transcript?format=json`.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct TranscriptResponse {
    transcript_path: String,
    text: String,
    files: Vec<ApiResultFile>,
}

#[utoipa::path(
    get,
    path = "/v1/jobs/{id}/transcript",
    tag = "jobs",
    params(
        ("id" = String, Path, description = "Job id"),
        ("format" = Option<String>, Query, description = "`json`: text and the list of result files (TranscriptResponse)"),
    ),
    responses(
        (status = 200, content_type = "text/plain", body = String, description = "Transcript text; with ?format=json a TranscriptResponse"),
        (status = 401, body = ApiErrorBody),
        (status = 404, body = ApiErrorBody),
        (status = 409, body = ApiErrorBody, description = "Job not yet done"),
    ),
    security(("bearer" = []))
)]
async fn get_transcript(
    State(state): State<Arc<ApiServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    RawQuery(query): RawQuery,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    // Any other query is ignored, as before.
    let as_json = query.is_some_and(|q| q.split('&').any(|pair| pair == "format=json"));
    let Some(job) = state.job_registry.get(&id) else {
        return error_response(StatusCode::NOT_FOUND, format!("Unknown job: {id}"));
    };
    if job.status != ApiJobStatus::Done {
        return error_response(
            StatusCode::CONFLICT,
            format!("Job {id} is not done (status: {:?})", job.status),
        );
    }
    let Some(path) = job.transcript_path else {
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Job marked done but transcript path is missing",
        );
    };
    match std::fs::read_to_string(&path) {
        Ok(text) if as_json => Json(TranscriptResponse {
            transcript_path: path,
            text,
            files: job.files,
        })
        .into_response(),
        Ok(body) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            body,
        )
            .into_response(),
        Err(e) => error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to read transcript file: {e}"),
        ),
    }
}

#[utoipa::path(
    post,
    path = "/v1/jobs/{id}/cancel",
    tag = "jobs",
    params(("id" = String, Path, description = "Job id")),
    responses(
        (status = 202, description = "Cancellation signal sent"),
        (status = 401, body = ApiErrorBody),
        (status = 404, body = ApiErrorBody),
    ),
    security(("bearer" = []))
)]
async fn cancel_job(
    State(state): State<Arc<ApiServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let cancelled = state.host.cancel_registry().cancel_job(&id);
    if !cancelled {
        return error_response(
            StatusCode::NOT_FOUND,
            format!("No active job with id: {id}"),
        );
    }
    (
        StatusCode::ACCEPTED,
        Json(serde_json::json!({ "cancelled": true })),
    )
        .into_response()
}

// ---------- Batches ----------

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SubmitBatchRequest {
    /// Per-item job specs. Empty array rejected.
    items: Vec<SubmitJobRequest>,
    /// Optional per-batch defaults applied to every item; item-level fields win.
    #[serde(default)]
    defaults: Option<BatchDefaults>,
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct BatchDefaults {
    #[serde(default)]
    options: Option<SubmitJobOptions>,
    #[serde(default)]
    callback: Option<SubmitJobCallback>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SubmitBatchResponse {
    batch_id: String,
    job_ids: Vec<String>,
    /// Relative URL the caller can poll.
    location: String,
    /// What the server changed, as `Item N: …` (N counts from 1).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    notes: Vec<String>,
}

#[utoipa::path(
    post,
    path = "/v1/batches",
    tag = "batches",
    request_body = SubmitBatchRequest,
    responses(
        (status = 202, body = SubmitBatchResponse, description = "Batch accepted"),
        (status = 400, body = ApiErrorBody, description = "Bad request / too many items / invalid item"),
        (status = 401, body = ApiErrorBody),
    ),
    security(("bearer" = []))
)]
async fn submit_batch(
    State(state): State<Arc<ApiServerState>>,
    headers: HeaderMap,
    Json(req): Json<SubmitBatchRequest>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }

    if req.items.is_empty() {
        return error_response(StatusCode::BAD_REQUEST, "items must not be empty");
    }
    if req.items.len() > API_MAX_BATCH_SIZE {
        return error_response(
            StatusCode::BAD_REQUEST,
            format!(
                "batch size {} exceeds max {API_MAX_BATCH_SIZE}",
                req.items.len()
            ),
        );
    }

    let batch_id = format!("batch-{}", Uuid::new_v4());
    let default_callback = req.defaults.as_ref().and_then(|d| {
        d.callback.as_ref().map(|c| ApiJobCallback {
            url: c.url.clone(),
            secret: c.secret.clone(),
        })
    });
    let default_options = req.defaults.and_then(|d| d.options);

    // Prepare every item first so a bad item rejects the whole batch atomically
    // (no half-registered batches). Only after all pass do we spawn the workers.
    let mut prepared: Vec<PreparedJob> = Vec::with_capacity(req.items.len());
    for (i, item) in req.items.iter().enumerate() {
        let ctx = BatchContext {
            batch_id: batch_id.clone(),
            next_index: (i + 1) as u32,
            default_options: default_options.clone(),
            default_callback: default_callback.clone(),
        };
        match prepare_job(&state, item, Some(&ctx)) {
            Ok(p) => prepared.push(p),
            Err(r) => {
                // Roll back any jobs we already registered for this batch — they
                // are still pending in the registry; cancel them so users don't
                // see orphans. (Best-effort; entries remain visible as Cancelled.)
                for p in &prepared {
                    state.host.cancel_registry().cancel_job(&p.job_id);
                    state.host.cancel_registry().finish_job(&p.job_id);
                    state
                        .job_registry
                        .mark_failed(&p.job_id, pipeline::JOB_CANCELLED_MSG.to_string());
                    let host = state.host.clone();
                    let webhook = p.webhook();
                    let job_id = p.job_id.clone();
                    tauri::async_runtime::spawn(async move {
                        deliver_callback(
                            host,
                            webhook,
                            "job.cancelled",
                            job_id,
                            serde_json::json!({
                                "status": "cancelled",
                                "error": pipeline::JOB_CANCELLED_MSG,
                            }),
                        )
                        .await;
                    });
                }
                return r;
            }
        }
    }

    let job_ids: Vec<String> = prepared.iter().map(|p| p.job_id.clone()).collect();
    state
        .job_registry
        .insert_batch(batch_id.clone(), job_ids.clone());

    let notes = prepared
        .iter()
        .filter_map(|p| p.note.map(|note| format!("Item {}: {note}", p.job_index)))
        .collect();
    for p in prepared {
        spawn_api_job(state.clone(), p);
    }

    let body = SubmitBatchResponse {
        batch_id: batch_id.clone(),
        job_ids,
        location: format!("/v1/batches/{batch_id}"),
        notes,
    };
    (StatusCode::ACCEPTED, Json(body)).into_response()
}

#[utoipa::path(
    get,
    path = "/v1/batches/{id}",
    tag = "batches",
    params(("id" = String, Path, description = "Batch id (batch-<uuid>)")),
    responses(
        (status = 200, body = ApiBatchSnapshot),
        (status = 401, body = ApiErrorBody),
        (status = 404, body = ApiErrorBody),
    ),
    security(("bearer" = []))
)]
async fn get_batch(
    State(state): State<Arc<ApiServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    match state.job_registry.batch_snapshot(&id) {
        Some(snap) => (StatusCode::OK, Json(snap)).into_response(),
        None => error_response(StatusCode::NOT_FOUND, format!("Unknown batch: {id}")),
    }
}

// ---------- SSE: live job events ----------

#[utoipa::path(
    get,
    path = "/v1/jobs/{id}/events",
    tag = "jobs",
    params(("id" = String, Path, description = "Job id")),
    responses(
        (status = 200, content_type = "text/event-stream", description = "SSE stream: event=snapshot|terminal, data=ApiJobEvent JSON"),
        (status = 401, body = ApiErrorBody),
        (status = 404, body = ApiErrorBody),
    ),
    security(("bearer" = []))
)]
async fn job_events_sse(
    State(state): State<Arc<ApiServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let Some((initial, rx)) = state.job_registry.subscribe(&id) else {
        return error_response(StatusCode::NOT_FOUND, format!("Unknown job: {id}"));
    };

    let stream = job_events_stream(initial, rx, state.job_registry.clone())
        .take_until(state.shutdown.clone().cancelled_owned());
    Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response()
}

fn job_events_stream(
    initial: ApiJob,
    mut rx: tokio::sync::broadcast::Receiver<ApiJobEvent>,
    registry: Arc<ApiJobRegistry>,
) -> impl Stream<Item = Result<Event, Infallible>> {
    async_stream::stream! {
        // Always emit a snapshot first so a late subscriber sees current state.
        if let Ok(ev) = sse_event_for("snapshot", &ApiJobEvent::Snapshot(initial.clone())) {
            yield Ok(ev);
        }
        // If the job is already terminal at subscribe time, close immediately.
        if matches!(
            initial.status,
            ApiJobStatus::Done | ApiJobStatus::Failed | ApiJobStatus::Cancelled | ApiJobStatus::Interrupted
        ) {
            if let Ok(event) = sse_event_for("terminal", &ApiJobEvent::Terminal) {
                yield Ok(event);
            }
            return;
        }
        loop {
            match rx.recv().await {
                Ok(event) => {
                    let kind = match &event {
                        ApiJobEvent::Snapshot(_) => "snapshot",
                        ApiJobEvent::Terminal => "terminal",
                    };
                    if let Ok(out) = sse_event_for(kind, &event) {
                        yield Ok(out);
                    }
                    if matches!(event, ApiJobEvent::Terminal) {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    if let Some((current, new_rx)) = registry.subscribe(&initial.id) {
                        rx = new_rx;
                        if let Ok(event) = sse_event_for("snapshot", &ApiJobEvent::Snapshot(current.clone())) {
                            yield Ok(event);
                        }
                        if matches!(current.status, ApiJobStatus::Done | ApiJobStatus::Failed | ApiJobStatus::Cancelled | ApiJobStatus::Interrupted) {
                            if let Ok(event) = sse_event_for("terminal", &ApiJobEvent::Terminal) {
                                yield Ok(event);
                            }
                            break;
                        }
                    } else {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    }
}

fn sse_event_for<T: Serialize>(name: &str, payload: &T) -> Result<Event, serde_json::Error> {
    let json = serde_json::to_string(payload)?;
    Ok(Event::default().event(name).data(json))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_options_item_overrides_batch_export_and_speakers() {
        let batch = SubmitJobOptions {
            export_webvtt: Some(false),
            label_speakers: Some(false),
            whisper_model: Some("medium".into()),
            ..Default::default()
        };
        let item = SubmitJobOptions {
            export_webvtt: Some(true),
            label_speakers: Some(true),
            ..Default::default()
        };
        let merged = merge_options(Some(&batch), Some(&item));
        assert_eq!(merged.export_webvtt, Some(true));
        assert_eq!(merged.label_speakers, Some(true));
        assert_eq!(merged.whisper_model.as_deref(), Some("medium"));
    }

    #[test]
    fn submit_job_options_accept_camel_case_export_flags() {
        let parsed: SubmitJobOptions = serde_json::from_str(
            r#"{"exportWebVtt":true,"labelSpeakers":true,"transcriptionMode":"localWhisper"}"#,
        )
        .unwrap();
        assert_eq!(parsed.export_webvtt, Some(true));
        assert_eq!(parsed.label_speakers, Some(true));
        assert_eq!(
            parsed.transcription_mode,
            Some(TranscriptionMode::LocalWhisper)
        );
    }
}
