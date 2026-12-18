//! The chunk layout and cut of a long track (card 15, design-15 section 3.2).
//!
//! A track that is too long for one pass is cut into chunks. The HTTP and the
//! local whisper engine cut it the same way; only the engine decodes a chunk.
//! This module owns the layout (where each chunk starts and how long it is)
//! and the cut (ffmpeg, behind the [`ChunkCutter`] seam so that the loop can be
//! tested without ffmpeg).

use std::path::{Path, PathBuf};

use tokio_util::sync::CancellationToken;

use crate::pipeline::{self, JOB_CANCELLED_MSG};
use crate::timed_transcript::{
    read_timed_checkpoint, secs_to_ms, write_timed_checkpoint, AsrDecodeRun, SegmentQualitySample,
    TimedTranscript, CHUNK_OVERLAP_SECS,
};
use crate::transcribe::{
    self, CHUNK_SECS, FFMPEG_CHUNK_TIMEOUT, MAX_UPLOAD_BYTES, PCM_BYTES_PER_SEC,
};
use crate::transcript_cleanup::{ChunkBody, DecodedChunk};
use crate::whisper_local;
use crate::word_log::{self, WordLog};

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
            return Err(cut_failed_text(self.cut_failure, &result.stderr));
        }
        Ok(())
    }
}

/// The error of an ffmpeg that exited with a failure: the profile's text, then the stderr tail.
pub(crate) fn cut_failed_text(cut_failure: &str, stderr: &[u8]) -> String {
    format!("{cut_failure}: {}", pipeline::tail_stderr(stderr))
}

/// Seam: decode one WAV chunk. Times are relative to the chunk; the result is raw.
/// `Err(JOB_CANCELLED_MSG)` stops the job; any other error text reaches the job as is.
pub(crate) trait ChunkDecoder {
    async fn decode_chunk(&mut self, wav: &Path, spec: &ChunkSpec) -> Result<ChunkDecode, String>;
}

/// What an engine returns for one chunk.
pub(crate) struct ChunkDecode {
    pub transcript: TimedTranscript,
    /// Decoder metrics of the chunk; empty for HTTP.
    pub samples: Vec<SegmentQualitySample>,
    /// The decoder runs that made the chunk (local whisper); empty for HTTP.
    pub runs: Vec<AsrDecodeRun>,
}

/// What happens to a result that arrives after Stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AfterStop {
    /// HTTP. A reply that arrived before the stop was seen is saved (it is paid
    /// for); a request in flight at the stop is cut off by the engine and its
    /// reply is lost, as before.
    KeepResult,
    /// Local whisper: a result that arrives after Stop is not saved (card 57).
    DropResult,
}

/// The file name of a chunk WAV in the work folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChunkFileName {
    /// `v2t-api-chunk-{i}.wav`
    Api,
    /// `v2t-whisper-{token}-chunk-{i}.wav`
    Whisper(String),
}

impl ChunkFileName {
    fn name(&self, index: u32) -> String {
        match self {
            Self::Api => format!("v2t-api-chunk-{index}.wav"),
            Self::Whisper(token) => format!("v2t-whisper-{token}-chunk-{index}.wav"),
        }
    }
}

/// The byte format of a chunk checkpoint and the rule that places a resumed chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CheckpointFormat {
    /// `chunk-{i}.json` with WebVTT (`TimedCheckpoint`), `chunk-{i}.txt` without.
    Http,
    /// `chunk-{i}.json` always (`WhisperCheckpoint`).
    LocalWhisper,
}

/// A chunk read back from its checkpoint.
pub(crate) struct ResumedChunk {
    pub chunk: DecodedChunk,
    pub runs: Vec<AsrDecodeRun>,
}

impl CheckpointFormat {
    pub(crate) fn path(self, dir: &Path, index: u32, export_webvtt: bool) -> PathBuf {
        match self {
            Self::Http => transcribe::api_chunk_checkpoint_path(dir, index, export_webvtt),
            Self::LocalWhisper => whisper_local::whisper_chunk_checkpoint_path(dir, index),
        }
    }

    /// The saved chunk, placed by the format's own offset rule; the length is
    /// always the layout's. A file that is not usable is a miss (`None`): the
    /// chunk is decoded again.
    ///
    /// | format | offset |
    /// |---|---|
    /// | HTTP, WebVTT | the stored one if above 0, else the layout's |
    /// | HTTP, plain | the layout's |
    /// | local | the stored one, always |
    pub(crate) fn read(
        self,
        path: &Path,
        spec: &ChunkSpec,
        export_webvtt: bool,
    ) -> Result<Option<ResumedChunk>, String> {
        match self {
            Self::Http => {
                if export_webvtt {
                    let Some((stored_start, saved)) = read_timed_checkpoint(path)? else {
                        return Ok(None);
                    };
                    let offset = if stored_start > 0 {
                        stored_start
                    } else {
                        spec.start_ms
                    };
                    Ok(Some(ResumedChunk {
                        chunk: DecodedChunk {
                            start_ms: offset,
                            duration_ms: spec.duration_ms,
                            body: ChunkBody::Timed(saved),
                            samples: Vec::new(),
                        },
                        runs: Vec::new(),
                    }))
                } else {
                    // The times of the record, saved beside the text (card 168).
                    // A missing or unreadable file only costs the times.
                    let shadow = transcribe::read_times_checkpoint(path);
                    Ok(transcribe::read_plain_checkpoint(path)?.map(|text| ResumedChunk {
                        chunk: DecodedChunk {
                            start_ms: spec.start_ms,
                            duration_ms: spec.duration_ms,
                            body: ChunkBody::Plain { text, shadow },
                            samples: Vec::new(),
                        },
                        runs: Vec::new(),
                    }))
                }
            }
            Self::LocalWhisper => {
                whisper_local::read_resumed_chunk(path, export_webvtt, spec.duration_ms)
            }
        }
    }

    pub(crate) fn write(
        self,
        path: &Path,
        spec: &ChunkSpec,
        decode: &ChunkDecode,
        export_webvtt: bool,
    ) -> Result<(), String> {
        match self {
            Self::Http => {
                if export_webvtt {
                    write_timed_checkpoint(path, &decode.transcript, spec.start_ms)
                } else {
                    // The times go first: a chunk with a `.txt` has them if it ever had.
                    transcribe::write_times_checkpoint(path, &decode.transcript.segments)?;
                    crate::settings_file::write_atomic(path, decode.transcript.text.as_bytes())
                        .map_err(|e| format!("write checkpoint: {e}"))
                }
            }
            Self::LocalWhisper => whisper_local::write_chunk_checkpoint(
                path,
                &decode.transcript,
                spec.start_ms,
                &decode.runs,
                export_webvtt,
            ),
        }
    }
}

/// The engine-specific data of the loop.
#[derive(Debug, Clone)]
pub(crate) struct ChunkingProfile {
    pub format: CheckpointFormat,
    pub chunk_file: ChunkFileName,
    /// The text before the ffmpeg error tail when the cut fails.
    pub cut_failure: &'static str,
    /// The error of the loop's safety limit (never reached by the layout).
    pub split_limit: &'static str,
    pub after_stop: AfterStop,
}

impl ChunkingProfile {
    pub(crate) fn http() -> Self {
        Self {
            format: CheckpointFormat::Http,
            chunk_file: ChunkFileName::Api,
            cut_failure: "ffmpeg chunk failed",
            split_limit: "Chunk split safety limit exceeded",
            after_stop: AfterStop::KeepResult,
        }
    }

    pub(crate) fn local(job_token: &str) -> Self {
        Self {
            format: CheckpointFormat::LocalWhisper,
            chunk_file: ChunkFileName::Whisper(job_token.to_string()),
            cut_failure: "ffmpeg whisper chunk failed",
            split_limit: "Whisper chunk split safety limit exceeded",
            after_stop: AfterStop::DropResult,
        }
    }
}

pub(crate) struct SplitRun<'a> {
    pub layout: &'a ChunkLayout,
    pub profile: ChunkingProfile,
    pub export_webvtt: bool,
    /// Where the chunk WAVs go.
    pub work_dir: &'a Path,
    pub checkpoint_dir: &'a Path,
    pub cancel: &'a CancellationToken,
}

/// The chunks of a track, raw and in order, and the decoder runs behind them.
pub(crate) struct SplitOutcome {
    pub chunks: Vec<DecodedChunk>,
    pub runs: Vec<AsrDecodeRun>,
}

/// Cuts the track chunk by chunk, resumes from checkpoints and decodes the rest.
///
/// For every chunk: stop? -> a checkpoint? (used, nothing else runs) -> cut ->
/// decode -> stop? (when the profile drops results) -> write the checkpoint ->
/// keep the chunk -> remove its WAV. A result is saved before the loop goes to
/// the next chunk. The loop never removes checkpoints: the job does that, after
/// the transcript is written, so a failure while publishing costs no new
/// decode (or payment).
pub(crate) async fn run_split<C: ChunkCutter, D: ChunkDecoder>(
    run: SplitRun<'_>,
    cutter: &mut C,
    decoder: &mut D,
) -> Result<SplitOutcome, String> {
    let SplitRun {
        layout,
        profile,
        export_webvtt,
        work_dir,
        checkpoint_dir,
        cancel,
    } = run;
    std::fs::create_dir_all(checkpoint_dir).map_err(|e| format!("create checkpoint dir: {e}"))?;
    let mut chunks: Vec<DecodedChunk> = Vec::new();
    let mut runs: Vec<AsrDecodeRun> = Vec::new();

    for spec in &layout.chunks {
        let index = spec.index;
        if cancel.is_cancelled() {
            return Err(JOB_CANCELLED_MSG.to_string());
        }
        if index >= layout.max_chunks {
            return Err(profile.split_limit.to_string());
        }

        let checkpoint = profile.format.path(checkpoint_dir, index, export_webvtt);
        if let Some(resumed) = profile.format.read(&checkpoint, spec, export_webvtt)? {
            // Card 145: its words are not saved, and no other chunk may give them.
            match &resumed.chunk.body {
                ChunkBody::Timed(saved) => {
                    word_log::heard(WordLog::default(), resumed.chunk.start_ms, &saved.segments);
                }
                ChunkBody::Plain {
                    shadow: Some(segments),
                    ..
                } => word_log::heard(WordLog::default(), resumed.chunk.start_ms, segments),
                ChunkBody::Plain { .. } => {}
            }
            runs.extend(resumed.runs);
            chunks.push(resumed.chunk);
            continue;
        }

        let chunk_path = work_dir.join(profile.chunk_file.name(index));
        cutter.cut_chunk(spec, &chunk_path).await?;
        let (decode, words) =
            word_log::capture(decoder.decode_chunk(&chunk_path, spec)).await;
        let decode = decode?;
        if profile.after_stop == AfterStop::DropResult && cancel.is_cancelled() {
            return Err(JOB_CANCELLED_MSG.to_string());
        }
        profile
            .format
            .write(&checkpoint, spec, &decode, export_webvtt)?;
        let ChunkDecode {
            transcript,
            samples,
            runs: chunk_runs,
        } = decode;
        runs.extend(chunk_runs);
        word_log::heard(words, spec.start_ms, &transcript.segments);
        chunks.push(DecodedChunk {
            start_ms: spec.start_ms,
            duration_ms: spec.duration_ms,
            body: whisper_local::chunk_body(transcript, export_webvtt),
            samples,
        });
        let _ = std::fs::remove_file(&chunk_path);
    }
    Ok(SplitOutcome { chunks, runs })
}

/// Removes the chunk checkpoints of a track (either engine, either format, and
/// the single-pass one) and then the folder if it is empty. Called by the job
/// only, after the transcript pair is written.
pub(crate) fn cleanup_chunk_checkpoints(checkpoint_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(checkpoint_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("chunk-") && (name.ends_with(".txt") || name.ends_with(".json")) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let _ = std::fs::remove_dir(checkpoint_dir);
}

#[cfg(test)]
#[path = "chunk_loop_tests.rs"]
mod chunk_loop_tests;

#[cfg(test)]
#[path = "chunk_loop_suite_tests.rs"]
mod chunk_loop_suite_tests;
