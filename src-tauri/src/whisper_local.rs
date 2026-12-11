use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command as TokioCommand;
use tokio_util::sync::CancellationToken;

use crate::effective_settings::{Reason, ReasonCode};
use crate::pipeline::{self, JOB_CANCELLED_MSG};
use crate::process_kill;
use crate::progress::{JobEvent, QueueJobProgressEvent, SettingNotAppliedEvent, SinkHandle};
use crate::settings::WhisperAcceleration;
use crate::whisper_accel::{
    launch_with_cpu_fallback, run_accelerator, Acceleration, TIMED_OUT_PREFIX,
};
use crate::timed_transcript::{
    build_cues_from_words, clip_segments_to_range, collapse_hallucination_loops,
    collect_loop_recovery_targets, compute_asr_vad_quality, find_loop_spans, has_hallucination_loops,
    merge_overlapping_chunk_transcripts, plain_text_from_segments, replace_time_range,
    require_timed_segments_for_export, secs_to_ms, shift_segments_by_ms, summarize_cue_quality,
    text_compression_ratio, unrecoverable_span_segments, validate_segments,
    validate_segments_against_media_duration, AsrDecodeRun, AsrLoopQuality, SegmentQualitySample,
    TimedSegment, TimedTranscript, TimedWord, CHUNK_OVERLAP_SECS, LOOP_RETRY_MARGIN_MS,
    LOOP_SPAN_MAX_RETRIES,
};
use crate::transcribe::{
    pcm_payload_bytes, TimedTranscribeOutcome, CHUNK_SECS, FFMPEG_CHUNK_TIMEOUT, MAX_UPLOAD_BYTES,
    PCM_BYTES_PER_SEC,
};
use tauri::Manager;

const WHISPER_TIMEOUT: Duration = Duration::from_secs(7200);
const WEBVTT_MAX_SEGMENT_CHARS: &str = "50";

type DecodeRuns = Mutex<Vec<AsrDecodeRun>>;

fn record_decode_run(
    runs: &DecodeRuns,
    args: &[String],
    isolated_clip: bool,
) -> Result<usize, String> {
    let value = |flag: &str| -> Result<Option<&str>, String> {
        match args.iter().position(|arg| arg == flag) {
            Some(index) => args
                .get(index + 1)
                .map(|s| Some(s.as_str()))
                .ok_or_else(|| format!("Missing whisper argument after {flag}")),
            None => Ok(None),
        }
    };
    let temperature = match value("-tp")? {
        Some(value) => value
            .parse::<f64>()
            .map_err(|e| format!("Invalid whisper temperature: {e}"))?,
        None => 0.0,
    };
    let vad_enabled = args.iter().any(|arg| arg == "--vad");
    let vad_model = if vad_enabled {
        let path = value("--vad-model")?.ok_or_else(|| "Missing whisper VAD model".to_string())?;
        Some(
            Path::new(path)
                .file_name()
                .ok_or_else(|| "Invalid whisper VAD model path".to_string())?
                .to_string_lossy()
                .into_owned(),
        )
    } else {
        None
    };
    let vad_min_speech_ms = match value("-vsd")? {
        Some(value) => Some(
            value
                .parse::<u32>()
                .map_err(|e| format!("Invalid whisper VAD duration: {e}"))?,
        ),
        None => None,
    };
    let mut runs = runs
        .lock()
        .map_err(|e| format!("Decode provenance lock failed: {e}"))?;
    let index = runs.len();
    runs.push(AsrDecodeRun {
        temperature,
        selected: false,
        condition_on_previous_text: true,
        isolated_clip,
        suppress_nst: args.iter().any(|arg| arg == "--suppress-nst"),
        vad_enabled,
        vad_model,
        vad_min_speech_ms,
        detected_language: None,
    });
    Ok(index)
}

/// The language whisper-cli says it chose: `auto-detected language: ru (p = 0.64)`.
fn parse_detected_language(stderr: &str) -> Option<String> {
    const MARK: &str = "auto-detected language:";
    let at = stderr.rfind(MARK)?;
    let code = stderr[at + MARK.len()..].split_whitespace().next()?;
    let valid = (2..=3).contains(&code.len()) && code.chars().all(|c| c.is_ascii_alphabetic());
    valid.then(|| code.to_ascii_lowercase())
}

/// The detected language of one run: only a run with `-l auto` detects one.
fn detected_language_of_run(args: &[String], stderr: &str) -> Option<String> {
    let at = args.iter().position(|a| a == "-l")?;
    if args.get(at + 1).map(String::as_str) != Some("auto") {
        return None;
    }
    parse_detected_language(stderr)
}

fn note_detected_language(runs: &DecodeRuns, index: usize, args: &[String], stderr: &[u8]) {
    let detected = detected_language_of_run(args, &String::from_utf8_lossy(stderr));
    if let (Some(detected), Ok(mut runs)) = (detected, runs.lock()) {
        if let Some(run) = runs.get_mut(index) {
            run.detected_language = Some(detected);
        }
    }
}

/// The language of the whole record: the one most of its selected pieces were heard in.
/// Repaired clips are short and do not count; a tie keeps the earlier piece's language.
pub(crate) fn record_detected_language(runs: &[AsrDecodeRun]) -> Option<String> {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for lang in runs
        .iter()
        .filter(|run| run.selected && !run.isolated_clip)
        .filter_map(|run| run.detected_language.as_deref())
    {
        match counts.iter_mut().find(|(l, _)| *l == lang) {
            Some((_, n)) => *n += 1,
            None => counts.push((lang, 1)),
        }
    }
    let best = counts.iter().map(|(_, n)| *n).max()?;
    counts
        .into_iter()
        .find(|(_, n)| *n == best)
        .map(|(l, _)| l.to_string())
}

fn safe_job_token(job_id: &str) -> String {
    job_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Heuristics: identify whisper.cpp stderr lines that indicate the GPU backend failed
/// to initialize (driver mismatch, CUDA missing, Vulkan loader gone) so we can fall back
/// to a previously-installed CPU build instead of failing the whole queue item.
pub(crate) fn looks_like_gpu_init_failure(stderr: &str) -> bool {
    let s = stderr.to_ascii_lowercase();
    const NEEDLES: &[&str] = &[
        "cudagetdevicecount",
        "cuda error",
        "cuda driver",
        "cublas",
        "no cuda-capable device",
        "failed to initialize vulkan",
        "vulkan: failed",
        "vk_error",
        "vulkan loader",
    ];
    NEEDLES.iter().any(|n| s.contains(n))
}

/// [`run_whisper_cli_with_progress`] with the one repeat on the processor (see `whisper_accel`).
/// `cpu_cli` is the installed processor build; `on_fallback` runs when that repeat is about to start.
#[allow(clippy::too_many_arguments)]
async fn run_whisper_cli_accelerated(
    acceleration: &Acceleration,
    cli: &Path,
    args: &[String],
    cancel: &CancellationToken,
    sink: &SinkHandle,
    job_id: &str,
    cpu_cli: impl FnOnce() -> Option<PathBuf>,
    on_fallback: impl FnOnce(),
) -> Result<std::process::Output, String> {
    let mode = acceleration.mode;
    launch_with_cpu_fallback(
        acceleration,
        cli,
        args,
        cancel,
        |stderr| {
            let cli = cli.to_path_buf();
            async move {
                // Asking Windows about the video card blocks.
                tokio::task::spawn_blocking(move || {
                    run_accelerator(mode, &cli, &stderr, || {
                        (
                            crate::gpu_detect::detect_gpu().kind,
                            crate::gpu_detect::vulkan_loader_present(),
                        )
                    })
                })
                .await
                .ok()
                .flatten()
            }
        },
        cpu_cli,
        |from, detail| {
            report_acceleration_failure(sink, job_id, from, detail);
            on_fallback();
        },
        |cli, args| async move {
            run_whisper_cli_with_progress(&cli, &args, WHISPER_TIMEOUT, cancel, sink, job_id).await
        },
    )
    .await
}

/// The reason goes into the state of the job (window and REST), the details into the log.
fn report_acceleration_failure(
    sink: &SinkHandle,
    job_id: &str,
    from: WhisperAcceleration,
    detail: &str,
) {
    sink.emit(JobEvent::SettingNotApplied(SettingNotAppliedEvent {
        job_id: job_id.to_string(),
        reason: Reason {
            field: "whisperAcceleration",
            requested: serde_json::to_value(from).unwrap_or_default(),
            effective: serde_json::Value::from("cpu"),
            reason_code: ReasonCode::AccelerationFailed,
        },
    }));
    // The window knows the fall-back by the words "falling back to CPU" in a progress line.
    sink.emit(JobEvent::QueueJobProgress(QueueJobProgressEvent {
        job_id: job_id.to_string(),
        phase: "whisper".to_string(),
        message: "[whisper] Accelerated run failed, falling back to CPU (slower)".to_string(),
        subtask_index: None,
        subtask_total: None,
        subtask_percent: None,
    }));
    pipeline::emit_pipeline_text(sink, job_id, "whisper", detail);
}

/// Parse a line like `whisper_print_progress_callback: 10% done` or `45%`.
fn parse_whisper_progress_pct(line: &str) -> Option<u8> {
    let pos = line.find('%')?;
    let mut start = pos;
    while start > 0 && line.as_bytes()[start - 1].is_ascii_digit() {
        start -= 1;
    }
    if start == pos {
        return None;
    }
    let num: u32 = line[start..pos].parse().ok()?;
    if num <= 100 {
        Some(num as u8)
    } else {
        None
    }
}

fn apply_win_no_window(cmd: &mut TokioCommand) {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

async fn run_whisper_cli_with_progress(
    cli: &Path,
    args: &[String],
    timeout: Duration,
    cancel: &CancellationToken,
    sink: &SinkHandle,
    job_id: &str,
) -> Result<std::process::Output, String> {
    if cancel.is_cancelled() {
        return Err(JOB_CANCELLED_MSG.to_string());
    }
    let mut cmd = TokioCommand::new(cli);
    cmd.args(args);
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    apply_win_no_window(&mut cmd);
    process_kill::configure_command(&mut cmd);

    let mut child = cmd
        .spawn()
        .map_err(|e| crate::component_fault::spawn_failed(cli, "Failed to spawn whisper-cli", &e))?;
    let pid = child.id();

    let stderr = child.stderr.take().ok_or("whisper-cli: no stderr pipe")?;
    let stdout = child.stdout.take().ok_or("whisper-cli: no stdout pipe")?;

    let sink_emit = Arc::clone(sink);
    let jid = job_id.to_string();
    let stderr_task = tokio::spawn(async move {
        let mut reader = BufReader::new(stderr);
        let mut line = String::new();
        let mut last_pct: Option<u8> = None;
        let mut full = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line).await {
                Ok(0) => break,
                Ok(_) => {
                    full.push_str(&line);
                    if let Some(p) = parse_whisper_progress_pct(line.trim_end()) {
                        if last_pct != Some(p) {
                            last_pct = Some(p);
                            let msg = format!("Local Whisper: {p}%");
                            sink_emit.emit(JobEvent::QueueJobProgress(QueueJobProgressEvent {
                                job_id: jid.clone(),
                                phase: "whisper".to_string(),
                                message: msg,
                                subtask_index: None,
                                subtask_total: None,
                                subtask_percent: None,
                            }));
                        }
                    }
                }
                Err(_) => break,
            }
        }
        full
    });

    let stdout_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        let mut r = BufReader::new(stdout);
        let _ = r.read_to_end(&mut buf).await;
        buf
    });

    let status = tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            if let Some(p) = pid {
                process_kill::kill_process_tree(p);
            }
            stderr_task.abort();
            stdout_task.abort();
            return Err(JOB_CANCELLED_MSG.to_string());
        }
        r = tokio::time::timeout(timeout, async { child.wait().await.map_err(|e| e.to_string()) }) => {
            match r {
                Ok(Ok(st)) => st,
                Ok(Err(e)) => return Err(e),
                Err(_) => {
                    if let Some(p) = pid {
                        process_kill::kill_process_tree(p);
                    }
                    stderr_task.abort();
                    stdout_task.abort();
                    return Err(format!("{TIMED_OUT_PREFIX} {:?}", timeout));
                }
            }
        }
    };

    let stderr_text = stderr_task
        .await
        .map_err(|e| format!("whisper stderr task: {e}"))?;
    let stdout_bytes = stdout_task
        .await
        .map_err(|e| format!("whisper stdout task: {e}"))?;

    if cancel.is_cancelled() {
        return Err(JOB_CANCELLED_MSG.to_string());
    }
    Ok(std::process::Output {
        status,
        stdout: stdout_bytes,
        stderr: stderr_text.into_bytes(),
    })
}

/// Map a ggml model path/filename to a whisper.cpp `-dtw` preset.
/// Unknown names return `None` (caller omits `-dtw`).
pub(crate) fn dtw_preset_from_model_path(model_path: &Path) -> Option<&'static str> {
    let stem = model_path.file_stem()?.to_str()?.to_ascii_lowercase();
    let mut name = stem.strip_prefix("ggml-").unwrap_or(&stem).to_string();
    for suffix in ["-q5_0", "-q5_1", "-q8_0", "-q4_0", "-q4_1", "-tdrz"] {
        if let Some(stripped) = name.strip_suffix(suffix) {
            name = stripped.to_string();
            break;
        }
    }
    let normalized = name.replace('-', ".");
    match normalized.as_str() {
        "tiny" => Some("tiny"),
        "tiny.en" => Some("tiny.en"),
        "base" => Some("base"),
        "base.en" => Some("base.en"),
        "small" => Some("small"),
        "small.en" => Some("small.en"),
        "medium" => Some("medium"),
        "medium.en" => Some("medium.en"),
        "large.v1" => Some("large.v1"),
        "large.v2" => Some("large.v2"),
        "large.v3" => Some("large.v3"),
        "large.v3.turbo" => Some("large.v3.turbo"),
        _ => None,
    }
}

/// Locate a Silero/VAD ggml model under `{app_data}/models`.
/// Prefers current upstream `ggml-silero-v6.2.0.bin`, then older pinned names,
/// else any `*silero*.bin` / `*vad*.bin`.
pub(crate) fn locate_vad_model(app: &tauri::AppHandle) -> Option<PathBuf> {
    let models = app.path().app_data_dir().ok()?.join("models");
    if !models.is_dir() {
        return None;
    }
    const PREFERRED: &[&str] = &[
        "ggml-silero-v6.2.0.bin",
        "ggml-silero-v5.1.2.bin",
        "silero-v6.2.0-ggml.bin",
    ];
    for name in PREFERRED {
        let candidate = models.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let mut matches: Vec<PathBuf> = std::fs::read_dir(&models)
        .ok()?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("bin"))
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        let lower = name.to_ascii_lowercase();
                        lower.contains("silero") || lower.contains("vad")
                    })
        })
        .collect();
    matches.sort();
    matches.into_iter().next()
}

/// Run whisper.cpp `whisper-cli` (or compatible `main`) on one WAV.
///
/// When `export_webvtt` is true, requests full JSON (`-ojf`) and parses factual
/// word/segment offsets. When false, keeps the legacy `-otxt` path.
///
/// When `label_speakers` is true (with WebVTT), adds `-tdrz` and forces `-l en`.
/// Callers must pass speakers only when [`crate::settings::label_speakers_effective`]
/// is true — otherwise Russian (and other) jobs are destroyed by English decode.
#[allow(clippy::too_many_arguments)]
async fn transcribe_one_wav(
    wav_path: &Path,
    cli: &Path,
    model_path: &Path,
    vad_model: Option<&Path>,
    language: Option<&str>,
    out_base: &Path,
    export_webvtt: bool,
    label_speakers: bool,
    cancel: &CancellationToken,
    sink: &SinkHandle,
    app: &tauri::AppHandle,
    job_id: &str,
    runs: &DecodeRuns,
    acceleration: &Acceleration,
) -> Result<(TimedTranscript, Vec<SegmentQualitySample>), String> {
    transcribe_one_wav_opts(
        wav_path,
        cli,
        model_path,
        vad_model,
        language,
        out_base,
        export_webvtt,
        label_speakers,
        false,
        cancel,
        sink,
        app,
        job_id,
        runs,
        acceleration,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
fn build_whisper_args(
    wav_path: &Path,
    model_path: &Path,
    vad_model: Option<&Path>,
    language: Option<&str>,
    out_base: &Path,
    export_webvtt: bool,
    label_speakers: bool,
    force_no_vad: bool,
) -> Vec<String> {
    let use_tdrz = export_webvtt && label_speakers;
    let lang = if use_tdrz {
        "en".to_string()
    } else {
        match language {
            Some(l) if !l.trim().is_empty() => l.trim().to_string(),
            _ => "auto".to_string(),
        }
    };

    let mut args: Vec<String> = vec![
        "-m".into(),
        model_path.to_string_lossy().into_owned(),
        "-f".into(),
        wav_path.to_string_lossy().into_owned(),
        "-of".into(),
        out_base.to_string_lossy().into_owned(),
        "-nt".into(),
        "-l".into(),
        lang,
    ];
    if use_tdrz {
        args.push("-tdrz".into());
    }
    if export_webvtt {
        args.push("-ojf".into());
        args.push("-ml".into());
        args.push(WEBVTT_MAX_SEGMENT_CHARS.into());
        args.push("-sow".into());
        // Suppress non-speech tokens — reduces silence/crosstalk hallucination loops.
        args.push("--suppress-nst".into());
        if let Some(preset) = dtw_preset_from_model_path(model_path) {
            args.push("-dtw".into());
            args.push(preset.into());
        }
        if !force_no_vad {
            if let Some(vad_model) = vad_model {
                args.push("--vad".into());
                args.push("--vad-model".into());
                args.push(vad_model.to_string_lossy().into_owned());
                args.push("-vsd".into());
                args.push("300".into());
            }
        }
    } else {
        args.push("-otxt".into());
        args.push("--suppress-nst".into());
    }
    args
}

/// `force_no_vad`: surgical span clips — VAD has hung on short noisy windows in production.
#[allow(clippy::too_many_arguments)]
async fn transcribe_one_wav_opts(
    wav_path: &Path,
    cli: &Path,
    model_path: &Path,
    vad_model: Option<&Path>,
    language: Option<&str>,
    out_base: &Path,
    export_webvtt: bool,
    label_speakers: bool,
    force_no_vad: bool,
    cancel: &CancellationToken,
    sink: &SinkHandle,
    app: &tauri::AppHandle,
    job_id: &str,
    runs: &DecodeRuns,
    acceleration: &Acceleration,
) -> Result<(TimedTranscript, Vec<SegmentQualitySample>), String> {
    let args = build_whisper_args(
        wav_path,
        model_path,
        vad_model,
        language,
        out_base,
        export_webvtt,
        label_speakers,
        force_no_vad,
    );
    let mut primary_run = record_decode_run(runs, &args, force_no_vad)?;
    let mut fell_back = false;
    let out = run_whisper_cli_accelerated(
        acceleration,
        cli,
        &args,
        cancel,
        sink,
        job_id,
        || crate::tool_download::locate_installed_cpu_whisper_cli(app),
        || fell_back = true,
    )
    .await?;
    if fell_back {
        // The repeat is a decode of its own; the failed one stays unselected.
        primary_run = record_decode_run(runs, &args, force_no_vad)?;
    }
    if !out.status.success() {
        return Err(format!(
            "whisper-cli failed (exit {}): {}",
            out.status.code().unwrap_or(-1),
            pipeline::tail_stderr(&out.stderr)
        ));
    }
    note_detected_language(runs, primary_run, &args, &out.stderr);

    let (transcript, quality_samples) =
        read_whisper_transcript(out_base, export_webvtt, label_speakers)?;

    let retry_run = Mutex::new(None);
    let (transcript, quality_samples, retried) = finish_whisper_decode(
        transcript,
        quality_samples,
        export_webvtt,
        cancel,
        sink,
        job_id,
        || async {
            let retry_base = out_base.with_file_name(format!(
                "{}-antiloop",
                out_base
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("v2t-whisper")
            ));
            let retry_args = build_retry_args(&args, &retry_base, force_no_vad, || {
                vad_model.map(Path::to_path_buf)
            });
            let index = record_decode_run(runs, &retry_args, force_no_vad)?;
            *retry_run
                .lock()
                .map_err(|e| format!("Decode provenance lock failed: {e}"))? = Some(index);
            let result = match run_whisper_cli_accelerated(
                acceleration,
                cli,
                &retry_args,
                cancel,
                sink,
                job_id,
                || crate::tool_download::locate_installed_cpu_whisper_cli(app),
                || {},
            )
            .await
            {
                Ok(retry_out) if retry_out.status.success() => {
                    note_detected_language(runs, index, &retry_args, &retry_out.stderr);
                    read_whisper_transcript(&retry_base, export_webvtt, label_speakers).map(Some)
                }
                Ok(retry_out) => Err(format!(
                    "whisper-cli failed (exit {}): {}",
                    retry_out.status.code().unwrap_or(-1),
                    pipeline::tail_stderr(&retry_out.stderr)
                )),
                Err(e) => Err(e),
            };
            let _ = std::fs::remove_file(retry_base.with_extension("json"));
            let _ = std::fs::remove_file(retry_base.with_extension("txt"));
            result
        },
    )
    .await?;
    let selected = if retried {
        retry_run
            .into_inner()
            .map_err(|e| format!("Decode provenance lock failed: {e}"))?
            .ok_or_else(|| "Missing retry provenance".to_string())?
    } else {
        primary_run
    };
    let mut runs = runs
        .lock()
        .map_err(|e| format!("Decode provenance lock failed: {e}"))?;
    runs.get_mut(selected)
        .ok_or_else(|| "Missing selected decode provenance".to_string())?
        .selected = true;
    Ok((transcript, quality_samples))
}

async fn finish_whisper_decode<F, Fut>(
    mut transcript: TimedTranscript,
    mut quality_samples: Vec<SegmentQualitySample>,
    export_webvtt: bool,
    cancel: &CancellationToken,
    sink: &SinkHandle,
    job_id: &str,
    retry: F,
) -> Result<(TimedTranscript, Vec<SegmentQualitySample>, bool), String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<
        Output = Result<Option<(TimedTranscript, Vec<SegmentQualitySample>)>, String>,
    >,
{
    if cancel.is_cancelled() {
        return Err(JOB_CANCELLED_MSG.to_string());
    }
    // One anti-loop retry: temperature bump + VAD (if not already) when the first
    // pass produced consecutive identical cues (classic silence hallucination).
    let mut selected_retry = false;
    if has_hallucination_loops(&transcript) {
        sink.emit(JobEvent::QueueJobProgress(QueueJobProgressEvent {
            job_id: job_id.to_string(),
            phase: "whisper".to_string(),
            message: "ASR loop detected — retrying chunk with temperature + VAD…".into(),
            subtask_index: None,
            subtask_total: None,
            subtask_percent: None,
        }));
        if cancel.is_cancelled() {
            return Err(JOB_CANCELLED_MSG.to_string());
        }
        let retry_result = retry().await;
        if cancel.is_cancelled() {
            return Err(JOB_CANCELLED_MSG.to_string());
        }
        match retry_result {
            Err(e) if e == JOB_CANCELLED_MSG => return Err(e),
            Ok(Some((retried, retried_samples)))
                if retry_preserves_first(&transcript, &retried) =>
            {
                transcript = retried;
                quality_samples = retried_samples;
                selected_retry = true;
            }
            other => {
                let reason = match other {
                    Ok(Some(_)) => "retry did not preserve the first result".to_string(),
                    Ok(None) => "retry produced no readable result".to_string(),
                    Err(e) => format!("retry failed: {e}"),
                };
                sink.emit(JobEvent::QueueJobProgress(QueueJobProgressEvent {
                    job_id: job_id.to_string(),
                    phase: "whisper".to_string(),
                    message: format!("ASR {reason}; keeping the first result"),
                    subtask_index: None,
                    subtask_total: None,
                    subtask_percent: None,
                }));
            }
        }
    }

    let (transcript, loop_stats) = collapse_hallucination_loops(transcript);
    if loop_stats.had_loops() {
        sink.emit(JobEvent::QueueJobProgress(QueueJobProgressEvent {
            job_id: job_id.to_string(),
            phase: "whisper".to_string(),
            message: format!(
                "Collapsed {} ASR loop(s) (~{:.1} min marked lost)",
                loop_stats.collapsed_runs,
                loop_stats.lost_ms as f64 / 60_000.0
            ),
            subtask_index: None,
            subtask_total: None,
            subtask_percent: None,
        }));
    }

    if cancel.is_cancelled() {
        return Err(JOB_CANCELLED_MSG.to_string());
    }
    if export_webvtt {
        require_timed_segments_for_export(&transcript, true, "Local Whisper")?;
    }
    Ok((transcript, quality_samples, selected_retry))
}

fn retry_preserves_first(first: &TimedTranscript, retry: &TimedTranscript) -> bool {
    let spans = find_loop_spans(first);
    if spans.is_empty()
        || retry.segments.is_empty()
        || validate_segments(&retry.segments).is_err()
        || has_hallucination_loops(retry)
        || retry.segments.iter().any(|segment| {
            let text = segment.text.trim_start();
            text.starts_with("[lost ") || text.starts_with("[unrecoverable ")
        })
        || spans.iter().any(|span| {
            !retry
                .segments
                .iter()
                .any(|segment| segment.start_ms < span.to_ms && segment.end_ms > span.from_ms)
        })
    {
        return false;
    }

    // Trust only cues wholly outside loop spans, and compare them in their time region.
    for i in 0..=spans.len() {
        let from = if i == 0 { 0 } else { spans[i - 1].to_ms };
        let to = if i == spans.len() {
            u64::MAX
        } else {
            spans[i].from_ms
        };
        let trusted: Vec<TimedSegment> = first
            .segments
            .iter()
            .filter(|s| s.start_ms >= from && s.end_ms <= to)
            .cloned()
            .collect();
        let candidates: Vec<TimedSegment> = retry
            .segments
            .iter()
            .filter(|s| s.start_ms < to && s.end_ms > from)
            .cloned()
            .collect();
        let first_text = plain_text_from_segments(&trusted).to_lowercase();
        let retry_text = plain_text_from_segments(&candidates).to_lowercase();
        let mut available = std::collections::HashMap::new();
        for token in retry_text.split_whitespace() {
            *available.entry(token).or_insert(0usize) += 1;
        }
        for token in first_text.split_whitespace() {
            match available.get_mut(token) {
                Some(count) if *count > 0 => *count -= 1,
                _ => return false,
            }
        }
    }
    true
}

fn build_retry_args(
    args: &[String],
    retry_base: &Path,
    force_no_vad: bool,
    locate_vad: impl FnOnce() -> Option<PathBuf>,
) -> Vec<String> {
    let mut retry_args = args.to_vec();
    if let Some(idx) = retry_args.iter().position(|a| a == "-of") {
        if idx + 1 < retry_args.len() {
            retry_args[idx + 1] = retry_base.to_string_lossy().into_owned();
        }
    } else {
        retry_args.push("-of".into());
        retry_args.push(retry_base.to_string_lossy().into_owned());
    }
    if !force_no_vad && !retry_args.iter().any(|a| a == "--vad") {
        if let Some(vad_model) = locate_vad() {
            retry_args.push("--vad".into());
            retry_args.push("--vad-model".into());
            retry_args.push(vad_model.to_string_lossy().into_owned());
            retry_args.push("-vsd".into());
            retry_args.push("400".into());
        }
    }
    retry_args.push("-tp".into());
    retry_args.push("0.20".into());
    retry_args
}

fn read_whisper_transcript(
    out_base: &Path,
    export_webvtt: bool,
    label_speakers: bool,
) -> Result<(TimedTranscript, Vec<SegmentQualitySample>), String> {
    if export_webvtt {
        let json_path = out_base.with_extension("json");
        let json = match read_text_file_lossy(&json_path) {
            Ok(body) => body,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!(
                    "Local Whisper WebVTT export failed: whisper-cli did not write expected {} (check whisper-cli version / -oj support)",
                    json_path.display()
                ));
            }
            Err(e) => return Err(format!("read whisper json: {e}")),
        };
        let (transcript, samples) = parse_whisper_json_with_quality(&json, label_speakers)?;
        let _ = std::fs::remove_file(&json_path);
        Ok((transcript, samples))
    } else {
        let read_path = out_base.with_extension("txt");
        let text = match read_text_file_lossy(&read_path) {
            Ok(body) => body,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!(
                    "whisper-cli did not write expected {} (check whisper-cli version / flags)",
                    read_path.display()
                ));
            }
            Err(e) => return Err(format!("read whisper txt: {e}")),
        };
        let transcript = TimedTranscript::plain_text_only(text.trim().to_string());
        let _ = std::fs::remove_file(&read_path);
        Ok((transcript, Vec::new()))
    }
}

/// Read a whisper-cli output file. Some builds emit non-UTF-8 bytes inside
/// otherwise-valid JSON/text (speaker labels, metadata). `read_to_string`
/// fails with "stream did not contain valid UTF-8"; lossy decode keeps the
/// transcript usable instead of failing the whole job (and forcing re-download).
fn read_text_file_lossy(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    Ok(match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(&e.into_bytes()).into_owned(),
    })
}

#[derive(Debug, Deserialize)]
struct WhisperJsonOffsets {
    from: i64,
    to: i64,
}

#[derive(Debug, Deserialize)]
struct WhisperJsonTimestamps {
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    to: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WhisperJsonToken {
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    offsets: Option<WhisperJsonOffsets>,
    #[serde(default)]
    t_dtw: Option<f64>,
    /// Token probability from whisper.cpp `-ojf` (0..1).
    #[serde(default)]
    p: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct WhisperJsonSegment {
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    offsets: Option<WhisperJsonOffsets>,
    #[serde(default)]
    timestamps: Option<WhisperJsonTimestamps>,
    #[serde(default)]
    start: Option<f64>,
    #[serde(default)]
    end: Option<f64>,
    #[serde(default)]
    tokens: Option<Vec<WhisperJsonToken>>,
    /// tinydiarize: when true, the next segment belongs to the other speaker.
    #[serde(default)]
    speaker_turn_next: Option<bool>,
    /// Present on some OpenAI-compatible / newer dumps (not always in whisper.cpp).
    #[serde(default)]
    avg_logprob: Option<f64>,
    #[serde(default)]
    compression_ratio: Option<f64>,
    #[serde(default)]
    no_speech_prob: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct WhisperJsonRoot {
    #[serde(default)]
    transcription: Option<Vec<WhisperJsonSegment>>,
    #[serde(default)]
    segments: Option<Vec<WhisperJsonSegment>>,
    #[serde(default)]
    text: Option<String>,
}

/// Parse whisper.cpp `-oj` / `-ojf` JSON into a timed transcript.
///
/// Prefers word cues rebuilt from full-JSON tokens when present; otherwise:
/// - `{ "transcription": [ { "offsets": {"from","to"}, "text" } ] }`
/// - `{ "segments": [ { "start","end","text" } ] }` (seconds)
/// - timestamp strings `00:00:00,000` / `00:00:00.000` as a fallback when offsets are absent
///
/// When `label_speakers` is true, uses segment-level fallback (so tinydiarize
/// `speaker_turn_next` turns are preserved) and assigns Person 1 / Person 2.
///
/// Word-cue rebuild failures do **not** fail the job: fall back to segment-level
/// cues, then to plain text without segments (caller writes a VTT-skipped stub).
pub fn parse_whisper_json(body: &str, label_speakers: bool) -> Result<TimedTranscript, String> {
    Ok(parse_whisper_json_with_quality(body, label_speakers)?.0)
}

/// Like [`parse_whisper_json`], also returns decoder quality samples for TASK-ASR-L4.
pub fn parse_whisper_json_with_quality(
    body: &str,
    label_speakers: bool,
) -> Result<(TimedTranscript, Vec<SegmentQualitySample>), String> {
    let root: WhisperJsonRoot = serde_json::from_str(body)
        .map_err(|e| format!("Local Whisper WebVTT export failed: invalid JSON ({e})"))?;

    let raw_segments: &[WhisperJsonSegment] = root
        .transcription
        .as_deref()
        .or(root.segments.as_deref())
        .unwrap_or(&[]);

    let words = if label_speakers {
        words_from_whisper_segments_labeled(raw_segments)?
    } else {
        words_from_whisper_segments(raw_segments)
    };

    let segments = if !words.is_empty() {
        match build_cues_from_words(&words) {
            Ok(cues) => cues,
            Err(_) => match parse_whisper_segments_fallback(raw_segments, label_speakers) {
                Ok(fallback) => fallback,
                Err(_) => Vec::new(),
            },
        }
    } else {
        match parse_whisper_segments_fallback(raw_segments, label_speakers) {
            Ok(fallback) => fallback,
            Err(_) => Vec::new(),
        }
    };

    let text = if segments.is_empty() {
        root.text
            .as_deref()
            .map(|value| {
                if label_speakers {
                    strip_speaker_turn_markers(value)
                } else {
                    value.trim().to_string()
                }
            })
            .filter(|value| !value.is_empty())
            .or_else(|| {
                let joined = raw_segments
                    .iter()
                    .filter_map(|segment| {
                        let raw = segment.text.as_deref()?.trim();
                        if raw.is_empty() {
                            return None;
                        }
                        Some(if label_speakers {
                            strip_speaker_turn_markers(raw)
                        } else {
                            raw.to_string()
                        })
                    })
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                if joined.is_empty() {
                    None
                } else {
                    Some(joined)
                }
            })
            .unwrap_or_default()
    } else {
        plain_text_from_segments(&segments)
    };

    let samples = quality_samples_from_whisper_segments(raw_segments);
    Ok((TimedTranscript { text, segments }, samples))
}

fn quality_samples_from_whisper_segments(
    raw_segments: &[WhisperJsonSegment],
) -> Vec<SegmentQualitySample> {
    let mut out = Vec::new();
    for (index, segment) in raw_segments.iter().enumerate() {
        let Ok((start_ms, end_ms)) = segment_bounds_ms(segment, index) else {
            continue;
        };
        if end_ms <= start_ms {
            continue;
        }
        let text = strip_speaker_turn_markers(segment.text.as_deref().unwrap_or(""));
        let avg_logprob = segment
            .avg_logprob
            .or_else(|| avg_logprob_from_token_probs(segment.tokens.as_deref().unwrap_or(&[])));
        let compression_ratio = segment
            .compression_ratio
            .or_else(|| {
                let cleaned = text.trim();
                if cleaned.is_empty() {
                    None
                } else {
                    Some(text_compression_ratio(cleaned))
                }
            });
        let no_speech_prob = segment.no_speech_prob;
        if avg_logprob.is_none() && compression_ratio.is_none() && no_speech_prob.is_none() {
            continue;
        }
        out.push(SegmentQualitySample {
            start_ms,
            end_ms,
            avg_logprob,
            compression_ratio,
            no_speech_prob,
        });
    }
    out
}

fn avg_logprob_from_token_probs(tokens: &[WhisperJsonToken]) -> Option<f64> {
    let mut sum = 0.0;
    let mut n = 0u32;
    for token in tokens {
        let raw = token.text.as_deref().unwrap_or("");
        if raw.is_empty() || is_whisper_special_token(raw) {
            continue;
        }
        let Some(p) = token.p else {
            continue;
        };
        if p <= 0.0 {
            continue;
        }
        sum += p.ln();
        n += 1;
    }
    if n == 0 {
        None
    } else {
        Some(sum / f64::from(n))
    }
}

fn shift_quality_samples(samples: &[SegmentQualitySample], offset_ms: u64) -> Vec<SegmentQualitySample> {
    samples
        .iter()
        .map(|s| SegmentQualitySample {
            start_ms: s.start_ms.saturating_add(offset_ms),
            end_ms: s.end_ms.saturating_add(offset_ms),
            avg_logprob: s.avg_logprob,
            compression_ratio: s.compression_ratio,
            no_speech_prob: s.no_speech_prob,
        })
        .collect()
}

fn strip_speaker_turn_markers(text: &str) -> String {
    let mut cleaned = text
        .replace("[SPEAKER_TURN]", "")
        .replace("(SPEAKER_TURN)", "");
    while cleaned.contains("  ") {
        cleaned = cleaned.replace("  ", " ");
    }
    cleaned.trim().to_string()
}

fn words_from_whisper_segments(raw_segments: &[WhisperJsonSegment]) -> Vec<TimedWord> {
    let mut token_timings: Vec<(String, u64, u64)> = Vec::new();
    for (index, segment) in raw_segments.iter().enumerate() {
        token_timings.extend(segment_token_timings(segment, index));
    }
    merge_whisper_tokens_into_words(&token_timings)
}

/// How far (ms) token times may stray outside their segment before they are
/// treated as being on another timeline.
const TOKEN_OUTSIDE_SEGMENT_TOLERANCE_MS: u64 = 250;

/// Timed, non-special tokens of one segment, on the segment's timeline.
///
/// whisper.cpp 1.9.6 with `--vad` writes segment `offsets` on the original
/// timeline but token `offsets` on the VAD-shortened one (silence cut out), so
/// tokens can sit minutes before their segment. When the tokens do not fit the
/// segment span, see [`fit_token_timings_to_segment`]. Tokens that already fit
/// (no VAD) are returned unchanged.
fn segment_token_timings(segment: &WhisperJsonSegment, index: usize) -> Vec<(String, u64, u64)> {
    let Some(tokens) = segment.tokens.as_ref() else {
        return Vec::new();
    };
    let mut token_timings: Vec<(String, u64, u64)> = Vec::new();
    for token in tokens {
        let raw_text = token.text.as_deref().unwrap_or("");
        if raw_text.is_empty() || is_whisper_special_token(raw_text) {
            continue;
        }
        let Some((start_ms, end_ms)) = token_bounds_ms(token) else {
            continue;
        };
        if end_ms <= start_ms {
            continue;
        }
        token_timings.push((raw_text.to_string(), start_ms, end_ms));
    }
    if let Ok((seg_from, seg_to)) = segment_bounds_ms(segment, index) {
        fit_token_timings_to_segment(&mut token_timings, seg_from, seg_to);
    }
    token_timings
}

/// Move token times onto the segment span `[seg_from, seg_to]` when they do not
/// fit inside it (with [`TOKEN_OUTSIDE_SEGMENT_TOLERANCE_MS`]).
///
/// The tokens are shifted so the first one starts at `seg_from`; order, word
/// durations and the gaps between words are kept. Only when the tokens span more
/// than the segment are they scaled linearly onto it instead.
fn fit_token_timings_to_segment(timings: &mut [(String, u64, u64)], seg_from: u64, seg_to: u64) {
    if seg_to <= seg_from {
        return;
    }
    let Some(tok_from) = timings.iter().map(|(_, start, _)| *start).min() else {
        return;
    };
    let tok_to = timings.iter().map(|(_, _, end)| *end).max().unwrap_or(tok_from);
    let fits = tok_from.saturating_add(TOKEN_OUTSIDE_SEGMENT_TOLERANCE_MS) >= seg_from
        && tok_to <= seg_to.saturating_add(TOKEN_OUTSIDE_SEGMENT_TOLERANCE_MS);
    if fits {
        return;
    }
    let tok_span = tok_to.saturating_sub(tok_from);
    let seg_span = seg_to - seg_from;
    let map = |t: u64| -> u64 {
        let rel = t.saturating_sub(tok_from);
        if tok_span <= seg_span {
            seg_from + rel
        } else {
            let scaled = u128::from(rel) * u128::from(seg_span) / u128::from(tok_span);
            seg_from + scaled as u64
        }
    };
    for (_, start, end) in timings.iter_mut() {
        let new_start = map(*start);
        let new_end = map(*end).max(new_start.saturating_add(1));
        *start = new_start;
        *end = new_end;
    }
}

/// Like [`words_from_whisper_segments`], but stamps Person 1 / Person 2 from
/// tinydiarize `speaker_turn_next` and fills gaps when a segment has no tokens.
fn words_from_whisper_segments_labeled(
    raw_segments: &[WhisperJsonSegment],
) -> Result<Vec<TimedWord>, String> {
    let mut words = Vec::new();
    let mut person: u8 = 1;
    for (index, segment) in raw_segments.iter().enumerate() {
        let speaker = Some(format!("Person {person}"));
        let cleaned = strip_speaker_turn_markers(segment.text.as_deref().unwrap_or(""));
        let mut from_tokens =
            merge_whisper_tokens_into_words(&segment_token_timings(segment, index));
        for word in &mut from_tokens {
            word.speaker = speaker.clone();
        }

        if from_tokens.is_empty() && !cleaned.is_empty() {
            let (start_ms, end_ms) = segment_bounds_ms(segment, index)?;
            from_tokens = interpolate_words_in_span(&cleaned, start_ms, end_ms, speaker);
        }

        words.extend(from_tokens);

        if segment.speaker_turn_next == Some(true) {
            person = if person == 1 { 2 } else { 1 };
        }
    }
    Ok(words)
}

fn segment_bounds_ms(segment: &WhisperJsonSegment, index: usize) -> Result<(u64, u64), String> {
    if let Some(offsets) = &segment.offsets {
        if offsets.to <= offsets.from {
            return Err(format!(
                "Local Whisper WebVTT export failed: segment {index} has end <= start"
            ));
        }
        return Ok((offsets.from.max(0) as u64, offsets.to.max(0) as u64));
    }
    if let (Some(start), Some(end)) = (segment.start, segment.end) {
        let start_ms = secs_to_ms(start);
        let end_ms = secs_to_ms(end);
        if end_ms <= start_ms {
            return Err(format!(
                "Local Whisper WebVTT export failed: segment {index} has end <= start"
            ));
        }
        return Ok((start_ms, end_ms));
    }
    if let Some(timestamps) = &segment.timestamps {
        let from = timestamps.from.as_deref().ok_or_else(|| {
            format!("Local Whisper WebVTT export failed: segment {index} missing timestamp from")
        })?;
        let to = timestamps.to.as_deref().ok_or_else(|| {
            format!("Local Whisper WebVTT export failed: segment {index} missing timestamp to")
        })?;
        let start_ms = parse_whisper_clock_to_ms(from)?;
        let end_ms = parse_whisper_clock_to_ms(to)?;
        if end_ms <= start_ms {
            return Err(format!(
                "Local Whisper WebVTT export failed: segment {index} has end <= start"
            ));
        }
        return Ok((start_ms, end_ms));
    }
    Err(format!(
        "Local Whisper WebVTT export failed: segment {index} has no offsets/timestamps"
    ))
}

/// Split a factual segment span into per-word timings (linear interpolation).
/// Used only when whisper.cpp omitted token offsets for that segment.
fn interpolate_words_in_span(
    text: &str,
    start_ms: u64,
    end_ms: u64,
    speaker: Option<String>,
) -> Vec<TimedWord> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.is_empty() {
        return Vec::new();
    }
    let duration = end_ms.saturating_sub(start_ms).max(1);
    let count = parts.len() as u64;
    parts
        .into_iter()
        .enumerate()
        .map(|(index, part)| {
            let word_start = start_ms + duration * index as u64 / count;
            let word_end = start_ms + duration * (index as u64 + 1) / count;
            TimedWord {
                start_ms: word_start,
                end_ms: word_end.max(word_start.saturating_add(1)),
                text: part.to_string(),
                speaker: speaker.clone(),
            }
        })
        .collect()
}

fn is_whisper_special_token(text: &str) -> bool {
    let trimmed = text.trim();
    (trimmed.starts_with('[') && trimmed.ends_with(']'))
        || (trimmed.starts_with("<|") && trimmed.ends_with("|>"))
        || trimmed.eq_ignore_ascii_case("[SPEAKER_TURN]")
        || trimmed.eq_ignore_ascii_case("(SPEAKER_TURN)")
}

fn token_bounds_ms(token: &WhisperJsonToken) -> Option<(u64, u64)> {
    if let Some(offsets) = &token.offsets {
        if offsets.to > offsets.from {
            return Some((offsets.from.max(0) as u64, offsets.to.max(0) as u64));
        }
    }
    // t_dtw is in centiseconds; usable only when offsets are missing.
    let t_dtw = token
        .t_dtw
        .filter(|value| value.is_finite() && *value >= 0.0)?;
    let start_ms = (t_dtw * 10.0).round() as u64;
    Some((start_ms, start_ms.saturating_add(1)))
}

/// Tokens that begin with a space start a new word; otherwise append to the current word.
fn merge_whisper_tokens_into_words(tokens: &[(String, u64, u64)]) -> Vec<TimedWord> {
    let mut words: Vec<TimedWord> = Vec::new();
    for (raw_text, start_ms, end_ms) in tokens {
        let starts_new = raw_text.starts_with(' ') || words.is_empty();
        let piece = raw_text.trim();
        if piece.is_empty() {
            continue;
        }
        if starts_new {
            words.push(TimedWord {
                start_ms: *start_ms,
                end_ms: *end_ms,
                text: piece.to_string(),
                speaker: None,
            });
        } else if let Some(current) = words.last_mut() {
            current.text.push_str(piece);
            current.end_ms = (*end_ms).max(current.end_ms);
        }
    }
    words
}

fn parse_whisper_segments_fallback(
    raw_segments: &[WhisperJsonSegment],
    label_speakers: bool,
) -> Result<Vec<TimedSegment>, String> {
    let mut segments = Vec::with_capacity(raw_segments.len());
    let mut person: u8 = 1;
    for (index, segment) in raw_segments.iter().enumerate() {
        let raw_text = segment.text.as_deref().unwrap_or("");
        let text = if label_speakers {
            strip_speaker_turn_markers(raw_text)
        } else {
            raw_text.trim().to_string()
        };
        if text.is_empty() {
            if label_speakers && segment.speaker_turn_next == Some(true) {
                person = if person == 1 { 2 } else { 1 };
            }
            continue;
        }

        let (start_ms, end_ms) = if let Some(offsets) = &segment.offsets {
            if offsets.to <= offsets.from {
                return Err(format!(
                    "Local Whisper WebVTT export failed: segment {index} has end <= start"
                ));
            }
            (offsets.from.max(0) as u64, offsets.to.max(0) as u64)
        } else if let (Some(start), Some(end)) = (segment.start, segment.end) {
            let start_ms = secs_to_ms(start);
            let end_ms = secs_to_ms(end);
            if end_ms <= start_ms {
                return Err(format!(
                    "Local Whisper WebVTT export failed: segment {index} has end <= start"
                ));
            }
            (start_ms, end_ms)
        } else if let Some(timestamps) = &segment.timestamps {
            let from = timestamps.from.as_deref().ok_or_else(|| {
                format!(
                    "Local Whisper WebVTT export failed: segment {index} missing timestamp from"
                )
            })?;
            let to = timestamps.to.as_deref().ok_or_else(|| {
                format!("Local Whisper WebVTT export failed: segment {index} missing timestamp to")
            })?;
            let start_ms = parse_whisper_clock_to_ms(from)?;
            let end_ms = parse_whisper_clock_to_ms(to)?;
            if end_ms <= start_ms {
                return Err(format!(
                    "Local Whisper WebVTT export failed: segment {index} has end <= start"
                ));
            }
            (start_ms, end_ms)
        } else {
            return Err(format!(
                "Local Whisper WebVTT export failed: segment {index} has no offsets/timestamps"
            ));
        };

        let speaker = if label_speakers {
            Some(format!("Person {person}"))
        } else {
            None
        };

        segments.push(TimedSegment {
            start_ms,
            end_ms,
            text,
            speaker,
        });

        if label_speakers && segment.speaker_turn_next == Some(true) {
            person = if person == 1 { 2 } else { 1 };
        }
    }
    Ok(segments)
}

fn constrain_whisper_transcript_to_duration(
    mut transcript: TimedTranscript,
    duration_ms: u64,
) -> Result<TimedTranscript, String> {
    let original_segment_count = transcript.segments.len();
    let mut segments = Vec::with_capacity(original_segment_count);

    for mut segment in transcript.segments {
        if segment.start_ms >= duration_ms {
            continue;
        }
        segment.end_ms = segment.end_ms.min(duration_ms);
        if segment.end_ms > segment.start_ms {
            segments.push(segment);
        }
    }

    if segments.len() != original_segment_count {
        transcript.text = plain_text_from_segments(&segments);
    }
    transcript.segments = segments;

    require_timed_segments_for_export(&transcript, true, "Local Whisper")?;
    validate_segments_against_media_duration(&transcript.segments, duration_ms, 0)?;
    Ok(transcript)
}

fn parse_whisper_clock_to_ms(value: &str) -> Result<u64, String> {
    let normalized = value.trim().replace(',', ".");
    // Accept HH:MM:SS.mmm or MM:SS.mmm
    let parts: Vec<&str> = normalized.split(':').collect();
    let (hours, minutes, seconds_part) = match parts.as_slice() {
        [h, m, s] => (
            h.parse::<u64>()
                .map_err(|_| format!("Invalid whisper timestamp: {value}"))?,
            m.parse::<u64>()
                .map_err(|_| format!("Invalid whisper timestamp: {value}"))?,
            *s,
        ),
        [m, s] => (
            0,
            m.parse::<u64>()
                .map_err(|_| format!("Invalid whisper timestamp: {value}"))?,
            *s,
        ),
        _ => return Err(format!("Invalid whisper timestamp: {value}")),
    };
    let (secs, millis) = if let Some((s, ms)) = seconds_part.split_once('.') {
        let millis = match ms.len() {
            0 => 0,
            1 => ms.parse::<u64>().unwrap_or(0) * 100,
            2 => ms.parse::<u64>().unwrap_or(0) * 10,
            _ => ms[..3]
                .parse::<u64>()
                .map_err(|_| format!("Invalid whisper timestamp: {value}"))?,
        };
        (
            s.parse::<u64>()
                .map_err(|_| format!("Invalid whisper timestamp: {value}"))?,
            millis,
        )
    } else {
        (
            seconds_part
                .parse::<u64>()
                .map_err(|_| format!("Invalid whisper timestamp: {value}"))?,
            0,
        )
    };
    Ok(hours * 3_600_000 + minutes * 60_000 + secs * 1_000 + millis)
}

async fn single_whisper_pass<F, Fut>(
    checkpoint_dir: &Path,
    decode: F,
) -> Result<TimedTranscribeOutcome, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<TimedTranscribeOutcome, String>>,
{
    let path = checkpoint_dir.join("chunk-single.json");
    match std::fs::read(&path) {
        Ok(raw) => {
            if let Ok(mut saved) = serde_json::from_slice::<TimedTranscribeOutcome>(&raw) {
                if validate_segments(&saved.transcript.segments).is_ok() {
                    saved.chunk_checkpoint_dir = Some(checkpoint_dir.to_path_buf());
                    return Ok(saved);
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("read checkpoint {}: {e}", path.display())),
    }

    let mut outcome = decode().await?;
    std::fs::create_dir_all(checkpoint_dir)
        .map_err(|e| format!("create checkpoint dir {}: {e}", checkpoint_dir.display()))?;
    let json = serde_json::to_vec(&outcome).map_err(|e| format!("serialize checkpoint: {e}"))?;
    crate::settings_file::write_atomic(&path, &json)
        .map_err(|e| format!("write checkpoint {}: {e}", path.display()))?;
    outcome.chunk_checkpoint_dir = Some(checkpoint_dir.to_path_buf());
    Ok(outcome)
}

/// Same chunking strategy as HTTP path when PCM payload exceeds `MAX_UPLOAD_BYTES`.
///
/// `work_dir` holds temporary chunk WAV / whisper outputs. `checkpoint_dir` is a
/// stable app-data cache for resume across unique work dirs.
#[allow(clippy::too_many_arguments)]
pub async fn transcribe_wav_maybe_split_whisper(
    wav_path: &Path,
    cli: &Path,
    model_path: &Path,
    vad_model: Option<&Path>,
    ffmpeg: &Path,
    work_dir: &Path,
    checkpoint_dir: &Path,
    language: Option<&str>,
    export_webvtt: bool,
    label_speakers: bool,
    cancel: &CancellationToken,
    sink: &SinkHandle,
    app: &tauri::AppHandle,
    job_id: &str,
    acceleration: &Acceleration,
) -> Result<TimedTranscribeOutcome, String> {
    if cancel.is_cancelled() {
        return Err(JOB_CANCELLED_MSG.to_string());
    }
    let runs = DecodeRuns::new(Vec::new());
    let token = safe_job_token(job_id);
    let payload = pcm_payload_bytes(wav_path)?;
    let duration_sec = (payload as f64 / PCM_BYTES_PER_SEC as f64).max(1.0);
    // Split whenever the upload cap is exceeded, and also for timed WebVTT when
    // the file is longer than one chunk window — a single whisper-cli pass on
    // 8–12 minute audio often loses the last minutes even with intact sound.
    let must_split =
        payload > MAX_UPLOAD_BYTES || (export_webvtt && duration_sec > CHUNK_SECS + 0.5);
    if !must_split {
        return single_whisper_pass(checkpoint_dir, || async move {
            let out_base = work_dir.join(format!("v2t-whisper-{token}-0"));
            let (transcript, quality_samples) = transcribe_one_wav(
                wav_path,
                cli,
                model_path,
                vad_model,
                language,
                &out_base,
                export_webvtt,
                label_speakers,
                cancel,
                sink,
                app,
                job_id,
                &runs,
                acceleration,
            )
            .await?;
            let transcript = if export_webvtt {
                constrain_whisper_transcript_to_duration(transcript, secs_to_ms(duration_sec))?
            } else {
                transcript
            };
            let (transcript, asr_loop_quality) = if export_webvtt {
                recover_loop_spans_with_clip_retry(
                    transcript,
                    wav_path,
                    cli,
                    model_path,
                    vad_model,
                    ffmpeg,
                    work_dir,
                    language,
                    label_speakers,
                    cancel,
                    sink,
                    app,
                    job_id,
                    &token,
                    &runs,
                    acceleration,
                )
                .await?
            } else {
                (transcript, AsrLoopQuality::default())
            };
            let vad_enabled = export_webvtt && vad_model.is_some();
            let vad_file = vad_model
                .as_ref()
                .and_then(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string));
            let asr_vad = Some(compute_asr_vad_quality(
                &transcript,
                secs_to_ms(duration_sec),
                vad_enabled,
                vad_file,
            ))
            .filter(|q| !q.is_empty());
            let asr_cue_quality = Some(summarize_cue_quality(&transcript, &quality_samples))
                .filter(|q| !q.is_empty());
            if cancel.is_cancelled() {
                return Err(JOB_CANCELLED_MSG.to_string());
            }
            Ok(TimedTranscribeOutcome {
                transcript,
                chunk_checkpoint_dir: None,
                asr_loop_quality: Some(asr_loop_quality).filter(|q| !q.is_empty()),
                asr_vad,
                asr_cue_quality,
                asr_decode_runs: runs
                    .into_inner()
                    .map_err(|e| format!("Decode provenance lock failed: {e}"))?,
            })
        })
        .await;
    }

    std::fs::create_dir_all(checkpoint_dir).map_err(|e| format!("create checkpoint dir: {e}"))?;
    let mut start = 0.0f64;
    let mut i = 0u32;
    let mut chunks: Vec<(u64, TimedTranscript)> = Vec::new();
    let mut quality_samples: Vec<SegmentQualitySample> = Vec::new();
    let chunk_step = if export_webvtt {
        CHUNK_SECS - CHUNK_OVERLAP_SECS
    } else {
        CHUNK_SECS
    };
    let max_chunks = ((duration_sec / chunk_step).ceil() as u32).saturating_add(4);

    while start < duration_sec - 0.05 {
        if cancel.is_cancelled() {
            return Err(JOB_CANCELLED_MSG.to_string());
        }
        if i >= max_chunks {
            return Err("Whisper chunk split safety limit exceeded".to_string());
        }

        let chunk_start_ms = secs_to_ms(start);
        let chunk_duration_ms = secs_to_ms((duration_sec - start).min(CHUNK_SECS));
        let checkpoint = whisper_chunk_checkpoint_path(checkpoint_dir, i);
        if let Some(saved) = read_whisper_checkpoint(&checkpoint, export_webvtt)? {
            let transcript = if export_webvtt {
                constrain_whisper_transcript_to_duration(saved.transcript, chunk_duration_ms)?
            } else {
                saved.transcript
            };
            runs
                .lock()
                .map_err(|e| format!("Decode provenance lock failed: {e}"))?
                .extend(saved.decode_runs);
            chunks.push((saved.chunk_start_ms, transcript));
            start += chunk_step;
            i += 1;
            continue;
        }

        let run_start = runs
            .lock()
            .map_err(|e| format!("Decode provenance lock failed: {e}"))?
            .len();
        let chunk_path: PathBuf = work_dir.join(format!("v2t-whisper-{token}-chunk-{i}.wav"));
        let args: Vec<String> = vec![
            "-y".into(),
            "-ss".into(),
            format!("{start:.3}"),
            "-i".into(),
            wav_path.to_string_lossy().into_owned(),
            "-t".into(),
            format!("{CHUNK_SECS:.1}"),
            "-ar".into(),
            "16000".into(),
            "-ac".into(),
            "1".into(),
            "-c:a".into(),
            "pcm_s16le".into(),
            "-f".into(),
            "wav".into(),
            chunk_path.to_string_lossy().into_owned(),
        ];

        let out = pipeline::run_cmd(ffmpeg, &args, FFMPEG_CHUNK_TIMEOUT, cancel).await?;
        if !out.status.success() {
            return Err(format!(
                "ffmpeg whisper chunk failed: {}",
                pipeline::tail_stderr(&out.stderr)
            ));
        }

        let out_base = work_dir.join(format!("v2t-whisper-{token}-out-{i}"));
        let (piece, piece_samples) = transcribe_one_wav(
            &chunk_path,
            cli,
            model_path,
            vad_model,
            language,
            &out_base,
            export_webvtt,
            label_speakers,
            cancel,
            sink,
            app,
            job_id,
            &runs,
            acceleration,
        )
        .await?;
        let piece = if export_webvtt {
            constrain_whisper_transcript_to_duration(piece, chunk_duration_ms)?
        } else {
            piece
        };
        quality_samples.extend(shift_quality_samples(&piece_samples, chunk_start_ms));

        if cancel.is_cancelled() {
            return Err(JOB_CANCELLED_MSG.to_string());
        }
        let decode_runs = runs
            .lock()
            .map_err(|e| format!("Decode provenance lock failed: {e}"))?[run_start..].to_vec();
        write_whisper_checkpoint(
            &checkpoint,
            &WhisperCheckpoint {
                transcript: piece.clone(),
                chunk_start_ms,
                decode_runs,
                plain_timed_fallback: export_webvtt
                    && !piece.text.trim().is_empty()
                    && piece.segments.is_empty(),
            },
        )?;
        chunks.push((chunk_start_ms, piece));
        let _ = std::fs::remove_file(&chunk_path);
        start += chunk_step;
        i += 1;
    }

    let transcript = if export_webvtt {
        let overlap_ms = secs_to_ms(CHUNK_OVERLAP_SECS);
        merge_overlapping_chunk_transcripts(chunks, overlap_ms)?
    } else {
        TimedTranscript::plain_text_only(
            chunks
                .into_iter()
                .map(|(_, t)| t.text)
                .collect::<Vec<_>>()
                .join("\n\n"),
        )
    };
    // Final pass across chunk boundaries (loops can span the merge).
    let (transcript, loop_stats) = collapse_hallucination_loops(transcript);
    if loop_stats.had_loops() {
        sink.emit(JobEvent::QueueJobProgress(QueueJobProgressEvent {
            job_id: job_id.to_string(),
            phase: "whisper".to_string(),
            message: format!(
                "Collapsed {} ASR loop(s) after merge (~{:.1} min marked lost)",
                loop_stats.collapsed_runs,
                loop_stats.lost_ms as f64 / 60_000.0
            ),
            subtask_index: None,
            subtask_total: None,
            subtask_percent: None,
        }));
    }

    let (transcript, asr_loop_quality) = if export_webvtt {
        recover_loop_spans_with_clip_retry(
            transcript,
            wav_path,
            cli,
            model_path,
            vad_model,
            ffmpeg,
            work_dir,
            language,
            label_speakers,
            cancel,
            sink,
            app,
            job_id,
            &token,
            &runs,
            acceleration,
        )
        .await?
    } else {
        (transcript, AsrLoopQuality::default())
    };

    let vad_enabled = export_webvtt && vad_model.is_some();
    let vad_file = vad_model
        .as_ref()
        .and_then(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string));
    let asr_vad = Some(compute_asr_vad_quality(
        &transcript,
        secs_to_ms(duration_sec),
        vad_enabled,
        vad_file,
    ))
    .filter(|q| !q.is_empty());
    let asr_cue_quality = Some(summarize_cue_quality(&transcript, &quality_samples))
        .filter(|q| !q.is_empty());

    if cancel.is_cancelled() {
        return Err(JOB_CANCELLED_MSG.to_string());
    }
    Ok(TimedTranscribeOutcome {
        transcript,
        chunk_checkpoint_dir: Some(checkpoint_dir.to_path_buf()),
        asr_loop_quality: Some(asr_loop_quality).filter(|q| !q.is_empty()),
        asr_vad,
        asr_cue_quality,
        asr_decode_runs: runs
            .into_inner()
            .map_err(|e| format!("Decode provenance lock failed: {e}"))?,
    })
}

/// After the file (or merge) finishes: for each loop / `[lost]` span, clip
/// `[from−60s, to+60s]`, re-ASR on an isolated WAV (no previous-text carry),
/// splice by timestamp. Cap [`LOOP_SPAN_MAX_RETRIES`]; then mark unrecoverable.
#[allow(clippy::too_many_arguments)]
async fn recover_loop_spans_with_clip_retry(
    transcript: TimedTranscript,
    wav_path: &Path,
    cli: &Path,
    model_path: &Path,
    vad_model: Option<&Path>,
    ffmpeg: &Path,
    work_dir: &Path,
    language: Option<&str>,
    label_speakers: bool,
    cancel: &CancellationToken,
    sink: &SinkHandle,
    app: &tauri::AppHandle,
    job_id: &str,
    token: &str,
    runs: &DecodeRuns,
    acceleration: &Acceleration,
) -> Result<(TimedTranscript, AsrLoopQuality), String> {
    recover_loop_spans_with(
        transcript, wav_path, work_dir, cancel, sink, job_id, token,
        |args| async move {
            pipeline::run_cmd(ffmpeg, &args, FFMPEG_CHUNK_TIMEOUT, cancel)
                .await
                .map(|out| out.status.success())
        },
        |clip_path, out_base| async move {
            transcribe_one_wav_opts(
                &clip_path, cli, model_path, vad_model, language, &out_base, true, label_speakers,
                true, cancel, sink, app, job_id, runs, acceleration,
            ).await
        },
    ).await
}

#[allow(clippy::too_many_arguments)]
async fn recover_loop_spans_with<C, CFut, D, DFut>(
    mut transcript: TimedTranscript,
    wav_path: &Path,
    work_dir: &Path,
    cancel: &CancellationToken,
    sink: &SinkHandle,
    job_id: &str,
    token: &str,
    mut clip: C,
    mut decode: D,
) -> Result<(TimedTranscript, AsrLoopQuality), String>
where
    C: FnMut(Vec<String>) -> CFut,
    CFut: std::future::Future<Output = Result<bool, String>>,
    D: FnMut(PathBuf, PathBuf) -> DFut,
    DFut: std::future::Future<Output = Result<(TimedTranscript, Vec<SegmentQualitySample>), String>>,
{
    if cancel.is_cancelled() {
        return Err(JOB_CANCELLED_MSG.to_string());
    }
    let targets = collect_loop_recovery_targets(&transcript);
    if targets.is_empty() {
        return Ok((transcript, AsrLoopQuality::default()));
    }

    let payload = pcm_payload_bytes(wav_path)?;
    let media_end_ms = secs_to_ms((payload as f64 / PCM_BYTES_PER_SEC as f64).max(0.001));

    let mut quality = AsrLoopQuality {
        loop_spans_found: targets.len() as u32,
        ..Default::default()
    };

    sink.emit(JobEvent::QueueJobProgress(QueueJobProgressEvent {
        job_id: job_id.to_string(),
        phase: "whisper".to_string(),
        message: format!(
            "ASR loop recovery: {} span(s) — re-decoding ±{}s clips…",
            targets.len(),
            LOOP_RETRY_MARGIN_MS / 1000
        ),
        subtask_index: None,
        subtask_total: None,
        subtask_percent: None,
    }));

    for (span_i, span) in targets.into_iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(JOB_CANCELLED_MSG.to_string());
        }
        let clip_from = span.from_ms.saturating_sub(LOOP_RETRY_MARGIN_MS);
        let clip_to = (span.to_ms.saturating_add(LOOP_RETRY_MARGIN_MS)).min(media_end_ms);
        if clip_to <= clip_from + 500 {
            continue;
        }
        let clip_dur_ms = clip_to.saturating_sub(clip_from);
        quality.minutes_retried += clip_dur_ms as f64 / 60_000.0;

        let mut recovered: Option<Vec<TimedSegment>> = None;
        for attempt in 1..=LOOP_SPAN_MAX_RETRIES {
            if cancel.is_cancelled() {
                return Err(JOB_CANCELLED_MSG.to_string());
            }
            sink.emit(JobEvent::QueueJobProgress(QueueJobProgressEvent {
                job_id: job_id.to_string(),
                phase: "whisper".to_string(),
                message: format!(
                    "Span {} retry {}/{}: {}–{} (±margin)",
                    span_i + 1,
                    attempt,
                    LOOP_SPAN_MAX_RETRIES,
                    crate::timed_transcript::format_hms_secs(span.from_ms),
                    crate::timed_transcript::format_hms_secs(span.to_ms),
                ),
                subtask_index: None,
                subtask_total: None,
                subtask_percent: None,
            }));

            let clip_path = work_dir.join(format!(
                "v2t-whisper-{token}-loop-{span_i}-a{attempt}.wav"
            ));
            let ss = clip_from as f64 / 1000.0;
            let dur = clip_dur_ms as f64 / 1000.0;
            let args = vec![
                "-y".into(),
                "-ss".into(),
                format!("{ss:.3}"),
                "-i".into(),
                wav_path.to_string_lossy().into_owned(),
                "-t".into(),
                format!("{dur:.3}"),
                "-ac".into(),
                "1".into(),
                "-ar".into(),
                "16000".into(),
                "-c:a".into(),
                "pcm_s16le".into(),
                "-f".into(),
                "wav".into(),
                clip_path.to_string_lossy().into_owned(),
            ];
            let clip_result = clip(args).await;
            if cancel.is_cancelled() {
                let _ = std::fs::remove_file(&clip_path);
                return Err(JOB_CANCELLED_MSG.to_string());
            }
            if !clip_result? {
                let _ = std::fs::remove_file(&clip_path);
                continue;
            }

            let out_base = work_dir.join(format!(
                "v2t-whisper-{token}-loop-{span_i}-a{attempt}-out"
            ));
            // Isolated clip WAV ⇒ whisper has no previous-text context from the
            // rest of the file (H2: conditioning off across the surgical window).
            // No VAD on short clips (production hang on noisy/silent loop windows).
            let decode_result = decode(clip_path.clone(), out_base).await;
            if cancel.is_cancelled() {
                let _ = std::fs::remove_file(&clip_path);
                return Err(JOB_CANCELLED_MSG.to_string());
            }
            let piece = match decode_result {
                Ok((t, _)) => t,
                Err(e) if e == JOB_CANCELLED_MSG => {
                    let _ = std::fs::remove_file(&clip_path);
                    return Err(e);
                }
                Err(_) => {
                    let _ = std::fs::remove_file(&clip_path);
                    continue;
                }
            };
            let _ = std::fs::remove_file(&clip_path);

            let shifted = shift_segments_by_ms(piece.segments, clip_from);
            let clipped = clip_segments_to_range(shifted, span.from_ms, span.to_ms);
            if clipped.is_empty() {
                continue;
            }
            let marker_ms: u64 = clipped
                .iter()
                .filter(|s| {
                    let t = s.text.trim_start();
                    t.starts_with("[lost ") || t.starts_with("[unrecoverable ")
                })
                .map(|s| s.end_ms.saturating_sub(s.start_ms))
                .sum();
            if marker_ms >= span.duration_ms() / 2 {
                continue;
            }
            let candidate = TimedTranscript::from_segments(clipped.clone());
            if has_hallucination_loops(&candidate) {
                continue;
            }
            let (collapsed, stats) = collapse_hallucination_loops(candidate);
            if stats.had_loops() && stats.lost_ms >= span.duration_ms() / 2 {
                continue;
            }
            let final_segs: Vec<TimedSegment> = if stats.had_loops() {
                collapsed
                    .segments
                    .into_iter()
                    .filter(|s| {
                        let t = s.text.trim_start();
                        !t.starts_with("[lost ") && !t.starts_with("[unrecoverable ")
                    })
                    .collect()
            } else {
                clipped
            };
            if final_segs.is_empty() {
                continue;
            }
            recovered = Some(final_segs);
            break;
        }

        if cancel.is_cancelled() {
            return Err(JOB_CANCELLED_MSG.to_string());
        }
        let span_min = span.duration_ms() as f64 / 60_000.0;
        if let Some(segs) = recovered {
            quality.minutes_recovered += span_min;
            transcript = replace_time_range(transcript, span.from_ms, span.to_ms, segs);
        } else {
            quality.minutes_unrecoverable += span_min;
            transcript = replace_time_range(
                transcript,
                span.from_ms,
                span.to_ms,
                unrecoverable_span_segments(span.from_ms, span.to_ms),
            );
        }
    }

    // Final honesty pass: never leave raw loops in the artefact.
    let (transcript, final_stats) = collapse_hallucination_loops(transcript);
    if final_stats.had_loops() {
        sink.emit(JobEvent::QueueJobProgress(QueueJobProgressEvent {
            job_id: job_id.to_string(),
            phase: "whisper".to_string(),
            message: format!(
                "Post-recovery collapse: {} remaining loop(s) marked lost",
                final_stats.collapsed_runs
            ),
            subtask_index: None,
            subtask_total: None,
            subtask_percent: None,
        }));
    }

    if cancel.is_cancelled() {
        return Err(JOB_CANCELLED_MSG.to_string());
    }
    Ok((transcript, quality))
}

#[derive(Serialize, Deserialize)]
struct WhisperCheckpoint {
    transcript: TimedTranscript,
    chunk_start_ms: u64,
    decode_runs: Vec<AsrDecodeRun>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    plain_timed_fallback: bool,
}

fn whisper_chunk_checkpoint_path(checkpoint_dir: &Path, i: u32) -> PathBuf {
    checkpoint_dir.join(format!("chunk-{i}.json"))
}

fn read_whisper_checkpoint(path: &Path, timed: bool) -> Result<Option<WhisperCheckpoint>, String> {
    let raw = match std::fs::read(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("read checkpoint {}: {e}", path.display())),
    };
    let saved: WhisperCheckpoint = match serde_json::from_slice(&raw) {
        Ok(saved) => saved,
        Err(_) => return Ok(None),
    };
    if !saved.decode_runs.iter().any(|run| run.selected)
        || (timed
            && ((!saved.transcript.text.trim().is_empty()
                && saved.transcript.segments.is_empty()
                && !saved.plain_timed_fallback)
                || validate_segments(&saved.transcript.segments).is_err()))
        || (!timed && saved.transcript.text.trim().is_empty())
    {
        return Ok(None);
    }
    Ok(Some(saved))
}

fn write_whisper_checkpoint(path: &Path, saved: &WhisperCheckpoint) -> Result<(), String> {
    let json = serde_json::to_vec(saved).map_err(|e| format!("serialize checkpoint: {e}"))?;
    crate::settings_file::write_atomic(path, &json)
        .map_err(|e| format!("write checkpoint {}: {e}", path.display()))
}

/// Remove whisper chunk checkpoints from a stable checkpoint directory.
pub fn cleanup_whisper_chunk_checkpoints(checkpoint_dir: &Path) {
    let Ok(rd) = std::fs::read_dir(checkpoint_dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("chunk-") && (name.ends_with(".txt") || name.ends_with(".json")) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let _ = std::fs::remove_dir(checkpoint_dir);
}

#[cfg(test)]
#[path = "whisper_report_tests.rs"]
mod report_tests;

#[cfg(test)]
#[path = "cleanup_g0_tests.rs"]
mod cleanup_g0_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Card 131, C (card 135): the recording language the user chose goes to whisper-cli as
    /// `-l`; "auto" only when none is chosen. Subtitles with speaker labels (tinydiarize) force `en`.
    #[test]
    fn the_chosen_recording_language_is_passed_as_l() {
        let lang_of = |language: Option<&str>, webvtt: bool, speakers: bool| {
            let args = build_whisper_args(
                Path::new("a.wav"),
                Path::new("ggml-small.bin"),
                None,
                language,
                Path::new("out"),
                webvtt,
                speakers,
                false,
            );
            let at = args.iter().position(|a| a == "-l").expect("-l");
            args[at + 1].clone()
        };
        for webvtt in [false, true] {
            assert_eq!(lang_of(Some("uk"), webvtt, false), "uk");
            assert_eq!(lang_of(Some(" ru "), webvtt, false), "ru");
            assert_eq!(lang_of(None, webvtt, false), "auto");
            assert_eq!(lang_of(Some(""), webvtt, false), "auto");
        }
        assert_eq!(lang_of(Some("uk"), true, true), "en");
    }

    /// Card 135: with `-l auto`, whisper-cli names the language it chose in its output.
    #[test]
    fn card135_the_detected_language_is_read_from_whisper_output() {
        let stderr = "whisper_init_from_file_with_params_no_state: loading model\n\
            whisper_full_with_state: auto-detected language: ru (p = 0.640000)\n\
            whisper_print_timings: total time = 82000.00 ms\n";
        assert_eq!(parse_detected_language(stderr).as_deref(), Some("ru"));
        assert_eq!(
            parse_detected_language("auto-detected language: UK (p = 0.94)").as_deref(),
            Some("uk")
        );
        assert_eq!(parse_detected_language("whisper_print_timings: total"), None);
        assert_eq!(parse_detected_language("auto-detected language: (p = 0.1)"), None);
        assert_eq!(parse_detected_language("auto-detected language: r$u"), None);
    }

    /// Card 135: only an `-l auto` run reports a detected language; a chosen one is not "detected".
    #[test]
    fn card135_only_an_auto_run_records_a_detected_language() {
        let stderr = "whisper_full_with_state: auto-detected language: ru (p = 0.64)";
        let args = |language: Option<&str>| {
            build_whisper_args(
                Path::new("a.wav"),
                Path::new("ggml-small.bin"),
                None,
                language,
                Path::new("out"),
                false,
                false,
                false,
            )
        };
        assert_eq!(detected_language_of_run(&args(None), stderr).as_deref(), Some("ru"));
        assert_eq!(detected_language_of_run(&args(Some("uk")), stderr), None);
    }

    /// Card 135: the language of the record is the one most of its selected pieces were heard in.
    #[test]
    fn card135_the_record_language_is_the_most_common_detected_one() {
        let run = |lang: Option<&str>, selected: bool, isolated_clip: bool| AsrDecodeRun {
            temperature: 0.0,
            selected,
            condition_on_previous_text: true,
            isolated_clip,
            suppress_nst: true,
            vad_enabled: false,
            vad_model: None,
            vad_min_speech_ms: None,
            detected_language: lang.map(str::to_string),
        };
        assert_eq!(record_detected_language(&[]), None);
        assert_eq!(
            record_detected_language(&[run(Some("ru"), true, false)]).as_deref(),
            Some("ru")
        );
        // Two pieces of three say uk; a rejected run and a repaired clip do not count.
        let runs = [
            run(Some("ru"), true, false),
            run(Some("uk"), true, false),
            run(Some("uk"), true, false),
            run(Some("ru"), false, false),
            run(Some("ru"), true, true),
            run(Some("ru"), true, true),
        ];
        assert_eq!(record_detected_language(&runs).as_deref(), Some("uk"));
        // A tie keeps the first piece's language.
        let tie = [run(Some("de"), true, false), run(Some("en"), true, false)];
        assert_eq!(record_detected_language(&tie).as_deref(), Some("de"));
        assert_eq!(record_detected_language(&[run(None, true, false)]), None);
    }

    #[tokio::test]
    async fn card62_single_whisper_pass_survives_retry_before_publication() {
        let dir = tempfile::tempdir().unwrap();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let decode = || async {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(TimedTranscribeOutcome {
                transcript: TimedTranscript::plain_text_only("single pass"),
                chunk_checkpoint_dir: None,
                asr_loop_quality: Some(AsrLoopQuality {
                    loop_spans_found: 1,
                    ..Default::default()
                }),
                asr_vad: None,
                asr_cue_quality: None,
                asr_decode_runs: vec![],
            })
        };
        let first = single_whisper_pass(dir.path(), decode).await.unwrap();
        let second = single_whisper_pass(dir.path(), decode).await.unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(second.transcript, first.transcript);
        assert_eq!(second.asr_loop_quality, first.asr_loop_quality);
        assert_eq!(second.chunk_checkpoint_dir.as_deref(), Some(dir.path()));
        cleanup_whisper_chunk_checkpoints(dir.path());
        assert!(!dir.path().join("chunk-single.json").exists());
    }

    #[test]
    fn card10_decode_runs_follow_retry_arguments() {
        let runs = DecodeRuns::new(Vec::new());
        let args = build_whisper_args(
            Path::new("audio.wav"),
            Path::new("model.bin"),
            Some(Path::new("vad.bin")),
            Some("en"),
            Path::new("out"),
            false,
            false,
            false,
        );
        record_decode_run(&runs, &args, false).unwrap();
        let retry = build_retry_args(&args, Path::new("retry"), false, || {
            Some(PathBuf::from("vad.bin"))
        });
        record_decode_run(&runs, &retry, false).unwrap();
        let runs = runs.into_inner().unwrap();
        assert_eq!(runs[0].temperature, 0.0);
        assert!(runs[0].suppress_nst);
        assert!(!runs[0].vad_enabled);
        assert_eq!(runs[1].temperature, 0.2);
        assert_eq!(runs[1].vad_model.as_deref(), Some("vad.bin"));
        assert_eq!(runs[1].vad_min_speech_ms, Some(400));
        let clip_args = build_whisper_args(
            Path::new("audio.wav"),
            Path::new("model.bin"),
            Some(Path::new("vad.bin")),
            Some("en"),
            Path::new("clip"),
            true,
            false,
            true,
        );
        let clip_runs = DecodeRuns::new(Vec::new());
        record_decode_run(&clip_runs, &clip_args, true).unwrap();
        let clip_runs = clip_runs.into_inner().unwrap();
        assert!(clip_runs[0].isolated_clip);
        assert!(!clip_runs[0].vad_enabled);
        let with_vad = build_whisper_args(
            Path::new("audio.wav"),
            Path::new("model.bin"),
            Some(Path::new("vad.bin")),
            Some("en"),
            Path::new("out"),
            true,
            false,
            false,
        );
        let retained = build_retry_args(&with_vad, Path::new("retry"), false, || None);
        let retained_runs = DecodeRuns::new(Vec::new());
        record_decode_run(&retained_runs, &retained, false).unwrap();
        assert_eq!(
            retained_runs.into_inner().unwrap()[0].vad_min_speech_ms,
            Some(300)
        );
    }

    #[test]
    fn card10_checkpoint_preserves_decode_runs() {
        let dir = tempfile::tempdir().unwrap();
        let path = whisper_chunk_checkpoint_path(dir.path(), 0);
        let saved = WhisperCheckpoint {
            transcript: TimedTranscript::plain_text_only("hello"),
            chunk_start_ms: 123,
            plain_timed_fallback: false,
            decode_runs: vec![AsrDecodeRun {
                temperature: 0.2,
                selected: true,
                condition_on_previous_text: true,
                isolated_clip: false,
                suppress_nst: true,
                vad_enabled: false,
                vad_model: None,
                vad_min_speech_ms: None,
                // Card 135: a resumed job still knows the language of the piece.
                detected_language: Some("uk".into()),
            }],
        };
        write_whisper_checkpoint(&path, &saved).unwrap();
        let restored = read_whisper_checkpoint(&path, false).unwrap().unwrap();
        assert_eq!(restored.transcript, saved.transcript);
        assert_eq!(restored.chunk_start_ms, 123);
        assert_eq!(restored.decode_runs, saved.decode_runs);
        assert!(read_whisper_checkpoint(&path, true).unwrap().is_none());
        let fallback = WhisperCheckpoint {
            plain_timed_fallback: true,
            ..saved
        };
        write_whisper_checkpoint(&path, &fallback).unwrap();
        let restored = read_whisper_checkpoint(&path, true).unwrap().unwrap();
        assert_eq!(restored.transcript, fallback.transcript);
        let timed = WhisperCheckpoint {
            transcript: TimedTranscript::from_segments(vec![TimedSegment {
                start_ms: 0,
                end_ms: 1000,
                text: "hello".into(),
                speaker: None,
            }]),
            ..fallback
        };
        write_whisper_checkpoint(&path, &timed).unwrap();
        let restored = read_whisper_checkpoint(&path, true).unwrap().unwrap();
        assert_eq!(restored.transcript, timed.transcript);
        assert_eq!(restored.decode_runs, timed.decode_runs);
        std::fs::write(&path, b"{\"text\":\"legacy\",\"segments\":[]}").unwrap();
        assert!(read_whisper_checkpoint(&path, false).unwrap().is_none());
    }

    struct TestSink;

    impl crate::progress::ProgressSink for TestSink {
        fn emit(&self, _: JobEvent) {}
    }

    fn card57_loop() -> TimedTranscript {
        let mut segments = vec![TimedSegment {
            start_ms: 0,
            end_ms: 1_000,
            text: "important introduction".into(),
            speaker: None,
        }];
        for i in 0..8 {
            segments.push(TimedSegment {
                start_ms: 1_000 + i * 1_000,
                end_ms: 2_000 + i * 1_000,
                text: "loop phrase".into(),
                speaker: None,
            });
        }
        segments.push(TimedSegment {
            start_ms: 9_000,
            end_ms: 10_000,
            text: "important conclusion".into(),
            speaker: None,
        });
        TimedTranscript::from_segments(segments)
    }

    #[tokio::test]
    async fn card57_retry_cancel_is_not_success() {
        let sink: SinkHandle = Arc::new(TestSink);
        let cancel = CancellationToken::new();
        let result = finish_whisper_decode(card57_loop(), vec![], true, &cancel, &sink, "test", || async {
            Err(JOB_CANCELLED_MSG.to_string())
        }).await;
        assert_eq!(result.unwrap_err(), JOB_CANCELLED_MSG);
    }

    #[tokio::test]
    async fn card57_empty_retry_does_not_replace_first_result() {
        let sink: SinkHandle = Arc::new(TestSink);
        let cancel = CancellationToken::new();
        let original = card57_loop();
        let expected = collapse_hallucination_loops(original.clone()).0;
        let (actual, _, selected_retry) = finish_whisper_decode(original, vec![], true, &cancel, &sink, "test", || async {
            Ok(Some((TimedTranscript::plain_text_only(""), vec![])))
        }).await.unwrap();
        assert_eq!(actual, expected);
        assert!(!selected_retry);
    }

    #[tokio::test]
    async fn card57_retry_must_keep_trusted_words_and_cover_the_loop() {
        let sink: SinkHandle = Arc::new(TestSink);
        let cancel = CancellationToken::new();
        let original = card57_loop();
        let fallback = collapse_hallucination_loops(original.clone()).0;
        let mut good = original.clone();
        good.segments.splice(1..9, [TimedSegment {
            start_ms: 1_000,
            end_ms: 9_000,
            text: "recovered speech".into(),
            speaker: None,
        }]);
        good = TimedTranscript::from_segments(good.segments);

        let sample = SegmentQualitySample {
            start_ms: 1_000,
            end_ms: 9_000,
            avg_logprob: Some(-0.2),
            compression_ratio: None,
            no_speech_prob: None,
        };
        let (accepted, samples, selected_retry) = finish_whisper_decode(
            original.clone(), vec![], true, &cancel, &sink, "test",
            || async { Ok(Some((good.clone(), vec![sample.clone()]))) },
        ).await.unwrap();
        assert_eq!(accepted, good);
        assert_eq!(samples, vec![sample.clone()]);
        assert!(selected_retry);

        for candidate in [
            TimedTranscript::from_segments(good.segments[..2].to_vec()),
            TimedTranscript::from_segments(vec![good.segments[0].clone(), good.segments[2].clone()]),
            TimedTranscript::from_segments(vec![TimedSegment {
                start_ms: 1_000,
                end_ms: 9_000,
                text: "important introduction recovered speech important conclusion".into(),
                speaker: None,
            }]),
            original.clone(),
        ] {
            let (actual, actual_samples, selected_retry) = finish_whisper_decode(
                original.clone(), vec![sample.clone()], true, &cancel, &sink, "test",
                || async { Ok(Some((candidate, vec![]))) },
            ).await.unwrap();
            assert_eq!(actual, fallback);
            assert_eq!(actual_samples, vec![sample.clone()]);
            assert!(!selected_retry);
        }
    }

    #[tokio::test]
    async fn card57_retry_success_after_stop_is_cancelled() {
        let sink: SinkHandle = Arc::new(TestSink);
        let cancel = CancellationToken::new();
        let result = finish_whisper_decode(
            card57_loop(), vec![], true, &cancel, &sink, "test",
            || async {
                cancel.cancel();
                Ok(Some((card57_loop(), vec![])))
            },
        ).await;
        assert_eq!(result.unwrap_err(), JOB_CANCELLED_MSG);
    }

    #[tokio::test]
    async fn card57_last_clip_decode_cancel_is_not_unrecoverable() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("input.wav");
        std::fs::write(&wav, vec![0u8; 320_100]).unwrap();
        let cancel = CancellationToken::new();
        let sink: SinkHandle = Arc::new(TestSink);
        let mut attempts = 0;
        let result = recover_loop_spans_with(
            card57_loop(), &wav, dir.path(), &cancel, &sink, "test", "test",
            |_| async { Ok(true) },
            |_, _| {
                attempts += 1;
                let last = attempts == LOOP_SPAN_MAX_RETRIES;
                async move {
                    if last {
                        Err(JOB_CANCELLED_MSG.to_string())
                    } else {
                        Err("decode failed".to_string())
                    }
                }
            },
        ).await;
        assert_eq!(attempts, LOOP_SPAN_MAX_RETRIES);
        assert_eq!(result.unwrap_err(), JOB_CANCELLED_MSG);
    }

    #[tokio::test]
    async fn card57_clip_stop_after_decode_preserves_existing_checkpoint() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("input.wav");
        let checkpoint = dir.path().join("chunk-0.json");
        std::fs::write(&wav, vec![0u8; 320_100]).unwrap();
        std::fs::write(&checkpoint, b"existing checkpoint").unwrap();
        let cancel = CancellationToken::new();
        let sink: SinkHandle = Arc::new(TestSink);
        let result = recover_loop_spans_with(
            card57_loop(), &wav, dir.path(), &cancel, &sink, "test", "test",
            |_| async { Ok(true) },
            |_, _| async {
                cancel.cancel();
                Ok((card57_loop(), vec![]))
            },
        ).await;
        assert_eq!(result.unwrap_err(), JOB_CANCELLED_MSG);
        assert_eq!(std::fs::read(&checkpoint).unwrap(), b"existing checkpoint");
    }

    #[test]
    fn retry_args_have_single_new_of_and_keep_other_args_in_order() {
        let args: Vec<String> = ["-m", "model.bin", "-f", "a.wav", "-of", "old_base", "-nt", "-l", "en", "-otxt"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let retry_base = Path::new("new_base-antiloop");
        let got = build_retry_args(&args, retry_base, true, || None);
        assert_eq!(got.iter().filter(|a| *a == "-of").count(), 1);
        let idx = got.iter().position(|a| a == "-of").unwrap();
        assert_eq!(got[idx + 1], retry_base.to_string_lossy());
        assert!(!got.iter().any(|a| a == "old_base"), "old path left in {got:?}");
        let rest: Vec<&str> = got
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != idx && *i != idx + 1)
            .map(|(_, a)| a.as_str())
            .collect();
        assert_eq!(
            rest,
            ["-m", "model.bin", "-f", "a.wav", "-nt", "-l", "en", "-otxt", "-tp", "0.20"]
        );
    }

    #[test]
    fn read_text_file_lossy_accepts_invalid_utf8() {
        let dir = std::env::temp_dir().join(format!(
            "v2t-whisper-utf8-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.json");
        // Valid JSON prefix + invalid UTF-8 byte + rest — must not error.
        let mut bytes = br#"{"text":""#.to_vec();
        bytes.push(0xff);
        bytes.extend_from_slice(br#"hello"}"#);
        std::fs::write(&path, &bytes).unwrap();
        let body = read_text_file_lossy(&path).unwrap();
        assert!(body.contains("hello"));
        assert!(std::str::from_utf8(body.as_bytes()).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_percent_from_whisper_style_line() {
        assert_eq!(
            parse_whisper_progress_pct("whisper_print_progress_callback: 10% done"),
            Some(10)
        );
        assert_eq!(parse_whisper_progress_pct("progress 45%"), Some(45));
        assert_eq!(parse_whisper_progress_pct("no percent here"), None);
    }

    #[test]
    fn detects_cuda_init_failure() {
        assert!(looks_like_gpu_init_failure(
            "ggml_cuda_init: cudaGetDeviceCount returned 35"
        ));
        assert!(looks_like_gpu_init_failure(
            "CUDA error: no CUDA-capable device is detected"
        ));
        assert!(looks_like_gpu_init_failure("cuBLAS error 7"));
    }

    #[test]
    fn detects_vulkan_init_failure() {
        assert!(looks_like_gpu_init_failure(
            "ggml_vulkan: failed to initialize Vulkan"
        ));
        assert!(looks_like_gpu_init_failure("vulkan loader missing"));
    }

    #[test]
    fn ignores_unrelated_errors() {
        assert!(!looks_like_gpu_init_failure("no model file"));
        assert!(!looks_like_gpu_init_failure(
            "error: input audio file not found"
        ));
    }

    #[test]
    fn parses_whisper_cpp_transcription_offsets_json() {
        let json = r#"{
            "transcription": [
                {
                    "timestamps": {"from": "00:00:00,000", "to": "00:00:02,000"},
                    "offsets": {"from": 0, "to": 2000},
                    "text": " Hello everyone."
                },
                {
                    "timestamps": {"from": "00:00:02,000", "to": "00:00:08,500"},
                    "offsets": {"from": 2000, "to": 8500},
                    "text": " <v Alice>Here we are</v>"
                }
            ]
        }"#;
        let timed = parse_whisper_json(json, false).unwrap();
        assert_eq!(timed.segments.len(), 2);
        assert_eq!(timed.segments[0].start_ms, 0);
        assert_eq!(timed.segments[0].end_ms, 2_000);
        assert_eq!(timed.segments[0].text, "Hello everyone.");
        assert_eq!(timed.segments[1].start_ms, 2_000);
        assert_eq!(timed.segments[1].end_ms, 8_500);
        assert!(timed.segments[1].text.contains("<v Alice>"));
        assert!(timed.text.contains("Hello everyone."));
    }

    #[test]
    fn parses_whisper_json_with_seconds_fields() {
        let json = r#"{
            "text": "Hi there",
            "segments": [
                {"start": 0.0, "end": 1.25, "text": "Hi"},
                {"start": 1.25, "end": 2.0, "text": "there"}
            ]
        }"#;
        let timed = parse_whisper_json(json, false).unwrap();
        assert_eq!(timed.text, "Hi there");
        assert_eq!(timed.segments[0].end_ms, 1_250);
        assert_eq!(timed.segments[1].start_ms, 1_250);
    }

    #[test]
    fn whisper_json_without_segments_yields_empty_segments() {
        let timed = parse_whisper_json(r#"{"text":"only text"}"#, false).unwrap();
        assert_eq!(timed.text, "only text");
        assert!(timed.segments.is_empty());
    }

    #[test]
    fn constrains_whisper_padding_to_actual_media_duration() {
        let transcript = TimedTranscript {
            text: "kept clipped dropped".to_string(),
            segments: vec![
                TimedSegment {
                    start_ms: 0,
                    end_ms: 1_000,
                    text: "kept".to_string(),
                    speaker: None,
                },
                TimedSegment {
                    start_ms: 1_000,
                    end_ms: 30_000,
                    text: "clipped".to_string(),
                    speaker: None,
                },
                TimedSegment {
                    start_ms: 30_000,
                    end_ms: 60_000,
                    text: "dropped".to_string(),
                    speaker: None,
                },
            ],
        };

        let constrained = constrain_whisper_transcript_to_duration(transcript, 1_500).unwrap();
        assert_eq!(constrained.text, "kept clipped");
        assert_eq!(constrained.segments.len(), 2);
        assert_eq!(constrained.segments[1].end_ms, 1_500);
    }

    #[test]
    fn parse_whisper_clock_accepts_comma_millis() {
        assert_eq!(parse_whisper_clock_to_ms("00:00:01,250").unwrap(), 1_250);
        assert_eq!(
            parse_whisper_clock_to_ms("01:02:03.004").unwrap(),
            3_723_004
        );
    }

    #[test]
    fn dtw_preset_maps_common_ggml_filenames() {
        assert_eq!(
            dtw_preset_from_model_path(Path::new("ggml-medium.bin")),
            Some("medium")
        );
        assert_eq!(
            dtw_preset_from_model_path(Path::new("ggml-large-v3-turbo.bin")),
            Some("large.v3.turbo")
        );
        assert_eq!(
            dtw_preset_from_model_path(Path::new("ggml-large-v3.bin")),
            Some("large.v3")
        );
        assert_eq!(
            dtw_preset_from_model_path(Path::new("ggml-tiny.en.bin")),
            Some("tiny.en")
        );
        assert_eq!(
            dtw_preset_from_model_path(Path::new("ggml-large-v3-turbo-q5_0.bin")),
            Some("large.v3.turbo")
        );
        assert_eq!(dtw_preset_from_model_path(Path::new("custom.bin")), None);
    }

    #[test]
    fn parses_ojf_tokens_into_word_cues() {
        let json = r#"{
            "transcription": [
                {
                    "offsets": {"from": 0, "to": 2000},
                    "text": " Hello world.",
                    "tokens": [
                        {"text": " Hello", "offsets": {"from": 0, "to": 800}},
                        {"text": " world", "offsets": {"from": 800, "to": 1600}},
                        {"text": ".", "offsets": {"from": 1600, "to": 2000}}
                    ]
                }
            ]
        }"#;
        let timed = parse_whisper_json(json, false).unwrap();
        assert_eq!(timed.segments.len(), 1);
        assert_eq!(timed.segments[0].text, "Hello world.");
        assert_eq!(timed.segments[0].start_ms, 0);
        assert_eq!(timed.segments[0].end_ms, 2_000);
    }

    #[test]
    fn parses_ojf_token_clock_rollback_without_failing() {
        // Second segment's tokens start before the first segment's last token
        // (placeholder text only — no client speech).
        let json = r#"{
            "transcription": [
                {
                    "offsets": {"from": 0, "to": 2000},
                    "text": " w1 w2",
                    "tokens": [
                        {"text": " w1", "offsets": {"from": 1000, "to": 1400}},
                        {"text": " w2", "offsets": {"from": 1400, "to": 1800}}
                    ]
                },
                {
                    "offsets": {"from": 900, "to": 1200},
                    "text": " w3",
                    "tokens": [
                        {"text": " w3", "offsets": {"from": 900, "to": 950}}
                    ]
                }
            ]
        }"#;
        for label in [false, true] {
            let timed = parse_whisper_json(json, label).unwrap();
            assert!(
                !timed.segments.is_empty(),
                "label={label}: expected cues after clock rollback"
            );
            for (i, seg) in timed.segments.iter().enumerate() {
                assert!(
                    seg.end_ms > seg.start_ms,
                    "label={label} cue {i}: {}..{}",
                    seg.start_ms,
                    seg.end_ms
                );
            }
            assert!(timed.text.contains("w1"));
            assert!(timed.text.contains("w3"));
        }
    }

    #[test]
    fn parses_tinydiarize_speaker_turn_next_into_person_labels() {
        let json = r#"{
            "text": "Hello [SPEAKER_TURN] How are you? Fine.",
            "transcription": [
                {
                    "offsets": {"from": 0, "to": 1500},
                    "text": " Hello [SPEAKER_TURN]",
                    "speaker_turn_next": true,
                    "tokens": [
                        {"text": " Hello", "offsets": {"from": 0, "to": 1000}},
                        {"text": " [SPEAKER_TURN]", "offsets": {"from": 1000, "to": 1500}}
                    ]
                },
                {
                    "offsets": {"from": 1500, "to": 3000},
                    "text": " How are you?",
                    "speaker_turn_next": true
                },
                {
                    "offsets": {"from": 3000, "to": 4000},
                    "text": " Fine (SPEAKER_TURN)",
                    "speaker_turn_next": false
                }
            ]
        }"#;
        let timed = parse_whisper_json(json, true).unwrap();
        assert_eq!(timed.segments.len(), 3);
        assert_eq!(timed.segments[0].speaker.as_deref(), Some("Person 1"));
        assert_eq!(timed.segments[0].text, "Hello");
        assert_eq!(timed.segments[1].speaker.as_deref(), Some("Person 2"));
        assert_eq!(timed.segments[1].text, "How are you?");
        assert_eq!(timed.segments[2].speaker.as_deref(), Some("Person 1"));
        assert_eq!(timed.segments[2].text, "Fine");
        assert!(!timed.text.contains("SPEAKER_TURN"));
    }

    /// Card 136: whisper.cpp 1.9.6 `--vad -ojf` shape (synthetic words only).
    /// Segment `offsets` are on the original timeline with long pauses between
    /// segments; token `offsets` are on the VAD-shortened timeline (silence cut),
    /// so they start up to minutes before their segment. `t_dtw` is -1.
    /// S4 hides a cut silence inside the segment (segment span 30 s, tokens 3 s);
    /// S5 has tokens spanning more than the segment.
    const VAD_SHORTENED_TOKENS_JSON: &str = r#"{
        "transcription": [
            {
                "offsets": {"from": 0, "to": 2000},
                "text": " alpha beta gamma.",
                "tokens": [
                    {"text": "[_BEG_]", "offsets": {"from": 0, "to": 0}, "t_dtw": -1},
                    {"text": " alpha", "offsets": {"from": 0, "to": 600}, "t_dtw": -1},
                    {"text": " beta", "offsets": {"from": 600, "to": 1200}, "t_dtw": -1},
                    {"text": " gamma", "offsets": {"from": 1200, "to": 1900}, "t_dtw": -1},
                    {"text": ".", "offsets": {"from": 1900, "to": 2000}, "t_dtw": -1}
                ]
            },
            {
                "offsets": {"from": 32000, "to": 35000},
                "text": " delta epsilon zeta eta.",
                "speaker_turn_next": true,
                "tokens": [
                    {"text": " delta", "offsets": {"from": 2000, "to": 2700}, "t_dtw": -1},
                    {"text": " epsilon", "offsets": {"from": 2700, "to": 3400}, "t_dtw": -1},
                    {"text": " zeta", "offsets": {"from": 3500, "to": 4200}, "t_dtw": -1},
                    {"text": " eta", "offsets": {"from": 4200, "to": 4900}, "t_dtw": -1},
                    {"text": ".", "offsets": {"from": 4900, "to": 5000}, "t_dtw": -1}
                ]
            },
            {
                "offsets": {"from": 95000, "to": 97500},
                "text": " theta iota kappa",
                "tokens": [
                    {"text": " theta", "offsets": {"from": 5000, "to": 5800}, "t_dtw": -1},
                    {"text": " iota", "offsets": {"from": 5800, "to": 6600}, "t_dtw": -1},
                    {"text": " kappa", "offsets": {"from": 6600, "to": 7400}, "t_dtw": -1}
                ]
            },
            {
                "offsets": {"from": 97500, "to": 99000},
                "text": " lambda mu.",
                "tokens": [
                    {"text": " lambda", "offsets": {"from": 7500, "to": 8200}, "t_dtw": -1},
                    {"text": " mu", "offsets": {"from": 8200, "to": 8900}, "t_dtw": -1},
                    {"text": ".", "offsets": {"from": 8900, "to": 9000}, "t_dtw": -1}
                ]
            },
            {
                "offsets": {"from": 130000, "to": 160000},
                "text": " nu xi omicron pi.",
                "tokens": [
                    {"text": " nu", "offsets": {"from": 9000, "to": 9600}, "t_dtw": -1},
                    {"text": " xi", "offsets": {"from": 9600, "to": 10200}, "t_dtw": -1},
                    {"text": " omicron", "offsets": {"from": 10200, "to": 11000}, "t_dtw": -1},
                    {"text": " pi", "offsets": {"from": 11000, "to": 11800}, "t_dtw": -1},
                    {"text": ".", "offsets": {"from": 11800, "to": 12000}, "t_dtw": -1}
                ]
            },
            {
                "offsets": {"from": 170000, "to": 171000},
                "text": " rho sigma",
                "tokens": [
                    {"text": " rho", "offsets": {"from": 12000, "to": 12800}, "t_dtw": -1},
                    {"text": " sigma", "offsets": {"from": 12800, "to": 13500}, "t_dtw": -1}
                ]
            }
        ]
    }"#;

    fn vad_fixture_segment_spans() -> Vec<(&'static str, u64, u64)> {
        vec![
            ("alpha beta gamma.", 0, 2_000),
            ("delta epsilon zeta eta.", 32_000, 35_000),
            ("theta iota kappa", 95_000, 97_500),
            ("lambda mu.", 97_500, 99_000),
            ("nu xi omicron pi.", 130_000, 160_000),
            ("rho sigma", 170_000, 171_000),
        ]
    }

    fn words_of(json: &str, labeled: bool) -> Vec<TimedWord> {
        let root: WhisperJsonRoot = serde_json::from_str(json).unwrap();
        let raw = root.transcription.as_deref().unwrap();
        if labeled {
            words_from_whisper_segments_labeled(raw).unwrap()
        } else {
            words_from_whisper_segments(raw)
        }
    }

    fn assert_words_inside_their_segments(words: &[TimedWord], label: &str) {
        let spans = vad_fixture_segment_spans();
        for word in words {
            let (seg_text, from, to) = spans
                .iter()
                .find(|(text, _, _)| text.split_whitespace().any(|w| w == word.text))
                .unwrap_or_else(|| panic!("{label}: no segment for word {:?}", word.text));
            assert!(
                word.start_ms >= *from && word.end_ms <= *to && word.end_ms > word.start_ms,
                "{label}: word {:?} {}..{} is outside its segment {seg_text:?} {from}..{to}",
                word.text,
                word.start_ms,
                word.end_ms
            );
        }
    }

    fn assert_cues_avoid_inter_segment_silence(segments: &[TimedSegment], label: &str) {
        let spans = vad_fixture_segment_spans();
        for cue in segments {
            for pair in spans.windows(2) {
                let (gap_from, gap_to) = (pair[0].2, pair[1].1);
                if gap_to <= gap_from {
                    continue;
                }
                assert!(
                    cue.end_ms <= gap_from || cue.start_ms >= gap_to,
                    "{label}: cue {:?} {}..{} covers the silence {gap_from}..{gap_to}",
                    cue.text,
                    cue.start_ms,
                    cue.end_ms
                );
            }
            assert!(
                cue.end_ms - cue.start_ms <= 10_000,
                "{label}: cue {:?} lasts {} ms",
                cue.text,
                cue.end_ms - cue.start_ms
            );
        }
    }

    fn expected_vad_fixture_words() -> Vec<(&'static str, u64, u64)> {
        vec![
            // S0: tokens already inside the segment -> untouched.
            ("alpha", 0, 600),
            ("beta", 600, 1_200),
            ("gamma.", 1_200, 2_000),
            // S1: shifted by +30 s; the 100 ms gap before "zeta" is kept.
            ("delta", 32_000, 32_700),
            ("epsilon", 32_700, 33_400),
            ("zeta", 33_500, 34_200),
            ("eta.", 34_200, 35_000),
            // S2, S3: shifted by +90 s.
            ("theta", 95_000, 95_800),
            ("iota", 95_800, 96_600),
            ("kappa", 96_600, 97_400),
            ("lambda", 97_500, 98_200),
            ("mu.", 98_200, 99_000),
            // S4: shifted to the segment start; durations kept.
            ("nu", 130_000, 130_600),
            ("xi", 130_600, 131_200),
            ("omicron", 131_200, 132_000),
            ("pi.", 132_000, 133_000),
            // S5: 1.5 s of tokens squeezed linearly into the 1 s segment.
            ("rho", 170_000, 170_533),
            ("sigma", 170_533, 171_000),
        ]
    }

    #[test]
    fn vad_shortened_token_times_land_inside_their_segments() {
        for labeled in [false, true] {
            let label = format!("labeled={labeled}");
            let words = words_of(VAD_SHORTENED_TOKENS_JSON, labeled);
            assert_words_inside_their_segments(&words, &label);
            let got: Vec<(&str, u64, u64)> = words
                .iter()
                .map(|w| (w.text.as_str(), w.start_ms, w.end_ms))
                .collect();
            assert_eq!(got, expected_vad_fixture_words(), "{label}");
            if labeled {
                let speakers: Vec<&str> = words
                    .iter()
                    .map(|w| w.speaker.as_deref().unwrap_or(""))
                    .collect();
                let mut expected = vec!["Person 1"; 7];
                expected.extend(vec!["Person 2"; 11]);
                assert_eq!(speakers, expected);
            }
        }
    }

    #[test]
    fn vad_shortened_token_times_give_no_cue_over_silence() {
        for labeled in [false, true] {
            let label = format!("labeled={labeled}");
            let timed = parse_whisper_json(VAD_SHORTENED_TOKENS_JSON, labeled).unwrap();
            assert!(!timed.segments.is_empty(), "{label}");
            assert_cues_avoid_inter_segment_silence(&timed.segments, &label);
            let cues: Vec<(&str, u64, u64)> = timed
                .segments
                .iter()
                .map(|s| (s.text.as_str(), s.start_ms, s.end_ms))
                .collect();
            // Same cues on both paths: the speaker turn falls on a sentence end.
            let expected = vec![
                ("alpha beta gamma.", 0, 2_000),
                ("delta epsilon zeta eta.", 32_000, 35_000),
                ("theta iota kappa lambda mu.", 95_000, 99_000),
                ("nu xi omicron pi.", 130_000, 133_000),
                ("rho sigma", 170_000, 171_000),
            ];
            assert_eq!(cues, expected, "{label}");
        }
    }

    /// Card 136 guard: without VAD the token times already sit inside their
    /// segments; the WebVTT must stay byte-for-byte what it was before the fix.
    const NO_VAD_TOKENS_JSON: &str = r#"{
        "transcription": [
            {
                "offsets": {"from": 0, "to": 2000},
                "text": " one two three.",
                "speaker_turn_next": true,
                "tokens": [
                    {"text": "[_BEG_]", "offsets": {"from": 0, "to": 0}, "t_dtw": -1},
                    {"text": " one", "offsets": {"from": 0, "to": 500}, "t_dtw": -1},
                    {"text": " two", "offsets": {"from": 500, "to": 1000}, "t_dtw": -1},
                    {"text": " three", "offsets": {"from": 1000, "to": 1800}, "t_dtw": -1},
                    {"text": ".", "offsets": {"from": 1800, "to": 1950}, "t_dtw": -1}
                ]
            },
            {
                "offsets": {"from": 2000, "to": 6000},
                "text": " four five six.",
                "tokens": [
                    {"text": " four", "offsets": {"from": 2100, "to": 2600}, "t_dtw": -1},
                    {"text": " five", "offsets": {"from": 2600, "to": 3100}, "t_dtw": -1},
                    {"text": " six", "offsets": {"from": 3900, "to": 4400}, "t_dtw": -1},
                    {"text": ".", "offsets": {"from": 4400, "to": 4600}, "t_dtw": -1}
                ]
            },
            {
                "offsets": {"from": 8000, "to": 9500},
                "text": " seven eight",
                "tokens": [
                    {"text": " sev", "offsets": {"from": 8000, "to": 8400}, "t_dtw": -1},
                    {"text": "en", "offsets": {"from": 8400, "to": 8700}, "t_dtw": -1},
                    {"text": " eight", "offsets": {"from": 8700, "to": 9500}, "t_dtw": -1}
                ]
            }
        ]
    }"#;

    #[test]
    fn token_times_inside_segments_keep_the_same_webvtt() {
        let plain = parse_whisper_json(NO_VAD_TOKENS_JSON, false).unwrap();
        assert_eq!(
            crate::timed_transcript::format_webvtt(&plain.segments).unwrap(),
            "WEBVTT\n\n\
             00:00:00.000 --> 00:00:01.950\none two three.\n\n\
             00:00:02.100 --> 00:00:03.100\nfour five\n\n\
             00:00:03.900 --> 00:00:04.600\nsix.\n\n\
             00:00:08.000 --> 00:00:09.500\nseven eight\n"
        );
        let labeled = parse_whisper_json(NO_VAD_TOKENS_JSON, true).unwrap();
        assert_eq!(
            crate::timed_transcript::format_webvtt(&labeled.segments).unwrap(),
            "WEBVTT\n\n\
             00:00:00.000 --> 00:00:01.950\n<v Person 1>one two three.</v>\n\n\
             00:00:02.100 --> 00:00:03.100\n<v Person 2>four five</v>\n\n\
             00:00:03.900 --> 00:00:04.600\n<v Person 2>six.</v>\n\n\
             00:00:08.000 --> 00:00:09.500\n<v Person 2>seven eight</v>\n"
        );
    }
}
