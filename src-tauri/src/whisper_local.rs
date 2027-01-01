use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command as TokioCommand;
use tokio_util::sync::CancellationToken;

use crate::chunk_loop::{
    chunk_layout, run_split, ChunkDecode, ChunkDecoder, ChunkSpec, ChunkingProfile, FfmpegCutter,
    SplitRun,
};
use crate::decode_plan::WhisperLaunch;
use crate::effective_settings::{Reason, ReasonCode};
use crate::pipeline::{self, JOB_CANCELLED_MSG};
use crate::process_kill;
use crate::progress::{JobEvent, QueueJobProgressEvent, SettingNotAppliedEvent, SinkHandle};
use crate::settings::WhisperAcceleration;
use crate::whisper_accel::{
    launch_with_cpu_fallback, run_accelerator, Acceleration, TIMED_OUT_PREFIX,
};
use crate::timed_transcript::{
    build_cues_from_words, format_hms_secs, normalize_cue_text, plain_text_from_segments,
    require_timed_segments_for_export,
    secs_to_ms, text_compression_ratio, validate_segments, AsrDecodeRun, LoopSpan,
    SegmentQualitySample, TimedSegment, TimedTranscript, TimedWord,
};
use crate::transcript_cleanup::{
    clean_transcript, clean_transcript_without_redecode, raw_loop_spans, ChunkBody,
    CleanTranscript, CleanupError, CleanupNote, CleanupRequest, ClipRequest, DecodedChunk,
    RangeAbort, RangeDecode, RangeDecoder,
};
use crate::transcribe::{
    pcm_payload_bytes, TimedTranscribeOutcome, FFMPEG_CHUNK_TIMEOUT, PCM_BYTES_PER_SEC,
};
use tauri::Manager;

const WHISPER_TIMEOUT: Duration = Duration::from_secs(7200);
/// VAD has hung on short noisy clips: a clip that runs it gets this long.
const CLIP_VAD_TIMEOUT: Duration = Duration::from_secs(600);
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
        condition_on_previous_text: value("-mc")? != Some("0"),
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
    progress: Option<&PieceProgress>,
    cpu_cli: impl FnOnce() -> Option<PathBuf>,
    on_fallback: impl FnOnce(),
    timeout: Duration,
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
            run_whisper_cli_with_progress(&cli, &args, timeout, cancel, sink, job_id, progress)
                .await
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

/// Reads `whisper_print_progress_callback: progress =  10%`, what `--print-progress`
/// writes. The voice detector writes a percent too: `(18.6% reduction)`.
fn parse_whisper_progress_pct(line: &str) -> Option<u8> {
    let (_, rest) = line.split_once("progress =")?;
    let pct: u32 = rest.trim().strip_suffix('%')?.parse().ok()?;
    // The last line of a piece can say 102%.
    Some(pct.min(100) as u8)
}

/// How far the decode of one track is, over all its chunks. whisper starts at 0%
/// for every chunk and again for a repeated one; what is shown only goes up, and
/// in steps, for each figure is a line of the job log.
#[derive(Debug, Clone)]
struct TrackProgress {
    total_ms: u64,
    /// The last percent shown.
    shown: Arc<AtomicU8>,
}

/// The part of the track one whisper run decodes.
#[derive(Debug, Clone)]
pub(crate) struct PieceProgress {
    track: TrackProgress,
    start_ms: u64,
    duration_ms: u64,
}

impl TrackProgress {
    fn new(total_ms: u64) -> Self {
        Self {
            total_ms: total_ms.max(1),
            shown: Arc::default(),
        }
    }

    fn piece(&self, start_ms: u64, duration_ms: u64) -> PieceProgress {
        PieceProgress {
            track: self.clone(),
            start_ms,
            duration_ms,
        }
    }
}

impl PieceProgress {
    /// The percent of the track to show when this piece is at `pct`, or `None`
    /// when that is no step forward. Never 100: repairs and files come after.
    fn step(&self, pct: u8) -> Option<u8> {
        const STEP: u8 = 5;
        let done = self.start_ms + self.duration_ms * u64::from(pct) / 100;
        let now = (done * 100 / self.track.total_ms).min(99) as u8;
        let shown = self.track.shown.load(Ordering::Relaxed);
        if now < shown.saturating_add(STEP) {
            return None;
        }
        self.track.shown.store(now, Ordering::Relaxed);
        Some(now)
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

/// Runs whisper-cli and shows `progress` of the track; `None` for a clip, whose
/// decode is no part of the first pass over the track.
pub(crate) async fn run_whisper_cli_with_progress(
    cli: &Path,
    args: &[String],
    timeout: Duration,
    cancel: &CancellationToken,
    sink: &SinkHandle,
    job_id: &str,
    progress: Option<&PieceProgress>,
) -> Result<std::process::Output, String> {
    if cancel.is_cancelled() {
        return Err(JOB_CANCELLED_MSG.to_string());
    }
    let mut cmd = TokioCommand::new(cli);
    cmd.args(args);
    // Not one of `args`: it changes nothing in the decode, so no run records it.
    if progress.is_some() {
        cmd.arg("--print-progress");
    }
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
    let progress = progress.cloned();
    let stderr_task = tokio::spawn(async move {
        let mut reader = BufReader::new(stderr);
        let mut line = String::new();
        let mut full = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line).await {
                Ok(0) => break,
                Ok(_) => {
                    // Progress lines would push the cause of a failure out of its tail.
                    let Some(pct) = parse_whisper_progress_pct(&line) else {
                        full.push_str(&line);
                        continue;
                    };
                    if let Some(p) = progress.as_ref().and_then(|piece| piece.step(pct)) {
                        sink_emit.emit(JobEvent::QueueJobProgress(QueueJobProgressEvent {
                            job_id: jid.clone(),
                            phase: "whisper".to_string(),
                            message: format!("Local Whisper: {p}%"),
                            subtask_index: None,
                            subtask_total: None,
                            subtask_percent: None,
                        }));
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

    // The program is reaped only after its pipes are done, so that a cancel or the timeout
    // can still kill its group while a descendant holds them.
    let (mut stderr_task, mut stdout_task) = (stderr_task, stdout_task);
    let finished = async {
        let stderr = (&mut stderr_task)
            .await
            .map_err(|e| format!("whisper stderr task: {e}"))?;
        let stdout = (&mut stdout_task)
            .await
            .map_err(|e| format!("whisper stdout task: {e}"))?;
        let status = child.wait().await.map_err(|e| e.to_string())?;
        Ok::<_, String>((status, stderr, stdout))
    };
    let ended = tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(JOB_CANCELLED_MSG.to_string()),
        r = tokio::time::timeout(timeout, finished) => {
            r.map_err(|_| format!("{TIMED_OUT_PREFIX} {:?}", timeout))
        }
    };
    let (status, stderr_text, stdout_bytes) = match ended {
        Ok(done) => done?,
        Err(why) => {
            if let Some(p) = pid {
                process_kill::kill_process_tree(p);
            }
            stderr_task.abort();
            stdout_task.abort();
            return Err(why);
        }
    };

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
/// The model, language, speaker labels (`-tdrz`) and VAD come from `launch`,
/// the one place the decode plan hands them out.
#[allow(clippy::too_many_arguments)]
async fn transcribe_one_wav(
    wav_path: &Path,
    cli: &Path,
    launch: &WhisperLaunch,
    out_base: &Path,
    piece: PieceProgress,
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
        launch,
        out_base,
        Piece::Chunk(piece),
        cancel,
        sink,
        app,
        job_id,
        runs,
        acceleration,
    )
    .await
}

/// The whisper-cli arguments of one run; `launch` decides the model, `-l`,
/// `-tdrz` and VAD, `force_no_vad` switches VAD off for a clip.
///
/// Never `-nt`: it is not about output. Without timestamp tokens whisper.cpp
/// steps a full 30 s after every window, also when the model stopped halfway,
/// so the rest of the window is lost and loops start (card 222).
pub(crate) fn build_whisper_args(
    wav_path: &Path,
    out_base: &Path,
    launch: &WhisperLaunch,
    force_no_vad: bool,
) -> Vec<String> {
    let model_path = launch.model_path.as_path();
    let export_webvtt = launch.export_webvtt;

    let mut args: Vec<String> = vec![
        "-m".into(),
        model_path.to_string_lossy().into_owned(),
        "-f".into(),
        wav_path.to_string_lossy().into_owned(),
        "-of".into(),
        out_base.to_string_lossy().into_owned(),
        "-l".into(),
        launch.language.clone(),
    ];
    if launch.tdrz {
        args.push("-tdrz".into());
    }
    if export_webvtt {
        args.push("-ojf".into());
        args.push("-ml".into());
        args.push(WEBVTT_MAX_SEGMENT_CHARS.into());
        args.push("-sow".into());
        // Suppress non-speech tokens — reduces silence/crosstalk hallucination loops.
        args.push("--suppress-nst".into());
        // Without effect in whisper.cpp 1.9.6: flash attention, on by default,
        // turns DTW off, and the times read are the token `offsets`. 3.0 does
        // not turn DTW on and does not add `-nfa` (slower); see design-records
        // §11, to be looked at again with a newer whisper.cpp.
        if let Some(preset) = dtw_preset_from_model_path(model_path) {
            args.push("-dtw".into());
            args.push(preset.into());
        }
        if !force_no_vad {
            if let Some(vad_model) = launch.vad_model.as_deref() {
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
        // Output only: the JSON of the same decode, for the record's times.
        if launch.shadow_timings {
            args.push("-ojf".into());
        }
    }
    args
}

/// Card 221, for retries only: with the previous text as the next prompt a
/// looped window feeds itself. The first pass keeps it: without it healthy
/// speech is lost.
fn without_previous_text(args: &mut Vec<String>) {
    if !args.iter().any(|a| a == "-mc") {
        args.push("-mc".into());
        args.push("0".into());
    }
}

/// The arguments of one clip of a lost span. The first attempt decodes it as the
/// track was decoded, the second without VAD; where there is no VAD to switch
/// off, the second differs by its temperature. That is not the 0.20 of the
/// anti-loop retry ([`build_retry_args`]) of the first: two attempts that agree
/// have to be two decodes.
pub(crate) fn build_clip_args(
    wav_path: &Path,
    out_base: &Path,
    launch: &WhisperLaunch,
    attempt: u32,
) -> Vec<String> {
    let mut args = build_whisper_args(wav_path, out_base, launch, attempt > 1);
    without_previous_text(&mut args);
    if attempt > 1 && !(launch.export_webvtt && launch.vad_model.is_some()) {
        args.push("-tp".into());
        args.push("0.40".into());
    }
    args
}

/// What one decode is of.
#[derive(Debug, Clone)]
enum Piece {
    /// A part of the track, or all of it.
    Chunk(PieceProgress),
    /// An attempt at a lost span.
    Clip { attempt: u32 },
}

#[allow(clippy::too_many_arguments)]
async fn transcribe_one_wav_opts(
    wav_path: &Path,
    cli: &Path,
    launch: &WhisperLaunch,
    out_base: &Path,
    piece: Piece,
    cancel: &CancellationToken,
    sink: &SinkHandle,
    app: &tauri::AppHandle,
    job_id: &str,
    runs: &DecodeRuns,
    acceleration: &Acceleration,
) -> Result<(TimedTranscript, Vec<SegmentQualitySample>), String> {
    let export_webvtt = launch.export_webvtt;
    let (args, progress) = match piece {
        Piece::Clip { attempt } => (build_clip_args(wav_path, out_base, launch, attempt), None),
        Piece::Chunk(progress) => (
            build_whisper_args(wav_path, out_base, launch, false),
            Some(progress),
        ),
    };
    let chunk_start_ms = progress.as_ref().map(|piece| piece.start_ms);
    let isolated_clip = chunk_start_ms.is_none();
    if args.iter().any(|a| a == "--vad") {
        crate::word_log::note_vad();
    }
    let timeout = if isolated_clip && args.iter().any(|a| a == "--vad") {
        CLIP_VAD_TIMEOUT
    } else {
        WHISPER_TIMEOUT
    };
    let mut primary_run = record_decode_run(runs, &args, isolated_clip)?;
    let mut fell_back = false;
    let out = run_whisper_cli_accelerated(
        acceleration,
        cli,
        &args,
        cancel,
        sink,
        job_id,
        progress.as_ref(),
        || crate::tool_download::locate_installed_cpu_whisper_cli(app),
        || fell_back = true,
        timeout,
    )
    .await?;
    if fell_back {
        // The repeat is a decode of its own; the failed one stays unselected.
        primary_run = record_decode_run(runs, &args, isolated_clip)?;
    }
    if !out.status.success() {
        return Err(format!(
            "whisper-cli failed (exit {}): {}",
            out.status.code().unwrap_or(-1),
            pipeline::tail_stderr(&out.stderr)
        ));
    }
    note_detected_language(runs, primary_run, &args, &out.stderr);

    let retry_run = Mutex::new(None);
    let (transcript, quality_samples, retried) = finish_whisper_run(
        out_base,
        export_webvtt,
        launch.shadow_timings,
        launch.tdrz,
        args.iter().any(|a| a == "--vad"),
        cancel,
        sink,
        job_id,
        chunk_start_ms,
        || async {
            let retry_base = out_base.with_file_name(format!(
                "{}-antiloop",
                out_base
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("v2t-whisper")
            ));
            let retry_args = build_retry_args(&args, &retry_base, isolated_clip, || {
                launch.vad_model.clone()
            });
            let index = record_decode_run(runs, &retry_args, isolated_clip)?;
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
                progress.as_ref(),
                || crate::tool_download::locate_installed_cpu_whisper_cli(app),
                || {},
                timeout,
            )
            .await
            {
                Ok(retry_out) if retry_out.status.success() => {
                    note_detected_language(runs, index, &retry_args, &retry_out.stderr);
                    read_whisper_transcript(&retry_base, export_webvtt, launch.tdrz).map(Some)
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

/// Reads what one run wrote and repairs it. The shadow stays apart until the
/// repair is over, so its repeats start no retry; then it becomes the segments
/// of the otherwise text-only result.
#[allow(clippy::too_many_arguments)]
async fn finish_whisper_run<F, Fut>(
    out_base: &Path,
    export_webvtt: bool,
    shadow_timings: bool,
    tdrz: bool,
    vad: bool,
    cancel: &CancellationToken,
    sink: &SinkHandle,
    job_id: &str,
    chunk_start_ms: Option<u64>,
    retry: F,
) -> Result<(TimedTranscript, Vec<SegmentQualitySample>, bool), String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<
        Output = Result<Option<(TimedTranscript, Vec<SegmentQualitySample>)>, String>,
    >,
{
    let (transcript, samples) = read_whisper_transcript(out_base, export_webvtt, tdrz)?;
    let shadow = (shadow_timings && !export_webvtt)
        .then(|| read_shadow(out_base, tdrz))
        .flatten();
    let (mut transcript, samples, retried) =
        finish_whisper_decode(
            transcript,
            samples,
            export_webvtt,
            vad,
            cancel,
            sink,
            job_id,
            chunk_start_ms,
            retry,
        )
        .await?;
    if let Some(segments) = shadow {
        transcript.segments = segments;
    }
    Ok((transcript, samples, retried))
}

/// The times in the `-ojf` file of a plain run. A file that is missing or cannot
/// be read gives none and fails nothing: the text is already read.
fn read_shadow(out_base: &Path, tdrz: bool) -> Option<Vec<TimedSegment>> {
    let json_path = out_base.with_extension("json");
    let parsed = read_text_file_lossy(&json_path)
        .ok()
        .and_then(|body| parse_whisper(&body, tdrz).ok());
    let _ = std::fs::remove_file(&json_path);
    parsed.map(|(transcript, _)| transcript.segments)
}

/// `vad`: this decode ran with the voice detector. `chunk_start_ms`: where the
/// chunk stands on the track, for the log of what a retry replaced; `None` for a
/// clip, whose own log line comes when it is used.
#[allow(clippy::too_many_arguments)]
async fn finish_whisper_decode<F, Fut>(
    mut transcript: TimedTranscript,
    mut quality_samples: Vec<SegmentQualitySample>,
    export_webvtt: bool,
    vad: bool,
    cancel: &CancellationToken,
    sink: &SinkHandle,
    job_id: &str,
    chunk_start_ms: Option<u64>,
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
    let mut spans = raw_loop_spans(&transcript.segments);
    // Card 225: with VAD a chunk can write a block twice instead of other speech.
    // Of a chunk only: a clip is compared with another decode anyway.
    let chunk_with_vad = vad && chunk_start_ms.is_some();
    let repeat = (spans.is_empty() && chunk_with_vad)
        .then(|| repeated_block(&transcript))
        .flatten();
    spans.extend(repeat);
    if !spans.is_empty() {
        sink.emit(JobEvent::QueueJobProgress(QueueJobProgressEvent {
            job_id: job_id.to_string(),
            phase: "whisper".to_string(),
            message: match repeat {
                Some(_) => "A block of words stands twice — decoding this piece again…",
                // The retry keeps the VAD of the first decode.
                None if vad => "ASR loop detected — retrying chunk with temperature + VAD…",
                None => "ASR loop detected — retrying with temperature…",
            }
            .into(),
            subtask_index: None,
            subtask_total: None,
            subtask_percent: None,
        }));
        if cancel.is_cancelled() {
            return Err(JOB_CANCELLED_MSG.to_string());
        }
        let (retry_result, retry_words) = crate::word_log::capture(retry()).await;
        if cancel.is_cancelled() {
            return Err(JOB_CANCELLED_MSG.to_string());
        }
        match retry_result {
            Err(e) if e == JOB_CANCELLED_MSG => return Err(e),
            Ok(Some((retried, retried_samples)))
                if match repeat {
                    Some(_) => retry_removes_repeat(&transcript, &retried),
                    None => retry_preserves_first(&transcript, &retried),
                } =>
            {
                crate::word_log::redecoded(retry_words, 0, &retried.segments);
                if let Some(start_ms) = chunk_start_ms {
                    let messages = match repeat {
                        Some(span) => vec![repeat_note(span, &transcript, &retried, start_ms)],
                        None => {
                            let mut messages: Vec<String> =
                                chunk_replacements(&transcript, &retried, start_ms)
                                    .iter()
                                    .map(CleanupNote::message)
                                    .collect();
                            // A loop retry is not judged by repeats; say what it kept.
                            let left = vad.then(|| repeated_block(&retried)).flatten();
                            messages.extend(left.map(|span| repeat_left_note(span, start_ms)));
                            messages
                        }
                    };
                    for message in messages {
                        sink.emit(JobEvent::QueueJobProgress(QueueJobProgressEvent {
                            job_id: job_id.to_string(),
                            phase: "whisper".to_string(),
                            message,
                            subtask_index: None,
                            subtask_total: None,
                            subtask_percent: None,
                        }));
                    }
                }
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

    // The result stays raw: loops are collapsed by `transcript_cleanup`.
    if cancel.is_cancelled() {
        return Err(JOB_CANCELLED_MSG.to_string());
    }
    if export_webvtt {
        require_timed_segments_for_export(&transcript, true, "Local Whisper")?;
    }
    Ok((transcript, quality_samples, selected_retry))
}

/// What an accepted retry of a chunk changed, for the job log: each loop of the
/// first decode, and each stretch around the loops whose words differ.
fn chunk_replacements(
    first: &TimedTranscript,
    retry: &TimedTranscript,
    start_ms: u64,
) -> Vec<CleanupNote> {
    let end = [first, retry]
        .iter()
        .flat_map(|t| t.segments.iter().map(|s| s.end_ms))
        .max()
        .unwrap_or(0);
    let mut stretches = Vec::new();
    let mut from = 0;
    for span in raw_loop_spans(&first.segments) {
        stretches.push((from, span.from_ms));
        stretches.push((span.from_ms, span.to_ms));
        from = span.to_ms;
    }
    stretches.push((from, end));
    let text = |transcript: &TimedTranscript, from: u64, to: u64| {
        transcript
            .segments
            .iter()
            .filter(|s| (from..to).contains(&s.start_ms))
            .map(|s| s.text.trim())
            .collect::<Vec<_>>()
            .join(" ")
    };
    stretches
        .into_iter()
        .filter_map(|(from, to)| {
            let (old, new) = (text(first, from, to), text(retry, from, to));
            (!old.split_whitespace().eq(new.split_whitespace())).then(|| CleanupNote::Replaced {
                target: LoopSpan {
                    from_ms: from.saturating_add(start_ms),
                    to_ms: to.saturating_add(start_ms),
                },
                reason: "the whole piece was decoded again",
                old,
                new,
            })
        })
        .collect()
}

fn retry_preserves_first(first: &TimedTranscript, retry: &TimedTranscript) -> bool {
    // Both decodes are raw: text that reads like a marker is speech (card 14, L1).
    let spans = raw_loop_spans(&first.segments);
    if spans.is_empty()
        || retry.segments.is_empty()
        || validate_segments(&retry.segments).is_err()
        || !raw_loop_spans(&retry.segments).is_empty()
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

/// Card 225: with VAD a chunk can say a block of words twice and lose the speech
/// that belonged there. Such a block is at least this long and comes again this soon.
/// A word of a retry also has to be this near in time to count as the same word.
const REPEAT_BLOCK_WORDS: usize = 15;
const REPEAT_BLOCK_WINDOW_MS: u64 = 60_000;
/// A word of the first decode is heard by a retry that has it among this many
/// words in a row, about the same time. Their order over the chunk may differ.
const HEARD_GRAM_WORDS: usize = 3;
/// This many words in a row that a retry did not hear are a lost passage.
const LOST_PASSAGE_WORDS: usize = 10;
/// What the retry of a repeat may differ by. A second decode of the same sound
/// words things differently; above these it is not trusted.
const MAX_UNHEARD_STRETCH: usize = 18;
const MAX_WORDS_LOST: usize = 35;
const MAX_WORDS_ADDED: usize = 60;
/// The retry must have this many words more at one place near the repeat: the
/// speech the repeat stood for.
const RECOVERED_PASSAGE_WORDS: usize = 10;
/// Bounds the table of [`matched_words`]; a chunk above it keeps its first decode.
const MAX_COMPARED_CELLS: usize = 25_000_000;

/// A word as repeats are compared, with the times of its cue.
struct SpokenWord {
    text: String,
    start_ms: u64,
    end_ms: u64,
}

fn spoken_words(transcript: &TimedTranscript) -> Vec<SpokenWord> {
    let mut words = Vec::new();
    for segment in &transcript.segments {
        for word in normalize_cue_text(&segment.text).split_whitespace() {
            let text: String = word.chars().filter(|c| c.is_alphanumeric()).collect();
            if !text.is_empty() {
                words.push(SpokenWord {
                    text,
                    start_ms: segment.start_ms,
                    end_ms: segment.end_ms,
                });
            }
        }
    }
    words
}

/// Chinese, Japanese, Thai, Lao, Khmer, Burmese and Tibetan are written without
/// spaces, so the word counts here mean nothing for them.
fn written_without_spaces(words: &[SpokenWord]) -> bool {
    words.iter().any(|word| {
        word.text.chars().any(|c| {
            matches!(c,
                '\u{0E00}'..='\u{0FFF}'
                | '\u{1000}'..='\u{109F}'
                | '\u{1780}'..='\u{17FF}'
                | '\u{3040}'..='\u{30FF}'
                | '\u{3400}'..='\u{4DBF}'
                | '\u{4E00}'..='\u{9FFF}'
                | '\u{F900}'..='\u{FAFF}')
        })
    })
}

/// Which words are a block said again.
fn said_again(words: &[SpokenWord]) -> Vec<bool> {
    let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
    let mut again = vec![false; words.len()];
    let mut earlier = std::collections::HashMap::new();
    for at in REPEAT_BLOCK_WORDS..=texts.len().saturating_sub(REPEAT_BLOCK_WORDS) {
        // A block enters once it ends before `at`: a repeat does not overlap itself.
        let before = at - REPEAT_BLOCK_WORDS;
        earlier.insert(&texts[before..at], words[before].start_ms);
        let block = &texts[at..at + REPEAT_BLOCK_WORDS];
        if earlier.get(block).is_some_and(|&then| {
            words[at].start_ms.saturating_sub(then) <= REPEAT_BLOCK_WINDOW_MS
        }) {
            again[at..at + REPEAT_BLOCK_WORDS].fill(true);
        }
    }
    again
}

/// Where the blocks said again stand.
fn repeated_block(transcript: &TimedTranscript) -> Option<LoopSpan> {
    let words = spoken_words(transcript);
    if written_without_spaces(&words) {
        return None;
    }
    let again = said_again(&words);
    let mut marked = words.iter().zip(&again).filter_map(|(w, &a)| a.then_some(w));
    let first = marked.next()?;
    Some(LoopSpan {
        from_ms: first.start_ms,
        to_ms: marked.last().unwrap_or(first).end_ms,
    })
}

/// Whether the retry has, somewhere about the same time, each passage of `once`.
/// A word may count for several here; [`retry_removes_repeat`] counts them too.
fn hears_passages(once: &[&SpokenWord], retried: &[SpokenWord]) -> bool {
    let mut said = std::collections::HashMap::<[&str; HEARD_GRAM_WORDS], Vec<u64>>::new();
    for gram in retried.windows(HEARD_GRAM_WORDS) {
        let key = std::array::from_fn(|i| gram[i].text.as_str());
        said.entry(key).or_default().push(gram[0].start_ms);
    }
    let mut heard = vec![false; once.len()];
    for (at, gram) in once.windows(HEARD_GRAM_WORDS).enumerate() {
        let key: [&str; HEARD_GRAM_WORDS] = std::array::from_fn(|i| gram[i].text.as_str());
        let near = |&then: &u64| then.abs_diff(gram[0].start_ms) <= REPEAT_BLOCK_WINDOW_MS;
        if said.get(&key).is_some_and(|times| times.iter().any(near)) {
            heard[at..at + HEARD_GRAM_WORDS].fill(true);
        }
    }
    // One long passage, or a tenth of the words in pieces.
    heard.iter().filter(|heard| !**heard).count() * 10 <= once.len()
        && heard
            .split(|heard| *heard)
            .all(|unheard| unheard.len() < LOST_PASSAGE_WORDS)
}

/// The longest common subsequence of the two, near in time: every word counts
/// for one word of the other side, in order. Pairs of indexes, ascending.
fn matched_words(first: &[&SpokenWord], retry: &[SpokenWord]) -> Vec<(usize, usize)> {
    let (n, m) = (first.len(), retry.len());
    let same = |i: usize, j: usize| {
        first[i].text == retry[j].text
            && first[i].start_ms.abs_diff(retry[j].start_ms) <= REPEAT_BLOCK_WINDOW_MS
    };
    let width = m + 1;
    let mut length = vec![0u32; (n + 1) * width];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let mut best = length[(i + 1) * width + j].max(length[i * width + j + 1]);
            if same(i, j) {
                best = best.max(length[(i + 1) * width + j + 1] + 1);
            }
            length[i * width + j] = best;
        }
    }
    let (mut i, mut j, mut pairs) = (0, 0, Vec::new());
    while i < n && j < m {
        if same(i, j) && length[i * width + j] == length[(i + 1) * width + j + 1] + 1 {
            pairs.push((i, j));
            i += 1;
            j += 1;
        } else if length[(i + 1) * width + j] >= length[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

/// Whether the retry of a [`repeated_block`] replaces the first decode. A
/// duplicate is better than a loss, so all of this has to hold: the retry has no
/// block twice and no loop; it says nearly all the first decode said once; it
/// does not add much; and near the repeat it has a passage the first one lacked.
///
/// The last one separates the fault (other speech was there) from speech really
/// said twice that a retry writes once. Text cannot separate them fully: a retry
/// that drops a real second saying and also finds ten new words within a minute
/// of it is still taken.
fn retry_removes_repeat(first: &TimedTranscript, retry: &TimedTranscript) -> bool {
    let words = spoken_words(first);
    let retried = spoken_words(retry);
    let Some(repeat) = repeated_block(first) else {
        return false;
    };
    if retry.segments.is_empty()
        || validate_segments(&retry.segments).is_err()
        || !raw_loop_spans(&retry.segments).is_empty()
        || written_without_spaces(&retried)
        || repeated_block(retry).is_some()
    {
        return false;
    }
    let once: Vec<&SpokenWord> = words
        .iter()
        .zip(said_again(&words))
        .filter_map(|(word, again)| (!again).then_some(word))
        .collect();
    if !hears_passages(&once, &retried)
        || (once.len() + 1).saturating_mul(retried.len() + 1) > MAX_COMPARED_CELLS
    {
        return false;
    }
    let near = repeat.from_ms.saturating_sub(REPEAT_BLOCK_WINDOW_MS)
        ..=repeat.to_ms.saturating_add(REPEAT_BLOCK_WINDOW_MS);
    let (mut unheard, mut lost, mut added) = (0, 0, 0);
    let mut recovered = false;
    // The stretches between the matched words, the two ends among them.
    let (mut i, mut j) = (0, 0);
    let end = (once.len(), retried.len());
    for (to_i, to_j) in matched_words(&once, &retried).into_iter().chain([end]) {
        let (gone, new) = (to_i - i, to_j - j);
        if gone > MAX_UNHEARD_STRETCH {
            return false;
        }
        unheard += gone;
        lost += gone.saturating_sub(new);
        added += new.saturating_sub(gone);
        recovered |= new.saturating_sub(gone) >= RECOVERED_PASSAGE_WORDS
            && near.contains(&retried[j].start_ms);
        (i, j) = (to_i + 1, to_j + 1);
    }
    recovered && unheard * 10 <= once.len() && lost <= MAX_WORDS_LOST && added <= MAX_WORDS_ADDED
}

/// The job log of an accepted retry of a repeat: times and word counts, no text.
fn repeat_note(
    repeat: LoopSpan,
    first: &TimedTranscript,
    retry: &TimedTranscript,
    start_ms: u64,
) -> String {
    format!(
        "Decoded the whole piece again: a block stood twice at {}–{}. Words: {} before, {} now",
        format_hms_secs(repeat.from_ms.saturating_add(start_ms)),
        format_hms_secs(repeat.to_ms.saturating_add(start_ms)),
        spoken_words(first).len(),
        spoken_words(retry).len(),
    )
}

fn repeat_left_note(repeat: LoopSpan, start_ms: u64) -> String {
    format!(
        "The new text of this piece has a block of words twice at {}–{}",
        format_hms_secs(repeat.from_ms.saturating_add(start_ms)),
        format_hms_secs(repeat.to_ms.saturating_add(start_ms)),
    )
}

pub(crate) fn build_retry_args(
    args: &[String],
    retry_base: &Path,
    isolated_clip: bool,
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
    // VAD stays on where it was on: without it a chunk gets words in its silence,
    // and nothing would check them. Only a clip, compared with another decode, may
    // go without.
    if !isolated_clip && !retry_args.iter().any(|a| a == "--vad") {
        if let Some(vad_model) = locate_vad() {
            retry_args.push("--vad".into());
            retry_args.push("--vad-model".into());
            retry_args.push(vad_model.to_string_lossy().into_owned());
            retry_args.push("-vsd".into());
            retry_args.push("400".into());
        }
    }
    // A clip that has a temperature gets the next one: the same again would be
    // the same decode.
    match retry_args.iter().position(|a| a == "-tp") {
        Some(at) if at + 1 < retry_args.len() => retry_args[at + 1] = "0.60".into(),
        _ => {
            retry_args.push("-tp".into());
            retry_args.push("0.20".into());
        }
    }
    without_previous_text(&mut retry_args);
    retry_args
}

fn read_whisper_transcript(
    out_base: &Path,
    export_webvtt: bool,
    tdrz: bool,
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
        let (transcript, samples) = parse_whisper_json_with_quality(&json, tdrz)?;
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
    parse_whisper(body, label_speakers)
}

/// Tokens of no length (from == to) count too: their words are in the text
/// file, so they must be in the cues and in the record's words (card 167).
fn parse_whisper(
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

    let bounds: Vec<(u64, u64)> = raw_segments
        .iter()
        .enumerate()
        .filter_map(|(index, segment)| segment_bounds_ms(segment, index).ok())
        .collect();
    crate::word_log::note_collapsed(crate::phrase_times::collapsed_spans(&bounds), &segments);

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
fn segment_token_timings(
    segment: &WhisperJsonSegment,
    index: usize,
) -> Vec<(String, u64, u64)> {
    let Some(tokens) = segment.tokens.as_ref() else {
        return Vec::new();
    };
    let mut token_timings: Vec<(String, u64, u64)> = Vec::new();
    for token in tokens {
        let raw_text = token.text.as_deref().unwrap_or("");
        if raw_text.is_empty() || is_whisper_special_token(raw_text) {
            continue;
        }
        let instant = || {
            let offsets = token.offsets.as_ref().filter(|o| o.to == o.from)?;
            let at = offsets.from.max(0) as u64;
            Some((at, at))
        };
        let Some((start_ms, end_ms)) = token_bounds_ms(token).or_else(instant) else {
            continue;
        };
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
    launch: &WhisperLaunch,
    ffmpeg: &Path,
    work_dir: &Path,
    checkpoint_dir: &Path,
    cancel: &CancellationToken,
    sink: &SinkHandle,
    app: &tauri::AppHandle,
    job_id: &str,
    acceleration: &Acceleration,
) -> Result<TimedTranscribeOutcome, String> {
    if cancel.is_cancelled() {
        return Err(JOB_CANCELLED_MSG.to_string());
    }
    let export_webvtt = launch.export_webvtt;
    let vad_model = launch.vad_model.as_deref();
    let runs = DecodeRuns::new(Vec::new());
    let token = safe_job_token(job_id);
    let payload = pcm_payload_bytes(wav_path)?;
    // Split whenever the upload cap is exceeded, and also for timed WebVTT when
    // the file is longer than one chunk window — a single whisper-cli pass on
    // 8–12 minute audio often loses the last minutes even with intact sound.
    let layout = chunk_layout(payload, export_webvtt);
    let duration_sec = layout.duration_sec;
    let total_ms = secs_to_ms(duration_sec);
    let progress = TrackProgress::new(total_ms);
    if !layout.split {
        return single_whisper_pass(checkpoint_dir, || async move {
            let out_base = work_dir.join(format!("v2t-whisper-{token}-0"));
            let (transcript, quality_samples) = transcribe_one_wav(
                wav_path,
                cli,
                launch,
                &out_base,
                progress.piece(0, total_ms),
                cancel,
                sink,
                app,
                job_id,
                &runs,
                acceleration,
            )
            .await?;
            let body = chunk_body(transcript, export_webvtt);
            let request = cleanup_request(
                vec![DecodedChunk {
                    start_ms: 0,
                    duration_ms: secs_to_ms(duration_sec),
                    body,
                    samples: quality_samples,
                }],
                payload,
                duration_sec,
                export_webvtt,
                vad_model,
                cancel,
            );
            let clean = if export_webvtt {
                clean_with_clip_retry(
                    request,
                    wav_path,
                    cli,
                    launch,
                    ffmpeg,
                    work_dir,
                    sink,
                    app,
                    job_id,
                    &token,
                    &runs,
                    acceleration,
                )
                .await?
            } else {
                clean_without_redecode(request, sink, job_id)?
            };
            outcome_from(clean, None, runs)
        })
        .await;
    }

    let mut cutter = FfmpegCutter {
        ffmpeg,
        wav: wav_path,
        cancel,
        cut_failure: "ffmpeg whisper chunk failed",
    };
    let mut decoder = WhisperChunkDecoder {
        cli,
        launch,
        work_dir,
        token: &token,
        cancel,
        sink,
        app,
        job_id,
        acceleration,
        progress,
    };
    let split = run_split(
        SplitRun {
            layout: &layout,
            profile: ChunkingProfile::local(&token),
            export_webvtt,
            work_dir,
            checkpoint_dir,
            cancel,
        },
        &mut cutter,
        &mut decoder,
    )
    .await?;
    // The chunks' runs come first; the clip repair appends its own after them.
    runs.lock()
        .map_err(|e| format!("Decode provenance lock failed: {e}"))?
        .extend(split.runs);
    let chunks = split.chunks;

    let request = cleanup_request(chunks, payload, duration_sec, export_webvtt, vad_model, cancel);
    let clean = if export_webvtt {
        clean_with_clip_retry(
            request,
            wav_path,
            cli,
            launch,
            ffmpeg,
            work_dir,
            sink,
            app,
            job_id,
            &token,
            &runs,
            acceleration,
        )
        .await?
    } else {
        clean_without_redecode(request, sink, job_id)?
    };
    outcome_from(clean, Some(checkpoint_dir.to_path_buf()), runs)
}

/// Local whisper as the loop's decoder. The anti-loop temperature retry stays
/// inside `transcribe_one_wav`; the chunk gets its own run list, so the runs
/// that made it are exactly what its checkpoint saves.
struct WhisperChunkDecoder<'a> {
    cli: &'a Path,
    launch: &'a WhisperLaunch,
    work_dir: &'a Path,
    token: &'a str,
    cancel: &'a CancellationToken,
    sink: &'a SinkHandle,
    app: &'a tauri::AppHandle,
    job_id: &'a str,
    acceleration: &'a Acceleration,
    progress: TrackProgress,
}

impl ChunkDecoder for WhisperChunkDecoder<'_> {
    async fn decode_chunk(&mut self, wav: &Path, spec: &ChunkSpec) -> Result<ChunkDecode, String> {
        let runs = DecodeRuns::new(Vec::new());
        let out_base = self
            .work_dir
            .join(format!("v2t-whisper-{}-out-{}", self.token, spec.index));
        let (transcript, samples) = transcribe_one_wav(
            wav,
            self.cli,
            self.launch,
            &out_base,
            self.progress.piece(spec.start_ms, spec.duration_ms),
            self.cancel,
            self.sink,
            self.app,
            self.job_id,
            &runs,
            self.acceleration,
        )
        .await?;
        let runs = runs
            .into_inner()
            .map_err(|e| format!("Decode provenance lock failed: {e}"))?;
        Ok(ChunkDecode {
            transcript,
            samples,
            runs,
        })
    }
}

pub(crate) fn chunk_body(transcript: TimedTranscript, export_webvtt: bool) -> ChunkBody {
    if export_webvtt {
        ChunkBody::Timed(transcript)
    } else {
        let silent = transcript.text.trim().is_empty();
        ChunkBody::Plain {
            shadow: (silent || !transcript.segments.is_empty()).then_some(transcript.segments),
            text: transcript.text,
        }
    }
}

/// A chunk an earlier run of this job saved (raw decoder output), placed where
/// that run cut it, with the decoder runs that made it.
pub(crate) fn read_resumed_chunk(
    checkpoint: &Path,
    export_webvtt: bool,
    duration_ms: u64,
) -> Result<Option<crate::chunk_loop::ResumedChunk>, String> {
    let Some(saved) = read_whisper_checkpoint(checkpoint, export_webvtt)? else {
        return Ok(None);
    };
    Ok(Some(crate::chunk_loop::ResumedChunk {
        chunk: DecodedChunk {
            start_ms: saved.chunk_start_ms,
            duration_ms,
            body: chunk_body(saved.transcript, export_webvtt),
            samples: Vec::new(),
        },
        runs: saved.decode_runs,
    }))
}

/// [`read_resumed_chunk`] with the runs added to `runs` (the tests' view).
#[cfg(test)]
fn resumed_chunk(
    checkpoint: &Path,
    export_webvtt: bool,
    duration_ms: u64,
    runs: &DecodeRuns,
) -> Result<Option<DecodedChunk>, String> {
    let Some(resumed) = read_resumed_chunk(checkpoint, export_webvtt, duration_ms)? else {
        return Ok(None);
    };
    runs.lock()
        .map_err(|e| format!("Decode provenance lock failed: {e}"))?
        .extend(resumed.runs);
    Ok(Some(resumed.chunk))
}

/// Saves a decoded chunk: the raw transcript, where it was cut and the runs that made it.
pub(crate) fn write_chunk_checkpoint(
    path: &Path,
    transcript: &TimedTranscript,
    chunk_start_ms: u64,
    decode_runs: &[AsrDecodeRun],
    export_webvtt: bool,
) -> Result<(), String> {
    write_whisper_checkpoint(
        path,
        &WhisperCheckpoint {
            transcript: transcript.clone(),
            chunk_start_ms,
            decode_runs: decode_runs.to_vec(),
            plain_timed_fallback: export_webvtt
                && !transcript.text.trim().is_empty()
                && transcript.segments.is_empty(),
        },
    )
}

/// The request for [`transcript_cleanup`], with the lengths computed as before it.
fn cleanup_request<'a>(
    chunks: Vec<DecodedChunk>,
    payload: u64,
    duration_sec: f64,
    export_webvtt: bool,
    vad_model: Option<&Path>,
    cancel: &'a CancellationToken,
) -> CleanupRequest<'a> {
    CleanupRequest {
        chunks,
        media_end_ms: secs_to_ms((payload as f64 / PCM_BYTES_PER_SEC as f64).max(0.001)),
        total_ms: secs_to_ms(duration_sec),
        vad_enabled: export_webvtt && vad_model.is_some(),
        vad_model_file: vad_model
            .and_then(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string)),
        cancel,
    }
}

fn outcome_from(
    clean: CleanTranscript,
    chunk_checkpoint_dir: Option<PathBuf>,
    runs: DecodeRuns,
) -> Result<TimedTranscribeOutcome, String> {
    let report = clean.report();
    Ok(TimedTranscribeOutcome {
        record_cues: clean.record_cues(),
        transcript: clean.render(),
        chunk_checkpoint_dir,
        asr_loop_quality: Some(report.loops.clone()).filter(|q| !q.is_empty()),
        asr_vad: Some(report.vad.clone()).filter(|q| !q.is_empty()),
        asr_cue_quality: Some(report.cue_quality.clone()).filter(|q| !q.is_empty()),
        asr_decode_runs: runs
            .into_inner()
            .map_err(|e| format!("Decode provenance lock failed: {e}"))?,
    })
}

fn clean_without_redecode(
    request: CleanupRequest<'_>,
    sink: &SinkHandle,
    job_id: &str,
) -> Result<CleanTranscript, String> {
    clean_transcript_without_redecode(request, &mut |note| emit_cleanup_note(sink, job_id, note))
        .map_err(CleanupError::into_message)
}

/// Cleans the chunks; each lost span is re-decoded from an ffmpeg clip of the
/// track by whisper-cli on its own ([`build_clip_args`]).
#[allow(clippy::too_many_arguments)]
async fn clean_with_clip_retry(
    request: CleanupRequest<'_>,
    wav_path: &Path,
    cli: &Path,
    launch: &WhisperLaunch,
    ffmpeg: &Path,
    work_dir: &Path,
    sink: &SinkHandle,
    app: &tauri::AppHandle,
    job_id: &str,
    token: &str,
    runs: &DecodeRuns,
    acceleration: &Acceleration,
) -> Result<CleanTranscript, String> {
    let cancel = request.cancel;
    clean_with(
        request, wav_path, work_dir, sink, job_id, token,
        |args| async move {
            pipeline::run_cmd(ffmpeg, &args, FFMPEG_CHUNK_TIMEOUT, cancel)
                .await
                .map(|out| out.status.success())
        },
        |clip_path, out_base, attempt| async move {
            transcribe_one_wav_opts(
                &clip_path, cli, launch, &out_base, Piece::Clip { attempt }, cancel, sink, app, job_id, runs,
                acceleration,
            ).await
        },
    ).await
}

/// Sends a cleanup note to the job log, as the whisper phase.
fn emit_cleanup_note(sink: &SinkHandle, job_id: &str, note: CleanupNote) {
    sink.emit(JobEvent::QueueJobProgress(QueueJobProgressEvent {
        job_id: job_id.to_string(),
        phase: "whisper".to_string(),
        message: note.message(),
        subtask_index: None,
        subtask_total: None,
        subtask_percent: None,
    }));
}

/// Production [`RangeDecoder`]: cuts the range into a WAV with ffmpeg (`clip`)
/// and decodes it in isolation (`decode`). The clip file is removed in every
/// branch.
struct WhisperRangeDecoder<'a, C, D> {
    wav_path: &'a Path,
    work_dir: &'a Path,
    token: &'a str,
    cancel: &'a CancellationToken,
    clip: C,
    decode: D,
}

impl<C, CFut, D, DFut> RangeDecoder for WhisperRangeDecoder<'_, C, D>
where
    C: FnMut(Vec<String>) -> CFut,
    CFut: std::future::Future<Output = Result<bool, String>>,
    D: FnMut(PathBuf, PathBuf, u32) -> DFut,
    DFut: std::future::Future<Output = Result<(TimedTranscript, Vec<SegmentQualitySample>), String>>,
{
    async fn decode_range(&mut self, request: ClipRequest) -> Result<RangeDecode, RangeAbort> {
        let ClipRequest {
            from_ms,
            to_ms,
            span_index,
            attempt,
        } = request;
        let token = self.token;
        let clip_path = self
            .work_dir
            .join(format!("v2t-whisper-{token}-loop-{span_index}-a{attempt}.wav"));
        let ss = from_ms as f64 / 1000.0;
        let dur = to_ms.saturating_sub(from_ms) as f64 / 1000.0;
        let args = vec![
            "-y".into(),
            "-ss".into(),
            format!("{ss:.3}"),
            "-i".into(),
            self.wav_path.to_string_lossy().into_owned(),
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
        let clip_result = (self.clip)(args).await;
        if self.cancel.is_cancelled() {
            let _ = std::fs::remove_file(&clip_path);
            return Err(RangeAbort::Cancelled);
        }
        match clip_result {
            Ok(true) => {}
            Ok(false) => {
                let _ = std::fs::remove_file(&clip_path);
                return Ok(RangeDecode::Failed);
            }
            Err(e) => {
                let _ = std::fs::remove_file(&clip_path);
                return Err(RangeAbort::Fatal(e));
            }
        }

        let out_base = self.work_dir.join(format!(
            "v2t-whisper-{token}-loop-{span_index}-a{attempt}-out"
        ));
        let decode_result = (self.decode)(clip_path.clone(), out_base, attempt).await;
        let _ = std::fs::remove_file(&clip_path);
        if self.cancel.is_cancelled() {
            return Err(RangeAbort::Cancelled);
        }
        match decode_result {
            Ok((piece, _)) => Ok(RangeDecode::Segments(piece.segments)),
            Err(e) if e == JOB_CANCELLED_MSG => Err(RangeAbort::Cancelled),
            Err(_) => Ok(RangeDecode::Failed),
        }
    }
}

/// [`clean_transcript`] with a [`WhisperRangeDecoder`] built from `clip` (ffmpeg)
/// and `decode` (whisper-cli); notes go to the job log.
#[allow(clippy::too_many_arguments)]
async fn clean_with<C, CFut, D, DFut>(
    request: CleanupRequest<'_>,
    wav_path: &Path,
    work_dir: &Path,
    sink: &SinkHandle,
    job_id: &str,
    token: &str,
    clip: C,
    decode: D,
) -> Result<CleanTranscript, String>
where
    C: FnMut(Vec<String>) -> CFut,
    CFut: std::future::Future<Output = Result<bool, String>>,
    D: FnMut(PathBuf, PathBuf, u32) -> DFut,
    DFut: std::future::Future<Output = Result<(TimedTranscript, Vec<SegmentQualitySample>), String>>,
{
    let mut decoder = WhisperRangeDecoder {
        wav_path,
        work_dir,
        token,
        cancel: request.cancel,
        clip,
        decode,
    };
    clean_transcript(request, &mut decoder, &mut |note| {
        emit_cleanup_note(sink, job_id, note)
    })
    .await
    .map_err(CleanupError::into_message)
}

#[derive(Serialize, Deserialize)]
struct WhisperCheckpoint {
    transcript: TimedTranscript,
    chunk_start_ms: u64,
    decode_runs: Vec<AsrDecodeRun>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    plain_timed_fallback: bool,
}

pub(crate) fn whisper_chunk_checkpoint_path(checkpoint_dir: &Path, i: u32) -> PathBuf {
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

#[cfg(test)]
#[path = "whisper_g0_tests.rs"]
mod whisper_g0_tests;

#[cfg(test)]
#[path = "whisper_report_tests.rs"]
mod report_tests;

#[cfg(test)]
#[path = "cleanup_g0_tests.rs"]
mod cleanup_g0_tests;

#[cfg(test)]
#[path = "whisper_shadow_tests.rs"]
pub(crate) mod shadow_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timed_transcript::{
        AsrLoopQuality, CHUNK_OVERLAP_SECS, LOOP_SPAN_MAX_RETRIES,
    };
    use crate::transcribe::CHUNK_SECS;

    /// A launch with the given language, as the decode plan hands it out.
    fn launch_of(language: &str, vad: Option<&str>, webvtt: bool) -> WhisperLaunch {
        WhisperLaunch {
            model: crate::whisper_catalog::catalog_entry("base").unwrap(),
            model_path: PathBuf::from("model.bin"),
            language: language.to_string(),
            tdrz: false,
            vad_model: vad.map(PathBuf::from),
            export_webvtt: webvtt,
            shadow_timings: false,
        }
    }

    /// The launch the decode plan builds from the saved language and flags.
    fn planned_launch(language: Option<&str>, webvtt: bool, speakers: bool) -> WhisperLaunch {
        let settings = crate::settings::AppSettings {
            transcription_mode: crate::settings::TranscriptionMode::LocalWhisper,
            language: language.map(str::to_string),
            export_webvtt: webvtt,
            label_speakers: speakers,
            whisper_model: "base".into(),
            ..Default::default()
        };
        crate::decode_plan::DecodePlan::from_settings(&settings, None)
            .unwrap()
            .whisper_launch(Path::new("models"))
            .unwrap()
    }

    /// Card 131, C (card 135): the recording language the user chose goes to whisper-cli as
    /// `-l`; "auto" only when none is chosen. Subtitles with speaker labels (tinydiarize) force `en`.
    #[test]
    fn the_chosen_recording_language_is_passed_as_l() {
        let lang_of = |language: Option<&str>, webvtt: bool, speakers: bool| {
            let launch = planned_launch(language, webvtt, speakers);
            let args = build_whisper_args(Path::new("a.wav"), Path::new("out"), &launch, false);
            let at = args.iter().position(|a| a == "-l").expect("-l");
            args[at + 1].clone()
        };
        for webvtt in [false, true] {
            assert_eq!(lang_of(Some("uk"), webvtt, false), "uk");
            assert_eq!(lang_of(Some(" ru "), webvtt, false), "ru");
            assert_eq!(lang_of(None, webvtt, false), "auto");
            assert_eq!(lang_of(Some(""), webvtt, false), "auto");
        }
        // Speaker labels need English: the saved "en" stays, whatever its spelling.
        assert_eq!(lang_of(Some("en"), true, true), "en");
        assert_eq!(lang_of(Some(" EN "), true, true), "en");
        // Not English: no speaker labels, the chosen language is kept.
        assert_eq!(lang_of(Some("uk"), true, true), "uk");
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
                Path::new("out"),
                &planned_launch(language, false, false),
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
                record_cues: None,
            })
        };
        let first = single_whisper_pass(dir.path(), decode).await.unwrap();
        let second = single_whisper_pass(dir.path(), decode).await.unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(second.transcript, first.transcript);
        assert_eq!(second.asr_loop_quality, first.asr_loop_quality);
        assert_eq!(second.chunk_checkpoint_dir.as_deref(), Some(dir.path()));
        crate::chunk_loop::cleanup_chunk_checkpoints(dir.path());
        assert!(!dir.path().join("chunk-single.json").exists());
    }

    /// Card 222: no run may switch the timestamps off (`-nt`): the speech between
    /// the model's early stop and the end of the 30 s window would be lost.
    #[test]
    fn card222_no_run_is_decoded_without_timestamps() {
        let (wav, out) = (Path::new("a.wav"), Path::new("out"));
        for (webvtt, speakers) in [(false, false), (true, false), (true, true)] {
            let launch = planned_launch(Some("en"), webvtt, speakers);
            for first in [
                build_whisper_args(wav, out, &launch, false),
                build_clip_args(wav, out, &launch, 1),
                build_clip_args(wav, out, &launch, 2),
            ] {
                let retry = build_retry_args(&first, Path::new("retry"), false, || None);
                for args in [first, retry] {
                    assert!(!args.iter().any(|a| a == "-nt" || a == "--no-timestamps"), "{args:?}");
                }
            }
        }
    }

    /// Card 221: the first pass keeps the previous text (without it healthy
    /// speech is lost); every retry goes without it, and the record says which.
    #[test]
    fn card221_only_retries_are_decoded_without_previous_text() {
        let without = |args: &[String]| {
            let runs = DecodeRuns::new(Vec::new());
            record_decode_run(&runs, args, false).unwrap();
            let conditioned = runs.into_inner().unwrap()[0].condition_on_previous_text;
            match args.iter().position(|a| a == "-mc") {
                Some(at) => args[at + 1] == "0" && !conditioned,
                None => !conditioned,
            }
        };
        for webvtt in [false, true] {
            let launch = planned_launch(Some("ru"), webvtt, false);
            let (wav, out) = (Path::new("a.wav"), Path::new("out"));
            let first = build_whisper_args(wav, out, &launch, false);
            assert!(!first.iter().any(|a| a == "-mc"));
            assert!(!without(&first));
            assert!(without(&build_retry_args(&first, out, false, || None)));
            for attempt in [1, 2] {
                assert!(without(&build_clip_args(wav, out, &launch, attempt)));
            }
        }
    }

    /// Card 221: the second clip attempt is not the first one again.
    #[test]
    fn card221_the_second_clip_attempt_runs_without_vad() {
        let clip = |vad: Option<&str>, attempt| {
            build_clip_args(
                Path::new("a.wav"),
                Path::new("out"),
                &launch_of("en", vad, true),
                attempt,
            )
        };
        let has = |args: &[String], flag: &str| args.iter().any(|a| a == flag);
        assert!(has(&clip(Some("vad.bin"), 1), "--vad"));
        assert!(!has(&clip(Some("vad.bin"), 2), "--vad"));
        assert!(has(&clip(Some("vad.bin"), 2), "-mc"));
        // No VAD to switch off: the temperature makes the difference.
        assert!(!has(&clip(None, 1), "-tp"));
        assert!(has(&clip(None, 2), "-tp"));
    }

    #[test]
    fn card10_decode_runs_follow_retry_arguments() {
        let runs = DecodeRuns::new(Vec::new());
        let args = build_whisper_args(
            Path::new("audio.wav"),
            Path::new("out"),
            &launch_of("en", Some("vad.bin"), false),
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
        assert!(runs[0].condition_on_previous_text);
        assert!(!runs[1].condition_on_previous_text);
        let clip_args = build_whisper_args(
            Path::new("audio.wav"),
            Path::new("clip"),
            &launch_of("en", Some("vad.bin"), true),
            true,
        );
        let clip_runs = DecodeRuns::new(Vec::new());
        record_decode_run(&clip_runs, &clip_args, true).unwrap();
        let clip_runs = clip_runs.into_inner().unwrap();
        assert!(clip_runs[0].isolated_clip);
        assert!(!clip_runs[0].vad_enabled);
        let with_vad = build_whisper_args(
            Path::new("audio.wav"),
            Path::new("out"),
            &launch_of("en", Some("vad.bin"), true),
            false,
        );
        // A chunk that ran with VAD keeps it in the retry.
        let retained = build_retry_args(&with_vad, Path::new("retry"), false, || None);
        let retained_runs = DecodeRuns::new(Vec::new());
        record_decode_run(&retained_runs, &retained, false).unwrap();
        assert_eq!(
            retained_runs.into_inner().unwrap()[0].vad_min_speech_ms,
            Some(300)
        );
    }

    /// Card 221: two attempts at a clip that agree have to be two decodes, with
    /// or without a VAD model, the anti-loop retry inside each one included.
    #[test]
    fn card221_no_two_decodes_of_a_clip_are_the_same() {
        for vad in [None, Some("vad.bin")] {
            let launch = launch_of("en", vad, true);
            let out = Path::new("out");
            let mut decodes = Vec::new();
            for attempt in [1, 2] {
                let args = build_clip_args(Path::new("a.wav"), out, &launch, attempt);
                decodes.push(build_retry_args(&args, out, true, || launch.vad_model.clone()));
                decodes.push(args);
            }
            for (i, args) in decodes.iter().enumerate() {
                assert!(!decodes[..i].contains(args), "twice: {args:?}");
                assert!(args.iter().filter(|a| *a == "-tp").count() <= 1, "{args:?}");
            }
        }
    }

    #[derive(Default)]
    struct Messages(Mutex<Vec<String>>);

    impl crate::progress::ProgressSink for Messages {
        fn emit(&self, event: JobEvent) {
            if let JobEvent::QueueJobProgress(event) = event {
                self.0.lock().unwrap().push(event.message);
            }
        }
    }

    /// Card 221: every replacement is in the job log, that of a whole chunk too,
    /// at its place on the track.
    #[tokio::test]
    async fn card221_a_chunk_retry_logs_what_it_replaced() {
        let mut retry = card57_loop();
        retry.segments.splice(
            1..9,
            [TimedSegment {
                start_ms: 1_000,
                end_ms: 9_000,
                text: "recovered speech".into(),
                speaker: None,
            }],
        );
        let retry = TimedTranscript::from_segments(retry.segments);
        for (start_ms, expected) in [(Some(60_000), 1), (None, 0)] {
            let messages = Arc::new(Messages::default());
            let sink: SinkHandle = messages.clone();
            let cancel = CancellationToken::new();
            finish_whisper_decode(
                card57_loop(), vec![], true, true, &cancel, &sink, "test", start_ms,
                || async { Ok(Some((retry.clone(), vec![]))) },
            ).await.unwrap();
            let messages = messages.0.lock().unwrap();
            let lines: Vec<_> = messages.iter().filter(|m| m.starts_with("Replaced ")).collect();
            assert_eq!(lines.len(), expected, "{messages:?}");
            for line in lines {
                assert!(line.starts_with("Replaced 00:01:01–00:01:09 "), "{line}");
                assert!(line.contains("Was: loop phrase loop phrase"), "{line}");
                assert!(line.ends_with("Now: recovered speech"), "{line}");
            }
        }
    }

    fn selected_run() -> AsrDecodeRun {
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
        }
    }

    /// Card 14: a chunk checkpoint holds the raw decode; on resume its loop is
    /// collapsed by the cleanup and lands on the track timeline (replaces the old
    /// test that modelled the local checkpoint with the HTTP format).
    #[test]
    fn resumed_raw_chunk_is_placed_on_the_track_timeline() {
        use crate::transcript_cleanup::{LostKind, LostSpan};

        let dir = tempfile::tempdir().unwrap();
        let path = whisper_chunk_checkpoint_path(dir.path(), 1);
        let offset = secs_to_ms(CHUNK_SECS - CHUNK_OVERLAP_SECS);
        let chunk_ms = secs_to_ms(CHUNK_SECS);
        let raw: Vec<TimedSegment> = (0..8u64)
            .map(|i| TimedSegment {
                start_ms: 100_000 + i * 5_000,
                end_ms: 105_000 + i * 5_000,
                text: "thank you for watching".into(),
                speaker: None,
            })
            .collect();
        write_whisper_checkpoint(
            &path,
            &WhisperCheckpoint {
                transcript: TimedTranscript::from_segments(raw),
                chunk_start_ms: offset,
                decode_runs: vec![selected_run()],
                plain_timed_fallback: false,
            },
        )
        .unwrap();

        let runs = DecodeRuns::new(Vec::new());
        let resumed = resumed_chunk(&path, true, chunk_ms, &runs).unwrap().unwrap();
        assert_eq!(runs.into_inner().unwrap(), vec![selected_run()]);
        let first = DecodedChunk {
            start_ms: 0,
            duration_ms: chunk_ms,
            body: ChunkBody::Timed(TimedTranscript::from_segments(vec![TimedSegment {
                start_ms: 10_000,
                end_ms: 14_000,
                text: "welcome".into(),
                speaker: None,
            }])),
            samples: Vec::new(),
        };
        let cancel = CancellationToken::new();
        let mut notes = Vec::new();
        let clean = clean_transcript_without_redecode(
            cleanup_request(
                vec![first, resumed],
                (offset + chunk_ms) * 32,
                (offset + chunk_ms) as f64 / 1000.0,
                true,
                None,
                &cancel,
            ),
            &mut |note| notes.push(note.message()),
        )
        .unwrap();
        let (from, to) = (offset + 100_000, offset + 140_000);
        assert_eq!(
            clean.lost(),
            vec![LostSpan {
                from_ms: from,
                to_ms: to,
                cue_from_ms: from + 5_000,
                cue_to_ms: to,
                kind: LostKind::Collapsed,
            }]
        );
        assert_eq!(notes, vec!["Collapsed 1 ASR loop(s) (~0.7 min marked lost)"]);
    }

    #[derive(Default)]
    struct MessageSink {
        messages: Mutex<Vec<String>>,
    }

    impl crate::progress::ProgressSink for MessageSink {
        fn emit(&self, event: JobEvent) {
            if let JobEvent::QueueJobProgress(e) = event {
                self.messages.lock().unwrap().push(e.message);
            }
        }
    }

    /// Card 14: a job resumed from a raw chunk checkpoint publishes the same
    /// `.vtt` and `.txt` as a fresh run, and tells about the collapse once.
    #[tokio::test]
    async fn resume_from_a_raw_checkpoint_matches_a_fresh_run() {
        use crate::timed_transcript::{
            format_webvtt, plain_text_from_segments_with_stamps, TXT_PARAGRAPH_STAMP_MS,
        };

        let dir = tempfile::tempdir().unwrap();
        let offset = secs_to_ms(CHUNK_SECS - CHUNK_OVERLAP_SECS);
        let chunk_ms = secs_to_ms(CHUNK_SECS);
        let media_ms = offset + chunk_ms;
        let wav = dir.path().join("input.wav");
        std::fs::File::create(&wav)
            .unwrap()
            .set_len(64 + media_ms * 32)
            .unwrap();
        let first = TimedTranscript::from_segments(vec![TimedSegment {
            start_ms: 10_000,
            end_ms: 14_000,
            text: "welcome".into(),
            speaker: None,
        }]);
        let mut second: Vec<TimedSegment> = (0..8u64)
            .map(|i| TimedSegment {
                start_ms: 100_000 + i * 5_000,
                end_ms: 105_000 + i * 5_000,
                text: "thank you for watching".into(),
                speaker: None,
            })
            .collect();
        second.push(TimedSegment {
            start_ms: 200_000,
            end_ms: 204_000,
            text: "goodbye".into(),
            speaker: None,
        });
        let second = TimedTranscript::from_segments(second);
        let fresh_chunk = |transcript: &TimedTranscript, start_ms: u64| DecodedChunk {
            start_ms,
            duration_ms: chunk_ms,
            body: ChunkBody::Timed(transcript.clone()),
            samples: Vec::new(),
        };

        let path = whisper_chunk_checkpoint_path(dir.path(), 1);
        write_whisper_checkpoint(
            &path,
            &WhisperCheckpoint {
                transcript: second.clone(),
                chunk_start_ms: offset,
                decode_runs: vec![selected_run()],
                plain_timed_fallback: false,
            },
        )
        .unwrap();
        let runs = DecodeRuns::new(Vec::new());
        let resumed = resumed_chunk(&path, true, chunk_ms, &runs).unwrap().unwrap();

        let mut outputs = Vec::new();
        for chunks in [
            vec![fresh_chunk(&first, 0), fresh_chunk(&second, offset)],
            vec![fresh_chunk(&first, 0), resumed],
        ] {
            let log = Arc::new(MessageSink::default());
            let sink: SinkHandle = log.clone();
            let cancel = CancellationToken::new();
            let payload = pcm_payload_bytes(&wav).unwrap();
            let duration_sec = (payload as f64 / PCM_BYTES_PER_SEC as f64).max(1.0);
            let request = cleanup_request(chunks, payload, duration_sec, true, None, &cancel);
            let clean = clean_with(
                request,
                &wav,
                dir.path(),
                &sink,
                "test",
                "test",
                |_| async { Ok(false) },
                |_, _, _| async { Err("not reached".to_string()) },
            )
            .await
            .unwrap();
            let transcript = clean.render();
            let collapsed = log
                .messages
                .lock()
                .unwrap()
                .iter()
                .filter(|m| m.starts_with("Collapsed "))
                .count();
            outputs.push((
                format_webvtt(&transcript.segments).unwrap(),
                plain_text_from_segments_with_stamps(&transcript.segments, TXT_PARAGRAPH_STAMP_MS),
                collapsed,
            ));
        }
        assert_eq!(outputs[0], outputs[1]);
        assert_eq!(outputs[1].2, 1);
        assert!(outputs[1].0.contains("[unrecoverable "));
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

    /// One WebVTT chunk holding [`card57_loop`], over the length of `wav`.
    fn card57_request<'a>(wav: &Path, cancel: &'a CancellationToken) -> CleanupRequest<'a> {
        let payload = pcm_payload_bytes(wav).unwrap();
        let duration_sec = (payload as f64 / PCM_BYTES_PER_SEC as f64).max(1.0);
        cleanup_request(
            vec![DecodedChunk {
                start_ms: 0,
                duration_ms: secs_to_ms(duration_sec),
                body: ChunkBody::Timed(card57_loop()),
                samples: Vec::new(),
            }],
            payload,
            duration_sec,
            true,
            None,
            cancel,
        )
    }

    #[tokio::test]
    async fn card57_retry_cancel_is_not_success() {
        let sink: SinkHandle = Arc::new(TestSink);
        let cancel = CancellationToken::new();
        let result = finish_whisper_decode(card57_loop(), vec![], true, true, &cancel, &sink, "test", None, || async {
            Err(JOB_CANCELLED_MSG.to_string())
        }).await;
        assert_eq!(result.unwrap_err(), JOB_CANCELLED_MSG);
    }

    #[tokio::test]
    async fn card57_empty_retry_does_not_replace_first_result() {
        let sink: SinkHandle = Arc::new(TestSink);
        let cancel = CancellationToken::new();
        let original = card57_loop();
        // The decoder hands back the raw first result; cleanup collapses it later.
        let expected = original.clone();
        let (actual, _, selected_retry) = finish_whisper_decode(original, vec![], true, true, &cancel, &sink, "test", None, || async {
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
        // A rejected retry keeps the raw first result; cleanup collapses it later.
        let fallback = original.clone();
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
            original.clone(), vec![], true, true, &cancel, &sink, "test", None,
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
                original.clone(), vec![sample.clone()], true, true, &cancel, &sink, "test", None,
                || async { Ok(Some((candidate, vec![]))) },
            ).await.unwrap();
            assert_eq!(actual, fallback);
            assert_eq!(actual_samples, vec![sample.clone()]);
            assert!(!selected_retry);
        }
    }

    /// Cues of `words` made-up words from `from`, one cue of five words per 2 s from `at_ms`.
    fn card225_cues(at_ms: u64, from: u32, words: u32) -> Vec<TimedSegment> {
        let all: Vec<String> = (from..from + words).map(|n| format!("word{n}")).collect();
        all.chunks(5)
            .zip(0..)
            .map(|(cue, i)| TimedSegment {
                start_ms: at_ms + i * 2_000,
                end_ms: at_ms + i * 2_000 + 2_000,
                text: cue.join(" "),
                speaker: None,
            })
            .collect()
    }

    fn card225_transcript(parts: &[(u64, u32, u32)]) -> TimedTranscript {
        TimedTranscript::from_segments(
            parts
                .iter()
                .flat_map(|&(at_ms, from, words)| card225_cues(at_ms, from, words))
                .collect(),
        )
    }

    /// Whether `retry` replaced `first`, and whether a retry was run at all.
    async fn card225_decode(first: &TimedTranscript, retry: &TimedTranscript) -> (bool, bool) {
        let sink: SinkHandle = Arc::new(TestSink);
        let cancel = CancellationToken::new();
        let mut ran = false;
        let (actual, _, selected) = finish_whisper_decode(
            first.clone(), vec![], true, true, &cancel, &sink, "test", Some(0),
            || {
                ran = true;
                async { Ok(Some((retry.clone(), vec![]))) }
            },
        ).await.unwrap();
        assert_eq!(&actual, if selected { retry } else { first });
        (selected, ran)
    }

    /// Made-up words `word{n}` for each range, cued as [`card225_cues`] does.
    fn card225_said(parts: &[std::ops::Range<u32>]) -> Vec<String> {
        parts.iter().cloned().flatten().map(|n| format!("word{n}")).collect()
    }

    fn card225_spoken(words: &[String]) -> TimedTranscript {
        TimedTranscript::from_segments(
            words
                .chunks(5)
                .zip(0..)
                .map(|(cue, i)| TimedSegment {
                    start_ms: i * 2_000,
                    end_ms: i * 2_000 + 2_000,
                    text: cue.join(" "),
                    speaker: None,
                })
                .collect(),
        )
    }

    /// Card 225, review example A: seven dropped sentences of nine words are
    /// under a tenth of a long chunk and are still too much.
    #[tokio::test]
    async fn card225_many_short_sentences_lost_are_not_taken() {
        let first = card225_spoken(&card225_said(&[0..120, 100..120, 120..700]));
        let kept = card225_said(&[0..120, 900..920, 120..700]);
        assert_eq!(card225_decode(&first, &card225_spoken(&kept)).await, (true, true));
        let dropped = card225_said(&[
            0..120, 900..920, 120..200, 209..270, 279..340, 349..410, 419..480, 489..550,
            559..620, 629..700,
        ]);
        assert_eq!(card225_decode(&first, &card225_spoken(&dropped)).await, (false, true));
    }

    /// Card 225, review example B: a refrain sung six times, and a sentence said
    /// twice, that a retry writes once. Nothing else was there, so they stay.
    #[tokio::test]
    async fn card225_a_repeat_with_no_speech_found_instead_is_kept() {
        let refrain: Vec<String> = "we will not go down tonight"
            .split(' ')
            .map(str::to_string)
            .collect();
        let sung = |times: usize| {
            let mut words = card225_said(&[0..100]);
            words.extend(refrain.iter().cycle().take(refrain.len() * times).cloned());
            words.extend(card225_said(&[200..300]));
            card225_spoken(&words)
        };
        assert_eq!(card225_decode(&sung(6), &sung(1)).await, (false, true));
        let twice = card225_spoken(&card225_said(&[0..100, 100..120, 100..120, 200..300]));
        let once = card225_spoken(&card225_said(&[0..100, 100..120, 200..300]));
        assert_eq!(card225_decode(&twice, &once).await, (false, true));
    }

    /// Card 225, review example C: a passage of 29 words is lost, though common
    /// word groups inside it are heard elsewhere within a minute.
    #[tokio::test]
    async fn card225_a_lost_passage_with_common_words_is_not_taken() {
        let common = |words: &mut Vec<String>, at: usize, group: &str| {
            words.splice(at..at + 3, group.split(' ').map(str::to_string));
        };
        let mut before = card225_said(&[0..200]);
        common(&mut before, 150, "one of the");
        common(&mut before, 160, "i do not");
        let mut passage = card225_said(&[500..529]);
        common(&mut passage, 8, "one of the");
        common(&mut passage, 18, "i do not");
        let after = card225_said(&[200..400]);
        let first = [&before[..70], &before[50..70], &before[70..], &passage, &after].concat();
        let retry = [&before[..70], &card225_said(&[900..920]), &before[70..], &after].concat();
        assert_eq!(
            card225_decode(&card225_spoken(&first), &card225_spoken(&retry)).await,
            (false, true)
        );
    }

    /// Card 225, review example D: a retry that also adds 200 words is not taken.
    #[tokio::test]
    async fn card225_a_retry_that_adds_much_is_not_taken() {
        let first = card225_spoken(&card225_said(&[0..70, 50..70, 70..300]));
        let retry = card225_spoken(&card225_said(&[0..70, 900..920, 70..300, 1000..1200]));
        assert_eq!(card225_decode(&first, &retry).await, (false, true));
    }

    #[tokio::test]
    async fn card225_speech_found_far_from_the_repeat_does_not_count() {
        let first = card225_spoken(&card225_said(&[0..70, 50..70, 70..600]));
        let retry = card225_spoken(&card225_said(&[0..70, 70..500, 900..920, 500..600]));
        assert_eq!(card225_decode(&first, &retry).await, (false, true));
    }

    /// What the job log gets from one decode of `first` retried as `retry`.
    async fn card225_log(first: &TimedTranscript, retry: &TimedTranscript, vad: bool) -> Vec<String> {
        let messages = Arc::new(Messages::default());
        let sink: SinkHandle = messages.clone();
        let cancel = CancellationToken::new();
        finish_whisper_decode(
            first.clone(), vec![], true, vad, &cancel, &sink, "test", Some(60_000),
            || async { Ok(Some((retry.clone(), vec![]))) },
        ).await.unwrap();
        let lines = messages.0.lock().unwrap().clone();
        lines
    }

    #[tokio::test]
    async fn card225_the_log_of_a_repeat_has_times_and_counts_but_no_words() {
        let first = card225_spoken(&card225_said(&[0..30, 100..120, 100..120, 200..230]));
        let retry = card225_spoken(&card225_said(&[0..30, 100..120, 300..320, 200..230]));
        let lines = card225_log(&first, &retry, true).await;
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[1].starts_with("Decoded the whole piece again"), "{lines:?}");
        assert!(lines[1].ends_with("Words: 100 before, 100 now"), "{lines:?}");
        assert!(!lines.iter().any(|l| l.contains("word1") || l.contains("loop")), "{lines:?}");
    }

    #[tokio::test]
    async fn card225_no_vad_no_retry_for_a_repeat() {
        let first = card225_spoken(&card225_said(&[0..30, 100..120, 100..120, 200..230]));
        assert!(card225_log(&first, &first, false).await.is_empty());
    }

    /// Text written without spaces gives no word counts to judge by.
    #[tokio::test]
    async fn card225_text_without_spaces_starts_no_repeat_retry() {
        let mut words = card225_said(&[0..30, 100..120, 100..120, 200..230]);
        words.push("\u{4f1a}\u{8bae}".into());
        let first = card225_spoken(&words);
        assert_eq!(card225_decode(&first, &first).await, (false, false));
    }

    #[tokio::test]
    async fn card225_a_repeat_left_by_a_loop_retry_is_logged() {
        let retry = card225_spoken(&card225_said(&[100..120, 100..120]));
        let mut first = retry.clone();
        first.segments.extend((0..9).map(|i| TimedSegment {
            start_ms: 20_000 + i * 1_000,
            end_ms: 21_000 + i * 1_000,
            text: "loop phrase".into(),
            speaker: None,
        }));
        let mut retried = retry.clone();
        retried.segments.extend([TimedSegment {
            start_ms: 20_000,
            end_ms: 29_000,
            text: "loop phrase".into(),
            speaker: None,
        }]);
        let lines = card225_log(&TimedTranscript::from_segments(first.segments),
            &TimedTranscript::from_segments(retried.segments), true).await;
        assert!(lines.iter().any(|l| l.starts_with("The new text of this piece has")), "{lines:?}");
    }

    /// Card 225: a block of 20 words comes twice where 20 other words were said.
    #[tokio::test]
    async fn card225_retry_replaces_a_block_said_twice() {
        let first = card225_transcript(&[(0, 0, 30), (12_000, 100, 20), (20_000, 100, 20), (28_000, 200, 30)]);
        let retry = card225_transcript(&[(0, 0, 30), (12_000, 100, 20), (20_000, 300, 20), (28_000, 200, 30)]);
        assert_eq!(card225_decode(&first, &retry).await, (true, true));
    }

    #[tokio::test]
    async fn card225_speech_said_twice_is_kept() {
        let first = card225_transcript(&[(0, 0, 30), (12_000, 100, 20), (20_000, 100, 20), (28_000, 200, 30)]);
        // The retry hears both sayings; in three, one of them fewer is still two.
        assert_eq!(card225_decode(&first, &first).await, (false, true));
        let thrice = card225_transcript(&[(0, 100, 20), (8_000, 100, 20), (16_000, 100, 20)]);
        let twice = card225_transcript(&[(0, 100, 20), (8_000, 100, 20)]);
        assert_eq!(card225_decode(&thrice, &twice).await, (false, true));
    }

    #[tokio::test]
    async fn card225_retry_that_loses_speech_is_not_taken() {
        let first = card225_transcript(&[(0, 0, 60), (24_000, 100, 20), (32_000, 100, 20), (40_000, 200, 60)]);
        // One passage of ten words is gone.
        let passage = card225_transcript(&[(0, 0, 60), (24_000, 100, 20), (40_000, 200, 25), (52_000, 235, 25)]);
        assert_eq!(card225_decode(&first, &passage).await, (false, true));
        // Short pieces gone all over: more than a tenth.
        let pieces = card225_transcript(&[(0, 0, 25), (12_000, 30, 25), (24_000, 100, 20), (40_000, 200, 25), (52_000, 230, 25)]);
        assert_eq!(card225_decode(&first, &pieces).await, (false, true));
    }

    #[tokio::test]
    async fn card225_short_or_far_apart_repeats_start_no_retry() {
        let short = card225_transcript(&[(0, 100, 14), (10_000, 100, 14), (20_000, 200, 30)]);
        let far = card225_transcript(&[(0, 100, 20), (10_000, 200, 30), (61_000, 100, 20)]);
        for first in [short, far] {
            assert_eq!(card225_decode(&first, &first).await, (false, false));
        }
    }

    /// Card 14 (L1): the decoder never writes markers, so a retry whose speech
    /// reads like one is speech and may replace the looped first pass.
    #[tokio::test]
    async fn retry_with_speech_that_reads_like_a_marker_is_accepted() {
        let sink: SinkHandle = Arc::new(TestSink);
        let cancel = CancellationToken::new();
        let original = card57_loop();
        let mut retry = original.clone();
        retry.segments.splice(1..9, [TimedSegment {
            start_ms: 1_000,
            end_ms: 9_000,
            text: crate::timed_transcript::lost_loop_marker(1_000, 9_000),
            speaker: None,
        }]);
        let retry = TimedTranscript::from_segments(retry.segments);
        let (actual, _, selected_retry) = finish_whisper_decode(
            original, vec![], true, true, &cancel, &sink, "test", None,
            || async { Ok(Some((retry.clone(), vec![]))) },
        ).await.unwrap();
        assert!(selected_retry);
        assert_eq!(actual, retry);
    }

    #[tokio::test]
    async fn card57_retry_success_after_stop_is_cancelled() {
        let sink: SinkHandle = Arc::new(TestSink);
        let cancel = CancellationToken::new();
        let result = finish_whisper_decode(
            card57_loop(), vec![], true, true, &cancel, &sink, "test", None,
            || async {
                cancel.cancel();
                Ok(Some((card57_loop(), vec![])))
            },
        ).await;
        assert_eq!(result.unwrap_err(), JOB_CANCELLED_MSG);
    }

    /// Adapter half of the card 57 case (the policy half is in `transcript_cleanup`):
    /// whisper-cli reporting a stop on the last clip is a stop, not a failed attempt.
    #[tokio::test]
    async fn card57_adapter_maps_a_stopped_clip_decode_to_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("input.wav");
        std::fs::write(&wav, vec![0u8; 320_100]).unwrap();
        let cancel = CancellationToken::new();
        let sink: SinkHandle = Arc::new(TestSink);
        let mut attempts = 0;
        let result = clean_with(
            card57_request(&wav, &cancel), &wav, dir.path(), &sink, "test", "test",
            |_| async { Ok(true) },
            |_, _, _| {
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
        let result = clean_with(
            card57_request(&wav, &cancel), &wav, dir.path(), &sink, "test", "test",
            |_| async { Ok(true) },
            |_, _, _| async {
                cancel.cancel();
                Ok((card57_loop(), vec![]))
            },
        ).await;
        assert_eq!(result.unwrap_err(), JOB_CANCELLED_MSG);
        assert_eq!(std::fs::read(&checkpoint).unwrap(), b"existing checkpoint");
    }

    #[test]
    fn retry_args_have_single_new_of_and_keep_other_args_in_order() {
        let args: Vec<String> = ["-m", "model.bin", "-f", "a.wav", "-of", "old_base", "-l", "en", "-otxt"]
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
            ["-m", "model.bin", "-f", "a.wav", "-l", "en", "-otxt", "-tp", "0.20", "-mc", "0"]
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

    /// Real lines of whisper-cli 1.9.6 with VAD and `--print-progress`.
    #[test]
    fn only_the_progress_lines_of_whisper_are_progress() {
        let pct = parse_whisper_progress_pct;
        assert_eq!(pct("whisper_print_progress_callback: progress =   5%\r\n"), Some(5));
        assert_eq!(pct("whisper_print_progress_callback: progress = 102%"), Some(100));
        assert_eq!(
            pct("whisper_vad: Reduced audio from 4800000 to 3907039 samples (18.6% reduction)"),
            None
        );
        assert_eq!(pct("no percent here"), None);
    }

    /// Ten chunks with an overlap, one of them decoded twice.
    #[test]
    fn the_progress_of_a_track_only_goes_up_and_does_not_flood_the_log() {
        let track = TrackProgress::new(2_400_000);
        let mut shown = Vec::new();
        for start in [0, 1, 1, 2, 3, 4, 5, 6, 7, 8, 9u64].map(|i| i * 255_000) {
            let piece = track.piece(start, 300_000.min(2_400_000 - start));
            shown.extend((0..=100).step_by(5).filter_map(|pct| piece.step(pct)));
        }
        assert!(shown.is_sorted_by(|a, b| a < b), "{shown:?}");
        assert!((10..=20).contains(&shown.len()), "{shown:?}");
        assert!(shown.last().is_some_and(|last| (95..100).contains(last)), "{shown:?}");
        // One pass over a short file.
        let piece = TrackProgress::new(60_000).piece(0, 60_000);
        assert_eq!([0, 30, 31, 100].map(|pct| piece.step(pct)), [None, Some(30), None, Some(99)]);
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

    /// Card 167: whisper-cli gives some tokens no length (from == to). Their
    /// words belong to the cue text, as they do to the .txt file.
    #[test]
    fn a_token_of_no_length_stays_in_the_cue_text() {
        let json = r#"{"transcription":[{
            "offsets": {"from": 0, "to": 2000},
            "text": " Hello a brave world",
            "tokens": [
                {"text": " Hello", "offsets": {"from": 0, "to": 400}},
                {"text": " a", "offsets": {"from": 500, "to": 500}},
                {"text": " brave", "offsets": {"from": 500, "to": 900}},
                {"text": " wor", "offsets": {"from": 1000, "to": 1000}},
                {"text": "ld", "offsets": {"from": 1000, "to": 1400}}
            ]}]}"#;
        for label in [false, true] {
            let timed = parse_whisper_json(json, label).unwrap();
            let words: Vec<String> = timed
                .segments
                .iter()
                .flat_map(|s| {
                    crate::timed_transcript::extract_voice_speaker(&s.text)
                        .1
                        .split_whitespace()
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .collect();
            assert_eq!(words, ["Hello", "a", "brave", "world"], "label={label}");
            assert!(timed.segments.iter().all(|s| s.end_ms > s.start_ms));
            let starts: Vec<u64> = timed.segments.iter().map(|s| s.start_ms).collect();
            assert!(starts.windows(2).all(|w| w[0] <= w[1]));
        }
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

    // Card 145: the record's words come from the decode whose text is kept.
    async fn words_after_an_anti_loop_retry(retry_keeps_the_text: bool) -> Vec<(u64, u64, String)> {
        fn decode(split: u64, tail: &str) -> TimedTranscript {
            // Once a segment has tokens, only tokens give segments their text.
            let again: String = (0..if tail == "again and again." { 10 } else { 1 })
                .map(|i| {
                    let from = 2_000 + i * 500;
                    let to = from + 500;
                    format!(
                        r#",{{"offsets":{{"from":{from},"to":{to}}},"text":" {tail}","tokens":[
                            {{"text":" {tail}","offsets":{{"from":{from},"to":{to}}}}}]}}"#
                    )
                })
                .collect();
            let start = format!(
                r#"{{"offsets":{{"from":0,"to":1000}},"text":" Start here.","tokens":[
                    {{"text":" Start","offsets":{{"from":0,"to":{split}}}}},
                    {{"text":" here.","offsets":{{"from":{split},"to":1000}}}}]}}"#
            );
            parse_whisper_json(&format!(r#"{{"transcription":[{start}{again}]}}"#), false).unwrap()
        }
        let cancel = CancellationToken::new();
        let sink = quiet_sink();
        let ((transcript, _, _), log) = crate::word_log::capture(async {
            let first = decode(400, "again and again.");
            finish_whisper_decode(first, Vec::new(), true, true, &cancel, &sink, "job", None, || async {
                let tail = if retry_keeps_the_text { "then real words." } else { "again and again." };
                Ok(Some((decode(600, tail), Vec::new())))
            })
            .await
            .unwrap()
        })
        .await;
        let cues = crate::transcript_cleanup::RecordCues::all_speech(&transcript.segments[..1]);
        log.words_for(&cues).remove(0)
    }

    #[tokio::test]
    async fn a_selected_retry_gives_its_words_and_a_rejected_one_does_not() {
        let at = |words: &[(u64, u64, String)]| words.first().map(|w| w.1);
        assert_eq!(at(&words_after_an_anti_loop_retry(true).await), Some(600));
        assert_eq!(at(&words_after_an_anti_loop_retry(false).await), Some(400));
    }

    struct Quiet;
    impl crate::progress::ProgressSink for Quiet {
        fn emit(&self, _: crate::progress::JobEvent) {}
    }

    fn quiet_sink() -> SinkHandle {
        std::sync::Arc::new(Quiet)
    }
}
