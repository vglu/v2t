use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

use crate::artifact;
use crate::audio_save;
use crate::brief_pipeline;
use crate::cancel_registry::JobCancelRegistry;
use crate::castbox;
use crate::phrase_snap;
use crate::speech_edges;
use crate::decode_plan::{DecodePlan, EngineKind};
use crate::deps;
use crate::effective_settings::{
    effective_settings, unmet_requests, Reason, ReasonCode, SourceKind,
};
use crate::media_info;
use crate::model_download;
use crate::net_pacing::{HostGate, PacingConfig};
use crate::output_names::{
    self, MediaPlan, MediaRequest, OutputLaw, TranscriptPlan, TranscriptRequest, TranscriptUse,
};
use crate::output_template;
use crate::pipeline;
use crate::record_audio;
use crate::record_store::{MadeBy, NewRecord, Records, SourceKindOfRecord, VoicesFrom};
use crate::transcript_cleanup::{RecordCue, RecordCues};
use crate::word_log::WordLog;
use crate::progress::{
    emit_result_file, JobEvent, QueueJobProgressEvent, ResultFileKind, SettingNotAppliedEvent,
    SinkHandle, SubtaskStatusEvent, TauriSink,
};
use crate::settings::{AppSettings, BriefFailPolicy, TranscriptionMode};
use crate::subs;
use crate::timed_transcript::{AsrProvenance, AudioShortfall};
use crate::timed_transcript::{
    sha256_file_hex, transcript_content_hash, write_transcript_pair, TimedTranscript,
};
use crate::transcribe;
use crate::whisper_local;
use crate::yt_dlp_args::{YtDlpArgs, YtDlpConfigFiles};
use crate::yt_dlp_error;
use crate::yt_dlp_metadata;
use tauri::Manager;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserTrackInfo {
    pub wav_path: String,
    pub transcript_path: String,
    pub skip_transcribe: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ProcessQueueItemOutcome {
    #[serde(rename = "done")]
    Done {
        #[serde(rename = "transcriptPath")]
        transcript_path: String,
        summary: String,
    },
    #[serde(rename = "browserPrepared")]
    BrowserPrepared {
        tracks: Vec<BrowserTrackInfo>,
        #[serde(rename = "workDir")]
        work_dir: String,
        #[serde(rename = "deleteAudioAfter")]
        delete_audio_after: bool,
        language: Option<String>,
        #[serde(rename = "whisperModelId")]
        whisper_model_id: String,
        #[serde(rename = "exportWebVtt")]
        export_webvtt: bool,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessQueueItemResult {
    pub transcript_path: String,
    pub summary: String,
    /// The Brief video that outlives the artifact, for a repeat of Brief.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brief_video: Option<String>,
    /// The language whisper chose itself when none was set (card 135).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detected_language: Option<String>,
}

/// The language local whisper detected, kept only when the record had none chosen (card 135).
/// `plan` is the decode plan of the track; the browser engine has none.
fn detected_language_for_record(
    plan: Option<&DecodePlan>,
    settings: &AppSettings,
    runs: &[crate::timed_transcript::AsrDecodeRun],
) -> Option<String> {
    let auto = settings
        .language
        .as_deref()
        .is_none_or(|l| l.trim().is_empty());
    if !auto || !plan.is_some_and(DecodePlan::is_local) {
        return None;
    }
    whisper_local::record_detected_language(runs)
}

/// Whether a job asks recognition for phrase times: only when there is a store
/// that can keep a record. REST has none.
fn asks_for_times(law: &OutputLaw) -> bool {
    law.records()
        .is_some_and(|records| records.unavailable().is_none())
}

/// The decode plan of a track: none for the in-app engine, which the Transcribe
/// stage answers with an error of its own; for the others an unknown model or a
/// missing catalog entry fails here.
fn decode_plan_for_track(
    settings: &AppSettings,
    vad_model: Option<&Path>,
) -> Result<Option<DecodePlan>, String> {
    match settings.transcription_mode {
        TranscriptionMode::BrowserWhisper => Ok(None),
        TranscriptionMode::HttpApi | TranscriptionMode::LocalWhisper => {
            DecodePlan::from_settings(settings, vad_model).map(Some)
        }
    }
}

/// All data produced by the Acquire stage that the Transcribe stage needs.
/// Serializes to camelCase so it can travel over Tauri IPC when using the
/// two-stage commands (`acquire_media_item` / `transcribe_artifact`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcquiredArtifact {
    pub work_dir: String,
    pub wav_paths: Vec<String>,
    /// Absolute paths to the source media files produced by yt-dlp / ffmpeg.
    pub source_media_files: Vec<String>,
    pub source_media_files_are_audio: bool,
    /// Remote enrichment fetched during Acquire; used by the info-sidecar writer.
    pub remote_media_info: Option<media_info::RemoteMediaFacts>,
    /// UTC date string (YYYY-MM-DD) used in output file names.
    pub date: String,
    pub display_label: String,
    pub n_tracks: u32,
    /// Approximate size of all wav files, for backpressure accounting (bytes).
    pub bytes_on_disk: u64,
    /// Path to a video file retained for the Brief frame-extraction stage.
    /// `None` when Brief is disabled or the source has no video track.
    #[serde(default)]
    pub video_for_brief: Option<String>,
    /// The video of a link the "keep video" setting saved, for the record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_video: Option<String>,
    /// Index-aligned with `wav_paths`: how much sound a track lacks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_shortfalls: Vec<Option<AudioShortfall>>,
}

fn select_brief_video(files: &[PathBuf], media_are_audio: bool) -> Option<String> {
    if media_are_audio {
        return None;
    }
    files
        .iter()
        .find(|p| p.is_file() && pipeline::is_probably_video(p))
        .map(|p| p.to_string_lossy().into_owned())
}

/// Run the Brief step and release the work directory only if the transcribe
/// stage goes on to succeed. After a cancelled Brief, or a failed one that fails
/// the job, the files stay for a retry.
async fn with_brief_work_dir<T>(
    work_dir: &Path,
    fail_policy: BriefFailPolicy,
    brief: impl std::future::Future<Output = Result<T, String>>,
) -> Result<T, String> {
    let result = brief.await;
    let stage_fails = matches!(&result, Err(e) if e == pipeline::JOB_CANCELLED_MSG
        || matches!(fail_policy, BriefFailPolicy::FailJob));
    if !stage_fails {
        let _ = artifact::release(work_dir);
    }
    result
}

async fn acquire_optional_step<T>(
    work_dir: &Path,
    cancel: &CancellationToken,
    sink: &SinkHandle,
    job_id: &str,
    step: impl std::future::Future<Output = T>,
) -> Result<T, String> {
    if !cancel.is_cancelled() {
        let result = step.await;
        if !cancel.is_cancelled() {
            return Ok(result);
        }
    }
    output_names::release_job_claims(job_id);
    if let Err(e) = artifact::release(work_dir) {
        pipeline::emit_pipeline_text(
            sink,
            job_id,
            "cleanup",
            &format!("Could not remove temporary work directory: {e}"),
        );
    }
    Err(pipeline::JOB_CANCELLED_MSG.to_string())
}

/// Result of the Acquire stage (stage A).
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AcquireOutcome {
    /// Normal path: wav produced, Transcribe stage (B) should follow.
    #[serde(rename = "ready")]
    Ready(AcquiredArtifact),
    /// Transcript already written (subtitle fast-path or vision OCR) — skip stage B.
    #[serde(rename = "completed")]
    Completed {
        #[serde(rename = "transcriptPath")]
        transcript_path: String,
        summary: String,
    },
    /// BrowserWhisper mode: WASM transcription in JS, then `browser_queue_job_finish`.
    #[serde(rename = "browserPrepared")]
    BrowserPrepared {
        tracks: Vec<BrowserTrackInfo>,
        #[serde(rename = "workDir")]
        work_dir: String,
        #[serde(rename = "deleteAudioAfter")]
        delete_audio_after: bool,
        language: Option<String>,
        #[serde(rename = "whisperModelId")]
        whisper_model_id: String,
        #[serde(rename = "exportWebVtt")]
        export_webvtt: bool,
    },
}

fn outcome_to_acquire(outcome: ProcessQueueItemOutcome) -> AcquireOutcome {
    match outcome {
        ProcessQueueItemOutcome::Done {
            transcript_path,
            summary,
        } => AcquireOutcome::Completed {
            transcript_path,
            summary,
        },
        ProcessQueueItemOutcome::BrowserPrepared {
            tracks,
            work_dir,
            delete_audio_after,
            language,
            whisper_model_id,
            export_webvtt,
        } => AcquireOutcome::BrowserPrepared {
            tracks,
            work_dir,
            delete_audio_after,
            language,
            whisper_model_id,
            export_webvtt,
        },
    }
}

pub(crate) fn emit_progress(sink: &SinkHandle, job_id: &str, phase: &str, message: &str) {
    sink.emit(JobEvent::QueueJobProgress(QueueJobProgressEvent {
        job_id: job_id.to_string(),
        phase: phase.to_string(),
        message: message.to_string(),
        subtask_index: None,
        subtask_total: None,
        subtask_percent: None,
    }));
}

/// Tells the window, the API and the log that a source holds less sound than it
/// states: the job goes on with what there is.
fn report_audio_shortfalls(sink: &SinkHandle, job_id: &str, shortfalls: &[Option<AudioShortfall>]) {
    let clock = |ms: u64| crate::timed_transcript::format_hms_secs(ms);
    for short in shortfalls.iter().flatten() {
        pipeline::emit_pipeline_text(
            sink,
            job_id,
            "audio",
            &format!(
                "Warning: the sound is shorter than the file says: {} of {}. The download may be incomplete.",
                clock(short.actual_ms),
                clock(short.expected_ms)
            ),
        );
        sink.emit(JobEvent::SettingNotApplied(SettingNotAppliedEvent {
            job_id: job_id.to_string(),
            reason: Reason {
                field: "audio",
                requested: (short.expected_ms / 1000).into(),
                effective: (short.actual_ms / 1000).into(),
                reason_code: ReasonCode::AudioShorterThanHeader,
            },
        }));
    }
}

/// Say what was asked for and this route of the job will not write.
pub(crate) fn report_unmet_requests(
    sink: &SinkHandle,
    job_id: &str,
    settings: &AppSettings,
    source: SourceKind,
) {
    for reason in unmet_requests(settings, source) {
        sink.emit(JobEvent::SettingNotApplied(SettingNotAppliedEvent {
            job_id: job_id.to_string(),
            reason,
        }));
    }
}

/// Emit one per-subtask status transition. UI listens for these to flip the
/// row icon between ▶ running / ✓ done / ⏭ skipped / ✗ error. `subtask_index`
/// is 1-based and matches the playlist index reported by `playlist-resolved`
/// (or simply `1` for single-video URLs).
fn emit_subtask_status(
    sink: &SinkHandle,
    job_id: &str,
    subtask_index: u32,
    status: &'static str,
    reason: Option<String>,
) {
    sink.emit(JobEvent::SubtaskStatus(SubtaskStatusEvent {
        job_id: job_id.to_string(),
        subtask_index,
        status,
        reason,
    }));
}

/// Report the files of one finished transcript. A sibling is named only when the
/// job's settings make it part of the result.
fn emit_transcript_files(
    sink: &SinkHandle,
    txt: &Path,
    vtt: bool,
    srt: Option<&Path>,
    info: bool,
) {
    emit_result_file(sink, ResultFileKind::Text, txt);
    if vtt {
        emit_result_file(sink, ResultFileKind::Subtitles, &txt.with_extension("vtt"));
    }
    if let Some(srt) = srt {
        emit_result_file(sink, ResultFileKind::Subtitles, srt);
    }
    if info {
        emit_result_file(
            sink,
            ResultFileKind::Info,
            &media_info::info_path_for_transcript(txt),
        );
    }
}

pub fn require_output_dir(settings: &AppSettings) -> Result<PathBuf, String> {
    let Some(ref dir) = settings.output_dir else {
        return Err("Choose output folder in Settings".to_string());
    };
    let t = dir.trim();
    if t.is_empty() {
        return Err("Choose output folder in Settings".to_string());
    }
    Ok(PathBuf::from(t))
}

fn validate_browser_transcript_paths(
    output_dir: &Path,
    tracks: &[BrowserTrackInfo],
) -> Result<(), String> {
    fs::create_dir_all(output_dir).map_err(|e| e.to_string())?;
    let out_canon = output_dir.canonicalize().map_err(|e| e.to_string())?;
    for t in tracks {
        let p = Path::new(&t.transcript_path);
        if !p.is_absolute() {
            return Err("Transcript path must be absolute".to_string());
        }
        let parent = p
            .parent()
            .ok_or_else(|| "Transcript path has no parent".to_string())?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let pc = parent.canonicalize().map_err(|e| e.to_string())?;
        if !pc.starts_with(&out_canon) {
            return Err("Transcript path escapes output folder".to_string());
        }
    }
    Ok(())
}

fn write_browser_track_result(
    track: &BrowserTrackInfo,
    result: &TimedTranscript,
    export_webvtt: bool,
) -> Result<(), String> {
    if track.skip_transcribe {
        return Ok(());
    }
    write_transcript_pair(Path::new(&track.transcript_path), result, export_webvtt)
        .map(|_| ())
        .map_err(|e| format!("Failed to write transcript pair: {e}"))
}

fn resolve_stable_checkpoint_dir(
    app: &tauri::AppHandle,
    wav_path: &Path,
    plan: &DecodePlan,
) -> Result<PathBuf, String> {
    let key = plan.checkpoint_key(wav_path)?;
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("app_data_dir: {e}"))?
        .join("chunk-checkpoints")
        .join(key);
    Ok(dir)
}

/// Write browser/WASM results as a transcript pair when `export_webvtt` is set.
pub fn finish_browser_queue_job_timed(
    app: &tauri::AppHandle,
    registry: &JobCancelRegistry,
    job_id: &str,
    tracks: &[BrowserTrackInfo],
    results: &[TimedTranscript],
    work_dir: &str,
    delete_audio_after: bool,
    output_dir: &Path,
    export_webvtt: bool,
) -> Result<ProcessQueueItemResult, String> {
    let sink: SinkHandle = TauriSink::handle(app.clone());
    finish_browser_queue_job_with_sink(
        &sink,
        registry,
        job_id,
        tracks,
        results,
        work_dir,
        delete_audio_after,
        output_dir,
        export_webvtt,
    )
}

fn finish_browser_queue_job_with_sink(
    sink: &SinkHandle,
    registry: &JobCancelRegistry,
    job_id: &str,
    tracks: &[BrowserTrackInfo],
    results: &[TimedTranscript],
    work_dir: &str,
    delete_audio_after: bool,
    output_dir: &Path,
    export_webvtt: bool,
) -> Result<ProcessQueueItemResult, String> {
    if tracks.len() != results.len() {
        return Err("tracks and results length mismatch".to_string());
    }
    let Some(cancel) = registry
        .token_for(job_id)
        .or_else(|| registry.token_for(&format!("{job_id}:transcribe")))
    else {
        return Err("Job is not active".to_string());
    };
    finish_browser_tracks(
        sink,
        &cancel,
        job_id,
        tracks,
        results,
        work_dir,
        delete_audio_after,
        output_dir,
        export_webvtt,
    )
}

fn browser_write_paths(tracks: &[BrowserTrackInfo]) -> Vec<&Path> {
    tracks
        .iter()
        .filter(|t| !t.skip_transcribe)
        .map(|t| Path::new(&t.transcript_path))
        .collect()
}

/// Write the browser (WASM) results to the reserved names.
#[allow(clippy::too_many_arguments)]
fn finish_browser_tracks(
    sink: &SinkHandle,
    cancel: &CancellationToken,
    job_id: &str,
    tracks: &[BrowserTrackInfo],
    results: &[TimedTranscript],
    work_dir: &str,
    delete_audio_after: bool,
    output_dir: &Path,
    export_webvtt: bool,
) -> Result<ProcessQueueItemResult, String> {
    if tracks.len() != results.len() {
        return Err("tracks and results length mismatch".to_string());
    }
    validate_browser_transcript_paths(output_dir, tracks)?;
    if cancel.is_cancelled() {
        return Err(pipeline::JOB_CANCELLED_MSG.to_string());
    }
    let claims = output_names::take_job_claims(job_id, &browser_write_paths(tracks)).ok_or_else(
        || "Browser transcript names are no longer reserved; retry transcription".to_string(),
    )?;

    let n_tracks = tracks.len();
    let writes = tracks.iter().zip(results).filter(|(t, _)| !t.skip_transcribe);
    for ((t, result), claim) in writes.zip(claims) {
        if cancel.is_cancelled() {
            return Err(pipeline::JOB_CANCELLED_MSG.to_string());
        }
        emit_progress(
            &sink,
            job_id,
            "save",
            &format!(
                "Writing transcript… ({})",
                Path::new(&t.transcript_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("file")
            ),
        );
        if cancel.is_cancelled() {
            return Err(pipeline::JOB_CANCELLED_MSG.to_string());
        }
        write_browser_track_result(t, result, export_webvtt)?;
        claim.commit();
    }
    if cancel.is_cancelled() {
        return Err(pipeline::JOB_CANCELLED_MSG.to_string());
    }

    let last_transcript = tracks
        .last()
        .ok_or_else(|| "No tracks".to_string())?
        .transcript_path
        .clone();

    let transcript_path = Path::new(&last_transcript)
        .canonicalize()
        .map_err(|e| e.to_string())?
        .to_str()
        .ok_or("Transcript path UTF-8")?
        .to_string();

    // Always remove the temp work dir after success. Kept media belongs in the
    // output folder (`keep_downloaded_audio` / `keep_downloaded_video`); leaving
    // `v2t-work-*` when `delete_audio_after` was false filled %TEMP%.
    let _ = delete_audio_after; // retained on BrowserPrepared for API compat
    let _ = artifact::release(Path::new(work_dir));

    let summary = if n_tracks == 1 {
        format!("Saved: {transcript_path}")
    } else {
        format!("Saved {n_tracks} transcript file(s); last: {transcript_path}")
    };
    emit_progress(&sink, job_id, "done", &summary);

    Ok(ProcessQueueItemResult {
        transcript_path,
        summary,
        brief_video: None,
        detected_language: None,
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn begin_browser_queue_job(
    law: &OutputLaw,
    sink: &SinkHandle,
    registry: &JobCancelRegistry,
    job_id: &str,
    job_index: u32,
    source: &str,
    display_label: &str,
    date: &str,
    settings: &AppSettings,
    tracks: &[BrowserTrackInfo],
) -> Result<Option<Vec<BrowserTrackInfo>>, String> {
    registry.ensure_browser_stage(job_id);
    let cancel = registry
        .token_for(&format!("{job_id}:transcribe"))
        .ok_or_else(|| pipeline::JOB_CANCELLED_MSG.to_string())?;
    if cancel.is_cancelled() {
        return Err(pipeline::JOB_CANCELLED_MSG.to_string());
    }
    if output_names::has_job_claims(job_id, &browser_write_paths(tracks)) {
        return Ok(None);
    }

    // Stop, failed transcription and app restart can leave the WAVs intact
    // without their in-memory name reservations.
    let out_dir = require_output_dir(settings)?;
    let wav_paths = tracks.iter().map(|t| t.wav_path.clone()).collect::<Vec<_>>();
    prepare_browser_tracks(
        law,
        sink,
        job_id,
        settings,
        &out_dir,
        display_label,
        date,
        job_index,
        source,
        &wav_paths,
        &cancel,
    )
    .map(Some)
}

/// Command line of the video download Brief takes its frames from.
pub(crate) fn build_brief_video_args(
    video_dest: &Path,
    source: &str,
    config_files: YtDlpConfigFiles,
) -> YtDlpArgs {
    let options = vec![
        "-f".to_string(),
        "bv*+ba/b".to_string(),
        "--merge-output-format".to_string(),
        "mp4".to_string(),
        "--no-playlist".to_string(),
        "-o".to_string(),
        video_dest.to_string_lossy().into_owned(),
    ];
    YtDlpArgs::for_source(options, config_files, source)
}

/// Stage A: source URL/file → normalized wav artifact (or Completed / BrowserPrepared).
/// Does not perform any transcription.
#[allow(clippy::too_many_arguments)]
pub async fn run_acquire_stage(
    app: tauri::AppHandle,
    sink: SinkHandle,
    job_id: String,
    job_index: u32,
    source: String,
    source_kind: String,
    display_label: String,
    settings: AppSettings,
    ffmpeg_path_override: Option<String>,
    yt_dlp_path_override: Option<String>,
    cancel: CancellationToken,
    gate: Option<&HostGate>,
    pacing: Option<&PacingConfig>,
    records: Option<Arc<Records>>,
) -> Result<AcquireOutcome, String> {
    crate::yt_dlp_args::check_url_source(&source, &source_kind)?;
    // Before any request: a link must not go out without the profile asked for.
    if source_kind == "url" || pipeline::is_http_url(&source) {
        crate::youtube_signin::check_profile_is_listed(
            &settings,
            crate::youtube_signin::browser_data_dir,
        )?;
    }
    let out_dir = require_output_dir(&settings)?;
    let law = OutputLaw::for_app(&app)
        .redoing(settings.redo_existing)
        .recording(records);

    // Vision fast-path: route image/document files before the audio pipeline.
    if crate::vision::is_vision_input(&source) {
        let outcome = crate::vision::run_vision_job(
            &sink,
            &job_id,
            job_index,
            &source,
            &display_label,
            &settings,
            &cancel,
            &law,
        )
        .await?;
        return Ok(outcome_to_acquire(outcome));
    }

    let _ffmpeg_pb = deps::resolve_tool_path(ffmpeg_path_override.as_deref(), "ffmpeg")
        .ok_or_else(|| crate::component_fault::missing("ffmpeg", "ffmpeg not found (settings or folder next to app)"))?;

    let date = Utc::now().format("%Y-%m-%d").to_string();

    emit_progress(
        &sink,
        &job_id,
        "prepare",
        "Preparing audio (yt-dlp / ffmpeg)…",
    );

    // Pre-resolve playlist metadata before download so the UI can render the
    // per-video subtask list (titles + clickable links) up-front. Best-effort:
    // any failure (private playlist, single video, no internet, yt-dlp version
    // mismatch) is logged and silently ignored — pipeline continues unchanged.
    //
    // Skip only URLs known to identify one video; ambiguous URLs must be resolved.
    //
    // When pre-resolve succeeds on a single-video URL (no entries), the raw JSON
    // is stashed for reuse by the media-info step below.
    let mut pre_resolve_single_json: Option<String> = None;
    let mut resolved_info = None;
    // The title of a single video, when a step saw it; names the record (card 146).
    let mut seen_title: Option<String> = None;
    if (source_kind == "url" || pipeline::is_http_url(&source))
        && !(yt_dlp_metadata::is_single_item_url(&source) && is_one_video_url(&source))
        && !cancel.is_cancelled()
    {
        if let Some(yt_dlp) = deps::resolve_tool_path(yt_dlp_path_override.as_deref(), "yt-dlp") {
            match yt_dlp_metadata::resolve_playlist_metadata(
                &yt_dlp,
                &source,
                settings.cookies_arg().as_deref(),
                settings.yt_dlp_js_runtimes.as_deref(),
                settings.yt_dlp_config_files(),
                &cancel,
                gate,
                pacing,
            )
            .await
            {
                Ok(result) => {
                    let subtasks = yt_dlp_metadata::entries_to_subtasks(&result.info);
                    if !subtasks.is_empty() {
                        let payload = yt_dlp_metadata::PlaylistResolvedPayload {
                            job_id: job_id.clone(),
                            playlist_title: result.info.title.clone(),
                            subtasks,
                        };
                        let title_str = result
                            .info
                            .title
                            .as_deref()
                            .map(|t| format!(" \"{t}\""))
                            .unwrap_or_default();
                        let n_subtasks = payload.subtasks.len();
                        sink.emit(JobEvent::PlaylistResolved(payload));
                        emit_progress(
                            &sink,
                            &job_id,
                            "playlist",
                            &format!("Resolved playlist{title_str} ({n_subtasks} videos)",),
                        );
                    } else {
                        // Single-video URL: stash raw JSON for media-info reuse.
                        pre_resolve_single_json = Some(result.raw_json);
                        seen_title.clone_from(&result.info.title);
                    }
                    resolved_info = Some(result.info);
                }
                Err(e) => {
                    pipeline::emit_pipeline_text(
                        &sink,
                        &job_id,
                        "yt-dlp-meta",
                        &format!("Pre-resolve skipped: {e}"),
                    );
                }
            }
        }
    }

    if cancel.is_cancelled() {
        return Err(pipeline::JOB_CANCELLED_MSG.to_string());
    }

    let video_target = video_target_for_job(
        &law,
        &settings,
        &out_dir,
        &display_label,
        &date,
        job_index,
        &source,
        &source_kind,
    )?;

    // K (Wave 5): YouTube subtitle fast-path. When the user has opted in and the
    // video has manual subs in a priority language, fetch the SRT directly and
    // skip download + Whisper. Only use it when the source is known to be single.
    // D5: when Brief is enabled, disable this fast-path so we always get audio
    // (and thus a proper VTT) + a video file for frame extraction.
    if let Some(outcome) = try_resolved_subs_fast_path(
        &law,
        &sink,
        &job_id,
        job_index,
        &source,
        &source_kind,
        &display_label,
        &date,
        &settings,
        &out_dir,
        yt_dlp_path_override.as_deref(),
        resolved_info.as_ref(),
        &cancel,
        gate,
        pacing,
        &mut seen_title,
    )
    .await?
    {
        return Ok(outcome_to_acquire(outcome));
    }

    let audio_format_for_yt_dlp = if settings.keep_downloaded_audio
        && (source_kind == "url" || pipeline::is_http_url(&source))
    {
        Some(settings.downloaded_audio_format)
    } else {
        None
    };

    if castbox::is_castbox_channel_url(&source) {
        return Err(
            "Castbox channel URLs must be expanded in the Links box (Add URLs) — \
they cannot be downloaded as a single yt-dlp playlist"
                .to_string(),
        );
    }

    let prep = pipeline::prepare_media_audio(
        Some((&sink, job_id.as_str())),
        source.clone(),
        source_kind.clone(),
        ffmpeg_path_override.clone(),
        yt_dlp_path_override.clone(),
        settings.yt_dlp_js_runtimes.clone(),
        settings.cookies_arg(),
        settings.yt_dlp_config_files(),
        &cancel,
        settings.keep_downloaded_video,
        video_target,
        audio_format_for_yt_dlp,
        gate,
        pacing,
    )
    .await?;

    if prep.wav_paths.is_empty() {
        return Err("No WAV paths produced".to_string());
    }

    let n_tracks = prep.wav_paths.len() as u32;

    let work_dir = PathBuf::from(&prep.wav_paths[0])
        .parent()
        .map(Path::to_path_buf)
        .ok_or("WAV path has no parent")?;

    let save_audio = save_downloaded_audio(
        &sink,
        &job_id,
        &prep.source_media_files,
        prep.source_media_files_are_audio,
        &source,
        &source_kind,
        &display_label,
        &date,
        job_index,
        n_tracks,
        &settings,
        &out_dir,
        ffmpeg_path_override.as_deref(),
        &cancel,
        &law,
        &audio_save::SystemFfmpeg,
    );

    // Optional remote enrichment for *.info.json (single URL only; best-effort).
    // When pre-resolve already fetched metadata for this URL (single-video case),
    // reuse that JSON to avoid a redundant --dump-json round-trip.
    let fetch_media_info = async {
        if !settings.keep_media_info {
            // Nothing is asked for this: only what was already seen.
            return seen_title.map(|title| media_info::RemoteMediaFacts {
                original_title: Some(title),
                ..Default::default()
            });
        }
        if !(source_kind == "url" || pipeline::is_http_url(&source))
            || subs::is_pure_playlist_url(&source)
            || cancel.is_cancelled()
        {
            return None;
        }
        if let Some(json) = &pre_resolve_single_json {
            if let Ok(facts) = media_info::parse_remote_facts_from_json(json) {
                return Some(facts);
            }
        }
        let yt_dlp = deps::resolve_tool_path(yt_dlp_path_override.as_deref(), "yt-dlp")?;
        match media_info::fetch_remote_facts(
            &yt_dlp,
            &source,
            settings.cookies_arg().as_deref(),
            settings.yt_dlp_js_runtimes.as_deref(),
            settings.yt_dlp_config_files(),
            &cancel,
            gate,
            pacing,
        )
        .await
        {
            Ok(facts) => Some(facts),
            Err(e) => {
                pipeline::emit_pipeline_text(
                    &sink,
                    &job_id,
                    "info",
                    &format!("Media info: yt-dlp enrichment skipped ({e}). Writing local fields only."),
                );
                None
            }
        }
    };

    let prepare_browser = async {
        prepare_browser_tracks(
            &law,
            &sink,
            &job_id,
            &settings,
            &out_dir,
            &display_label,
            &date,
            job_index,
            &source,
            &prep.wav_paths,
            &cancel,
        )
    };

    // ── Brief: download video to work_dir when needed for frame extraction ────
    // Brief needs a video file but the user may not want it saved permanently.
    // Reuse a first-pass video when possible; otherwise download a temporary copy.
    let prepare_brief_video = async {
        if !settings.generate_brief {
            return None;
        }
        if !(source_kind == "url" || pipeline::is_http_url(&source)) {
            return prep
                .source_media_files
                .iter()
                .find(|p| pipeline::is_probably_video(p))
                .map(|p| p.to_string_lossy().into_owned());
        }
        if settings.keep_downloaded_video {
            let prepared_video = prep
                .kept_video
                .as_ref()
                .filter(|p| p.is_file())
                .map(|p| p.to_string_lossy().into_owned())
                .or_else(|| {
                    select_brief_video(
                        &prep.source_media_files,
                        prep.source_media_files_may_be_audio_only,
                    )
                });
            if prepared_video.is_some() {
                return prepared_video;
            }
        }
        let yt_dlp = deps::resolve_tool_path(yt_dlp_path_override.as_deref(), "yt-dlp")?;
        emit_progress(
            &sink,
            &job_id,
            "brief-video",
            "Downloading video for Brief frame extraction…",
        );
        let video_dest = work_dir.join("brief_video.mp4");
        let yt_args =
            build_brief_video_args(&video_dest, &source, settings.yt_dlp_config_files());
        if pipeline::run_yt_dlp_with_timeout(
            &yt_dlp,
            &yt_args,
            std::time::Duration::from_secs(600),
            &cancel,
        )
        .await
        .is_ok()
            && video_dest.is_file()
        {
            Some(video_dest.to_string_lossy().into_owned())
        } else {
            pipeline::emit_pipeline_text(
                &sink,
                &job_id,
                "brief-video-warn",
                "Video download for Brief failed — generating brief without screenshots.",
            );
            None
        }
    };

    finish_acquire(
        &prep,
        &work_dir,
        &settings,
        &date,
        &display_label,
        &cancel,
        &sink,
        &job_id,
        save_audio,
        fetch_media_info,
        prepare_browser,
        prepare_brief_video,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn finish_acquire(
    prep: &pipeline::PrepareAudioResult,
    work_dir: &Path,
    settings: &AppSettings,
    date: &str,
    display_label: &str,
    cancel: &CancellationToken,
    sink: &SinkHandle,
    job_id: &str,
    save_audio: impl std::future::Future<Output = ()>,
    fetch_media_info: impl std::future::Future<Output = Option<media_info::RemoteMediaFacts>>,
    prepare_browser: impl std::future::Future<Output = Result<Vec<BrowserTrackInfo>, String>>,
    prepare_brief_video: impl std::future::Future<Output = Option<String>>,
) -> Result<AcquireOutcome, String> {
    report_audio_shortfalls(sink, job_id, &prep.audio_shortfalls);
    // Until an outcome names the directory, nothing else would ever remove it.
    let guard = artifact::WorkDirGuard::new(work_dir.to_path_buf());
    if settings.keep_downloaded_audio {
        acquire_optional_step(work_dir, cancel, sink, job_id, save_audio).await?;
    }
    let remote_media_info =
        acquire_optional_step(work_dir, cancel, sink, job_id, fetch_media_info).await?;

    if matches!(
        settings.transcription_mode,
        TranscriptionMode::BrowserWhisper
    ) {
        report_unmet_requests(sink, job_id, settings, SourceKind::File);
        let prepared = acquire_optional_step(work_dir, cancel, sink, job_id, async {
            let tracks = prepare_browser.await?;
            if !cancel.is_cancelled() {
                emit_progress(
                    sink,
                    job_id,
                    "browser",
                    "Prepared for in-app (WASM) transcription…",
                );
            }
            Ok::<_, String>(AcquireOutcome::BrowserPrepared {
                tracks,
                work_dir: work_dir.to_string_lossy().into_owned(),
                delete_audio_after: settings.delete_audio_after,
                language: settings.language.clone(),
                whisper_model_id: settings.whisper_model.clone(),
                export_webvtt: settings.export_webvtt,
            })
        })
        .await??;
        guard.into_kept();
        return Ok(prepared);
    }

    let bytes_on_disk: u64 = prep
        .wav_paths
        .iter()
        .filter_map(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .sum();
    let video_for_brief =
        acquire_optional_step(work_dir, cancel, sink, job_id, prepare_brief_video).await?;

    guard.into_kept();
    Ok(AcquireOutcome::Ready(AcquiredArtifact {
        work_dir: work_dir.to_string_lossy().into_owned(),
        wav_paths: prep.wav_paths.clone(),
        source_media_files: prep
            .source_media_files
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
        source_media_files_are_audio: prep.source_media_files_are_audio,
        remote_media_info,
        date: date.to_owned(),
        display_label: display_label.to_owned(),
        n_tracks: prep.wav_paths.len() as u32,
        bytes_on_disk,
        video_for_brief,
        audio_shortfalls: prep.audio_shortfalls.clone(),
        kept_video: prep
            .kept_video
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
    }))
}

/// Journal line for a track whose audio already has a finished transcript. Only
/// the file name: folders may carry people's names.
fn reused_result_line(track: u32, n_tracks: u32, existing: &Path) -> String {
    format!(
        "Track {track}/{n_tracks}: used the finished result of another file with the same audio: \
         {} (not transcribed again)",
        existing
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("existing transcript")
    )
}

#[cfg(test)]
mod reused_result_tests {
    use super::*;

    #[test]
    fn journal_says_the_result_of_another_file_was_used() {
        let existing = Path::new("people").join("Ivan Petrov").join("Call.txt");
        assert_eq!(
            reused_result_line(1, 2, &existing),
            "Track 1/2: used the finished result of another file with the same audio: \
             Call.txt (not transcribed again)"
        );
    }
}

/// How a transcribe stage failed, and what survived it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StageFailure {
    pub message: String,
    pub cancelled: bool,
    /// Set when every track was written and only a later step failed.
    pub transcript_path: Option<String>,
    pub artifact: artifact::Presence,
}

impl StageFailure {
    pub fn new(
        message: String,
        completed_transcript: Option<PathBuf>,
        files: &AcquiredArtifact,
    ) -> Self {
        StageFailure {
            cancelled: message == pipeline::JOB_CANCELLED_MSG,
            transcript_path: completed_transcript.map(|p| p.to_string_lossy().into_owned()),
            artifact: artifact::presence(files),
            message,
        }
    }
}

/// The video the screenshots of a track come from. With several tracks only the
/// track's own source will do: another track's pictures are not its pictures.
fn track_video(artifact: &AcquiredArtifact, track: u32) -> Option<PathBuf> {
    let video = artifact
        .video_for_brief
        .as_deref()
        .filter(|s| !s.is_empty())?;
    if artifact.wav_paths.len() <= 1 {
        return Some(PathBuf::from(video));
    }
    artifact
        .source_media_files
        .get((track as usize).checked_sub(1)?)
        .map(PathBuf::from)
        .filter(|path| pipeline::is_probably_video(path))
}

/// Brief post-step of the transcribe stage. All transcripts are written by now;
/// `completed_transcript` receives the path so a failure here does not lose it.
async fn finish_brief(
    sink: &SinkHandle,
    job_id: &str,
    work_dir: &Path,
    fail_policy: BriefFailPolicy,
    transcript: &Path,
    completed_transcript: &mut Option<PathBuf>,
    brief: impl std::future::Future<Output = Result<PathBuf, String>>,
) -> Result<(), String> {
    *completed_transcript = Some(transcript.to_path_buf());
    match with_brief_work_dir(work_dir, fail_policy, brief).await {
        Ok(pdf) => {
            emit_progress(
                sink,
                job_id,
                "brief-ok",
                &format!("Brief saved: {}", pdf.display()),
            );
        }
        Err(e) if e == pipeline::JOB_CANCELLED_MSG => {
            return Err(e);
        }
        Err(e) => match fail_policy {
            BriefFailPolicy::FailJob => {
                emit_progress(sink, job_id, "brief-error", &format!("Brief failed: {e}"));
                return Err(format!("Brief generation failed: {e}"));
            }
            BriefFailPolicy::KeepTranscript => {
                // Soft fail: transcript is kept, PDF is not generated.
                pipeline::emit_pipeline_text(
                    sink,
                    job_id,
                    "brief-warn",
                    &format!("Brief generation failed (transcript is kept): {e}"),
                );
            }
        },
    }
    Ok(())
}

/// Stage B: wav artifact → txt/vtt/info.json. Does not call yt-dlp.
#[allow(clippy::too_many_arguments)]
pub async fn run_transcribe_stage(
    app: tauri::AppHandle,
    sink: SinkHandle,
    job_id: String,
    job_index: u32,
    source: String,
    source_kind: String,
    artifact: AcquiredArtifact,
    settings: AppSettings,
    ffmpeg_path_override: Option<String>,
    cancel: CancellationToken,
    completed_transcript: &mut Option<PathBuf>,
    records: Option<Arc<Records>>,
) -> Result<ProcessQueueItemResult, String> {
    let out_dir = require_output_dir(&settings)?;
    let law = OutputLaw::for_app(&app)
        .redoing(settings.redo_existing)
        .recording(records);
    let ffmpeg_pb = deps::resolve_tool_path(ffmpeg_path_override.as_deref(), "ffmpeg")
        .ok_or_else(|| crate::component_fault::missing("ffmpeg", "ffmpeg not found (settings or folder next to app)"))?;

    let work_dir = PathBuf::from(&artifact.work_dir);
    let lang = settings.language.as_deref();
    let n_tracks = artifact.n_tracks;
    let date = &artifact.date;
    let display_label = &artifact.display_label;
    let remote_media_info = artifact.remote_media_info.clone();

    // Track number and transcript, one for every track.
    let mut transcripts: Vec<(u32, PathBuf)> = Vec::new();
    // One for the job: after a failed run on the graphics card the other tracks do not try it.
    let acceleration = crate::whisper_accel::Acceleration::new(settings.whisper_acceleration);
    // The language of the first track transcribed here with "auto" (card 135).
    let mut detected_language: Option<String> = None;
    // One for the job: a provider that refused times (HTTP) is not asked again by its other tracks.
    let times_refused = crate::decode_plan::TimesRefused::default();

    for (ti, wav_s) in artifact.wav_paths.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(pipeline::JOB_CANCELLED_MSG.to_string());
        }
        let wav_path = Path::new(wav_s);
        let track = pipeline::normalized_track_number(wav_path, ti);

        let plan = plan_transcript_track(
            &law,
            &sink,
            &job_id,
            &settings,
            &out_dir,
            display_label,
            date,
            job_index,
            track,
            n_tracks,
            &source,
            settings.keep_media_info,
        )?;
        let dest_path = plan.names.txt.clone();
        if plan.skip {
            transcripts.push((track, dest_path));
            continue;
        }

        // TASK-ASR-L5: skip when another output already covers the same source media bytes.
        let source_hash = sha256_file_hex(wav_path).ok();
        if let Some(hash) = source_hash.as_deref().filter(|_| !settings.redo_existing) {
            if let Some(existing) = law.find_same_audio(
                &out_dir,
                hash,
                settings.export_webvtt,
                lang,
            )? {
                emit_progress(
                    &sink,
                    &job_id,
                    "transcribe",
                    &reused_result_line(track, n_tracks, &existing),
                );
                emit_subtask_status(
                    &sink,
                    &job_id,
                    track,
                    "skipped",
                    Some("duplicate sourceContentHash".to_string()),
                );
                emit_transcript_files(
                    &sink,
                    &existing,
                    settings.export_webvtt,
                    None,
                    settings.keep_media_info,
                );
                transcripts.push((track, existing));
                continue;
            }
        }

        emit_progress(
            &sink,
            &job_id,
            "transcribe",
            &format!("Transcribing track {track}/{n_tracks} (splitting if file is large)…",),
        );
        emit_subtask_status(&sink, &job_id, track, "running", None);

        let vad_model = if settings.transcription_mode == TranscriptionMode::LocalWhisper {
            whisper_local::locate_vad_model(&app)
        } else {
            None
        };
        // The key, every launch and the provenance of this track come from one plan.
        // A job with a record also asks for phrase times (card 147).
        let keep_timings = asks_for_times(&law);
        let decode_plan = decode_plan_for_track(&settings, vad_model.as_deref())?
            .map(|plan| plan.keeping_timings(keep_timings));

        // Words of the cues built below, for the record.
        let mut words = WordLog::default();
        let transcribe_result: Result<transcribe::TimedTranscribeOutcome, String> =
            match decode_plan.as_ref() {
                None => Err(crate::decode_plan::BROWSER_HAS_NO_PLAN.to_string()),
                Some(track_plan) => {
                    let checkpoint_dir = resolve_stable_checkpoint_dir(&app, wav_path, track_plan)?;
                    match track_plan.kind() {
                EngineKind::Http => match track_plan.http_launch() {
                    Some(mut launch) => {
                        launch.times_refused = times_refused.clone();
                        let (result, built) =
                            crate::word_log::capture(transcribe::transcribe_wav_maybe_split(
                                wav_path,
                                &ffmpeg_pb,
                                &work_dir,
                                &checkpoint_dir,
                                &launch,
                                &settings.api_key,
                                &cancel,
                            ))
                            .await;
                        words = built;
                        result
                    }
                    None => Err("Decode plan has no HTTP launch".to_string()),
                },
                EngineKind::Local => {
                    async {
                        let models_dir = model_download::resolve_models_dir(
                            &app,
                            settings.whisper_models_dir.as_deref(),
                        )?;
                        std::fs::create_dir_all(&models_dir)
                            .map_err(|e| format!("create models dir: {e}"))?;
                        let label_speakers = track_plan.tdrz();
                        if settings.label_speakers
                            && settings.export_webvtt
                            && !label_speakers
                        {
                            pipeline::emit_pipeline_text(
                                &sink,
                                &job_id,
                                "speakers",
                                "Speaker labels skipped: tinydiarize is English-only (needs language = English). WebVTT timed cues are still written; only Person 1/2 tags are omitted. Transcription continues with your selected language/model.",
                            );
                        }
                        let launch = track_plan
                            .whisper_launch(&models_dir)
                            .ok_or_else(|| "Decode plan has no whisper launch".to_string())?;
                        let entry = launch.model;
                        let model_path = launch.model_path.clone();
                        if label_speakers {
                            if !model_path.is_file() {
                                return Err(
                                    "Speaker labels require model 'small.en-tdrz' (ggml-small.en-tdrz.bin). Download it from Settings → Whisper models, then retry."
                                        .to_string(),
                                );
                            }
                            if !model_download::file_matches_entry(&model_path, entry)? {
                                return Err(format!(
                                    "Model file {} failed its checksum. Delete it and download again.",
                                    model_path.display()
                                ));
                            }
                        } else if !model_path.is_file() {
                            emit_progress(
                                &sink,
                                &job_id,
                                "model",
                                &format!(
                                    "Downloading ggml model '{}' (~{} MiB)…",
                                    entry.id, entry.size_mib()
                                ),
                            );
                            model_download::download_whisper_model_file_cancellable(
                                &sink, entry, &models_dir, &cancel,
                            )
                            .await?;
                        } else if !model_download::file_matches_entry(&model_path, entry)? {
                            return Err(format!(
                                "Model file {} failed its checksum. Delete it and download again.",
                                model_path.display()
                            ));
                        }
                        let cli =
                            deps::resolve_whisper_cli_path_for(
                                settings.whisper_cli_path.as_deref(),
                                settings.whisper_acceleration,
                            )
                                .ok_or_else(|| {
                                    crate::component_fault::missing("whisper-cli", "whisper-cli not found. Build whisper.cpp, set path in Settings, or place whisper-cli (or main) next to the app.")
                                })?;
                        let (result, built) = crate::word_log::capture(
                            whisper_local::transcribe_wav_maybe_split_whisper(
                                wav_path,
                                &cli,
                                &launch,
                                &ffmpeg_pb,
                                &work_dir,
                                &checkpoint_dir,
                                &cancel,
                                &sink,
                                &app,
                                &job_id,
                                &acceleration,
                            ),
                        )
                        .await;
                        words = built;
                        result
                    }
                    .await
                }
                    }
                }
            };

        let mut outcome = match transcribe_result {
            Ok(t) => t,
            Err(e) => {
                // Cancellations are not "errors" from the subtask's perspective — the
                // queue is being torn down. Don't flip the row to ✗.
                if e != pipeline::JOB_CANCELLED_MSG {
                    emit_subtask_status(&sink, &job_id, track, "error", Some(e.clone()));
                }
                return Err(e);
            }
        };

        if detected_language.is_none() {
            detected_language = detected_language_for_record(
                decode_plan.as_ref(),
                &settings,
                &outcome.asr_decode_runs,
            );
        }

        let info_doc = if settings.keep_media_info {
            let local = artifact
                .source_media_files
                .get(ti)
                .map(|p| media_info::local_media_facts(Path::new(p)));
            let title_for_info = remote_media_info
                .as_ref()
                .and_then(|r| r.original_title.as_deref())
                .filter(|s| !s.is_empty())
                .unwrap_or(display_label.as_str());
            let provenance = decode_plan.as_ref().map(|p| AsrProvenance {
                audio_shortfall: artifact.audio_shortfalls.get(ti).copied().flatten(),
                ..p.provenance(&outcome.asr_decode_runs)
            });
            Some(media_info::build_document_with_asr(
                title_for_info,
                &source,
                &source_kind,
                date,
                lang,
                &job_id,
                track,
                n_tracks,
                &dest_path,
                settings.export_webvtt,
                local,
                remote_media_info.clone(),
                outcome.asr_loop_quality.clone(),
                outcome.asr_vad.clone(),
                outcome.asr_cue_quality.clone(),
                provenance,
                Some(transcript_content_hash(&outcome.transcript.text)),
                source_hash.clone(),
            ))
        } else {
            None
        };
        let recognized = Recognized {
            cues: outcome.record_cues.take(),
            transcript: outcome.transcript,
            words,
        };
        let facts = RecognizedTrack {
            queue_item_id: &job_id,
            track,
            n_tracks,
            title: record_title(
                display_label,
                remote_media_info.as_ref().and_then(|r| r.original_title.as_deref()),
                n_tracks,
            ),
            source: &source,
            source_kind: &source_kind,
            settings: &settings,
            decode_plan: decode_plan.as_ref(),
            runs: &outcome.asr_decode_runs,
            duration_ms: wav_duration_ms(wav_path),
            // With several tracks the one kept path is not known to be this one's.
            kept_video: artifact
                .kept_video
                .as_deref()
                .filter(|_| artifact.wav_paths.len() == 1),
            vad: outcome.asr_vad.as_ref().is_some_and(|vad| vad.enabled),
            audio: Some(record_audio::AudioSource {
                input: wav_path,
                ffmpeg: &ffmpeg_pb,
                run: &audio_save::SystemFfmpeg,
                cancel: &cancel,
            }),
        };
        let stop = decode_plan
            .as_ref()
            .is_some_and(DecodePlan::is_local)
            .then_some(&cancel);
        publish_recognized_track(&law, &sink, plan, facts, recognized, info_doc.as_ref(), stop)
            .await?;

        // Cleanup stable checkpoints only after the required output pair is saved.
        if let Some(dir) = outcome.chunk_checkpoint_dir.as_ref() {
            crate::chunk_loop::cleanup_chunk_checkpoints(dir);
        }

        emit_subtask_status(&sink, &job_id, track, "done", None);
        transcripts.push((track, dest_path));
    }

    let transcript_path = transcripts
        .last()
        .ok_or("No transcript written")?
        .1
        .canonicalize()
        .map_err(|e| e.to_string())?
        .to_str()
        .ok_or("Transcript path UTF-8")?
        .to_string();

    // ── Brief post-step (soft fail) ───────────────────────────────────────────
    let written: Vec<brief_pipeline::TrackBrief> = transcripts
        .iter()
        .map(|(track, path)| brief_pipeline::TrackBrief {
            transcript: path.canonicalize().unwrap_or_else(|_| path.clone()),
            video: track_video(&artifact, *track),
            edited: law
                .records()
                .and_then(|records| records.edited_input(path)),
        })
        .collect();
    // A silent text gets no summary.
    if let Some(tracks) = brief_pipeline::tracks_to_summarize(settings.generate_brief, written) {
        finish_brief(
            &sink,
            &job_id,
            &work_dir,
            settings.brief_fail_policy,
            Path::new(&transcript_path),
            completed_transcript,
            brief_pipeline::run_brief_for_tracks(&sink, &job_id, &tracks, &settings, &cancel),
        )
        .await?;
    } else {
        let _ = artifact::release(&work_dir);
    }

    let summary = if n_tracks == 1 {
        format!("Saved: {}", transcript_path)
    } else {
        format!("Saved {n_tracks} transcript file(s); last: {transcript_path}")
    };
    emit_progress(&sink, &job_id, "done", &summary);

    Ok(ProcessQueueItemResult {
        transcript_path,
        summary,
        brief_video: artifact::surviving_brief_video(&artifact),
        detected_language,
    })
}

/// Thin composition of Acquire + Transcribe stages. Kept for REST API and
/// call-sites that do not need the two-stage split (e.g. `process_queue_item`).
#[allow(clippy::too_many_arguments)]
pub async fn run_process_queue_item(
    app: tauri::AppHandle,
    sink: SinkHandle,
    job_id: String,
    job_index: u32,
    source: String,
    source_kind: String,
    display_label: String,
    settings: AppSettings,
    ffmpeg_path_override: Option<String>,
    yt_dlp_path_override: Option<String>,
    cancel: CancellationToken,
    gate: Option<&HostGate>,
    pacing: Option<&PacingConfig>,
) -> Result<ProcessQueueItemOutcome, String> {
    let acquire = run_acquire_stage(
        app.clone(),
        sink.clone(),
        job_id.clone(),
        job_index,
        source.clone(),
        source_kind.clone(),
        display_label.clone(),
        settings.clone(),
        ffmpeg_path_override.clone(),
        yt_dlp_path_override,
        cancel.clone(),
        gate,
        pacing,
        None,
    );
    // REST reports only the message, so the completed path is not used here.
    let transcribe = move |artifact| async move {
        run_transcribe_stage(
            app,
            sink,
            job_id,
            job_index,
            source,
            source_kind,
            artifact,
            settings,
            ffmpeg_path_override,
            cancel,
            &mut None,
            None,
        )
        .await
    };
    compose_process_queue_item(acquire, transcribe, |work_dir: &Path| {
        let _ = artifact::release(work_dir);
    })
    .await
}

/// The composition behind [`run_process_queue_item`], with the stages as
/// arguments so it can be tested without an application. `release` deletes the
/// work directory of an artifact whose transcription ended, however it ended.
/// `BrowserPrepared` keeps its directory: the browser step still needs it.
async fn compose_process_queue_item<T>(
    acquire: impl std::future::Future<Output = Result<AcquireOutcome, String>>,
    transcribe: impl FnOnce(AcquiredArtifact) -> T,
    release: impl FnOnce(&Path),
) -> Result<ProcessQueueItemOutcome, String>
where
    T: std::future::Future<Output = Result<ProcessQueueItemResult, String>>,
{
    match acquire.await? {
        AcquireOutcome::Ready(artifact) => {
            let work_dir = PathBuf::from(&artifact.work_dir);
            let result = transcribe(artifact).await;
            // Nobody can retry here, so nothing is kept (GUI keeps on error).
            release(&work_dir);
            let result = result?;
            Ok(ProcessQueueItemOutcome::Done {
                transcript_path: result.transcript_path,
                summary: result.summary,
            })
        }
        AcquireOutcome::Completed {
            transcript_path,
            summary,
        } => Ok(ProcessQueueItemOutcome::Done {
            transcript_path,
            summary,
        }),
        AcquireOutcome::BrowserPrepared {
            tracks,
            work_dir,
            delete_audio_after,
            language,
            whisper_model_id,
            export_webvtt,
        } => Ok(ProcessQueueItemOutcome::BrowserPrepared {
            tracks,
            work_dir,
            delete_audio_after,
            language,
            whisper_model_id,
            export_webvtt,
        }),
    }
}

/// Save extracted audio for each source track into `out_dir`. URL jobs usually copy
/// the first-pass yt-dlp audio output, but may also receive raw media when yt-dlp
/// had to skip `-x` postprocessing; those cases are extracted via ffmpeg here.
/// Local video jobs also invoke ffmpeg. Local audio sources are skipped. Errors are
/// logged and swallowed so transcription keeps going.
#[allow(clippy::too_many_arguments)]
async fn save_downloaded_audio(
    sink: &SinkHandle,
    job_id: &str,
    source_media_files: &[PathBuf],
    source_media_files_are_audio: bool,
    source: &str,
    source_kind: &str,
    display_label: &str,
    date: &str,
    job_index: u32,
    n_tracks: u32,
    settings: &AppSettings,
    out_dir: &Path,
    ffmpeg_override: Option<&str>,
    cancel: &CancellationToken,
    law: &OutputLaw,
    ffmpeg_run: &dyn audio_save::FfmpegRun,
) {
    let is_url = source_kind == "url" || pipeline::is_http_url(source);

    for (ti, src_media) in source_media_files.iter().enumerate() {
        if cancel.is_cancelled() {
            return;
        }
        let track = if source_kind != "file" && is_url {
            pipeline::downloaded_playlist_index(src_media)
        } else {
            None
        }
        .unwrap_or((ti + 1) as u32);
        // Move a finished temp file onto the name the law picks for `ext`.
        let publish = |ext: &str, temp: &Path| -> Result<PathBuf, String> {
            let name = output_template::audio_filename_for_job(
                &settings.filename_template,
                display_label,
                date,
                job_index,
                track,
                n_tracks,
                source,
                ext,
            );
            let base_name = output_template::format_job_output_filename(
                &settings.filename_template,
                display_label,
                date,
                job_index,
                track,
                n_tracks,
                source,
                "txt",
            );
            let request = MediaRequest {
                out_dir,
                file_name: &name,
                base_name: &base_name,
                ext,
                source,
                track,
            };
            output_names::publish_planned(temp, || {
                let plan = law.plan_media(&request)?;
                if let Some(line) = plan.journal_line() {
                    pipeline::emit_pipeline_text(sink, job_id, "audio-save", &line);
                }
                Ok(plan)
            })
        };

        let save_result: Result<PathBuf, String> = if is_url && source_media_files_are_audio {
            // yt-dlp already produced the exact format we want (or the original
            // container when format == Original). Just copy with the real extension.
            let ext = src_media
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("m4a")
                .to_string();
            audio_save::copy_to_temp(src_media, out_dir, &ext)
                .and_then(|temp| publish(&ext, &temp))
        } else if pipeline::is_probably_video(src_media) {
            let Some(ffmpeg) = deps::resolve_tool_path(ffmpeg_override, "ffmpeg") else {
                pipeline::emit_pipeline_text(
                    sink,
                    job_id,
                    "audio-save",
                    "Could not save audio: ffmpeg not found",
                );
                return;
            };
            let ffprobe = deps::resolve_tool_path(ffmpeg.to_str(), "ffprobe");
            audio_save::extract_audio_from_local_video(
                ffmpeg_run,
                &ffmpeg,
                ffprobe.as_deref(),
                src_media,
                out_dir,
                settings.downloaded_audio_format,
                &publish,
                cancel,
            )
            .await
        } else if is_url {
            let ext = src_media
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("m4a")
                .to_string();
            audio_save::copy_to_temp(src_media, out_dir, &ext)
                .and_then(|temp| publish(&ext, &temp))
        } else {
            // Local audio source — file is already audio, no point copying. Emit a note once.
            if ti == 0 {
                pipeline::emit_pipeline_text(
                    sink,
                    job_id,
                    "audio-save",
                    "Source is already an audio file — skipping audio save.",
                );
            }
            continue;
        };

        match save_result {
            Ok(dest) => {
                emit_result_file(sink, ResultFileKind::Audio, &dest);
                pipeline::emit_pipeline_text(
                    sink,
                    job_id,
                    "audio-save",
                    &format!("Saved audio: {}", dest.display()),
                );
            }
            Err(e) => {
                pipeline::emit_pipeline_text(
                    sink,
                    job_id,
                    "audio-save",
                    &format!("Could not save audio (continuing with transcript): {e}"),
                );
            }
        }
    }
}

/// True only for links that yt-dlp resolves to one video: `youtube.com/watch?v=…`
/// and `youtu.be/…` without `list`, `tiktok.com/@user/video/…`. Stricter than
/// [`yt_dlp_metadata::is_single_item_url`], which matches substrings (so also
/// `watch_videos?video_ids=a,b` or a link that only mentions such a URL).
fn is_one_video_url(source: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(source.trim()) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = url.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    let host = host
        .strip_prefix("www.")
        .or_else(|| host.strip_prefix("m."))
        .or_else(|| host.strip_prefix("music."))
        .unwrap_or(&host);
    let segments: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|seg| !seg.is_empty()).collect())
        .unwrap_or_default();
    let has = |name: &str| url.query_pairs().any(|(k, _)| k == name);
    let video_param = url
        .query_pairs()
        .any(|(k, v)| k == "v" && !v.is_empty());
    match host {
        "youtube.com" => segments.as_slice() == ["watch"] && video_param && !has("list"),
        "youtu.be" => segments.len() == 1 && !has("list"),
        "tiktok.com" => matches!(
            segments.as_slice(),
            [user, "video", id] if user.starts_with('@') && !id.is_empty()
        ),
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
async fn try_resolved_subs_fast_path(
    law: &OutputLaw,
    sink: &SinkHandle,
    job_id: &str,
    job_index: u32,
    source: &str,
    source_kind: &str,
    display_label: &str,
    date: &str,
    settings: &AppSettings,
    out_dir: &Path,
    yt_dlp_path_override: Option<&str>,
    resolved_info: Option<&yt_dlp_metadata::PlaylistInfo>,
    cancel: &CancellationToken,
    gate: Option<&HostGate>,
    pacing: Option<&PacingConfig>,
    seen_title: &mut Option<String>,
) -> Result<Option<ProcessQueueItemOutcome>, String> {
    if (source_kind == "url" || pipeline::is_http_url(source))
        && effective_settings(settings, SourceKind::Url).use_subtitles_when_available
        && !subs::is_pure_playlist_url(source)
        && match resolved_info {
            Some(info) => info
                .entries
                .as_ref()
                .map_or(true, |entries| entries.len() <= 1),
            None => is_one_video_url(source),
        }
        && !cancel.is_cancelled()
    {
        if let Some(yt_dlp) = deps::resolve_tool_path(yt_dlp_path_override, "yt-dlp") {
            return try_subs_fast_path(
                law,
                sink,
                job_id,
                job_index,
                source,
                display_label,
                date,
                settings,
                out_dir,
                &yt_dlp,
                cancel,
                gate,
                pacing,
                seen_title,
            )
            .await;
        }
    }
    Ok(None)
}

/// Attempt the subtitle fast-path for a single-video URL.
/// `Ok(Some(Done))` — fast-path completed and wrote the transcript.
/// `Ok(None)` — no usable manual subs / malformed timed SRT; caller falls through.
/// `Err(_)` — cancel or output I/O failure that must bubble (no Whisper fallback).
#[allow(clippy::too_many_arguments)]
async fn try_subs_fast_path(
    law: &OutputLaw,
    sink: &SinkHandle,
    job_id: &str,
    job_index: u32,
    source: &str,
    display_label: &str,
    date: &str,
    settings: &AppSettings,
    out_dir: &Path,
    yt_dlp: &Path,
    cancel: &CancellationToken,
    gate: Option<&HostGate>,
    pacing: Option<&PacingConfig>,
    seen_title: &mut Option<String>,
) -> Result<Option<ProcessQueueItemOutcome>, String> {
    let cookies = settings.cookies_arg();
    let cookies = cookies.as_deref();
    let js = settings.yt_dlp_js_runtimes.as_deref();

    // A finished result of this source (under any name): no probe, no download.
    // Only for a link that is one video for sure: a list may have more tracks
    // than the finished first one (`publish_subs_result` still skips).
    // Not when media has to be saved: without manual subs the job must go on to
    // the download (the transcript is then kept by the resume skip).
    let saves_media = settings.keep_downloaded_video || settings.keep_downloaded_audio;
    if !saves_media && is_one_video_url(source) {
        let (filename, srt_filename) =
            subs_file_names(settings, display_label, date, job_index, source);
        if let Some(names) = law.find_finished_transcript(&subs_request(
            settings,
            out_dir,
            source,
            &filename,
            srt_filename.as_deref(),
        ))? {
            return subs_already_done(sink, job_id, &names, settings, None).map(Some);
        }
    }

    emit_progress(sink, job_id, "subs", "Probing subtitles…");
    let config_files = settings.yt_dlp_config_files();
    let probe = match subs::probe_subs(
        yt_dlp,
        source,
        cookies,
        js,
        config_files,
        cancel,
        gate,
        pacing,
    )
    .await
    {
        Ok(p) => p,
        Err(e) => {
            if e == pipeline::JOB_CANCELLED_MSG {
                return Err(e);
            }
            // TikTok IP ban (etc.): probe already proved the URL is dead for this IP —
            // do not fall through to download + retries.
            let kind = yt_dlp_error::classify(e.as_bytes());
            if kind.is_fatal_for_url() {
                let mut msg = format!("[{}] {e}", kind.label());
                if kind == yt_dlp_error::DownloadFailureKind::BotCheck {
                    msg.push_str("\n\n");
                    msg.push_str(yt_dlp_error::BOT_CHECK_HINT);
                }
                if kind == yt_dlp_error::DownloadFailureKind::IpBlocked {
                    msg.push_str(
                        "\n\nThis IP is blocked for this post. Further retries will not help — \
stop the queue for several hours, or try VPN / another network.",
                    );
                }
                return Err(msg);
            }
            pipeline::emit_pipeline_text(
                sink,
                job_id,
                "subs",
                &format!("Subtitle probe skipped: {e}"),
            );
            return Ok(None);
        }
    };

    seen_title.clone_from(&probe.title);
    let Some(lang) = subs::pick_priority_lang(&settings.subtitle_priority_langs, &probe) else {
        pipeline::emit_pipeline_text(
            sink,
            job_id,
            "subs",
            "No manual subtitles in priority languages — falling back to download + Whisper.",
        );
        return Ok(None);
    };

    if cancel.is_cancelled() {
        return Err(pipeline::JOB_CANCELLED_MSG.to_string());
    }

    emit_progress(
        sink,
        job_id,
        "subs",
        &format!("Found manual subtitles ({lang}) — fetching…"),
    );

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let work_dir = std::env::temp_dir().join(format!("v2t-subs-{nanos}"));

    let srt_path = match subs::download_srt(
        yt_dlp, source, &lang, &work_dir, cookies, js, config_files, cancel, gate, pacing,
    )
    .await
    {
            Ok(p) => p,
            Err(e) => {
                let _ = fs::remove_dir_all(&work_dir);
                if e == pipeline::JOB_CANCELLED_MSG {
                    return Err(e);
                }
                pipeline::emit_pipeline_text(
                    sink,
                    job_id,
                    "subs",
                    &format!("Subtitle fetch skipped: {e}"),
                );
                return Ok(None);
            }
        };

    let srt_text = match fs::read_to_string(&srt_path) {
        Ok(t) => t,
        Err(e) => {
            let _ = fs::remove_dir_all(&work_dir);
            return Err(format!("Failed to read .srt: {e}"));
        }
    };
    let timed = match subs::srt_to_timed_transcript(&srt_text, settings.export_webvtt) {
        Ok(t) => t,
        Err(e) => {
            let _ = fs::remove_dir_all(&work_dir);
            pipeline::emit_pipeline_text(
                sink,
                job_id,
                "subs",
                &format!("Subtitle timing unusable ({e}) — falling back to download + Whisper."),
            );
            return Ok(None);
        }
    };
    if timed.text.trim().is_empty() {
        let _ = fs::remove_dir_all(&work_dir);
        pipeline::emit_pipeline_text(
            sink,
            job_id,
            "subs",
            "Subtitle file converted to empty text — falling back to download + Whisper.",
        );
        return Ok(None);
    }

    let outcome = publish_subs_result(
        law,
        sink,
        job_id,
        job_index,
        source,
        display_label,
        date,
        settings,
        out_dir,
        &timed,
        &srt_path,
        &lang,
        &probe,
    );
    let _ = fs::remove_dir_all(&work_dir);
    let (outcome, written) = outcome?;
    // Subtitles come without sound: fetch it for the record that was just made
    // (owner decision 14.12). The text is written, so nothing here fails the job.
    let record = written.as_ref().and_then(Option::as_ref);
    if let (Some(records), Some(record), true) =
        (law.records(), record, settings.keep_record_audio)
    {
        let ffmpeg = deps::resolve_tool_path(settings.ffmpeg_path.as_deref(), "ffmpeg");
        let link = record_audio::Link {
            yt_dlp,
            url: source,
            cookies,
            js,
            config_files,
            gate,
            pacing,
        };
        record_audio::keep_from_link(
            records,
            sink,
            job_id,
            record,
            link,
            ffmpeg.as_deref(),
            cancel,
            record_audio::DOWNLOAD_LIMIT,
        )
        .await;
    }
    // Not for an "already done" result: that one has said so itself.
    if let (Some(_), ProcessQueueItemOutcome::Done { summary, .. }) = (&written, &outcome) {
        emit_progress(sink, job_id, "done", summary);
    }
    Ok(Some(outcome))
}

/// Write the subtitle transcript (and optional `.srt` / `.info.json`) under the
/// name the output law picks.
#[allow(clippy::too_many_arguments)]
fn publish_subs_result(
    law: &OutputLaw,
    sink: &SinkHandle,
    job_id: &str,
    job_index: u32,
    source: &str,
    display_label: &str,
    date: &str,
    settings: &AppSettings,
    out_dir: &Path,
    timed: &TimedTranscript,
    srt_path: &Path,
    lang: &str,
    probe: &subs::SubsProbe,
    // The second value: `None` when the result was already there, else the
    // record made for what was written, when one was.
) -> Result<(ProcessQueueItemOutcome, Option<Option<String>>), String> {
    let track = 1u32;
    let (filename, srt_filename) =
        subs_file_names(settings, display_label, date, job_index, source);
    let plan = law.plan_transcript(&subs_request(
        settings,
        out_dir,
        source,
        &filename,
        srt_filename.as_deref(),
    ))?;
    if let Some(line) = plan.journal_line() {
        pipeline::emit_pipeline_text(sink, job_id, "names", &line);
    }
    if plan.skip {
        let done = subs_already_done(sink, job_id, &plan.names, settings, Some(lang))?;
        return Ok((done, None));
    }
    let dest_path = plan.names.txt.clone();
    if let Err(e) = crate::timed_transcript::write_subtitle_transcript_pair(
        &dest_path,
        timed,
        settings.export_webvtt,
    ) {
        return Err(format!("Failed to write transcript pair: {e}"));
    }

    // Only what this job wrote is reported.
    let mut saved_srt = None;
    let mut saved_info = false;
    if settings.keep_srt {
        let srt_dest = &plan.names.srt;
        match fs::copy(srt_path, srt_dest) {
            Ok(_) => saved_srt = Some(srt_dest.clone()),
            Err(e) => pipeline::emit_pipeline_text(
                sink,
                job_id,
                "subs",
                &format!("Could not save .srt next to transcript: {e}"),
            ),
        }
    }

    if settings.keep_media_info {
        let title_for_info = probe
            .title
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(display_label);
        let remote = Some(media_info::RemoteMediaFacts {
            id: probe.id.clone(),
            original_title: probe.title.clone(),
            webpage_url: Some(source.to_string()),
            ..Default::default()
        });
        let doc = media_info::build_document(
            title_for_info,
            source,
            "url",
            date,
            Some(lang),
            job_id,
            track,
            1,
            &dest_path,
            settings.export_webvtt,
            None,
            remote,
        );
        match media_info::write_media_info(&dest_path, &doc) {
            Ok(_) => saved_info = true,
            Err(e) => pipeline::emit_pipeline_text(
                sink,
                job_id,
                "info",
                &format!("Could not save media info sidecar: {e}"),
            ),
        }
    }

    // Written: only now does the name belong to this source.
    plan.claim.commit();
    emit_transcript_files(
        sink,
        &dest_path,
        settings.export_webvtt,
        saved_srt.as_deref(),
        saved_info,
    );

    let record = law.records().and_then(|records| {
        // The row's label, or the title in place of a bare link.
        save_subtitle_record(
            records,
            sink,
            job_id,
            record_title(display_label, probe.title.as_deref(), 1),
            source,
            lang,
            srt_path,
            &dest_path,
        )
    });

    emit_subtask_status(
        sink,
        job_id,
        track,
        "done",
        Some(format!("from subs ({lang})")),
    );

    let transcript_path = dest_path
        .canonicalize()
        .map_err(|e| e.to_string())?
        .to_str()
        .ok_or("Transcript path UTF-8")?
        .to_string();

    // "done" is said by the caller, after the last step of the job.
    let summary = format!("Saved (subs {lang}): {transcript_path}");

    let done = ProcessQueueItemOutcome::Done {
        transcript_path,
        summary,
    };
    Ok((done, Some(record)))
}

/// Template names of the subtitle transcript and of its optional `.srt` copy.
fn subs_file_names(
    settings: &AppSettings,
    display_label: &str,
    date: &str,
    job_index: u32,
    source: &str,
) -> (String, Option<String>) {
    let name = |ext: &str| {
        output_template::format_output_filename(
            &settings.filename_template,
            display_label,
            date,
            job_index,
            1,
            source,
            ext,
        )
    };
    (name("txt"), settings.keep_srt.then(|| name("srt")))
}

fn subs_request<'a>(
    settings: &'a AppSettings,
    out_dir: &'a Path,
    source: &'a str,
    filename: &'a str,
    srt_filename: Option<&'a str>,
) -> TranscriptRequest<'a> {
    TranscriptRequest {
        out_dir,
        file_name: filename,
        srt_file_name: srt_filename,
        source,
        track: 1,
        purpose: TranscriptUse::Subtitles,
        export_webvtt: settings.export_webvtt,
        writes_info: settings.keep_media_info,
        language: settings.language.as_deref(),
    }
}

/// Same source, complete result: keep it as is (it may have been edited).
fn subs_already_done(
    sink: &SinkHandle,
    job_id: &str,
    names: &output_names::TranscriptNames,
    settings: &AppSettings,
    lang: Option<&str>,
) -> Result<ProcessQueueItemOutcome, String> {
    emit_subtask_status(
        sink,
        job_id,
        1,
        "skipped",
        Some("already done".to_string()),
    );
    let txt = &names.txt;
    emit_transcript_files(
        sink,
        txt,
        settings.export_webvtt,
        settings.keep_srt.then_some(names.srt.as_path()),
        settings.keep_media_info,
    );
    let transcript_path = txt
        .canonicalize()
        .map_err(|e| e.to_string())?
        .to_str()
        .ok_or("Transcript path UTF-8")?
        .to_string();
    let summary = match lang {
        Some(lang) => format!("Already done (subs {lang}): {transcript_path}"),
        None => format!("Already done: {transcript_path}"),
    };
    emit_progress(sink, job_id, "done", &summary);
    Ok(ProcessQueueItemOutcome::Done {
        transcript_path,
        summary,
    })
}

/// Names the single saved video of a job, for the extension it really has.
struct JobVideoNamer {
    law: OutputLaw,
    out_dir: PathBuf,
    /// Template name with `.mp4`.
    video_name: String,
    /// Template name of the transcript.
    base_name: String,
    source: String,
}

impl pipeline::VideoNamer for JobVideoNamer {
    fn plan(&self, ext: &str) -> Result<MediaPlan, String> {
        // Same name as before for the first pass's extension (`with_extension`).
        let file_name = Path::new(&self.video_name)
            .with_extension(ext)
            .to_string_lossy()
            .into_owned();
        self.law.plan_media(&MediaRequest {
            out_dir: &self.out_dir,
            file_name: &file_name,
            base_name: &self.base_name,
            ext,
            source: &self.source,
            track: 1,
        })
    }
}

/// Target of the optional "save video" step, or `None` when off. Nothing is
/// planned here: the name is picked after the first yt-dlp pass, from what that
/// pass produced.
#[allow(clippy::too_many_arguments)]
fn video_target_for_job(
    law: &OutputLaw,
    settings: &AppSettings,
    out_dir: &Path,
    display_label: &str,
    date: &str,
    job_index: u32,
    source: &str,
    source_kind: &str,
) -> Result<Option<pipeline::VideoTarget>, String> {
    if !(settings.keep_downloaded_video && (source_kind == "url" || pipeline::is_http_url(source)))
    {
        return Ok(None);
    }
    let is_youtube_playlist = subs::is_pure_playlist_url(source);
    let yt_dlp_template = |per_entry: bool| {
        output_template::video_yt_dlp_output_template(
            out_dir,
            &settings.filename_template,
            display_label,
            date,
            job_index,
            source,
            per_entry,
        )
    };

    if is_youtube_playlist {
        return Ok(Some(pipeline::VideoTarget::Template {
            template: yt_dlp_template(true)?,
        }));
    }
    let namer = JobVideoNamer {
        law: law.clone(),
        out_dir: out_dir.to_path_buf(),
        video_name: output_template::video_filename_from_transcript_template(
            &settings.filename_template,
            display_label,
            date,
            job_index,
            1,
            source,
        ),
        base_name: output_template::format_output_filename(
            &settings.filename_template,
            display_label,
            date,
            job_index,
            1,
            source,
            "txt",
        ),
        source: source.to_string(),
    };
    Ok(Some(pipeline::VideoTarget::Decide {
        namer: std::sync::Arc::new(namer),
        per_entry: yt_dlp_template(true)?,
    }))
}

/// Pick the transcript name of one ASR track and report a resume skip.
#[allow(clippy::too_many_arguments)]
fn plan_transcript_track(
    law: &OutputLaw,
    sink: &SinkHandle,
    job_id: &str,
    settings: &AppSettings,
    out_dir: &Path,
    display_label: &str,
    date: &str,
    job_index: u32,
    track: u32,
    n_tracks: u32,
    source: &str,
    writes_info: bool,
) -> Result<TranscriptPlan, String> {
    let filename = output_template::format_job_output_filename(
        &settings.filename_template,
        display_label,
        date,
        job_index,
        track,
        n_tracks,
        source,
        "txt",
    );
    let plan = law.plan_transcript(&TranscriptRequest {
        out_dir,
        file_name: &filename,
        srt_file_name: None,
        source,
        track,
        purpose: TranscriptUse::Asr,
        export_webvtt: settings.export_webvtt,
        writes_info,
        language: settings.language.as_deref(),
    })?;
    if let Some(line) = plan.journal_line() {
        pipeline::emit_pipeline_text(
            sink,
            job_id,
            "names",
            &format!("Track {track}/{n_tracks}: {line}"),
        );
    }
    if plan.skip {
        emit_transcript_files(
            sink,
            &plan.names.txt,
            settings.export_webvtt,
            None,
            writes_info,
        );
        emit_progress(
            sink,
            job_id,
            "transcribe",
            &format!("Track {track}/{n_tracks}: using existing transcript (resume)",),
        );
        emit_subtask_status(
            sink,
            job_id,
            track,
            "skipped",
            Some("already done".to_string()),
        );
    }
    Ok(plan)
}

/// Write one ASR track to its planned name: the transcript pair (an error fails the
/// track) and the optional `.info.json` (an error is only logged). The owner is
/// recorded only after the pair is written.
fn write_planned_track(
    sink: &SinkHandle,
    job_id: &str,
    track: u32,
    plan: TranscriptPlan,
    transcript: &TimedTranscript,
    export_webvtt: bool,
    info_doc: Option<&media_info::MediaInfoDocument>,
) -> Result<PathBuf, String> {
    let TranscriptPlan { names, claim, .. } = plan;
    let dest_path = names.txt;
    if let Err(e) = write_transcript_pair(&dest_path, transcript, export_webvtt) {
        let msg = format!("Failed to write transcript pair: {e}");
        emit_subtask_status(sink, job_id, track, "error", Some(msg.clone()));
        return Err(msg);
    }
    let mut saved_info = false;
    if let Some(doc) = info_doc {
        match media_info::write_media_info(&dest_path, doc) {
            Ok(_) => saved_info = true,
            Err(e) => pipeline::emit_pipeline_text(
                sink,
                job_id,
                "info",
                &format!("Could not save media info sidecar: {e}"),
            ),
        }
    }
    claim.commit();
    emit_transcript_files(sink, &dest_path, export_webvtt, None, saved_info);
    Ok(dest_path)
}

/// What recognition gave for one track.
struct Recognized {
    transcript: TimedTranscript,
    /// `None` without phrase times.
    cues: Option<RecordCues>,
    words: WordLog,
}

/// What the job knows about that track.
struct RecognizedTrack<'a> {
    queue_item_id: &'a str,
    track: u32,
    n_tracks: u32,
    title: &'a str,
    source: &'a str,
    source_kind: &'a str,
    settings: &'a AppSettings,
    decode_plan: Option<&'a DecodePlan>,
    runs: &'a [crate::timed_transcript::AsrDecodeRun],
    duration_ms: Option<u64>,
    /// The kept video of this track, when the job saved exactly one.
    kept_video: Option<&'a str>,
    /// What the audio copy of the record is made from (card 150).
    audio: Option<record_audio::AudioSource<'a>>,
    /// Whether the decode ran with VAD (card 170).
    vad: bool,
}

/// The step after recognition: speaker labels, the result files, then the record.
async fn publish_recognized_track(
    law: &OutputLaw,
    sink: &SinkHandle,
    plan: TranscriptPlan,
    mut facts: RecognizedTrack<'_>,
    recognized: Recognized,
    info_doc: Option<&media_info::MediaInfoDocument>,
    stop: Option<&CancellationToken>,
) -> Result<PathBuf, String> {
    let Recognized {
        transcript,
        cues,
        words,
    } = recognized;
    // The recognition or the subtitles name the speakers; nothing labels them afterwards.
    let voices_from = VoicesFrom::Source;
    let export_webvtt = facts.settings.export_webvtt;

    emit_progress(
        sink,
        facts.queue_item_id,
        "save",
        &format!("Writing transcript {}/{}…", facts.track, facts.n_tracks),
    );
    if export_webvtt && transcript.timed_export_skipped() {
        pipeline::emit_pipeline_text(
            sink,
            facts.queue_item_id,
            "vtt",
            "VTT skipped: no usable timed cues; writing .txt only (stub .vtt). Transcription text was kept.",
        );
    }
    if stop.is_some_and(CancellationToken::is_cancelled) {
        return Err(pipeline::JOB_CANCELLED_MSG.to_string());
    }
    let dest_path = write_planned_track(
        sink,
        facts.queue_item_id,
        facts.track,
        plan,
        &transcript,
        export_webvtt,
        info_doc,
    )?;
    let labelled = Labelled {
        transcript: &transcript,
        voices_from,
    };
    // Card 170: the sound the times are put right by, read before the copy is made of it.
    let sound = match (law.records(), facts.audio.as_ref()) {
        (Some(_), Some(audio)) => {
            let wav = audio.input.to_path_buf();
            let vad = facts.vad;
            tokio::task::spawn_blocking(move || {
                speech_edges::SpeechMap::from_wav(&wav).map(|map| phrase_snap::Sound { map, vad, real: Vec::new() })
            })
            .await
            .ok()
            .flatten()
        }
        _ => None,
    };
    // Card 165: "keep a copy of the sound" off: the sound was heard, none is kept.
    let keep_sound = facts.settings.keep_record_audio;
    let (job_id, audio) = (facts.queue_item_id, facts.audio.take());
    let record = save_track_record(law, sink, facts, &dest_path, labelled, cues, words, sound);
    if let (Some(records), Some(record), Some(audio), true) =
        (law.records(), record, audio, keep_sound)
    {
        record_audio::keep(records, sink, job_id, &record, audio).await;
    }
    Ok(dest_path)
}

/// The transcript as written to the result files, speaker labels included.
struct Labelled<'a> {
    transcript: &'a TimedTranscript,
    voices_from: VoicesFrom,
}

/// What a record is called: the row's label, except that a row named by its own
/// link takes the site's title where the job saw it. A list of tracks keeps the
/// label: its title is not the title of one of them.
fn record_title<'a>(label: &'a str, site_title: Option<&'a str>, n_tracks: u32) -> &'a str {
    match site_title.map(str::trim) {
        Some(title) if n_tracks == 1 && !title.is_empty() && pipeline::is_http_url(label) => title,
        _ => label,
    }
}

/// The language a record states: what the engine was told, else what it detected.
fn record_language(told: Option<&str>, detected: Option<String>) -> Option<String> {
    let named = |language: &str| {
        let language = language.trim();
        (!language.is_empty() && !language.eq_ignore_ascii_case("auto"))
            .then(|| language.to_string())
    };
    told.and_then(named)
        .or_else(|| detected.as_deref().and_then(named))
}

/// The kept video as the record stores it: links resolved and no `\\?\`, like the path of
/// the text (card 224), so it is still known after the results folder changes. One that does
/// not resolve to a local path stays as written.
fn stored_video(written: &str) -> Option<PathBuf> {
    use crate::api_folders::{is_network, plain_path};

    let written = Path::new(written);
    if !written.is_file() {
        return None;
    }
    // A file that is itself a link stays as written, so opening it is refused.
    if fs::symlink_metadata(written).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Some(written.to_path_buf());
    }
    let real = fs::canonicalize(written)
        .ok()
        .and_then(|real| plain_path(real.to_str()?).ok())
        .filter(|real| !is_network(real));
    Some(real.unwrap_or_else(|| written.to_path_buf()))
}

/// Keeps the record of a track whose result files are written. Never fails the
/// job. Does nothing without a store (REST).
fn save_track_record(
    law: &OutputLaw,
    sink: &SinkHandle,
    facts: RecognizedTrack<'_>,
    txt: &Path,
    Labelled {
        transcript,
        voices_from,
    }: Labelled<'_>,
    cues: Option<RecordCues>,
    words: WordLog,
    sound: Option<phrase_snap::Sound>,
) -> Option<String> {
    let records = law.records()?;
    let mut cues = match cues {
        Some(cues) => cues,
        // Times were asked for and not given: the record keeps the text.
        None if facts.decode_plan.is_some_and(DecodePlan::keeps_timings)
            && !transcript.text.trim().is_empty() =>
        {
            let reason = words.untimed().unwrap_or(
                "there are none for some part of the track, or a part was \
                 restored from an earlier run",
            );
            pipeline::emit_pipeline_text(
                sink,
                facts.queue_item_id,
                "record",
                &format!("This record has no phrase times: {reason}."),
            );
            RecordCues::untimed(&transcript.text)
        }
        None => {
            // No times were asked of a store that is off: still say it is off.
            if let Some(line) = records.unavailable() {
                pipeline::emit_pipeline_text(sink, facts.queue_item_id, "record", &line);
            }
            return None;
        }
    };
    // Speaker labels added after recognition, one segment per cue. A lost span
    // keeps none, although its marker line in the files may carry one.
    if cues.cues.len() == transcript.segments.len() {
        for (cue, segment) in cues.cues.iter_mut().zip(&transcript.segments) {
            if let RecordCue::Speech { speaker, .. } = cue {
                speaker.clone_from(&segment.speaker);
            }
        }
    }
    let link = facts.source_kind == "url" || pipeline::is_http_url(facts.source);
    let provenance = facts.decode_plan.map(|p| p.provenance(facts.runs));
    let local_engine = provenance
        .as_ref()
        .is_some_and(|p| p.mode == "localWhisper");
    let collapsed = words.collapsed_for(&cues);
    let sound = sound.map(|sound| phrase_snap::Sound { real: words.real_for(&cues), ..sound });
    let words = words.words_for(&cues);
    records.save_from_job(
        sink,
        facts.queue_item_id,
        NewRecord {
            queue_item_id: facts.queue_item_id.to_string(),
            track: facts.track,
            title: facts.title.to_string(),
            source_kind: if link {
                SourceKindOfRecord::Link
            } else {
                SourceKindOfRecord::Local
            },
            source: facts.source.to_string(),
            media_path: (!link).then(|| PathBuf::from(facts.source)),
            kept_video: facts.kept_video.and_then(stored_video),
            txt: txt.to_path_buf(),
            // `en` of a speaker-label decode comes with the provenance.
            language: record_language(
                provenance.as_ref().and_then(|p| p.language.as_deref()),
                detected_language_for_record(facts.decode_plan, facts.settings, facts.runs),
            ),
            voices_from,
            made_by: if local_engine {
                MadeBy::Local
            } else {
                MadeBy::Cloud
            },
            duration_ms: facts.duration_ms,
            engine: provenance.as_ref().map(|p| p.mode.clone()),
            model: provenance.as_ref().map(|p| p.model.clone()),
            provenance_json: provenance
                .as_ref()
                .and_then(|p| serde_json::to_string(p).ok()),
            cues,
            words,
            collapsed,
            sound,
        },
    )
}

/// Length of a normalized WAV.
fn wav_duration_ms(wav: &Path) -> Option<u64> {
    let payload = transcribe::pcm_payload_bytes(wav).ok()?;
    Some(payload * 1_000 / transcribe::PCM_BYTES_PER_SEC)
}

/// The record of a site's subtitles. Only when every cue has its time: a record
/// must not hold less text than the file.
#[allow(clippy::too_many_arguments)]
fn save_subtitle_record(
    records: &Records,
    sink: &SinkHandle,
    job_id: &str,
    title: &str,
    source: &str,
    lang: &str,
    srt_path: &Path,
    txt: &Path,
) -> Option<String> {
    let journal = |line: &str| {
        pipeline::emit_pipeline_text(sink, job_id, "record", line);
        None
    };
    let srt = match fs::read_to_string(srt_path) {
        Ok(srt) => srt,
        Err(e) => return journal(&format!("This record was not saved: {e}")),
    };
    // With WebVTT off the text file does not need times, so this is no failure.
    let Ok(timed) = subs::srt_to_timed_transcript(&srt, true) else {
        return journal(
            "No saved record for this track: the subtitles have no time for every phrase. \
             The text file is written.",
        );
    };
    records.save_from_job(
        sink,
        job_id,
        NewRecord {
            queue_item_id: job_id.to_string(),
            track: 1,
            title: title.to_string(),
            source_kind: SourceKindOfRecord::Link,
            source: source.to_string(),
            media_path: None,
            kept_video: None,
            txt: txt.to_path_buf(),
            language: record_language(Some(lang), None),
            made_by: MadeBy::Subtitles,
            voices_from: VoicesFrom::Source,
            duration_ms: None,
            engine: None,
            model: None,
            provenance_json: None,
            cues: RecordCues::all_speech(&timed.segments),
            words: Vec::new(),
            collapsed: Vec::new(),
            sound: None,
        },
    )
}

/// BrowserWhisper: pick every track's transcript name on Acquire; the browser
/// writes them later through `browser_queue_job_finish`.
#[allow(clippy::too_many_arguments)]
fn prepare_browser_tracks(
    law: &OutputLaw,
    sink: &SinkHandle,
    job_id: &str,
    settings: &AppSettings,
    out_dir: &Path,
    display_label: &str,
    date: &str,
    job_index: u32,
    source: &str,
    wav_paths: &[String],
    cancel: &CancellationToken,
) -> Result<Vec<BrowserTrackInfo>, String> {
    let n_tracks = wav_paths.len() as u32;
    let mut tracks: Vec<BrowserTrackInfo> = Vec::new();
    // Held until the browser writes the results (or the job ends); a failure here
    // drops them.
    let mut claims = Vec::new();
    for (ti, wav_s) in wav_paths.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(pipeline::JOB_CANCELLED_MSG.to_string());
        }
        let track = pipeline::normalized_track_number(Path::new(wav_s), ti);
        // The browser finish step writes only the transcript pair.
        let plan = plan_transcript_track(
            law,
            sink,
            job_id,
            settings,
            out_dir,
            display_label,
            date,
            job_index,
            track,
            n_tracks,
            source,
            false,
        )?;
        tracks.push(BrowserTrackInfo {
            wav_path: wav_s.clone(),
            transcript_path: plan.names.txt.to_string_lossy().into_owned(),
            skip_transcribe: plan.skip,
        });
        claims.push(plan.claim);
    }
    output_names::hold_for_job(job_id, claims);
    Ok(tracks)
}

#[cfg(test)]
#[path = "record_job_tests.rs"]
mod record_job_tests;

#[cfg(test)]
#[path = "job_g0_tests.rs"]
mod job_g0_tests;

#[cfg(test)]
#[path = "acquire_wire_tests.rs"]
mod acquire_wire_tests;

#[cfg(test)]
#[path = "output_law_tests.rs"]
mod output_law_tests;

#[cfg(test)]
#[path = "rest_names_tests.rs"]
mod rest_names_tests;

#[cfg(test)]
#[path = "publish_contract_tests.rs"]
mod publish_contract_tests;

#[cfg(test)]
#[path = "compose_tests.rs"]
mod compose_tests;

#[cfg(test)]
#[path = "work_dir_release_tests.rs"]
mod work_dir_release_tests;

#[cfg(test)]
#[path = "stage_failure_tests.rs"]
mod stage_failure_tests;

#[cfg(test)]
#[path = "silent_effects_tests.rs"]
mod silent_effects_tests;

/// Test helpers over the decode plan: the checkpoint key and the provenance of
/// `settings` as the job builds them.
#[cfg(test)]
fn stable_checkpoint_key(
    wav_path: &Path,
    settings: &AppSettings,
    vad_model: Option<&Path>,
) -> Result<String, String> {
    DecodePlan::from_settings(settings, vad_model)?.checkpoint_key(wav_path)
}

#[cfg(test)]
fn plan_model(settings: &AppSettings) -> String {
    DecodePlan::from_settings(settings, None)
        .unwrap()
        .provenance(&[])
        .model
}

#[cfg(test)]
fn build_asr_provenance(
    settings: &AppSettings,
    runs: &[crate::timed_transcript::AsrDecodeRun],
) -> Result<AsrProvenance, String> {
    Ok(DecodePlan::from_settings(settings, None)?.provenance(runs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timed_transcript::{format_webvtt, outputs_complete_for_resume, TimedSegment};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn card10_checkpoint_tracks_selected_model() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("audio.wav");
        std::fs::write(&wav, b"test audio").unwrap();
        let mut settings = AppSettings {
            transcription_mode: TranscriptionMode::LocalWhisper,
            export_webvtt: true,
            language: Some(" EN ".into()),
            whisper_model: "base".into(),
            ..AppSettings::default()
        };
        assert_eq!(plan_model(&settings), "base");
        let base_key = stable_checkpoint_key(&wav, &settings, None).unwrap();
        settings.whisper_model = "large-v3-turbo".into();
        assert_eq!(plan_model(&settings), "large-v3-turbo");
        assert_ne!(
            base_key,
            stable_checkpoint_key(&wav, &settings, None).unwrap()
        );
    }

    #[test]
    fn card10_tinydiarize_checkpoint_does_not_reuse_plain_or_legacy_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("audio.wav");
        std::fs::write(&wav, b"test audio").unwrap();
        let mut settings = AppSettings {
            transcription_mode: TranscriptionMode::LocalWhisper,
            export_webvtt: true,
            label_speakers: true,
            language: Some("en".into()),
            whisper_model: "small.en-tdrz".into(),
            ..AppSettings::default()
        };
        let tdrz_key = stable_checkpoint_key(&wav, &settings, None).unwrap();
        let legacy = transcribe::build_chunk_checkpoint_key(
            &wav,
            "localWhisper",
            "localWhisper",
            "small.en-tdrz",
            Some("en"),
            true,
        )
        .unwrap();
        assert_ne!(tdrz_key, legacy);
        // The same model file without speaker labels is a different decode.
        settings.label_speakers = false;
        assert_ne!(
            tdrz_key,
            stable_checkpoint_key(&wav, &settings, None).unwrap()
        );
    }

    #[test]
    fn card10_checkpoint_tracks_vad_model_contents() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("audio.wav");
        let vad = dir.path().join("vad.bin");
        std::fs::write(&wav, b"test audio").unwrap();
        std::fs::write(&vad, b"vad one").unwrap();
        let settings = AppSettings {
            transcription_mode: TranscriptionMode::LocalWhisper,
            ..AppSettings::default()
        };
        let without_vad = stable_checkpoint_key(&wav, &settings, None).unwrap();
        let with_vad = stable_checkpoint_key(&wav, &settings, Some(&vad)).unwrap();
        assert_ne!(without_vad, with_vad);
        std::fs::write(&vad, b"vad two").unwrap();
        assert_ne!(
            with_vad,
            stable_checkpoint_key(&wav, &settings, Some(&vad)).unwrap()
        );
    }

    /// Card 14: local whisper checkpoints now hold raw chunks, so the local key
    /// scope moves to v5 and old (collapsed) checkpoints are not read. Card 222: v6,
    /// so chunks decoded without timestamps are not mixed with new ones. The HTTP
    /// key does not change.
    #[test]
    fn local_checkpoint_key_changes_scope_but_http_key_does_not() {
        use crate::timed_transcript::LOCAL_WHISPER_PROVIDER_SCOPE;

        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("audio.wav");
        std::fs::write(&wav, b"test audio").unwrap();
        let local = AppSettings {
            transcription_mode: TranscriptionMode::LocalWhisper,
            export_webvtt: true,
            language: Some("de".into()),
            whisper_model: "base".into(),
            ..AppSettings::default()
        };
        let model = plan_model(&local);
        let model = model.as_str();
        let local_key_with = |version: &str| {
            transcribe::build_chunk_checkpoint_key(
                &wav,
                "localWhisper",
                &format!("{LOCAL_WHISPER_PROVIDER_SCOPE}:{version}:plain:no-vad"),
                model,
                Some("de"),
                true,
            )
            .unwrap()
        };
        let local_key = stable_checkpoint_key(&wav, &local, None).unwrap();
        assert_eq!(local_key, local_key_with("v6"));
        assert_ne!(local_key, local_key_with("v5"));

        let http = AppSettings {
            transcription_mode: TranscriptionMode::HttpApi,
            export_webvtt: true,
            language: Some("de".into()),
            api_base_url: "https://api.example.test/v1".into(),
            api_model: "whisper-1".into(),
            ..AppSettings::default()
        };
        // The key release 3.0.0 gives this WAV and these settings: HTTP chunk
        // checkpoints written by 3.0.0 must still be found.
        assert_eq!(
            stable_checkpoint_key(&wav, &http, None).unwrap(),
            "d3b49ad99b8250151f520d0643bb483b1fa67592dab300b06b671da333aaec02"
        );
    }

    /// Card 135: the record says which language was heard only when none was chosen.
    #[test]
    fn card135_detected_language_is_kept_only_for_auto() {
        use crate::timed_transcript::AsrDecodeRun;
        let runs = vec![AsrDecodeRun {
            temperature: 0.0,
            selected: true,
            condition_on_previous_text: true,
            isolated_clip: false,
            suppress_nst: true,
            vad_enabled: false,
            vad_model: None,
            vad_min_speech_ms: None,
            detected_language: Some("ru".into()),
        }];
        let mut settings = AppSettings {
            transcription_mode: TranscriptionMode::LocalWhisper,
            language: None,
            ..AppSettings::default()
        };
        let record = |settings: &AppSettings| {
            let plan = decode_plan_for_track(settings, None).unwrap();
            detected_language_for_record(plan.as_ref(), settings, &runs)
        };
        assert_eq!(record(&settings).as_deref(), Some("ru"));
        settings.language = Some("  ".into());
        assert_eq!(record(&settings).as_deref(), Some("ru"));
        settings.language = Some("uk".into());
        assert_eq!(record(&settings), None);
        settings.language = None;
        settings.transcription_mode = TranscriptionMode::HttpApi;
        assert_eq!(record(&settings), None);

        let result = ProcessQueueItemResult {
            transcript_path: "a.txt".into(),
            summary: "Saved".into(),
            brief_video: None,
            detected_language: Some("ru".into()),
        };
        let json = serde_json::to_value(&result).unwrap();
        assert_eq!(json["detectedLanguage"], "ru");
        let none = ProcessQueueItemResult { detected_language: None, ..result };
        assert!(serde_json::to_value(&none).unwrap().get("detectedLanguage").is_none());
    }

    #[test]
    fn card10_provenance_reports_local_model_and_suppression() {
        let mut settings = AppSettings {
            transcription_mode: TranscriptionMode::LocalWhisper,
            export_webvtt: true,
            label_speakers: true,
            language: Some(" EN ".into()),
            whisper_model: "base".into(),
            ..AppSettings::default()
        };
        let provenance = build_asr_provenance(&settings, &[]).unwrap();
        assert_eq!(provenance.model, "small.en-tdrz");
        assert_eq!(provenance.language.as_deref(), Some("en"));
        settings.label_speakers = false;
        assert_eq!(build_asr_provenance(&settings, &[]).unwrap().model, "base");
        settings.export_webvtt = false;
        let provenance = build_asr_provenance(&settings, &[]).unwrap();
        assert_eq!(provenance.suppress_nst, None);
        let run = crate::timed_transcript::AsrDecodeRun {
            temperature: 0.0,
            selected: true,
            condition_on_previous_text: true,
            isolated_clip: false,
            suppress_nst: true,
            vad_enabled: false,
            vad_model: None,
            vad_min_speech_ms: None,
            detected_language: None,
        };
        let provenance = build_asr_provenance(&settings, &[run]).unwrap();
        assert_eq!(provenance.suppress_nst, Some(true));
    }

    #[test]
    fn card10_provenance_preserves_mixed_decode_settings() {
        use crate::timed_transcript::AsrDecodeRun;
        let settings = AppSettings {
            transcription_mode: TranscriptionMode::LocalWhisper,
            ..AppSettings::default()
        };
        let runs = vec![
            AsrDecodeRun {
                temperature: 0.0,
                selected: true,
                condition_on_previous_text: true,
                isolated_clip: false,
                suppress_nst: true,
                vad_enabled: false,
                vad_model: None,
                vad_min_speech_ms: None,
                detected_language: None,
            },
            AsrDecodeRun {
                temperature: 0.2,
                selected: true,
                condition_on_previous_text: true,
                isolated_clip: false,
                suppress_nst: true,
                vad_enabled: true,
                vad_model: Some("vad.bin".into()),
                vad_min_speech_ms: Some(400),
                detected_language: None,
            },
        ];
        let provenance = build_asr_provenance(&settings, &runs).unwrap();
        assert_eq!(provenance.temperature, None);
        assert_eq!(provenance.vad_enabled, None);
        assert_eq!(provenance.decode_runs, runs);
        let json = serde_json::to_value(&provenance).unwrap();
        assert!(json["temperature"].is_null());
        assert!(json["vadEnabled"].is_null());
        assert_eq!(json["decodeRuns"][1]["temperature"], 0.2);
        assert_eq!(json["decodeRuns"][1]["vadMinSpeechMs"], 400);
        let single = build_asr_provenance(&settings, &runs[1..]).unwrap();
        assert_eq!(single.temperature, Some(0.2));
        assert_eq!(single.suppress_nst, Some(true));
        assert_eq!(single.vad_enabled, Some(true));
        assert_eq!(single.vad_model.as_deref(), Some("vad.bin"));
        assert_eq!(single.vad_min_speech_ms, Some(400));
        let mut rejected = runs.clone();
        rejected[1].selected = false;
        let provenance = build_asr_provenance(&settings, &rejected).unwrap();
        assert_eq!(provenance.temperature, Some(0.0));
        assert_eq!(provenance.vad_enabled, Some(false));
        assert!(!provenance.decode_runs[1].selected);
    }

    #[test]
    fn card10_provenance_reads_legacy_sidecar() {
        let legacy = serde_json::json!({
            "mode": "localWhisper",
            "model": "base",
            "temperature": 0.0,
            "conditionOnPreviousText": true,
            "suppressNst": true,
            "vadEnabled": false,
            "exportWebvtt": false
        });
        let provenance: AsrProvenance = serde_json::from_value(legacy).unwrap();
        assert_eq!(provenance.temperature, Some(0.0));
        assert_eq!(provenance.vad_enabled, Some(false));
        assert!(provenance.decode_runs.is_empty());
    }

    struct NoopSink;

    impl crate::progress::ProgressSink for NoopSink {
        fn emit(&self, _: JobEvent) {}
    }

    struct CancelOnProgress {
        registry: std::sync::Arc<JobCancelRegistry>,
        job_id: String,
    }

    impl crate::progress::ProgressSink for CancelOnProgress {
        fn emit(&self, _: JobEvent) {
            self.registry.cancel_job_and_stages(&self.job_id);
        }
    }

    fn browser_fixture_settings(output: &Path) -> AppSettings {
        AppSettings {
            output_dir: Some(output.to_string_lossy().into_owned()),
            filename_template: "{title}.{ext}".into(),
            ..AppSettings::default()
        }
    }

    fn browser_fixture_tracks(job_id: &str, output: &Path, wav: &Path) -> Vec<BrowserTrackInfo> {
        let sink: SinkHandle = std::sync::Arc::new(NoopSink);
        prepare_browser_tracks(
            &OutputLaw::with_reservations(None, output_names::Reservations::new()),
            &sink,
            job_id,
            &browser_fixture_settings(output),
            output,
            "track",
            "2026-11-26",
            1,
            "https://example.com/audio",
            &[wav.to_string_lossy().into_owned()],
            &CancellationToken::new(),
        )
        .unwrap()
    }

    #[test]
    fn browser_finish_after_two_stage_acquire() {
        let job_id = "browser-stage";
        let dir = test_dir("browser-stage");
        let output = dir.join("out");
        let work = dir.join("work");
        fs::create_dir_all(&work).unwrap();
        let registry = JobCancelRegistry::default();
        let stage_key = format!("{job_id}:acquire");
        registry.register_job(&stage_key);
        let tracks = browser_fixture_tracks(job_id, &output, &work.join("audio.wav"));
        crate::finish_acquire_job(
            crate::artifact::StageSlot::register(&registry, job_id, ":acquire"),
            &registry,
            job_id,
            &Ok(AcquireOutcome::BrowserPrepared {
                tracks: tracks.clone(),
                work_dir: work.to_string_lossy().into_owned(),
                delete_audio_after: false,
                language: None,
                whisper_model_id: "base".into(),
                export_webvtt: false,
            }),
        );
        let sink: SinkHandle = std::sync::Arc::new(NoopSink);

        let result = finish_browser_queue_job_with_sink(
            &sink,
            &registry,
            job_id,
            &tracks,
            &[TimedTranscript::plain_text_only("hello")],
            work.to_str().unwrap(),
            false,
            &output,
            false,
        );
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(fs::read_to_string(output.join("track.txt")).unwrap(), "hello");
        crate::finish_browser_slot(&registry, job_id);
        assert!(registry.token_for(job_id).is_none());
        assert!(registry.token_for(&stage_key).is_none());
        assert!(registry.token_for(&format!("{job_id}:transcribe")).is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn browser_finish_observes_cancellation_and_releases_stage() {
        let dir = test_dir("browser-cancel");
        let registry = std::sync::Arc::new(JobCancelRegistry::default());
        let job_id = "browser-cancel";
        registry.register_job(&format!("{job_id}:acquire"));
        let tracks = browser_fixture_tracks(job_id, &dir, &dir.join("audio.wav"));
        crate::finish_acquire_job(
            crate::artifact::StageSlot::register(&registry, job_id, ":acquire"),
            &registry,
            job_id,
            &Ok(AcquireOutcome::BrowserPrepared {
                tracks: tracks.clone(),
                work_dir: String::new(),
                delete_audio_after: false,
                language: None,
                whisper_model_id: "base".into(),
                export_webvtt: false,
            }),
        );
        let sink: SinkHandle = std::sync::Arc::new(CancelOnProgress {
            registry: registry.clone(),
            job_id: format!("{job_id}:transcribe"),
        });
        let result = finish_browser_queue_job_with_sink(
            &sink,
            &registry,
            job_id,
            &tracks,
            &[TimedTranscript::plain_text_only("hello")],
            "",
            false,
            &dir,
            false,
        );
        assert_eq!(result.unwrap_err(), pipeline::JOB_CANCELLED_MSG);
        assert!(!dir.join("track.txt").exists());
        crate::finish_browser_slot(&registry, job_id);
        assert!(registry.token_for(job_id).is_none());
        assert!(registry.token_for(&format!("{job_id}:acquire")).is_none());
        assert!(registry.token_for(&format!("{job_id}:transcribe")).is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn browser_finish_still_accepts_legacy_job_token() {
        let dir = test_dir("browser-legacy");
        let registry = JobCancelRegistry::default();
        let job_id = "browser-legacy";
        registry.register_job(job_id);
        let sink: SinkHandle = std::sync::Arc::new(NoopSink);
        let tracks = browser_fixture_tracks(job_id, &dir, &dir.join("audio.wav"));
        finish_browser_queue_job_with_sink(
            &sink,
            &registry,
            job_id,
            &tracks,
            &[TimedTranscript::plain_text_only("legacy")],
            "",
            false,
            &dir,
            false,
        )
        .unwrap();
        assert_eq!(fs::read_to_string(dir.join("track.txt")).unwrap(), "legacy");
        crate::finish_browser_slot(&registry, job_id);
        assert!(registry.token_for(job_id).is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn browser_finish_after_restoring_stage_slot() {
        let dir = test_dir("browser-restored");
        let registry = JobCancelRegistry::default();
        let job_id = "browser-restored";
        let sink: SinkHandle = std::sync::Arc::new(NoopSink);
        let persisted = BrowserTrackInfo {
            wav_path: dir.join("audio.wav").to_string_lossy().into_owned(),
            transcript_path: dir.join("track.txt").to_string_lossy().into_owned(),
            skip_transcribe: false,
        };
        let tracks = begin_browser_queue_job(
            &OutputLaw::with_reservations(None, output_names::Reservations::new()),
            &sink,
            &registry,
            job_id,
            1,
            "https://example.com/audio",
            "track",
            "2026-11-26",
            &browser_fixture_settings(&dir),
            &[persisted],
        )
        .unwrap()
        .expect("restored queue has no reservations");
        finish_browser_queue_job_with_sink(
            &sink,
            &registry,
            job_id,
            &tracks,
            &[TimedTranscript::plain_text_only("restored")],
            "",
            false,
            &dir,
            false,
        )
        .unwrap();
        assert_eq!(fs::read_to_string(dir.join("track.txt")).unwrap(), "restored");
        crate::finish_browser_slot(&registry, job_id);
        assert!(registry.token_for(&format!("{job_id}:transcribe")).is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    fn test_dir(name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("v2t-job-{}-{nonce}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn brief_video_exists_until_brief_finishes_even_on_error_or_cancellation() {
        let failed = || Err("brief failed".to_string());
        let cancelled = || Err(pipeline::JOB_CANCELLED_MSG.to_string());
        for (policy, result, kept) in [
            (BriefFailPolicy::FailJob, Ok(()), false),
            (BriefFailPolicy::FailJob, failed(), true),
            (BriefFailPolicy::FailJob, cancelled(), true),
            (BriefFailPolicy::KeepTranscript, failed(), false),
            (BriefFailPolicy::KeepTranscript, cancelled(), true),
        ] {
            let dir = tempfile::Builder::new()
                .prefix("v2t-work-")
                .tempdir()
                .unwrap();
            let work = dir.path().to_path_buf();
            let video = work.join("brief_video.mp4");
            fs::write(&video, b"video").unwrap();
            let expected = result.clone();
            let mut exists_during_brief = false;
            let returned = with_brief_work_dir(&work, policy, async {
                exists_during_brief = video.is_file();
                result
            })
            .await;
            assert_eq!(
                work.exists(),
                kept,
                "a failed or cancelled Brief keeps the files for a retry"
            );
            assert!(exists_during_brief, "video must exist during Brief");
            assert_eq!(returned, expected);
        }
    }

    #[test]
    fn kept_first_pass_video_can_use_non_mp4_container() {
        let dir = test_dir("brief-kept-video");
        let video = dir.join("video.webm");
        fs::write(&video, b"video").unwrap();
        assert_eq!(
            select_brief_video(&[video.clone()], false),
            Some(video.to_string_lossy().into_owned())
        );
        assert_eq!(select_brief_video(&[video.clone()], true), None);
        assert_eq!(select_brief_video(&[dir.join("missing.mp4")], false), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn resume_requires_vtt_pair_when_export_enabled() {
        let dir = test_dir("resume");
        let txt = dir.join("track.txt");
        fs::write(&txt, "hello").unwrap();
        assert!(!outputs_complete_for_resume(&txt, true).unwrap());
        assert!(outputs_complete_for_resume(&txt, false).unwrap());

        let vtt = txt.with_extension("vtt");
        fs::write(&vtt, "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nhello\n").unwrap();
        assert!(outputs_complete_for_resume(&txt, true).unwrap());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn multi_track_pair_naming_uses_same_stem() {
        let dir = test_dir("names");
        let t1 = dir.join("show_t1.txt");
        let t2 = dir.join("show_t2.txt");
        write_transcript_pair(
            &t1,
            &TimedTranscript {
                text: "one".into(),
                segments: vec![TimedSegment {
                    start_ms: 0,
                    end_ms: 100,
                    text: "one".into(),
                    speaker: None,
                }],
            },
            true,
        )
        .unwrap();
        write_transcript_pair(
            &t2,
            &TimedTranscript {
                text: "two".into(),
                segments: vec![TimedSegment {
                    start_ms: 0,
                    end_ms: 200,
                    text: "two".into(),
                    speaker: None,
                }],
            },
            true,
        )
        .unwrap();
        assert!(dir.join("show_t1.vtt").is_file());
        assert!(dir.join("show_t2.vtt").is_file());
        assert_ne!(
            fs::read_to_string(dir.join("show_t1.vtt")).unwrap(),
            fs::read_to_string(dir.join("show_t2.vtt")).unwrap()
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_vtt_after_txt_only_is_incomplete() {
        let dir = test_dir("incomplete");
        let txt = dir.join("only.txt");
        fs::write(&txt, "body").unwrap();
        assert!(!outputs_complete_for_resume(&txt, true).unwrap());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn format_webvtt_from_segments_is_valid() {
        let vtt = format_webvtt(&[TimedSegment {
            start_ms: 1_500,
            end_ms: 2_000,
            text: "cue".into(),
            speaker: None,
        }])
        .unwrap();
        assert!(vtt.starts_with("WEBVTT"));
        assert!(vtt.contains("00:00:01.500 --> 00:00:02.000"));
    }

    #[test]
    fn browser_prepared_serializes_job_specific_export_flag() {
        let outcome = ProcessQueueItemOutcome::BrowserPrepared {
            tracks: vec![],
            work_dir: "C:\\work".to_string(),
            delete_audio_after: false,
            language: None,
            whisper_model_id: "base".to_string(),
            export_webvtt: true,
        };
        let json = serde_json::to_value(outcome).unwrap();
        assert_eq!(json["kind"], "browserPrepared");
        assert_eq!(json["exportWebVtt"], true);
    }

    #[test]
    fn browser_track_writer_honors_enabled_and_disabled_export_flags() {
        let dir = test_dir("browser-finish");
        let timed_path = dir.join("timed.txt");
        let timed_track = BrowserTrackInfo {
            wav_path: dir.join("timed.wav").to_string_lossy().into_owned(),
            transcript_path: timed_path.to_string_lossy().into_owned(),
            skip_transcribe: false,
        };
        let timed = TimedTranscript {
            text: "hello".to_string(),
            segments: vec![TimedSegment {
                start_ms: 0,
                end_ms: 1_000,
                text: "hello".to_string(),
                speaker: None,
            }],
        };
        write_browser_track_result(&timed_track, &timed, true).unwrap();
        assert_eq!(fs::read_to_string(&timed_path).unwrap(), "[00:00:00] hello");
        assert!(timed_path.with_extension("vtt").is_file());

        let plain_path = dir.join("plain.txt");
        let plain_track = BrowserTrackInfo {
            wav_path: dir.join("plain.wav").to_string_lossy().into_owned(),
            transcript_path: plain_path.to_string_lossy().into_owned(),
            skip_transcribe: false,
        };
        write_browser_track_result(
            &plain_track,
            &TimedTranscript::plain_text_only("legacy"),
            false,
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&plain_path).unwrap(), "legacy");
        assert!(!plain_path.with_extension("vtt").exists());
        let _ = fs::remove_dir_all(dir);
    }
}

#[cfg(all(test, unix))]
mod stored_video_tests {
    #[test]
    fn a_video_that_is_itself_a_link_is_stored_as_written() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("private.mp4");
        std::fs::write(&real, b"video").unwrap();
        let link = dir.path().join("talk.mp4");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let stored = super::stored_video(link.to_str().unwrap());
        assert_eq!(stored, Some(link));
    }
}
