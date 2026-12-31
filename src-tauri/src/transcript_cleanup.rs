//! Transcript cleanup (card 14): local whisper chunks in, final transcript and
//! quality report out.
//!
//! [`clean_transcript`] collapses loops in each raw chunk, cuts it to its
//! length, puts the chunks on the track timeline, merges them, collapses loops
//! across chunk boundaries, re-decodes lost spans and reports quality.
//! [`clean_transcript_without_redecode`] is the same without the re-decode
//! (plain text, no WebVTT). Decoding a range is a seam ([`RangeDecoder`]); the
//! whisper adapter cuts the clip with ffmpeg and runs whisper-cli on it.
//!
//! Lost spans are data ([`LostSpan`]), kept apart from speech. Only
//! [`CleanTranscript::render`] writes marker text, and nothing here reads it:
//! speech that reads like a marker is speech.

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::chunk_seam::keep_at_seam;
use crate::pipeline::JOB_CANCELLED_MSG;
use crate::word_log;
use crate::timed_transcript::{
    collapse_hallucination_loops, collapse_loops_in, compute_asr_vad_quality_in,
    find_loop_spans_in, find_suspect_spans_in, format_hms_secs, identical_runs,
    is_single_token_run, loose_loop_spans, lost_loop_marker, merge_overlapping_spans,
    near_duplicate_segment, normalize_cue_text, require_timed_segments_for_export,
    summarize_cue_quality_in, HALLUCINATION_LOOP_MIN_RUN, unrecoverable_loop_marker, validate_segments,
    validate_segments_against_media_duration, AsrCueQuality, AsrLoopQuality, AsrVadQuality,
    LoopCollapseStats, LoopCue, LoopSpan, SegmentQualitySample, TimedSegment, TimedTranscript,
    LOOP_RETRY_MARGIN_MS, LOOP_SPAN_MAX_RETRIES, OVERLAP_NEAR_DUP_START_MS,
};

/// One piece of a track as the local decoder returned it: raw, chunk-relative.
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
    /// No WebVTT export: text only, collapsed line by line. `shadow` holds the
    /// chunk-relative times of the same decode, for the record only (card 147):
    /// `None` when the decoder gave none.
    Plain {
        text: String,
        shadow: Option<Vec<TimedSegment>>,
    },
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LostKind {
    /// A loop was collapsed here.
    Collapsed,
    /// The span stayed a loop after range re-decode.
    Unrecoverable,
}

/// A range of the track whose speech was not recognised. All times are on the
/// track timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LostSpan {
    /// The span itself; the marker text shows these times.
    pub from_ms: u64,
    pub to_ms: u64,
    /// Where the marker cue sits: inside the span, and it can start later than
    /// the span (a run of identical cues keeps its first cue as speech).
    pub cue_from_ms: u64,
    pub cue_to_ms: u64,
    pub kind: LostKind,
}

impl LostSpan {
    fn marker_text(&self) -> String {
        match self.kind {
            LostKind::Collapsed => lost_loop_marker(self.from_ms, self.to_ms),
            LostKind::Unrecoverable => unrecoverable_loop_marker(self.from_ms, self.to_ms),
        }
    }

    /// The range to re-decode for this span.
    fn target(&self) -> LoopSpan {
        LoopSpan {
            from_ms: self.from_ms,
            to_ms: self.to_ms.max(self.from_ms.saturating_add(1)),
        }
    }

    fn unrecoverable(target: LoopSpan) -> Self {
        let to_ms = target.to_ms.max(target.from_ms.saturating_add(1));
        LostSpan {
            from_ms: target.from_ms,
            to_ms,
            cue_from_ms: target.from_ms,
            cue_to_ms: to_ms,
            kind: LostKind::Unrecoverable,
        }
    }

    /// Moves the span by `offset_ms`. The span end never passes the end of its
    /// cue: a cue cut to a chunk must not claim audio past it.
    fn shifted(self, offset_ms: u64) -> Self {
        LostSpan {
            from_ms: self.from_ms.saturating_add(offset_ms),
            to_ms: self
                .to_ms
                .min(self.cue_to_ms)
                .max(self.from_ms)
                .saturating_add(offset_ms),
            ..self
        }
    }
}

/// The cues behind a timed transcript, speech and lost spans apart, for the
/// record store (card 145). Same order and length as the rendered segments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RecordCues {
    pub cues: Vec<RecordCue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "kind")]
pub(crate) enum RecordCue {
    Speech {
        start_ms: u64,
        end_ms: u64,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        speaker: Option<String>,
    },
    /// Built from a [`LostSpan`] only, never from text. A marker has no speaker.
    Lost {
        from_ms: u64,
        to_ms: u64,
        cue_from_ms: u64,
        cue_to_ms: u64,
        unrecoverable: bool,
    },
    /// A paragraph of a text whose phrase times are not known (card 147).
    Untimed { text: String },
}

impl RecordCues {
    /// A text without times: one cue for each paragraph, at its blank lines.
    pub(crate) fn untimed(text: &str) -> Self {
        RecordCues {
            cues: text
                .replace("\r\n", "\n")
                .split("\n\n")
                .map(str::trim)
                .filter(|paragraph| !paragraph.is_empty())
                .map(|paragraph| RecordCue::Untimed {
                    text: paragraph.to_string(),
                })
                .collect(),
        }
    }

    /// Every segment is speech: the HTTP and subtitle paths write no markers.
    pub(crate) fn all_speech(segments: &[TimedSegment]) -> Self {
        RecordCues {
            cues: segments.iter().cloned().map(RecordCue::speech).collect(),
        }
    }
}

impl RecordCue {
    fn speech(segment: TimedSegment) -> Self {
        RecordCue::Speech {
            start_ms: segment.start_ms,
            end_ms: segment.end_ms,
            text: segment.text,
            speaker: segment.speaker,
        }
    }
}

/// One cue of the cleaned track.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Cue {
    Speech(TimedSegment),
    Lost(LostSpan),
}

impl Cue {
    fn render(&self) -> TimedSegment {
        match self {
            Cue::Speech(segment) => segment.clone(),
            Cue::Lost(span) => TimedSegment {
                start_ms: span.cue_from_ms,
                end_ms: span.cue_to_ms,
                text: span.marker_text(),
                speaker: None,
            },
        }
    }

    fn with_times(self, start_ms: u64, end_ms: u64) -> Self {
        match self {
            Cue::Speech(segment) => Cue::Speech(TimedSegment {
                start_ms,
                end_ms,
                ..segment
            }),
            Cue::Lost(span) => Cue::Lost(LostSpan {
                cue_from_ms: start_ms,
                cue_to_ms: end_ms,
                ..span
            }),
        }
    }

    /// Clip-relative → track timeline (saturating, as the clip window is bounded).
    fn shifted(self, offset_ms: u64) -> Self {
        let start_ms = self.start_ms().saturating_add(offset_ms);
        let end_ms = self.end_ms().saturating_add(offset_ms).max(start_ms);
        match self {
            Cue::Speech(_) => self.with_times(start_ms, end_ms),
            Cue::Lost(span) => Cue::Lost(span.shifted(offset_ms)).with_times(start_ms, end_ms),
        }
    }

    /// Chunk-relative → track timeline, with the overflow errors of the merge.
    fn placed(self, offset_ms: u64, index: usize) -> Result<Self, String> {
        let start_ms = self.start_ms().checked_add(offset_ms).ok_or_else(|| {
            format!("Timed segment {index} start millisecond offset overflow")
        })?;
        let end_ms = self
            .end_ms()
            .checked_add(offset_ms)
            .ok_or_else(|| format!("Timed segment {index} end millisecond offset overflow"))?;
        Ok(match self {
            Cue::Speech(_) => self.with_times(start_ms, end_ms),
            Cue::Lost(span) => Cue::Lost(span.shifted(offset_ms)).with_times(start_ms, end_ms),
        })
    }

    /// The same cue seen by two overlapping chunks.
    fn duplicates(&self, later: &Cue) -> bool {
        match (self, later) {
            (Cue::Speech(a), Cue::Speech(b)) => {
                near_duplicate_segment(a, b, OVERLAP_NEAR_DUP_START_MS)
            }
            (Cue::Lost(a), Cue::Lost(b)) => {
                a.cue_from_ms.abs_diff(b.cue_from_ms) < OVERLAP_NEAR_DUP_START_MS
                    && a.marker_text() == b.marker_text()
            }
            _ => false,
        }
    }
}

impl LoopCue for Cue {
    fn start_ms(&self) -> u64 {
        match self {
            Cue::Speech(segment) => segment.start_ms,
            Cue::Lost(span) => span.cue_from_ms,
        }
    }

    fn end_ms(&self) -> u64 {
        match self {
            Cue::Speech(segment) => segment.end_ms,
            Cue::Lost(span) => span.cue_to_ms,
        }
    }

    fn speech(&self) -> Option<&str> {
        match self {
            Cue::Speech(segment) => Some(segment.text.as_str()),
            Cue::Lost(_) => None,
        }
    }

    fn collapsed(from_ms: u64, to_ms: u64, cue_from_ms: u64, cue_to_ms: u64) -> Self {
        Cue::Lost(LostSpan {
            from_ms,
            to_ms,
            cue_from_ms,
            cue_to_ms,
            kind: LostKind::Collapsed,
        })
    }
}

fn speech_cues(segments: Vec<TimedSegment>) -> Vec<Cue> {
    segments.into_iter().map(Cue::Speech).collect()
}

fn render_cues(cues: &[Cue]) -> Vec<TimedSegment> {
    cues.iter().map(Cue::render).collect()
}

/// Loops in raw decoder output, all of it read as speech (the decoder never
/// writes markers).
pub(crate) fn raw_loop_spans(segments: &[TimedSegment]) -> Vec<LoopSpan> {
    find_loop_spans_in(&speech_cues(segments.to_vec()))
}

/// The track: cues, or text only (no WebVTT, or no usable times).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Track {
    Cues(Vec<Cue>),
    Text(String),
}

impl Track {
    fn text(&self) -> String {
        match self {
            Track::Cues(cues) => TimedTranscript::from_segments(render_cues(cues)).text,
            Track::Text(text) => text.clone(),
        }
    }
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
    track: Track,
    report: QualityReport,
    /// The times of a text-only track, for the record and nothing else.
    shadow: Option<Vec<Cue>>,
}

impl CleanTranscript {
    /// The transcript with a marker cue for each lost span. On the local path
    /// this is the only writer of marker text.
    pub(crate) fn render(&self) -> TimedTranscript {
        match &self.track {
            Track::Cues(cues) => TimedTranscript::from_segments(render_cues(cues)),
            Track::Text(text) => TimedTranscript::plain_text_only(text.clone()),
        }
    }

    /// The cues of a timed track, or the shadow of a text-only one (card 147).
    pub(crate) fn record_cues(&self) -> Option<RecordCues> {
        let cues = match &self.track {
            Track::Cues(cues) => cues,
            Track::Text(_) => self.shadow.as_ref()?,
        };
        let cues = cues
            .iter()
            .map(|cue| match cue {
                Cue::Speech(segment) => RecordCue::speech(segment.clone()),
                Cue::Lost(span) => RecordCue::Lost {
                    from_ms: span.from_ms,
                    to_ms: span.to_ms,
                    cue_from_ms: span.cue_from_ms,
                    cue_to_ms: span.cue_to_ms,
                    unrecoverable: span.kind == LostKind::Unrecoverable,
                },
            })
            .collect();
        Some(RecordCues { cues })
    }

    /// Lost spans in track order (none on the text-only path). Read by tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn lost(&self) -> Vec<LostSpan> {
        match &self.track {
            Track::Cues(cues) => cues
                .iter()
                .filter_map(|cue| match cue {
                    Cue::Lost(span) => Some(*span),
                    Cue::Speech(_) => None,
                })
                .collect(),
            Track::Text(_) => Vec::new(),
        }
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
    /// Raw cues with times relative to `ClipRequest::from_ms`.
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CleanupNote {
    ChunkCollapsed { runs: u32, lost_ms: u64 },
    MergedCollapsed { runs: u32, lost_ms: u64 },
    RecoveryStarted { spans: usize },
    SpanRetry { index: usize, attempt: u32, attempts: u32, target: LoopSpan },
    PostRecoveryCollapsed { runs: u32 },
    Replaced {
        target: LoopSpan,
        reason: &'static str,
        old: String,
        new: String,
    },
    /// A suspect span stays as decoded: `confirmed` when both retries say it too.
    Kept { target: LoopSpan, confirmed: bool },
}

impl CleanupNote {
    pub(crate) fn message(&self) -> String {
        match *self {
            CleanupNote::Replaced {
                target,
                reason,
                ref old,
                ref new,
            } => format!(
                "Replaced {}–{} ({reason}). Was: {old} | Now: {new}",
                format_hms_secs(target.from_ms),
                format_hms_secs(target.to_ms),
            ),
            CleanupNote::Kept { target, confirmed } => format!(
                "Kept {}–{} as decoded: {}",
                format_hms_secs(target.from_ms),
                format_hms_secs(target.to_ms),
                if confirmed {
                    "both retries say the same"
                } else {
                    "it looks wrong, but the retries agree on nothing better"
                },
            ),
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

type NoteSink<'n> = &'n mut (dyn FnMut(CleanupNote) + Send);

/// Chunks in, final transcript and report out, with lost spans re-decoded
/// through `decoder` (WebVTT export).
pub(crate) async fn clean_transcript<D: RangeDecoder>(
    request: CleanupRequest<'_>,
    decoder: &mut D,
    note: NoteSink<'_>,
) -> Result<CleanTranscript, CleanupError> {
    let (track, samples) = assemble(request.chunks, note)?;
    let track = losses_within(track, request.media_end_ms);
    let (track, loops) = match track {
        Track::Cues(cues) => {
            let (cues, loops) =
                recover_lost_spans(cues, request.media_end_ms, request.cancel, decoder, note)
                    .await?;
            (Track::Cues(cues), loops)
        }
        Track::Text(text) => {
            if request.cancel.is_cancelled() {
                return Err(CleanupError::Cancelled);
            }
            (Track::Text(text), AsrLoopQuality::default())
        }
    };
    report(
        merge_losses(track),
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
    note: NoteSink<'_>,
) -> Result<CleanTranscript, CleanupError> {
    let shadow = shadow_cues(&request.chunks, request.media_end_ms);
    let (track, samples) = assemble(request.chunks, note)?;
    let track = match merge_losses(losses_within(track, request.media_end_ms)) {
        Track::Text(text) => Track::Text(join_short_lines(&text)),
        cues => cues,
    };
    let mut clean = report(
        track,
        AsrLoopQuality::default(),
        &samples,
        request.total_ms,
        request.vad_enabled,
        request.vad_model_file,
        request.cancel,
    )?;
    clean.shadow = shadow;
    Ok(clean)
}

/// A line of a plain text is full at the first sentence end past the first
/// figure, and at any phrase end past the second: about half a minute of speech.
const TEXT_LINE_CHARS: usize = 350;
const TEXT_LINE_MAX_CHARS: usize = 600;

/// whisper-cli ends a line of its text file at every phrase. Joins them into
/// readable lines; blank lines and marks stay as they are. A phrase brings its own
/// space at the start, and has none in a script that writes none, so nothing is
/// put between two phrases. Comes after the loop search, which compares the lines.
fn join_short_lines(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for line in text.lines() {
        if line.trim().is_empty() || line.starts_with("[lost — ASR loop collapsed") {
            out.push(line.trim().to_string());
            open = false;
            continue;
        }
        match out.last_mut().filter(|_| open) {
            Some(last) => last.push_str(line.trim_end()),
            None => out.push(line.trim().to_string()),
        }
        let joined = out.last().map(String::as_str).unwrap_or_default();
        let chars = joined.chars().count();
        let ended = joined.ends_with(['.', '!', '?', '…', '。', '！', '？']);
        open = chars < TEXT_LINE_MAX_CHARS && !(ended && chars >= TEXT_LINE_CHARS);
    }
    out.join("\n")
}

/// The shadows of the chunks put through the same cleanup as timed chunks,
/// silently. All or nothing: one chunk without a shadow, or times that cannot
/// be put together, leave the whole track without them.
fn shadow_cues(chunks: &[DecodedChunk], media_end_ms: u64) -> Option<Vec<Cue>> {
    let timed = chunks
        .iter()
        .map(|chunk| match &chunk.body {
            ChunkBody::Plain {
                shadow: Some(segments),
                ..
            } => Some(DecodedChunk {
                start_ms: chunk.start_ms,
                duration_ms: chunk.duration_ms,
                body: ChunkBody::Timed(TimedTranscript::from_segments(segments.clone())),
                samples: Vec::new(),
            }),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let (track, _) = assemble(timed, &mut |_| {}).ok()?;
    match merge_losses(losses_within(track, media_end_ms)) {
        Track::Cues(cues) => Some(cues),
        Track::Text(_) => None,
    }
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

/// Collapses loops in `cues`, telling the user through `note` when any were found.
fn collapse_cues(
    cues: Vec<Cue>,
    note: NoteSink<'_>,
    tell: fn(LoopCollapseStats) -> CleanupNote,
) -> Vec<Cue> {
    let (cues, stats) = collapse_loops_in(cues);
    if stats.had_loops() {
        note(tell(stats));
    }
    cues
}

fn collapse_text(text: String, note: NoteSink<'_>, tell: fn(LoopCollapseStats) -> CleanupNote) -> String {
    let (transcript, stats) = collapse_hallucination_loops(TimedTranscript::plain_text_only(text));
    if stats.had_loops() {
        note(tell(stats));
    }
    transcript.text
}

fn chunk_collapsed(stats: LoopCollapseStats) -> CleanupNote {
    CleanupNote::ChunkCollapsed {
        runs: stats.collapsed_runs,
        lost_ms: stats.lost_ms,
    }
}

fn merged_collapsed(stats: LoopCollapseStats) -> CleanupNote {
    CleanupNote::MergedCollapsed {
        runs: stats.collapsed_runs,
        lost_ms: stats.lost_ms,
    }
}

/// Whisper pads the last cue past the audio it was given: drop cues that start
/// after the chunk, cut the ends of the others. A lost span that starts inside
/// the chunk is cut to its end, never dropped; its marker cue moves back inside.
fn constrain_to_duration(cues: Vec<Cue>, duration_ms: u64) -> Result<Vec<Cue>, String> {
    let cues: Vec<Cue> = cues
        .into_iter()
        .filter_map(|cue| {
            if let Cue::Lost(span) = cue {
                if span.from_ms >= duration_ms {
                    return None;
                }
                let to_ms = span.to_ms.min(duration_ms);
                let cue_to_ms = span.cue_to_ms.min(to_ms).max(span.from_ms.saturating_add(1));
                return Some(Cue::Lost(LostSpan {
                    to_ms,
                    cue_from_ms: span.cue_from_ms.min(cue_to_ms.saturating_sub(1)),
                    cue_to_ms,
                    ..span
                }));
            }
            let start_ms = cue.start_ms();
            if start_ms >= duration_ms {
                return None;
            }
            let end_ms = cue.end_ms().min(duration_ms);
            (end_ms > start_ms).then(|| cue.with_times(start_ms, end_ms))
        })
        .collect();
    let rendered = TimedTranscript::from_segments(render_cues(&cues));
    require_timed_segments_for_export(&rendered, true, "Local Whisper")?;
    validate_segments_against_media_duration(&rendered.segments, duration_ms, 0)?;
    Ok(cues)
}

/// The chunk's track: loops collapsed, then timed cues cut to the chunk length
/// (collapse first: a loop cut by the chunk end could fall under the threshold).
fn chunk_track(chunk: DecodedChunk, note: NoteSink<'_>) -> Result<Track, CleanupError> {
    let transcript = match chunk.body {
        ChunkBody::Timed(transcript) => transcript,
        ChunkBody::Plain { text, .. } => TimedTranscript::plain_text_only(text),
    };
    if transcript.segments.is_empty() {
        return Ok(Track::Text(collapse_text(transcript.text, note, chunk_collapsed)));
    }
    let cues = collapse_cues(speech_cues(transcript.segments), note, chunk_collapsed);
    constrain_to_duration(cues, chunk.duration_ms)
        .map(Track::Cues)
        .map_err(CleanupError::Invalid)
}

/// Puts the chunks on the track timeline: one chunk is taken as it is; several
/// are merged and collapsed again across their boundaries.
fn assemble(
    mut chunks: Vec<DecodedChunk>,
    note: NoteSink<'_>,
) -> Result<(Track, Vec<SegmentQualitySample>), CleanupError> {
    chunks.sort_by_key(|chunk| chunk.start_ms);
    let samples: Vec<SegmentQualitySample> = chunks
        .iter()
        .flat_map(|chunk| shift_quality_samples(&chunk.samples, chunk.start_ms))
        .collect();

    if chunks.len() == 1 {
        let chunk = chunks.pop().expect("one chunk");
        return Ok((chunk_track(chunk, note)?, samples));
    }

    let all_plain = chunks
        .iter()
        .all(|chunk| matches!(chunk.body, ChunkBody::Plain { .. }));
    let mut placed = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        let start_ms = chunk.start_ms;
        placed.push((start_ms, chunk_track(chunk, note)?));
    }
    let text_only = placed
        .iter()
        .any(|(_, track)| matches!(track, Track::Text(text) if !text.trim().is_empty()));
    let merged = if all_plain {
        Track::Text(
            placed
                .iter()
                .map(|(_, track)| track.text())
                .collect::<Vec<_>>()
                .join("\n\n"),
        )
    } else if text_only {
        // A chunk without usable times makes the whole track text only.
        Track::Text(
            placed
                .iter()
                .map(|(_, track)| track.text())
                .filter(|text| !text.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n\n"),
        )
    } else {
        Track::Cues(merge_chunks(placed).map_err(CleanupError::Invalid)?)
    };
    // Loops can span the merge.
    Ok(match merged {
        Track::Cues(cues) => (Track::Cues(collapse_cues(cues, note, merged_collapsed)), samples),
        Track::Text(text) => (Track::Text(collapse_text(text, note, merged_collapsed)), samples),
    })
}

/// L4: lost spans of the same kind that overlap or lie within 1 s of each
/// other (as re-decode targets are joined) become one; its cue starts at the
/// earliest cue start.
fn merge_losses(track: Track) -> Track {
    let Track::Cues(cues) = track else {
        return track;
    };
    let (mut losses, mut out): (Vec<Cue>, Vec<Cue>) =
        cues.iter().cloned().partition(|cue| matches!(cue, Cue::Lost(_)));
    let count = losses.len();
    losses.sort_by_key(|cue| match cue {
        Cue::Lost(span) => (span.from_ms, span.to_ms),
        Cue::Speech(_) => (0, 0),
    });
    let mut merged: Vec<LostSpan> = Vec::new();
    for cue in losses {
        let Cue::Lost(span) = cue else {
            continue;
        };
        match merged.last_mut() {
            Some(last)
                if last.kind == span.kind
                    && span.from_ms <= last.to_ms.saturating_add(1_000) =>
            {
                last.to_ms = last.to_ms.max(span.to_ms);
                last.cue_from_ms = last.cue_from_ms.min(span.cue_from_ms);
                last.cue_to_ms = last.cue_to_ms.max(span.cue_to_ms);
            }
            _ => merged.push(span),
        }
    }
    if merged.len() == count {
        // Nothing joined: keep the track exactly as it is.
        return Track::Cues(cues);
    }
    out.extend(merged.into_iter().map(Cue::Lost));
    out.sort_by_key(|cue| (cue.start_ms(), cue.end_ms()));
    Track::Cues(out)
}

/// L3: every lost span lies inside the recording. A piece is never shorter
/// than one second, so a loss in a shorter recording can reach past its end:
/// it is cut there, and a loss wholly past the end (decoder padding) is dropped.
fn losses_within(track: Track, media_end_ms: u64) -> Track {
    let Track::Cues(cues) = track else {
        return track;
    };
    Track::Cues(
        cues.into_iter()
            .filter_map(|cue| match cue {
                Cue::Lost(span) if span.from_ms >= media_end_ms => None,
                Cue::Lost(span) if span.to_ms > media_end_ms => {
                    let cue_to_ms = span.cue_to_ms.min(media_end_ms).max(span.from_ms.saturating_add(1));
                    Some(Cue::Lost(LostSpan {
                        to_ms: media_end_ms,
                        cue_from_ms: span.cue_from_ms.min(cue_to_ms.saturating_sub(1)),
                        cue_to_ms,
                        ..span
                    }))
                }
                other => Some(other),
            })
            .collect(),
    )
}

/// Chunks on the track timeline in cue order. Of the speech two chunks share, one
/// copy stays ([`keep_at_seam`]). A cue that an earlier chunk already gave (same
/// text, start within 1.5 s) is dropped; for lost spans the same marker counts as
/// the same cue.
fn merge_chunks(placed: Vec<(u64, Track)>) -> Result<Vec<Cue>, String> {
    let mut merged: Vec<Cue> = Vec::new();
    for (offset_ms, track) in placed {
        let Track::Cues(cues) = track else {
            continue;
        };
        validate_segments(&render_cues(&cues))?;
        let mut shifted = cues
            .into_iter()
            .enumerate()
            .map(|(index, cue)| cue.placed(offset_ms, index))
            .collect::<Result<Vec<_>, _>>()?;
        if !merged.is_empty() {
            let (earlier, later) = keep_at_seam(&merged, &shifted, offset_ms);
            let mut kept = earlier.into_iter();
            merged.retain(|_| kept.next().unwrap_or(true));
            let mut kept = later.into_iter();
            shifted.retain(|_| kept.next().unwrap_or(true));
            shifted.retain(|cue| !merged.iter().any(|earlier| earlier.duplicates(cue)));
        }
        merged.extend(shifted);
    }
    merged.sort_by_key(|cue| (cue.start_ms(), cue.end_ms()));
    let merged: Vec<Cue> = merged
        .into_iter()
        .map(|cue| {
            let (start_ms, end_ms) = (cue.start_ms(), cue.end_ms());
            if end_ms <= start_ms {
                cue.with_times(start_ms, start_ms.saturating_add(1))
            } else {
                cue
            }
        })
        .collect();
    validate_segments(&render_cues(&merged))?;
    Ok(merged)
}

fn report(
    track: Track,
    loops: AsrLoopQuality,
    samples: &[SegmentQualitySample],
    total_ms: u64,
    vad_enabled: bool,
    vad_model_file: Option<String>,
    cancel: &CancellationToken,
) -> Result<CleanTranscript, CleanupError> {
    let cues: &[Cue] = match &track {
        Track::Cues(cues) => cues,
        Track::Text(_) => &[],
    };
    let vad = compute_asr_vad_quality_in(cues, total_ms, vad_enabled, vad_model_file);
    let cue_quality = summarize_cue_quality_in(cues, samples);
    if cancel.is_cancelled() {
        return Err(CleanupError::Cancelled);
    }
    Ok(CleanTranscript {
        shadow: None,
        track,
        report: QualityReport {
            loops,
            vad,
            cue_quality,
        },
    })
}

/// Ranges to re-decode: lost spans and raw loops left in the track, joined
/// when they overlap or lie within 1 s. Exact to the millisecond.
fn recovery_targets(cues: &[Cue]) -> Vec<LoopSpan> {
    let mut spans = sure_targets(cues);
    spans.extend(find_suspect_spans_in(cues));
    merge_overlapping_spans(spans)
}

/// The ranges known to be lost: lost spans and sure loops.
fn sure_targets(cues: &[Cue]) -> Vec<LoopSpan> {
    let mut spans = find_loop_spans_in(cues);
    spans.extend(cues.iter().filter_map(|cue| match cue {
        Cue::Lost(span) => Some(span.target()),
        Cue::Speech(_) => None,
    }));
    merge_overlapping_spans(spans)
}

/// The texts of the speech in `span`, lower case, letters and digits only.
fn spoken_texts(cues: &[Cue], span: LoopSpan) -> std::collections::HashSet<String> {
    cues.iter()
        .filter(|cue| cue.start_ms() < span.to_ms && cue.end_ms() > span.from_ms)
        .filter_map(|cue| cue.speech())
        .map(|text| {
            text.to_lowercase()
                .chars()
                .filter(|c| c.is_alphanumeric())
                .collect()
        })
        .collect()
}

/// How long the identical cues of short runs cover.
fn repeat_ms(cues: &[Cue]) -> u64 {
    identical_runs(cues)
        .into_iter()
        .filter(|&(_, run)| run > 1)
        .map(|(first, run)| {
            cues[first + run - 1]
                .end_ms()
                .saturating_sub(cues[first].start_ms())
        })
        .filter(|ms| *ms >= 30_000)
        .sum()
}

/// A text repeated this often over this long is what a loop gives, not speech to
/// keep when a clip says something else there.
const LOOP_JUNK_MIN_REPEATS: usize = 3;
const LOOP_JUNK_MIN_MS: u64 = 30_000;
/// A clip cue that repeats a neighbour this long (letters and digits) is a copy.
const NEIGHBOUR_COPY_MIN_CHARS: usize = 12;
/// How far from a clip cue a kept cue still counts as its neighbour.
const NEIGHBOUR_GAP_MS: u64 = 3_000;

/// The words of a text as they are compared, each with its place in the text.
pub(crate) fn words_in(text: &str) -> Vec<(String, std::ops::Range<usize>)> {
    let mut words: Vec<(String, std::ops::Range<usize>)> = Vec::new();
    let mut joins = false;
    for (at, c) in text.char_indices() {
        if !c.is_alphanumeric() {
            joins = false;
            continue;
        }
        let end = at + c.len_utf8();
        let lower = c.to_lowercase().map(|c| if c == 'ё' { 'е' } else { c });
        match words.last_mut().filter(|_| joins) {
            Some((word, range)) => {
                word.extend(lower);
                range.end = end;
            }
            None => words.push((lower.collect(), at..end)),
        }
        joins = true;
    }
    words
}

fn speech_tokens(cue: &Cue) -> Vec<String> {
    words_in(cue.speech().unwrap_or_default())
        .into_iter()
        .map(|(word, _)| word)
        .collect()
}

/// The same word, or two hearings of one ("table" and "tables").
pub(crate) fn alike(a: &str, b: &str) -> bool {
    let same = a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count();
    a == b || (same >= 3 && same * 3 >= a.chars().count().max(b.chars().count()) * 2)
}

/// How many of the first `words` repeat the end of `before`, read in order and
/// with a word or two heard differently. 0 when the evidence is thin: one word of
/// several, under 3 of 5 alike, or a place that is not the end of `before`.
fn copied_words(words: &[&str], before: &[&str]) -> usize {
    const MAX_MISSED: usize = 2;
    let (mut best, mut copied) = (0, 0);
    for start in 0..before.len() {
        let (mut next, mut missed, mut matched, mut last) = (start, 0, 0, 0);
        for (i, word) in words.iter().enumerate() {
            let window = &before[next..before.len().min(next + 1 + missed + MAX_MISSED)];
            if let Some(at) = window.iter().position(|b| alike(word, b)) {
                next += at + 1;
                missed = 0;
                matched += 1;
                last = i + 1;
            } else {
                missed += 1;
                if missed > MAX_MISSED {
                    break;
                }
            }
        }
        let sure = (matched >= 2 || (matched == 1 && words.len() == 1))
            && matched * CONFIRM_WORDS_DEN >= last * CONFIRM_WORDS_NUM
            && next + MAX_MISSED >= before.len();
        if sure && matched > best {
            (best, copied) = (matched, last);
        }
    }
    copied
}

/// `cue` without the words it starts with (`at_start`) or ends with that repeat
/// `neighbour`, which stands before or after it; `None` when nothing is left.
fn without_copy(cue: Cue, neighbour: &[String], at_start: bool) -> Option<Cue> {
    let Cue::Speech(segment) = &cue else {
        return Some(cue);
    };
    let words = words_in(&segment.text);
    let mut own: Vec<&str> = words.iter().map(|(word, _)| word.as_str()).collect();
    let mut other: Vec<&str> = neighbour.iter().map(String::as_str).collect();
    if !at_start {
        own.reverse();
        other.reverse();
    }
    let copied = copied_words(&own, &other);
    if copied == 0 {
        return Some(cue);
    }
    if copied == words.len() {
        return None;
    }
    let text = if at_start {
        &segment.text[words[copied].1.start..]
    } else {
        // Up to the first word taken away, less the space before it.
        &segment.text[..words[words.len() - copied].1.start]
    };
    Some(Cue::Speech(TimedSegment {
        text: text.trim().to_string(),
        ..segment.clone()
    }))
}

fn overlaps(cue: &Cue, from_ms: u64, to_ms: u64) -> bool {
    cue.start_ms() < to_ms && cue.end_ms() > from_ms
}

/// A clip cue of a suspect part is confirmed when the other retry heard at
/// least this share of its words (3 of 5) within [`CONFIRM_SLACK_MS`] of it.
const CONFIRM_WORDS_NUM: usize = 3;
const CONFIRM_WORDS_DEN: usize = 5;
const CONFIRM_SLACK_MS: u64 = 10_000;

type WordCounts = std::collections::HashMap<String, usize>;

fn word_counts<'a>(cues: impl IntoIterator<Item = &'a Cue>) -> WordCounts {
    let mut counts = WordCounts::new();
    for word in cues.into_iter().flat_map(speech_tokens) {
        *counts.entry(word).or_default() += 1;
    }
    counts
}

/// Takes the words of one cue out of `pool`; `false`, and nothing taken, when
/// one of them is not there as often as the cue says it.
fn take_words(pool: &mut WordCounts, words: &[String]) -> bool {
    let mut left = pool.clone();
    for word in words {
        match left.get_mut(word) {
            Some(n) if *n > 0 => *n -= 1,
            _ => return false,
        }
    }
    *pool = left;
    true
}

fn middle_ms(cue: &Cue) -> u64 {
    cue.start_ms() + cue.end_ms().saturating_sub(cue.start_ms()) / 2
}

/// The clip cues that may be written: those inside a sure loop, and elsewhere
/// only those whose words the `other` retry heard too.
fn confirmed_cues(clip: Vec<Cue>, other: &[Cue], sure: &[LoopSpan]) -> Vec<Cue> {
    clip.into_iter()
        .filter(|cue| {
            let middle = middle_ms(cue);
            if sure.iter().any(|s| (s.from_ms..s.to_ms).contains(&middle)) {
                return true;
            }
            let words = speech_tokens(cue);
            let from = cue.start_ms().saturating_sub(CONFIRM_SLACK_MS);
            let to = cue.end_ms().saturating_add(CONFIRM_SLACK_MS);
            let mut heard = word_counts(other.iter().filter(|o| overlaps(o, from, to)));
            let agreed = words
                .iter()
                .filter(|w| take_words(&mut heard, std::slice::from_ref(*w)))
                .count();
            !words.is_empty() && agreed * CONFIRM_WORDS_DEN >= words.len() * CONFIRM_WORDS_NUM
        })
        .collect()
}

/// Whether any retry says any of `words` around `[from_ms, to_ms)`.
fn heard_near(retries: &[Vec<Cue>], words: &[String], from_ms: u64, to_ms: u64) -> bool {
    let from = from_ms.saturating_sub(CONFIRM_SLACK_MS);
    let to = to_ms.saturating_add(CONFIRM_SLACK_MS);
    let near = word_counts(retries.iter().flatten().filter(|o| overlaps(o, from, to)));
    words.iter().any(|w| near.contains_key(w))
}

/// The speech of `span` whose words a clip has to keep: all of it outside the
/// sure loops, except cues that are repeated the way a loop repeats and that no
/// retry says even once where they stand.
fn protected_cues(
    cues: &[Cue],
    span: LoopSpan,
    sure: &[LoopSpan],
    retries: &[Vec<Cue>],
) -> Vec<Cue> {
    let inside: Vec<(&Cue, Vec<String>)> = cues
        .iter()
        .filter(|cue| overlaps(cue, span.from_ms, span.to_ms))
        .map(|cue| (cue, speech_tokens(cue)))
        .filter(|(_, tokens)| !tokens.is_empty())
        .collect();
    let mut repeats: std::collections::HashMap<&[String], (usize, u64)> = Default::default();
    for (cue, tokens) in &inside {
        let entry = repeats.entry(tokens.as_slice()).or_default();
        entry.0 += 1;
        entry.1 += cue.end_ms().saturating_sub(cue.start_ms());
    }
    // The time of the neighbouring cues with the same text: one place.
    let mut places: Vec<(u64, u64)> = Vec::with_capacity(inside.len());
    let mut first = 0;
    while first < inside.len() {
        let mut next = first + 1;
        while next < inside.len() && inside[next].1 == inside[first].1 {
            next += 1;
        }
        let place = (inside[first].0.start_ms(), inside[next - 1].0.end_ms());
        places.resize(next, place);
        first = next;
    }
    inside
        .iter()
        .zip(places)
        .filter(|((cue, tokens), (from_ms, to_ms))| {
            let (count, ms) = repeats[tokens.as_slice()];
            let repeated = count >= LOOP_JUNK_MIN_REPEATS
                && ms >= LOOP_JUNK_MIN_MS
                && !heard_near(retries, tokens, *from_ms, *to_ms);
            !repeated && !sure.iter().any(|s| overlaps(cue, s.from_ms, s.to_ms))
        })
        .map(|((cue, _), _)| (*cue).clone())
        .collect()
}

/// The cues of `cues` that `by` does not say: the words of each have to be there
/// one after another, and as often as the track says them, either within
/// [`CONFIRM_SLACK_MS`] of its place or going on from the words of the cue before
/// (a loop stretches a phrase, so its later cues stand too late). `cues` is in
/// track order.
fn unsaid(cues: &[Cue], by: &[Cue]) -> Vec<Cue> {
    /// Words the retry may have between two cues of one phrase.
    const MAX_BETWEEN: usize = 2;
    let mut by: Vec<&Cue> = by.iter().collect();
    by.sort_by_key(|cue| (cue.start_ms(), cue.end_ms()));
    let heard: Vec<(String, &Cue)> = by
        .into_iter()
        .flat_map(|cue| speech_tokens(cue).into_iter().map(move |word| (word, cue)))
        .collect();
    let mut used = vec![false; heard.len()];
    // Where the words of the cue before end, when they were found.
    let mut goes_on: Option<usize> = None;
    cues.iter()
        .filter(|cue| {
            let words = speech_tokens(cue);
            if words.is_empty() {
                return false;
            }
            let from = cue.start_ms().saturating_sub(CONFIRM_SLACK_MS);
            let to = cue.end_ms().saturating_add(CONFIRM_SLACK_MS);
            let says = |at: usize| {
                let run = at..at + words.len();
                !used[run.clone()].contains(&true)
                    && heard[run].iter().map(|(said, _)| said).eq(&words)
            };
            let places = (heard.len() + 1).saturating_sub(words.len());
            let next = goes_on.and_then(|end| {
                (end..places.min(end + 1 + MAX_BETWEEN)).find(|at| says(*at))
            });
            let found = next.or_else(|| {
                (0..places).find(|at| {
                    heard[*at..*at + words.len()]
                        .iter()
                        .all(|(_, cue)| overlaps(cue, from, to))
                        && says(*at)
                })
            });
            goes_on = found.map(|at| at + words.len());
            if let Some(at) = found {
                used[at..at + words.len()].fill(true);
            }
            found.is_none()
        })
        .cloned()
        .collect()
}

/// Whether `next` goes on with the sentence of `cue`: whisper cuts a sentence into
/// cues, and a loop stretches them apart.
fn goes_on(cue: &Cue, next: &Cue) -> bool {
    /// This long a pause ends a sentence after a full stop or before a capital;
    /// a shorter one only when both are there.
    const SENTENCE_PAUSE_MS: u64 = 10_000;
    let text = cue.speech().unwrap_or_default().trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | '»' | '”' | ')')
    });
    let lower = next
        .speech()
        .unwrap_or_default()
        .chars()
        .find(|c| c.is_alphanumeric())
        .is_some_and(char::is_lowercase);
    let pause = next.start_ms().saturating_sub(cue.end_ms());
    let stop = text.ends_with(['.', '!', '?', '…']);
    match (stop, lower) {
        (true, false) => false,
        (false, true) => true,
        (true, true) | (false, false) => pause < SENTENCE_PAUSE_MS,
    }
}

/// A sentence of the track that a clip may replace as a whole or not at all.
#[derive(Debug)]
struct Sentence {
    /// Its cues in the span.
    cues: Vec<Cue>,
    /// The words of all its cues, those outside the span too.
    words: Vec<String>,
    from_ms: u64,
    to_ms: u64,
    /// It begins before the span, or ends after it.
    begins_before: bool,
    ends_after: bool,
    /// Where the track leaves it room: the end of the cue before, the start of the next.
    room: (u64, u64),
    /// Where the clip says it.
    retold: Option<Retold>,
}

/// The clip cues that say a sentence, by index, and when they say it.
#[derive(Debug, Clone, Copy)]
struct Retold {
    first: usize,
    last: usize,
    from_ms: u64,
    to_ms: u64,
}

/// The sentences of the `protected` cues, in track order. A cue that is not
/// protected (a loop) ends a sentence.
fn protected_sentences(
    cues: &[Cue],
    span: LoopSpan,
    protected: &[Cue],
    clip: &[Cue],
) -> Vec<Sentence> {
    let mut out: Vec<Sentence> = Vec::new();
    let mut last: Option<&Cue> = None;
    let mut before_ms = 0;
    for cue in cues {
        let tokens = speech_tokens(cue);
        if cue.speech().is_some() && tokens.is_empty() {
            continue;
        }
        let inside = overlaps(cue, span.from_ms, span.to_ms);
        let belongs = cue.speech().is_some() && (!inside || protected.contains(cue));
        let same = belongs && last.is_some_and(|last| goes_on(last, cue));
        if !same {
            if let Some(sentence) = out.last_mut().filter(|s| s.room.1 == u64::MAX) {
                sentence.room.1 = cue.start_ms();
            }
        }
        if belongs {
            if !same {
                out.push(Sentence {
                    cues: Vec::new(),
                    words: Vec::new(),
                    from_ms: cue.start_ms(),
                    to_ms: cue.end_ms(),
                    begins_before: false,
                    ends_after: false,
                    room: (before_ms, u64::MAX),
                    retold: None,
                });
            }
            if let Some(sentence) = out.last_mut() {
                sentence.words.extend(tokens);
                sentence.to_ms = sentence.to_ms.max(cue.end_ms());
                if inside {
                    sentence.cues.push(cue.clone());
                } else if sentence.cues.is_empty() {
                    sentence.begins_before = true;
                } else {
                    sentence.ends_after = true;
                }
            }
        }
        before_ms = before_ms.max(cue.end_ms());
        last = belongs.then_some(cue);
    }
    out.retain(|sentence| !sentence.cues.is_empty());
    for sentence in &mut out {
        sentence.retold = retold(sentence, clip);
    }
    let in_order = out
        .iter()
        .filter_map(|sentence| sentence.retold)
        .is_sorted_by(|a, b| a.last < b.first);
    if !in_order {
        out.iter_mut().for_each(|sentence| sentence.retold = None);
    }
    out
}

/// Where the clip says the whole sentence, word for word. `None` when that does
/// not name one place: too few words, said twice, too far away, or at a time the
/// track has no room for.
fn retold(sentence: &Sentence, clip: &[Cue]) -> Option<Retold> {
    const MIN_WORDS: usize = 3;
    if sentence.words.len() < MIN_WORDS || sentence.begins_before || sentence.ends_after {
        return None;
    }
    let from = sentence.from_ms.saturating_sub(CONFIRM_SLACK_MS);
    let to = sentence.to_ms.saturating_add(CONFIRM_SLACK_MS);
    let near: Vec<(String, usize)> = clip
        .iter()
        .enumerate()
        .filter(|(_, cue)| overlaps(cue, from, to))
        .flat_map(|(at, cue)| speech_tokens(cue).into_iter().map(move |word| (word, at)))
        .collect();
    let mut runs = near
        .windows(sentence.words.len())
        .filter(|run| run.iter().map(|(word, _)| word).eq(&sentence.words));
    let run = runs.next()?;
    if runs.next().is_some() {
        return None;
    }
    let (first, last) = (run.first()?.1, run.last()?.1);
    let from_ms = clip[first].start_ms().max(sentence.room.0);
    let to_ms = clip[last].end_ms().min(sentence.room.1);
    (to_ms >= from_ms.saturating_add(sentence.cues.len() as u64)).then_some(Retold {
        first,
        last,
        from_ms,
        to_ms,
    })
}

/// The sentences the clip does not replace: those with a cue it does not say
/// ([`unsaid`]), and those over an edge of the span, unless the clip goes on with
/// the very words that stand in the span.
fn kept_sentences<'s>(
    sentences: &'s [Sentence],
    protected: &[Cue],
    given: &[(usize, Cue)],
) -> Vec<&'s Sentence> {
    let said: Vec<Cue> = given.iter().map(|(_, cue)| cue.clone()).collect();
    let unsaid = unsaid(protected, &said);
    let said: Vec<String> = said.iter().flat_map(speech_tokens).collect();
    sentences
        .iter()
        .filter(|sentence| {
            let own: Vec<String> = sentence.cues.iter().flat_map(speech_tokens).collect();
            (sentence.begins_before && !said.starts_with(&own))
                || (sentence.ends_after && !said.ends_with(&own))
                || sentence.cues.iter().any(|cue| unsaid.contains(cue))
        })
        .collect()
}

/// Whether a clip cue goes after a kept sentence (`Some(true)`) or before it: by
/// the order of the clip where the clip says the sentence, by time elsewhere.
/// `None` when it is neither: said together with the sentence.
fn goes_after(at: usize, cue: &Cue, sentence: &Sentence) -> Option<bool> {
    match sentence.retold {
        Some(retold) if at < retold.first => Some(false),
        Some(retold) => (at > retold.last).then_some(true),
        None => goes_after_by_time(cue, sentence),
    }
}

fn goes_after_by_time(cue: &Cue, sentence: &Sentence) -> Option<bool> {
    let middle = middle_ms(cue);
    if middle < sentence.from_ms {
        Some(false)
    } else {
        (middle >= sentence.to_ms).then_some(true)
    }
}

/// At least 3 of 5 of `words` are in `other` too, each as often, heard alike.
fn mostly_in(words: &[String], other: &[String]) -> bool {
    let mut left: Vec<&String> = other.iter().collect();
    let found = words
        .iter()
        .filter(|word| match left.iter().position(|o| alike(word, o)) {
            Some(at) => {
                left.swap_remove(at);
                true
            }
            None => false,
        })
        .count();
    !words.is_empty() && found * CONFIRM_WORDS_DEN >= words.len() * CONFIRM_WORDS_NUM
}

/// One sentence of the clip: the range of its cues.
type ClipSentence = std::ops::Range<usize>;

fn clip_sentences(clip: &[Cue]) -> Vec<ClipSentence> {
    let mut out: Vec<ClipSentence> = Vec::new();
    for (at, cue) in clip.iter().enumerate() {
        match out.last_mut() {
            Some(sentence) if goes_on(&clip[at - 1], cue) => sentence.end = at + 1,
            _ => out.push(at..at + 1),
        }
    }
    out
}

/// The clip cues that have one sure place among the kept sentences, less the
/// words they share with them. A sentence of the clip goes in as a whole: when
/// one of its cues has no sure place, none of them is given.
fn placed(
    given: Vec<(usize, Cue)>,
    kept: &[&Sentence],
    clip: &[Cue],
    heard: &std::collections::HashSet<usize>,
) -> Vec<(usize, Cue)> {
    if kept.is_empty() {
        return given;
    }
    let sentences = clip_sentences(clip);
    let sentence_of = |at: usize| sentences.partition_point(|s| s.end <= at);
    let mut unsure = std::collections::HashSet::new();
    // `(the cue, how many kept sentences stand before it)`.
    let mut slots: Vec<(usize, usize)> = Vec::with_capacity(given.len());
    for (at, cue) in &given {
        let after: Option<Vec<bool>> = kept.iter().map(|k| goes_after(*at, cue, k)).collect();
        match after {
            Some(after) if after.is_sorted_by(|a, b| a >= b) => {
                slots.push((*at, after.iter().filter(|after| **after).count()));
            }
            _ => {
                unsure.insert(sentence_of(*at));
            }
        }
    }
    for (i, &(at, slot)) in slots.iter().enumerate() {
        for &(later, later_slot) in &slots[i + 1..] {
            let together = sentence_of(at) == sentence_of(later);
            if later_slot < slot || (together && later_slot != slot) {
                unsure.extend([sentence_of(at), sentence_of(later)]);
            }
        }
    }
    // Half a sentence next to a kept one would read as a part of it.
    for (i, sentence) in kept.iter().enumerate() {
        let cut = |at: usize| {
            !heard.contains(&at) && !mostly_in(&speech_tokens(&clip[at]), &sentence.words)
        };
        let before = slots.iter().rev().find(|(_, slot)| *slot == i);
        let after = slots.iter().find(|(_, slot)| *slot == i + 1);
        for (beside, at_end) in [(before, true), (after, false)] {
            let Some(own) = beside.map(|(at, _)| sentence_of(*at)) else {
                continue;
            };
            let edge = if at_end { sentences[own].end - 1 } else { sentences[own].start };
            if cut(edge) {
                unsure.insert(own);
            }
        }
    }
    let slot_of = |at: usize| slots.iter().find(|(a, _)| *a == at).map(|(_, slot)| *slot);
    let mut out = Vec::with_capacity(given.len());
    for (at, cue) in given {
        let Some(slot) = slot_of(at).filter(|_| !unsure.contains(&sentence_of(at))) else {
            continue;
        };
        let near = |k: &Sentence, gap: u64| {
            overlaps(&cue, k.from_ms.saturating_sub(gap), k.to_ms.saturating_add(gap))
        };
        let own = kept
            .iter()
            .enumerate()
            .filter(|(_, k)| near(k, NEIGHBOUR_GAP_MS))
            .try_fold(cue.clone(), |cue, (i, k)| without_copy(cue, &k.words, i < slot));
        let Some(own) = own else { continue };
        let words = speech_tokens(&own);
        if kept.iter().any(|k| near(k, CONFIRM_SLACK_MS) && mostly_in(&words, &k.words)) {
            // Another hearing of the kept sentence, inside one of the clip.
            unsure.insert(sentence_of(at));
            continue;
        }
        out.push((at, own));
    }
    out.retain(|(at, _)| !unsure.contains(&sentence_of(*at)));
    out
}

/// Splits a clip against the track: the protected sentences the clip does not say
/// stay whole, and the clip gives only what goes before or after them and is not
/// a copy of a neighbour. `clip` is the retry before it was cut to the span,
/// `given` what may be written of it. Returns `(from the clip, kept)`.
fn keep_previous_words(
    given: Vec<Cue>,
    clip: &[Cue],
    cues: &[Cue],
    span: LoopSpan,
    protected: &[Cue],
) -> (Vec<Cue>, Vec<Cue>) {
    let mut given: Vec<(usize, Cue)> = given
        .into_iter()
        .map(|cue| {
            let text = cue.speech().unwrap_or_default();
            let at = clip
                .iter()
                .position(|c| {
                    overlaps(c, cue.start_ms(), cue.end_ms())
                        && c.speech().is_some_and(|said| said.contains(text))
                })
                .unwrap_or_else(|| {
                    let later = clip.partition_point(|c| c.start_ms() <= cue.start_ms());
                    later.saturating_sub(1)
                });
            (at, cue)
        })
        .collect();
    let heard = given.iter().map(|(at, _)| *at).collect();
    let (inside, outside): (Vec<&Cue>, Vec<&Cue>) = cues
        .iter()
        .partition(|cue| overlaps(cue, span.from_ms, span.to_ms));
    let own_texts: std::collections::HashSet<String> =
        inside.iter().map(|cue| speech_tokens(cue).concat()).collect();
    given.retain(|(_, cue)| {
        let text = speech_tokens(cue).concat();
        let from = cue.start_ms().saturating_sub(NEIGHBOUR_GAP_MS);
        let to = cue.end_ms().saturating_add(NEIGHBOUR_GAP_MS);
        text.chars().count() < NEIGHBOUR_COPY_MIN_CHARS
            || own_texts.contains(&text)
            || !outside
                .iter()
                .any(|n| overlaps(n, from, to) && speech_tokens(n).concat().contains(&text))
    });
    let sentences = protected_sentences(cues, span, protected, clip);
    // A clip cue without a sure place is not given, which may leave another
    // sentence unsaid.
    let kept = loop {
        let kept = kept_sentences(&sentences, protected, &given);
        let before = given.clone();
        given = placed(given, &kept, clip, &heard);
        if given == before {
            break kept;
        }
    };
    // Times follow the order: a kept sentence that the clip puts elsewhere than
    // its stretched times do takes the times of the clip.
    let kept: Vec<(&Sentence, u64, u64, bool)> = kept
        .into_iter()
        .map(|k| match k.retold {
            Some(retold)
                if given
                    .iter()
                    .any(|(at, cue)| goes_after(*at, cue, k) != goes_after_by_time(cue, k)) =>
            {
                (k, retold.from_ms, retold.to_ms, true)
            }
            _ => (k, k.from_ms, k.to_ms, false),
        })
        .collect();
    let given = given
        .into_iter()
        .map(|(at, cue)| {
            // Cut to the room between the kept sentences.
            let (mut from, mut to) = (cue.start_ms(), cue.end_ms());
            for (k, k_from, k_to, _) in &kept {
                match goes_after(at, &cue, k) {
                    Some(true) => from = from.max(*k_to),
                    Some(false) => to = to.min(*k_from),
                    None => {}
                }
            }
            cue.with_times(from, to.max(from.saturating_add(1)))
        })
        .collect();
    let kept = kept
        .into_iter()
        .flat_map(|(k, from, to, moved)| {
            if moved {
                spread(&k.cues, from, to)
            } else {
                k.cues.clone()
            }
        })
        .collect();
    (given, kept)
}

/// The cues of one sentence put one after another over `[from_ms, to_ms)`, each
/// for its share of the letters.
fn spread(cues: &[Cue], from_ms: u64, to_ms: u64) -> Vec<Cue> {
    let letters = |cue: &Cue| cue.speech().unwrap_or_default().chars().count().max(1) as u64;
    let all: u64 = cues.iter().map(letters).sum();
    // Each cue lasts at least 1 ms.
    let spare = to_ms.saturating_sub(from_ms).saturating_sub(cues.len() as u64);
    let mut done = 0;
    cues.iter()
        .zip(0u64..)
        .map(|(cue, i)| {
            let start = from_ms + i + spare * done / all.max(1);
            done += letters(cue);
            cue.clone().with_times(start, from_ms + i + 1 + spare * done / all.max(1))
        })
        .collect()
}

/// The mark of a sure loop no clip repaired. The first copy of the repeated
/// phrase stays in front of it: it may be what was really said.
fn unrecovered(cues: &[Cue], lost: LoopSpan) -> Vec<Cue> {
    let first = cues
        .iter()
        .find(|cue| overlaps(cue, lost.from_ms, lost.to_ms) && cue.speech().is_some())
        .filter(|cue| {
            let text = normalize_cue_text(cue.speech().unwrap_or_default());
            !is_single_token_run(&text, HALLUCINATION_LOOP_MIN_RUN)
        })
        .cloned();
    let mut marker = LostSpan::unrecoverable(lost);
    let mut out = Vec::new();
    if let Some(first) = first {
        marker.cue_from_ms = first
            .end_ms()
            .min(marker.to_ms.saturating_sub(1))
            .max(marker.from_ms);
        out.push(first);
    }
    out.push(Cue::Lost(marker));
    out
}

fn mark_unrecovered(cues: Vec<Cue>, lost: LoopSpan) -> Vec<Cue> {
    let marked = unrecovered(&cues, lost);
    replace_range(cues, lost.from_ms, lost.to_ms, marked)
}

/// The part of a sure loop that `given` says nothing about, or `None` when it
/// speaks there: a cue with its middle inside, or over half of the loop.
fn silent_part(given: &[Cue], sure: LoopSpan) -> Option<LoopSpan> {
    let mut silent = sure;
    for cue in given
        .iter()
        .filter(|cue| cue.speech().is_some() && overlaps(cue, sure.from_ms, sure.to_ms))
    {
        let covered = cue.end_ms().min(sure.to_ms) - cue.start_ms().max(sure.from_ms);
        if (sure.from_ms..sure.to_ms).contains(&middle_ms(cue))
            || covered * 2 >= sure.duration_ms()
        {
            return None;
        }
        if cue.start_ms() <= sure.from_ms {
            silent.from_ms = silent.from_ms.max(cue.end_ms());
        } else {
            silent.to_ms = silent.to_ms.min(cue.start_ms());
        }
    }
    (silent.from_ms < silent.to_ms).then_some(silent)
}

/// The text of the cues in `[from_ms, to_ms)`, for the job log.
fn text_in(cues: &[Cue], from_ms: u64, to_ms: u64) -> String {
    render_cues(cues)
        .into_iter()
        .filter(|cue| cue.start_ms < to_ms && cue.end_ms > from_ms)
        .map(|cue| cue.text.trim().to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Drops every cue that overlaps `[from_ms, to_ms)` and puts `replacement` in.
fn replace_range(cues: Vec<Cue>, from_ms: u64, to_ms: u64, replacement: Vec<Cue>) -> Vec<Cue> {
    let to_ms = to_ms.max(from_ms.saturating_add(1));
    let mut out: Vec<Cue> = cues
        .into_iter()
        .filter(|cue| cue.end_ms() <= from_ms || cue.start_ms() >= to_ms)
        .collect();
    out.extend(replacement);
    out.sort_by_key(|cue| (cue.start_ms(), cue.end_ms()));
    out
}

/// Cues overlapping `[from_ms, to_ms)`, cut to it. A lost span is cut too, so
/// its marker never claims audio outside the range.
fn clip_to_range(cues: Vec<Cue>, from_ms: u64, to_ms: u64) -> Vec<Cue> {
    let to_ms = to_ms.max(from_ms.saturating_add(1));
    cues.into_iter()
        .filter_map(|cue| {
            if cue.end_ms() <= from_ms || cue.start_ms() >= to_ms {
                return None;
            }
            if let Cue::Speech(segment) = &cue {
                if normalize_cue_text(&segment.text).is_empty() {
                    return None;
                }
            }
            let start_ms = cue.start_ms().max(from_ms);
            let end_ms = cue.end_ms().min(to_ms).max(start_ms.saturating_add(1));
            let cue = match cue {
                Cue::Lost(span) => {
                    let span_from = span.from_ms.max(from_ms);
                    Cue::Lost(LostSpan {
                        from_ms: span_from,
                        to_ms: span.to_ms.min(to_ms).max(span_from),
                        ..span
                    })
                }
                speech => speech,
            };
            Some(cue.with_times(start_ms, end_ms))
        })
        .collect()
}

/// For each lost span or raw loop: decode the span ±[`LOOP_RETRY_MARGIN_MS`] on
/// its own, up to [`LOOP_SPAN_MAX_RETRIES`] times, and splice an accepted clip
/// in; otherwise mark the span unrecoverable. Ends with a collapse pass so no
/// raw loop is left. `media_end_ms` bounds the clip windows.
async fn recover_lost_spans<D: RangeDecoder>(
    mut cues: Vec<Cue>,
    media_end_ms: u64,
    cancel: &CancellationToken,
    decoder: &mut D,
    note: NoteSink<'_>,
) -> Result<(Vec<Cue>, AsrLoopQuality), CleanupError> {
    if cancel.is_cancelled() {
        return Err(CleanupError::Cancelled);
    }
    let targets = recovery_targets(&cues);
    if targets.is_empty() {
        return Ok((cues, AsrLoopQuality::default()));
    }

    let mut quality = AsrLoopQuality {
        loop_spans_found: targets.len() as u32,
        ..Default::default()
    };
    note(CleanupNote::RecoveryStarted {
        spans: targets.len(),
    });

    let sure = sure_targets(&cues);
    for (span_index, span) in targets.into_iter().enumerate() {
        // Outside a sure loop the text may be real speech: it is replaced only
        // by words two different decodes agree on.
        let needs_agreement = !sure
            .iter()
            .any(|s| s.from_ms <= span.from_ms && s.to_ms >= span.to_ms);
        let decoded = spoken_texts(&cues, span);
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

        // The answers of the attempts that decoded, with their words.
        let mut answers = Vec::new();
        // `(from the clip, kept from the track, the words of the clip)`.
        let mut recovered = None;
        // Both retries say what the track says.
        let mut confirmed = false;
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
            let (answer, words) = word_log::capture(decoder.decode_range(ClipRequest {
                from_ms: clip_from,
                to_ms: clip_to,
                span_index,
                attempt,
            }))
            .await;
            let clip = match answer {
                Err(RangeAbort::Cancelled) => return Err(CleanupError::Cancelled),
                Err(RangeAbort::Fatal(message)) => return Err(CleanupError::Fatal(message)),
                // A stop that came while the clip was decoded wins over its result.
                Ok(_) if cancel.is_cancelled() => return Err(CleanupError::Cancelled),
                Ok(RangeDecode::Failed) => continue,
                // The whole clip, before it is cut to the target: a loop that only
                // partly falls in the target would stay under the threshold.
                Ok(RangeDecode::Segments(segments)) => {
                    collapse_cues(speech_cues(segments), note, chunk_collapsed)
                }
            };
            if needs_agreement {
                answers.push((clip, words));
                continue;
            }
            // A sure loop is not repaired by one thin cue of its own words.
            let accepted = accept_clip(clip, clip_from, span, &cues).filter(|accepted| {
                let thin = accepted.len() == 1 && !find_suspect_spans_in(accepted).is_empty();
                !thin || spoken_texts(accepted, span)
                    .iter()
                    .any(|text| !decoded.iter().any(|old| old.contains(text)))
            });
            if let Some(accepted) = accepted {
                recovered = Some((accepted, Vec::new(), words));
                break;
            }
        }
        if needs_agreement && answers.len() > 1 {
            let tracks: Vec<Vec<Cue>> = answers
                .iter()
                .map(|(clip, _)| clip.iter().cloned().map(|c| c.shifted(clip_from)).collect())
                .collect();
            let protected = protected_cues(&cues, span, &sure, &tracks);
            let before = word_counts(
                cues.iter()
                    .filter(|cue| overlaps(cue, span.from_ms, span.to_ms)),
            );
            let mut choice = None;
            for (primary, other) in [(0, 1), (1, 0)] {
                let clip = answers[primary].0.clone();
                let Some(accepted) = accept_clip(clip, clip_from, span, &cues) else {
                    continue;
                };
                let confirmed = confirmed_cues(accepted, &tracks[other], &sure);
                let (given, kept) = keep_previous_words(confirmed, &tracks[primary], &cues, span, &protected);
                let adds = word_counts(&given)
                    .iter()
                    .any(|(word, n)| *n > before.get(word).copied().unwrap_or(0));
                if adds {
                    choice = Some((primary, given, kept));
                    break;
                }
            }
            let inside: Vec<Cue> = cues
                .iter()
                .filter(|cue| overlaps(cue, span.from_ms, span.to_ms))
                .cloned()
                .collect();
            confirmed = tracks.iter().all(|track| unsaid(&inside, track).is_empty());
            if let Some((primary, given, kept)) = choice {
                recovered = Some((given, kept, answers.swap_remove(primary).1));
            }
        }

        if cancel.is_cancelled() {
            return Err(CleanupError::Cancelled);
        }
        let span_min = span.duration_ms() as f64 / 60_000.0;
        let old = text_in(&cues, span.from_ms, span.to_ms);
        match recovered {
            Some((mut accepted, kept, words)) => {
                // Words found next to a sure loop do not repair the loop.
                let mut marked = Vec::new();
                let mut lost_ms = 0;
                if needs_agreement {
                    for part in sure
                        .iter()
                        .filter(|s| s.from_ms < span.to_ms && s.to_ms > span.from_ms)
                        .filter_map(|s| silent_part(&accepted, *s))
                    {
                        lost_ms += part.duration_ms();
                        marked.extend(clip_to_range(
                            unrecovered(&cues, part),
                            part.from_ms,
                            part.to_ms,
                        ));
                    }
                }
                let lost_min = lost_ms as f64 / 60_000.0;
                quality.minutes_recovered += (span_min - lost_min).max(0.0);
                quality.minutes_unrecoverable += lost_min;
                // Card 145: only the cues the clip gave take its words.
                let given: Vec<TimedSegment> = accepted
                    .iter()
                    .filter_map(|cue| match cue {
                        Cue::Speech(segment) => Some(TimedSegment {
                            start_ms: segment.start_ms.saturating_sub(clip_from),
                            end_ms: segment.end_ms.saturating_sub(clip_from),
                            ..segment.clone()
                        }),
                        Cue::Lost(_) => None,
                    })
                    .collect();
                word_log::redecoded_clip(words, clip_from, &given);
                accepted.extend(kept);
                accepted.extend(marked);
                accepted.sort_by_key(|cue| (cue.start_ms(), cue.end_ms()));
                // Not cut to the span: a kept sentence may have moved past its end.
                let new = text_in(&accepted, 0, u64::MAX);
                cues = replace_range(cues, span.from_ms, span.to_ms, accepted);
                note(CleanupNote::Replaced {
                    target: span,
                    reason: if needs_agreement {
                        "both retries agree"
                    } else {
                        "the retry repairs a sure loop"
                    },
                    old,
                    new,
                });
            }
            None => {
                // Only what is surely lost is marked so; the suspect cues
                // around it stay as decoded.
                let lost: Vec<LoopSpan> = sure
                    .iter()
                    .filter(|s| s.from_ms < span.to_ms && s.to_ms > span.from_ms)
                    .copied()
                    .collect();
                if !(lost.is_empty() && confirmed) {
                    quality.minutes_unrecoverable += span_min;
                }
                if lost.is_empty() {
                    note(CleanupNote::Kept { target: span, confirmed });
                    continue;
                }
                for lost in lost {
                    cues = mark_unrecovered(cues, lost);
                }
                note(CleanupNote::Replaced {
                    target: span,
                    reason: "sure loop not repaired",
                    old,
                    new: text_in(&cues, span.from_ms, span.to_ms),
                });
            }
        }
    }

    // Final honesty pass: never leave raw loops in the artefact.
    let (cues, final_stats) = collapse_loops_in(cues);
    if final_stats.had_loops() {
        note(CleanupNote::PostRecoveryCollapsed {
            runs: final_stats.collapsed_runs,
        });
    }
    if cancel.is_cancelled() {
        return Err(CleanupError::Cancelled);
    }
    Ok((cues, quality))
}

/// A clip cue that reaches into the target by no more than this, with its middle
/// outside, is the neighbour's: two decodes do not cut cues at the same instant.
const EDGE_JITTER_MS: u64 = 1_000;

/// What a clip cue says inside `span`. A cue with its middle outside also says
/// what the track has around the span: those words are taken off, the rest is
/// kept, for nothing else would tell of them.
fn own_part(cue: Cue, span: LoopSpan, track: &[Cue]) -> Option<Cue> {
    let (from, to) = (cue.start_ms(), cue.end_ms());
    if matches!(cue, Cue::Lost(_)) || (span.from_ms..span.to_ms).contains(&middle_ms(&cue)) {
        return Some(cue);
    }
    let inside_ms = to.min(span.to_ms).saturating_sub(from.max(span.from_ms));
    if inside_ms <= EDGE_JITTER_MS.min(span.duration_ms() / 2) {
        return None;
    }
    let around = |from_ms: u64, to_ms: u64| -> Vec<String> {
        track
            .iter()
            .filter(|n| !overlaps(n, span.from_ms, span.to_ms) && overlaps(n, from_ms, to_ms))
            .flat_map(speech_tokens)
            .collect()
    };
    let mut own = Some(cue);
    if from < span.from_ms {
        let before = around(from.saturating_sub(NEIGHBOUR_GAP_MS), span.from_ms);
        own = own.and_then(|cue| without_copy(cue, &before, true));
    }
    if to > span.to_ms {
        let after = around(span.to_ms, to.saturating_add(NEIGHBOUR_GAP_MS));
        own = own.and_then(|cue| without_copy(cue, &after, false));
    }
    own
}

/// The cues a collapsed clip gives for `span` on the track timeline, or `None`
/// when the clip is no better than the loop it should replace.
fn accept_clip(
    clip: Vec<Cue>,
    clip_from: u64,
    span: LoopSpan,
    track: &[Cue],
) -> Option<Vec<Cue>> {
    let own = clip
        .into_iter()
        .filter_map(|cue| own_part(cue.shifted(clip_from), span, track))
        .collect();
    let clipped = clip_to_range(own, span.from_ms, span.to_ms);
    if clipped.is_empty() {
        return None;
    }
    let lost_ms: u64 = clipped
        .iter()
        .filter(|cue| matches!(cue, Cue::Lost(_)))
        .map(|cue| cue.end_ms().saturating_sub(cue.start_ms()))
        .sum();
    if lost_ms >= span.duration_ms() / 2 {
        return None;
    }
    if !find_loop_spans_in(&clipped).is_empty() {
        return None;
    }
    let loose_ms: u64 = loose_loop_spans(&clipped).iter().map(|s| s.duration_ms()).sum();
    if loose_ms >= span.duration_ms() / 2 {
        return None;
    }
    // A clip that repeats itself for most of the target repairs nothing.
    if repeat_ms(&clipped) >= span.duration_ms() / 2 {
        return None;
    }
    let (collapsed, stats) = collapse_loops_in(clipped.clone());
    if stats.had_loops() && stats.lost_ms >= span.duration_ms() / 2 {
        return None;
    }
    // Small losses stay, inside the target (L5): nothing is dropped silently.
    let accepted = if stats.had_loops() { collapsed } else { clipped };
    (!accepted.is_empty()).then_some(accepted)
}

#[cfg(test)]
#[path = "transcript_cleanup_tests.rs"]
mod tests;
