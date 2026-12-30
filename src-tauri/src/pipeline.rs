use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::deps;
use crate::net_pacing::{extract_host, HostGate, PacingConfig, PacingOutcome};
use crate::output_names::{self, MediaPlan};
use crate::process_kill;
use crate::progress::{
    emit_result_file, JobEvent, PipelineLogEvent, QueueJobProgressEvent, ResultFileKind, SinkHandle,
};
use crate::settings::DownloadedAudioFormat;
use crate::timed_transcript::AudioShortfall;
use crate::yt_dlp_args::{YtDlpArgs, YtDlpConfigFiles};
use crate::yt_dlp_error::{self, DownloadFailureKind};
use crate::yt_dlp_progress::{self, YtDlpEvent};

pub const JOB_CANCELLED_MSG: &str = "Job cancelled";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrepareAudioResult {
    /// One or more normalized 16 kHz mono WAV paths (playlist → multiple).
    pub wav_paths: Vec<String>,
    pub summary: String,
    /// Pre-normalization media files, index-aligned with `wav_paths`.
    /// URL jobs: files inside the temp work dir (yt-dlp output).
    /// Local files: the caller-supplied source path itself.
    /// Not serialized to JS — kept as strings for the Tauri command shape.
    #[serde(skip_serializing)]
    pub source_media_files: Vec<PathBuf>,
    /// True when URL inputs were already extracted to audio by yt-dlp (`-x`).
    /// False for local files and for URL fallback downloads that kept the raw media.
    #[serde(skip_serializing)]
    pub source_media_files_are_audio: bool,
    /// A raw best-audio retry may have no video, regardless of its container extension.
    #[serde(skip_serializing)]
    pub source_media_files_may_be_audio_only: bool,
    #[serde(skip_serializing)]
    pub kept_video: Option<PathBuf>,
    /// Index-aligned with `wav_paths`: how much sound a track lacks.
    #[serde(skip_serializing)]
    pub audio_shortfalls: Vec<Option<AudioShortfall>>,
}

/// Heartbeat-based watchdog for yt-dlp: kill the child if no stderr line arrives
/// for this duration. Replaces the previous 900s wall-clock timeout, which made
/// any non-trivial playlist (~12+ items) impossible to download.
const YT_DLP_HEARTBEAT: Duration = Duration::from_secs(120);
const FFMPEG_TIMEOUT: Duration = Duration::from_secs(600);
pub(crate) const STDERR_TAIL: usize = 1800;

pub fn is_http_url(s: &str) -> bool {
    let t = s.trim();
    t.starts_with("http://") || t.starts_with("https://")
}

/// Append `--js-runtimes …` when non-empty (YouTube EJS; see yt-dlp wiki).
fn push_yt_dlp_js_runtimes(args: &mut Vec<String>, js_runtimes: Option<&str>) {
    let Some(raw) = crate::components::js_runtimes_arg(js_runtimes) else {
        return;
    };
    args.push("--js-runtimes".into());
    args.push(raw);
}

/// Append `--cookies-from-browser <browser>` when provided.
fn push_yt_dlp_cookies(args: &mut Vec<String>, browser: Option<&str>) {
    let Some(b) = browser.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    args.push("--cookies-from-browser".into());
    args.push(b.to_string());
}

/// Chromium cookie DB lock / app-bound encryption on Windows (yt-dlp #7271 / #10927).
/// Delegates to `yt_dlp_error` to avoid code duplication.
pub(crate) fn yt_dlp_cookie_db_failure(stderr: &[u8]) -> bool {
    yt_dlp_error::yt_dlp_cookie_db_failure(stderr)
}

pub(crate) fn format_yt_dlp_fail(exit: i32, stderr: &[u8]) -> String {
    let detail = yt_dlp_fail_detail(stderr);
    let kind = yt_dlp_error::classify(stderr);
    let label = kind.label();
    let mut msg = format!("yt-dlp failed (exit {exit}) [{label}]: {detail}");
    match kind {
        DownloadFailureKind::CookieStore => {
            msg.push_str(
                "\n\nChrome/Edge/Brave cookies often fail on Windows (locked DB or \
app-bound encryption). In Preferences → Tools set cookies to Firefox \
(log into YouTube there) or Disabled, then retry.",
            );
        }
        DownloadFailureKind::ExtractorStale => {
            msg.push_str("\n\nyt-dlp is outdated — update it in Preferences → Tools.");
        }
        DownloadFailureKind::IpBlocked => {
            msg.push_str(
                "\n\nThis IP is blocked for this post (bulk download / bot detection). \
Further retries will not help. Stop the queue for several hours, raise Download min \
interval (e.g. 15–30s), update yt-dlp, or try later via VPN / another network.",
            );
        }
        DownloadFailureKind::RateLimited => {
            msg.push_str(
                "\n\nRate limited by the site. Waiting between retries; if this keeps \
happening, raise Download min interval or pause the queue.",
            );
        }
        DownloadFailureKind::BotCheck => {
            msg.push_str("\n\n");
            msg.push_str(yt_dlp_error::BOT_CHECK_HINT);
        }
        _ => {}
    }
    msg
}

/// Prefer real `ERROR:` / `HTTP Error` lines over the trailing "yt-dlp version
/// older than 90 days" WARNING that often lands at the end of stderr and used
/// to become the only visible failure text.
fn yt_dlp_fail_detail(stderr: &[u8]) -> String {
    let full = String::from_utf8_lossy(stderr);
    let mut errors: Vec<&str> = Vec::new();
    for line in full.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let lower = t.to_ascii_lowercase();
        if lower.starts_with("error:")
            || lower.contains("http error ")
            || lower.contains("unable to extract")
            || lower.contains("unsupported url")
            || lower.contains("ip address is blocked")
            || lower.contains("blocked from accessing")
        {
            errors.push(t);
        }
    }
    if !errors.is_empty() {
        let joined = errors.join(" | ");
        return tail_with_ellipsis(joined.trim(), STDERR_TAIL);
    }
    tail_stderr(stderr)
}

/// yt-dlp format when `-x` postprocessing fails: best audio stream, else best single file.
const YT_DLP_RETRY_BEST_AUDIO_FORMAT: &str = "ba/b";
/// Last resort for DASH sources: merge best video + best audio.
const YT_DLP_RETRY_MERGE_FORMAT: &str = "bv*+ba/b";
/// TikTok HEVC (bytevc1) downloads often mux without a playable audio track; prefer H.264 + AAC.
pub(crate) const YT_DLP_TIKTOK_H264_FORMAT: &str =
    "b[vcodec^=avc1][acodec!=none]/b[vcodec^=h264][acodec!=none]/download/b";

pub(crate) fn is_tiktok_url(url: &str) -> bool {
    let trimmed = url.trim();
    let absolute = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    reqwest::Url::parse(&absolute).is_ok_and(|parsed| {
        parsed
            .host_str()
            .is_some_and(|host| host == "tiktok.com" || host.ends_with(".tiktok.com"))
    })
}

pub(crate) fn build_yt_dlp_download_args(
    source: &str,
    template: &str,
    js: Option<&str>,
    cookies: Option<&str>,
    extract_audio: bool,
    audio_format_for_yt_dlp: Option<DownloadedAudioFormat>,
    format_selector: Option<&str>,
    merge_output_format: Option<&str>,
    config_files: YtDlpConfigFiles,
) -> YtDlpArgs {
    let mut args: Vec<String> = Vec::new();
    push_yt_dlp_js_runtimes(&mut args, js);
    push_yt_dlp_cookies(&mut args, cookies);
    args.extend([
        "--newline".into(),
        "--encoding".into(),
        "utf-8".into(),
        "--no-mtime".into(),
    ]);
    if extract_audio {
        args.push("-x".into());
        if let Some(fmt) = audio_format_for_yt_dlp.and_then(|f| f.yt_dlp_arg()) {
            args.push("--audio-format".into());
            args.push(fmt.into());
            args.push("--audio-quality".into());
            args.push("0".into());
        }
    } else if let Some(fmt) = format_selector {
        args.push("-f".into());
        args.push(fmt.into());
        if let Some(merge) = merge_output_format {
            args.push("--merge-output-format".into());
            args.push(merge.into());
        }
    }
    args.push("-o".into());
    args.push(template.to_string());
    YtDlpArgs::for_source(args, config_files, source)
}

/// The best audio-only stream; without one the smallest that has sound (`ba/b`
/// would take the biggest video).
const YT_DLP_RECORD_AUDIO_FORMAT: &str = "ba/wa*/w";

/// Arguments of the request for the sound of a link whose text came from site
/// subtitles (card 150): one video, no postprocessing.
pub(crate) fn build_yt_dlp_record_audio_args(
    url: &str,
    template: &str,
    js: Option<&str>,
    cookies: Option<&str>,
    config_files: YtDlpConfigFiles,
) -> YtDlpArgs {
    let mut args: Vec<String> = Vec::new();
    push_yt_dlp_js_runtimes(&mut args, js);
    push_yt_dlp_cookies(&mut args, cookies);
    args.extend(
        [
            "--newline",
            "--encoding",
            "utf-8",
            "--no-mtime",
            "--no-playlist",
            "-f",
            YT_DLP_RECORD_AUDIO_FORMAT,
            "-o",
            template,
        ]
        .map(String::from),
    );
    YtDlpArgs::for_source(args, config_files, url)
}

/// Arguments of the "save video" request. `dest` is the `-o` value.
pub(crate) fn build_yt_dlp_video_args(
    url: &str,
    dest: &str,
    format: &str,
    js: Option<&str>,
    cookies: Option<&str>,
    config_files: YtDlpConfigFiles,
) -> YtDlpArgs {
    let mut args: Vec<String> = Vec::new();
    push_yt_dlp_js_runtimes(&mut args, js);
    push_yt_dlp_cookies(&mut args, cookies);
    args.extend([
        "--newline".into(),
        "--encoding".into(),
        "utf-8".into(),
        "--windows-filenames".into(),
        "-f".into(),
        format.into(),
        "--merge-output-format".into(),
        "mp4".into(),
        "-o".into(),
        dest.to_string(),
    ]);
    YtDlpArgs::for_source(args, config_files, url.trim())
}

fn yt_dlp_extract_audio_probe_failed(stderr: &[u8]) -> bool {
    String::from_utf8_lossy(stderr)
        .to_lowercase()
        .contains("unable to obtain file audio codec with ffprobe")
}

/// Arguments for ffmpeg: 16 kHz mono PCM WAV (Whisper-friendly).
pub fn build_ffmpeg_normalize_args(input: &Path, output_wav: &Path) -> Vec<String> {
    vec![
        "-y".to_string(),
        "-i".to_string(),
        input.to_string_lossy().into_owned(),
        "-vn".to_string(),
        "-map".to_string(),
        "0:a:0".to_string(),
        "-ar".to_string(),
        "16000".to_string(),
        "-ac".to_string(),
        "1".to_string(),
        "-c:a".to_string(),
        "pcm_s16le".to_string(),
        "-f".to_string(),
        "wav".to_string(),
        output_wav.to_string_lossy().into_owned(),
    ]
}

const FFPROBE_TIMEOUT: Duration = Duration::from_secs(30);

fn resolve_ffprobe_near_ffmpeg(ffmpeg: &Path) -> Option<PathBuf> {
    let parent = ffmpeg.parent()?;
    let name = if cfg!(windows) {
        "ffprobe.exe"
    } else {
        "ffprobe"
    };
    let probe = parent.join(name);
    if probe.is_file() {
        Some(probe)
    } else {
        None
    }
}

fn resolve_ffprobe(ffmpeg: &Path, ffmpeg_override: Option<&str>) -> Option<PathBuf> {
    resolve_ffprobe_near_ffmpeg(ffmpeg)
        .or_else(|| deps::resolve_tool_path(ffmpeg_override, "ffprobe"))
}

fn clear_work_dir_media_files(dir: &Path) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| format!("read_dir: {e}"))? {
        let path = entry.map_err(|e| format!("read_dir entry: {e}"))?.path();
        if path.is_file() {
            fs::remove_file(&path).map_err(|e| format!("remove {}: {e}", path.display()))?;
        }
    }
    Ok(())
}

async fn media_has_audio_stream(
    ffprobe: &Path,
    input: &Path,
    cancel: &CancellationToken,
) -> Result<bool, String> {
    let args = vec![
        "-v".into(),
        "error".into(),
        "-select_streams".into(),
        "a:0".into(),
        "-show_entries".into(),
        "stream=codec_type".into(),
        "-of".into(),
        "default=nw=1:nk=1".into(),
        input.to_string_lossy().into_owned(),
    ];
    let out = run_cmd(ffprobe, &args, FFPROBE_TIMEOUT, cancel).await?;
    if !out.status.success() {
        return Ok(false);
    }
    Ok(!String::from_utf8_lossy(&out.stdout).trim().is_empty())
}

async fn ffmpeg_stderr_shows_audio_stream(
    ffmpeg: &Path,
    input: &Path,
    cancel: &CancellationToken,
) -> Result<bool, String> {
    let args = vec![
        "-hide_banner".into(),
        "-i".into(),
        input.to_string_lossy().into_owned(),
    ];
    let out = run_cmd(ffmpeg, &args, FFPROBE_TIMEOUT, cancel).await?;
    Ok(ffmpeg_stderr_indicates_audio(&String::from_utf8_lossy(&out.stderr)))
}

fn ffmpeg_stderr_indicates_audio(stderr: &str) -> bool {
    stderr
        .lines()
        .any(|line| line.contains("Stream #") && line.contains("Audio:"))
}

async fn media_file_has_audio(
    ffmpeg: &Path,
    ffmpeg_override: Option<&str>,
    input: &Path,
    cancel: &CancellationToken,
) -> Result<bool, String> {
    if let Some(ffprobe) = resolve_ffprobe(ffmpeg, ffmpeg_override) {
        if media_has_audio_stream(&ffprobe, input, cancel).await? {
            return Ok(true);
        }
    }
    ffmpeg_stderr_shows_audio_stream(ffmpeg, input, cancel).await
}

async fn any_media_lacks_audio(
    ffmpeg: &Path,
    ffmpeg_override: Option<&str>,
    files: &[PathBuf],
    cancel: &CancellationToken,
) -> Result<bool, String> {
    for path in files {
        if !media_file_has_audio(ffmpeg, ffmpeg_override, path, cancel).await? {
            return Ok(true);
        }
    }
    Ok(false)
}

async fn download_yt_dlp_with_args(
    yt_dlp: &Path,
    args: &YtDlpArgs,
    cancel: &CancellationToken,
    maybe_log: Option<(&SinkHandle, &str)>,
    log_label: &str,
    source_url: &str,
    gate: Option<&HostGate>,
    pacing: Option<&PacingConfig>,
) -> Result<std::process::Output, String> {
    run_yt_dlp_maybe_paced(
        gate,
        pacing,
        source_url,
        yt_dlp,
        args,
        YT_DLP_HEARTBEAT,
        cancel,
        maybe_log,
        log_label,
    )
    .await
}

async fn retry_yt_dlp_merged_video_audio(
    source: &str,
    template: &str,
    js: Option<&str>,
    cookies: Option<&str>,
    config_files: YtDlpConfigFiles,
    work_dir: &Path,
    maybe_log: Option<(&SinkHandle, &str)>,
    tools: &dyn RemoteMediaTools,
) -> Result<std::process::Output, String> {
    if let Some((sink, jid)) = maybe_log.as_ref() {
        emit_pipeline_text(
            sink,
            jid,
            "yt-dlp",
            "Downloaded file has no audio track; retrying merged video+audio (bv*+ba/b).",
        );
    }
    clear_work_dir_media_files(work_dir)?;
    let merge_args = build_yt_dlp_download_args(
        source,
        template,
        js,
        cookies,
        false,
        None,
        Some(YT_DLP_RETRY_MERGE_FORMAT),
        Some("mp4"),
        config_files,
    );
    tools.download(&merge_args).await
}

async fn retry_yt_dlp_tiktok_h264(
    source: &str,
    template: &str,
    js: Option<&str>,
    cookies: Option<&str>,
    config_files: YtDlpConfigFiles,
    work_dir: &Path,
    maybe_log: Option<(&SinkHandle, &str)>,
    tools: &dyn RemoteMediaTools,
) -> Result<std::process::Output, String> {
    if let Some((sink, jid)) = maybe_log.as_ref() {
        emit_pipeline_text(
            sink,
            jid,
            "yt-dlp",
            "TikTok HEVC stream had no audio; retrying with H.264 + AAC format.",
        );
    }
    clear_work_dir_media_files(work_dir)?;
    let args = build_yt_dlp_download_args(
        source,
        template,
        js,
        cookies,
        false,
        None,
        Some(YT_DLP_TIKTOK_H264_FORMAT),
        None,
        config_files,
    );
    tools.download(&args).await
}

pub fn tail_stderr(data: &[u8]) -> String {
    let s = String::from_utf8_lossy(data);
    tail_with_ellipsis(s.trim(), STDERR_TAIL)
}

/// Take the last `max_bytes` bytes of `s` *without* slicing through a UTF-8
/// char (which would `panic!` on `&str` indexing). Walks forward from the
/// naive cut to the next char boundary; prepends `…` when truncation happens.
/// Long ffmpeg --help output mixed with localized `built with`/`configuration`
/// lines reliably hits this once stderr crosses the threshold.
fn tail_with_ellipsis(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut start = s.len() - max_bytes;
    while start < s.len() && !s.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &s[start..])
}

pub(crate) fn emit_pipeline_log(sink: &SinkHandle, job_id: &str, label: &str, stderr: &[u8]) {
    let message = tail_stderr(stderr);
    if message.is_empty() {
        return;
    }
    sink.emit(JobEvent::PipelineLog(PipelineLogEvent {
        job_id: job_id.to_string(),
        label: label.to_string(),
        message,
    }));
}

pub(crate) fn emit_pipeline_text(sink: &SinkHandle, job_id: &str, label: &str, text: &str) {
    let t = text.trim();
    if t.is_empty() {
        return;
    }
    let message = tail_with_ellipsis(t, STDERR_TAIL);
    sink.emit(JobEvent::PipelineLog(PipelineLogEvent {
        job_id: job_id.to_string(),
        label: label.to_string(),
        message,
    }));
}

fn apply_win_no_window(cmd: &mut Command) {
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

fn is_probably_media(p: &Path) -> bool {
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    matches!(
        ext.as_str(),
        "mp3" | "m4a" | "opus" | "webm" | "mp4" | "mkv" | "wav" | "flac" | "ogg" | "aac"
            | "wma" | "avi" | "mov" | "wmv" | "m4v" | "3gp"
    )
}

/// Video container extensions — whitelist for audio extraction from a local file.
/// NOTE: `webm` can carry audio-only (opus) as well; we treat it as video here since
/// we only use this to gate "extract audio from local video", and on a video-less webm
/// ffmpeg's `-vn` is a no-op (still produces a clean audio file).
pub(crate) fn is_probably_video(p: &Path) -> bool {
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    matches!(
        ext.as_str(),
        "mp4" | "mkv" | "mov" | "webm" | "avi" | "flv" | "m4v" | "mpeg" | "mpg" | "wmv" | "ts" | "3gp"
    )
}

/// Media files produced by yt-dlp (playlists → many), sorted by path.
pub(crate) fn sorted_downloaded_media(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("read_dir: {e}"))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file() && is_probably_media(p))
        .collect();
    files.sort();
    if files.is_empty() {
        return Err("yt-dlp produced no media files".to_string());
    }
    Ok(files)
}

pub(crate) fn download_template_path(dir: &Path) -> PathBuf {
    dir.join("v2t-%(playlist_index)010d-%(id)s.%(ext)s")
}

pub(crate) fn normalized_wav_path(
    work_dir: &Path,
    position: usize,
    downloaded_media: Option<&Path>,
) -> PathBuf {
    // Keep the index in the WAV path so browser retries can recover it from IPC
    // without changing the existing payload or needing the original download.
    if let Some(track) = downloaded_media.and_then(downloaded_playlist_index) {
        return work_dir.join(format!("normalized_{position}_track_{track}.wav"));
    }
    work_dir.join(format!("normalized_{position}.wav"))
}

pub(crate) fn downloaded_playlist_index(path: &Path) -> Option<u32> {
    let (index, _) = path
        .file_name()?
        .to_str()?
        .strip_prefix("v2t-")?
        .split_once('-')?;
    if index.len() != 10 || !index.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    index.parse().ok().filter(|&track| track > 0)
}

pub(crate) fn normalized_track_number(path: &Path, position: usize) -> u32 {
    path.file_stem()
        .and_then(|name| name.to_str())
        .and_then(|stem| stem.strip_prefix("normalized_"))
        .and_then(|stem| stem.split_once("_track_"))
        .filter(|(index, _)| index.parse::<usize>() == Ok(position))
        .and_then(|(_, track)| track.parse().ok())
        .filter(|&track| track > 0)
        .unwrap_or((position + 1) as u32)
}

pub(crate) async fn run_cmd(
    program: &Path,
    args: &[String],
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<std::process::Output, String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());

    // Prepend the program's parent dir to PATH so sibling binaries (e.g. deno next to yt-dlp)
    // are discoverable by child processes.
    if let Some(parent) = program.parent() {
        let cur_path = std::env::var("PATH").unwrap_or_default();
        let sep = if cfg!(windows) { ";" } else { ":" };
        let new_path = format!("{}{sep}{cur_path}", parent.display());
        cmd.env("PATH", new_path);
    }

    apply_win_no_window(&mut cmd);
    process_kill::configure_command(&mut cmd);

    let child = cmd
        .spawn()
        .map_err(|e| crate::component_fault::spawn_failed(program, "Failed to spawn process", &e))?;
    let pid = child.id();

    let wait = tokio::spawn(async move {
        match tokio::time::timeout(timeout, child.wait_with_output()).await {
            Ok(Ok(output)) => Ok(output),
            Ok(Err(e)) => Err(format!("Process wait error: {e}")),
            Err(_) => {
                if let Some(p) = pid {
                    process_kill::kill_process_tree(p);
                }
                Err(format!("Process timed out after {:?}", timeout))
            }
        }
    });

    tokio::select! {
        _ = cancel.cancelled() => {
            if let Some(p) = pid {
                process_kill::kill_process_tree(p);
            }
            Err(JOB_CANCELLED_MSG.to_string())
        }
        joined = wait => match joined {
            Ok(Ok(output)) => Ok(output),
            Ok(Err(e)) => Err(e),
            Err(e) => Err(format!("Process task join: {e}")),
        },
    }
}

/// Shared subtask state for paired stdout/stderr reader tasks. yt-dlp prints
/// `Downloading item N of M` on one pipe and the matching `[download] N% …`
/// progress on the same pipe shortly after, but a paranoid implementation has
/// to handle the case where they end up on different pipes — sharing the
/// counter keeps both readers consistent.
#[derive(Default)]
struct SubtaskState {
    index: Option<u32>,
    total: Option<u32>,
}

/// Spawn a task that reads `pipe` line-by-line, refreshing `last_activity` on every
/// line, sending recognized progress events through the queue-job-progress channel
/// (with subtask index/total/percent enriched from the shared `subtask_state`),
/// and accumulating the full bytes for the caller (used for error tails).
fn spawn_pipe_reader<R>(
    pipe: R,
    last_activity: Arc<Mutex<Instant>>,
    subtask_state: Arc<Mutex<SubtaskState>>,
    emit_target: Option<(SinkHandle, String)>,
    phase_label: String,
) -> tokio::task::JoinHandle<std::io::Result<Vec<u8>>>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut reader = BufReader::new(pipe);
        let mut line = Vec::new();
        let mut last_emitted: Option<String> = None;
        let mut full = Vec::<u8>::new();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line).await {
                Ok(0) => break,
                Ok(_) => {
                    if let Ok(mut g) = last_activity.lock() {
                        *g = Instant::now();
                    }
                    full.extend_from_slice(&line);
                    if let Some((sink, jid)) = emit_target.as_ref() {
                        let line = String::from_utf8_lossy(&line);
                        if let Some(event) = yt_dlp_progress::parse_yt_dlp_line(line.trim_end()) {
                            // Update shared subtask counters before emitting so the
                            // payload always reflects the latest known item.
                            if let YtDlpEvent::Item { n, total } = &event {
                                if let Ok(mut s) = subtask_state.lock() {
                                    s.index = Some(*n);
                                    s.total = Some(*total);
                                }
                            }
                            let (sub_index, sub_total) = match subtask_state.lock() {
                                Ok(s) => (s.index, s.total),
                                Err(p) => {
                                    let g = p.into_inner();
                                    (g.index, g.total)
                                }
                            };
                            let sub_percent = match &event {
                                YtDlpEvent::Progress { percent_bucket, .. } => Some(*percent_bucket),
                                YtDlpEvent::Merger => Some(100),
                                _ => None,
                            };
                            let msg = event.short_message();
                            if last_emitted.as_ref() != Some(&msg) {
                                sink.emit(JobEvent::QueueJobProgress(QueueJobProgressEvent {
                                    job_id: jid.clone(),
                                    phase: phase_label.clone(),
                                    message: msg.clone(),
                                    subtask_index: sub_index,
                                    subtask_total: sub_total,
                                    subtask_percent: sub_percent,
                                }));
                                last_emitted = Some(msg);
                            }
                        }
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Ok(full)
    })
}

/// Run yt-dlp with **per-line stdout+stderr streaming + heartbeat watchdog**.
///
/// Replaces the old `run_cmd(yt_dlp, …, YT_DLP_TIMEOUT, …)` for both yt-dlp call
/// sites in this module. Both pipes are streamed concurrently:
/// - yt-dlp's progress (`[download] N% …`, `[ExtractAudio] …`, `[Merger] …`,
///   `Downloading item N of M`) lands on **stdout**, not stderr — so we read both
///   and route each line through `yt_dlp_progress::parse_yt_dlp_line`.
/// - Each line on either pipe refreshes a shared `last_activity` instant; if no
///   activity for `heartbeat`, the process tree is killed with a stalled error.
/// - Cancellation is honored on every select-loop iteration.
///
/// Returns the full `std::process::Output` (both pipes captured) so callers can
/// keep using `tail_stderr` for failure messages.
pub(crate) async fn run_yt_dlp_streaming(
    program: &Path,
    args: &YtDlpArgs,
    heartbeat: Duration,
    cancel: &CancellationToken,
    maybe_log: Option<(&SinkHandle, &str)>,
    phase_label: &str,
) -> Result<std::process::Output, String> {
    let mut cmd = Command::new(program);
    cmd.args(args.iter());
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());

    if let Some(parent) = program.parent() {
        let cur_path = std::env::var("PATH").unwrap_or_default();
        let sep = if cfg!(windows) { ";" } else { ":" };
        let new_path = format!("{}{sep}{cur_path}", parent.display());
        cmd.env("PATH", new_path);
    }
    // Force Python (yt-dlp) stdout/stderr to UTF-8. Without this, on Windows with
    // Stdio::piped() Python defaults to cp1252 and crashes with `OSError: [Errno 22]
    // Invalid argument` when printing non-ASCII metadata (e.g. UA/RU video titles).
    cmd.env("PYTHONIOENCODING", "utf-8");
    #[cfg(test)]
    let _ = tests::PIPE_DRAIN_FIXTURE.try_with(|fixture| {
        cmd.env("V2T_PIPE_DRAIN_ADDR", fixture.addr.to_string());
    });

    let (mut child, tree) = process_kill::StreamingProcessTree::spawn(&mut cmd)
        .map_err(|e| crate::component_fault::tree_failed(program, "Failed to spawn process", &e))?;

    let stderr = child.stderr.take().ok_or("yt-dlp: no stderr pipe")?;
    let stdout = child.stdout.take().ok_or("yt-dlp: no stdout pipe")?;

    let last_activity: Arc<Mutex<Instant>> = Arc::new(Mutex::new(Instant::now()));
    let subtask_state: Arc<Mutex<SubtaskState>> = Arc::new(Mutex::new(SubtaskState::default()));
    let emit_target = maybe_log.map(|(s, j)| (Arc::clone(s), j.to_string()));

    let mut stdout_task = spawn_pipe_reader(
        stdout,
        last_activity.clone(),
        subtask_state.clone(),
        emit_target.clone(),
        phase_label.to_string(),
    );
    let mut stderr_task = spawn_pipe_reader(
        stderr,
        last_activity.clone(),
        subtask_state.clone(),
        emit_target.clone(),
        phase_label.to_string(),
    );

    let mut wait_handle = tokio::spawn(async move { child.wait().await });

    let mut hb_tick = tokio::time::interval(Duration::from_secs(2));
    hb_tick.tick().await; // discard the immediate first tick

    let status = loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                tree.kill();
                wait_handle.abort();
                stderr_task.abort();
                stdout_task.abort();
                return Err(JOB_CANCELLED_MSG.to_string());
            }
            r = &mut wait_handle => {
                match r {
                    Ok(Ok(s)) => break s,
                    Ok(Err(e)) => {
                        stderr_task.abort();
                        stdout_task.abort();
                        return Err(format!("Process wait error: {e}"));
                    }
                    Err(e) => {
                        stderr_task.abort();
                        stdout_task.abort();
                        return Err(format!("Process task join: {e}"));
                    }
                }
            }
            _ = hb_tick.tick() => {
                let elapsed = match last_activity.lock() {
                    Ok(g) => g.elapsed(),
                    Err(p) => p.into_inner().elapsed(),
                };
                if elapsed > heartbeat {
                    tree.kill();
                    wait_handle.abort();
                    stderr_task.abort();
                    stdout_task.abort();
                    return Err(format!(
                        "yt-dlp stalled (no output for {}s) — network or remote rate-limit issue",
                        heartbeat.as_secs()
                    ));
                }
            }
        }
    };

    #[cfg(test)]
    let _ = tests::PIPE_DRAIN_FIXTURE.try_with(|fixture| fixture.draining.notify_one());
    let drain = tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            tree.kill();
            Err(JOB_CANCELLED_MSG.to_string())
        },
        result = async {
            let stderr = (&mut stderr_task).await
                .map_err(|e| format!("yt-dlp stderr task: {e}"))?
                .map_err(|e| format!("yt-dlp stderr read: {e}"))?;
            let stdout = (&mut stdout_task).await
                .map_err(|e| format!("yt-dlp stdout task: {e}"))?
                .map_err(|e| format!("yt-dlp stdout read: {e}"))?;
            Ok((stderr, stdout))
        } => result,
    };
    if drain.is_err() {
        stderr_task.abort();
        stdout_task.abort();
    }
    let (stderr_bytes, stdout_bytes) = drain?;

    Ok(std::process::Output {
        status,
        stdout: stdout_bytes,
        stderr: yt_dlp_error::redact_cookie_paths(&stderr_bytes),
    })
}

/// Run yt-dlp with host-level pacing: `acquire` a slot, run, then `report` the outcome.
///
/// When the gate allows it, this is a drop-in replacement for `run_yt_dlp_streaming`.
/// The source URL is used only to extract the host for per-host rate tracking.
pub(crate) async fn run_yt_dlp_paced(
    gate: &HostGate,
    cfg: &PacingConfig,
    source_url: &str,
    program: &Path,
    args: &YtDlpArgs,
    heartbeat: Duration,
    cancel: &CancellationToken,
    maybe_log: Option<(&SinkHandle, &str)>,
    phase_label: &str,
) -> Result<std::process::Output, String> {
    let host = extract_host(source_url);
    gate.acquire(&host, cfg, cancel).await?;

    let result =
        run_yt_dlp_streaming(program, args, heartbeat, cancel, maybe_log, phase_label).await;

    let outcome = match &result {
        Ok(out) if out.status.success() => Some(PacingOutcome::Ok),
        Ok(out) => match yt_dlp_error::classify(&out.stderr) {
            DownloadFailureKind::RateLimited
            | DownloadFailureKind::IpBlocked
            | DownloadFailureKind::BotCheck => {
                Some(PacingOutcome::RateLimited)
            }
            DownloadFailureKind::ServiceUnavailable | DownloadFailureKind::Forbidden => {
                Some(PacingOutcome::ServerBusy)
            }
            _ => None,
        },
        Err(_) => None,
    };
    if let Some(outcome) = outcome {
        gate.report(&host, outcome, cfg);
    }

    result
}

/// Run yt-dlp with pacing when gate+cfg are provided, or fall back to plain streaming.
pub(crate) async fn run_yt_dlp_maybe_paced(
    gate: Option<&HostGate>,
    pacing: Option<&PacingConfig>,
    source_url: &str,
    program: &Path,
    args: &YtDlpArgs,
    heartbeat: Duration,
    cancel: &CancellationToken,
    maybe_log: Option<(&SinkHandle, &str)>,
    phase_label: &str,
) -> Result<std::process::Output, String> {
    match (gate, pacing) {
        (Some(g), Some(cfg)) => {
            run_yt_dlp_paced(g, cfg, source_url, program, args, heartbeat, cancel, maybe_log, phase_label).await
        }
        _ => run_yt_dlp_streaming(program, args, heartbeat, cancel, maybe_log, phase_label).await,
    }
}

/// yt-dlp with a wall-clock timeout and no progress stream (the Brief video).
pub(crate) async fn run_yt_dlp_with_timeout(
    program: &Path,
    args: &YtDlpArgs,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<std::process::Output, String> {
    run_cmd(program, args, timeout, cancel).await
}

/// Prefer ≤720p video+audio (mp4 merge); fall back to best available.
pub(crate) const YT_DLP_VIDEO_FORMAT_720: &str = "bv*[height<=720]+ba/b[height<=720]/bv*+ba/b";

/// Second yt-dlp pass: video+audio by `format` (`-f`), merged to mp4 (URL jobs only; used
/// when user opts in).
/// `output_template` is passed to yt-dlp `-o` as-is. For a single video use a concrete `.mp4`
/// path; for playlists use yt-dlp placeholders (e.g. `%(playlist_title)s/%(playlist_index)03d_%(id)s.%(ext)s`)
/// so each entry gets its own file under a playlist folder instead of overwriting one path.
#[allow(clippy::too_many_arguments)]
pub async fn download_best_video_mp4(
    maybe_log: Option<(&SinkHandle, &str)>,
    yt_dlp: &Path,
    url: &str,
    output_template: &str,
    format: &str,
    cancel: &CancellationToken,
    yt_dlp_js_runtimes: Option<&str>,
    cookies_from_browser: Option<&str>,
    config_files: YtDlpConfigFiles,
    gate: Option<&HostGate>,
    pacing: Option<&PacingConfig>,
) -> Result<(), String> {
    let dest = output_template.trim().replace('\\', "/");
    if dest.is_empty() {
        return Err("Video output template is empty".to_string());
    }
    // Only pre-create parents for concrete paths. Templates with `%(...)` are created by yt-dlp
    // (a literal `%(playlist_title)s` folder would be wrong).
    if !dest.contains("%(") {
        if let Some(parent) = Path::new(&dest).parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| format!("create video dir: {e}"))?;
            }
        }
    }

    let args = build_yt_dlp_video_args(
        url,
        &dest,
        format,
        yt_dlp_js_runtimes,
        cookies_from_browser,
        config_files,
    );

    let mut out = run_yt_dlp_maybe_paced(
        gate,
        pacing,
        url,
        yt_dlp,
        &args,
        YT_DLP_HEARTBEAT,
        cancel,
        maybe_log,
        "yt-dlp-video",
    )
    .await?;
    if !out.status.success()
        && cookies_from_browser.is_some()
        && yt_dlp_cookie_db_failure(&out.stderr)
    {
        if let Some((sink, jid)) = maybe_log.as_ref() {
            emit_pipeline_text(
                sink,
                jid,
                "yt-dlp-video",
                "Browser cookies failed. Retrying video download without cookies…",
            );
        }
        let retry_args =
            build_yt_dlp_video_args(url, &dest, format, yt_dlp_js_runtimes, None, config_files);
        out = run_yt_dlp_maybe_paced(
            gate,
            pacing,
            url,
            yt_dlp,
            &retry_args,
            YT_DLP_HEARTBEAT,
            cancel,
            maybe_log,
            "yt-dlp-video",
        )
        .await?;
    }
    if !out.status.success() {
        return Err(format_yt_dlp_fail(
            out.status.code().unwrap_or(-1),
            &out.stderr,
        ));
    }
    if let Some((sink, jid)) = maybe_log.as_ref() {
        emit_pipeline_log(sink, jid, "yt-dlp-video", &out.stderr);
    }
    Ok(())
}

/// Where the optional "save video" step writes.
pub enum VideoTarget {
    /// yt-dlp `-o` value with one file per entry (YouTube playlists). It must
    /// include placeholders like `%(playlist_index)s` / `%(id)s` so entries do not
    /// overwrite one file.
    Template { template: String },
    /// The first yt-dlp pass decides. One file → it is copied (or, when it is
    /// audio, the video is downloaded) to the name `namer` picks for its real
    /// extension; several files → the `per_entry` template.
    Decide {
        namer: Arc<dyn VideoNamer>,
        per_entry: String,
    },
}

/// Picks the name of the single saved video under the output name law.
pub trait VideoNamer: Send + Sync {
    fn plan(&self, ext: &str) -> Result<MediaPlan, String>;
}

/// The second yt-dlp request of the "save video" step. Production uses
/// [`YtDlpVideoDownloader`].
#[async_trait::async_trait]
pub trait VideoDownloader: Send + Sync {
    /// `format` is the yt-dlp `-f` selector.
    async fn download(
        &self,
        maybe_log: Option<(&SinkHandle, &str)>,
        url: &str,
        output_template: &str,
        format: &str,
        cancel: &CancellationToken,
    ) -> Result<(), String>;
}

/// Runs yt-dlp for the saved video.
pub struct YtDlpVideoDownloader<'a> {
    pub yt_dlp: &'a Path,
    pub js: Option<&'a str>,
    pub cookies: Option<&'a str>,
    pub(crate) config_files: YtDlpConfigFiles,
    pub gate: Option<&'a HostGate>,
    pub pacing: Option<&'a PacingConfig>,
}

#[async_trait::async_trait]
impl VideoDownloader for YtDlpVideoDownloader<'_> {
    async fn download(
        &self,
        maybe_log: Option<(&SinkHandle, &str)>,
        url: &str,
        output_template: &str,
        format: &str,
        cancel: &CancellationToken,
    ) -> Result<(), String> {
        download_best_video_mp4(
            maybe_log,
            self.yt_dlp,
            url,
            output_template,
            format,
            cancel,
            self.js,
            self.cookies,
            self.config_files,
            self.gate,
            self.pacing,
        )
        .await
    }
}

/// `-f` of the second request: TikTok only downloads (with sound, not
/// HEVC) in the format of its first pass.
fn window_video_format(source: &str) -> &'static str {
    if is_tiktok_url(source) {
        YT_DLP_TIKTOK_H264_FORMAT
    } else {
        YT_DLP_VIDEO_FORMAT_720
    }
}

fn log_video(maybe_log: Option<(&SinkHandle, &str)>, message: &str) {
    if let Some((sink, jid)) = maybe_log.as_ref() {
        emit_pipeline_text(sink, jid, "yt-dlp-video", message);
    }
}

/// "Save video" after the first yt-dlp pass. Failures are logged; the transcript
/// job goes on.
pub async fn save_kept_video(
    maybe_log: Option<(&SinkHandle, &str)>,
    target: &VideoTarget,
    source: &str,
    media: &[PathBuf],
    media_are_audio: bool,
    cancel: &CancellationToken,
    downloader: &dyn VideoDownloader,
) -> Option<PathBuf> {
    let saved = save_video_files(
        maybe_log,
        target,
        source,
        media,
        media_are_audio,
        cancel,
        downloader,
    )
    .await;
    if let (Some((sink, _)), Some(path)) = (maybe_log, &saved) {
        emit_result_file(sink, ResultFileKind::Video, path);
    }
    saved
}

/// The videos a per-entry request wrote for the entries of the first pass. They
/// are found by the `<index>_<id>_` their template starts the name with, so older
/// files of the same folder are not taken for them.
fn report_entry_videos(
    maybe_log: Option<(&SinkHandle, &str)>,
    template: &str,
    media: &[PathBuf],
) {
    let Some((sink, _)) = maybe_log else {
        return;
    };
    let Some((base, _)) = template.rsplit_once("/%(playlist_title)s/") else {
        return;
    };
    let prefixes: Vec<String> = media
        .iter()
        .filter_map(|file| {
            let (index, id) = file.file_stem()?.to_str()?.strip_prefix("v2t-")?.split_once('-')?;
            let index = index
                .parse::<u32>()
                .map_or_else(|_| index.to_string(), |i| format!("{i:03}"));
            Some(format!("{index}_{id}_"))
        })
        .collect();
    let mut found: Vec<PathBuf> = fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|folder| fs::read_dir(folder.path()).into_iter().flatten().flatten())
        .map(|entry| entry.path())
        .filter(|path| {
            is_probably_video(path)
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| prefixes.iter().any(|p| n.starts_with(p)))
        })
        .collect();
    found.sort();
    for path in found {
        emit_result_file(sink, ResultFileKind::Video, &path);
    }
}

async fn save_video_files(
    maybe_log: Option<(&SinkHandle, &str)>,
    target: &VideoTarget,
    source: &str,
    media: &[PathBuf],
    media_are_audio: bool,
    cancel: &CancellationToken,
    downloader: &dyn VideoDownloader,
) -> Option<PathBuf> {
    match target {
        VideoTarget::Template { template } => {
            if download_kept_video(
                maybe_log,
                downloader,
                source,
                template,
                YT_DLP_VIDEO_FORMAT_720,
                cancel,
            )
            .await
            {
                report_entry_videos(maybe_log, template, media);
            }
            None
        }
        VideoTarget::Decide { namer, per_entry } => {
            if media.len() > 1 {
                // Several entries: one file each (the second request names them).
                if download_kept_video(
                    maybe_log,
                    downloader,
                    source,
                    per_entry,
                    window_video_format(source),
                    cancel,
                )
                .await
                {
                    report_entry_videos(maybe_log, per_entry, media);
                }
                None
            } else if let Some(src_file) = media.first().filter(|_| !media_are_audio) {
                // One video: reuse it, no second request (TikTok: -f h264, no -x).
                match copy_first_pass_video(maybe_log, namer.as_ref(), src_file) {
                    Ok(path) => {
                        log_video(maybe_log, "Reused downloaded video (no second request).");
                        Some(path)
                    }
                    Err(e) => {
                        log_video(
                            maybe_log,
                            &format!("Could not save video (continuing with transcript): {e}"),
                        );
                        None
                    }
                }
            } else {
                // One audio file: download the video once, to one free name.
                download_single_video(maybe_log, namer.as_ref(), downloader, source, cancel)
                    .await
            }
        }
    }
}

/// Second yt-dlp request; `true` on success. A failure is only logged.
async fn download_kept_video(
    maybe_log: Option<(&SinkHandle, &str)>,
    downloader: &dyn VideoDownloader,
    source: &str,
    output_template: &str,
    format: &str,
    cancel: &CancellationToken,
) -> bool {
    match downloader
        .download(maybe_log, source, output_template, format, cancel)
        .await
    {
        Ok(()) => {
            log_video(maybe_log, "Saved video file(s) to the output folder.");
            true
        }
        Err(e) => {
            log_video(
                maybe_log,
                &format!("Could not save video (continuing with transcript): {e}"),
            );
            false
        }
    }
}

fn plan_logged(
    maybe_log: Option<(&SinkHandle, &str)>,
    namer: &dyn VideoNamer,
    ext: &str,
) -> Result<MediaPlan, String> {
    let plan = namer.plan(ext)?;
    if let Some(line) = plan.journal_line() {
        log_video(maybe_log, &line);
    }
    Ok(plan)
}

/// Copy the first pass's video onto a free name for its real extension. The copy
/// goes to a temp file next to it and is moved there without replacing a file that
/// is not this source's (also one that appeared meanwhile).
fn copy_first_pass_video(
    maybe_log: Option<(&SinkHandle, &str)>,
    namer: &dyn VideoNamer,
    src_file: &Path,
) -> Result<PathBuf, String> {
    let ext = src_file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mp4");
    let first = plan_logged(maybe_log, namer, ext)?;
    let dir = first
        .path
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "Video path has no folder".to_string())?;
    let temp = output_names::temp_path_in(&dir, ext);
    if let Err(e) = fs::copy(src_file, &temp) {
        let _ = fs::remove_file(&temp);
        return Err(format!("copy video: {e}"));
    }
    let mut first = Some(first);
    output_names::publish_planned(&temp, || match first.take() {
        Some(plan) => Ok(plan),
        None => plan_logged(maybe_log, namer, ext),
    })
}

/// Remove a file a just-killed process may still hold: Windows ends the process
/// tree asynchronously. Gives up after about two seconds.
async fn remove_when_released(path: &Path) -> std::io::Result<()> {
    let mut result = fs::remove_file(path);
    for _ in 0..20 {
        if result.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        result = fs::remove_file(path);
    }
    result
}

/// yt-dlp's unfinished files for `video`: `<stem>.mp4.part`, `<stem>.f137.mp4.ytdl`,
/// `<stem>.mp4.part-Frag3` and the like.
fn partial_files_of(video: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(stem)) = (video.parent(), video.file_stem().and_then(|s| s.to_str()))
    else {
        return Vec::new();
    };
    let prefix = format!("{stem}.");
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let Some(rest) = name.to_str().and_then(|n| n.strip_prefix(&prefix)) else {
                return false;
            };
            // A format id is any text (`f137`, `fhls-950`), followed by the
            // extension and the suffix.
            let of_this_video = rest.starts_with("mp4.")
                || (rest.starts_with('f') && rest.split('.').count() >= 3);
            of_this_video
                && (rest.ends_with(".part")
                    || rest.ends_with(".ytdl")
                    || rest.contains(".part-Frag"))
        })
        .map(|entry| entry.path())
        .collect()
}

/// The first pass gave audio: download the video once, to the name the law picks.
async fn download_single_video(
    maybe_log: Option<(&SinkHandle, &str)>,
    namer: &dyn VideoNamer,
    downloader: &dyn VideoDownloader,
    source: &str,
    cancel: &CancellationToken,
) -> Option<PathBuf> {
    let plan = match plan_logged(maybe_log, namer, "mp4") {
        Ok(plan) => plan,
        Err(e) => {
            log_video(
                maybe_log,
                &format!("Could not save video (continuing with transcript): {e}"),
            );
            return None;
        }
    };
    // yt-dlp does not overwrite an existing video file. Record the owner only when
    // the file did not exist before this request (or was already this source's).
    let was_there = plan.path.exists();
    let template = plan.path.to_string_lossy().replace('\\', "/");
    let partial_before = partial_files_of(&plan.path);
    let saved = download_kept_video(
        maybe_log,
        downloader,
        source,
        &template,
        window_video_format(source),
        cancel,
    )
    .await;
    if !saved && cancel.is_cancelled() {
        // Stop: take back what this request left in the user's folder. Files
        // that were there before it stay.
        for left in partial_files_of(&plan.path) {
            if !partial_before.contains(&left) {
                if let Err(e) = remove_when_released(&left).await {
                    log_video(maybe_log, &format!("Could not remove a partial file: {e}"));
                }
            }
        }
    }
    if saved && (!was_there || plan.write_mode == output_names::WriteMode::Replace) {
        plan.claim.commit();
        return plan.path.is_file().then_some(plan.path);
    }
    None
}

#[async_trait::async_trait]
pub(crate) trait RemoteMediaTools: Send + Sync {
    async fn download(&self, args: &YtDlpArgs) -> Result<std::process::Output, String>;
    async fn lacks_audio(&self, media: &[PathBuf]) -> Result<bool, String>;
}

struct SystemRemoteMediaTools<'a> {
    downloader: &'a YtDlpVideoDownloader<'a>,
    source: &'a str,
    ffmpeg: &'a Path,
    ffmpeg_override: Option<&'a str>,
    cancel: &'a CancellationToken,
    maybe_log: Option<(&'a SinkHandle, &'a str)>,
}


#[async_trait::async_trait]
impl RemoteMediaTools for SystemRemoteMediaTools<'_> {
    async fn download(&self, args: &YtDlpArgs) -> Result<std::process::Output, String> {
        download_yt_dlp_with_args(
            self.downloader.yt_dlp,
            args,
            self.cancel,
            self.maybe_log,
            "yt-dlp",
            self.source,
            self.downloader.gate,
            self.downloader.pacing,
        )
        .await
    }

    async fn lacks_audio(&self, media: &[PathBuf]) -> Result<bool, String> {
        any_media_lacks_audio(self.ffmpeg, self.ffmpeg_override, media, self.cancel).await
    }
}

pub async fn prepare_media_audio(
    maybe_log: Option<(&SinkHandle, &str)>,
    source: String,
    source_kind: String,
    ffmpeg_override: Option<String>,
    yt_dlp_override: Option<String>,
    yt_dlp_js_runtimes: Option<String>,
    cookies_from_browser: Option<String>,
    config_files: YtDlpConfigFiles,
    cancel: &CancellationToken,
    keep_downloaded_video: bool,
    // Where the saved video goes (see [`VideoTarget`]).
    video_target: Option<VideoTarget>,
    // When Some, tells yt-dlp's first pass to convert to this format via --audio-format
    // (mp3|m4a). None keeps bestaudio. Only used for URL sources.
    audio_format_for_yt_dlp: Option<DownloadedAudioFormat>,
    gate: Option<&HostGate>,
    pacing: Option<&PacingConfig>,
) -> Result<PrepareAudioResult, String> {
    prepare_media_audio_impl(
        maybe_log,
        source,
        source_kind,
        ffmpeg_override,
        yt_dlp_override,
        yt_dlp_js_runtimes,
        cookies_from_browser,
        config_files,
        cancel,
        keep_downloaded_video,
        video_target,
        audio_format_for_yt_dlp,
        gate,
        pacing,
        &std::env::temp_dir(),
        &SystemNormalizationTools,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn prepare_media_audio_impl(
    maybe_log: Option<(&SinkHandle, &str)>,
    source: String,
    source_kind: String,
    ffmpeg_override: Option<String>,
    yt_dlp_override: Option<String>,
    yt_dlp_js_runtimes: Option<String>,
    cookies_from_browser: Option<String>,
    config_files: YtDlpConfigFiles,
    cancel: &CancellationToken,
    keep_downloaded_video: bool,
    video_target: Option<VideoTarget>,
    audio_format_for_yt_dlp: Option<DownloadedAudioFormat>,
    gate: Option<&HostGate>,
    pacing: Option<&PacingConfig>,
    temp_root: &Path,
    normalization: &dyn NormalizationTools,
) -> Result<PrepareAudioResult, String> {
    let source = source.trim().to_string();
    if source.is_empty() {
        return Err("Empty source".to_string());
    }
    crate::yt_dlp_args::check_url_source(&source, &source_kind)?;

    let ffmpeg = deps::resolve_tool_path(ffmpeg_override.as_deref(), "ffmpeg")
        .ok_or_else(|| crate::component_fault::missing("ffmpeg", "ffmpeg not found (settings or folder next to app)"))?;

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let work_dir = temp_root.join(format!("v2t-work-{nanos}"));
    fs::create_dir_all(&work_dir).map_err(|e| format!("create work dir: {e}"))?;
    let work_guard = crate::artifact::WorkDirGuard::new(work_dir.clone());

    let is_remote = source_kind == "url" || (source_kind != "file" && is_http_url(&source));
    let prepared = if is_remote {
        let yt_dlp = deps::resolve_tool_path(yt_dlp_override.as_deref(), "yt-dlp")
            .ok_or_else(|| crate::component_fault::missing("yt-dlp", "yt-dlp not found (needed for URLs)"))?;
        let js = yt_dlp_js_runtimes.as_deref();
        let cookies = cookies_from_browser.as_deref();
        let downloader = YtDlpVideoDownloader {
            yt_dlp: &yt_dlp,
            js,
            cookies,
            config_files,
            gate,
            pacing,
        };
        prepare_remote_media(
            &source,
            &work_dir,
            js,
            cookies,
            config_files,
            audio_format_for_yt_dlp,
            video_target.as_ref().filter(|_| keep_downloaded_video),
            cancel,
            maybe_log,
            pacing,
            &SystemRemoteMediaTools {
                downloader: &downloader,
                source: &source,
                ffmpeg: &ffmpeg,
                ffmpeg_override: ffmpeg_override.as_deref(),
                cancel,
                maybe_log,
            },
            &downloader,
        )
        .await?
    } else {
        let p = PathBuf::from(&source);
        if !p.is_file() {
            let _ = fs::remove_dir_all(&work_dir);
            return Err(format!("File not found: {}", source));
        }
        (vec![p], false, false, None)
    };

    let (input_files, source_media_files_are_audio, source_media_files_may_be_audio_only, kept_video) =
        prepared;
    let result = normalize_prepared_media(
        &work_dir,
        &ffmpeg,
        ffmpeg_override.as_deref(),
        input_files,
        is_remote,
        source_media_files_are_audio,
        source_media_files_may_be_audio_only,
        kept_video,
        cancel,
        maybe_log,
        normalization,
    )
    .await;
    if result.is_ok() {
        work_guard.into_kept();
    }
    result
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn prepare_remote_media(
    source: &str,
    work_dir: &Path,
    js: Option<&str>,
    original_cookies: Option<&str>,
    config_files: YtDlpConfigFiles,
    audio_format_for_yt_dlp: Option<DownloadedAudioFormat>,
    video_target: Option<&VideoTarget>,
    cancel: &CancellationToken,
    maybe_log: Option<(&SinkHandle, &str)>,
    pacing: Option<&PacingConfig>,
    tools: &dyn RemoteMediaTools,
    downloader: &dyn VideoDownloader,
) -> Result<(Vec<PathBuf>, bool, bool, Option<PathBuf>), String> {
    enum AttemptError {
        Runner(String),
        Cleanup(String),
    }

    let (media, source_media_files_are_audio, source_media_files_may_be_audio_only) = {
        // The playlist index sorts entries in source order; id disambiguates files.
        let template_path = download_template_path(work_dir);
        let template = template_path
            .to_str()
            .ok_or("Work path is not valid UTF-8")?
            .replace('\\', "/");

        let tiktok = is_tiktok_url(source);

        // max_http_attempts = total allowed tries (1 means no retry on HTTP errors).
        let max_http_attempts: u32 = pacing.map(|p| p.max_attempts as u32).unwrap_or(1);
        // Counts how many HTTP-error retries have been consumed so far.
        let mut http_attempt: u32 = 0;

        'http_retry: loop {
            // Reset per-attempt state so each outer retry starts fresh.
            let mut cookies = original_cookies;

            // ── Initial download ─────────────────────────────────────────────
            let initial_args = if tiktok {
                build_yt_dlp_download_args(
                    source, &template, js, cookies, false,
                    audio_format_for_yt_dlp, Some(YT_DLP_TIKTOK_H264_FORMAT), None,
                    config_files,
                )
            } else {
                build_yt_dlp_download_args(
                    source, &template, js, cookies, true,
                    audio_format_for_yt_dlp, None, None, config_files,
                )
            };

            let attempt: Result<_, AttemptError> = async {
                let mut out = tools.download(&initial_args).await.map_err(AttemptError::Runner)?;
                // ── Cookie retry (existing logic) ────────────────────────────
                if !out.status.success() && cookies.is_some() && yt_dlp_cookie_db_failure(&out.stderr)
                {
                    if let Some((sink, jid)) = maybe_log.as_ref() {
                        emit_pipeline_text(
                            sink, jid, "yt-dlp",
                            "Browser cookies failed (Chrome/Edge lock or encryption). Retrying without cookies…",
                        );
                    }
                    clear_work_dir_media_files(work_dir).map_err(AttemptError::Cleanup)?;
                    cookies = None;
                    let retry_args = if tiktok {
                        build_yt_dlp_download_args(
                            source, &template, js, None, false,
                            audio_format_for_yt_dlp, Some(YT_DLP_TIKTOK_H264_FORMAT), None,
                            config_files,
                        )
                    } else {
                        build_yt_dlp_download_args(
                            source, &template, js, None, true,
                            audio_format_for_yt_dlp, None, None, config_files,
                        )
                    };
                    out = tools.download(&retry_args).await.map_err(AttemptError::Runner)?;
                }

                // ── Audio probe retry (existing logic) ───────────────────────
                let mut source_media_files_are_audio = !tiktok;
                let mut source_media_files_may_be_audio_only = source_media_files_are_audio;
                if !tiktok && !out.status.success() && yt_dlp_extract_audio_probe_failed(&out.stderr) {
                    if let Some((sink, jid)) = maybe_log.as_ref() {
                        emit_pipeline_text(
                            sink, jid, "yt-dlp",
                            "yt-dlp audio postprocessing failed; retrying with best-audio format (ba/b).",
                        );
                    }
                    clear_work_dir_media_files(work_dir).map_err(AttemptError::Cleanup)?;
                    let retry_args = build_yt_dlp_download_args(
                        source, &template, js, cookies, false, None,
                        Some(YT_DLP_RETRY_BEST_AUDIO_FORMAT), None, config_files,
                    );
                    out = tools.download(&retry_args).await.map_err(AttemptError::Runner)?;
                    source_media_files_are_audio = false;
                    source_media_files_may_be_audio_only = true;
                }
                Ok((out, source_media_files_are_audio, source_media_files_may_be_audio_only))
            }
            .await;

            let (mut out, mut source_media_files_are_audio, mut source_media_files_may_be_audio_only) =
                match attempt {
                    Ok(value) if value.0.status.success() => value,
                    failed => {
                        let kind = match &failed {
                            Ok((out, _, _)) => yt_dlp_error::classify(&out.stderr),
                            Err(AttemptError::Runner(e)) => yt_dlp_error::classify_runner_error(e),
                            Err(AttemptError::Cleanup(_)) => DownloadFailureKind::Other,
                        };
                        if cancel.is_cancelled() {
                            let _ = fs::remove_dir_all(work_dir);
                            return Err(JOB_CANCELLED_MSG.to_string());
                        }
                        if kind.is_retryable() && http_attempt + 1 < max_http_attempts {
                            http_attempt += 1;
                            let wait = if let Some(cfg) = pacing {
                                kind.backoff(http_attempt, cfg)
                            } else {
                                Duration::from_secs(5)
                            };
                            if let Some((sink, jid)) = maybe_log.as_ref() {
                                emit_pipeline_text(
                                    sink, jid, "yt-dlp",
                                    &format!(
                                        "[{}] Waiting {}s before retry {}/{}…",
                                        kind.label(),
                                        wait.as_secs(),
                                        http_attempt,
                                        max_http_attempts,
                                    ),
                                );
                            }
                            tokio::select! {
                                biased;
                                _ = cancel.cancelled() => {
                                    let _ = fs::remove_dir_all(work_dir);
                                    return Err(JOB_CANCELLED_MSG.to_string());
                                }
                                _ = tokio::time::sleep(wait) => {}
                            }
                            if let Err(e) = clear_work_dir_media_files(work_dir) {
                                let _ = fs::remove_dir_all(work_dir);
                                return Err(e);
                            }
                            continue 'http_retry;
                        }
                        let _ = fs::remove_dir_all(work_dir);
                        match failed {
                            Ok((out, _, _)) => {
                                if let Some((sink, jid)) = maybe_log.as_ref() {
                                    emit_pipeline_log(sink, jid, "yt-dlp", &out.stderr);
                                }
                                return Err(format_yt_dlp_fail(out.status.code().unwrap_or(-1), &out.stderr));
                            }
                            Err(AttemptError::Runner(e) | AttemptError::Cleanup(e)) => return Err(e),
                        }
                    }
                };

            if let Some((sink, jid)) = maybe_log.as_ref() {
                emit_pipeline_log(sink, jid, "yt-dlp", &out.stderr);
            }

            if cancel.is_cancelled() {
                let _ = fs::remove_dir_all(work_dir);
                return Err(JOB_CANCELLED_MSG.to_string());
            }

            let mut media = match sorted_downloaded_media(work_dir) {
                Ok(m) => m,
                Err(e) => {
                    let _ = fs::remove_dir_all(work_dir);
                    return Err(e);
                }
            };

            // ── Audio-track checks (merged / TikTok H264 retries) ────────────
            if tools.lacks_audio(&media).await? {
                out = match retry_yt_dlp_merged_video_audio(
                    source, &template, js, cookies, config_files, work_dir, maybe_log, tools,
                )
                .await
                {
                    Ok(o) => o,
                    Err(e) => {
                        let _ = fs::remove_dir_all(work_dir);
                        return Err(e);
                    }
                };
                if !out.status.success() {
                    let _ = fs::remove_dir_all(work_dir);
                    return Err(format!(
                        "yt-dlp merged download failed (exit {}): {}",
                        out.status.code().unwrap_or(-1),
                        tail_stderr(&out.stderr)
                    ));
                }
                if let Some((sink, jid)) = maybe_log.as_ref() {
                    emit_pipeline_log(sink, jid, "yt-dlp", &out.stderr);
                }
                media = match sorted_downloaded_media(work_dir) {
                    Ok(m) => m,
                    Err(e) => {
                        let _ = fs::remove_dir_all(work_dir);
                        return Err(e);
                    }
                };
                source_media_files_are_audio = false;
                source_media_files_may_be_audio_only = false;

                if tools.lacks_audio(&media).await? && tiktok {
                    out = match retry_yt_dlp_tiktok_h264(
                        source, &template, js, cookies, config_files, work_dir, maybe_log, tools,
                    )
                    .await
                    {
                        Ok(o) => o,
                        Err(e) => {
                            let _ = fs::remove_dir_all(work_dir);
                            return Err(e);
                        }
                    };
                    if !out.status.success() {
                        let _ = fs::remove_dir_all(work_dir);
                        return Err(format!(
                            "yt-dlp TikTok H.264 download failed (exit {}): {}",
                            out.status.code().unwrap_or(-1),
                            tail_stderr(&out.stderr)
                        ));
                    }
                    if let Some((sink, jid)) = maybe_log.as_ref() {
                        emit_pipeline_log(sink, jid, "yt-dlp", &out.stderr);
                    }
                    media = match sorted_downloaded_media(work_dir) {
                        Ok(m) => m,
                        Err(e) => {
                            let _ = fs::remove_dir_all(work_dir);
                            return Err(e);
                        }
                    };
                    source_media_files_are_audio = false;
                    source_media_files_may_be_audio_only = false;
                }
            }

            break 'http_retry (
                media,
                source_media_files_are_audio,
                source_media_files_may_be_audio_only,
            );
        }
    };
    let kept_video = if let Some(target) = video_target.filter(|_| is_http_url(source)) {
        save_kept_video(
            maybe_log,
            target,
            source,
            &media,
            source_media_files_may_be_audio_only,
            cancel,
            downloader,
        )
        .await
    } else {
        None
    };
    Ok((
        media,
        source_media_files_are_audio,
        source_media_files_may_be_audio_only,
        kept_video,
    ))
}

#[async_trait::async_trait]
trait NormalizationTools: Send + Sync {
    async fn has_audio(
        &self,
        ffmpeg: &Path,
        ffmpeg_override: Option<&str>,
        input: &Path,
        cancel: &CancellationToken,
    ) -> Result<bool, String>;
    async fn normalize(
        &self,
        ffmpeg: &Path,
        args: &[String],
        cancel: &CancellationToken,
    ) -> Result<std::process::Output, String>;
}

struct SystemNormalizationTools;

#[async_trait::async_trait]
impl NormalizationTools for SystemNormalizationTools {
    async fn has_audio(
        &self,
        ffmpeg: &Path,
        ffmpeg_override: Option<&str>,
        input: &Path,
        cancel: &CancellationToken,
    ) -> Result<bool, String> {
        media_file_has_audio(ffmpeg, ffmpeg_override, input, cancel).await
    }

    async fn normalize(
        &self,
        ffmpeg: &Path,
        args: &[String],
        cancel: &CancellationToken,
    ) -> Result<std::process::Output, String> {
        run_cmd(ffmpeg, args, FFMPEG_TIMEOUT, cancel).await
    }
}

/// Whether the stated length says how much sound there should be. It is the
/// length of the longest stream: a video longer than its sound, or sound that
/// starts later, looks just like a cut download. So it counts only for a file
/// whose one stream is the sound (a cover picture aside), or when ffmpeg itself
/// says that the file breaks off.
fn stated_length_is_of_the_sound(ffmpeg_stderr: &str) -> bool {
    let breaks_off = ffmpeg_stderr.lines().any(|line| {
        line.starts_with('[')
            && (line.ends_with("partial file") || line.contains("] File ended prematurely"))
    });
    let streams: Vec<&str> = ffmpeg_stderr
        .lines()
        .map(str::trim)
        // The streams of the WAV being written come after this.
        .take_while(|line| !line.starts_with("Stream mapping:") && !line.starts_with("Output #"))
        .filter(|line| line.starts_with("Stream #") && !line.ends_with("(attached pic)"))
        .collect();
    breaks_off || matches!(streams.as_slice(), [only] if only.contains(": Audio: "))
}

/// The length the input states for its sound, from ffmpeg's own report of it
/// (`Duration: 00:39:33.00, ...`); `None` when it states none.
fn stated_duration_ms(ffmpeg_stderr: &str) -> Option<u64> {
    // A guess from the bitrate of the first frames (VBR without a Xing header)
    // says nothing about the sound the file should hold.
    if ffmpeg_stderr.contains("Estimating duration from bitrate")
        || !stated_length_is_of_the_sound(ffmpeg_stderr)
    {
        return None;
    }
    let clock = ffmpeg_stderr
        .lines()
        .find_map(|line| line.trim_start().strip_prefix("Duration: "))?
        .split(',')
        .next()?;
    let mut parts = clock.trim().split(':');
    let hours: u64 = parts.next()?.parse().ok()?;
    let minutes: u64 = parts.next()?.parse().ok()?;
    let secs: f64 = parts.next()?.parse().ok()?;
    Some((hours * 3600 + minutes * 60) * 1000 + crate::timed_transcript::secs_to_ms(secs))
}

#[allow(clippy::too_many_arguments)]
async fn normalize_prepared_media(
    work_dir: &Path,
    ffmpeg: &Path,
    ffmpeg_override_ref: Option<&str>,
    input_files: Vec<PathBuf>,
    is_remote: bool,
    source_media_files_are_audio: bool,
    source_media_files_may_be_audio_only: bool,
    kept_video: Option<PathBuf>,
    cancel: &CancellationToken,
    maybe_log: Option<(&SinkHandle, &str)>,
    tools: &dyn NormalizationTools,
) -> Result<PrepareAudioResult, String> {
    if cancel.is_cancelled() {
        let _ = fs::remove_dir_all(work_dir);
        return Err(JOB_CANCELLED_MSG.to_string());
    }

    let mut wav_paths: Vec<String> = Vec::new();
    let mut audio_shortfalls = Vec::new();
    // Clear the stuck yt-dlp 100% progress bar before long ffmpeg work.
    if let Some((sink, jid)) = maybe_log.as_ref() {
        sink.emit(JobEvent::QueueJobProgress(QueueJobProgressEvent {
            job_id: (*jid).to_string(),
            phase: "ffmpeg".into(),
            message: "Normalizing audio…".into(),
            subtask_index: None,
            subtask_total: None,
            subtask_percent: None,
        }));
    }
    for (i, input_media) in input_files.iter().enumerate() {
        if cancel.is_cancelled() {
            let _ = fs::remove_dir_all(work_dir);
            return Err(JOB_CANCELLED_MSG.to_string());
        }
        if !tools.has_audio(ffmpeg, ffmpeg_override_ref, input_media, cancel).await? {
            let _ = fs::remove_dir_all(work_dir);
            // A file of the computer has nothing to do with the downloader.
            return Err(if is_remote {
                "Downloaded media has no audio track. The source may be video-only, or yt-dlp could not fetch the audio stream. Try updating yt-dlp or use a different URL.".to_string()
            } else {
                "The file has no audio track.".to_string()
            });
        }
        let normalized = normalized_wav_path(work_dir, i, is_remote.then_some(input_media.as_path()));
        let ff_args = build_ffmpeg_normalize_args(input_media, &normalized);
        let out = tools.normalize(ffmpeg, &ff_args, cancel).await?;
        if !out.status.success() {
            let _ = fs::remove_dir_all(work_dir);
            return Err(format!(
                "ffmpeg failed (exit {}): {}",
                out.status.code().unwrap_or(-1),
                tail_stderr(&out.stderr)
            ));
        }
        if let Some((sink, jid)) = maybe_log.as_ref() {
            emit_pipeline_log(sink, jid, "ffmpeg", &out.stderr);
        }
        if !normalized.is_file() {
            let _ = fs::remove_dir_all(work_dir);
            return Err(format!("ffmpeg did not create {}", normalized.display()));
        }
        let wav_path = normalized
            .canonicalize()
            .map_err(|e| e.to_string())?
            .to_str()
            .ok_or("WAV path UTF-8")?
            .to_string();
        let stated_ms = stated_duration_ms(&String::from_utf8_lossy(&out.stderr));
        let sound_ms = crate::transcribe::pcm_payload_bytes(&normalized)
            .ok()
            .map(|bytes| bytes * 1_000 / crate::transcribe::PCM_BYTES_PER_SEC);
        audio_shortfalls.push(
            stated_ms
                .zip(sound_ms)
                .and_then(|(stated, sound)| AudioShortfall::of(stated, sound)),
        );
        wav_paths.push(wav_path);
    }

    let summary = if wav_paths.len() == 1 {
        format!(
            "16 kHz mono WAV ready: {}",
            wav_paths.first().unwrap()
        )
    } else {
        format!(
            "16 kHz mono WAV ready ({} tracks from playlist)",
            wav_paths.len()
        )
    };

    Ok(PrepareAudioResult {
        wav_paths,
        audio_shortfalls,
        summary,
        source_media_files: input_files,
        source_media_files_are_audio,
        source_media_files_may_be_audio_only,
        kept_video,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    pub(super) struct PipeDrainFixture {
        pub(super) addr: std::net::SocketAddr,
        pub(super) draining: Arc<tokio::sync::Notify>,
    }

    tokio::task_local! {
        pub(super) static PIPE_DRAIN_FIXTURE: PipeDrainFixture;
    }

    #[test]
    #[ignore]
    fn streaming_invalid_bytes_child() {
        use std::io::Write;
        std::io::stdout().write_all(b"before\n\xff\nafter\n").unwrap();
    }

    #[test]
    #[ignore]
    fn streaming_open_pipe_child() {
        use std::io::{Read, Write};

        let addr = std::env::var("V2T_PIPE_DRAIN_ADDR").unwrap();
        let mut connection = std::net::TcpStream::connect(addr).unwrap();
        // Longer than the parent ever waits: had cancellation spared this process, it
        // would still be here to answer, however slow the machine.
        connection
            .set_read_timeout(Some(Duration::from_secs(120)))
            .unwrap();
        let mut request = [0];
        if connection.read_exact(&mut request).is_ok() {
            connection.write_all(&request).unwrap();
        }
    }

    #[test]
    #[ignore]
    fn streaming_silent_conversion_child() {
        use std::io::Write;
        std::io::stdout().write_all(b"[ExtractAudio] Destination: audio.mp3\n").unwrap();
        std::thread::sleep(Duration::from_secs(5));
    }

    #[test]
    #[ignore]
    fn streaming_exit_with_open_pipe_child() {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "--nocapture", "pipeline::tests::streaming_open_pipe_child"])
            .stdout(std::process::Stdio::inherit())
            .stderr(std::process::Stdio::inherit())
            .spawn().unwrap();
    }

    fn streaming_test_args(name: &str) -> YtDlpArgs {
        YtDlpArgs::for_source(
            vec!["--ignored".into(), "--exact".into(), "--nocapture".into()],
            YtDlpConfigFiles::Read,
            name,
        )
    }

    #[tokio::test]
    async fn streaming_preserves_non_utf8_and_following_output() {
        let output = run_yt_dlp_streaming(
            &std::env::current_exe().unwrap(),
            &streaming_test_args("pipeline::tests::streaming_invalid_bytes_child"),
            Duration::from_secs(10),
            &CancellationToken::new(),
            None,
            "test",
        ).await.unwrap();
        assert!(output.status.success());
        assert!(output.stdout.windows(b"before\n\xff\nafter\n".len())
            .any(|bytes| bytes == b"before\n\xff\nafter\n"), "{:?}", output.stdout);
    }

    #[tokio::test]
    async fn streaming_cancellation_interrupts_pipe_drain() {
        // The test binary starts twice (child and grandchild) before the drain is
        // reached; a loaded machine may take many seconds for that. These are upper
        // bounds only: a passing run does not wait for them.
        let under_load = Duration::from_secs(60);
        let cancel = CancellationToken::new();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let draining = Arc::new(tokio::sync::Notify::new());
        let fixture = PipeDrainFixture {
            addr: listener.local_addr().unwrap(),
            draining: draining.clone(),
        };
        let exe = std::env::current_exe().unwrap();
        let args = streaming_test_args("pipeline::tests::streaming_exit_with_open_pipe_child");
        let run = PIPE_DRAIN_FIXTURE.scope(
            fixture,
            run_yt_dlp_streaming(&exe, &args, under_load, &cancel, None, "test"),
        );
        let trigger = async {
            let (accepted, ()) = tokio::join!(listener.accept(), draining.notified());
            cancel.cancel();
            accepted.unwrap().0
        };
        let (result, mut connection) =
            tokio::time::timeout(under_load, async { tokio::join!(run, trigger) })
                .await
                .expect("runner did not reach or did not cancel pipe drain");
        assert_eq!(result.unwrap_err(), JOB_CANCELLED_MSG);

        // A live descendant can respond only after cancellation has returned.
        match connection.write_all(b"x").await {
            Ok(()) => {
                let mut response = Vec::new();
                let result = tokio::time::timeout(
                    under_load,
                    connection.read_to_end(&mut response),
                )
                .await
                .expect("descendant's connection did not close");
                assert!(response.is_empty(), "descendant survived pipe-drain cancellation");
                if let Err(err) = result {
                    assert_eq!(err.kind(), std::io::ErrorKind::ConnectionReset, "{err}");
                }
            }
            Err(err) => assert!(
                matches!(
                    err.kind(),
                    std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::BrokenPipe
                ),
                "{err}"
            ),
        }
    }

    #[tokio::test]
    async fn streaming_silent_conversion_hits_watchdog() {
        let err = run_yt_dlp_streaming(
            &std::env::current_exe().unwrap(),
            &streaming_test_args("pipeline::tests::streaming_silent_conversion_child"),
            Duration::from_secs(1),
            &CancellationToken::new(),
            None,
            "test",
        ).await.unwrap_err();
        assert!(err.starts_with("yt-dlp stalled (no output for 1s)"), "{err}");
    }

    /// These tests do not depend on the choice (card 70 tests it).
    const CONFIG: YtDlpConfigFiles = YtDlpConfigFiles::Ignore;

    struct CancelDuringNormalization(tokio::sync::Notify);

    #[async_trait::async_trait]
    impl NormalizationTools for CancelDuringNormalization {
        async fn has_audio(
            &self,
            _: &Path,
            _: Option<&str>,
            _: &Path,
            _: &CancellationToken,
        ) -> Result<bool, String> {
            Ok(true)
        }

        async fn normalize(
            &self,
            _: &Path,
            args: &[String],
            cancel: &CancellationToken,
        ) -> Result<std::process::Output, String> {
            fs::write(args.last().unwrap(), b"partial audio").unwrap();
            self.0.notify_one();
            cancel.cancelled().await;
            Err(JOB_CANCELLED_MSG.to_string())
        }
    }

    #[tokio::test]
    async fn cancellation_during_normalization_removes_work_dir() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("input.mp4");
        let ffmpeg = root.path().join("fake-tool");
        fs::write(&source, b"input").unwrap();
        fs::write(&ffmpeg, b"unused").unwrap();
        let cancel = CancellationToken::new();
        let tools = CancelDuringNormalization(tokio::sync::Notify::new());
        let prepare = prepare_media_audio_impl(
            None,
            source.to_string_lossy().into_owned(),
            "file".into(),
            Some(ffmpeg.to_string_lossy().into_owned()),
            None,
            None,
            None,
            CONFIG,
            &cancel,
            false,
            None,
            None,
            None,
            None,
            root.path(),
            &tools,
        );
        let stop = async {
            tools.0.notified().await;
            cancel.cancel();
        };
        let (result, ()) = tokio::join!(prepare, stop);
        assert_eq!(result.unwrap_err(), JOB_CANCELLED_MSG);
        let work_dirs: Vec<_> = fs::read_dir(root.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.file_name().unwrap().to_string_lossy().starts_with("v2t-work-"))
            .collect();
        assert!(work_dirs.is_empty(), "work directories remain: {work_dirs:?}");
    }

    /// The header says `header_ms`; ffmpeg gets `sound_secs` of sound.
    struct TruncatedSource {
        header_ms: u64,
        sound_secs: u64,
        estimated: bool,
        /// The streams of the input, and what ffmpeg says while it reads them.
        streams: &'static str,
    }

    const SOUND_ONLY: &str = "  Stream #0:0: Audio: mp3 (mp3float), 44100 Hz, stereo, fltp, 128 kb/s\n";

    #[async_trait::async_trait]
    impl NormalizationTools for TruncatedSource {
        async fn has_audio(
            &self,
            _: &Path,
            _: Option<&str>,
            _: &Path,
            _: &CancellationToken,
        ) -> Result<bool, String> {
            Ok(true)
        }

        async fn normalize(
            &self,
            ffmpeg: &Path,
            args: &[String],
            cancel: &CancellationToken,
        ) -> Result<std::process::Output, String> {
            let mut out = SuccessfulNormalization.normalize(ffmpeg, args, cancel).await?;
            let secs = self.header_ms / 1000;
            out.stderr = format!(
                "Input #0, mp3, from 'input.mp3':\n  Duration: {:02}:{:02}:{:02}.00, start: 0.0\n{}Output #0, wav, to 'a.wav':\n  Stream #0:0: Audio: pcm_s16le, 16000 Hz, mono, s16, 256 kb/s\n",
                secs / 3600,
                secs / 60 % 60,
                secs % 60,
                self.streams
            )
            .into_bytes();
            if self.estimated {
                out.stderr.splice(
                    0..0,
                    b"[mp3 @ 0] Estimating duration from bitrate, this may be inaccurate\n"
                        .iter()
                        .copied(),
                );
            }
            let bytes = 44 + self.sound_secs * crate::transcribe::PCM_BYTES_PER_SEC;
            fs::write(args.last().unwrap(), vec![0u8; bytes as usize]).unwrap();
            Ok(out)
        }
    }

    async fn shortfall_of(
        header_ms: u64,
        sound_secs: u64,
        estimated: bool,
        streams: &'static str,
    ) -> Vec<Option<AudioShortfall>> {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("input.mp3");
        let ffmpeg = root.path().join("fake-tool");
        fs::write(&source, b"input").unwrap();
        fs::write(&ffmpeg, b"unused").unwrap();
        prepare_media_audio_impl(
            None,
            source.to_string_lossy().into_owned(),
            "file".into(),
            Some(ffmpeg.to_string_lossy().into_owned()),
            None,
            None,
            None,
            CONFIG,
            &CancellationToken::new(),
            false,
            None,
            None,
            None,
            None,
            root.path(),
            &TruncatedSource {
                header_ms,
                sound_secs,
                estimated,
                streams,
            },
        )
        .await
        .unwrap()
        .audio_shortfalls
    }

    /// The stated length is that of the longest stream: with a video in the file
    /// it says nothing about the sound, unless ffmpeg says the file breaks off.
    #[tokio::test]
    async fn card221_a_video_longer_than_its_sound_is_not_a_cut_download() {
        const VIDEO: &str = "  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p, 1920x1080, 30 fps\n  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 48000 Hz, stereo, fltp (default)\n";
        const TWO_SOUNDS: &str = "  Stream #0:0(rus): Audio: aac (LC), 48000 Hz, stereo, fltp (default)\n  Stream #0:1(eng): Audio: aac (LC), 48000 Hz, stereo, fltp\n";
        for streams in [VIDEO, TWO_SOUNDS] {
            assert_eq!(shortfall_of(3_600_000, 3_300, false, streams).await, vec![None]);
        }
        const CUT_VIDEO: &str = "  Stream #0:0[0x1](und): Video: h264 (High), yuv420p\n  Stream #0:1[0x2](und): Audio: aac (LC), 48000 Hz\n[mov,mp4,m4a,3gp,3g2,mj2 @ 000001] stream 1, offset 0x1f4a2: partial file\n";
        const WITH_COVER: &str = "  Stream #0:0: Audio: mp3, 44100 Hz, stereo, fltp, 128 kb/s\n  Stream #0:1: Video: mjpeg (Baseline), yuvj420p, 600x600, 90k tbr (attached pic)\n";
        for streams in [CUT_VIDEO, WITH_COVER] {
            let found = shortfall_of(3_600_000, 600, false, streams).await;
            assert!(found[0].is_some(), "{streams}");
        }
    }

    #[tokio::test]
    async fn card221_preparation_tells_how_much_sound_is_missing() {
        let lost = shortfall_of(2_373_000, 82, false, SOUND_ONLY).await;
        assert_eq!(lost.len(), 1);
        let lost = lost[0].expect("a shortfall");
        assert_eq!(lost.expected_ms, 2_373_000);
        assert!((81_900..=82_000).contains(&lost.actual_ms), "{}", lost.actual_ms);
        // Under 30 seconds, and over 30 seconds but under two percent.
        assert_eq!(shortfall_of(100_000, 80, false, SOUND_ONLY).await, vec![None]);
        assert_eq!(shortfall_of(3_600_000, 3_560, false, SOUND_ONLY).await, vec![None]);
        // A VBR file without a Xing header: ffmpeg guesses the length from the
        // bitrate of its first frames, so nothing can be said about it.
        assert_eq!(shortfall_of(1_608_000, 600, true, SOUND_ONLY).await, vec![None]);
    }

    struct SuccessfulNormalization;

    #[async_trait::async_trait]
    impl NormalizationTools for SuccessfulNormalization {
        async fn has_audio(
            &self,
            _: &Path,
            _: Option<&str>,
            _: &Path,
            _: &CancellationToken,
        ) -> Result<bool, String> {
            Ok(true)
        }

        async fn normalize(
            &self,
            _: &Path,
            args: &[String],
            _: &CancellationToken,
        ) -> Result<std::process::Output, String> {
            fs::write(args.last().unwrap(), b"audio").unwrap();
            #[cfg(unix)]
            use std::os::unix::process::ExitStatusExt;
            #[cfg(windows)]
            use std::os::windows::process::ExitStatusExt;
            Ok(std::process::Output {
                status: std::process::ExitStatus::from_raw(0),
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        }
    }

    #[tokio::test]
    async fn successful_preparation_keeps_work_dir_for_resume() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("input.mp4");
        let ffmpeg = root.path().join("fake-tool");
        fs::write(&source, b"input").unwrap();
        fs::write(&ffmpeg, b"unused").unwrap();
        let result = prepare_media_audio_impl(
            None,
            source.to_string_lossy().into_owned(),
            "file".into(),
            Some(ffmpeg.to_string_lossy().into_owned()),
            None,
            None,
            None,
            CONFIG,
            &CancellationToken::new(),
            false,
            None,
            None,
            None,
            None,
            root.path(),
            &SuccessfulNormalization,
        )
        .await
        .unwrap();
        assert!(Path::new(&result.wav_paths[0]).is_file());
        assert!(source.is_file());
    }

    #[test]
    fn downloaded_playlist_media_follow_playlist_order() {
        let dir = tempfile::tempdir().unwrap();
        let template = download_template_path(dir.path()).to_string_lossy().into_owned();
        for (index, id) in [(1, "z-last"), (2, "a-first"), (10, "a-first")] {
            let name = template
                .replace("%(playlist_index)010d", &format!("{index:010}"))
                .replace("%(id)s", id)
                .replace("%(ext)s", "m4a");
            fs::write(name, b"audio").unwrap();
        }
        let media = sorted_downloaded_media(dir.path()).unwrap();
        assert!(media[0].to_string_lossy().contains("z-last"), "{media:?}");
        assert!(media[1].to_string_lossy().contains("a-first"), "{media:?}");
        assert!(media[1].to_string_lossy().contains("0000000002"), "{media:?}");
        assert!(media[2].to_string_lossy().contains("0000000010"), "{media:?}");
    }

    #[test]
    fn is_http_url_detects() {
        assert!(is_http_url("https://a.com/x"));
        assert!(is_http_url(" http://x "));
        assert!(!is_http_url("/tmp/a.mp4"));
        assert!(!is_http_url(""));
    }

    #[test]
    fn yt_dlp_download_args_do_not_force_no_playlist_for_watch_list_urls() {
        let args = build_yt_dlp_download_args(
            "https://www.youtube.com/watch?v=abc&list=PL123",
            "/tmp/v2t-%(id)s.%(ext)s",
            None,
            None,
            true,
            None,
            None,
            None,
            CONFIG,
        );
        assert!(
            !args.iter().any(|a| a == "--no-playlist"),
            "watch+list URLs should download the full playlist: {args:?}"
        );
    }

    #[test]
    fn tail_with_ellipsis_respects_char_boundary() {
        // Build a string longer than the cut size whose naive byte-cut would
        // land in the middle of a Cyrillic letter (`н` is 2 bytes in UTF-8).
        let prefix = "x".repeat(80);
        let cyrillic_run = "приветпривет".repeat(20);
        let s = format!("{prefix}{cyrillic_run}");
        // Ensure we exercise the > max_bytes branch.
        assert!(s.len() > 100);
        let out = tail_with_ellipsis(&s, 100);
        assert!(out.starts_with('…'));
        // Slicing must not panic and result must still be valid UTF-8.
        assert!(std::str::from_utf8(out.as_bytes()).is_ok());
    }

    #[test]
    fn tail_with_ellipsis_passthrough_when_short() {
        let s = "short";
        assert_eq!(tail_with_ellipsis(s, 100), "short");
    }

    #[test]
    fn yt_dlp_fail_detail_prefers_error_over_version_warning() {
        let stderr = b"ERROR: [TikTok] 123: Unable to download webpage: HTTP Error 403: Forbidden\n\
WARNING: Your yt-dlp version (2026.03.17) is older than 90 days!\n\
It is strongly recommended to always use the latest version.\n";
        let detail = yt_dlp_fail_detail(stderr);
        assert!(
            detail.contains("HTTP Error 403") || detail.contains("ERROR:"),
            "detail={detail}"
        );
        assert!(
            !detail.contains("older than 90 days"),
            "version warning must not bury the real error: {detail}"
        );
        let msg = format_yt_dlp_fail(1, stderr);
        assert!(msg.contains("forbidden"), "msg={msg}");
    }

    #[test]
    fn ffmpeg_args_contain_rate_and_channels() {
        let args = build_ffmpeg_normalize_args(Path::new("/in.mp4"), Path::new("/out.wav"));
        let joined = args.join(" ");
        assert!(joined.contains("16000"));
        assert!(joined.contains("pcm_s16le"));
        assert!(args.iter().any(|a| a == "-i"));
        assert!(args.iter().any(|a| a == "-vn"));
        assert!(args.iter().any(|a| a == "0:a:0"));
    }

    #[test]
    fn yt_dlp_cookie_db_failure_is_detected() {
        let chrome = b"ERROR: Could not copy Chrome cookie database. See  https://github.com/yt-dlp/yt-dlp/issues/7271  for more info";
        assert!(yt_dlp_cookie_db_failure(chrome));
        assert!(yt_dlp_cookie_db_failure(
            b"ERROR: Failed to decrypt with DPAPI"
        ));
        assert!(!yt_dlp_cookie_db_failure(b"ERROR: Unsupported URL"));
    }

    #[test]
    fn yt_dlp_probe_failure_is_detected() {
        let stderr = b"ERROR: Postprocessing: WARNING: unable to obtain file audio codec with ffprobe";
        assert!(yt_dlp_extract_audio_probe_failed(stderr));
        assert!(!yt_dlp_extract_audio_probe_failed(b"ERROR: unsupported URL"));
    }

    #[test]
    fn yt_dlp_retry_args_use_best_audio_format() {
        let args = build_yt_dlp_download_args(
            "https://vt.tiktok.com/example",
            "C:/tmp/v2t-%(id)s.%(ext)s",
            None,
            None,
            false,
            Some(DownloadedAudioFormat::M4a),
            Some(YT_DLP_RETRY_BEST_AUDIO_FORMAT),
            None,
            CONFIG,
        );
        assert!(!args.iter().any(|a| a == "-x"));
        assert!(!args.iter().any(|a| a == "--audio-format"));
        assert!(!args.iter().any(|a| a == "--audio-quality"));
        let f_pos = args.iter().position(|a| a == "-f").expect("-f flag");
        assert_eq!(args.get(f_pos + 1).map(String::as_str), Some("ba/b"));
    }

    #[test]
    fn tiktok_is_recognised_by_host_only() {
        for url in [
            "https://example.com/watch?ref=tiktok.com",
            "https://nottiktok.com/@u/video/1",
            "https://tiktok.com.example.net/@u/video/1",
        ] {
            assert!(!is_tiktok_url(url), "{url}");
        }
        assert!(is_tiktok_url("HTTPS://TikTok.com/@u/video/1"));
        assert!(is_tiktok_url("vm.tiktok.com/abc"));
        assert!(!crate::yt_dlp_metadata::is_single_item_url(
            "https://example.com/?u=tiktok.com/video/1"
        ));
    }

    #[test]
    fn is_tiktok_url_detects_short_links() {
        assert!(is_tiktok_url("https://vt.tiktok.com/ZSQXqHkn8"));
        assert!(is_tiktok_url("https://vm.tiktok.com/abc"));
        assert!(is_tiktok_url("https://www.tiktok.com/@user/video/1"));
        assert!(!is_tiktok_url("https://youtube.com/watch?v=x"));
    }

    #[test]
    fn tiktok_initial_args_use_h264_format_not_extract_audio() {
        let args = build_yt_dlp_download_args(
            "https://vt.tiktok.com/example",
            "C:/tmp/v2t-%(id)s.%(ext)s",
            None,
            None,
            false,
            None,
            Some(YT_DLP_TIKTOK_H264_FORMAT),
            None,
            CONFIG,
        );
        assert!(!args.iter().any(|a| a == "-x"));
        assert!(args.windows(2).any(|w| w[0] == "-f" && w[1].contains("avc1")));
    }

    #[test]
    fn ffmpeg_stderr_indicates_audio_detects_stream_line() {
        let stderr = "  Stream #0:0[0x2](und): Video: hevc\n  Stream #0:1(und): Audio: aac (LC)";
        assert!(ffmpeg_stderr_indicates_audio(stderr));
        assert!(!ffmpeg_stderr_indicates_audio(
            "  Stream #0:0[0x2](und): Video: hevc (Main)"
        ));
    }

    #[test]
    fn yt_dlp_merge_retry_args_include_merge_format() {
        let args = build_yt_dlp_download_args(
            "https://vt.tiktok.com/example",
            "C:/tmp/v2t-%(id)s.%(ext)s",
            None,
            None,
            false,
            None,
            Some(YT_DLP_RETRY_MERGE_FORMAT),
            Some("mp4"),
            CONFIG,
        );
        assert!(args.windows(2).any(|w| w[0] == "-f" && w[1] == "bv*+ba/b"));
        assert!(args.windows(2).any(|w| w[0] == "--merge-output-format" && w[1] == "mp4"));
    }
}
