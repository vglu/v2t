use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// One factual transcription segment on its source track's timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimedSegment {
    #[serde(alias = "start_ms")]
    pub start_ms: u64,
    #[serde(alias = "end_ms")]
    pub end_ms: u64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
}

/// One factual word-level timing used to rebuild WebVTT cues.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimedWord {
    #[serde(alias = "start_ms")]
    pub start_ms: u64,
    #[serde(alias = "end_ms")]
    pub end_ms: u64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
}

/// Overlap between consecutive media chunks when exporting WebVTT (seconds).
///
/// Must be large enough that a later chunk can cover speech lost at the tail of
/// an earlier chunk. Local Whisper often stops ~2–3 minutes before the end of a
/// long chunk; a 2.5s overlap cannot recover that.
pub const CHUNK_OVERLAP_SECS: f64 = 45.0;

const CUE_MAX_CHARS: usize = 64;
const CUE_MAX_DURATION_MS: u64 = 10_000;
const CUE_GAP_BREAK_MS: u64 = 500;
pub(crate) const OVERLAP_NEAR_DUP_START_MS: u64 = 1_500;

/// A plain transcript paired with factual segment-level timings when available.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimedTranscript {
    pub text: String,
    pub segments: Vec<TimedSegment>,
}

impl TimedTranscript {
    /// Build the legacy plain-text result without inventing timestamps.
    pub fn plain_text_only(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            segments: Vec::new(),
        }
    }

    /// Build a transcript whose plain `text` matches the timed segments.
    pub fn from_segments(segments: Vec<TimedSegment>) -> Self {
        let text = plain_text_from_segments(&segments);
        Self { text, segments }
    }

    /// True when ASR produced text but no timed cues (VTT will be a skipped stub).
    pub fn timed_export_skipped(&self) -> bool {
        !self.text.trim().is_empty() && self.segments.is_empty()
    }
}

/// Join cue texts into one plain transcript (voice tags stripped).
///
/// This is the single source of truth for `.txt` whenever timed segments exist:
/// `.vtt` cues and `.txt` must describe the same words in the same order.
pub fn plain_text_from_segments(segments: &[TimedSegment]) -> String {
    segments
        .iter()
        .map(|segment| {
            let (_, body) = extract_voice_speaker(&segment.text);
            body.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Default paragraph stamp interval for `.txt` derived from VTT cues (45 s).
pub const TXT_PARAGRAPH_STAMP_MS: u64 = 45_000;

/// Build `.txt` from timed cues with `[HH:MM:SS]` stamps every ~30–60 s of media time.
///
/// Words match the VTT cue order; stamps are derived from cue start times (not invented speech).
pub fn plain_text_from_segments_with_stamps(
    segments: &[TimedSegment],
    stamp_interval_ms: u64,
) -> String {
    let interval = stamp_interval_ms.max(1);
    let mut paragraphs: Vec<(u64, Vec<String>)> = Vec::new();
    for segment in segments {
        let (_, body) = extract_voice_speaker(&segment.text);
        let words = body
            .split_whitespace()
            .map(str::to_string)
            .collect::<Vec<_>>();
        if words.is_empty() {
            continue;
        }
        let bucket = segment.start_ms / interval;
        let stamp_ms = bucket * interval;
        if let Some((last_stamp, texts)) = paragraphs.last_mut() {
            if *last_stamp == stamp_ms {
                texts.extend(words);
                continue;
            }
        }
        paragraphs.push((stamp_ms, words));
    }
    paragraphs
        .into_iter()
        .map(|(stamp_ms, words)| {
            format!("[{}] {}", format_timestamp_hms(stamp_ms), words.join(" "))
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn format_timestamp_hms(ms: u64) -> String {
    let total_secs = ms / 1000;
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

/// Reject unusable source segments. Ordering is deliberately not checked here:
/// a formatter preserves source order, while chunk merging sorts explicitly.
pub fn validate_segments(segments: &[TimedSegment]) -> Result<(), String> {
    for (index, segment) in segments.iter().enumerate() {
        if segment.end_ms <= segment.start_ms {
            return Err(format!(
                "Invalid timed segment {index}: end_ms must be greater than start_ms"
            ));
        }
        if segment.text.trim().is_empty() {
            return Err(format!(
                "Invalid timed segment {index}: text must not be empty"
            ));
        }
    }
    Ok(())
}

/// Format milliseconds as a WebVTT timestamp. Hours are never truncated.
pub fn format_timestamp(milliseconds: u64) -> String {
    let hours = milliseconds / 3_600_000;
    let minutes = (milliseconds / 60_000) % 60;
    let seconds = (milliseconds / 1_000) % 60;
    let millis = milliseconds % 1_000;
    format!("{hours:02}:{minutes:02}:{seconds:02}.{millis:03}")
}

/// Parse the strict timestamp shape emitted by [`format_timestamp`].
pub fn parse_timestamp(timestamp: &str) -> Result<u64, String> {
    let (clock, millis) = timestamp
        .split_once('.')
        .ok_or_else(|| format!("Invalid WebVTT timestamp: {timestamp}"))?;
    if millis.len() != 3 || !millis.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("Invalid WebVTT timestamp: {timestamp}"));
    }

    let mut parts = clock.split(':');
    let hours = parts
        .next()
        .filter(|part| part.len() >= 2 && part.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or_else(|| format!("Invalid WebVTT timestamp: {timestamp}"))?;
    let minutes = parts
        .next()
        .filter(|part| part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or_else(|| format!("Invalid WebVTT timestamp: {timestamp}"))?;
    let seconds = parts
        .next()
        .filter(|part| part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or_else(|| format!("Invalid WebVTT timestamp: {timestamp}"))?;
    if parts.next().is_some() {
        return Err(format!("Invalid WebVTT timestamp: {timestamp}"));
    }

    let hours = hours
        .parse::<u64>()
        .map_err(|_| format!("Invalid WebVTT timestamp: {timestamp}"))?;
    let minutes = minutes
        .parse::<u64>()
        .map_err(|_| format!("Invalid WebVTT timestamp: {timestamp}"))?;
    let seconds = seconds
        .parse::<u64>()
        .map_err(|_| format!("Invalid WebVTT timestamp: {timestamp}"))?;
    let millis = millis
        .parse::<u64>()
        .map_err(|_| format!("Invalid WebVTT timestamp: {timestamp}"))?;
    if minutes >= 60 || seconds >= 60 {
        return Err(format!("Invalid WebVTT timestamp: {timestamp}"));
    }

    hours
        .checked_mul(3_600_000)
        .and_then(|value| value.checked_add(minutes * 60_000))
        .and_then(|value| value.checked_add(seconds * 1_000))
        .and_then(|value| value.checked_add(millis))
        .ok_or_else(|| format!("WebVTT timestamp overflow: {timestamp}"))
}

/// Serialize factual segments as a WebVTT document.
pub fn format_webvtt(segments: &[TimedSegment]) -> Result<String, String> {
    validate_segments(segments)?;

    let mut output = String::from("WEBVTT\n\n");
    for segment in segments {
        writeln!(
            output,
            "{} --> {}",
            format_timestamp(segment.start_ms),
            format_timestamp(segment.end_ms)
        )
        .expect("writing to String cannot fail");
        let payload = wrap_speaker_payload(segment);
        output.push_str(&escape_cue_payload(&payload));
        output.push_str("\n\n");
    }
    if !segments.is_empty() {
        output.pop();
    }
    Ok(output)
}

/// SubRip of the same cues as [`format_webvtt`]; a speaker is written as `Name: `.
pub fn format_srt(segments: &[TimedSegment]) -> Result<String, String> {
    validate_segments(segments)?;

    let time = |ms| format_timestamp(ms).replace('.', ",");
    let cues = segments.iter().enumerate().map(|(index, segment)| {
        // A blank line ends a cue here too.
        let text = segment
            .text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let speaker = segment.speaker.as_deref().filter(|name| !name.trim().is_empty());
        format!(
            "{}\n{} --> {}\n{}{text}\n",
            index + 1,
            time(segment.start_ms),
            time(segment.end_ms),
            speaker.map(|name| format!("{name}: ")).unwrap_or_default(),
        )
    });
    Ok(cues.collect::<Vec<_>>().join("\n"))
}

fn wrap_speaker_payload(segment: &TimedSegment) -> String {
    let Some(speaker) = segment.speaker.as_deref() else {
        return segment.text.clone();
    };
    if segment.text.contains("<v ") {
        return segment.text.clone();
    }
    let Some(sanitized) = sanitize_voice_name(speaker) else {
        return segment.text.clone();
    };
    format!("<v {sanitized}>{}</v>", segment.text)
}

/// Parse a leading WebVTT voice tag into `(speaker, body without the wrapper)`.
///
/// Accepts `<v Name>…</v>` (optional trailing text after `</v>`) or `<v Name>rest`.
pub fn extract_voice_speaker(text: &str) -> (Option<String>, String) {
    let trimmed = text.trim_start();
    let Some(after_v) = trimmed.strip_prefix("<v ") else {
        return (None, text.to_string());
    };
    let Some(name_end) = after_v.find('>') else {
        return (None, text.to_string());
    };
    let name = after_v[..name_end].trim();
    if name.is_empty() {
        return (None, text.to_string());
    }
    let after_open = &after_v[name_end + 1..];
    if let Some(close_at) = after_open.find("</v>") {
        let inner = &after_open[..close_at];
        let after_close = &after_open[close_at + 4..];
        let body = format!("{inner}{after_close}");
        return (Some(name.to_string()), body);
    }
    (Some(name.to_string()), after_open.to_string())
}

/// Rebuild cue-sized segments from factual word timings (no invented timestamps).
///
/// Whisper token clocks can step backward between tokens; spoken order is kept
/// and only the clock is repaired so every cue has `end_ms > start_ms`.
pub fn build_cues_from_words(words: &[TimedWord]) -> Result<Vec<TimedSegment>, String> {
    let mut usable: Vec<TimedWord> = Vec::with_capacity(words.len());
    for word in words {
        let text = word.text.trim();
        if text.is_empty() {
            continue;
        }
        let start_ms = word.start_ms;
        let end_ms = word.end_ms.max(start_ms.saturating_add(1));
        usable.push(TimedWord {
            start_ms,
            end_ms,
            text: text.to_string(),
            speaker: word.speaker.clone(),
        });
    }
    if usable.is_empty() {
        return Ok(Vec::new());
    }
    enforce_monotonic_word_timings(&mut usable);

    let mut segments = Vec::new();
    let mut cue_start = 0usize;
    let mut index = 0usize;
    while index < usable.len() {
        let is_last = index + 1 >= usable.len();
        if is_last {
            segments.push(cue_from_words(&usable[cue_start..=index]));
            break;
        }

        let next = index + 1;
        let gap = usable[next].start_ms.saturating_sub(usable[index].end_ms);
        let chars_with_next = cue_char_len(&usable[cue_start..=next]);
        let duration_with_next = usable[next]
            .end_ms
            .saturating_sub(usable[cue_start].start_ms);

        let hard_break = word_ends_sentence(&usable[index].text)
            || gap >= CUE_GAP_BREAK_MS
            || usable[index].speaker != usable[next].speaker;

        if hard_break {
            segments.push(cue_from_words(&usable[cue_start..=index]));
            cue_start = index + 1;
            index += 1;
            continue;
        }

        let over_budget =
            chars_with_next > CUE_MAX_CHARS || duration_with_next > CUE_MAX_DURATION_MS;
        if over_budget {
            // Cannot include `next`. End the cue on the last strong word so we do
            // not leave orphans like "a" / "to" / "of" at the cue boundary.
            let rel_end = best_soft_break_end(&usable[cue_start..=index]);
            let abs_end = cue_start + rel_end;
            segments.push(cue_from_words(&usable[cue_start..=abs_end]));
            cue_start = abs_end + 1;
            index = cue_start;
            continue;
        }

        index += 1;
    }

    validate_segments(&segments)?;
    Ok(segments)
}

/// Keep source (spoken) order; bump start/end so the clock never steps backward.
fn enforce_monotonic_word_timings(words: &mut [TimedWord]) {
    let mut prev_start = 0u64;
    for (i, word) in words.iter_mut().enumerate() {
        if i > 0 {
            word.start_ms = word.start_ms.max(prev_start);
        }
        word.end_ms = word.end_ms.max(word.start_ms.saturating_add(1));
        prev_start = word.start_ms;
    }
}

fn word_ends_sentence(text: &str) -> bool {
    text.chars()
        .last()
        .is_some_and(|ch| matches!(ch, '.' | '?' | '!' | '。'))
}

/// Prefer ending a soft-wrapped cue on a content word; leave trailing weak
/// function words for the next cue. Always returns an index into `words`.
fn best_soft_break_end(words: &[TimedWord]) -> usize {
    debug_assert!(!words.is_empty());
    if words.len() == 1 {
        return 0;
    }
    for i in (0..words.len()).rev() {
        if !is_weak_cue_tail(&words[i].text) {
            return i;
        }
    }
    0
}

fn is_weak_cue_tail(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    if word_ends_sentence(trimmed) {
        return false;
    }
    let core = trimmed.trim_matches(|ch: char| {
        matches!(ch, ',' | ';' | ':' | '"' | '\'' | '`' | '(' | ')' | '[' | ']')
    });
    if core.is_empty() {
        return true;
    }
    let lower = core.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "a" | "an"
            | "the"
            | "to"
            | "of"
            | "in"
            | "on"
            | "at"
            | "or"
            | "and"
            | "for"
            | "but"
            | "if"
            | "as"
            | "by"
            | "is"
            | "it"
            | "we"
            | "me"
            | "be"
            | "so"
            | "do"
            | "my"
            | "no"
            | "uh"
            | "um"
            | "oh"
            | "i"
    ) || (core.chars().count() <= 2 && core.chars().all(|ch| ch.is_alphabetic()))
}

fn cue_char_len(words: &[TimedWord]) -> usize {
    let mut len = 0usize;
    for (i, word) in words.iter().enumerate() {
        if i > 0 {
            len += 1;
        }
        len += word.text.chars().count();
    }
    len
}

fn cue_from_words(words: &[TimedWord]) -> TimedSegment {
    // Min/max across the whole group — not first-start/last-end — so a word whose
    // clock stepped back cannot produce end_ms <= start_ms.
    let start_ms = words
        .iter()
        .map(|word| word.start_ms)
        .min()
        .expect("cue_from_words requires a nonempty word slice");
    let end_ms = words
        .iter()
        .map(|word| word.end_ms)
        .max()
        .expect("cue_from_words requires a nonempty word slice")
        .max(start_ms.saturating_add(1));
    let text = words
        .iter()
        .map(|word| word.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let speaker = {
        let first = &words[0].speaker;
        if words.iter().all(|word| &word.speaker == first) {
            first.clone()
        } else {
            None
        }
    };
    let cue = TimedSegment {
        start_ms,
        end_ms,
        text,
        speaker,
    };
    crate::word_log::note(&cue, words);
    cue
}

fn escape_cue_payload(text: &str) -> String {
    // A blank line ends a WebVTT cue, so whitespace-only lines are dropped;
    // single line breaks inside the text stay.
    let normalized = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let mut output = String::with_capacity(normalized.len());
    let mut remainder = normalized.as_str();

    while let Some(position) = remainder.find('<') {
        escape_plain_payload(&remainder[..position], &mut output);
        remainder = &remainder[position..];
        if let Some(close) = remainder.find('>') {
            let candidate = &remainder[..=close];
            if let Some(preserved) = preserve_safe_webvtt_tag(candidate) {
                output.push_str(&preserved);
                remainder = &remainder[close + 1..];
                continue;
            }
        }
        output.push_str("&lt;");
        remainder = &remainder['<'.len_utf8()..];
    }
    escape_plain_payload(remainder, &mut output);
    output
}

fn escape_plain_payload(text: &str, output: &mut String) {
    // TASK-ASR-L6: do not emit HTML entities (`&amp;`, `&gt;`) into `.vtt` / `.txt`.
    // Only neutralize NUL; unsafe bare `<` is handled by the caller via `&lt;`.
    // The one exception is `-->`: WebVTT forbids it in cue text, and parsers drop
    // the rest of the cue when they meet it. It holds no `<`, so the caller never
    // splits it between two plain chunks.
    for character in text.replace("-->", "--&gt;").chars() {
        match character {
            '\0' => output.push('\u{fffd}'),
            _ => output.push(character),
        }
    }
}

/// Preserve only exact safe basic tags (`<i>`, `</b>`, …) and spec-like voice tags
/// (`<v Alice>`, `</v>`) with a sanitized voice name. Attributes / unknown tags escape.
fn preserve_safe_webvtt_tag(candidate: &str) -> Option<String> {
    let inner = candidate.strip_prefix('<')?.strip_suffix('>')?;
    if inner.is_empty() || inner.contains(['<', '>', '\0', '\n', '\r']) {
        return None;
    }

    const BASIC: &[&str] = &[
        "i", "/i", "b", "/b", "u", "/u", "c", "/c", "ruby", "/ruby", "rt", "/rt", "lang", "/lang",
        "/v",
    ];
    if BASIC.iter().any(|tag| inner == *tag) {
        return Some(candidate.to_string());
    }

    // Spec-like voice open tag: `<v Voice Name>` (no attributes / classes).
    let voice_name = inner.strip_prefix("v ")?;
    let sanitized = sanitize_voice_name(voice_name)?;
    // A name ending in `--` would form `-->` with the closing bracket. Parsers
    // trim the annotation, so a space keeps both the tag and the name intact.
    let separator = if sanitized.ends_with("--") { " " } else { "" };
    Some(format!("<v {sanitized}{separator}>"))
}

fn sanitize_voice_name(voice_name: &str) -> Option<String> {
    if voice_name.is_empty() {
        return None;
    }
    let sanitized: String = voice_name
        .chars()
        .map(|ch| match ch {
            c if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '\'') => c,
            _ => '\u{fffd}',
        })
        .collect();
    if sanitized
        .chars()
        .all(|c| c == '\u{fffd}' || c.is_whitespace())
    {
        return None;
    }
    Some(sanitized)
}

/// Move the times written inside a lost-span marker together with its cue.
///
/// `end_ms` is the cue end before the move: a marker cue cut to the chunk
/// duration must not claim audio past it. Only the exact wording produced by
/// [`lost_loop_marker`] / [`unrecoverable_loop_marker`] is rewritten; any other
/// text is returned unchanged.
fn shift_marker_text(text: &str, end_ms: u64, offset_ms: u64) -> String {
    if let Some(span) = parse_lost_marker_span(text) {
        for build in [lost_loop_marker, unrecoverable_loop_marker] {
            if build(span.from_ms, span.to_ms) == text {
                let to_ms = span.to_ms.min(end_ms).max(span.from_ms);
                return build(
                    span.from_ms.saturating_add(offset_ms),
                    to_ms.saturating_add(offset_ms),
                );
            }
        }
    }
    text.to_string()
}

/// Shift chunk-relative segments onto a track timeline with checked arithmetic.
pub fn offset_segments(
    segments: &[TimedSegment],
    offset_ms: u64,
) -> Result<Vec<TimedSegment>, String> {
    validate_segments(segments)?;
    segments
        .iter()
        .enumerate()
        .map(|(index, segment)| {
            let start_ms = segment.start_ms.checked_add(offset_ms).ok_or_else(|| {
                format!("Timed segment {index} start millisecond offset overflow")
            })?;
            let end_ms = segment
                .end_ms
                .checked_add(offset_ms)
                .ok_or_else(|| format!("Timed segment {index} end millisecond offset overflow"))?;
            Ok(TimedSegment {
                start_ms,
                end_ms,
                text: shift_marker_text(&segment.text, segment.end_ms, offset_ms),
                speaker: segment.speaker.clone(),
            })
        })
        .collect()
}

/// Merge chunk transcripts by chunk offset and stable chronological cue order.
pub fn merge_chunk_transcripts(
    chunks: Vec<(u64, TimedTranscript)>,
) -> Result<TimedTranscript, String> {
    merge_overlapping_chunk_transcripts(chunks, 0)
}

/// Merge chunk transcripts, optionally dropping overlap-region duplicates.
///
/// When `overlap_ms == 0`, behaves like a plain offset+sort merge.
/// When `overlap_ms > 0`, later-chunk segments that near-duplicate an earlier
/// segment (normalized text, start within [`OVERLAP_NEAR_DUP_START_MS`]) are
/// dropped. A blind mid-overlap cutoff is intentionally **not** used: earlier
/// chunks often go silent 1–3 minutes before their ffmpeg window ends, and the
/// overlapping head of the next chunk is the only source that can fill that hole.
pub fn merge_overlapping_chunk_transcripts(
    mut chunks: Vec<(u64, TimedTranscript)>,
    overlap_ms: u64,
) -> Result<TimedTranscript, String> {
    let _ = overlap_ms; // retained for call-site clarity / future tuning
    chunks.sort_by_key(|(offset_ms, _)| *offset_ms);

    if chunks.iter().any(|(_, transcript)| {
        !transcript.text.trim().is_empty() && transcript.segments.is_empty()
    }) {
        return Ok(TimedTranscript::plain_text_only(
            chunks
                .into_iter()
                .map(|(_, transcript)| transcript.text)
                .filter(|text| !text.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n\n"),
        ));
    }

    let mut segments = Vec::new();
    for (offset_ms, transcript) in chunks {
        let mut offset = offset_segments(&transcript.segments, offset_ms)?;
        if !segments.is_empty() {
            offset.retain(|segment| {
                !segments.iter().any(|earlier| {
                    near_duplicate_segment(earlier, segment, OVERLAP_NEAR_DUP_START_MS)
                })
            });
        }
        segments.extend(offset);
    }
    segments.sort_by_key(|segment| (segment.start_ms, segment.end_ms));
    clamp_segment_end_after_start(&mut segments);
    validate_segments(&segments)?;

    Ok(TimedTranscript::from_segments(segments))
}

/// After chunk offset/overlap merges, ensure every cue still has end > start.
fn clamp_segment_end_after_start(segments: &mut [TimedSegment]) {
    for segment in segments.iter_mut() {
        if segment.end_ms <= segment.start_ms {
            segment.end_ms = segment.start_ms.saturating_add(1);
        }
    }
}

pub(crate) fn near_duplicate_segment(a: &TimedSegment, b: &TimedSegment, start_tol_ms: u64) -> bool {
    let start_diff = a.start_ms.abs_diff(b.start_ms);
    if start_diff >= start_tol_ms {
        return false;
    }
    normalize_cue_text(&a.text) == normalize_cue_text(&b.text)
}

pub(crate) fn normalize_cue_text(text: &str) -> String {
    let (_, body) = extract_voice_speaker(text);
    body.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Minimum consecutive identical cues / n-grams before we treat them as a loop.
/// Production feedback (2026-11-23): n-gram ×8 found all real loops; ×4 was too eager.
pub const HALLUCINATION_LOOP_MIN_RUN: usize = 8;
/// Stats from [`collapse_hallucination_loops`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoopCollapseStats {
    pub collapsed_runs: u32,
    pub dropped_segments: u32,
    pub lost_ms: u64,
}

impl LoopCollapseStats {
    pub fn had_loops(&self) -> bool {
        self.collapsed_runs > 0
    }
}

/// True when the timed transcript contains a consecutive hallucination loop.
///
/// Uses the same n-gram×8 stream detector as production feedback (phrases can
/// span cue boundaries — cue-identical-only checks miss those).
pub fn has_hallucination_loops(transcript: &TimedTranscript) -> bool {
    !find_loop_spans(transcript).is_empty()
}

/// Format a cue timestamp as `HH:MM:SS` (whole seconds) for lost-span markers.
pub fn format_hms_secs(ms: u64) -> String {
    let total = ms / 1000;
    format!(
        "{:02}:{:02}:{:02}",
        total / 3600,
        (total % 3600) / 60,
        total % 60
    )
}

/// Honest lost-span marker with inclusive from–to timestamps (never invent speech).
pub fn lost_loop_marker(from_ms: u64, to_ms: u64) -> String {
    format!(
        "[lost {}–{} — ASR loop collapsed]",
        format_hms_secs(from_ms),
        format_hms_secs(to_ms.max(from_ms))
    )
}

/// Unrecoverable span after retries exhausted (still no invented text).
pub fn unrecoverable_loop_marker(from_ms: u64, to_ms: u64) -> String {
    format!(
        "[unrecoverable {}–{} — ASR loop persisted after retry]",
        format_hms_secs(from_ms),
        format_hms_secs(to_ms.max(from_ms))
    )
}

/// One contiguous ASR loop / lost span on the source timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopSpan {
    pub from_ms: u64,
    pub to_ms: u64,
}

impl LoopSpan {
    pub fn duration_ms(self) -> u64 {
        self.to_ms.saturating_sub(self.from_ms)
    }
}

/// Margin added on each side when clipping audio for span re-ASR (±60 s).
pub const LOOP_RETRY_MARGIN_MS: u64 = 60_000;
/// Max surgical re-ASR attempts per span before marking unrecoverable.
pub const LOOP_SPAN_MAX_RETRIES: u32 = 2;

/// A cue as the loop detector and the quality summaries see it: speech, or a
/// lost span (a collapsed loop or an unrecoverable range).
///
/// [`TimedSegment`] tells a lost span by its marker text (the HTTP path and the
/// text-level helpers); `transcript_cleanup` keeps lost spans as data.
pub(crate) trait LoopCue: Clone {
    fn start_ms(&self) -> u64;
    fn end_ms(&self) -> u64;
    /// Speech text, or `None` for a lost span.
    fn speech(&self) -> Option<&str>;
    /// A collapsed loop over `from_ms..to_ms`, shown as a cue over `cue_from_ms..cue_to_ms`.
    fn collapsed(from_ms: u64, to_ms: u64, cue_from_ms: u64, cue_to_ms: u64) -> Self;
}

impl LoopCue for TimedSegment {
    fn start_ms(&self) -> u64 {
        self.start_ms
    }

    fn end_ms(&self) -> u64 {
        self.end_ms
    }

    fn speech(&self) -> Option<&str> {
        (!is_quality_marker(&normalize_cue_text(&self.text))).then_some(self.text.as_str())
    }

    fn collapsed(from_ms: u64, to_ms: u64, cue_from_ms: u64, cue_to_ms: u64) -> Self {
        TimedSegment {
            start_ms: cue_from_ms,
            end_ms: cue_to_ms,
            text: lost_loop_marker(from_ms, to_ms),
            speaker: None,
        }
    }
}

fn speech_norm<C: LoopCue>(cue: &C) -> Option<String> {
    cue.speech().map(normalize_cue_text)
}

/// The file states more sound than it holds: an interrupted download. Whether its
/// stated length speaks of the sound at all, the pipeline decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioShortfall {
    pub expected_ms: u64,
    pub actual_ms: u64,
}

impl AudioShortfall {
    /// More than 30 seconds and more than 2% of the stated length are missing.
    pub fn of(expected_ms: u64, actual_ms: u64) -> Option<Self> {
        let missing = expected_ms.saturating_sub(actual_ms);
        (missing > 30_000 && missing.saturating_mul(50) > expected_ms).then_some(Self {
            expected_ms,
            actual_ms,
        })
    }
}

/// Summary written into `.info.json` after loop detection / span retry.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrLoopQuality {
    pub loop_spans_found: u32,
    /// Wall-clock minutes of audio that were clipped and re-decoded.
    pub minutes_retried: f64,
    pub minutes_unrecoverable: f64,
    pub minutes_recovered: f64,
}

impl AsrLoopQuality {
    pub fn is_empty(&self) -> bool {
        self.loop_spans_found == 0
            && self.minutes_retried == 0.0
            && self.minutes_unrecoverable == 0.0
            && self.minutes_recovered == 0.0
    }
}

/// Acceptance: round-trip tolerance from a sentence in text back to VTT time (TASK-ASR-L7).
pub const ASR_ROUND_TRIP_TOLERANCE_MS: u64 = 2_000;
/// Acceptance: span-retry wall budget as a fraction of media duration (TASK-ASR-L7).
pub const ASR_RETRY_RTF_BUDGET: f64 = 0.10;

/// VAD gating + speech/total timing for `.info.json` (TASK-ASR-L3).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrVadQuality {
    /// True when Silero `--vad` was used on the main decode path.
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_file: Option<String>,
    /// Sum of cue durations excluding `[lost]` / `[unrecoverable]` markers.
    pub speech_minutes: f64,
    /// Media duration (WAV / remote) in minutes.
    pub total_minutes: f64,
    /// `speechMinutes / totalMinutes` (0 when total is 0).
    pub speech_ratio: f64,
}

impl AsrVadQuality {
    pub fn is_empty(&self) -> bool {
        !self.enabled
            && self.model_file.is_none()
            && self.speech_minutes == 0.0
            && self.total_minutes == 0.0
            && self.speech_ratio == 0.0
    }
}

/// OpenAI-whisper-compatible thresholds for flagging low-quality cues (TASK-ASR-L4).
pub const ASR_LOGPROB_LOW_THRESHOLD: f64 = -1.0;
pub const ASR_COMPRESSION_RATIO_HIGH_THRESHOLD: f64 = 2.4;
pub const ASR_NO_SPEECH_HIGH_THRESHOLD: f64 = 0.6;

/// Decoder quality sample for a source segment (before cue rebuild).
#[derive(Debug, Clone, PartialEq)]
pub struct SegmentQualitySample {
    pub start_ms: u64,
    pub end_ms: u64,
    pub avg_logprob: Option<f64>,
    pub compression_ratio: Option<f64>,
    pub no_speech_prob: Option<f64>,
}

/// One low-quality cue span listed in `.info.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrLowQualitySpan {
    pub from_ms: u64,
    pub to_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avg_logprob: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compression_ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_speech_prob: Option<f64>,
    pub reasons: Vec<String>,
}

/// Per-file cue quality summary for `.info.json` (TASK-ASR-L4).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrCueQuality {
    pub cues_total: u32,
    pub cues_with_metrics: u32,
    pub low_quality_cues: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avg_logprob_mean: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compression_ratio_mean: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_speech_prob_mean: Option<f64>,
    pub logprob_threshold: f64,
    pub compression_ratio_threshold: f64,
    pub no_speech_threshold: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub low_quality_spans: Vec<AsrLowQualitySpan>,
}

impl AsrCueQuality {
    pub fn is_empty(&self) -> bool {
        self.cues_total == 0 && self.cues_with_metrics == 0 && self.low_quality_cues == 0
    }
}

/// Settings passed to one local decoder attempt, whether or not its result was used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrDecodeRun {
    pub temperature: f64,
    /// Selected as the result of this decode; isolated clips may still be rejected during splice.
    pub selected: bool,
    pub condition_on_previous_text: bool,
    pub isolated_clip: bool,
    pub suppress_nst: bool,
    pub vad_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vad_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vad_min_speech_ms: Option<u32>,
    /// The language whisper chose itself, for a run with `-l auto` (card 135).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_language: Option<String>,
}

/// Decode provenance for comparable runs (TASK-ASR-L5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrProvenance {
    /// The source held less sound than it stated: the text covers only `actualMs`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_shortfall: Option<AudioShortfall>,
    pub mode: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Summary values are null when selected decodes differ or the provider does not expose them.
    pub temperature: Option<f64>,
    pub condition_on_previous_text: Option<bool>,
    pub suppress_nst: Option<bool>,
    pub vad_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vad_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vad_min_speech_ms: Option<u32>,
    /// Whisper.cpp `--seed` when set; null if decoder used its default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    pub export_webvtt: bool,
    /// Settings of local decoder attempts, including attempts restored from checkpoints.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decode_runs: Vec<AsrDecodeRun>,
}

/// SHA-256 hex of UTF-8 transcript plain text (trimmed) for duplicate detection.
pub fn transcript_content_hash(text: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(text.trim().as_bytes());
    hex::encode(hasher.finalize())
}

/// zlib compression ratio used by OpenAI Whisper quality gates.
pub fn text_compression_ratio(text: &str) -> f64 {
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;

    let raw = text.as_bytes();
    if raw.is_empty() {
        return 0.0;
    }
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
    if enc.write_all(raw).is_err() {
        return 0.0;
    }
    let Ok(compressed) = enc.finish() else {
        return 0.0;
    };
    if compressed.is_empty() {
        return 0.0;
    }
    (raw.len() as f64) / (compressed.len() as f64)
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// Flag a cue when any available metric crosses the Whisper-style threshold.
pub fn low_quality_reasons(
    avg_logprob: Option<f64>,
    compression_ratio: Option<f64>,
    no_speech_prob: Option<f64>,
) -> Vec<String> {
    let mut reasons = Vec::new();
    if let Some(lp) = avg_logprob {
        if lp < ASR_LOGPROB_LOW_THRESHOLD {
            reasons.push("avgLogprob".into());
        }
    }
    if let Some(cr) = compression_ratio {
        if cr > ASR_COMPRESSION_RATIO_HIGH_THRESHOLD {
            reasons.push("compressionRatio".into());
        }
    }
    if let Some(nsp) = no_speech_prob {
        if nsp > ASR_NO_SPEECH_HIGH_THRESHOLD {
            reasons.push("noSpeechProb".into());
        }
    }
    reasons
}

/// Map decoder segment samples onto final cues by time overlap; summarize for `.info.json`.
pub fn summarize_cue_quality(
    transcript: &TimedTranscript,
    samples: &[SegmentQualitySample],
) -> AsrCueQuality {
    summarize_cue_quality_in(&transcript.segments, samples)
}

/// [`summarize_cue_quality`] over any cue stream: lost spans count as cues but
/// carry no metrics.
pub(crate) fn summarize_cue_quality_in<C: LoopCue>(
    cues: &[C],
    samples: &[SegmentQualitySample],
) -> AsrCueQuality {
    let mut logprobs = Vec::new();
    let mut compressions = Vec::new();
    let mut no_speech = Vec::new();
    let mut low_quality_spans = Vec::new();
    let mut cues_with_metrics = 0u32;

    for cue in cues {
        let Some(norm) = speech_norm(cue) else {
            continue;
        };
        if norm.is_empty() {
            continue;
        }
        let (cue_start_ms, cue_end_ms) = (cue.start_ms(), cue.end_ms());

        let mut best_overlap = 0u64;
        let mut avg_logprob = None;
        let mut no_speech_prob = None;
        for sample in samples {
            let o0 = cue_start_ms.max(sample.start_ms);
            let o1 = cue_end_ms.min(sample.end_ms);
            let o = o1.saturating_sub(o0);
            if o > best_overlap {
                best_overlap = o;
                avg_logprob = sample.avg_logprob;
                no_speech_prob = sample.no_speech_prob;
            }
        }

        // Compression is always computable from cue text (no invention of speech).
        let compression_ratio = Some(round3(text_compression_ratio(&norm)));
        let has_decoder = avg_logprob.is_some() || no_speech_prob.is_some();
        if has_decoder || compression_ratio.is_some() {
            cues_with_metrics = cues_with_metrics.saturating_add(1);
        }
        if let Some(lp) = avg_logprob {
            logprobs.push(lp);
        }
        if let Some(cr) = compression_ratio {
            compressions.push(cr);
        }
        if let Some(nsp) = no_speech_prob {
            no_speech.push(nsp);
        }

        let reasons = low_quality_reasons(avg_logprob, compression_ratio, no_speech_prob);
        if !reasons.is_empty() {
            low_quality_spans.push(AsrLowQualitySpan {
                from_ms: cue_start_ms,
                to_ms: cue_end_ms,
                avg_logprob: avg_logprob.map(round3),
                compression_ratio,
                no_speech_prob: no_speech_prob.map(round3),
                reasons,
            });
        }
    }

    let mean = |xs: &[f64]| {
        if xs.is_empty() {
            None
        } else {
            Some(round3(xs.iter().sum::<f64>() / xs.len() as f64))
        }
    };

    AsrCueQuality {
        cues_total: cues.len() as u32,
        cues_with_metrics,
        low_quality_cues: low_quality_spans.len() as u32,
        avg_logprob_mean: mean(&logprobs),
        compression_ratio_mean: mean(&compressions),
        no_speech_prob_mean: mean(&no_speech),
        logprob_threshold: ASR_LOGPROB_LOW_THRESHOLD,
        compression_ratio_threshold: ASR_COMPRESSION_RATIO_HIGH_THRESHOLD,
        no_speech_threshold: ASR_NO_SPEECH_HIGH_THRESHOLD,
        low_quality_spans,
    }
}

/// Compute speech vs total minutes from the final transcript + known media length.
pub fn compute_asr_vad_quality(
    transcript: &TimedTranscript,
    total_duration_ms: u64,
    vad_enabled: bool,
    vad_model_file: Option<String>,
) -> AsrVadQuality {
    compute_asr_vad_quality_in(
        &transcript.segments,
        total_duration_ms,
        vad_enabled,
        vad_model_file,
    )
}

/// [`compute_asr_vad_quality`] over any cue stream: lost spans are not speech,
/// but their end still counts towards the total.
pub(crate) fn compute_asr_vad_quality_in<C: LoopCue>(
    cues: &[C],
    total_duration_ms: u64,
    vad_enabled: bool,
    vad_model_file: Option<String>,
) -> AsrVadQuality {
    let mut speech_ms: u64 = 0;
    let mut last_end: u64 = 0;
    for cue in cues {
        last_end = last_end.max(cue.end_ms());
        match speech_norm(cue) {
            Some(norm) if !norm.is_empty() => {}
            _ => continue,
        }
        speech_ms = speech_ms.saturating_add(cue.end_ms().saturating_sub(cue.start_ms()));
    }
    let total_ms = total_duration_ms.max(last_end).max(1);
    let speech_minutes = (speech_ms as f64) / 60_000.0;
    let total_minutes = (total_ms as f64) / 60_000.0;
    let speech_ratio = if total_ms == 0 {
        0.0
    } else {
        (speech_ms as f64 / total_ms as f64).clamp(0.0, 1.0)
    };
    AsrVadQuality {
        enabled: vad_enabled,
        model_file: vad_model_file,
        speech_minutes: (speech_minutes * 1000.0).round() / 1000.0,
        total_minutes: (total_minutes * 1000.0).round() / 1000.0,
        speech_ratio: (speech_ratio * 1000.0).round() / 1000.0,
    }
}

/// A cue at least this long with less text than [`SPARSE_CHARS_PER_SEC`] is suspect.
const SPARSE_CUE_MIN_MS: u64 = 10_000;
const SPARSE_CHARS_PER_SEC: u64 = 2;
/// A loop passes its bad prompt on: the windows after it give a word or two per
/// cue. Neighbouring cues under [`THIN_CUE_CHARS_PER_SEC`] that together cover
/// this long, at under [`SPARSE_CHARS_PER_SEC`], are suspect.
const THIN_STRETCH_MIN_MS: u64 = 20_000;
const THIN_CUE_CHARS_PER_SEC: u64 = 4;
/// A longer pause than this ends a stretch.
const THIN_STRETCH_MAX_GAP_MS: u64 = 10_000;
/// Fewer than eight identical cues are suspect when they cover this much time.
const SHORT_RUN_MIN_MS: u64 = 30_000;

/// The text of a cue as suspect repeats are compared: without case and
/// punctuation. A sure loop repeats its punctuation too: a person who says "No,
/// no... no!" does not. A cue of punctuation only keeps it, so that a run of
/// "..." is still a run.
fn loop_text(norm: &str) -> String {
    let words = norm
        // A hyphen joins: "la-la-la" is one sung word, not three.
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .map(|w| w.trim_matches('-'))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if words.is_empty() {
        norm.to_string()
    } else {
        words
    }
}

fn loop_key<C: LoopCue>(cue: &C) -> Option<String> {
    speech_norm(cue).map(|norm| loop_text(&norm))
}

/// Letters and digits of a text: what it says.
pub(crate) fn spoken_chars(text: &str) -> u64 {
    text.chars().filter(|c| c.is_alphanumeric()).count() as u64
}

/// Detect hallucination loops, sure ([`find_loop_spans_in`]) and suspect
/// ([`find_suspect_spans_in`]), and return their spans.
pub fn find_loop_spans(transcript: &TimedTranscript) -> Vec<LoopSpan> {
    let mut spans = find_loop_spans_in(&transcript.segments);
    spans.extend(find_suspect_spans_in(&transcript.segments));
    merge_overlapping_spans(spans)
}

/// Spans worth a second decode that may still be real speech: a long cue with
/// almost no text, a few identical cues over half a minute or more, or a loop
/// whose copies differ in punctuation. They are never dropped on this evidence
/// alone.
pub(crate) fn find_suspect_spans_in<C: LoopCue>(cues: &[C]) -> Vec<LoopSpan> {
    let mut spans = Vec::new();
    for cue in cues {
        let Some(norm) = speech_norm(cue).filter(|norm| !norm.is_empty()) else {
            continue;
        };
        let ms = cue.end_ms().saturating_sub(cue.start_ms());
        if ms >= SPARSE_CUE_MIN_MS && spoken_chars(&norm) * 1_000 < SPARSE_CHARS_PER_SEC * ms {
            spans.push(LoopSpan {
                from_ms: cue.start_ms(),
                to_ms: cue.end_ms(),
            });
        }
    }
    for (first, run) in identical_runs(cues) {
        let from = cues[first].start_ms();
        let to = cues[first + run - 1].end_ms();
        if (2..HALLUCINATION_LOOP_MIN_RUN).contains(&run)
            && to.saturating_sub(from) >= SHORT_RUN_MIN_MS
        {
            spans.push(LoopSpan {
                from_ms: from,
                to_ms: to,
            });
        }
    }
    spans.extend(thin_stretches(cues));
    spans.extend(loose_loop_spans(cues));
    merge_overlapping_spans(spans)
}

/// Eight repeats or more of the same words, whatever stands between them.
pub(crate) fn loose_loop_spans<C: LoopCue>(cues: &[C]) -> Vec<LoopSpan> {
    merge_overlapping_spans(find_ngram_loop_spans(cues, loop_key))
}

fn thin_stretches<C: LoopCue>(cues: &[C]) -> Vec<LoopSpan> {
    let thin = |cue: &C| {
        let ms = cue.end_ms().saturating_sub(cue.start_ms());
        speech_norm(cue)
            .map(|norm| spoken_chars(&norm))
            .filter(|chars| chars * 1_000 < THIN_CUE_CHARS_PER_SEC * ms)
    };
    let mut spans = Vec::new();
    let mut i = 0;
    while i < cues.len() {
        let mut j = i;
        let mut chars = 0;
        // The time of the cues only: a pause between them is not thin speech.
        let mut ms = 0;
        while let Some(more) = cues
            .get(j)
            .filter(|cue| {
                j == i
                    || cue.start_ms().saturating_sub(cues[j - 1].end_ms())
                        <= THIN_STRETCH_MAX_GAP_MS
            })
            .and_then(&thin)
        {
            chars += more;
            ms += cues[j].end_ms().saturating_sub(cues[j].start_ms());
            j += 1;
        }
        if j == i {
            i += 1;
            continue;
        }
        let (from_ms, to_ms) = (cues[i].start_ms(), cues[j - 1].end_ms());
        if j - i > 1 && ms >= THIN_STRETCH_MIN_MS && chars * 1_000 < SPARSE_CHARS_PER_SEC * ms {
            spans.push(LoopSpan { from_ms, to_ms });
        }
        i = j;
    }
    spans
}

/// `(first index, length)` of every run of identical speech cues.
pub(crate) fn identical_runs<C: LoopCue>(cues: &[C]) -> Vec<(usize, usize)> {
    let mut runs = Vec::new();
    let mut i = 0;
    while i < cues.len() {
        let mut j = i + 1;
        if let Some(key) = loop_key(&cues[i]).filter(|key| !key.is_empty()) {
            while j < cues.len() && loop_key(&cues[j]).as_deref() == Some(key.as_str()) {
                j += 1;
            }
            runs.push((i, j - i));
        }
        i = j;
    }
    runs
}

/// [`find_loop_spans`] over any cue stream. A lost span counts towards the
/// eight-cue threshold and breaks a run of identical cues; the n-gram search
/// reads across it.
pub(crate) fn find_loop_spans_in<C: LoopCue>(cues: &[C]) -> Vec<LoopSpan> {
    if cues.len() < HALLUCINATION_LOOP_MIN_RUN {
        return Vec::new();
    }
    let mut spans = Vec::new();
    let mut i = 0;
    while i < cues.len() {
        let norm = match speech_norm(&cues[i]) {
            Some(norm) if !norm.is_empty() => norm,
            _ => {
                i += 1;
                continue;
            }
        };
        let mut j = i + 1;
        while j < cues.len() && speech_norm(&cues[j]).as_deref() == Some(norm.as_str()) {
            j += 1;
        }
        let word_loop = is_single_token_run(&norm, HALLUCINATION_LOOP_MIN_RUN);
        let run = j - i;
        if run >= HALLUCINATION_LOOP_MIN_RUN || word_loop {
            let from = cues[i].start_ms();
            let to = cues[j.saturating_sub(1).max(i)]
                .end_ms()
                .max(from.saturating_add(1));
            spans.push(LoopSpan {
                from_ms: from,
                to_ms: to,
            });
            i = if run >= HALLUCINATION_LOOP_MIN_RUN {
                j
            } else {
                i + 1
            };
        } else {
            i += 1;
        }
    }
    spans.extend(find_ngram_loop_spans(cues, speech_norm));
    merge_overlapping_spans(spans)
}

/// Marker text written by this app. Only the HTTP path and the text-level
/// helpers read it; on the local whisper path lost spans are data.
fn is_quality_marker(norm: &str) -> bool {
    norm.starts_with("[lost ")
        || norm.starts_with("[unrecoverable ")
        || norm.starts_with("[lost —")
}

/// Times written in a marker (HTTP chunk merge only, [`shift_marker_text`]).
fn parse_lost_marker_span(text: &str) -> Option<LoopSpan> {
    let t = text.trim();
    let rest = t
        .strip_prefix("[lost ")
        .or_else(|| t.strip_prefix("[unrecoverable "))?;
    let (from_s, after_from) = rest.split_once('–')?;
    let to_s = after_from
        .split([' ', '—', '-'])
        .next()
        .unwrap_or("")
        .trim();
    let from_ms = parse_hms_to_ms(from_s.trim())?;
    let to_ms = parse_hms_to_ms(to_s)?.max(from_ms.saturating_add(1));
    Some(LoopSpan { from_ms, to_ms })
}

fn parse_hms_to_ms(s: &str) -> Option<u64> {
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() != 3 {
        return None;
    }
    let h: u64 = parts[0].parse().ok()?;
    let m: u64 = parts[1].parse().ok()?;
    let sec: u64 = parts[2].parse().ok()?;
    if m >= 60 || sec >= 60 {
        return None;
    }
    Some(((h * 3600) + (m * 60) + sec) * 1000)
}

fn find_ngram_loop_spans<C: LoopCue>(
    segments: &[C],
    key: fn(&C) -> Option<String>,
) -> Vec<LoopSpan> {
    let mut tokens: Vec<(usize, String)> = Vec::new();
    for (si, seg) in segments.iter().enumerate() {
        // Lost spans are skipped: the speech around them reads as one stream.
        let Some(norm) = key(seg) else {
            continue;
        };
        for tok in norm.split_whitespace() {
            if !tok.is_empty() {
                tokens.push((si, tok.to_string()));
            }
        }
    }
    if tokens.len() < HALLUCINATION_LOOP_MIN_RUN {
        return Vec::new();
    }
    let mut spans = Vec::new();
    let mut t = 0usize;
    while t < tokens.len() {
        let mut advanced = false;
        for n in 1..=40 {
            if t + n * HALLUCINATION_LOOP_MIN_RUN > tokens.len() {
                break;
            }
            let gram: Vec<&str> = tokens[t..t + n].iter().map(|(_, w)| w.as_str()).collect();
            let mut run = 1usize;
            let mut pos = t + n;
            while pos + n <= tokens.len()
                && tokens[pos..pos + n]
                    .iter()
                    .map(|(_, w)| w.as_str())
                    .collect::<Vec<_>>()
                    == gram
            {
                run += 1;
                pos += n;
            }
            if run >= HALLUCINATION_LOOP_MIN_RUN && !is_exclamation(&tokens[t..pos], n) {
                let start_si = tokens[t].0;
                let end_si = tokens[pos - 1].0;
                spans.push(LoopSpan {
                    from_ms: segments[start_si].start_ms(),
                    to_ms: segments[end_si]
                        .end_ms()
                        .max(segments[start_si].start_ms().saturating_add(1)),
                });
                t = pos;
                advanced = true;
                break;
            }
        }
        if !advanced {
            t += 1;
        }
    }
    spans
}

/// Sort spans and join those that overlap or lie within 1 s of each other.
pub(crate) fn merge_overlapping_spans(mut spans: Vec<LoopSpan>) -> Vec<LoopSpan> {
    if spans.is_empty() {
        return spans;
    }
    spans.sort_by_key(|s| (s.from_ms, s.to_ms));
    let mut out = vec![spans[0]];
    for span in spans.into_iter().skip(1) {
        let last = out.last_mut().unwrap();
        if span.from_ms <= last.to_ms.saturating_add(1_000) {
            last.to_ms = last.to_ms.max(span.to_ms);
        } else {
            out.push(span);
        }
    }
    out
}

/// Collapse Whisper hallucination loops: the same cue / n-gram repeated many
/// times in a row. Keeps the first cue, drops duplicates, and **always** inserts
/// a timed `[lost from–to]` marker (never leave the loop, never silent drop).
pub fn collapse_hallucination_loops(transcript: TimedTranscript) -> (TimedTranscript, LoopCollapseStats) {
    if transcript.segments.is_empty() {
        let (text, stats) = collapse_repeated_plain_lines(&transcript.text);
        return (
            TimedTranscript {
                text,
                segments: Vec::new(),
            },
            stats,
        );
    }
    let (out, stats) = collapse_loops_in(transcript.segments);
    (TimedTranscript::from_segments(out), stats)
}

/// [`collapse_hallucination_loops`] over any cue stream. A lost span counts
/// towards the eight-cue threshold, breaks a run of identical cues and stops an
/// n-gram run.
///
/// Each collapsed loop becomes a lost span in one of three forms: a run of
/// identical cues keeps its first cue and is shown from the end of that cue; an
/// n-gram run across cues keeps its first cue and is shown over the whole run;
/// one word repeated inside a cue is shown over that cue, with no copy kept.
pub(crate) fn collapse_loops_in<C: LoopCue>(cues: Vec<C>) -> (Vec<C>, LoopCollapseStats) {
    let mut out: Vec<C> = Vec::with_capacity(cues.len());
    let mut stats = LoopCollapseStats::default();
    let mut i = 0;
    while i < cues.len() {
        let Some(norm) = speech_norm(&cues[i]) else {
            out.push(cues[i].clone());
            i += 1;
            continue;
        };
        let mut j = i + 1;
        // Cue-level: identical normalized cue text ×N
        if !norm.is_empty() {
            while j < cues.len() && speech_norm(&cues[j]).as_deref() == Some(norm.as_str()) {
                j += 1;
            }
        }
        // Word-level: a cue that is itself one token repeated ×N ("you you you…")
        let word_loop = is_single_token_run(&norm, HALLUCINATION_LOOP_MIN_RUN);
        let run = j - i;
        if run >= HALLUCINATION_LOOP_MIN_RUN || word_loop {
            let first = &cues[i];
            let last = &cues[j.saturating_sub(1).max(i)];
            let span_from = first.start_ms();
            let span_to = last.end_ms().max(span_from.saturating_add(1));
            let lost_ms = span_to.saturating_sub(span_from);

            // If the cue itself is a word salad, replace it entirely with the marker.
            if word_loop && run < HALLUCINATION_LOOP_MIN_RUN {
                out.push(C::collapsed(span_from, span_to, span_from, span_to));
            } else {
                // Keep one copy of the phrase, then mark the span as lost (never silent).
                out.push(first.clone());
                let marker_start = first.end_ms().max(first.start_ms().saturating_add(1));
                out.push(C::collapsed(
                    span_from,
                    span_to,
                    marker_start.min(span_to.saturating_sub(1)),
                    span_to,
                ));
            }
            stats.collapsed_runs += 1;
            stats.dropped_segments += run.saturating_sub(1).max(1) as u32;
            stats.lost_ms = stats.lost_ms.saturating_add(lost_ms);
            i = if run >= HALLUCINATION_LOOP_MIN_RUN {
                j
            } else {
                i + 1
            };
        } else {
            out.push(cues[i].clone());
            i += 1;
        }
    }

    // Second pass: flatten remaining cue texts and collapse n-gram runs (n=1..40).
    let (out, extra) = collapse_ngram_loops_in_segments(out);
    stats.collapsed_runs += extra.collapsed_runs;
    stats.dropped_segments += extra.dropped_segments;
    stats.lost_ms = stats.lost_ms.saturating_add(extra.lost_ms);

    (out, stats)
}

/// A word with a mark after it: "no," or "no!".
fn is_marked_word(token: &str) -> bool {
    token.contains(char::is_alphanumeric) && !token.ends_with(char::is_alphanumeric)
}

/// One word with commas or exclamation marks ("no, no, no,") repeated over fewer
/// cues than a loop needs: as likely a person as a loop, so it is only suspect.
fn is_exclamation(run: &[(usize, String)], n: usize) -> bool {
    let (Some((first, token)), Some((last, _))) = (run.first(), run.last()) else {
        return false;
    };
    n == 1 && is_marked_word(token) && last - first + 1 < HALLUCINATION_LOOP_MIN_RUN
}

/// One bare word repeated through the text ("you you you"). The same word with
/// marks after it may be an exclamation and is not counted here.
pub(crate) fn is_single_token_run(norm: &str, min_run: usize) -> bool {
    let toks: Vec<&str> = norm.split_whitespace().collect();
    if toks.len() < min_run {
        return false;
    }
    let first = toks[0];
    if first.is_empty() || is_marked_word(first) {
        return false;
    }
    toks.iter().all(|t| *t == first)
}

/// Scan consecutive cue texts as a token stream; if an n-gram (n=1..40) repeats
/// ≥ [`HALLUCINATION_LOOP_MIN_RUN`] times in a row, collapse that cue range.
fn collapse_ngram_loops_in_segments<C: LoopCue>(
    segments: Vec<C>,
) -> (Vec<C>, LoopCollapseStats) {
    if segments.len() < HALLUCINATION_LOOP_MIN_RUN {
        return (segments, LoopCollapseStats::default());
    }

    // Build token stream with owning segment index per token.
    let mut tokens: Vec<(usize, String)> = Vec::new();
    for (si, seg) in segments.iter().enumerate() {
        let Some(norm) = speech_norm(seg) else {
            // A lost span is a barrier: one token no other token can equal.
            tokens.push((si, format!("\u{0}lost-span-{si}")));
            continue;
        };
        for tok in norm.split_whitespace() {
            if !tok.is_empty() {
                tokens.push((si, tok.to_string()));
            }
        }
    }
    if tokens.len() < HALLUCINATION_LOOP_MIN_RUN {
        return (segments, LoopCollapseStats::default());
    }

    let mut bad_seg: Vec<bool> = vec![false; segments.len()];
    let mut stats = LoopCollapseStats::default();
    let mut t = 0usize;
    while t < tokens.len() {
        let mut advanced = false;
        for n in 1..=40 {
            if t + n * HALLUCINATION_LOOP_MIN_RUN > tokens.len() {
                break;
            }
            let gram: Vec<&str> = tokens[t..t + n].iter().map(|(_, w)| w.as_str()).collect();
            let mut run = 1usize;
            let mut pos = t + n;
            while pos + n <= tokens.len()
                && tokens[pos..pos + n]
                    .iter()
                    .map(|(_, w)| w.as_str())
                    .collect::<Vec<_>>()
                    == gram
            {
                run += 1;
                pos += n;
            }
            if run >= HALLUCINATION_LOOP_MIN_RUN && !is_exclamation(&tokens[t..pos], n) {
                let start_si = tokens[t].0;
                let end_si = tokens[pos - 1].0;
                for si in start_si..=end_si {
                    bad_seg[si] = true;
                }
                stats.collapsed_runs += 1;
                let from = segments[start_si].start_ms();
                let to = segments[end_si].end_ms();
                stats.lost_ms = stats.lost_ms.saturating_add(to.saturating_sub(from));
                t = pos;
                advanced = true;
                break;
            }
        }
        if !advanced {
            t += 1;
        }
    }

    if stats.collapsed_runs == 0 {
        return (segments, stats);
    }

    let mut out = Vec::new();
    let mut i = 0;
    while i < segments.len() {
        if !bad_seg[i] {
            out.push(segments[i].clone());
            i += 1;
            continue;
        }
        let start = i;
        while i < segments.len() && bad_seg[i] {
            i += 1;
        }
        let from = segments[start].start_ms();
        let to = segments[i - 1].end_ms().max(from.saturating_add(1));
        // Keep first cue text once if it is not itself a pure token salad.
        let first_norm = speech_norm(&segments[start]).unwrap_or_default();
        if !is_single_token_run(&first_norm, HALLUCINATION_LOOP_MIN_RUN) && !first_norm.is_empty()
        {
            out.push(segments[start].clone());
        }
        out.push(C::collapsed(from, to, from, to));
        stats.dropped_segments += (i - start).saturating_sub(1) as u32;
    }
    (out, stats)
}

fn collapse_repeated_plain_lines(text: &str) -> (String, LoopCollapseStats) {
    let mut stats = LoopCollapseStats::default();
    let mut out: Vec<String> = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let norm = normalize_cue_text(lines[i]);
        let mut j = i + 1;
        if !norm.is_empty() {
            while j < lines.len() && normalize_cue_text(lines[j]) == norm {
                j += 1;
            }
        }
        let run = j - i;
        if run >= HALLUCINATION_LOOP_MIN_RUN {
            out.push(lines[i].to_string());
            out.push(format!(
                "[lost — ASR loop collapsed, {} duplicate lines removed]",
                run - 1
            ));
            stats.collapsed_runs += 1;
            stats.dropped_segments += (run - 1) as u32;
            i = j;
        } else {
            out.push(lines[i].to_string());
            i += 1;
        }
    }
    (out.join("\n"), stats)
}

/// Convert a floating-point second offset (ffmpeg `-ss`) into whole milliseconds.
pub fn secs_to_ms(secs: f64) -> u64 {
    if !secs.is_finite() || secs <= 0.0 {
        0
    } else {
        (secs * 1000.0).round() as u64
    }
}

/// Conventional chunk start for index `i` using the shared `CHUNK_SECS` constant.
pub fn chunk_start_ms_for_index(chunk_index: u32, chunk_secs: f64) -> u64 {
    secs_to_ms(chunk_index as f64 * chunk_secs)
}

/// On-disk timed checkpoint payload. Segment times are chunk-relative.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimedCheckpoint {
    pub text: String,
    pub segments: Vec<TimedSegment>,
    /// Actual ffmpeg chunk start in milliseconds on the source track timeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunk_start_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plain_fallback: bool,
}

impl TimedCheckpoint {
    pub fn from_transcript(transcript: &TimedTranscript, chunk_start_ms: u64) -> Self {
        Self {
            text: transcript.text.clone(),
            segments: transcript.segments.clone(),
            chunk_start_ms: Some(chunk_start_ms),
            plain_fallback: !transcript.text.trim().is_empty() && transcript.segments.is_empty(),
        }
    }

    pub fn into_transcript(self) -> TimedTranscript {
        TimedTranscript {
            text: self.text,
            segments: self.segments,
        }
    }
}

/// Write a JSON timed checkpoint. Times in `segments` must be chunk-relative.
pub fn write_timed_checkpoint(
    path: &Path,
    transcript: &TimedTranscript,
    chunk_start_ms: u64,
) -> Result<(), String> {
    validate_segments(&transcript.segments)?;
    let payload = TimedCheckpoint::from_transcript(transcript, chunk_start_ms);
    let json = serde_json::to_string(&payload)
        .map_err(|error| format!("serialize timed checkpoint: {error}"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            format!(
                "Failed to create checkpoint dir {}: {error}",
                parent.display()
            )
        })?;
    }
    crate::settings_file::write_atomic(path, json.as_bytes()).map_err(|error| {
        format!(
            "Failed to write timed checkpoint {}: {error}",
            path.display()
        )
    })
}

/// Read a timed JSON checkpoint. Legacy plain-text files are treated as a miss.
///
/// Returns `Ok(None)` when the file is missing, is legacy text, or lacks usable
/// segments without an explicit plain-text fallback marker.
pub fn read_timed_checkpoint(path: &Path) -> Result<Option<(u64, TimedTranscript)>, String> {
    let raw = match std::fs::read_to_string(path) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "Failed to read timed checkpoint {}: {error}",
                path.display()
            ));
        }
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    // Legacy plain-text checkpoints are not valid for timed export.
    if !trimmed.starts_with('{') {
        return Ok(None);
    }
    let parsed: TimedCheckpoint = match serde_json::from_str(trimmed) {
        Ok(value) => value,
        Err(_) => return Ok(None),
    };
    if !parsed.text.trim().is_empty() && parsed.segments.is_empty() && !parsed.plain_fallback {
        return Ok(None);
    }
    if validate_segments(&parsed.segments).is_err() {
        return Ok(None);
    }
    let chunk_start_ms = parsed.chunk_start_ms.unwrap_or(0);
    Ok(Some((chunk_start_ms, parsed.into_transcript())))
}

/// True when a nonempty `.txt` exists, and — when WebVTT is required — a sibling
/// `.vtt` exists, is nonempty, and contains at least one cue (or both reflect an
/// empty transcript consistently).
#[cfg(test)]
pub fn outputs_complete_for_resume(output_txt: &Path, export_webvtt: bool) -> Result<bool, String> {
    outputs_complete_for_resume_with_empty(output_txt, export_webvtt, false)
}

pub(crate) fn outputs_complete_for_duplicate(
    output_txt: &Path,
    export_webvtt: bool,
) -> Result<bool, String> {
    outputs_complete(output_txt, export_webvtt, EmptyTranscript::Reject)
}

pub(crate) fn outputs_complete_for_resume_with_empty(
    output_txt: &Path,
    export_webvtt: bool,
    allow_empty: bool,
) -> Result<bool, String> {
    let empty = if allow_empty {
        EmptyTranscript::Allow
    } else {
        EmptyTranscript::RequireWebVtt
    };
    outputs_complete(output_txt, export_webvtt, empty)
}

enum EmptyTranscript {
    Reject,
    RequireWebVtt,
    Allow,
}

fn outputs_complete(
    output_txt: &Path,
    export_webvtt: bool,
    empty: EmptyTranscript,
) -> Result<bool, String> {
    let txt = match std::fs::read_to_string(output_txt) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::InvalidData => return Ok(false),
        Err(error) => {
            return Err(format!(
                "Failed to read transcript {}: {error}",
                output_txt.display()
            ));
        }
    };
    let txt_empty = txt.trim().is_empty();
    if txt_empty && matches!(empty, EmptyTranscript::Reject) {
        return Ok(false);
    }
    if !export_webvtt {
        return Ok(!txt_empty || matches!(empty, EmptyTranscript::Allow));
    }

    let output_vtt = output_txt.with_extension("vtt");
    let vtt = match std::fs::read_to_string(&output_vtt) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::InvalidData => return Ok(false),
        Err(error) => {
            return Err(format!(
                "Failed to read WebVTT {}: {error}",
                output_vtt.display()
            ));
        }
    };
    if txt_empty {
        // Empty transcript pair: minimal valid WebVTT header is enough.
        return Ok(vtt.trim_start().starts_with("WEBVTT"));
    }
    Ok(webvtt_has_cue(&vtt) || webvtt_is_skipped_stub(&vtt))
}

fn webvtt_has_cue(contents: &str) -> bool {
    let mut saw_header = false;
    for line in contents.lines() {
        let trimmed = line.trim();
        if !saw_header {
            if trimmed == "WEBVTT" || trimmed.starts_with("WEBVTT ") {
                saw_header = true;
            }
            continue;
        }
        if trimmed.contains("-->") {
            return true;
        }
    }
    false
}

/// Require factual segments when WebVTT export is enabled for a nonempty body.
pub fn require_timed_segments_for_export(
    transcript: &TimedTranscript,
    export_webvtt: bool,
    mode_label: &str,
) -> Result<(), String> {
    if !export_webvtt {
        return Ok(());
    }
    if transcript.text.trim().is_empty() {
        return Ok(());
    }
    if transcript.segments.is_empty() {
        // Soft-skip path: callers write `.txt` + a VTT stub (see
        // [`write_transcript_pair`] / [`VTT_SKIPPED_NOTE`]) instead of failing the job.
        return Ok(());
    }
    validate_segments(&transcript.segments)
        .map_err(|error| format!("{mode_label} WebVTT export failed: {error}"))
}

/// Marker written into a stub `.vtt` when timed cues could not be built but text exists.
pub const VTT_SKIPPED_NOTE: &str =
    "VTT skipped: no usable timed cues; transcript text was saved as .txt";

fn format_vtt_skipped_stub() -> String {
    format!("WEBVTT\n\nNOTE\n{VTT_SKIPPED_NOTE}\n")
}

fn webvtt_is_skipped_stub(contents: &str) -> bool {
    let trimmed = contents.trim_start();
    trimmed.starts_with("WEBVTT") && contents.contains(VTT_SKIPPED_NOTE)
}

/// Explicit tolerance when comparing provider segment ends to measured WAV/chunk duration.
/// Providers that return milliseconds-as-seconds will exceed this by orders of magnitude.
pub const SEGMENT_END_DURATION_TOLERANCE_MS: u64 = 500;

/// Reject transcripts whose latest segment end exceeds `duration_ms + tolerance`.
pub fn validate_segments_against_media_duration(
    segments: &[TimedSegment],
    duration_ms: u64,
    tolerance_ms: u64,
) -> Result<(), String> {
    let limit = duration_ms.saturating_add(tolerance_ms);
    for (index, segment) in segments.iter().enumerate() {
        if segment.end_ms > limit {
            return Err(format!(
                "Timed segment {index} end_ms {} exceeds media duration {} ms (tolerance {} ms)",
                segment.end_ms, duration_ms, tolerance_ms
            ));
        }
    }
    Ok(())
}

/// Version of the on-disk chunk checkpoint contract. Bump when key inputs change.
pub const CHECKPOINT_SCHEMA_VERSION: u32 = 3;

/// Provider scope for local whisper.cpp (not an HTTP endpoint).
pub const LOCAL_WHISPER_PROVIDER_SCOPE: &str = "localWhisper";

/// Normalize an HTTP API base URL for checkpoint keys (trim + strip trailing `/`).
pub fn normalize_http_provider_scope(base_url: &str) -> String {
    base_url.trim().trim_end_matches('/').to_string()
}

/// Deterministic cache-set id: SHA-256 of WAV content digest plus transcription contract.
///
/// Includes schema version, chunk duration contract, and provider scope
/// (normalized `api_base_url` for HTTP, [`LOCAL_WHISPER_PROVIDER_SCOPE`] for local).
/// Does not include API keys or other secrets.
pub fn chunk_checkpoint_set_key(
    wav_content_sha256_hex: &str,
    mode: &str,
    provider_scope: &str,
    model: &str,
    language: Option<&str>,
    export_webvtt: bool,
    schema_version: u32,
    chunk_secs: f64,
) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(wav_content_sha256_hex.as_bytes());
    hasher.update(b"\0");
    hasher.update(mode.as_bytes());
    hasher.update(b"\0");
    hasher.update(provider_scope.as_bytes());
    hasher.update(b"\0");
    hasher.update(model.as_bytes());
    hasher.update(b"\0");
    hasher.update(language.unwrap_or("").as_bytes());
    hasher.update(b"\0");
    hasher.update(if export_webvtt { b"1" } else { b"0" });
    hasher.update(b"\0");
    hasher.update(schema_version.to_string().as_bytes());
    hasher.update(b"\0");
    // Fixed decimal form so f64 contract is stable across platforms.
    hasher.update(format!("{chunk_secs:.3}").as_bytes());
    hex::encode(hasher.finalize())
}

/// SHA-256 hex digest of file bytes (normalized WAV as produced by the pipeline).
/// Streams the file in fixed-size chunks — never loads the whole WAV into memory.
pub fn sha256_file_hex(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let mut file = std::fs::File::open(path).map_err(|error| {
        format!(
            "Failed to open {} for checkpoint key: {error}",
            path.display()
        )
    })?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|error| {
            format!(
                "Failed to read {} for checkpoint key: {error}",
                path.display()
            )
        })?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
thread_local! {
    static FAIL_PAIR_PUBLISH_AFTER_VTT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Test-only hook: fail after VTT destination publish, before TXT publish.
#[cfg(test)]
pub fn test_set_fail_pair_publish_after_vtt(fail: bool) {
    FAIL_PAIR_PUBLISH_AFTER_VTT.with(|cell| cell.set(fail));
}

#[cfg(test)]
fn test_should_fail_pair_publish_after_vtt() -> bool {
    FAIL_PAIR_PUBLISH_AFTER_VTT.with(|cell| cell.get())
}

fn unique_temp_path(destination: &Path, label: &str) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let file_name = format!(
        ".{}.{label}.{}.{nonce}.tmp",
        destination
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("out"),
        std::process::id()
    );
    match destination.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(file_name),
        _ => PathBuf::from(file_name),
    }
}

/// Test-only probe called before every rename; returning `true` makes that rename fail.
#[cfg(test)]
type RenameProbe = Box<dyn FnMut(&Path, &Path) -> bool>;

#[cfg(test)]
thread_local! {
    static RENAME_PROBE: std::cell::RefCell<Option<RenameProbe>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn test_set_rename_probe(probe: Option<RenameProbe>) {
    RENAME_PROBE.with(|cell| *cell.borrow_mut() = probe);
}

fn rename_file(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if RENAME_PROBE.with(|cell| cell.borrow_mut().as_mut().is_some_and(|p| p(from, to))) {
        return Err(std::io::Error::other("injected rename failure"));
    }
    std::fs::rename(from, to)
}

fn ensure_not_directory(path: &Path) -> Result<(), String> {
    if path.is_dir() {
        return Err(format!(
            "Failed to publish {}: a directory is in the way",
            path.display()
        ));
    }
    Ok(())
}

/// Move the file at `destination` out of the way so it can be restored later.
/// Returns `None` when there is nothing there. Directories are never moved.
fn set_aside(destination: &Path) -> Result<Option<PathBuf>, String> {
    ensure_not_directory(destination)?;
    match std::fs::symlink_metadata(destination) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "Failed to inspect {}: {error}",
                destination.display()
            ));
        }
    }
    let backup = unique_temp_path(destination, "bak");
    rename_file(destination, &backup).map_err(|error| {
        format!(
            "Failed to set aside previous {}: {error}",
            destination.display()
        )
    })?;
    Ok(Some(backup))
}

/// Put a set-aside file back; on failure, describe where it was left.
fn restore_backup(backup: &Path, destination: &Path) -> Result<(), String> {
    rename_file(backup, destination).map_err(|error| {
        format!(
            "Previous {} could not be restored ({error}) and is kept at {}",
            destination.display(),
            backup.display()
        )
    })
}

/// Rename `temp` over `destination`. The previous file is never deleted before the
/// new one is in place.
fn replace_file(temp: &Path, destination: &Path) -> Result<(), String> {
    if rename_file(temp, destination).is_ok() {
        return Ok(());
    }
    // Fallback for a refused rename over an existing file: set it aside and retry.
    let backup = set_aside(destination)?;
    match rename_file(temp, destination) {
        Ok(()) => {
            if let Some(backup) = backup {
                let _ = std::fs::remove_file(backup);
            }
            Ok(())
        }
        Err(error) => {
            let mut message = format!(
                "Failed to publish {} from {}: {error}",
                destination.display(),
                temp.display()
            );
            if let Some(backup) = backup {
                if let Err(stranded) = restore_backup(&backup, destination) {
                    message = format!("{message}. {stranded}");
                }
            }
            Err(message)
        }
    }
}

/// What a pair publish has changed on disk so far.
#[derive(Default)]
struct PairPublishState {
    txt_backup: Option<PathBuf>,
    vtt_backup: Option<PathBuf>,
    vtt_published: bool,
}

impl PairPublishState {
    /// Undo the publish. Returns a note for everything that could not be undone.
    ///
    /// VTT goes first and TXT last, and TXT stays aside while a new VTT is stuck at
    /// its destination, so no step can expose a mismatched pair.
    fn roll_back(&self, output_txt: &Path, output_vtt: &Path) -> Vec<String> {
        let mut problems = Vec::new();
        let mut new_vtt_stuck = false;
        if let Some(backup) = &self.vtt_backup {
            if let Err(problem) = restore_backup(backup, output_vtt) {
                new_vtt_stuck = self.vtt_published && output_vtt.exists();
                problems.push(problem);
            }
        } else if self.vtt_published {
            if let Err(error) = std::fs::remove_file(output_vtt) {
                new_vtt_stuck = true;
                problems.push(format!(
                    "Failed to remove new {}: {error}",
                    output_vtt.display()
                ));
            }
        }
        if let Some(backup) = &self.txt_backup {
            if new_vtt_stuck {
                problems.push(format!(
                    "Previous {} is kept at {}",
                    output_txt.display(),
                    backup.display()
                ));
            } else if let Err(problem) = restore_backup(backup, output_txt) {
                problems.push(problem);
            }
        }
        problems
    }

    fn discard_backups(&self) {
        for backup in [&self.txt_backup, &self.vtt_backup].into_iter().flatten() {
            let _ = std::fs::remove_file(backup);
        }
    }
}

/// Give unpublished new text a readable name next to the intended output and
/// return where it ended up.
fn keep_unpublished_text(temp_txt: &Path, output_txt: &Path) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let stem = output_txt
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("transcript");
    let kept = output_txt.with_file_name(format!("{stem}.unsaved-{nonce}.txt"));
    match rename_file(temp_txt, &kept) {
        Ok(()) => kept,
        Err(_) => temp_txt.to_path_buf(),
    }
}

/// Write the plain transcript and, when requested, its WebVTT sibling.
///
/// Crash-safe pair publish:
/// - write the new files to unique temps in the same directory, TXT first
/// - previous files are set aside, not deleted, until the new ones are published
/// - when `export_webvtt`: set TXT aside before touching VTT and publish TXT last, so
///   an intermediate crash cannot leave a complete mismatched txt+vtt pair
/// - when `export_webvtt` is false: set any stale sibling `.vtt` aside, then replace TXT
/// - a directory at either destination is an error and is left alone
///
/// On failure the previous files are restored. If there was no previous TXT, or the
/// previous files cannot be restored, the new text stays on disk and the error names it.
pub fn write_transcript_pair(
    output_txt: &Path,
    transcript: &TimedTranscript,
    export_webvtt: bool,
) -> Result<Option<PathBuf>, String> {
    publish_pair(output_txt, transcript, &transcript.segments, export_webvtt)
}

/// [`write_transcript_pair`] for cues read from a subtitle file: their inline
/// tags belong to the `.vtt` only. Recognised speech is never filtered this
/// way, since a `<word>` in it is text.
pub fn write_subtitle_transcript_pair(
    output_txt: &Path,
    transcript: &TimedTranscript,
    export_webvtt: bool,
) -> Result<Option<PathBuf>, String> {
    let txt_segments: Vec<TimedSegment> = transcript
        .segments
        .iter()
        .map(|segment| TimedSegment {
            text: crate::subs::clean_inline_tags(&segment.text),
            ..segment.clone()
        })
        .collect();
    publish_pair(output_txt, transcript, &txt_segments, export_webvtt)
}

fn publish_pair(
    output_txt: &Path,
    transcript: &TimedTranscript,
    txt_segments: &[TimedSegment],
    export_webvtt: bool,
) -> Result<Option<PathBuf>, String> {
    let segments = transcript.segments.as_slice();
    // When timed cues exist, TXT is derived from the same cues as VTT (stamped paragraphs).
    let text = if segments.is_empty() {
        transcript.text.clone()
    } else if export_webvtt {
        plain_text_from_segments_with_stamps(txt_segments, TXT_PARAGRAPH_STAMP_MS)
    } else {
        plain_text_from_segments(txt_segments)
    };

    // A formatting error is reported only after the new text is safely on disk.
    let vtt_contents = if export_webvtt {
        if !text.trim().is_empty() && segments.is_empty() {
            // Prefer keeping `.txt` over failing the whole job when ASR produced
            // text but no usable timed cues (clock rollback / missing offsets).
            Some(Ok(format_vtt_skipped_stub()))
        } else {
            Some(format_webvtt(segments))
        }
    } else {
        None
    };

    if let Some(parent) = output_txt.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|error| {
                format!("Failed to create output dir {}: {error}", parent.display())
            })?;
        }
    }

    let output_vtt = output_txt.with_extension("vtt");
    let had_previous_txt = output_txt.is_file();

    let temp_txt = unique_temp_path(output_txt, "txt");
    if let Err(error) = std::fs::write(&temp_txt, &text) {
        let _ = std::fs::remove_file(&temp_txt);
        return Err(format!(
            "Failed to write temp transcript {}: {error}",
            temp_txt.display()
        ));
    }

    let temp_vtt = unique_temp_path(&output_vtt, "vtt");
    let mut state = PairPublishState::default();
    let publish = (|| -> Result<(), String> {
        let vtt_contents = vtt_contents.transpose()?;
        if let Some(contents) = &vtt_contents {
            std::fs::write(&temp_vtt, contents).map_err(|error| {
                format!(
                    "Failed to write temp WebVTT {}: {error}",
                    temp_vtt.display()
                )
            })?;
        }
        ensure_not_directory(output_txt)?;
        ensure_not_directory(&output_vtt)?;

        if vtt_contents.is_some() {
            // Move TXT away first so resume never sees a complete mismatched pair.
            state.txt_backup = set_aside(output_txt)?;
        }
        // Also drops a stale VTT when no new one is written: it must be gone before
        // the new TXT appears.
        state.vtt_backup = set_aside(&output_vtt)?;
        if vtt_contents.is_some() {
            replace_file(&temp_vtt, &output_vtt)?;
            state.vtt_published = true;

            #[cfg(test)]
            if test_should_fail_pair_publish_after_vtt() {
                return Err("injected pair publish failure after vtt".to_string());
            }
        }
        replace_file(&temp_txt, output_txt)
    })();

    let _ = std::fs::remove_file(&temp_vtt);
    let Err(error) = publish else {
        state.discard_backups();
        return Ok(export_webvtt.then_some(output_vtt));
    };

    let problems = state.roll_back(output_txt, &output_vtt);
    let previous_txt_is_back = had_previous_txt && output_txt.is_file();
    let restored = problems.is_empty() && previous_txt_is_back;
    let mut message = error;
    for problem in problems {
        message = format!("{message}. {problem}");
    }
    if restored {
        let _ = std::fs::remove_file(&temp_txt);
    } else {
        let kept = keep_unpublished_text(&temp_txt, output_txt);
        message = format!(
            "{message}. The new transcript text is kept at {}",
            kept.display()
        );
    }
    Err(message)
}

#[cfg(test)]
#[path = "transcript_pair_tests.rs"]
mod pair_write_tests;

#[cfg(test)]
#[path = "asr_suspect_tests.rs"]
mod suspect_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn segment(start_ms: u64, end_ms: u64, text: &str) -> TimedSegment {
        TimedSegment {
            start_ms,
            end_ms,
            text: text.to_string(),
            speaker: None,
        }
    }

    fn word(start_ms: u64, end_ms: u64, text: &str) -> TimedWord {
        TimedWord {
            start_ms,
            end_ms,
            text: text.to_string(),
            speaker: None,
        }
    }

    #[test]
    fn transcript_content_hash_is_stable_for_trimmed_text() {
        let a = transcript_content_hash("  hello world\n");
        let b = transcript_content_hash("hello world");
        assert_eq!(a, b);
        assert_eq!(a.len(), 64);
        assert_ne!(a, transcript_content_hash("hello worlds"));
    }

    #[test]
    fn summarize_cue_quality_flags_low_logprob_and_high_compression() {
        let transcript = TimedTranscript {
            text: String::new(),
            segments: vec![
                segment(0, 1_000, "hello world"),
                segment(1_000, 2_000, "aaaa aaaa aaaa aaaa aaaa aaaa aaaa aaaa"),
            ],
        };
        let samples = vec![
            SegmentQualitySample {
                start_ms: 0,
                end_ms: 1_000,
                avg_logprob: Some(-0.2),
                compression_ratio: None,
                no_speech_prob: Some(0.1),
            },
            SegmentQualitySample {
                start_ms: 1_000,
                end_ms: 2_000,
                avg_logprob: Some(-1.5),
                compression_ratio: None,
                no_speech_prob: Some(0.2),
            },
        ];
        let q = summarize_cue_quality(&transcript, &samples);
        assert_eq!(q.cues_total, 2);
        assert!(q.low_quality_cues >= 1);
        assert!(q
            .low_quality_spans
            .iter()
            .any(|s| s.reasons.iter().any(|r| r == "avgLogprob")));
        assert!(q.avg_logprob_mean.is_some());
        assert!(q.compression_ratio_mean.is_some());
    }

    #[test]
    fn text_compression_ratio_is_above_one_for_repetitive_text() {
        let ratio = text_compression_ratio("you you you you you you you you you you");
        assert!(ratio > 1.0, "ratio={ratio}");
    }

    #[test]
    fn compute_asr_vad_quality_excludes_markers_and_reports_ratio() {
        let transcript = TimedTranscript {
            text: String::new(),
            segments: vec![
                segment(0, 60_000, "hello there"),
                segment(60_000, 120_000, "[lost 00:01:00–00:02:00 — loop]"),
                segment(120_000, 180_000, "more speech"),
            ],
        };
        let q = compute_asr_vad_quality(
            &transcript,
            240_000,
            true,
            Some("ggml-silero-v6.2.0.bin".into()),
        );
        assert!(q.enabled);
        assert_eq!(q.model_file.as_deref(), Some("ggml-silero-v6.2.0.bin"));
        // 60s + 60s speech over 240s media → 2.0 / 4.0 minutes, ratio 0.5
        assert!((q.speech_minutes - 2.0).abs() < 0.001);
        assert!((q.total_minutes - 4.0).abs() < 0.001);
        assert!((q.speech_ratio - 0.5).abs() < 0.001);
    }

    fn test_path(name: &str) -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock must be after Unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "v2t-timed-transcript-{}-{nonce}-{name}",
            std::process::id()
        ))
    }

    #[test]
    fn plain_text_only_has_no_synthetic_segments() {
        assert_eq!(
            TimedTranscript::plain_text_only("Hello"),
            TimedTranscript {
                text: "Hello".to_string(),
                segments: Vec::new(),
            }
        );
    }

    #[test]
    fn timed_transcript_uses_camel_case_command_wire_shape() {
        let transcript = TimedTranscript {
            text: "hello".to_string(),
            segments: vec![segment(25, 1_250, "hello")],
        };
        let json = serde_json::to_value(&transcript).unwrap();
        assert_eq!(json["segments"][0]["startMs"], 25);
        assert_eq!(json["segments"][0]["endMs"], 1_250);
        assert!(json["segments"][0].get("start_ms").is_none());

        let restored: TimedTranscript = serde_json::from_value(json).unwrap();
        assert_eq!(restored, transcript);
    }

    #[test]
    fn validates_happy_path_and_boundaries() {
        let segments = vec![
            segment(0, 1, "smallest interval"),
            segment(3_599_999, 3_600_000, "hour boundary"),
        ];
        assert_eq!(validate_segments(&segments), Ok(()));
    }

    #[test]
    fn rejects_invalid_intervals_and_empty_payloads() {
        let zero_length = vec![segment(1_000, 1_000, "bad")];
        let reversed = vec![segment(2_000, 1_000, "bad")];
        let empty = vec![segment(0, 1, " \r\n ")];

        assert!(validate_segments(&zero_length)
            .unwrap_err()
            .contains("end_ms must be greater"));
        assert!(validate_segments(&reversed)
            .unwrap_err()
            .contains("end_ms must be greater"));
        assert!(validate_segments(&empty)
            .unwrap_err()
            .contains("text must not be empty"));
    }

    #[test]
    fn timestamp_round_trip_covers_hour_and_large_values() {
        for ms in [
            0, 1, 999, 1_000, 59_999, 60_000, 3_599_999, 3_600_000, 99_999_999,
        ] {
            let rendered = format_timestamp(ms);
            assert_eq!(parse_timestamp(&rendered), Ok(ms), "{rendered}");
        }
    }

    #[test]
    fn rejects_malformed_timestamps() {
        for invalid in [
            "00:00:00",
            "0:00:00.000",
            "00:60:00.000",
            "00:00:60.000",
            "00:00:00,000",
            "aa:00:00.000",
        ] {
            assert!(parse_timestamp(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn formats_valid_webvtt_with_milliseconds_in_given_order() {
        let segments = vec![
            segment(3_600_001, 3_602_345, "First"),
            segment(10, 20, "Second"),
        ];
        let output = format_webvtt(&segments).unwrap();

        assert_eq!(
            output,
            "WEBVTT\n\n01:00:00.001 --> 01:00:02.345\nFirst\n\n00:00:00.010 --> 00:00:00.020\nSecond\n"
        );
    }

    #[test]
    fn escapes_payload_without_flattening_lines_or_removing_speaker_tags() {
        let segments = vec![segment(
            0,
            1_000,
            "<v Alice>Hello & welcome</v>\n[SPEAKER]: 2 < 3 --> yes",
        )];
        let output = format_webvtt(&segments).unwrap();

        // TASK-ASR-L6: raw `&` / `>` in VTT; unsafe `<` still → `&lt;`. Only the
        // forbidden `-->` sequence is written as `--&gt;`.
        assert_eq!(
            output,
            "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\n<v Alice>Hello & welcome</v>\n[SPEAKER]: 2 &lt; 3 --&gt; yes\n"
        );
        assert!(!output.contains("&amp;"));
        assert_eq!(output.matches("&gt;").count(), 1);
    }

    #[test]
    fn blank_line_inside_cue_text_does_not_end_the_cue() {
        // A blank line ends a WebVTT cue: the rest of the text would be lost or
        // read as a broken cue. Lines made only of whitespace are dropped; single
        // line breaks stay.
        for (text, payload) in [
            ("a\n\nb", "a\nb"),
            ("a\r\n\r\nb", "a\nb"),
            ("\nlead", "lead"),
            ("trail\n\n", "trail"),
            ("a\n \nb", "a\nb"),
        ] {
            let output = format_webvtt(&[segment(0, 1_000, text)]).unwrap();
            assert_eq!(
                output,
                format!("WEBVTT\n\n00:00:00.000 --> 00:00:01.000\n{payload}\n"),
                "cue text {text:?}"
            );
        }
    }

    #[test]
    fn plain_text_stamps_group_cues_by_interval() {
        let segments = vec![
            segment(0, 1_000, "hello"),
            segment(2_000, 3_000, "world"),
            segment(50_000, 51_000, "later"),
        ];
        let text = plain_text_from_segments_with_stamps(&segments, 45_000);
        assert!(text.contains("[00:00:00] hello world"));
        assert!(text.contains("[00:00:45] later"));
        assert!(!text.contains("&amp;"));
    }

    #[test]
    fn formatter_rejects_invalid_segments() {
        let error = format_webvtt(&[segment(5, 5, "bad")]).unwrap_err();
        assert!(error.contains("end_ms must be greater"));
    }

    #[test]
    fn offsets_and_merges_chunks_in_stable_chronological_order() {
        let chunks = vec![
            (
                480_000,
                TimedTranscript {
                    text: "later".to_string(),
                    segments: vec![
                        segment(250, 500, "same start, later end"),
                        segment(0, 100, "chunk two"),
                    ],
                },
            ),
            (
                0,
                TimedTranscript {
                    text: "earlier".to_string(),
                    segments: vec![
                        segment(480_250, 480_400, "same start, earlier end"),
                        segment(0, 10, "chunk one"),
                    ],
                },
            ),
        ];

        let merged = merge_chunk_transcripts(chunks).unwrap();
        assert_eq!(
            merged.text,
            "chunk one chunk two same start, earlier end same start, later end"
        );
        assert_eq!(merged.text, plain_text_from_segments(&merged.segments));
        assert_eq!(
            merged.segments,
            vec![
                segment(0, 10, "chunk one"),
                segment(480_000, 480_100, "chunk two"),
                segment(480_250, 480_400, "same start, earlier end"),
                segment(480_250, 480_500, "same start, later end"),
            ]
        );
    }

    #[test]
    fn offset_rejects_millisecond_overflow() {
        let error = offset_segments(&[segment(u64::MAX - 1, u64::MAX, "bad")], 1).unwrap_err();
        assert!(error.contains("overflow"));
    }

    #[test]
    fn writes_txt_only_when_export_is_disabled() {
        let txt = test_path("plain.txt");
        let vtt = txt.with_extension("vtt");
        let result =
            write_transcript_pair(&txt, &TimedTranscript::plain_text_only("plain"), false).unwrap();

        assert_eq!(result, None);
        assert_eq!(fs::read_to_string(&txt).unwrap(), "plain");
        assert!(!vtt.exists());
        fs::remove_file(txt).unwrap();
    }

    #[test]
    fn writes_nonempty_transcript_pair_with_same_stem() {
        let txt = test_path("timed.txt");
        let vtt = txt.with_extension("vtt");
        let transcript = TimedTranscript {
            text: "spoken text".to_string(),
            segments: vec![segment(25, 1_250, "spoken text")],
        };
        let result = write_transcript_pair(&txt, &transcript, true).unwrap();

        assert_eq!(result.as_deref(), Some(vtt.as_path()));
        assert_eq!(fs::read_to_string(&txt).unwrap(), "[00:00:00] spoken text");
        assert_eq!(
            fs::read_to_string(&vtt).unwrap(),
            "WEBVTT\n\n00:00:00.025 --> 00:00:01.250\nspoken text\n"
        );
        fs::remove_file(txt).unwrap();
        fs::remove_file(vtt).unwrap();
    }

    #[test]
    fn writes_pair_and_supports_empty_transcript() {
        let txt = test_path("empty.txt");
        let vtt = txt.with_extension("vtt");
        let result =
            write_transcript_pair(&txt, &TimedTranscript::plain_text_only(""), true).unwrap();

        assert_eq!(result.as_deref(), Some(vtt.as_path()));
        assert_eq!(fs::read_to_string(&txt).unwrap(), "");
        assert_eq!(fs::read_to_string(&vtt).unwrap(), "WEBVTT\n\n");
        fs::remove_file(txt).unwrap();
        fs::remove_file(vtt).unwrap();
    }

    #[test]
    fn writes_txt_and_vtt_skipped_stub_without_factual_segments() {
        let txt = test_path("missing-segments.txt");
        let vtt = txt.with_extension("vtt");
        let result =
            write_transcript_pair(&txt, &TimedTranscript::plain_text_only("nonempty"), true)
                .unwrap();

        assert_eq!(result.as_deref(), Some(vtt.as_path()));
        assert_eq!(fs::read_to_string(&txt).unwrap(), "nonempty");
        let vtt_body = fs::read_to_string(&vtt).unwrap();
        assert!(vtt_body.contains(VTT_SKIPPED_NOTE));
        assert!(outputs_complete_for_resume(&txt, true).unwrap());
        fs::remove_file(txt).unwrap();
        fs::remove_file(vtt).unwrap();
    }

    #[test]
    fn build_cues_repairs_clock_rollback_across_words() {
        let words = vec![
            word(1000, 1400, "Hello"),
            word(1400, 1800, "there"),
            word(900, 950, "world."), // clock steps back
        ];
        let cues = build_cues_from_words(&words).unwrap();
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].text, "Hello there world.");
        assert_eq!(cues[0].start_ms, 1000);
        assert!(cues[0].end_ms > cues[0].start_ms);
        assert!(cues[0].end_ms >= 1800);
    }

    #[test]
    fn clamp_segment_end_repairs_inverted_cues() {
        let mut segs = vec![
            segment(0, 100, "a"),
            TimedSegment {
                start_ms: 200,
                end_ms: 150,
                text: "b".into(),
                speaker: None,
            },
        ];
        clamp_segment_end_after_start(&mut segs);
        assert_eq!(segs[1].end_ms, 201);
        validate_segments(&segs).unwrap();
    }

    #[test]
    fn export_false_removes_stale_sibling_vtt() {
        let txt = test_path("stale-plain.txt");
        let vtt = txt.with_extension("vtt");
        fs::write(&txt, "old").unwrap();
        fs::write(&vtt, "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nold\n").unwrap();

        write_transcript_pair(&txt, &TimedTranscript::plain_text_only("fresh"), false).unwrap();

        assert_eq!(fs::read_to_string(&txt).unwrap(), "fresh");
        assert!(!vtt.exists());
        fs::remove_file(txt).unwrap();
    }

    #[test]
    fn replaces_stale_mismatched_pair_atomically() {
        let txt = test_path("stale-pair.txt");
        let vtt = txt.with_extension("vtt");
        fs::write(&txt, "old text").unwrap();
        fs::write(&vtt, "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nold cue\n").unwrap();

        let transcript = TimedTranscript {
            text: "new text".to_string(),
            segments: vec![segment(10, 20, "new text")],
        };
        write_transcript_pair(&txt, &transcript, true).unwrap();

        assert_eq!(fs::read_to_string(&txt).unwrap(), "[00:00:00] new text");
        let vtt_body = fs::read_to_string(&vtt).unwrap();
        assert!(vtt_body.contains("new text"));
        assert!(!vtt_body.contains("old cue"));
        fs::remove_file(txt).unwrap();
        fs::remove_file(vtt).unwrap();
    }

    #[test]
    fn injected_second_publish_failure_does_not_leave_complete_mismatched_pair() {
        let txt = test_path("inject-fail.txt");
        let vtt = txt.with_extension("vtt");
        fs::write(&txt, "old text").unwrap();
        fs::write(&vtt, "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nold cue\n").unwrap();

        test_set_fail_pair_publish_after_vtt(true);
        let transcript = TimedTranscript {
            text: "new text".to_string(),
            segments: vec![segment(10, 20, "new text")],
        };
        let err = write_transcript_pair(&txt, &transcript, true).unwrap_err();
        test_set_fail_pair_publish_after_vtt(false);

        assert!(err.contains("injected"));
        // Must not look like a successful mismatched pair: the previous pair is
        // back, byte for byte (so resume sees the old, matching pair).
        assert_eq!(fs::read_to_string(&txt).unwrap(), "old text");
        assert_eq!(
            fs::read_to_string(&vtt).unwrap(),
            "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nold cue\n"
        );
        let _ = fs::remove_file(&txt);
        let _ = fs::remove_file(&vtt);
    }

    #[test]
    fn escapes_tags_with_attributes_but_preserves_safe_voice() {
        let segments = vec![
            segment(0, 100, "<i onclick=alert(1)>evil</i>"),
            segment(100, 200, "<v Alice>hello</v>"),
        ];
        let output = format_webvtt(&segments).unwrap();
        // Attribute form must be escaped at the open tag; exact </i> stays.
        // TASK-ASR-L6: `>` is left raw, so the escaped `<` is what disarms the tag.
        assert!(output.contains("&lt;i onclick=alert(1)>evil</i>"));
        assert!(output.contains("<v Alice>hello</v>"));
        assert!(!output.contains("<i onclick"));
        // Every remaining `<` must open an allowed tag.
        for (position, _) in output.match_indices('<') {
            let rest = &output[position..];
            assert!(
                ["</i>", "<v Alice>", "</v>"]
                    .iter()
                    .any(|tag| rest.starts_with(tag)),
                "unexpected tag at: {rest}"
            );
        }
    }

    #[test]
    fn published_vtt_cue_text_never_contains_arrow_but_txt_keeps_it() {
        let txt = test_path("arrow.txt");
        let vtt = txt.with_extension("vtt");
        let transcript = TimedTranscript {
            text: String::new(),
            segments: vec![
                segment(0, 100, "a --> b > c & d ---> e"),
                segment(100, 200, "2 < 3 --> yes"),
                TimedSegment {
                    start_ms: 200,
                    end_ms: 300,
                    text: "named --> cue".into(),
                    speaker: Some("A--".into()),
                },
                segment(300, 400, "<v B-->tagged</v>"),
                TimedSegment {
                    start_ms: 400,
                    end_ms: 500,
                    text: "only hyphens".into(),
                    speaker: Some("--".into()),
                },
            ],
        };
        write_transcript_pair(&txt, &transcript, true).unwrap();
        let vtt_body = fs::read_to_string(&vtt).unwrap();
        let txt_body = fs::read_to_string(&txt).unwrap();
        fs::remove_file(&txt).unwrap();
        fs::remove_file(&vtt).unwrap();

        // Every block after the header is a timing line followed by the cue text.
        let payloads: Vec<&str> = vtt_body
            .trim_end()
            .split("\n\n")
            .skip(1)
            .map(|block| block.split_once('\n').expect("timing line and payload").1)
            .collect();
        for payload in &payloads {
            assert!(!payload.contains("-->"), "{payload}");
        }
        // Only the `-->` sequence is rewritten; voice tags stay closed. The space
        // before `>` is dropped by WebVTT parsers when reading the annotation.
        assert_eq!(
            payloads,
            vec![
                "a --&gt; b > c & d ---&gt; e",
                "2 &lt; 3 --&gt; yes",
                "<v A-- >named --&gt; cue</v>",
                "<v B-- >tagged</v>",
                "<v -- >only hyphens</v>",
            ]
        );
        assert!(txt_body.contains("a --> b > c & d ---> e"), "{txt_body}");
        assert!(txt_body.contains("2 < 3 --> yes"), "{txt_body}");
        assert!(txt_body.contains("named --> cue"), "{txt_body}");
        assert!(!txt_body.contains("&gt;"), "{txt_body}");
    }

    #[test]
    fn checkpoint_set_key_stable_and_changes_with_contract() {
        let a = chunk_checkpoint_set_key(
            "abc",
            "httpApi",
            "https://api.example/v1",
            "whisper-1",
            Some("en"),
            true,
            CHECKPOINT_SCHEMA_VERSION,
            480.0,
        );
        let b = chunk_checkpoint_set_key(
            "abc",
            "httpApi",
            "https://api.example/v1",
            "whisper-1",
            Some("en"),
            true,
            CHECKPOINT_SCHEMA_VERSION,
            480.0,
        );
        let c = chunk_checkpoint_set_key(
            "abc",
            "httpApi",
            "https://api.example/v1",
            "whisper-1",
            Some("en"),
            false,
            CHECKPOINT_SCHEMA_VERSION,
            480.0,
        );
        let d = chunk_checkpoint_set_key(
            "abd",
            "httpApi",
            "https://api.example/v1",
            "whisper-1",
            Some("en"),
            true,
            CHECKPOINT_SCHEMA_VERSION,
            480.0,
        );
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, d);
        assert!(!a.contains("whisper-1"));
        assert!(!a.contains("en"));
    }

    #[test]
    fn endpoint_changes_checkpoint_key() {
        let base = |scope: &str| {
            chunk_checkpoint_set_key(
                "abc",
                "httpApi",
                scope,
                "whisper-1",
                Some("en"),
                true,
                CHECKPOINT_SCHEMA_VERSION,
                480.0,
            )
        };
        assert_ne!(
            base("https://api.openai.com/v1"),
            base("https://api.other.com/v1")
        );
        assert_ne!(
            base("https://api.openai.com/v1"),
            base(LOCAL_WHISPER_PROVIDER_SCOPE)
        );
    }

    #[test]
    fn trailing_slash_normalization_same_checkpoint_key() {
        let a = normalize_http_provider_scope("https://api.example/v1/");
        let b = normalize_http_provider_scope("https://api.example/v1");
        let c = normalize_http_provider_scope("  https://api.example/v1///  ");
        assert_eq!(a, b);
        assert_eq!(a, c);
        let key_a = chunk_checkpoint_set_key(
            "abc",
            "httpApi",
            &a,
            "m",
            None,
            true,
            CHECKPOINT_SCHEMA_VERSION,
            480.0,
        );
        let key_b = chunk_checkpoint_set_key(
            "abc",
            "httpApi",
            &b,
            "m",
            None,
            true,
            CHECKPOINT_SCHEMA_VERSION,
            480.0,
        );
        assert_eq!(key_a, key_b);
    }

    #[test]
    fn schema_and_chunk_secs_contract_change_key() {
        let base = |schema: u32, chunk: f64| {
            chunk_checkpoint_set_key(
                "abc",
                "httpApi",
                "https://api.example/v1",
                "m",
                None,
                true,
                schema,
                chunk,
            )
        };
        assert_ne!(
            base(CHECKPOINT_SCHEMA_VERSION, 480.0),
            base(CHECKPOINT_SCHEMA_VERSION + 1, 480.0)
        );
        assert_ne!(
            base(CHECKPOINT_SCHEMA_VERSION, 480.0),
            base(CHECKPOINT_SCHEMA_VERSION, 240.0)
        );
    }

    #[test]
    fn streaming_sha256_matches_known_digest() {
        use sha2::{Digest, Sha256};
        let path = test_path("stream-hash.bin");
        // Larger than one 64 KiB buffer to exercise the streaming loop.
        let mut bytes = vec![0u8; 70_000];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = (i % 251) as u8;
        }
        fs::write(&path, &bytes).unwrap();
        let mut expected = Sha256::new();
        expected.update(&bytes);
        let expect_hex = hex::encode(expected.finalize());
        assert_eq!(sha256_file_hex(&path).unwrap(), expect_hex);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn validates_segment_end_against_media_duration() {
        let ok = vec![segment(0, 1_000, "a")];
        assert!(validate_segments_against_media_duration(
            &ok,
            1_000,
            SEGMENT_END_DURATION_TOLERANCE_MS
        )
        .is_ok());
        let bad = vec![segment(0, 50_000, "ms-as-secs")];
        let err = validate_segments_against_media_duration(&bad, 2_000, 500).unwrap_err();
        assert!(err.contains("exceeds media duration"));
    }

    #[test]
    fn compact_checkpoint_json_is_single_line_object() {
        let path = test_path("compact.json");
        let transcript = TimedTranscript {
            text: "hello".to_string(),
            segments: vec![segment(0, 250, "hello")],
        };
        write_timed_checkpoint(&path, &transcript, 100).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.starts_with('{'));
        assert!(!raw.contains('\n'));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn card62_checkpoint_replacement_does_not_modify_previous_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chunk.json");
        let previous = dir.path().join("previous.json");
        fs::write(&path, "previous checkpoint").unwrap();
        fs::hard_link(&path, &previous).unwrap();
        let transcript = TimedTranscript {
            text: "hello".to_string(),
            segments: vec![segment(0, 250, "hello")],
        };
        write_timed_checkpoint(&path, &transcript, 0).unwrap();
        assert_eq!(fs::read_to_string(previous).unwrap(), "previous checkpoint");
        assert_eq!(read_timed_checkpoint(&path).unwrap().unwrap().1, transcript);
    }

    #[test]
    fn card62_untimed_chunk_checkpoint_preserves_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chunk.json");
        let piece = TimedTranscript::plain_text_only("untimed speech");
        write_timed_checkpoint(&path, &piece, 480_000).unwrap();
        assert_eq!(read_timed_checkpoint(&path).unwrap(), Some((480_000, piece)));
    }

    #[test]
    fn card62_merge_keeps_untimed_chunk_text_without_inventing_cues() {
        let chunks = vec![
            (0, TimedTranscript::from_segments(vec![segment(0, 1000, "first")])),
            (480_000, TimedTranscript::plain_text_only("untimed speech")),
            (960_000, TimedTranscript::from_segments(vec![segment(0, 1000, "last")])),
        ];
        let merged = merge_overlapping_chunk_transcripts(chunks, 1_000).unwrap();
        assert_eq!(merged.text, "first\n\nuntimed speech\n\nlast");
        assert!(merged.segments.is_empty());
    }

    #[test]
    fn secs_to_ms_and_chunk_index_helpers_round_stably() {
        assert_eq!(secs_to_ms(480.0), 480_000);
        assert_eq!(chunk_start_ms_for_index(1, 480.0), 480_000);
        assert_eq!(secs_to_ms(0.001), 1);
        assert_eq!(secs_to_ms(-1.0), 0);
    }

    #[test]
    fn timed_checkpoint_round_trip_preserves_chunk_relative_segments() {
        let path = test_path("chunk.json");
        let transcript = TimedTranscript {
            text: "hello".to_string(),
            segments: vec![segment(0, 250, "hello")],
        };
        write_timed_checkpoint(&path, &transcript, 480_000).unwrap();
        let (offset, restored) = read_timed_checkpoint(&path).unwrap().unwrap();
        assert_eq!(offset, 480_000);
        assert_eq!(restored, transcript);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn legacy_text_checkpoint_is_a_miss_for_timed_resume() {
        let path = test_path("legacy.txt");
        fs::write(&path, "legacy plain checkpoint").unwrap();
        assert_eq!(read_timed_checkpoint(&path).unwrap(), None);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn json_checkpoint_without_segments_is_a_miss() {
        let path = test_path("no-segments.json");
        fs::write(
            &path,
            r#"{"text":"spoken","segments":[],"chunk_start_ms":0}"#,
        )
        .unwrap();
        assert_eq!(read_timed_checkpoint(&path).unwrap(), None);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn outputs_complete_for_resume_matrix() {
        let txt = test_path("resume.txt");
        let vtt = txt.with_extension("vtt");

        assert!(!outputs_complete_for_resume(&txt, false).unwrap());

        fs::write(&txt, "body").unwrap();
        assert!(outputs_complete_for_resume(&txt, false).unwrap());
        assert!(!outputs_complete_for_resume(&txt, true).unwrap());

        fs::write(&vtt, "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nbody\n").unwrap();
        assert!(outputs_complete_for_resume(&txt, true).unwrap());

        fs::write(&txt, "").unwrap();
        fs::write(&vtt, "WEBVTT\n\n").unwrap();
        assert!(outputs_complete_for_resume(&txt, true).unwrap());

        fs::write(&txt, "body").unwrap();
        fs::write(&vtt, "WEBVTT\n\n").unwrap();
        assert!(!outputs_complete_for_resume(&txt, true).unwrap());

        fs::remove_file(txt).unwrap();
        fs::remove_file(vtt).unwrap();
    }

    #[test]
    fn merge_uses_actual_chunk_start_not_only_index_times_480() {
        // Resume after a non-default start (e.g. first chunk was shorter / re-cut).
        let chunks = vec![
            (
                0,
                TimedTranscript {
                    text: "a".to_string(),
                    segments: vec![segment(0, 50, "a")],
                },
            ),
            (
                123_456,
                TimedTranscript {
                    text: "b".to_string(),
                    segments: vec![segment(10, 40, "b")],
                },
            ),
        ];
        let merged = merge_chunk_transcripts(chunks).unwrap();
        assert_eq!(merged.segments[1].start_ms, 123_466);
        assert_eq!(merged.segments[1].end_ms, 123_496);
    }

    #[test]
    fn build_cues_from_words_splits_on_gap_chars_duration_and_punct() {
        let words = vec![
            word(0, 200, "Hello"),
            word(250, 500, "world."),
            // gap >= 500 ms
            word(1_200, 1_400, "Next"),
            word(1_450, 1_600, "cue"),
            // char budget: long word alone, then another that would exceed 64
            word(2_200, 2_400, &"x".repeat(60)),
            word(2_450, 2_600, &"y".repeat(10)),
            // duration budget across a long span (gap separates from prior cue)
            word(3_500, 3_600, "start"),
            word(13_700, 13_800, "too-long"),
        ];
        let cues = build_cues_from_words(&words).unwrap();
        assert_eq!(cues.len(), 6);
        assert_eq!(cues[0].text, "Hello world.");
        assert_eq!(cues[0].end_ms, 500);
        assert_eq!(cues[1].text, "Next cue");
        assert_eq!(cues[1].start_ms, 1_200);
        assert_eq!(cues[2].text, "x".repeat(60));
        assert_eq!(cues[3].text, "y".repeat(10));
        assert_eq!(cues[4].text, "start");
        assert_eq!(cues[5].text, "too-long");
    }

    #[test]
    fn build_cues_avoids_orphan_function_words_at_soft_breaks() {
        // Budget overflows when adding "bit" after "...even a" (64-char limit).
        // Soft break must end on "even", not leave orphan "a".
        let mut words = Vec::new();
        let mut t = 0u64;
        for token in [
            "Please",
            "carefully",
            "review",
            "everything",
            "in",
            "this",
            "form",
            "before",
            "we",
            "even",
            "a",
            "bit",
            "more",
        ] {
            words.push(word(t, t + 100, token));
            t += 120;
        }
        let cues = build_cues_from_words(&words).unwrap();
        assert!(cues.len() >= 2, "expected soft wrap, got {cues:?}");
        assert!(
            cues[0].text.ends_with("even"),
            "expected strong tail, got {:?}",
            cues[0].text
        );
        assert!(
            cues[1].text.starts_with("a bit"),
            "weak word should move to next cue, got {:?}",
            cues[1].text
        );
    }

    #[test]
    fn build_cues_propagates_shared_speaker_only() {
        let mut a = word(0, 100, "Hi");
        a.speaker = Some("Alice".into());
        let mut b = word(120, 200, "there.");
        b.speaker = Some("Alice".into());
        let mut c = word(900, 1_000, "Bye");
        c.speaker = Some("Bob".into());
        let cues = build_cues_from_words(&[a, b, c]).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].speaker.as_deref(), Some("Alice"));
        assert_eq!(cues[0].text, "Hi there.");
        assert_eq!(cues[1].speaker.as_deref(), Some("Bob"));
    }

    #[test]
    fn build_cues_breaks_on_speaker_change() {
        let mut a = word(0, 100, "Hi");
        a.speaker = Some("Alice".into());
        let mut b = word(120, 200, "Bob");
        b.speaker = Some("Bob".into());
        let cues = build_cues_from_words(&[a, b]).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].speaker.as_deref(), Some("Alice"));
        assert_eq!(cues[0].text, "Hi");
        assert_eq!(cues[1].speaker.as_deref(), Some("Bob"));
        assert_eq!(cues[1].text, "Bob");
    }

    #[test]
    fn publishes_txt_from_segments_even_when_transcript_text_diverges() {
        let dir = std::env::temp_dir().join(format!(
            "v2t-ssot-txt-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let txt = dir.join("pair.txt");
        let transcript = TimedTranscript {
            text: "means that this needs to be defined by the outside placeholder".into(),
            segments: vec![
                segment(0, 1_000, "control"),
                segment(1_100, 2_000, "outside placeholder"),
            ],
        };
        write_transcript_pair(&txt, &transcript, true).unwrap();
        let body = fs::read_to_string(&txt).unwrap();
        assert_eq!(body, "[00:00:00] control outside placeholder");
        assert!(!body.contains("means that"));
        let vtt = fs::read_to_string(txt.with_extension("vtt")).unwrap();
        assert!(vtt.contains("control"));
        assert!(vtt.contains("outside placeholder"));
        assert!(!vtt.contains("means that"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn plain_text_from_segments_strips_voice_tags() {
        let text = plain_text_from_segments(&[TimedSegment {
            start_ms: 0,
            end_ms: 500,
            text: "<v Alice>Hello there</v>".into(),
            speaker: Some("Alice".into()),
        }]);
        assert_eq!(text, "Hello there");
    }

    #[test]
    fn format_webvtt_wraps_speaker_field_before_escape() {
        let segments = vec![TimedSegment {
            start_ms: 0,
            end_ms: 1_000,
            text: "Hello & welcome".into(),
            speaker: Some("Alice".into()),
        }];
        let output = format_webvtt(&segments).unwrap();
        // TASK-ASR-L6: `&` is written raw.
        assert!(output.contains("<v Alice>Hello & welcome</v>"));
        assert!(!output.contains("&amp;"));
    }

    #[test]
    fn format_webvtt_skips_wrap_when_text_already_has_voice_tag() {
        let segments = vec![TimedSegment {
            start_ms: 0,
            end_ms: 1_000,
            text: "<v Alice>Hello</v>".into(),
            speaker: Some("Bob".into()),
        }];
        let output = format_webvtt(&segments).unwrap();
        assert!(output.contains("<v Alice>Hello</v>"));
        assert!(!output.contains("<v Bob>"));
    }

    #[test]
    fn extract_voice_speaker_closed_and_open_forms() {
        let (sp, body) = extract_voice_speaker("<v Alice>Hello</v> world");
        assert_eq!(sp.as_deref(), Some("Alice"));
        assert_eq!(body, "Hello world");
        let (sp2, body2) = extract_voice_speaker("<v Bob>open rest");
        assert_eq!(sp2.as_deref(), Some("Bob"));
        assert_eq!(body2, "open rest");
        let (sp3, body3) = extract_voice_speaker("plain");
        assert_eq!(sp3, None);
        assert_eq!(body3, "plain");
    }

    #[test]
    fn collapse_hallucination_loops_keeps_first_and_marks_lost() {
        let mut segments = vec![segment(0, 1_000, "intro unique")];
        for i in 0..8u64 {
            let start = 60_000 + i * 8_000;
            segments.push(segment(
                start,
                start + 7_000,
                "URL, and tenant ID .",
            ));
        }
        segments.push(segment(200_000, 201_000, "outro unique"));
        let (out, stats) = collapse_hallucination_loops(TimedTranscript::from_segments(segments));
        assert!(stats.had_loops());
        assert!(stats.collapsed_runs >= 1);
        assert!(stats.dropped_segments >= 7);
        let texts: Vec<_> = out.segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts[0], "intro unique");
        assert_eq!(texts[1], "URL, and tenant ID .");
        assert!(texts[2].starts_with("[lost "));
        assert!(texts[2].contains('–'));
        assert!(texts[2].contains("ASR loop collapsed"));
        assert_eq!(*texts.last().unwrap(), "outro unique");
        assert!(!has_hallucination_loops(&out));
    }

    #[test]
    fn collapse_hallucination_loops_ignores_short_runs() {
        // Below the production threshold of 8 identical cues.
        let segments = vec![
            segment(0, 1_000, "same phrase here"),
            segment(1_000, 2_000, "same phrase here"),
            segment(2_000, 3_000, "same phrase here"),
            segment(3_000, 4_000, "same phrase here"),
            segment(4_000, 5_000, "different"),
        ];
        let (out, stats) = collapse_hallucination_loops(TimedTranscript::from_segments(segments));
        assert!(!stats.had_loops());
        assert_eq!(out.segments.len(), 5);
    }

    #[test]
    fn has_hallucination_loops_detects_ngram_across_cue_boundaries() {
        // Partner feedback §7: phrase split across cues, repeated ×8+ — cue-identical
        // check misses this; token-stream n-gram must catch it.
        let phrase = ["the", "ukg", "based", "tenant", "so", "i", "will", "log", "in", "to"];
        let mut segments = Vec::new();
        let mut t = 0u64;
        for _ in 0..46 {
            for chunk in phrase.chunks(3) {
                let text = chunk.join(" ");
                segments.push(segment(t, t + 1_000, &text));
                t += 1_000;
            }
        }
        segments.push(segment(t, t + 1_000, "unique ending words here"));
        let tr = TimedTranscript::from_segments(segments);
        assert!(has_hallucination_loops(&tr));
        let spans = find_loop_spans(&tr);
        assert!(!spans.is_empty());
    }

    #[test]
    fn find_loop_spans_matches_cue_runs() {
        let mut segments = vec![segment(0, 1_000, "intro")];
        for i in 0..8u64 {
            let start = 10_000 + i * 5_000;
            segments.push(segment(start, start + 4_000, "loop phrase"));
        }
        segments.push(segment(60_000, 61_000, "outro"));
        let spans = find_loop_spans(&TimedTranscript::from_segments(segments));
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].from_ms, 10_000);
        assert_eq!(spans[0].to_ms, 10_000 + 7 * 5_000 + 4_000);
    }

    #[test]
    fn merge_overlapping_drops_near_duplicate_keeps_non_dup_overlap_head() {
        let chunks = vec![
            (
                0,
                TimedTranscript {
                    text: "a".into(),
                    segments: vec![
                        segment(0, 1_000, "kept early"),
                        segment(4_000, 4_500, "overlap edge"),
                    ],
                },
            ),
            (
                3_000,
                TimedTranscript {
                    text: "b".into(),
                    segments: vec![
                        // Absolute 3_200 — unique text in overlap; must be kept so
                        // early-dying previous chunks can be repaired.
                        segment(200, 400, "fills hole"),
                        // Absolute start 4_050 near-dup of "overlap edge" at 4_000
                        segment(1_050, 1_400, "Overlap Edge"),
                        segment(2_000, 2_500, "kept later"),
                    ],
                },
            ),
        ];
        let merged = merge_overlapping_chunk_transcripts(chunks, 2_500).unwrap();
        let texts: Vec<_> = merged.segments.iter().map(|s| s.text.as_str()).collect();
        assert!(texts.contains(&"kept early"));
        assert!(texts.contains(&"fills hole"));
        assert!(texts.contains(&"overlap edge"));
        assert!(texts.contains(&"kept later"));
        assert_eq!(
            texts
                .iter()
                .filter(|t| t.eq_ignore_ascii_case("overlap edge"))
                .count(),
            1
        );
        assert_eq!(merged.text, plain_text_from_segments(&merged.segments));
        assert!(!merged.text.contains("a\n\nb"));
    }

    #[test]
    fn merge_overlapping_recovers_early_dying_chunk_tail() {
        // Reproduces the Labor Management meeting failure mode: chunk 0 goes
        // silent ~150s before its 480s window ends; chunk 1 starts 180s earlier
        // and still has speech for that hole.
        let chunks = vec![
            (
                0,
                TimedTranscript {
                    text: "early".into(),
                    segments: vec![
                        segment(0, 2_000, "intro"),
                        segment(328_000, 330_000, "last words of chunk0"),
                    ],
                },
            ),
            (
                300_000,
                TimedTranscript {
                    text: "later".into(),
                    segments: vec![
                        segment(5_000, 8_000, "recovered mid meeting"),
                        segment(40_000, 42_000, "continues after hole"),
                    ],
                },
            ),
        ];
        let merged = merge_overlapping_chunk_transcripts(chunks, 180_000).unwrap();
        let texts: Vec<_> = merged.segments.iter().map(|s| s.text.as_str()).collect();
        assert!(texts.contains(&"intro"));
        assert!(texts.contains(&"last words of chunk0"));
        assert!(texts.contains(&"recovered mid meeting"));
        assert!(texts.contains(&"continues after hole"));
        let recovered = merged
            .segments
            .iter()
            .find(|s| s.text == "recovered mid meeting")
            .expect("hole filler");
        assert_eq!(recovered.start_ms, 305_000);
    }

    #[test]
    fn merge_overlapping_zero_matches_plain_merge() {
        let chunks = vec![
            (
                0,
                TimedTranscript {
                    text: "a".into(),
                    segments: vec![segment(0, 50, "a")],
                },
            ),
            (
                100,
                TimedTranscript {
                    text: "b".into(),
                    segments: vec![segment(0, 50, "b")],
                },
            ),
        ];
        let plain = merge_chunk_transcripts(chunks.clone()).unwrap();
        let overlap0 = merge_overlapping_chunk_transcripts(chunks, 0).unwrap();
        assert_eq!(plain, overlap0);
    }
}
