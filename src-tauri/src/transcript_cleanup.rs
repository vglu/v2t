//! Transcript cleanup (card 14): local whisper chunks in, final transcript and
//! quality report out.
//!
//! [`clean_transcript`] puts the chunks on the track timeline, merges them,
//! collapses loops across chunk boundaries, re-decodes lost spans and reports
//! quality. [`clean_transcript_without_redecode`] is the same without the
//! re-decode (plain text, no WebVTT). Decoding a range is a seam
//! ([`RangeDecoder`]); the whisper adapter cuts the clip with ffmpeg and runs
//! whisper-cli on it.
//!
//! The decoder hands back raw results: the module collapses each chunk and each
//! re-decoded clip, and cuts each timed chunk to its length. Lost spans are
//! still marker text until step M3.

use tokio_util::sync::CancellationToken;

use crate::pipeline::JOB_CANCELLED_MSG;
use crate::timed_transcript::{
    clip_segments_to_range, collapse_hallucination_loops, collect_loop_recovery_targets,
    compute_asr_vad_quality, format_hms_secs, has_hallucination_loops,
    merge_overlapping_chunk_transcripts, plain_text_from_segments, replace_time_range,
    require_timed_segments_for_export, secs_to_ms, shift_segments_by_ms, summarize_cue_quality,
    unrecoverable_span_segments, validate_segments_against_media_duration, AsrCueQuality,
    AsrLoopQuality,
    AsrVadQuality, LoopSpan, SegmentQualitySample, TimedSegment, TimedTranscript,
    CHUNK_OVERLAP_SECS, LOOP_RETRY_MARGIN_MS, LOOP_SPAN_MAX_RETRIES,
};

/// One piece of a track as the local decoder returned it.
pub(crate) struct DecodedChunk {
    /// Actual ffmpeg `-ss` of the piece on the track timeline.
    pub start_ms: u64,
    /// Audio length of the piece: timed cues are cut to it.
    pub duration_ms: u64,
    pub body: ChunkBody,
    /// Chunk-relative decoder metrics; empty for a chunk resumed from a checkpoint.
    pub samples: Vec<SegmentQualitySample>,
}

pub(crate) enum ChunkBody {
    /// WebVTT export: timed cues (or text only, when the decoder gave no usable times).
    Timed(TimedTranscript),
    /// No WebVTT export: text only, collapsed line by line.
    Plain(String),
}

pub(crate) struct CleanupRequest<'a> {
    /// In track order. A single chunk is a single pass: no merge and no second collapse.
    pub chunks: Vec<DecodedChunk>,
    /// End of the recording, bounds the re-decode windows (`max(0.001 s)`).
    pub media_end_ms: u64,
    /// Length used for `asrVad` total minutes (`max(1.0 s)`).
    pub total_ms: u64,
    pub vad_enabled: bool,
    pub vad_model_file: Option<String>,
    pub cancel: &'a CancellationToken,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct QualityReport {
    pub loops: AsrLoopQuality,
    pub vad: AsrVadQuality,
    pub cue_quality: AsrCueQuality,
}

/// The cleaned transcript and its quality report.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CleanTranscript {
    transcript: TimedTranscript,
    report: QualityReport,
}

impl CleanTranscript {
    pub(crate) fn render(&self) -> TimedTranscript {
        self.transcript.clone()
    }

    pub(crate) fn report(&self) -> &QualityReport {
        &self.report
    }
}

/// A clip window shorter than this (or empty) is not re-decoded.
const MIN_CLIP_WINDOW_MS: u64 = 500;

/// One range of the track to decode on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ClipRequest {
    pub from_ms: u64,
    pub to_ms: u64,
    pub span_index: usize,
    pub attempt: u32,
}

/// What one attempt produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RangeDecode {
    /// Cues with times relative to `ClipRequest::from_ms`.
    Segments(Vec<TimedSegment>),
    /// This attempt is used up; the next one may run.
    Failed,
}

/// Stops the whole job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RangeAbort {
    Cancelled,
    Fatal(String),
}

/// Seam: decode a range of the track on its own (no previous-text carry, no VAD).
pub(crate) trait RangeDecoder {
    async fn decode_range(&mut self, clip: ClipRequest) -> Result<RangeDecode, RangeAbort>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CleanupError {
    Cancelled,
    Fatal(String),
    /// The chunks cannot be put together (same text as before this module).
    Invalid(String),
}

impl CleanupError {
    /// The job error text, as the pipeline reported it before this module.
    pub(crate) fn into_message(self) -> String {
        match self {
            CleanupError::Cancelled => JOB_CANCELLED_MSG.to_string(),
            CleanupError::Fatal(message) | CleanupError::Invalid(message) => message,
        }
    }
}

/// Progress worth telling the user. [`CleanupNote::message`] is the only place
/// the wording lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CleanupNote {
    ChunkCollapsed { runs: u32, lost_ms: u64 },
    MergedCollapsed { runs: u32, lost_ms: u64 },
    RecoveryStarted { spans: usize },
    SpanRetry { index: usize, attempt: u32, attempts: u32, target: LoopSpan },
    PostRecoveryCollapsed { runs: u32 },
}

impl CleanupNote {
    pub(crate) fn message(&self) -> String {
        match *self {
            CleanupNote::ChunkCollapsed { runs, lost_ms } => format!(
                "Collapsed {runs} ASR loop(s) (~{:.1} min marked lost)",
                lost_ms as f64 / 60_000.0
            ),
            CleanupNote::MergedCollapsed { runs, lost_ms } => format!(
                "Collapsed {runs} ASR loop(s) after merge (~{:.1} min marked lost)",
                lost_ms as f64 / 60_000.0
            ),
            CleanupNote::RecoveryStarted { spans } => format!(
                "ASR loop recovery: {spans} span(s) — re-decoding ±{}s clips…",
                LOOP_RETRY_MARGIN_MS / 1000
            ),
            CleanupNote::SpanRetry {
                index,
                attempt,
                attempts,
                target,
            } => format!(
                "Span {} retry {attempt}/{attempts}: {}–{} (±margin)",
                index + 1,
                format_hms_secs(target.from_ms),
                format_hms_secs(target.to_ms),
            ),
            CleanupNote::PostRecoveryCollapsed { runs } => {
                format!("Post-recovery collapse: {runs} remaining loop(s) marked lost")
            }
        }
    }
}

fn is_marker_text(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with("[lost ") || text.starts_with("[unrecoverable ")
}

/// Chunks in, final transcript and report out, with lost spans re-decoded
/// through `decoder` (WebVTT export).
pub(crate) async fn clean_transcript<D: RangeDecoder>(
    request: CleanupRequest<'_>,
    decoder: &mut D,
    note: &mut (dyn FnMut(CleanupNote) + Send),
) -> Result<CleanTranscript, CleanupError> {
    let (transcript, samples) = assemble(request.chunks, note)?;
    let (transcript, loops) =
        recover_lost_spans(transcript, request.media_end_ms, request.cancel, decoder, note)
            .await?;
    report(
        transcript,
        loops,
        &samples,
        request.total_ms,
        request.vad_enabled,
        request.vad_model_file,
        request.cancel,
    )
}

/// [`clean_transcript`] without range re-decode (plain text, no WebVTT export).
pub(crate) fn clean_transcript_without_redecode(
    request: CleanupRequest<'_>,
    note: &mut (dyn FnMut(CleanupNote) + Send),
) -> Result<CleanTranscript, CleanupError> {
    let (transcript, samples) = assemble(request.chunks, note)?;
    report(
        transcript,
        AsrLoopQuality::default(),
        &samples,
        request.total_ms,
        request.vad_enabled,
        request.vad_model_file,
        request.cancel,
    )
}

fn shift_quality_samples(
    samples: &[SegmentQualitySample],
    offset_ms: u64,
) -> Vec<SegmentQualitySample> {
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

/// Whisper pads the last cue past the audio it was given: drop cues that start
/// after the chunk, cut the ends of the others. Cue texts are left alone.
fn constrain_to_duration(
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

/// The chunk's transcript: loops collapsed, then timed cues cut to the chunk
/// length (collapse first: a loop cut by the chunk end would fall under the
/// detector's threshold).
fn chunk_transcript(
    chunk: DecodedChunk,
    note: &mut (dyn FnMut(CleanupNote) + Send),
) -> Result<TimedTranscript, CleanupError> {
    let (timed, transcript) = match chunk.body {
        ChunkBody::Timed(transcript) => (true, transcript),
        ChunkBody::Plain(text) => (false, TimedTranscript::plain_text_only(text)),
    };
    let transcript = collapse_with_note(transcript, note);
    if timed {
        constrain_to_duration(transcript, chunk.duration_ms).map_err(CleanupError::Invalid)
    } else {
        Ok(transcript)
    }
}

/// First collapse of one decode (a chunk or a re-decoded clip), told as
/// [`CleanupNote::ChunkCollapsed`].
fn collapse_with_note(
    transcript: TimedTranscript,
    note: &mut (dyn FnMut(CleanupNote) + Send),
) -> TimedTranscript {
    let (transcript, stats) = collapse_hallucination_loops(transcript);
    if stats.had_loops() {
        note(CleanupNote::ChunkCollapsed {
            runs: stats.collapsed_runs,
            lost_ms: stats.lost_ms,
        });
    }
    transcript
}

/// Puts the chunks on the track timeline: one chunk is taken as it is; several
/// are merged and collapsed again across their boundaries.
fn assemble(
    mut chunks: Vec<DecodedChunk>,
    note: &mut (dyn FnMut(CleanupNote) + Send),
) -> Result<(TimedTranscript, Vec<SegmentQualitySample>), CleanupError> {
    chunks.sort_by_key(|chunk| chunk.start_ms);
    let samples: Vec<SegmentQualitySample> = chunks
        .iter()
        .flat_map(|chunk| shift_quality_samples(&chunk.samples, chunk.start_ms))
        .collect();

    if chunks.len() == 1 {
        let chunk = chunks.pop().expect("one chunk");
        return Ok((chunk_transcript(chunk, note)?, samples));
    }

    let all_plain = chunks
        .iter()
        .all(|chunk| matches!(chunk.body, ChunkBody::Plain(_)));
    let mut placed = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        let start_ms = chunk.start_ms;
        placed.push((start_ms, chunk_transcript(chunk, note)?));
    }
    let merged = if all_plain {
        TimedTranscript::plain_text_only(
            placed
                .into_iter()
                .map(|(_, transcript)| transcript.text)
                .collect::<Vec<_>>()
                .join("\n\n"),
        )
    } else {
        merge_overlapping_chunk_transcripts(placed, secs_to_ms(CHUNK_OVERLAP_SECS))
            .map_err(CleanupError::Invalid)?
    };
    // Loops can span the merge.
    let (transcript, stats) = collapse_hallucination_loops(merged);
    if stats.had_loops() {
        note(CleanupNote::MergedCollapsed {
            runs: stats.collapsed_runs,
            lost_ms: stats.lost_ms,
        });
    }
    Ok((transcript, samples))
}

fn report(
    transcript: TimedTranscript,
    loops: AsrLoopQuality,
    samples: &[SegmentQualitySample],
    total_ms: u64,
    vad_enabled: bool,
    vad_model_file: Option<String>,
    cancel: &CancellationToken,
) -> Result<CleanTranscript, CleanupError> {
    let vad = compute_asr_vad_quality(&transcript, total_ms, vad_enabled, vad_model_file);
    let cue_quality = summarize_cue_quality(&transcript, samples);
    if cancel.is_cancelled() {
        return Err(CleanupError::Cancelled);
    }
    Ok(CleanTranscript {
        transcript,
        report: QualityReport {
            loops,
            vad,
            cue_quality,
        },
    })
}

/// For each loop or lost span: decode the span ±[`LOOP_RETRY_MARGIN_MS`] on its
/// own, up to [`LOOP_SPAN_MAX_RETRIES`] times, and splice an accepted clip in;
/// otherwise mark the span unrecoverable. Ends with a collapse pass so no raw
/// loop is left. `media_end_ms` bounds the clip windows.
async fn recover_lost_spans<D: RangeDecoder>(
    mut transcript: TimedTranscript,
    media_end_ms: u64,
    cancel: &CancellationToken,
    decoder: &mut D,
    note: &mut (dyn FnMut(CleanupNote) + Send),
) -> Result<(TimedTranscript, AsrLoopQuality), CleanupError> {
    if cancel.is_cancelled() {
        return Err(CleanupError::Cancelled);
    }
    let targets = collect_loop_recovery_targets(&transcript);
    if targets.is_empty() {
        return Ok((transcript, AsrLoopQuality::default()));
    }

    let mut quality = AsrLoopQuality {
        loop_spans_found: targets.len() as u32,
        ..Default::default()
    };
    note(CleanupNote::RecoveryStarted {
        spans: targets.len(),
    });

    for (span_index, span) in targets.into_iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(CleanupError::Cancelled);
        }
        let clip_from = span.from_ms.saturating_sub(LOOP_RETRY_MARGIN_MS);
        let clip_to = span
            .to_ms
            .saturating_add(LOOP_RETRY_MARGIN_MS)
            .min(media_end_ms);
        if clip_to <= clip_from + MIN_CLIP_WINDOW_MS {
            continue;
        }
        quality.minutes_retried += clip_to.saturating_sub(clip_from) as f64 / 60_000.0;

        let mut recovered: Option<Vec<TimedSegment>> = None;
        for attempt in 1..=LOOP_SPAN_MAX_RETRIES {
            if cancel.is_cancelled() {
                return Err(CleanupError::Cancelled);
            }
            note(CleanupNote::SpanRetry {
                index: span_index,
                attempt,
                attempts: LOOP_SPAN_MAX_RETRIES,
                target: span,
            });
            let answer = decoder
                .decode_range(ClipRequest {
                    from_ms: clip_from,
                    to_ms: clip_to,
                    span_index,
                    attempt,
                })
                .await;
            let segments = match answer {
                Err(RangeAbort::Cancelled) => return Err(CleanupError::Cancelled),
                Err(RangeAbort::Fatal(message)) => return Err(CleanupError::Fatal(message)),
                // A stop that came while the clip was decoded wins over its result.
                Ok(_) if cancel.is_cancelled() => return Err(CleanupError::Cancelled),
                Ok(RangeDecode::Failed) => continue,
                // The whole clip, before it is cut to the target: a loop that only
                // partly falls in the target would stay under the threshold.
                Ok(RangeDecode::Segments(segments)) => {
                    collapse_with_note(TimedTranscript::from_segments(segments), note).segments
                }
            };
            if let Some(accepted) = accept_clip(segments, clip_from, span) {
                recovered = Some(accepted);
                break;
            }
        }

        if cancel.is_cancelled() {
            return Err(CleanupError::Cancelled);
        }
        let span_min = span.duration_ms() as f64 / 60_000.0;
        let replacement = match recovered {
            Some(segments) => {
                quality.minutes_recovered += span_min;
                segments
            }
            None => {
                quality.minutes_unrecoverable += span_min;
                unrecoverable_span_segments(span.from_ms, span.to_ms)
            }
        };
        transcript = replace_time_range(transcript, span.from_ms, span.to_ms, replacement);
    }

    // Final honesty pass: never leave raw loops in the artefact.
    let (transcript, final_stats) = collapse_hallucination_loops(transcript);
    if final_stats.had_loops() {
        note(CleanupNote::PostRecoveryCollapsed {
            runs: final_stats.collapsed_runs,
        });
    }
    if cancel.is_cancelled() {
        return Err(CleanupError::Cancelled);
    }
    Ok((transcript, quality))
}

/// The cues a clip gives for `span` on the track timeline, or `None` when the
/// clip is no better than the loop it should replace.
fn accept_clip(
    segments: Vec<TimedSegment>,
    clip_from: u64,
    span: LoopSpan,
) -> Option<Vec<TimedSegment>> {
    let shifted = shift_segments_by_ms(segments, clip_from);
    let clipped = clip_segments_to_range(shifted, span.from_ms, span.to_ms);
    if clipped.is_empty() {
        return None;
    }
    let marker_ms: u64 = clipped
        .iter()
        .filter(|s| is_marker_text(&s.text))
        .map(|s| s.end_ms.saturating_sub(s.start_ms))
        .sum();
    if marker_ms >= span.duration_ms() / 2 {
        return None;
    }
    let candidate = TimedTranscript::from_segments(clipped.clone());
    if has_hallucination_loops(&candidate) {
        return None;
    }
    let (collapsed, stats) = collapse_hallucination_loops(candidate);
    if stats.had_loops() && stats.lost_ms >= span.duration_ms() / 2 {
        return None;
    }
    let accepted: Vec<TimedSegment> = if stats.had_loops() {
        collapsed
            .segments
            .into_iter()
            .filter(|s| !is_marker_text(&s.text))
            .collect()
    } else {
        clipped
    };
    (!accepted.is_empty()).then_some(accepted)
}

#[cfg(test)]
#[path = "transcript_cleanup_tests.rs"]
mod tests;
