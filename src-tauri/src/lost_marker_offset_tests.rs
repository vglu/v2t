//! Regression tests for B6: a `[lost …]` / `[unrecoverable …]` marker that is
//! moved from a chunk (or retry clip) onto the track timeline must keep pointing
//! at the same audio, both in its cue times and in the times written in its text.

use crate::timed_transcript::{
    clip_segments_to_range, collapse_hallucination_loops, collect_loop_recovery_targets,
    lost_loop_marker, merge_overlapping_chunk_transcripts, plain_text_from_segments,
    read_timed_checkpoint, replace_time_range, secs_to_ms, shift_segments_by_ms,
    unrecoverable_loop_marker, unrecoverable_span_segments, write_timed_checkpoint, LoopSpan,
    TimedSegment, TimedTranscript, CHUNK_OVERLAP_SECS,
};
use crate::transcribe::CHUNK_SECS;
use std::path::PathBuf;

const LOOP_PHRASE: &str = "thank you for watching";

fn segment(start_ms: u64, end_ms: u64, text: &str) -> TimedSegment {
    TimedSegment {
        start_ms,
        end_ms,
        text: text.to_string(),
        speaker: None,
    }
}

fn chunk_len_ms() -> u64 {
    secs_to_ms(CHUNK_SECS)
}

fn second_chunk_start_ms() -> u64 {
    secs_to_ms(CHUNK_SECS - CHUNK_OVERLAP_SECS)
}

/// Eight identical five-second cues starting at `from_ms`.
fn loop_cues(from_ms: u64) -> Vec<TimedSegment> {
    (0..8u64)
        .map(|i| {
            let start = from_ms + i * 5_000;
            segment(start, start + 5_000, LOOP_PHRASE)
        })
        .collect()
}

/// Mirrors the private `whisper_local::constrain_whisper_transcript_to_duration`
/// (without its error checks): drop cues past the chunk, clamp cue ends, leave
/// cue texts alone.
fn constrain(mut transcript: TimedTranscript, duration_ms: u64) -> TimedTranscript {
    let original_count = transcript.segments.len();
    transcript.segments.retain_mut(|s| {
        if s.start_ms >= duration_ms {
            return false;
        }
        s.end_ms = s.end_ms.min(duration_ms);
        s.end_ms > s.start_ms
    });
    if transcript.segments.len() != original_count {
        transcript.text = plain_text_from_segments(&transcript.segments);
    }
    transcript
}

fn checkpoint_path(label: &str) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock must be after Unix epoch")
        .as_nanos();
    std::env::temp_dir().join(format!(
        "v2t-lost-marker-{}-{nonce}-{label}.json",
        std::process::id()
    ))
}

/// Per-chunk part of the app chain: collapse, constrain, checkpoint write/read,
/// constrain again (the resume path).
fn through_chunk(raw: Vec<TimedSegment>, chunk_start_ms: u64, label: &str) -> (u64, TimedTranscript) {
    let (collapsed, _) = collapse_hallucination_loops(TimedTranscript::from_segments(raw));
    let piece = constrain(collapsed, chunk_len_ms());
    let path = checkpoint_path(label);
    write_timed_checkpoint(&path, &piece, chunk_start_ms).expect("write checkpoint");
    let (stored_start, saved) = read_timed_checkpoint(&path)
        .expect("read checkpoint")
        .expect("checkpoint must be usable");
    std::fs::remove_file(&path).expect("remove checkpoint");
    (stored_start, constrain(saved, chunk_len_ms()))
}

/// Whole-file part of the app chain: merge, then the second collapse.
fn merge_and_collapse(chunks: Vec<(u64, TimedTranscript)>) -> TimedTranscript {
    let merged = merge_overlapping_chunk_transcripts(chunks, secs_to_ms(CHUNK_OVERLAP_SECS))
        .expect("merge chunks");
    collapse_hallucination_loops(merged).0
}

fn early_speech() -> Vec<TimedSegment> {
    vec![
        segment(10_000, 14_000, "welcome to the meeting"),
        segment(102_000, 106_000, "the budget was approved"),
        segment(120_000, 124_000, "next item is hiring"),
        segment(200_000, 204_000, "any other questions"),
    ]
}

fn marker_texts(transcript: &TimedTranscript) -> Vec<&str> {
    transcript
        .segments
        .iter()
        .map(|s| s.text.as_str())
        .filter(|t| t.starts_with("[lost ") || t.starts_with("[unrecoverable "))
        .collect()
}

#[test]
fn loop_in_second_chunk_is_targeted_and_published_on_the_track_timeline() {
    let offset = second_chunk_start_ms();
    let mut late = vec![segment(60_000, 64_000, "second part begins")];
    late.extend(loop_cues(100_000));
    late.push(segment(200_000, 204_000, "second part ends"));

    let transcript = merge_and_collapse(vec![
        through_chunk(early_speech(), 0, "late-c0"),
        through_chunk(late, offset, "late-c1"),
    ]);

    let (from, to) = (offset + 100_000, offset + 140_000);
    let targets = collect_loop_recovery_targets(&transcript);
    assert_eq!(targets, vec![LoopSpan { from_ms: from, to_ms: to }]);
    assert_eq!(marker_texts(&transcript), vec![lost_loop_marker(from, to)]);

    // Splicing the targets, as recovery does, must leave the early speech alone.
    let mut spliced = transcript;
    for span in targets {
        spliced = replace_time_range(
            spliced,
            span.from_ms,
            span.to_ms,
            unrecoverable_span_segments(span.from_ms, span.to_ms),
        );
    }
    for early in early_speech() {
        assert!(spliced.segments.contains(&early), "lost early cue: {early:?}");
    }
}

#[test]
fn third_chunk_marker_is_shifted_by_its_own_offset_and_keeps_speaker() {
    let offset = 2 * second_chunk_start_ms();
    let mut raw = loop_cues(100_000);
    for cue in &mut raw {
        cue.speaker = Some("Person 1".to_string());
    }
    let transcript = merge_and_collapse(vec![
        through_chunk(early_speech(), 0, "third-c0"),
        through_chunk(raw, offset, "third-c2"),
    ]);

    let (from, to) = (offset + 100_000, offset + 140_000);
    assert_eq!(marker_texts(&transcript), vec![lost_loop_marker(from, to)]);
    assert_eq!(
        collect_loop_recovery_targets(&transcript),
        vec![LoopSpan { from_ms: from, to_ms: to }]
    );
    assert!(transcript
        .segments
        .iter()
        .any(|s| s.text == LOOP_PHRASE && s.speaker.as_deref() == Some("Person 1")));
}

#[test]
fn marker_cut_by_chunk_duration_does_not_reach_past_the_chunk() {
    let offset = second_chunk_start_ms();
    // The loop runs 20 s past the end of the chunk audio.
    let raw = loop_cues(chunk_len_ms() - 20_000);
    let transcript = merge_and_collapse(vec![
        through_chunk(early_speech(), 0, "cut-c0"),
        through_chunk(raw, offset, "cut-c1"),
    ]);

    let (from, to) = (offset + chunk_len_ms() - 20_000, offset + chunk_len_ms());
    assert_eq!(marker_texts(&transcript), vec![lost_loop_marker(from, to)]);
    assert_eq!(
        collect_loop_recovery_targets(&transcript),
        vec![LoopSpan { from_ms: from, to_ms: to }]
    );
}

#[test]
fn checkpoint_written_by_an_older_build_resumes_on_the_track_timeline() {
    let offset = second_chunk_start_ms();
    // Literal on-disk shape: chunk-relative cue times and marker text.
    let path = checkpoint_path("legacy");
    let json = format!(
        concat!(
            r#"{{"text":"x","segments":["#,
            r#"{{"startMs":100000,"endMs":105000,"text":"thank you for watching"}},"#,
            r#"{{"startMs":105000,"endMs":140000,"text":"[lost 00:01:40–00:02:20 — ASR loop collapsed]"}}"#,
            r#"],"chunk_start_ms":{}}}"#
        ),
        offset
    );
    std::fs::write(&path, json).expect("write legacy checkpoint");
    let (stored_start, saved) = read_timed_checkpoint(&path)
        .expect("read checkpoint")
        .expect("legacy checkpoint must be usable");
    std::fs::remove_file(&path).expect("remove checkpoint");

    let transcript = merge_and_collapse(vec![
        through_chunk(early_speech(), 0, "legacy-c0"),
        (stored_start, constrain(saved, chunk_len_ms())),
    ]);

    let (from, to) = (offset + 100_000, offset + 140_000);
    assert_eq!(marker_texts(&transcript), vec![lost_loop_marker(from, to)]);
    assert_eq!(
        collect_loop_recovery_targets(&transcript),
        vec![LoopSpan { from_ms: from, to_ms: to }]
    );
}

#[test]
fn unrecoverable_marker_is_shifted_and_keeps_its_wording() {
    let offset = second_chunk_start_ms();
    let transcript = merge_and_collapse(vec![(
        offset,
        TimedTranscript::from_segments(unrecoverable_span_segments(10_000, 50_000)),
    )]);

    assert_eq!(
        marker_texts(&transcript),
        vec![unrecoverable_loop_marker(offset + 10_000, offset + 50_000)]
    );
}

#[test]
fn marker_from_a_retry_clip_is_published_on_the_track_timeline() {
    let clip_from = 600_000;
    // A short loop inside an otherwise good retry clip.
    let mut raw = vec![segment(60_000, 64_000, "recovered speech")];
    raw.extend(loop_cues(70_000));
    raw.push(segment(200_000, 204_000, "more recovered speech"));
    let (piece, _) = collapse_hallucination_loops(TimedTranscript::from_segments(raw));

    let shifted = shift_segments_by_ms(piece.segments, clip_from);
    let clipped = TimedTranscript::from_segments(clip_segments_to_range(
        shifted,
        clip_from + 60_000,
        clip_from + 204_000,
    ));

    assert_eq!(
        marker_texts(&clipped),
        vec![lost_loop_marker(clip_from + 70_000, clip_from + 110_000)]
    );
}

#[test]
fn first_chunk_and_ordinary_cues_are_unchanged() {
    let mut first = early_speech();
    first.extend(loop_cues(220_000));
    let (collapsed, _) = collapse_hallucination_loops(TimedTranscript::from_segments(first));
    let alone = merge_and_collapse(vec![(0, collapsed.clone())]);
    assert_eq!(alone, collapsed);

    // Speech that only resembles a marker is not one the app wrote.
    let offset = second_chunk_start_ms();
    let speech = [
        "we lost 00:00:10–00:00:20 of the tape",
        "[lost 00:00:10–00:00:20 — my own note]",
        "[lost — ASR loop collapsed, 7 duplicate lines removed]",
    ];
    let raw = speech
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let start = 10_000 * (i as u64 + 1);
            segment(start, start + 2_000, text)
        })
        .collect();
    let merged = merge_and_collapse(vec![(offset, TimedTranscript::from_segments(raw))]);
    let texts: Vec<&str> = merged.segments.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(texts, speech);
}
