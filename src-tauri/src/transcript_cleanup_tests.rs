//! Range re-decode policy through the [`RangeDecoder`] seam, with a scripted fake.

use super::*;

enum Answer {
    Give(RangeDecode),
    Abort(RangeAbort),
    /// The job is stopped while this clip decodes; the clip still comes back.
    StopThenGive(RangeDecode),
}

struct FakeRangeDecoder<'a> {
    script: Vec<((usize, u32), Answer)>,
    requests: Vec<ClipRequest>,
    cancel: &'a CancellationToken,
}

impl<'a> FakeRangeDecoder<'a> {
    fn new(cancel: &'a CancellationToken, script: Vec<((usize, u32), Answer)>) -> Self {
        Self {
            script,
            requests: Vec::new(),
            cancel,
        }
    }
}

impl RangeDecoder for FakeRangeDecoder<'_> {
    async fn decode_range(&mut self, clip: ClipRequest) -> Result<RangeDecode, RangeAbort> {
        self.requests.push(clip);
        let key = (clip.span_index, clip.attempt);
        let Some(index) = self.script.iter().position(|(k, _)| *k == key) else {
            return Ok(RangeDecode::Failed);
        };
        match self.script.remove(index).1 {
            Answer::Give(answer) => Ok(answer),
            Answer::Abort(abort) => Err(abort),
            Answer::StopThenGive(answer) => {
                self.cancel.cancel();
                Ok(answer)
            }
        }
    }
}

fn seg(start_ms: u64, end_ms: u64, text: &str) -> TimedSegment {
    TimedSegment {
        start_ms,
        end_ms,
        text: text.to_string(),
        speaker: None,
    }
}

/// Intro, eight identical cues at 1–9 s, conclusion; the recording is 10 s.
fn looped() -> TimedTranscript {
    let mut segments = vec![seg(0, 1_000, "important introduction")];
    for i in 0..8 {
        segments.push(seg(1_000 + i * 1_000, 2_000 + i * 1_000, "loop phrase"));
    }
    segments.push(seg(9_000, 10_000, "important conclusion"));
    TimedTranscript::from_segments(segments)
}

const MEDIA_END_MS: u64 = 10_000;

fn good_clip() -> RangeDecode {
    RangeDecode::Segments(vec![seg(1_000, 9_000, "recovered speech")])
}

async fn recover(
    decoder: &mut FakeRangeDecoder<'_>,
    cancel: &CancellationToken,
    notes: &mut Vec<String>,
) -> Result<(TimedTranscript, AsrLoopQuality), CleanupError> {
    recover_lost_spans(looped(), MEDIA_END_MS, cancel, decoder, &mut |note| {
        notes.push(note.message())
    })
    .await
}

fn request(attempt: u32) -> ClipRequest {
    ClipRequest {
        from_ms: 0,
        to_ms: MEDIA_END_MS,
        span_index: 0,
        attempt,
    }
}

fn one_timed_chunk<'a>(
    duration_ms: u64,
    segments: Vec<TimedSegment>,
    cancel: &'a CancellationToken,
) -> CleanupRequest<'a> {
    CleanupRequest {
        chunks: vec![DecodedChunk {
            start_ms: 0,
            duration_ms,
            body: ChunkBody::Timed(TimedTranscript::from_segments(segments)),
            samples: Vec::new(),
        }],
        media_end_ms: duration_ms,
        total_ms: duration_ms,
        vad_enabled: false,
        vad_model_file: None,
        cancel,
    }
}

#[test]
fn chunk_cues_are_cut_to_the_chunk_length() {
    let cancel = CancellationToken::new();
    let request = one_timed_chunk(
        1_500,
        vec![
            seg(0, 1_000, "kept"),
            seg(1_000, 30_000, "clipped"),
            seg(30_000, 60_000, "dropped"),
        ],
        &cancel,
    );
    let clean = clean_transcript_without_redecode(request, &mut |_| {}).unwrap();
    let transcript = clean.render();
    assert_eq!(transcript.text, "kept clipped");
    assert_eq!(
        transcript.segments,
        vec![seg(0, 1_000, "kept"), seg(1_000, 1_500, "clipped")]
    );
}

#[test]
fn constrain_error_keeps_its_text() {
    let cancel = CancellationToken::new();
    let request = one_timed_chunk(
        10_000,
        vec![seg(0, 1_000, "hello"), seg(1_000, 2_000, "  ")],
        &cancel,
    );
    let error = clean_transcript_without_redecode(request, &mut |_| {}).unwrap_err();
    assert_eq!(
        error,
        CleanupError::Invalid(
            "Local Whisper WebVTT export failed: Invalid timed segment 1: text must not be empty"
                .into()
        )
    );
}

#[test]
fn raw_chunk_loop_is_collapsed_by_the_module() {
    let cancel = CancellationToken::new();
    let request = one_timed_chunk(MEDIA_END_MS, looped().segments, &cancel);
    let mut notes = Vec::new();
    let clean =
        clean_transcript_without_redecode(request, &mut |note| notes.push(note.message())).unwrap();
    assert_eq!(notes, vec!["Collapsed 1 ASR loop(s) (~0.1 min marked lost)"]);
    assert_eq!(
        clean.render().segments,
        vec![
            seg(0, 1_000, "important introduction"),
            seg(1_000, 2_000, "loop phrase"),
            seg(2_000, 9_000, &crate::timed_transcript::lost_loop_marker(1_000, 9_000)),
            seg(9_000, 10_000, "important conclusion"),
        ]
    );
}

/// The clip comes back raw. Its loop is collapsed over the whole clip before the
/// clip is cut to its target: cut first, only three copies would be left and the
/// loop would pass as speech.
#[tokio::test]
async fn clip_is_collapsed_whole_before_it_is_cut_to_its_target() {
    let cancel = CancellationToken::new();
    let mut clip = vec![
        seg(1_000, 2_000, "recovered speech"),
        seg(2_000, 3_000, "more speech"),
    ];
    for i in 0..8 {
        clip.push(seg(6_000 + i * 1_000, 7_000 + i * 1_000, "clip echo"));
    }
    let mut decoder = FakeRangeDecoder::new(
        &cancel,
        vec![((0, 1), Answer::Give(RangeDecode::Segments(clip)))],
    );
    let mut notes = Vec::new();
    let (transcript, quality) = recover(&mut decoder, &cancel, &mut notes).await.unwrap();

    assert_eq!(decoder.requests, vec![request(1)]);
    assert_eq!(
        transcript.segments,
        vec![
            seg(0, 1_000, "important introduction"),
            seg(1_000, 2_000, "recovered speech"),
            seg(2_000, 3_000, "more speech"),
            seg(6_000, 7_000, "clip echo"),
            seg(7_000, 9_000, &crate::timed_transcript::lost_loop_marker(6_000, 14_000)),
            seg(9_000, 10_000, "important conclusion"),
        ]
    );
    assert_eq!(quality.minutes_recovered, 8_000.0 / 60_000.0);
    assert_eq!(
        notes,
        vec![
            "ASR loop recovery: 1 span(s) — re-decoding ±60s clips…",
            "Span 1 retry 1/2: 00:00:01–00:00:09 (±margin)",
            "Collapsed 1 ASR loop(s) (~0.1 min marked lost)",
        ]
    );
}

#[tokio::test]
async fn fatal_clip_error_stops_the_job() {
    let cancel = CancellationToken::new();
    let mut decoder = FakeRangeDecoder::new(
        &cancel,
        vec![(
            (0, 1),
            Answer::Abort(RangeAbort::Fatal("ffmpeg could not start".into())),
        )],
    );
    let result = recover(&mut decoder, &cancel, &mut Vec::new()).await;
    assert_eq!(
        result.unwrap_err(),
        CleanupError::Fatal("ffmpeg could not start".into())
    );
    assert_eq!(decoder.requests, vec![request(1)]);
}

#[tokio::test]
async fn failed_attempt_moves_to_the_next() {
    let cancel = CancellationToken::new();
    let mut decoder = FakeRangeDecoder::new(
        &cancel,
        vec![
            ((0, 1), Answer::Give(RangeDecode::Failed)),
            ((0, 2), Answer::Give(good_clip())),
        ],
    );
    let mut notes = Vec::new();
    let (transcript, quality) = recover(&mut decoder, &cancel, &mut notes).await.unwrap();

    assert_eq!(decoder.requests, vec![request(1), request(2)]);
    assert_eq!(
        transcript.segments,
        vec![
            seg(0, 1_000, "important introduction"),
            seg(1_000, 9_000, "recovered speech"),
            seg(9_000, 10_000, "important conclusion"),
        ]
    );
    assert_eq!(
        quality,
        AsrLoopQuality {
            loop_spans_found: 1,
            minutes_retried: 10_000.0 / 60_000.0,
            minutes_unrecoverable: 0.0,
            minutes_recovered: 8_000.0 / 60_000.0,
        }
    );
    assert_eq!(
        notes,
        vec![
            "ASR loop recovery: 1 span(s) — re-decoding ±60s clips…",
            "Span 1 retry 1/2: 00:00:01–00:00:09 (±margin)",
            "Span 1 retry 2/2: 00:00:01–00:00:09 (±margin)",
        ]
    );
}

#[tokio::test]
async fn cancel_after_a_good_clip_does_not_apply_it() {
    let cancel = CancellationToken::new();
    let mut decoder = FakeRangeDecoder::new(
        &cancel,
        vec![((0, 1), Answer::StopThenGive(good_clip()))],
    );
    let result = recover(&mut decoder, &cancel, &mut Vec::new()).await;
    assert_eq!(result.unwrap_err(), CleanupError::Cancelled);
    assert_eq!(decoder.requests, vec![request(1)]);
}

#[tokio::test]
async fn card57_last_clip_decode_cancel_is_not_unrecoverable() {
    let cancel = CancellationToken::new();
    let mut decoder = FakeRangeDecoder::new(
        &cancel,
        vec![
            ((0, 1), Answer::Give(RangeDecode::Failed)),
            (
                (0, LOOP_SPAN_MAX_RETRIES),
                Answer::Abort(RangeAbort::Cancelled),
            ),
        ],
    );
    let result = recover(&mut decoder, &cancel, &mut Vec::new()).await;
    assert_eq!(decoder.requests.len(), LOOP_SPAN_MAX_RETRIES as usize);
    assert_eq!(result.unwrap_err(), CleanupError::Cancelled);
    assert_eq!(
        CleanupError::Cancelled.into_message(),
        JOB_CANCELLED_MSG.to_string()
    );
}
