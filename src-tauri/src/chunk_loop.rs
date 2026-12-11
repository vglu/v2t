//! The chunk layout and cut of a long track (card 15, design-15 section 3.2).
//!
//! A track that is too long for one pass is cut into chunks. The HTTP and the
//! local whisper engine cut it the same way; only the engine decodes a chunk.
//! This module owns the layout (where each chunk starts and how long it is)
//! and the cut (ffmpeg, behind the [`ChunkCutter`] seam so that the loop can be
//! tested without ffmpeg).

use std::path::Path;

use tokio_util::sync::CancellationToken;

use crate::pipeline;
use crate::timed_transcript::{secs_to_ms, CHUNK_OVERLAP_SECS};
use crate::transcribe::{CHUNK_SECS, FFMPEG_CHUNK_TIMEOUT, MAX_UPLOAD_BYTES, PCM_BYTES_PER_SEC};

/// One chunk of the track.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ChunkSpec {
    pub index: u32,
    /// The start in seconds, accumulated as `start += step` (not `index * step`)
    /// so that the `-ss` string and `start_ms` stay what they have always been.
    pub start_secs: f64,
    pub start_ms: u64,
    /// The length the chunk is cut to: a window, or what is left of the track.
    pub duration_ms: u64,
}

/// Whether and how a track is cut.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ChunkLayout {
    /// False: one pass over the whole track, `chunks` is empty.
    pub split: bool,
    /// The length of the track in seconds (at least one second).
    pub duration_sec: f64,
    pub chunks: Vec<ChunkSpec>,
    /// The loop's safety limit. The layout never reaches it.
    pub max_chunks: u32,
}

/// The layout of a track of `payload_bytes` PCM bytes. A track is cut when it
/// exceeds the upload cap, and, for WebVTT, when it is longer than one window:
/// one pass over 8-12 minutes of audio often loses the last minutes.
pub(crate) fn chunk_layout(payload_bytes: u64, export_webvtt: bool) -> ChunkLayout {
    let duration_sec = (payload_bytes as f64 / PCM_BYTES_PER_SEC as f64).max(1.0);
    let split =
        payload_bytes > MAX_UPLOAD_BYTES || (export_webvtt && duration_sec > CHUNK_SECS + 0.5);
    let step = if export_webvtt {
        CHUNK_SECS - CHUNK_OVERLAP_SECS
    } else {
        CHUNK_SECS
    };
    let max_chunks = ((duration_sec / step).ceil() as u32).saturating_add(4);
    let mut chunks = Vec::new();
    if split {
        let mut start = 0.0f64;
        let mut index = 0u32;
        while start < duration_sec - 0.05 {
            chunks.push(ChunkSpec {
                index,
                start_secs: start,
                start_ms: secs_to_ms(start),
                duration_ms: secs_to_ms((duration_sec - start).min(CHUNK_SECS)),
            });
            start += step;
            index += 1;
        }
    }
    ChunkLayout {
        split,
        duration_sec,
        chunks,
        max_chunks,
    }
}

/// Seam: write chunk `spec` of the track to `out` (ffmpeg in production).
pub(crate) trait ChunkCutter {
    async fn cut_chunk(&mut self, spec: &ChunkSpec, out: &Path) -> Result<(), String>;
}

/// The ffmpeg arguments that cut `spec` out of `wav` into `out`.
pub(crate) fn ffmpeg_cut_args(wav: &Path, spec: &ChunkSpec, out: &Path) -> Vec<String> {
    vec![
        "-y".into(),
        "-ss".into(),
        format!("{:.3}", spec.start_secs),
        "-i".into(),
        wav.to_string_lossy().into_owned(),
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
        out.to_string_lossy().into_owned(),
    ]
}

/// Production [`ChunkCutter`]: ffmpeg.
pub(crate) struct FfmpegCutter<'a> {
    pub ffmpeg: &'a Path,
    pub wav: &'a Path,
    pub cancel: &'a CancellationToken,
    /// The text before the ffmpeg error tail when ffmpeg exits with a failure.
    pub cut_failure: &'static str,
}

impl ChunkCutter for FfmpegCutter<'_> {
    async fn cut_chunk(&mut self, spec: &ChunkSpec, out: &Path) -> Result<(), String> {
        let args = ffmpeg_cut_args(self.wav, spec, out);
        // A start-up, time-out or stop error passes as it is; only a failed exit
        // gets the prefix.
        let result = pipeline::run_cmd(self.ffmpeg, &args, FFMPEG_CHUNK_TIMEOUT, self.cancel).await?;
        if !result.status.success() {
            return Err(format!(
                "{}: {}",
                self.cut_failure,
                pipeline::tail_stderr(&result.stderr)
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "chunk_loop_tests.rs"]
mod chunk_loop_tests;
