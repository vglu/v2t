//! Transcript cleanup (card 14): local whisper chunks in, final transcript and
//! quality report out.
//!
//! Step M1 holds the range re-decode policy: which spans are re-decoded, the
//! clip window around each, the attempts, when a clip is accepted, and how the
//! track is spliced. Decoding a range is a seam ([`RangeDecoder`]); the whisper
//! adapter cuts the clip with ffmpeg and runs whisper-cli on it.

use tokio_util::sync::CancellationToken;

use crate::pipeline::JOB_CANCELLED_MSG;
use crate::timed_transcript::{
    clip_segments_to_range, collapse_hallucination_loops, collect_loop_recovery_targets,
    format_hms_secs, has_hallucination_loops, replace_time_range, shift_segments_by_ms,
    unrecoverable_span_segments, AsrLoopQuality, LoopSpan, TimedSegment, TimedTranscript,
    LOOP_RETRY_MARGIN_MS, LOOP_SPAN_MAX_RETRIES,
};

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
}

impl CleanupError {
    /// The job error text, as the pipeline reported it before this module.
    pub(crate) fn into_message(self) -> String {
        match self {
            CleanupError::Cancelled => JOB_CANCELLED_MSG.to_string(),
            CleanupError::Fatal(message) => message,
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

/// For each loop or lost span: decode the span ±[`LOOP_RETRY_MARGIN_MS`] on its
/// own, up to [`LOOP_SPAN_MAX_RETRIES`] times, and splice an accepted clip in;
/// otherwise mark the span unrecoverable. Ends with a collapse pass so no raw
/// loop is left. `media_end_ms` bounds the clip windows.
pub(crate) async fn recover_lost_spans<D: RangeDecoder>(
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
                Ok(RangeDecode::Segments(segments)) => segments,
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
