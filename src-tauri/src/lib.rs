mod asr_acceptance;
#[cfg(test)]
mod api_baseline_tests;
mod api_folders;
mod api_job_registry;
mod api_key_store;
mod api_server;
mod api_token_store;
mod artifact;
mod audio_save;
pub mod brief_ado;
mod brief_chunks;
pub mod brief_frames;
pub mod brief_gate;
mod brief_http;
mod brief_key;
mod brief_key_store;
mod brief_openai;
pub mod brief_md;
mod brief_input;
pub mod brief_result;
#[cfg(test)]
mod brief_result_tests;
mod send_consent;
#[cfg(test)]
mod brief_minor_tests;
#[cfg(test)]
mod brief_chunks_tests;
#[cfg(test)]
mod brief_openai_tests;
#[cfg(test)]
mod brief_input_tests;
#[cfg(test)]
mod send_consent_tests;
#[cfg(test)]
mod cloud_groq_tests;
mod cloud_service;
#[cfg(test)]
mod test_http;
pub mod brief_pdf;
pub mod brief_pipeline;
pub mod brief_provider;
mod cancel_registry;
mod castbox;
mod chunk_loop;
mod close_guard;
// `resolve` and `busy_guard` are joined to the pipeline by cards 112/114/115.
mod components;
mod components_commands;
mod component_fault;
#[cfg(test)]
mod component_fault_tests;
#[cfg(test)]
mod decode_matrix_tests;
mod decode_plan;
pub mod deps;
mod doc_extract;
pub mod effective_settings;
mod failed_links;
mod gemini_http;
pub mod gemini_key_store;
#[cfg(test)]
mod gemini_key_leak_tests;
mod hf_token_store;
mod gpu_detect;
mod job;
#[cfg(test)]
mod lost_marker_offset_tests;
mod media_info;
#[cfg(test)]
mod model_catalog_tests;
mod model_download;
mod model_store;
mod models_commands;
mod output_names;
mod output_template;
mod pipeline;
mod portable;
mod process_kill;
mod provision;
#[cfg(test)]
mod provision_tests;
pub mod progress;
#[cfg(test)]
mod queue_keep_rows_tests;
mod queue_persist;
#[cfg(test)]
mod queue_state_tests;
mod record_audio;
mod record_export;
mod record_frames;
mod record_import;
mod record_media;
mod record_playback;
mod record_retention_commands;
mod record_store;
mod record_text;
#[cfg(test)]
mod rest_folders_tests;
#[cfg(test)]
mod rest_secrets_tests;
mod scan;
mod session_log;
mod speaker_split;
mod speaker_split_commands;
mod speakers;
mod speakers_commands;
mod speakers_local;
mod voice_cluster;
mod voice_embed;
mod wav16;
pub mod settings;
mod settings_file;
#[cfg(test)]
mod settings_persist_tests;
mod subs;
mod temp_cleanup;
#[cfg(test)]
mod temp_cleanup_queue_tests;
pub mod timed_transcript;
mod tool_download;
mod tool_install;
#[cfg(any(windows, target_os = "macos"))]
mod tool_manifest;
mod transcribe;
mod transcript_cleanup;
pub mod utf8_zip;
mod vision;
mod webhook;
// Also built for Windows tests: the bottle chain is plain Rust and is verified there.
#[cfg(any(target_os = "macos", all(test, windows)))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod whisper_bottle_macos;
mod whisper_accel;
#[cfg(test)]
mod whisper_accel_tests;
#[cfg(test)]
mod whisper_build_workflow_tests;
#[cfg(test)]
mod release_workflow_tests;
mod whisper_catalog;
mod whisper_local;
mod phrase_times;
mod phrase_snap;
mod speech_edges;
#[cfg(test)]
mod phrase_snap_measure_tests;
mod word_log;
#[cfg(test)]
mod phrase_times_tests;
mod net_pacing;
mod hardening;
#[cfg(test)]
mod hardening_tests;
mod yt_dlp_args;
#[cfg(test)]
mod yt_dlp_args_tests;
#[cfg(test)]
mod yt_dlp_config_tests;
mod youtube_signin;
#[cfg(test)]
mod youtube_signin_tests;
mod yt_dlp_error;
mod yt_dlp_metadata;
mod yt_dlp_progress;

use api_server::ApiServerSupervisor;
use cancel_registry::JobCancelRegistry;
use record_store::{RecordDoc, RecordStore, RecordSummary, Records, StoreError};
use std::sync::Arc;
use close_guard::{CloseAction, CloseEvent, CloseGuard, EditsGuard, Hold, Release};
use net_pacing::HostGate;
use job::{AcquiredArtifact, AcquireOutcome, BrowserTrackInfo, ProcessQueueItemResult};
use progress::{SinkHandle, TauriSink};
use serde::Serialize;
use serde_json::Value as JsonValue;
use session_log::SessionLog;
use settings::{AppSettings, WhisperAcceleration};
use std::path::PathBuf;
use tauri::{Emitter, Manager};
use tokio_util::sync::CancellationToken;
use tool_download::yt_dlp_version;

pub use timed_transcript::{TimedSegment, TimedTranscript};

#[tauri::command]
fn load_settings(app: tauri::AppHandle) -> Result<AppSettings, String> {
    settings::load(&app).map_err(|e| settings::describe_load_error(&app, e))
}

#[tauri::command]
fn save_settings(app: tauri::AppHandle, settings: AppSettings) -> Result<(), String> {
    settings::save(&app, &settings)
}

#[tauri::command]
async fn check_dependencies(
    app: tauri::AppHandle,
    ffmpeg_path_override: Option<String>,
    yt_dlp_path_override: Option<String>,
    whisper_cli_path_override: Option<String>,
    transcription_mode: Option<String>,
    whisper_model: Option<String>,
    whisper_models_dir: Option<String>,
) -> Result<deps::DependencyReport, String> {
    tokio::task::spawn_blocking(move || {
        deps::check_dependencies(
            &app,
            ffmpeg_path_override.as_deref(),
            yt_dlp_path_override.as_deref(),
            whisper_cli_path_override.as_deref(),
            transcription_mode.as_deref(),
            whisper_model.as_deref(),
            whisper_models_dir.as_deref(),
        )
    })
    .await
    .map_err(|e| format!("dependency check task: {e}"))
}

#[tauri::command]
fn scan_media_folder(path: String, recursive: bool) -> Result<Vec<String>, String> {
    let p = std::path::PathBuf::from(path.trim());
    scan::scan_media_folder(&p, recursive)
}

#[tauri::command]
fn expand_media_paths(paths: Vec<String>, recursive: bool) -> scan::ExpandMediaPathsResult {
    scan::expand_media_paths(&paths, recursive)
}

#[tauri::command]
fn save_failed_links(
    links_file_path: String,
    failed_urls: Vec<String>,
    unsupported_urls: Vec<String>,
    copy_to_dir: Option<String>,
    app: tauri::AppHandle,
) -> Result<u32, String> {
    let p = std::path::PathBuf::from(links_file_path.trim());
    let copy = copy_to_dir
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|s| std::path::PathBuf::from(s));
    // The window names the paths, so they are not trusted (card 63).
    let settings = settings::load(&app)?;
    hardening::check_links_target(&p, copy.as_deref(), settings.output_dir.as_deref())?;
    failed_links::save_failed_links_sidecar(&p, &failed_urls, &unsupported_urls, copy.as_deref())
}

/// "Open file" for a result: only a document of a type the app writes that lies in
/// the results folder or is the file of a stored record (links are resolved).
#[tauri::command]
fn open_result_file(app: tauri::AppHandle, path: String) -> Result<(), String> {
    let settings = settings::load(&app)?;
    let records = record_transcripts(app);
    let real = hardening::locate_openable_result(&path, settings.output_dir.as_deref(), &records)?;
    tauri_plugin_opener::open_path(&real, None::<&str>).map_err(|e| e.to_string())
}

/// The saved results folder: the only network folder a job from the window may name.
fn saved_output_dir(app: &tauri::AppHandle) -> Option<String> {
    settings::load(app).ok().and_then(|saved| saved.output_dir)
}

/// Paths of programs and folders in the settings the window sends with a job (card 131, A).
fn check_window_paths(app: &tauri::AppHandle, settings: &AppSettings) -> Result<(), String> {
    hardening::check_window_settings(settings, saved_output_dir(app).as_deref())
}

#[tauri::command]
fn browser_queue_job_finish(
    app: tauri::AppHandle,
    registry: tauri::State<'_, JobCancelRegistry>,
    job_id: String,
    tracks: Vec<BrowserTrackInfo>,
    results: Vec<TimedTranscript>,
    work_dir: String,
    delete_audio_after: bool,
    output_dir: String,
    export_web_vtt: bool,
) -> Result<ProcessQueueItemResult, String> {
    let trimmed = output_dir.trim();
    let res = if trimmed.is_empty() {
        Err("Output folder is not set".to_string())
    } else if let Err(e) =
        hardening::check_window_output_dir(trimmed, saved_output_dir(&app).as_deref())
    {
        Err(e)
    } else {
        job::finish_browser_queue_job_timed(
            &app,
            &registry,
            &job_id,
            &tracks,
            &results,
            &work_dir,
            delete_audio_after,
            &PathBuf::from(trimmed),
            export_web_vtt,
        )
    };
    finish_browser_slot(&registry, &job_id);
    res
}

fn finish_browser_slot(registry: &JobCancelRegistry, job_id: &str) {
    registry.finish_job(&job_id);
    registry.finish_job(&format!("{job_id}:transcribe"));
    // Names of tracks that were not written are free again.
    output_names::release_job_claims(job_id);
}

/// If the UI aborts after `browserPrepared` without calling `browser_queue_job_finish`, free the cancel slot.
#[tauri::command]
fn release_queue_job_slot(registry: tauri::State<'_, JobCancelRegistry>, job_id: String) {
    finish_browser_slot(&registry, &job_id);
}

#[tauri::command]
fn begin_browser_queue_job(
    app: tauri::AppHandle,
    registry: tauri::State<'_, JobCancelRegistry>,
    records: tauri::State<'_, Arc<Records>>,
    job_id: String,
    job_index: u32,
    source: String,
    display_label: String,
    settings: AppSettings,
    tracks: Vec<BrowserTrackInfo>,
) -> Result<Option<Vec<BrowserTrackInfo>>, String> {
    check_window_paths(&app, &settings)?;
    job::begin_browser_queue_job(
        &output_names::OutputLaw::for_app(&app)
            .redoing(settings.redo_existing)
            .recording(Some(records.inner().clone())),
        &TauriSink::handle(app),
        &registry,
        &job_id,
        job_index,
        &source,
        &display_label,
        &chrono::Utc::now().format("%Y-%m-%d").to_string(),
        &settings,
        &tracks,
    )
}

#[tauri::command]
fn cancel_queue_job(
    registry: tauri::State<'_, JobCancelRegistry>,
    job_id: String,
) -> Result<(), String> {
    registry.cancel_job_and_stages(&job_id);
    Ok(())
}

/// How long closing waits for the cancelled stages and their child processes.
const CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// Cancels everything, lets the stages end their child processes, then destroys
/// the window. Destroyed here, so the webview needs no permission for it.
async fn stop_and_destroy(window: tauri::Window) -> Result<(), String> {
    let registry = window.state::<JobCancelRegistry>();
    if !registry.cancel_all_and_wait(CLOSE_WAIT).await {
        session_log::try_append(
            window.app_handle(),
            None,
            "close",
            "some work did not stop in time",
        );
    }
    window.destroy().map_err(|e| e.to_string())
}

/// Closing without a question: nobody is there to be told of a failure.
fn force_close(window: tauri::Window) {
    tauri::async_runtime::spawn(async move {
        let app = window.app_handle().clone();
        if let Err(e) = stop_and_destroy(window).await {
            session_log::try_append(&app, None, "close", &format!("destroy failed: {e}"));
            app.exit(0);
        }
    });
}

/// "Stop and close" of the question asked on closing while work goes on.
#[tauri::command]
async fn confirm_close(window: tauri::Window) -> Result<(), String> {
    window.state::<CloseGuard>().on(CloseEvent::Answered);
    stop_and_destroy(window).await
}

/// The page has put the question on the screen.
#[tauri::command]
fn close_question_shown(guard: tauri::State<'_, CloseGuard>) {
    guard.on(CloseEvent::QuestionShown);
}

/// "Stay" was chosen.
#[tauri::command]
fn close_question_stay(guard: tauri::State<'_, CloseGuard>) {
    guard.on(CloseEvent::Answered);
}

/// Card 154: text typed into a record is not saved yet, or is again.
#[tauri::command]
fn record_edits_pending(edits: tauri::State<'_, EditsGuard>, pending: bool) {
    edits.set_pending(pending);
}

/// Card 154: what was typed is saved before the window closes or the app
/// exits. `true`: hold it, the page is saving.
fn hold_for_edits(app: &tauri::AppHandle, ask: impl FnOnce(&EditsGuard) -> Hold) -> bool {
    // Without the window there is no page to ask.
    let Some(window) = app.get_webview_window("main") else {
        return false;
    };
    let edits = app.state::<EditsGuard>();
    match ask(&edits) {
        Hold::Pass => false,
        Hold::Wait => true,
        Hold::Start(hold) => {
            if window.emit("flush-edits", ()).is_err() {
                edits.set_pending(false);
                edits.on_silence(hold);
                return false;
            }
            let app = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(close_guard::PAGE_SILENCE);
                let release = app.state::<EditsGuard>().on_silence(hold);
                release_edits(&app, release);
            });
            true
        }
    }
}

/// The wait for the page is over.
fn release_edits(app: &tauri::AppHandle, release: Release) {
    match release {
        Release::Stay => {}
        Release::Exit(code) => app.exit(code),
        Release::Close => {
            if let Some(window) = app.get_webview_window("main") {
                if let Err(e) = window.close() {
                    session_log::try_append(app, None, "close", &format!("close failed: {e}"));
                }
            }
        }
    }
}

/// The page has tried to save what was typed before the window closes.
#[tauri::command]
fn record_edits_flushed(app: tauri::AppHandle, edits: tauri::State<'_, EditsGuard>, saved: bool) {
    let release = edits.on_saved(saved);
    release_edits(&app, release);
}

/// Stage A command: source URL/file → AcquireOutcome (wav artifact or fast-path result).
/// Registers a cancellation token under `<job_id>:acquire`.
#[tauri::command]
async fn acquire_media_item(
    app: tauri::AppHandle,
    registry: tauri::State<'_, JobCancelRegistry>,
    gate: tauri::State<'_, HostGate>,
    records: tauri::State<'_, Arc<Records>>,
    job_id: String,
    job_index: u32,
    source: String,
    source_kind: String,
    display_label: String,
    settings: AppSettings,
) -> Result<AcquireOutcome, String> {
    check_window_paths(&app, &settings)?;
    send_consent::admit_acquire(|| consent_gate(&app), &source, &settings)?;
    let slot = artifact::StageSlot::register(&registry, &job_id, ":acquire");
    let job_id_for_slot = job_id.clone();
    let cancel = slot.token();
    let sink: SinkHandle = TauriSink::handle(app.clone());
    let pacing_cfg = net_pacing::PacingConfig::from_settings(&settings);
    let result = job::run_acquire_stage(
        app,
        sink,
        job_id,
        job_index,
        source,
        source_kind,
        display_label,
        settings.clone(),
        settings.ffmpeg_path.clone(),
        settings.yt_dlp_path.clone(),
        cancel,
        Some(&gate),
        Some(&pacing_cfg),
        Some(records.inner().clone()),
    )
    .await;
    finish_acquire_job(slot, &registry, &job_id_for_slot, &result);
    result
}

/// Only a browser job keeps its slot and names past Acquire (until its results
/// are written).
fn finish_acquire_job(
    slot: artifact::StageSlot<'_>,
    registry: &JobCancelRegistry,
    job_id: &str,
    result: &Result<AcquireOutcome, String>,
) {
    if matches!(result, Ok(job::AcquireOutcome::BrowserPrepared { .. })) {
        slot.keep_claims();
        registry.promote_acquire(job_id);
    }
}

/// Stage B command: artifact → transcript. Registers a token under `<job_id>:transcribe`.
#[tauri::command]
async fn transcribe_artifact(
    app: tauri::AppHandle,
    registry: tauri::State<'_, JobCancelRegistry>,
    records: tauri::State<'_, Arc<Records>>,
    job_id: String,
    job_index: u32,
    source: String,
    source_kind: String,
    artifact: AcquiredArtifact,
    settings: AppSettings,
) -> Result<ProcessQueueItemResult, job::StageFailure> {
    let files = artifact.clone();
    if let Err(refused) = check_window_paths(&app, &settings) {
        return Err(job::StageFailure::new(refused, None, &files));
    }
    let mut settings = settings;
    let video = artifact.video_for_brief.is_some();
    let summary_refused =
        send_consent::admit_transcribe(consent_gate(&app), &mut settings, video)
            .map_err(|e| job::StageFailure::new(e, None, &files))?;
    let slot = artifact::StageSlot::register(&registry, &job_id, ":transcribe");
    let cancel = slot.token();
    let sink: SinkHandle = TauriSink::handle(app.clone());
    if let Some(warning) = summary_refused {
        pipeline::emit_pipeline_text(&sink, &job_id, "brief-warn", &warning);
    }
    let mut completed_transcript = None;
    let result = job::run_transcribe_stage(
        app,
        sink,
        job_id,
        job_index,
        source,
        source_kind,
        artifact,
        settings.clone(),
        settings.ffmpeg_path.clone(),
        cancel,
        &mut completed_transcript,
        Some(records.inner().clone()),
    )
    .await;
    drop(slot);
    result.map_err(|e| job::StageFailure::new(e, completed_transcript, &files))
}

fn consent_store(app: &tauri::AppHandle) -> Result<send_consent::ConsentStore, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("app_data_dir: {e}"))?;
    let path = dir.join("send-consent.json");
    let carried = !path.exists()
        && settings::load(app)
            .is_ok_and(|saved| send_consent::ConsentStore::had_gemini_consent(&saved));
    Ok(send_consent::ConsentStore::open(path, carried))
}

fn consent_gate(app: &tauri::AppHandle) -> Result<send_consent::Gate, String> {
    consent_store(app).map(send_consent::Gate::new)
}

/// The sends a run over `sources` would make that still wait for consent: who
/// receives them and what goes.
#[tauri::command]
fn pending_sends(
    app: tauri::AppHandle,
    settings: AppSettings,
    sources: Vec<String>,
    summary: bool,
) -> Result<Vec<send_consent::Outgoing>, String> {
    Ok(send_consent::pending(&consent_gate(&app)?, &settings, &sources, summary))
}

#[tauri::command]
fn grant_send_consent(
    app: tauri::AppHandle,
    kind: send_consent::SendKind,
    host: String,
) -> Result<(), String> {
    consent_store(&app)?.grant(kind, &host)
}

#[tauri::command]
fn revoke_send_consent(
    app: tauri::AppHandle,
    kind: send_consent::SendKind,
    host: String,
) -> Result<(), String> {
    consent_store(&app)?.revoke(kind, &host)
}

#[tauri::command]
fn list_send_consents(app: tauri::AppHandle) -> Result<Vec<send_consent::Consent>, String> {
    Ok(consent_store(&app)?.list())
}

/// Delete a temp artifact's work_dir. Refuses anything but a work directory.
#[tauri::command]
fn discard_artifact(artifact: AcquiredArtifact) -> Result<(), String> {
    discard_work_dir(&artifact.work_dir)
}

#[tauri::command]
fn discard_temp_work_dir(work_dir: String) -> Result<(), String> {
    discard_work_dir(&work_dir)
}

fn discard_work_dir(path: &str) -> Result<(), String> {
    artifact::release(std::path::Path::new(path))
}

fn queue_db_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("app_data_dir: {e}"))?;
    Ok(queue_persist::db_path(&dir))
}

/// The stored queue as saved, plus facts about the disk.
#[tauri::command]
fn load_ui_queue_state(app: tauri::AppHandle) -> Result<queue_persist::QueueState, String> {
    let path = queue_db_path(&app)?;
    if !path.exists() {
        return Ok(Default::default());
    }
    queue_persist::open_db(&path)
        .and_then(|conn| queue_persist::load_queue_state(&conn))
        .map_err(|e| format!("{e}\nQueue database: {}", path.display()))
}

/// Stored queue rows that cannot be read. They are preserved, not shown.
#[tauri::command]
fn ui_queue_unread_rows(app: tauri::AppHandle) -> Result<usize, String> {
    let path = queue_db_path(&app)?;
    if !path.exists() {
        return Ok(0);
    }
    let conn = queue_persist::open_db(&path)?;
    queue_persist::unread_row_count(&conn)
}

/// Replace the persisted UI queue snapshot (empty clears).
#[tauri::command]
fn save_ui_queue(app: tauri::AppHandle, items: Vec<JsonValue>) -> Result<(), String> {
    let path = queue_db_path(&app)?;
    let conn = queue_persist::open_db(&path)?;
    queue_persist::save_queue(&conn, &items)
}

/// Expand a Castbox channel URL into episode media URLs (playlist-like ingest).
#[tauri::command]
async fn resolve_castbox_channel(url: String) -> Result<castbox::CastboxChannel, String> {
    castbox::resolve_channel(&url).await
}

#[tauri::command]
fn list_whisper_models() -> Vec<whisper_catalog::WhisperModelListItem> {
    whisper_catalog::list_models_for_ui()
}

#[tauri::command]
fn default_whisper_models_dir(app: tauri::AppHandle) -> Result<String, String> {
    let p = model_download::resolve_models_dir(&app, None)?;
    Ok(p.to_string_lossy().into_owned())
}

#[tauri::command]
async fn download_whisper_model(
    app: tauri::AppHandle,
    model_id: String,
    models_dir: Option<String>,
) -> Result<(), String> {
    let dir = model_download::resolve_models_dir(&app, models_dir.as_deref())?;
    let entry = whisper_catalog::catalog_entry(&model_id)
        .ok_or_else(|| format!("Unknown whisper model: {model_id}"))?;
    let sink: SinkHandle = TauriSink::handle(app.clone());
    let cancel = app.state::<CancellationToken>();
    model_download::download_whisper_model_file_cancellable(&sink, entry, &dir, cancel.inner())
        .await
}

#[tauri::command]
fn default_documents_dir(app: tauri::AppHandle) -> Result<String, String> {
    tool_download::default_documents_dir(&app).map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
async fn download_media_tools(
    app: tauri::AppHandle,
) -> Result<tool_download::DownloadedMediaTools, String> {
    let sink: SinkHandle = TauriSink::handle(app.clone());
    let cancel = app.state::<CancellationToken>();
    tool_download::download_managed_media_tools(&app, &sink, cancel.inner()).await
}

#[tauri::command]
async fn download_whisper_cli(
    app: tauri::AppHandle,
    acceleration: Option<WhisperAcceleration>,
) -> Result<tool_download::DownloadedWhisperCli, String> {
    let acc = acceleration.unwrap_or_default();
    let sink: SinkHandle = TauriSink::handle(app.clone());
    let cancel = app.state::<CancellationToken>();
    tool_download::download_whisper_cli_managed(&app, &sink, acc, cancel.inner()).await
}

#[tauri::command]
async fn detect_gpu() -> Result<gpu_detect::GpuInfo, String> {
    tokio::task::spawn_blocking(gpu_detect::detect_gpu)
        .await
        .map_err(|e| format!("GPU detection task: {e}"))
}

#[tauri::command]
async fn install_deno(app: tauri::AppHandle) -> Result<tool_download::InstalledDeno, String> {
    let sink: SinkHandle = TauriSink::handle(app.clone());
    let cancel = app.state::<CancellationToken>();
    tool_download::install_deno_managed(&app, &sink, cancel.inner()).await
}

#[tauri::command]
fn session_log_append_ui(app: tauri::AppHandle, message: String) {
    session_log::try_append(&app, None, "ui", &message);
}

#[tauri::command]
fn open_session_log(app: tauri::AppHandle) -> Result<(), String> {
    let Some(log) = app.try_state::<SessionLog>() else {
        return Err("Session log is not available".to_string());
    };
    tauri_plugin_opener::open_path(log.log_path(), None::<&str>).map_err(|e| e.to_string())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ApiServerInfo {
    enabled: bool,
    running: bool,
    port: u16,
    /// Empty string when no token has been generated yet.
    bearer_token: String,
    /// Convenience URL the caller can show in the UI.
    base_url: String,
}

#[tauri::command]
async fn validate_gemini_model(api_key: String, model: String) -> vision::ModelValidationResult {
    let http = gemini_http::client();
    vision::validate_model(&http, &api_key, &model).await
}

#[tauri::command]
fn estimate_ocr_batch(sources: Vec<String>) -> vision::CostEstimate {
    let count = sources
        .iter()
        .filter(|s| vision::is_vision_input(s))
        .count() as u32;
    vision::estimate_cost(count)
}

fn build_api_server_info(
    app: &tauri::AppHandle,
    supervisor: &ApiServerSupervisor,
) -> Result<ApiServerInfo, String> {
    let s = settings::load(app)?;
    let (running, port_opt) = supervisor.status();
    let port = port_opt.unwrap_or(s.api_server.port);
    Ok(ApiServerInfo {
        enabled: s.api_server.enabled,
        running,
        port,
        bearer_token: s.api_server.bearer_token.clone(),
        base_url: format!("http://127.0.0.1:{port}"),
    })
}

#[tauri::command]
fn get_api_server_info(
    app: tauri::AppHandle,
    supervisor: tauri::State<'_, ApiServerSupervisor>,
) -> Result<ApiServerInfo, String> {
    build_api_server_info(&app, &supervisor)
}

/// Re-read settings.json and reconcile the API server with them (start, stop, or restart).
/// Call this from the frontend after `save_settings`.
/// Card 220: the REST jobs, including those submitted before the window opened.
#[tauri::command]
fn api_jobs_list(
    supervisor: tauri::State<'_, ApiServerSupervisor>,
) -> Vec<api_job_registry::ApiJobView> {
    supervisor.jobs().views()
}

#[tauri::command]
fn api_server_apply(
    app: tauri::AppHandle,
    supervisor: tauri::State<'_, ApiServerSupervisor>,
) -> Result<ApiServerInfo, String> {
    supervisor.apply_settings(&app)?;
    build_api_server_info(&app, &supervisor)
}

/// Re-run the Brief (design-doc) stage for an already-transcribed item.
/// Allows retry without re-transcription (D4/D21).
#[tauri::command]
async fn run_brief_for_item(
    app: tauri::AppHandle,
    registry: tauri::State<'_, JobCancelRegistry>,
    job_id: String,
    transcript_path: String,
    video_path: Option<String>,
    settings: AppSettings,
) -> Result<String, String> {
    check_window_paths(&app, &settings)?;
    let cancel = registry.register_brief_retry(&job_id)?;
    let sink: SinkHandle = TauriSink::handle(app.clone());

    let video_pb: Option<std::path::PathBuf> = video_path
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from);

    // A text changed in the app is what gets summarized (card 149).
    let records = app.state::<Arc<Records>>().inner().clone();
    let asked = std::path::PathBuf::from(&transcript_path);
    let edited = tauri::async_runtime::spawn_blocking(move || records.edited_input(&asked))
        .await
        .map_err(|e| format!("records task: {e}"))?;

    let result = brief_pipeline::run_brief_from_file(
        &sink,
        &job_id,
        std::path::Path::new(&transcript_path),
        video_pb.as_deref(),
        &settings,
        &cancel,
        &settings::OsSecretStore,
        &consent_gate(&app)?,
        edited,
    )
    .await;
    registry.finish_job(&format!("{job_id}:brief"));
    let pdf_path = result?;

    pdf_path
        .to_str()
        .map(str::to_string)
        .ok_or_else(|| "PDF path is not valid UTF-8".to_string())
}

/// The text of a finished record, to show and copy (see `record_text`).
#[tauri::command]
async fn read_record_text(
    app: tauri::AppHandle,
    item_id: String,
    path: String,
) -> Result<String, String> {
    let settings = settings::load(&app)?;
    let stored = stored_transcript(app, &item_id);
    record_text::read(&path, settings.output_dir.as_deref(), stored.as_deref())
}

/// The transcript the stored row of `item_id` names. The row may not be saved
/// yet, or the queue not readable: then only the results folder allows a file.
fn stored_transcript(app: tauri::AppHandle, item_id: &str) -> Option<String> {
    stored_row(app, item_id).and_then(|row| row["transcriptPath"].as_str().map(str::to_string))
}

fn stored_row(app: tauri::AppHandle, item_id: &str) -> Option<JsonValue> {
    load_ui_queue_state(app).ok().and_then(|state| {
        state
            .items
            .into_iter()
            .find(|item| item["id"].as_str() == Some(item_id))
    })
}

/// Runs one reading of the record store off the async threads.
async fn with_records<T: Send + 'static>(
    records: Arc<Records>,
    read: impl FnOnce(&RecordStore) -> Result<T, StoreError> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let store = records
            .store()
            .map_err(|_| format!("records-unavailable: {}", record_store::UNAVAILABLE))?;
        read(store).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("records task: {e}"))?
}

/// The records of a queue row, newest first.
#[tauri::command]
async fn list_records(
    records: tauri::State<'_, Arc<Records>>,
    item_id: String,
) -> Result<Vec<RecordSummary>, String> {
    with_records(records.inner().clone(), move |store| store.list(&item_id)).await
}

/// Which record a finished row shows (see `RecordStore::open_for_item`). The
/// path comes from the window, so only the `.txt` of a record is looked up.
#[tauri::command]
async fn open_record_for_item(
    app: tauri::AppHandle,
    records: tauri::State<'_, Arc<Records>>,
    item_id: String,
    track: u32,
    path: Option<String>,
) -> Result<Option<String>, String> {
    let settings = settings::load(&app)?;
    // The probe of the source of a text made before 3.0.
    let ffprobe = deps::resolve_tool_path(settings.ffmpeg_path.as_deref(), "ffprobe");
    let row = stored_row(app, &item_id);
    let ask = record_import::Ask {
        item_id,
        track,
        path,
        results: settings.output_dir,
        row,
    };
    record_import::record_for_item(records.inner().clone(), ask, ffprobe).await
}

#[tauri::command]
async fn read_record(
    records: tauri::State<'_, Arc<Records>>,
    record_id: String,
) -> Result<RecordDoc, String> {
    with_records(records.inner().clone(), move |store| store.read(&record_id)).await
}

/// The text of a record for the clipboard: `stamps` adds the time of each
/// paragraph; the labels are the window's words (see `plain_text`).
#[tauri::command]
async fn record_clipboard_text(
    records: tauri::State<'_, Arc<Records>>,
    record_id: String,
    stamps: bool,
    speaker_label: String,
    lost_label: String,
) -> Result<String, String> {
    with_records(records.inner().clone(), move |store| {
        store.clipboard_text(&record_id, stamps, &speaker_label, &lost_label)
    })
    .await
}

/// The system's "save as" window, opened here: no path comes from the page.
struct SaveDialog(tauri::AppHandle);

impl record_export::SaveChooser for SaveDialog {
    fn choose(
        &self,
        folder: Option<&std::path::Path>,
        name: &str,
        format: record_export::Format,
    ) -> Result<Option<std::path::PathBuf>, String> {
        use tauri_plugin_dialog::DialogExt;
        let mut dialog = self
            .0
            .dialog()
            .file()
            .add_filter(format.extension().to_uppercase(), &[format.extension()])
            .set_file_name(name);
        if let Some(window) = self.0.get_webview_window("main") {
            dialog = dialog.set_parent(&window);
        }
        if let Some(folder) = folder {
            dialog = dialog.set_directory(folder);
        }
        // Blocking is allowed here: the command runs this off the main thread.
        dialog
            .blocking_save_file()
            .map(|picked| picked.into_path().map_err(|e| format!("file dialog: {e}")))
            .transpose()
    }
}

/// Card 149: saves the record's current text as TXT, SRT, VTT or JSON. The path
/// of the saved file, or `null` when the window was closed.
#[tauri::command]
async fn export_record(
    app: tauri::AppHandle,
    records: tauri::State<'_, Arc<Records>>,
    record_id: String,
    format: record_export::Format,
    stamps: bool,
    speaker_label: String,
    lost_label: String,
) -> Result<Option<String>, String> {
    let records = records.inner().clone();
    // Only the folder to propose: an export does not wait on readable settings.
    let results = settings::load(&app).ok().and_then(|s| s.output_dir);
    let law = output_names::OutputLaw::for_app(&app);
    let saved = tauri::async_runtime::spawn_blocking(move || {
        let store = records
            .store()
            .map_err(|_| format!("records-unavailable: {}", record_store::UNAVAILABLE))?;
        let request = record_export::Request {
            record_id: &record_id,
            format,
            stamps,
            speaker_label: &speaker_label,
            lost_label: &lost_label,
            results: results.as_deref(),
        };
        record_export::export_record(store, &law, &request, &SaveDialog(app))
    })
    .await
    .map_err(|e| format!("export task: {e}"))??;
    Ok(saved.map(|path| path.to_string_lossy().into_owned()))
}

/// What "Update the text file in the folder" answers (card 160).
#[derive(serde::Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
enum TextFileUpdate {
    Written { path: String },
    /// The file was changed outside the app and is untouched; `path` is the offered new name.
    Changed { path: String },
}

/// Card 160: writes the record's current text into its text file in the folder, unless
/// that file was changed outside the app. Then nothing is written over it and a new
/// name is offered; `save_as_new` saves under that name.
#[tauri::command]
async fn update_record_text_file(
    records: tauri::State<'_, Arc<Records>>,
    record_id: String,
    stamps: bool,
    speaker_label: String,
    lost_label: String,
    save_as_new: bool,
) -> Result<TextFileUpdate, String> {
    let records = records.inner().clone();
    let done = tauri::async_runtime::spawn_blocking(move || {
        let store = records
            .store()
            .map_err(|_| format!("records-unavailable: {}", record_store::UNAVAILABLE))?;
        record_export::update_text_file(
            store,
            &record_id,
            stamps,
            &speaker_label,
            &lost_label,
            save_as_new,
        )
    })
    .await
    .map_err(|e| format!("update task: {e}"))??;
    let text = |path: std::path::PathBuf| path.to_string_lossy().into_owned();
    Ok(match done {
        record_export::Updated::Written(path) => TextFileUpdate::Written { path: text(path) },
        record_export::Updated::ChangedOutside { suggested } => {
            TextFileUpdate::Changed { path: text(suggested) }
        }
    })
}

/// "Delete audio" of a record: the sound goes, the text and its times stay.
#[tauri::command]
async fn delete_record_audio(
    app: tauri::AppHandle,
    records: tauri::State<'_, Arc<Records>>,
    record_id: String,
) -> Result<(), String> {
    let files =
        with_records(records.inner().clone(), move |store| store.delete_audio(&record_id)).await?;
    // The window may no longer open what is gone.
    record_retention_commands::forbid(&app, &files);
    Ok(())
}

/// One change of a record's text (card 154), made on the revision the page
/// read. No file of the result folder is touched.
#[tauri::command]
async fn apply_record_op(
    records: tauri::State<'_, Arc<Records>>,
    record_id: String,
    base_revision: i64,
    op: record_store::Op,
) -> Result<i64, String> {
    with_records(records.inner().clone(), move |store| {
        store.apply(&record_id, base_revision, op)
    })
    .await
}

/// The versions of a record: "Original", the snapshots, "Now" (card 159).
#[tauri::command]
async fn record_versions(
    records: tauri::State<'_, Arc<Records>>,
    record_id: String,
) -> Result<Vec<record_store::VersionInfo>, String> {
    with_records(records.inner().clone(), move |store| store.versions(&record_id)).await
}

/// One text of a record to compare with another.
#[tauri::command]
async fn record_version_body(
    records: tauri::State<'_, Arc<Records>>,
    record_id: String,
    version: record_store::VersionRef,
) -> Result<record_store::DocBody, String> {
    with_records(records.inner().clone(), move |store| {
        store.version_body(&record_id, version)
    })
    .await
}

/// A snapshot the window asks for: `manual` or `session-start`. `None`: the
/// state is already kept.
#[tauri::command]
async fn save_record_version(
    records: tauri::State<'_, Arc<Records>>,
    record_id: String,
    reason: String,
    label: Option<String>,
) -> Result<Option<i64>, String> {
    with_records(records.inner().clone(), move |store| {
        store.save_version(&record_id, &reason, label.as_deref())
    })
    .await
}

#[tauri::command]
async fn undo_record(
    records: tauri::State<'_, Arc<Records>>,
    record_id: String,
) -> Result<i64, String> {
    with_records(records.inner().clone(), move |store| store.undo(&record_id)).await
}

#[tauri::command]
async fn redo_record(
    records: tauri::State<'_, Arc<Records>>,
    record_id: String,
) -> Result<i64, String> {
    with_records(records.inner().clone(), move |store| store.redo(&record_id)).await
}

/// The file the player of a record may open (see `record_media`); it is allowed
/// to the asset protocol here, on each call. No path comes from the window.
#[tauri::command]
async fn open_record_media(
    app: tauri::AppHandle,
    records: tauri::State<'_, Arc<Records>>,
    record_id: String,
    sound_only: Option<bool>,
) -> Result<record_media::MediaAccess, String> {
    let records = records.inner().clone();
    let ffprobe = settings::load(&app)
        .ok()
        .and_then(|s| deps::resolve_tool_path(s.ffmpeg_path.as_deref(), "ffprobe"));
    let mut access = tauri::async_runtime::spawn_blocking(move || {
        let store = records
            .store()
            .map_err(|_| format!("records-unavailable: {}", record_store::UNAVAILABLE))?;
        record_media::open(store, &record_id, sound_only.unwrap_or(false), &|path| {
            app.asset_protocol_scope()
                .allow_file(path)
                .map_err(|e| format!("record media: {e}"))
        })
    })
    .await
    .map_err(|e| format!("records task: {e}"))??;
    // The store's own audio copy is made from the recognised sound and starts at 0.
    if let (Some(ffprobe), true) = (ffprobe, access.from != "copy") {
        access.sound_start_ms =
            record_playback::sound_start_ms(&ffprobe, std::path::Path::new(&access.path)).await;
    }
    Ok(access)
}

/// Makes a copy of a record's media the window can play (see `record_playback`).
#[tauri::command]
async fn make_playback_copy(
    app: tauri::AppHandle,
    records: tauri::State<'_, Arc<Records>>,
    record_id: String,
    sound_only: Option<bool>,
) -> Result<record_playback::Made, String> {
    let settings = settings::load(&app)?;
    let tool = |name: &str| {
        deps::resolve_tool_path(settings.ffmpeg_path.as_deref(), name)
            .ok_or_else(|| format!("record-copy-failed: {name} not found"))
    };
    record_playback::make_copy(
        records.inner().clone(),
        &record_id,
        sound_only.unwrap_or(false),
        &tool("ffmpeg")?,
        &tool("ffprobe")?,
        app.state::<CancellationToken>().inner(),
    )
    .await
}

/// The record was left: its playback copy is called off.
#[tauri::command]
fn cancel_playback_copy(record_id: String) {
    record_playback::cancel(&record_id);
}

/// Lets the window show each key frame, one file at a time (as the player's file
/// is allowed), and hands the frames over with the paths in the window's form.
fn allow_key_frames(
    app: &tauri::AppHandle,
    frames: Vec<record_store::KeyFrame>,
) -> Result<Vec<record_store::KeyFrame>, String> {
    let scope = app.asset_protocol_scope();
    frames
        .into_iter()
        .map(|frame| {
            let plain = api_folders::plain_path(&frame.path)
                .map_err(|_| "record-frames-failed: bad frame path".to_string())?;
            scope
                .allow_file(&plain)
                .map_err(|e| format!("record frames: {e}"))?;
            Ok(record_store::KeyFrame {
                ms: frame.ms,
                path: plain.to_string_lossy().into_owned(),
            })
        })
        .collect()
}

/// The key frames a record has and whether it has a video to make them from
/// (card 166). No path comes from the window.
#[tauri::command]
async fn record_key_frames(
    app: tauri::AppHandle,
    records: tauri::State<'_, Arc<Records>>,
    record_id: String,
) -> Result<record_frames::KeyFrames, String> {
    let (has_video, frames) = with_records(records.inner().clone(), move |store| {
        Ok((store.frames_source(&record_id)?.is_some(), store.key_frames(&record_id)?))
    })
    .await?;
    Ok(record_frames::KeyFrames {
        has_video,
        frames: allow_key_frames(&app, frames)?,
    })
}

/// "Show key frames": makes the frames of a record's video (see `record_frames`).
#[tauri::command]
async fn extract_record_frames(
    app: tauri::AppHandle,
    records: tauri::State<'_, Arc<Records>>,
    record_id: String,
) -> Result<record_frames::KeyFrames, String> {
    let settings = settings::load(&app)?;
    let ffmpeg = deps::resolve_tool_path(settings.ffmpeg_path.as_deref(), "ffmpeg")
        .ok_or_else(|| "record-frames-failed: ffmpeg not found".to_string())?;
    let frames = record_frames::extract(
        records.inner().clone(),
        &record_id,
        &ffmpeg,
        app.state::<CancellationToken>().inner(),
    )
    .await?;
    Ok(record_frames::KeyFrames {
        has_video: true,
        frames: allow_key_frames(&app, frames)?,
    })
}

/// "Cancel" while the key frames are made, or the record was left.
#[tauri::command]
fn cancel_record_frames(record_id: String) {
    record_frames::cancel(&record_id);
}

/// "Locate file…": the system's dialog, opened here, picks the moved original of
/// a record. `false` when the dialog was closed. No path comes from the window.
#[tauri::command]
async fn locate_record_media(
    app: tauri::AppHandle,
    records: tauri::State<'_, Arc<Records>>,
    record_id: String,
) -> Result<bool, String> {
    let settings = settings::load(&app)?;
    let ffprobe = deps::resolve_tool_path(settings.ffmpeg_path.as_deref(), "ffprobe");
    let records = records.inner().clone();
    let asked = record_id.clone();
    let was = with_records(records.clone(), move |store| store.original_of(&asked))
        .await?
        .ok_or_else(|| record_playback::NO_ORIGINAL.to_string())?;
    let dialog = tauri::async_runtime::spawn_blocking(move || {
        use tauri_plugin_dialog::DialogExt;
        let mut dialog = app
            .dialog()
            .file()
            .add_filter("Media", scan::MEDIA_EXTENSIONS);
        if let Some(window) = app.get_webview_window("main") {
            dialog = dialog.set_parent(&window);
        }
        if let Some(folder) = record_playback::start_folder(&was.path) {
            dialog = dialog.set_directory(folder);
        }
        dialog.blocking_pick_file()
    });
    let Some(picked) = dialog.await.map_err(|e| format!("file dialog: {e}"))? else {
        return Ok(false);
    };
    let picked = picked.into_path().map_err(|e| format!("file dialog: {e}"))?;
    record_playback::locate_original(records, &record_id, &picked, ffprobe.as_deref()).await?;
    Ok(true)
}

/// A saved summary (`.brief.json`), to show and copy (see `brief_result`).
#[tauri::command]
async fn read_brief_result(
    app: tauri::AppHandle,
    path: String,
) -> Result<brief_result::BriefResult, String> {
    let settings = settings::load(&app)?;
    let records = record_transcripts(app);
    brief_result::read(&path, settings.output_dir.as_deref(), &records)
}

/// The transcripts of the stored records. An unreadable queue only leaves the
/// results folder to allow a file.
fn record_transcripts(app: tauri::AppHandle) -> Vec<String> {
    load_ui_queue_state(app)
        .map(|state| {
            state
                .items
                .iter()
                .filter_map(|item| item["transcriptPath"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// A saved summary as plain text, for the clipboard; with `tasks`, its tasks only.
#[tauri::command]
async fn brief_result_clipboard(
    app: tauri::AppHandle,
    path: String,
    tasks: Option<bool>,
) -> Result<String, String> {
    let settings = settings::load(&app)?;
    let records = record_transcripts(app);
    let text = if tasks == Some(true) {
        brief_result::tasks_clipboard
    } else {
        brief_result::clipboard
    };
    text(&path, settings.output_dir.as_deref(), &records)
}

/// Where the summary of a record is saved; `null` when it has none.
#[tauri::command]
async fn find_brief_result(
    app: tauri::AppHandle,
    transcript_path: String,
) -> Result<Option<brief_result::BriefFiles>, String> {
    let settings = settings::load(&app)?;
    let records = record_transcripts(app);
    Ok(brief_result::find(
        &transcript_path,
        settings.output_dir.as_deref(),
        &records,
    ))
}

/// Generate a fresh bearer token, persist it, and restart the server if running.
#[tauri::command]
fn api_server_regenerate_token(
    app: tauri::AppHandle,
    supervisor: tauri::State<'_, ApiServerSupervisor>,
) -> Result<ApiServerInfo, String> {
    let mut s = settings::load(&app)?;
    s.api_server.bearer_token = api_server::generate_bearer_token();
    settings::save(&app, &s)?;
    supervisor.apply_settings(&app)?;
    build_api_server_info(&app, &supervisor)
}

#[cfg(desktop)]
fn focus_main_window(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    // Best-effort: each step helps with a different hidden state.
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

/// "Check the service" of Brief, with the settings given here, which need not be
/// saved yet.
#[tauri::command]
async fn check_brief_service(
    settings: AppSettings,
) -> Result<brief_pipeline::ServiceCheck, String> {
    brief_pipeline::check_service(&settings, &settings::OsSecretStore).await
}

/// Looks for one browser the user named, and reads its list of profiles only.
#[tauri::command]
fn detect_browser_profiles(
    browser: settings::CookiesFromBrowser,
) -> Result<youtube_signin::BrowserDiscovery, String> {
    youtube_signin::discover_profiles(browser, youtube_signin::browser_data_dir)
}

/// Ask yt-dlp about one public video with the browser and profile given here,
/// which need not be saved yet.
#[tauri::command]
async fn check_youtube_signin(
    app: tauri::AppHandle,
    browser: settings::CookiesFromBrowser,
    profile: Option<String>,
) -> Result<youtube_signin::SignInResult, String> {
    let mut s = settings::load(&app)?;
    s.cookies_from_browser = browser;
    s.cookies_profile = profile;
    youtube_signin::check_profile_is_listed(&s, youtube_signin::browser_data_dir)?;
    let yt_dlp = deps::resolve_tool_path(s.yt_dlp_path.as_deref(), "yt-dlp")
        .ok_or_else(|| "yt-dlp not found (needed for URLs)".to_string())?;
    let args = youtube_signin::check_args(&s);
    let cancel = app.state::<youtube_signin::RunningCheck>().start();
    youtube_signin::run_check(&yt_dlp, &args, youtube_signin::CHECK_TIMEOUT, &cancel).await
}

#[tauri::command]
fn cancel_youtube_signin_check(check: tauri::State<'_, youtube_signin::RunningCheck>) {
    check.cancel();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    // Must be the first plugin. A second process would overwrite the first one's
    // queue and settings and sweep its temp files; the plugin ends it before
    // `setup` runs and brings the running window forward instead.
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
        focus_main_window(app);
    }));
    // Cmd+Q of the default menu is AppKit's `terminate:`, which passes by
    // `ExitRequested`: an item of our own asks to exit, so typed text is saved.
    let builder = if cfg!(target_os = "macos") {
        builder
            .menu(|app| {
                let menu = tauri::menu::Menu::default(app)?;
                let first = menu.items()?.into_iter().next();
                if let Some(own) = first.as_ref().and_then(|item| item.as_submenu()) {
                    // Its last item is the predefined "Quit".
                    if let Some(last) = own.items()?.len().checked_sub(1) {
                        own.remove_at(last)?;
                    }
                    own.append(&tauri::menu::MenuItem::with_id(
                        app,
                        "quit",
                        format!("Quit {}", app.package_info().name),
                        true,
                        Some("CmdOrCtrl+Q"),
                    )?)?;
                }
                Ok(menu)
            })
            .on_menu_event(|app, event| {
                if event.id() == "quit" {
                    app.exit(0);
                }
            })
    } else {
        builder
    };
    builder
        .manage(JobCancelRegistry::default())
        .manage(CloseGuard::default())
        .manage(EditsGuard::default())
        .manage(CancellationToken::new())
        .manage(components::BusyRegistry::default())
        .manage(components::Operations::default())
        .manage(ApiServerSupervisor::new())
        .manage(HostGate::new())
        .manage(youtube_signin::RunningCheck::default())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            if let Some(log) = SessionLog::try_init(app.handle()) {
                app.manage(log);
            }
            // The record store (card 145). One that cannot be opened stays off.
            let records = match (app.path().app_data_dir(), app.path().app_local_data_dir()) {
                (Ok(data), Ok(local)) => Records::open(&data, &local),
                (Err(e), _) | (_, Err(e)) => Records::without_folder(e.to_string()),
            };
            let records = Arc::new(records);
            app.manage(records.clone());
            // Opening checks the whole database: not on the main thread.
            let handle = app.handle().clone();
            let to_sweep = records.clone();
            tauri::async_runtime::spawn_blocking(move || {
                if let Err(reason) = records.store() {
                    let line = format!("{} ({reason})", record_store::UNAVAILABLE);
                    session_log::try_append(&handle, None, "record", &line);
                }
            });
            // Card 165: folders no record owns are removed, lost sound is noted.
            record_retention_commands::sweep_on_start(app.handle(), to_sweep);
            // Temp folders of a crashed component update (card 111).
            components_commands::sweep_on_start(app.handle());
            // Restore a whisper folder whose replacement was interrupted (card 41).
            #[cfg(any(windows, target_os = "macos"))]
            if let Ok(bin) = tool_download::managed_bin_dir(app.handle()) {
                std::thread::spawn(move || tool_download::recover_interrupted_installs(&bin));
            }
            // Sweep orphaned v2t-work-* / v2t-subs-* dirs older than 2 h, but keep
            // work dirs still referenced by the persisted UI queue (TASK-Q2-6).
            // Off the main thread — does not block UI.
            let app_data = app.handle().path().app_data_dir().ok();
            let cleanup = temp_cleanup::prepare_startup_cleanup(
                app_data.as_deref(),
                std::env::temp_dir(),
            );
            std::thread::spawn(move || {
                let report = cleanup.run(std::time::SystemTime::now());
                if report.removed > 0 || report.errors > 0 || report.skipped_protected > 0 {
                    eprintln!(
                        "[v2t] temp cleanup: removed={} bytes_freed={} errors={} skipped_protected={}",
                        report.removed,
                        report.bytes_freed,
                        report.errors,
                        report.skipped_protected
                    );
                }
            });
            // M4: open the SQLite persistence DB and restore prior jobs/batches
            // (in-flight ones become "interrupted"). Must run before the server
            // starts accepting requests. M2: then bring up the REST API if enabled.
            // Best-effort — any failure is logged and never blocks GUI startup.
            let supervisor = app.state::<ApiServerSupervisor>();
            supervisor.init_persistence(&app.handle());
            // Card 220: the window shows the REST jobs as they go.
            let window_events = app.handle().clone();
            supervisor.jobs().set_listener(move |job| {
                let _ = window_events.emit("api-job-changed", &job);
            });
            if let Err(e) = supervisor.apply_settings(&app.handle()) {
                session_log::try_append(
                    &app.handle(),
                    None,
                    "api-server",
                    &format!("setup failed: {e}"),
                );
            }
            Ok(())
        })
        // Closing while work goes on is asked about first (card 97). A page
        // that does not answer, or a second close, closes without the answer.
        .on_window_event(|window, event| {
            let tauri::WindowEvent::CloseRequested { api, .. } = event else {
                return;
            };
            if window.label() != "main" {
                return;
            }
            // Card 154: what was typed is saved before anything else.
            if hold_for_edits(window.app_handle(), EditsGuard::on_close) {
                api.prevent_close();
                return;
            }
            let has_work = window.state::<JobCancelRegistry>().has_work();
            let guard = window.state::<CloseGuard>();
            match guard.on(CloseEvent::CloseRequested { has_work }) {
                CloseAction::Ask => {
                    // A question that cannot be asked must not hold the window.
                    if window.emit("close-while-busy", ()).is_err() {
                        guard.on(CloseEvent::Answered);
                        return;
                    }
                    api.prevent_close();
                    let window = window.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(close_guard::PAGE_SILENCE);
                        let guard = window.state::<CloseGuard>();
                        if guard.on(CloseEvent::SilenceElapsed) == CloseAction::Force {
                            force_close(window.clone());
                        }
                    });
                }
                CloseAction::Force => {
                    api.prevent_close();
                    force_close(window.clone());
                }
                CloseAction::Pass | CloseAction::Nothing => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            confirm_close,
            close_question_shown,
            close_question_stay,
            load_settings,
            save_settings,
            check_dependencies,
            scan_media_folder,
            expand_media_paths,
            open_result_file,
            browser_queue_job_finish,
            release_queue_job_slot,
            begin_browser_queue_job,
            cancel_queue_job,
            list_whisper_models,
            default_whisper_models_dir,
            download_whisper_model,
            default_documents_dir,
            download_media_tools,
            download_whisper_cli,
            detect_gpu,
            install_deno,
            session_log_append_ui,
            open_session_log,
            get_api_server_info,
            api_jobs_list,
            api_server_apply,
            api_server_regenerate_token,
            validate_gemini_model,
            estimate_ocr_batch,
            yt_dlp_version,
            save_failed_links,
            acquire_media_item,
            transcribe_artifact,
            discard_artifact,
            discard_temp_work_dir,
            load_ui_queue_state,
            ui_queue_unread_rows,
            save_ui_queue,
            resolve_castbox_channel,
            run_brief_for_item,
            read_record_text,
            list_records,
            open_record_for_item,
            read_record,
            record_clipboard_text,
            export_record,
            update_record_text_file,
            delete_record_audio,
            record_retention_commands::records_sizes,
            record_retention_commands::delete_record,
            record_retention_commands::delete_all_record_audio,
            record_retention_commands::count_unlisted_records,
            record_retention_commands::delete_unlisted_records,
            record_retention_commands::save_record_audio_again,
            apply_record_op,
            record_versions,
            record_version_body,
            save_record_version,
            undo_record,
            redo_record,
            record_edits_pending,
            record_edits_flushed,
            make_playback_copy,
            cancel_playback_copy,
            locate_record_media,
            record_key_frames,
            extract_record_frames,
            cancel_record_frames,
            open_record_media,
            read_brief_result,
            brief_result_clipboard,
            find_brief_result,
            pending_sends,
            grant_send_consent,
            revoke_send_consent,
            list_send_consents,
            detect_browser_profiles,
            check_youtube_signin,
            cancel_youtube_signin_check,
            check_brief_service,
            components_commands::components_statuses,
            components_commands::components_check,
            components_commands::components_update,
            components_commands::components_update_all,
            components_commands::components_cancel,
            components_commands::components_rollback,
            components_commands::components_remove,
            speakers_commands::separate_speakers,
            speakers_commands::cancel_speaker_separation,
            speaker_split_commands::propose_speaker_split,
            models_commands::models_statuses,
            models_commands::models_install,
            models_commands::models_cancel,
            models_commands::models_remove,
            models_commands::models_memory_advice,
            models_commands::models_language_hint
        ])
        .build(tauri::generate_context!())
        .unwrap_or_else(|e| {
            // Card 120: a readable message instead of a silent exit (most often: no WebView2).
            portable::report_startup_failure(&e.to_string());
            std::process::exit(1);
        })
        .run(|app_handle, event| {
            if let tauri::RunEvent::ExitRequested { code, api, .. } = event {
                // Card 154: an exit without a close of the window saves too.
                // A restart cannot be held back.
                if code != Some(tauri::RESTART_EXIT_CODE)
                    && hold_for_edits(app_handle, |edits| edits.on_exit(code.unwrap_or(0)))
                {
                    api.prevent_exit();
                    return;
                }
                app_handle.state::<CancellationToken>().cancel();
                // Not before ffmpeg of a playback copy is dead.
                record_playback::wait_idle(std::time::Duration::from_secs(5));
                if let Some(reg) = app_handle.try_state::<JobCancelRegistry>() {
                    reg.cancel_all();
                    // Card 156: not before the diarization process is dead.
                    reg.wait_for_separation(std::time::Duration::from_secs(5));
                }
            }
        });
}
