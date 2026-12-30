//! Regression tests for B6, through `transcript_cleanup`: a lost span from a
//! chunk (or a re-decode clip) must sit on the track timeline, both as data and
//! in the marker the transcript shows.
//!
//! Card 14 rewrote these tests: lost spans are data now, so they are checked
//! through `lost()` and `render()` of the cleanup module, with a scripted range
//! decoder instead of ffmpeg and whisper-cli.

use crate::timed_transcript::{
    collapse_hallucination_loops, lost_loop_marker, secs_to_ms, unrecoverable_loop_marker,
    AsrLoopQuality, TimedSegment, TimedTranscript, CHUNK_OVERLAP_SECS, LOOP_SPAN_MAX_RETRIES,
};
use crate::transcribe::CHUNK_SECS;
use crate::transcript_cleanup::{
    clean_transcript, clean_transcript_without_redecode, ChunkBody, CleanTranscript,
    CleanupRequest, ClipRequest, DecodedChunk, LostKind, LostSpan, RangeAbort, RangeDecode,
    RangeDecoder,
};
use tokio_util::sync::CancellationToken;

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

fn early_speech() -> Vec<TimedSegment> {
    vec![
        segment(10_000, 14_000, "welcome to the meeting"),
        segment(102_000, 106_000, "the budget was approved"),
        segment(120_000, 124_000, "next item is hiring"),
        segment(200_000, 204_000, "any other questions"),
    ]
}

/// A raw WebVTT chunk of the usual length.
fn chunk(start_ms: u64, segments: Vec<TimedSegment>) -> DecodedChunk {
    DecodedChunk {
        start_ms,
        duration_ms: chunk_len_ms(),
        body: ChunkBody::Timed(TimedTranscript::from_segments(segments)),
        samples: Vec::new(),
    }
}

fn request(
    chunks: Vec<DecodedChunk>,
    media_end_ms: u64,
    cancel: &CancellationToken,
) -> CleanupRequest<'_> {
    CleanupRequest {
        chunks,
        media_end_ms,
        total_ms: media_end_ms,
        vad_enabled: false,
        vad_model_file: None,
        cancel,
    }
}

/// Answers every clip with the same result and records the windows asked for.
struct ScriptedDecoder {
    answer: RangeDecode,
    requests: Vec<ClipRequest>,
}

impl ScriptedDecoder {
    fn new(answer: RangeDecode) -> Self {
        Self {
            answer,
            requests: Vec::new(),
        }
    }
}

impl RangeDecoder for ScriptedDecoder {
    async fn decode_range(&mut self, clip: ClipRequest) -> Result<RangeDecode, RangeAbort> {
        self.requests.push(clip);
        Ok(self.answer.clone())
    }
}

fn without_redecode(chunks: Vec<DecodedChunk>, media_end_ms: u64) -> CleanTranscript {
    let cancel = CancellationToken::new();
    clean_transcript_without_redecode(request(chunks, media_end_ms, &cancel), &mut |_| {})
        .expect("cleanup")
}

async fn with_redecode(
    chunks: Vec<DecodedChunk>,
    media_end_ms: u64,
    decoder: &mut ScriptedDecoder,
) -> CleanTranscript {
    let cancel = CancellationToken::new();
    clean_transcript(request(chunks, media_end_ms, &cancel), decoder, &mut |_| {})
        .await
        .expect("cleanup")
}

fn texts(transcript: &TimedTranscript) -> Vec<&str> {
    transcript.segments.iter().map(|s| s.text.as_str()).collect()
}

fn collapsed(from_ms: u64, to_ms: u64, cue_from_ms: u64, cue_to_ms: u64) -> LostSpan {
    LostSpan {
        from_ms,
        to_ms,
        cue_from_ms,
        cue_to_ms,
        kind: LostKind::Collapsed,
    }
}

#[tokio::test]
async fn late_loop_is_lost_and_redecoded_on_the_track_timeline() {
    let offset = second_chunk_start_ms();
    let mut late = vec![segment(60_000, 64_000, "second part begins")];
    late.extend(loop_cues(100_000));
    late.push(segment(200_000, 204_000, "second part ends"));
    let chunks = || vec![chunk(0, early_speech()), chunk(offset, late.clone())];
    let media_end_ms = offset + chunk_len_ms();

    let (from, to) = (offset + 100_000, offset + 140_000);
    let found = without_redecode(chunks(), media_end_ms);
    assert_eq!(found.lost(), vec![collapsed(from, to, from + 5_000, to)]);
    assert!(texts(&found.render()).contains(&lost_loop_marker(from, to).as_str()));

    let mut decoder = ScriptedDecoder::new(RangeDecode::Failed);
    let clean = with_redecode(chunks(), media_end_ms, &mut decoder).await;
    let window = ClipRequest {
        from_ms: from - 60_000,
        to_ms: to + 60_000,
        span_index: 0,
        attempt: 1,
    };
    assert_eq!(
        decoder.requests,
        vec![window, ClipRequest { attempt: 2, ..window }]
    );
    let rendered = clean.render();
    for early in early_speech() {
        assert!(rendered.segments.contains(&early), "lost early cue: {early:?}");
    }
}

#[test]
fn third_chunk_loss_uses_its_own_offset_and_keeps_speaker() {
    let offset = 2 * second_chunk_start_ms();
    let mut raw = loop_cues(100_000);
    for cue in &mut raw {
        cue.speaker = Some("Person 1".to_string());
    }
    let clean = without_redecode(
        vec![chunk(0, early_speech()), chunk(offset, raw)],
        offset + chunk_len_ms(),
    );

    let (from, to) = (offset + 100_000, offset + 140_000);
    assert_eq!(clean.lost(), vec![collapsed(from, to, from + 5_000, to)]);
    let rendered = clean.render();
    assert!(texts(&rendered).contains(&lost_loop_marker(from, to).as_str()));
    assert!(rendered
        .segments
        .iter()
        .any(|s| s.text == LOOP_PHRASE && s.speaker.as_deref() == Some("Person 1")));
}

#[test]
fn loss_cut_by_chunk_duration_does_not_reach_past_the_chunk() {
    let offset = second_chunk_start_ms();
    // The loop runs 20 s past the end of the chunk audio.
    let raw = loop_cues(chunk_len_ms() - 20_000);
    let clean = without_redecode(
        vec![chunk(0, early_speech()), chunk(offset, raw)],
        offset + chunk_len_ms(),
    );

    let (from, to) = (offset + chunk_len_ms() - 20_000, offset + chunk_len_ms());
    assert_eq!(clean.lost(), vec![collapsed(from, to, from + 5_000, to)]);
    assert!(texts(&clean.render()).contains(&lost_loop_marker(from, to).as_str()));
}

#[tokio::test]
async fn failed_redecode_gives_unrecoverable_on_the_track_timeline() {
    let offset = second_chunk_start_ms();
    let mut decoder = ScriptedDecoder::new(RangeDecode::Failed);
    let clean = with_redecode(
        vec![chunk(0, early_speech()), chunk(offset, loop_cues(10_000))],
        offset + chunk_len_ms(),
        &mut decoder,
    )
    .await;

    let (from, to) = (offset + 10_000, offset + 50_000);
    assert_eq!(decoder.requests.len(), LOOP_SPAN_MAX_RETRIES as usize);
    assert_eq!(
        clean.lost(),
        vec![LostSpan {
            from_ms: from,
            to_ms: to,
            // The first copy of the phrase stays in front of the mark.
            cue_from_ms: from + 5_000,
            cue_to_ms: to,
            kind: LostKind::Unrecoverable,
        }]
    );
    let rendered = clean.render();
    assert!(rendered
        .segments
        .contains(&segment(from + 5_000, to, &unrecoverable_loop_marker(from, to))));
    assert_eq!(
        rendered.segments.iter().filter(|s| s.text == LOOP_PHRASE).count(),
        1
    );
}

#[tokio::test]
async fn loss_inside_an_accepted_clip_is_on_the_track_timeline() {
    // A loop at 660–804 s: the clip window starts at 600 s.
    let clip_from = 600_000;
    let mut track = vec![segment(10_000, 14_000, "intro")];
    track.extend((0..8u64).map(|i| {
        let start = 660_000 + i * 18_000;
        segment(start, start + 18_000, "on and on")
    }));
    // A short loop inside an otherwise good clip (clip-relative times).
    let mut clip = vec![segment(60_000, 64_000, "recovered speech")];
    clip.extend(loop_cues(70_000));
    clip.push(segment(200_000, 204_000, "more recovered speech"));

    let mut decoder = ScriptedDecoder::new(RangeDecode::Segments(clip));
    let clean = with_redecode(
        vec![DecodedChunk {
            start_ms: 0,
            duration_ms: 1_000_000,
            body: ChunkBody::Timed(TimedTranscript::from_segments(track)),
            samples: Vec::new(),
        }],
        1_000_000,
        &mut decoder,
    )
    .await;

    assert_eq!(decoder.requests[0].from_ms, clip_from);
    assert_eq!(
        clean.report().loops,
        AsrLoopQuality {
            loop_spans_found: 1,
            minutes_retried: 264_000.0 / 60_000.0,
            minutes_unrecoverable: 0.0,
            minutes_recovered: 144_000.0 / 60_000.0,
        }
    );
    // The clip loop lies inside the target, so its times are kept as they are.
    let (from, to) = (clip_from + 70_000, clip_from + 110_000);
    assert_eq!(clean.lost(), vec![collapsed(from, to, from + 5_000, to)]);
    assert_eq!(
        texts(&clean.render()),
        vec![
            "intro",
            "recovered speech",
            LOOP_PHRASE,
            &lost_loop_marker(from, to),
            "more recovered speech",
        ]
    );
}

/// Table 4 case with the clip loop running past the target: the marker cue is
/// cut to the target and, since step M4a, so are the times in its text.
#[tokio::test]
async fn loss_of_a_clip_loop_past_the_target_is_cut_to_it() {
    let clip_from = 600_000;
    let mut track = vec![segment(10_000, 14_000, "intro")];
    track.extend((0..8u64).map(|i| {
        let start = 660_000 + i * 18_000;
        segment(start, start + 18_000, "on and on")
    }));
    // The target is 660-804 s; the clip loop runs 790-830 s.
    let mut clip = vec![segment(60_000, 64_000, "recovered speech")];
    clip.extend(loop_cues(190_000));

    let mut decoder = ScriptedDecoder::new(RangeDecode::Segments(clip));
    let clean = with_redecode(
        vec![DecodedChunk {
            start_ms: 0,
            duration_ms: 1_000_000,
            body: ChunkBody::Timed(TimedTranscript::from_segments(track)),
            samples: Vec::new(),
        }],
        1_000_000,
        &mut decoder,
    )
    .await;

    let (from, to) = (clip_from + 190_000, 804_000);
    assert_eq!(clean.lost(), vec![collapsed(from, to, from + 5_000, to)]);
    let rendered = clean.render();
    assert_eq!(
        rendered.segments.last(),
        Some(&segment(from + 5_000, to, &lost_loop_marker(from, to)))
    );
}

#[tokio::test]
async fn first_chunk_and_speech_that_looks_like_a_marker_are_unchanged() {
    let mut first = early_speech();
    first.extend(loop_cues(220_000));
    let alone = without_redecode(vec![chunk(0, first.clone())], chunk_len_ms());
    let (expected, _) = collapse_hallucination_loops(TimedTranscript::from_segments(first));
    assert_eq!(alone.render(), expected);

    // The decoder never writes markers: speech that reads like one, even in the
    // exact wording, is speech. It is not re-decoded.
    let offset = second_chunk_start_ms();
    let exact = lost_loop_marker(10_000, 20_000);
    let speech = [
        "we lost 00:00:10–00:00:20 of the tape",
        "[lost 00:00:10–00:00:20 — my own note]",
        "[lost — ASR loop collapsed, 7 duplicate lines removed]",
        exact.as_str(),
    ];
    let raw: Vec<TimedSegment> = speech
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let start = 10_000 * (i as u64 + 1);
            segment(start, start + 2_000, text)
        })
        .collect();
    let mut decoder = ScriptedDecoder::new(RangeDecode::Failed);
    let clean = with_redecode(
        vec![chunk(0, Vec::new()), chunk(offset, raw)],
        offset + chunk_len_ms(),
        &mut decoder,
    )
    .await;
    assert!(decoder.requests.is_empty());
    assert!(clean.lost().is_empty());
    assert_eq!(texts(&clean.render()), speech);
}
