//! Save the audio extracted during transcription to the user's output folder.
//!
//! Two code paths:
//! - **URL** — the first yt-dlp pass (`-x`) already produced an audio file in the temp
//!   work dir. When the user picked `mp3` or `m4a`, yt-dlp converted in place via
//!   `--audio-format` (see `pipeline::prepare_media_audio`); otherwise the container
//!   is whatever bestaudio gave us (`m4a` / `opus` / `webm` / …). We just copy.
//! - **Local video** — we invoke ffmpeg ourselves. `Original` uses `-c:a copy` plus
//!   `ffprobe` to pick a matching container; `mp3` / `m4a` re-encode.
//!
//! Errors here are **non-fatal** — the caller logs them and continues transcription.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::output_names::temp_path_in;
use crate::pipeline::{run_cmd, tail_stderr};
use crate::settings::DownloadedAudioFormat;

const FFPROBE_TIMEOUT: Duration = Duration::from_secs(30);
const FFMPEG_AUDIO_TIMEOUT: Duration = Duration::from_secs(600);

/// Runs ffmpeg for the local-video audio save. Production uses [`SystemFfmpeg`].
#[async_trait::async_trait]
pub trait FfmpegRun: Send + Sync {
    async fn run(
        &self,
        ffmpeg: &Path,
        args: &[String],
        cancel: &CancellationToken,
    ) -> Result<(), String>;
}

/// Runs the real ffmpeg binary.
pub struct SystemFfmpeg;

#[async_trait::async_trait]
impl FfmpegRun for SystemFfmpeg {
    async fn run(
        &self,
        ffmpeg: &Path,
        args: &[String],
        cancel: &CancellationToken,
    ) -> Result<(), String> {
        let out = run_cmd(ffmpeg, args, FFMPEG_AUDIO_TIMEOUT, cancel).await?;
        if !out.status.success() {
            return Err(format!(
                "ffmpeg audio extract failed (exit {}): {}",
                out.status.code().unwrap_or(-1),
                tail_stderr(&out.stderr)
            ));
        }
        Ok(())
    }
}

/// Copy a file verbatim to a short temp file in `dir` (created if needed) with
/// extension `ext`. The caller moves it onto its final name, so a failure leaves any
/// previous file untouched.
pub fn copy_to_temp(src: &Path, dir: &Path, ext: &str) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|e| format!("create audio dir: {e}"))?;
    let temp = temp_path_in(dir, ext);
    if let Err(e) = fs::copy(src, &temp) {
        let _ = fs::remove_file(&temp);
        return Err(format!("copy audio: {e}"));
    }
    Ok(temp)
}

/// Container extension for a given audio codec returned by ffprobe. `None` means
/// "no clean stream-copy target — re-encode instead".
fn container_ext_for_codec(codec: &str) -> Option<&'static str> {
    match codec.trim().to_lowercase().as_str() {
        "aac" => Some("m4a"),
        "mp3" => Some("mp3"),
        "opus" => Some("opus"),
        "vorbis" => Some("ogg"),
        "flac" => Some("flac"),
        "pcm_s16le" | "pcm_s24le" | "pcm_s32le" | "pcm_f32le" => Some("wav"),
        _ => None,
    }
}

/// Ask ffprobe for the first audio stream's codec name.
async fn probe_audio_codec(
    ffprobe: &Path,
    input: &Path,
    cancel: &CancellationToken,
) -> Result<String, String> {
    let args: Vec<String> = vec![
        "-v".into(),
        "error".into(),
        "-select_streams".into(),
        "a:0".into(),
        "-show_entries".into(),
        "stream=codec_name".into(),
        "-of".into(),
        "default=nw=1:nk=1".into(),
        input.to_string_lossy().into_owned(),
    ];
    let out = run_cmd(ffprobe, &args, FFPROBE_TIMEOUT, cancel).await?;
    if !out.status.success() {
        return Err(format!(
            "ffprobe failed (exit {}): {}",
            out.status.code().unwrap_or(-1),
            tail_stderr(&out.stderr)
        ));
    }
    let codec = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if codec.is_empty() {
        return Err("ffprobe returned empty codec name (no audio track?)".to_string());
    }
    Ok(codec)
}

/// Extract the audio track from a local video file. ffmpeg writes a short temp file
/// in `dest_dir`; `publish(ext, temp)` then moves it onto its final name (and removes
/// it on failure). Returns the path actually written (with the ext chosen by codec /
/// user).
#[allow(clippy::too_many_arguments)]
pub async fn extract_audio_from_local_video(
    run: &dyn FfmpegRun,
    ffmpeg: &Path,
    ffprobe: Option<&Path>,
    input: &Path,
    dest_dir: &Path,
    format: DownloadedAudioFormat,
    publish: impl FnOnce(&str, &Path) -> Result<PathBuf, String>,
    cancel: &CancellationToken,
) -> Result<PathBuf, String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("create audio dir: {e}"))?;

    // Ext + codec args tuple: (target_ext, extra ffmpeg args after `-vn`).
    let (ext, codec_args): (String, Vec<String>) = match format {
        DownloadedAudioFormat::Mp3 => (
            "mp3".to_string(),
            vec![
                "-c:a".into(),
                "libmp3lame".into(),
                "-q:a".into(),
                "2".into(),
            ],
        ),
        DownloadedAudioFormat::M4a => (
            "m4a".to_string(),
            vec!["-c:a".into(), "aac".into(), "-q:a".into(), "2".into()],
        ),
        DownloadedAudioFormat::Original => {
            let codec = match ffprobe {
                Some(ffp) => probe_audio_codec(ffp, input, cancel).await.ok(),
                None => None,
            };
            match codec.as_deref().and_then(container_ext_for_codec) {
                Some(e) => (e.to_string(), vec!["-c:a".into(), "copy".into()]),
                // Unknown codec or no ffprobe: fall back to m4a AAC re-encode.
                None => (
                    "m4a".to_string(),
                    vec!["-c:a".into(), "aac".into(), "-q:a".into(), "2".into()],
                ),
            }
        }
    };

    if cancel.is_cancelled() {
        return Err(crate::pipeline::JOB_CANCELLED_MSG.to_string());
    }

    // ffmpeg writes a temp file; Stop or an error leaves any previous file as it was.
    let temp = temp_path_in(dest_dir, &ext);

    let mut args: Vec<String> = vec![
        "-y".into(),
        "-i".into(),
        input.to_string_lossy().into_owned(),
        "-vn".into(),
    ];
    args.extend(codec_args);
    args.push(temp.to_string_lossy().into_owned());

    if let Err(e) = run.run(ffmpeg, &args, cancel).await {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }
    if cancel.is_cancelled() {
        if let Err(e) = fs::remove_file(&temp) {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!("Could not remove temporary audio {}: {e}", temp.display());
            }
        }
        return Err(crate::pipeline::JOB_CANCELLED_MSG.to_string());
    }
    if !temp.is_file() {
        return Err(format!("ffmpeg did not create {}", temp.display()));
    }
    publish(&ext, &temp)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct StopAfterWrite;

    #[async_trait::async_trait]
    impl FfmpegRun for StopAfterWrite {
        async fn run(
            &self,
            _ffmpeg: &Path,
            args: &[String],
            cancel: &CancellationToken,
        ) -> Result<(), String> {
            fs::write(args.last().unwrap(), b"audio").unwrap();
            cancel.cancel();
            Ok(())
        }
    }

    #[tokio::test]
    async fn stop_after_audio_extraction_does_not_publish() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = CancellationToken::new();
        let result = extract_audio_from_local_video(
            &StopAfterWrite,
            Path::new("fake-ffmpeg"),
            None,
            Path::new("input.mp4"),
            dir.path(),
            DownloadedAudioFormat::M4a,
            |_, temp| {
                let dest = dir.path().join("published.m4a");
                fs::rename(temp, &dest).unwrap();
                Ok(dest)
            },
            &cancel,
        )
        .await;
        assert_eq!(result, Err(crate::pipeline::JOB_CANCELLED_MSG.to_string()));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn container_ext_known_codecs() {
        assert_eq!(container_ext_for_codec("aac"), Some("m4a"));
        assert_eq!(container_ext_for_codec("AAC"), Some("m4a"));
        assert_eq!(container_ext_for_codec(" mp3 "), Some("mp3"));
        assert_eq!(container_ext_for_codec("opus"), Some("opus"));
        assert_eq!(container_ext_for_codec("vorbis"), Some("ogg"));
        assert_eq!(container_ext_for_codec("flac"), Some("flac"));
        assert_eq!(container_ext_for_codec("pcm_s16le"), Some("wav"));
    }

    #[test]
    fn container_ext_unknown_codec_none() {
        assert_eq!(container_ext_for_codec(""), None);
        assert_eq!(container_ext_for_codec("dts"), None);
        assert_eq!(container_ext_for_codec("ac3"), None);
    }

    #[test]
    fn copy_creates_parent_dirs() {
        let tmp = std::env::temp_dir().join("v2t-audio-save-test");
        let _ = std::fs::remove_dir_all(&tmp);
        let src = tmp.join("src.bin");
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(&src, b"hello").unwrap();
        let temp = copy_to_temp(&src, &tmp.join("nested"), "m4a").unwrap();
        assert_eq!(temp.parent().unwrap(), tmp.join("nested"));
        assert_eq!(temp.extension().unwrap(), "m4a");
        assert_eq!(std::fs::read(&temp).unwrap(), b"hello");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
