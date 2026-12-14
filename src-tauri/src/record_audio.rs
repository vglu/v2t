//! The compact audio copy of a record (card 150, design §5): AAC-LC, mono,
//! 16 kHz, 32 kbit/s in `.m4a`, made inside the job that made the record. It is
//! an extra of a job that already succeeded: every failure here, Stop included,
//! is a journal line at most and never the job's error.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::audio_save::{FfmpegRun, SystemFfmpeg};
use crate::net_pacing::{extract_host, HostGate, PacingConfig};
use crate::pipeline::{
    build_yt_dlp_record_audio_args, emit_pipeline_text, format_yt_dlp_fail, run_yt_dlp_streaming,
    yt_dlp_cookie_db_failure,
};
use crate::progress::SinkHandle;
use crate::record_store::Records;
use crate::yt_dlp_args::YtDlpConfigFiles;
use crate::yt_dlp_error::{classify, DownloadFailureKind};

const DOWNLOAD_HEARTBEAT: Duration = Duration::from_secs(120);

/// What the copy is made from and by what.
pub(crate) struct AudioSource<'a> {
    /// The normalized WAV recognition heard, or the downloaded audio of a link.
    pub input: &'a Path,
    pub ffmpeg: &'a Path,
    pub run: &'a dyn FfmpegRun,
    pub cancel: &'a CancellationToken,
}

/// Encodes beside the input and hands the finished file to the record.
pub(crate) async fn keep(
    records: &Records,
    sink: &SinkHandle,
    job_id: &str,
    record: &str,
    copy: AudioSource<'_>,
) {
    if let Err(reason) = made(records, record, copy).await {
        not_saved(sink, job_id, &reason);
    }
}

async fn made(records: &Records, record: &str, copy: AudioSource<'_>) -> Result<(), String> {
    let temp = copy.input.with_extension("record.m4a");
    let saved = match copy
        .run
        .run(copy.ffmpeg, &encode_args(copy.input, &temp), copy.cancel)
        .await
    {
        Ok(()) => records.attach_audio(record, &temp),
        Err(e) => Err(e),
    };
    // Gone when it was moved into the record.
    let _ = fs::remove_file(&temp);
    saved
}

fn not_saved(sink: &SinkHandle, job_id: &str, reason: &str) {
    emit_pipeline_text(
        sink,
        job_id,
        "record",
        &format!("This record has no saved audio: {reason}"),
    );
}

fn encode_args(input: &Path, output: &Path) -> Vec<String> {
    let mut args = vec!["-y".to_string(), "-i".to_string()];
    args.push(input.to_string_lossy().into_owned());
    args.extend(
        [
            "-vn",
            "-map",
            "0:a:0",
            "-c:a",
            "aac",
            "-b:a",
            "32k",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-threads",
            "4",
            "-movflags",
            "+faststart",
        ]
        .map(String::from),
    );
    args.push(output.to_string_lossy().into_owned());
    args
}

/// The link whose text came from site subtitles, and how to ask for its sound.
pub(crate) struct Link<'a> {
    pub yt_dlp: &'a Path,
    pub url: &'a str,
    pub cookies: Option<&'a str>,
    pub js: Option<&'a str>,
    pub config_files: YtDlpConfigFiles,
    pub gate: Option<&'a HostGate>,
    pub pacing: Option<&'a PacingConfig>,
}

/// The most the download of the sound may hold up a job whose text is written.
pub(crate) const DOWNLOAD_LIMIT: Duration = Duration::from_secs(600);

/// Downloads only the sound of the link and keeps its copy. `ffmpeg` is `None`
/// when none was found: then nothing is asked of the site.
pub(crate) async fn keep_from_link(
    records: &Records,
    sink: &SinkHandle,
    job_id: &str,
    record: &str,
    link: Link<'_>,
    ffmpeg: Option<&Path>,
    cancel: &CancellationToken,
    limit: Duration,
) {
    let Some(ffmpeg) = ffmpeg else {
        return not_saved(sink, job_id, "ffmpeg not found");
    };
    let host = extract_host(link.url);
    if let Some(said) = link.gate.and_then(|gate| gate.optional_refused(&host)) {
        let reason = format!(
            "not asked: {host} refused an earlier audio download [{said}]; \
             skipped until the app is restarted"
        );
        return not_saved(sink, job_id, &reason);
    }
    // Removed on drop; the start-up cleanup takes what a crash leaves.
    let dir = match tempfile::Builder::new().prefix("v2t-subs-").tempdir() {
        Ok(dir) => dir,
        Err(e) => return not_saved(sink, job_id, &e.to_string()),
    };
    // Its own phase: the screen says that the text is saved already.
    emit_pipeline_text(sink, job_id, "record-audio", "Downloading audio for the record…");
    let stop = cancel.child_token();
    let request = download(sink, job_id, &link, dir.path(), &stop);
    tokio::pin!(request);
    let downloaded = tokio::select! {
        result = &mut request => result,
        () = tokio::time::sleep(limit) => {
            // The runner ends its processes when its token is cancelled.
            stop.cancel();
            let _ = request.await;
            Err(format!("the download took longer than {} s", limit.as_secs()))
        }
    };
    match downloaded {
        Ok(input) => {
            let copy = AudioSource {
                input: &input,
                ffmpeg,
                run: &SystemFfmpeg,
                cancel,
            };
            keep(records, sink, job_id, record, copy).await;
        }
        Err(reason) => not_saved(sink, job_id, &reason),
    }
}

/// The downloaded audio file in `dir`.
async fn download(
    sink: &SinkHandle,
    job_id: &str,
    link: &Link<'_>,
    dir: &Path,
    cancel: &CancellationToken,
) -> Result<PathBuf, String> {
    let template = dir
        .join("audio.%(ext)s")
        .to_str()
        .ok_or("the temporary folder is not valid UTF-8")?
        .replace('\\', "/");
    let ask = |cookies| {
        build_yt_dlp_record_audio_args(link.url, &template, link.js, cookies, link.config_files)
    };
    let host = &extract_host(link.url);
    // The gate is waited for, but the result of this optional request is not
    // reported to it: a refusal must not slow down the jobs that follow.
    let run = |args: crate::yt_dlp_args::YtDlpArgs| async move {
        if let (Some(gate), Some(pacing)) = (link.gate, link.pacing) {
            gate.acquire(host, pacing, cancel).await?;
        }
        run_yt_dlp_streaming(
            link.yt_dlp,
            &args,
            DOWNLOAD_HEARTBEAT,
            cancel,
            Some((sink, job_id)),
            "yt-dlp-record-audio",
        )
        .await
    };
    let mut out = run(ask(link.cookies)).await?;
    if !out.status.success() && link.cookies.is_some() && yt_dlp_cookie_db_failure(&out.stderr) {
        out = run(ask(None)).await?;
    }
    if !out.status.success() {
        let failed = format_yt_dlp_fail(out.status.code().unwrap_or(-1), &out.stderr);
        let kind = classify(&out.stderr);
        if let (
            Some(gate),
            DownloadFailureKind::RateLimited
            | DownloadFailureKind::BotCheck
            | DownloadFailureKind::IpBlocked,
        ) = (link.gate, &kind)
        {
            gate.refuse_optional(host, kind.label());
            return Err(format!(
                "{failed}\nAudio downloads from {host} are skipped until the app is restarted."
            ));
        }
        return Err(failed);
    }
    fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.is_file() && path.extension().is_some_and(|e| e != "part"))
        .ok_or_else(|| "yt-dlp produced no audio file".to_string())
}

#[cfg(test)]
#[path = "record_audio_tests.rs"]
pub(crate) mod tests;
