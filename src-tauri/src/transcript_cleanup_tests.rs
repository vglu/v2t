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
const CLIP_REPLACED_NOTE: &str = "Replaced 00:00:01–00:00:09 (the retry repairs a sure loop). Was: loop phrase loop phrase loop phrase loop phrase loop phrase loop phrase loop phrase loop phrase | Now: recovered speech more speech clip echo [lost 00:00:06–00:00:09 — ASR loop collapsed]";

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
    let (cues, quality) = recover_lost_spans(
        speech_cues(looped().segments),
        MEDIA_END_MS,
        cancel,
        decoder,
        &mut |note| notes.push(note.message()),
    )
    .await?;
    Ok((TimedTranscript::from_segments(render_cues(&cues)), quality))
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

/// Remainder of card 03: a loop that reaches the end of a chunk is a loss up to
/// that end; its marker cue does not vanish with the cut.
#[test]
fn loop_reaching_chunk_end_is_kept_as_lost_up_to_the_end() {
    let cancel = CancellationToken::new();
    let mut segments = vec![seg(0, 1_000, "hello")];
    segments.extend((0..8).map(|i| seg(9_500 + i * 1_000, 10_500 + i * 1_000, "loop phrase")));
    let clean =
        clean_transcript_without_redecode(one_timed_chunk(10_000, segments, &cancel), &mut |_| {})
            .unwrap();
    assert_eq!(
        clean.lost(),
        vec![LostSpan {
            from_ms: 9_500,
            to_ms: 10_000,
            cue_from_ms: 9_999,
            cue_to_ms: 10_000,
            kind: LostKind::Collapsed,
        }]
    );
    assert_eq!(
        clean.render().segments,
        vec![
            seg(0, 1_000, "hello"),
            seg(9_500, 10_000, "loop phrase"),
            seg(9_999, 10_000, &crate::timed_transcript::lost_loop_marker(9_500, 10_000)),
        ]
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
            // Cut to the target since step M4a.
            seg(7_000, 9_000, &crate::timed_transcript::lost_loop_marker(6_000, 9_000)),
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
            CLIP_REPLACED_NOTE,
        ]
    );
}

/// L1: the decoder never writes markers. Speech in the exact marker wording is
/// speech: it is not re-decoded and counts as speech in the report.
#[tokio::test]
async fn speech_that_reads_like_a_marker_is_not_a_target() {
    let cancel = CancellationToken::new();
    let marker_like = crate::timed_transcript::lost_loop_marker(2_000, 6_000);
    let unrecoverable_like = crate::timed_transcript::unrecoverable_loop_marker(7_000, 9_000);
    let segments = vec![
        seg(0, 1_000, "hello"),
        seg(2_000, 6_000, &marker_like),
        seg(7_000, 9_000, &unrecoverable_like),
    ];
    let request = one_timed_chunk(MEDIA_END_MS, segments.clone(), &cancel);
    let mut decoder = FakeRangeDecoder::new(&cancel, Vec::new());
    let mut notes = Vec::new();
    let clean = clean_transcript(request, &mut decoder, &mut |note| notes.push(note.message()))
        .await
        .unwrap();
    assert!(decoder.requests.is_empty());
    assert!(notes.is_empty());
    assert_eq!(clean.render().segments, segments);
    assert_eq!(clean.report().loops, AsrLoopQuality::default());
    assert_eq!(clean.report().cue_quality.cues_with_metrics, 3);
    assert_eq!(clean.report().vad.speech_minutes, 0.117);
}

/// Remainder of card 03 (L4): one loop seen by two overlapping chunks gives one
/// lost span, not two markers.
#[test]
fn same_loop_seen_by_two_chunks_gives_one_lost_span() {
    let cancel = CancellationToken::new();
    let looped = |from_ms: u64| -> Vec<TimedSegment> {
        (0..8)
            .map(|i| seg(from_ms + i * 5_000, from_ms + (i + 1) * 5_000, "phrase again"))
            .collect()
    };
    let mut first = vec![seg(10_000, 14_000, "hello")];
    // Track 265-305 s; this chunk ends at 300 s.
    first.extend(looped(265_000));
    let mut second = looped(10_000);
    second.push(seg(100_000, 104_000, "bye"));
    let chunk = |start_ms: u64, segments: Vec<TimedSegment>| DecodedChunk {
        start_ms,
        duration_ms: 300_000,
        body: ChunkBody::Timed(TimedTranscript::from_segments(segments)),
        samples: Vec::new(),
    };
    let request = CleanupRequest {
        chunks: vec![chunk(0, first), chunk(255_000, second)],
        media_end_ms: 555_000,
        total_ms: 555_000,
        vad_enabled: false,
        vad_model_file: None,
        cancel: &cancel,
    };
    let clean = clean_transcript_without_redecode(request, &mut |_| {}).unwrap();
    assert_eq!(
        clean.lost(),
        vec![LostSpan {
            from_ms: 265_000,
            to_ms: 305_000,
            cue_from_ms: 270_000,
            cue_to_ms: 305_000,
            kind: LostKind::Collapsed,
        }]
    );
    let markers = clean
        .render()
        .segments
        .iter()
        .filter(|s| s.text.starts_with("[lost "))
        .count();
    assert_eq!(markers, 1);
}

/// Remainder of card 03 (L3): a recording under one second is decoded as one
/// piece of one second; a loss in it still ends at the end of the recording.
#[test]
fn single_piece_loss_ends_at_media_end() {
    let cancel = CancellationToken::new();
    let mut request = one_timed_chunk(
        1_000,
        vec![seg(0, 900, "la la la la la la la la la")],
        &cancel,
    );
    request.media_end_ms = 400;
    let clean = clean_transcript_without_redecode(request, &mut |_| {}).unwrap();
    assert_eq!(
        clean.lost(),
        vec![LostSpan {
            from_ms: 0,
            to_ms: 400,
            cue_from_ms: 0,
            cue_to_ms: 400,
            kind: LostKind::Collapsed,
        }]
    );
    assert_eq!(
        clean.render().segments,
        vec![seg(0, 400, &crate::timed_transcript::lost_loop_marker(0, 400))]
    );
}

/// L5/L7: a target whose clip window is 500 ms or less is not re-decoded. It
/// stays a collapsed loss, counts as found and adds no minutes.
#[tokio::test]
async fn target_with_a_tiny_clip_window_is_skipped() {
    let cancel = CancellationToken::new();
    let mut request = one_timed_chunk(
        1_000,
        vec![seg(0, 900, "la la la la la la la la la")],
        &cancel,
    );
    request.media_end_ms = 100;
    let mut decoder = FakeRangeDecoder::new(&cancel, Vec::new());
    let mut notes = Vec::new();
    let clean = clean_transcript(request, &mut decoder, &mut |note| notes.push(note.message()))
        .await
        .unwrap();
    assert!(decoder.requests.is_empty());
    assert_eq!(
        clean.report().loops,
        AsrLoopQuality {
            loop_spans_found: 1,
            ..Default::default()
        }
    );
    assert_eq!(
        clean.lost(),
        // Cut to the end of the recording since step M4c (L3).
        vec![LostSpan {
            from_ms: 0,
            to_ms: 100,
            cue_from_ms: 0,
            cue_to_ms: 100,
            kind: LostKind::Collapsed,
        }]
    );
    assert_eq!(
        notes,
        vec![
            "Collapsed 1 ASR loop(s) (~0.0 min marked lost)",
            "ASR loop recovery: 1 span(s) — re-decoding ±60s clips…",
        ]
    );
}

/// Remainder of card 03: a loss inside an accepted clip stays inside the target
/// it replaces, in its data and in its marker text.
#[tokio::test]
async fn clip_loss_stays_inside_its_target() {
    let cancel = CancellationToken::new();
    let mut clip = vec![seg(1_000, 3_000, "recovered speech")];
    // The clip loop runs from 6 s to 14 s; the target ends at 9 s.
    clip.extend((0..8).map(|i| seg(6_000 + i * 1_000, 7_000 + i * 1_000, "clip echo")));
    let mut decoder = FakeRangeDecoder::new(
        &cancel,
        vec![((0, 1), Answer::Give(RangeDecode::Segments(clip)))],
    );
    let (transcript, _) = recover(&mut decoder, &cancel, &mut Vec::new()).await.unwrap();
    assert_eq!(
        transcript.segments,
        vec![
            seg(0, 1_000, "important introduction"),
            seg(1_000, 3_000, "recovered speech"),
            seg(6_000, 7_000, "clip echo"),
            seg(7_000, 9_000, &crate::timed_transcript::lost_loop_marker(6_000, 9_000)),
            seg(9_000, 10_000, "important conclusion"),
        ]
    );
}

/// L5: a loss the second collapse finds in an accepted clip is kept (cut to the
/// target), not dropped.
#[test]
fn clip_loss_found_by_the_second_collapse_is_kept() {
    let target = LoopSpan {
        from_ms: 10_000,
        to_ms: 30_000,
    };
    // Under eight cues the loop search finds nothing; the collapse still sees
    // one word repeated inside a cue.
    let clip = speech_cues(vec![
        seg(10_000, 15_000, "first answer"),
        seg(15_000, 17_000, "no no no no no no no no no"),
        seg(17_000, 30_000, "second answer"),
    ]);
    let accepted = accept_clip(clip, 0, target, &[]).expect("clip accepted");
    assert_eq!(
        accepted,
        vec![
            Cue::Speech(seg(10_000, 15_000, "first answer")),
            Cue::Lost(LostSpan {
                from_ms: 15_000,
                to_ms: 17_000,
                cue_from_ms: 15_000,
                cue_to_ms: 17_000,
                kind: LostKind::Collapsed,
            }),
            Cue::Speech(seg(17_000, 30_000, "second answer")),
        ]
    );
}

#[test]
fn replace_range_splices_the_replacement_in_cue_order() {
    let cues = speech_cues(vec![
        seg(0, 1_000, "a"),
        seg(10_000, 20_000, "bad1"),
        seg(20_000, 30_000, "bad2"),
        seg(40_000, 41_000, "z"),
    ]);
    let out = replace_range(cues, 10_000, 30_000, speech_cues(vec![seg(12_000, 28_000, "recovered")]));
    let texts: Vec<String> = render_cues(&out).into_iter().map(|s| s.text).collect();
    assert_eq!(texts, vec!["a", "recovered", "z"]);
}

/// Targets come from data, exact to the millisecond: a lost span and a raw loop
/// left in the track, joined when they lie within 1 s.
#[test]
fn recovery_targets_are_lost_spans_and_raw_loops_from_data() {
    let mut cues = vec![
        Cue::Speech(seg(0, 1_000, "hello")),
        Cue::Lost(LostSpan {
            from_ms: 1_250,
            to_ms: 3_750,
            cue_from_ms: 2_000,
            cue_to_ms: 3_750,
            kind: LostKind::Collapsed,
        }),
    ];
    cues.extend(speech_cues(
        (0..8).map(|i| seg(4_500 + i * 500, 5_000 + i * 500, "again")).collect(),
    ));
    cues.push(Cue::Lost(LostSpan::unrecoverable(LoopSpan {
        from_ms: 20_300,
        to_ms: 21_700,
    })));
    assert_eq!(
        recovery_targets(&cues),
        vec![
            LoopSpan {
                from_ms: 1_250,
                to_ms: 8_500,
            },
            LoopSpan {
                from_ms: 20_300,
                to_ms: 21_700,
            },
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
            "Replaced 00:00:01–00:00:09 (the retry repairs a sure loop). Was: loop phrase loop phrase loop phrase loop phrase loop phrase loop phrase loop phrase loop phrase | Now: recovered speech",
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

// Card 145: the cues behind the transcript, for the record store.
#[test]
fn record_cues_are_aligned_with_render_and_keep_lost_spans_as_data() {
    let cancel = CancellationToken::new();
    let lookalike = "[lost 00:00:01–00:00:02 — ASR loop collapsed]";
    let mut segments = vec![seg(0, 1_000, "kept"), seg(1_000, 2_000, lookalike)];
    segments.extend((0..10).map(|i| seg(2_000 + i * 500, 2_500 + i * 500, "again and again")));
    let clean = clean_transcript_without_redecode(
        one_timed_chunk(60_000, segments, &cancel),
        &mut |_| {},
    )
    .unwrap();

    let rendered = clean.render().segments;
    let cues = clean.record_cues().expect("a timed track has cues").cues;
    assert_eq!(cues.len(), rendered.len());
    for (cue, segment) in cues.iter().zip(&rendered) {
        match cue {
            RecordCue::Speech { start_ms, end_ms, text, .. } => {
                assert_eq!((*start_ms, *end_ms, text), (segment.start_ms, segment.end_ms, &segment.text));
            }
            RecordCue::Lost { cue_from_ms, cue_to_ms, unrecoverable, .. } => {
                assert_eq!((*cue_from_ms, *cue_to_ms), (segment.start_ms, segment.end_ms));
                assert!(!unrecoverable);
            }
            RecordCue::Untimed { .. } => panic!("a timed track"),
        }
    }
    assert!(matches!(&cues[1], RecordCue::Speech { text, .. } if text == lookalike));
    assert_eq!(cues.iter().filter(|c| matches!(c, RecordCue::Lost { .. })).count(), 1);
}

#[test]
fn a_text_only_track_has_no_record_cues() {
    let cancel = CancellationToken::new();
    let mut request = one_timed_chunk(1_000, Vec::new(), &cancel);
    request.chunks[0].body = ChunkBody::Plain {
        text: "only text".to_string(),
        shadow: None,
    };
    let clean = clean_transcript_without_redecode(request, &mut |_| {}).unwrap();
    assert!(clean.record_cues().is_none());
}

async fn recover_cues(
    cues: Vec<TimedSegment>,
    script: Vec<((usize, u32), Answer)>,
) -> (Vec<String>, AsrLoopQuality) {
    let cancel = CancellationToken::new();
    let mut decoder = FakeRangeDecoder::new(&cancel, script);
    let (cues, quality) =
        recover_lost_spans(speech_cues(cues), 600_000, &cancel, &mut decoder, &mut |_| {})
            .await
            .expect("recovery");
    (render_cues(&cues).into_iter().map(|c| c.text).collect(), quality)
}

fn sparse_track() -> Vec<TimedSegment> {
    vec![
        seg(0, 5_000, "intro words"),
        seg(100_000, 190_000, "Король....."),
        seg(220_000, 225_000, "outro words"),
    ]
}

#[tokio::test]
async fn a_sparse_cue_is_replaced_by_a_clip_with_more_text() {
    let clip = RangeDecode::Segments(vec![seg(
        60_000,
        100_000,
        "король moves one square in any direction",
    )]);
    let again = RangeDecode::Segments(vec![seg(60_000, 100_000, "король moves one square in any direction")]);
    let script = vec![((0, 1), Answer::Give(clip)), ((0, 2), Answer::Give(again))];
    let (texts, quality) = recover_cues(sparse_track(), script).await;
    assert_eq!(texts[1], "король moves one square in any direction");
    assert_eq!(texts.len(), 3);
    assert!(quality.minutes_recovered > 0.0);
}

#[tokio::test]
async fn an_unrecovered_sparse_cue_stays_as_decoded() {
    // The second clip has no more text than the cue: not a better answer.
    let same = RangeDecode::Segments(vec![seg(60_000, 100_000, "Ага.")]);
    let (texts, quality) = recover_cues(sparse_track(), vec![((0, 2), Answer::Give(same))]).await;
    assert_eq!(texts, ["intro words", "Король.....", "outro words"]);
    assert!(quality.minutes_unrecoverable > 0.0);
}

/// Repeats in a merely suspect span may be real: a chorus sung twice, short
/// answers with pauses. Without a better clip the text stays as decoded.
#[tokio::test]
async fn suspect_repeats_stay_as_decoded_when_no_clip_is_better() {
    let chorus = "We are together and the sun rises over the river";
    let song = vec![
        seg(0, 5_000, "intro words"),
        seg(100_000, 116_000, chorus),
        seg(116_000, 132_000, chorus),
        seg(220_000, 225_000, "outro words"),
    ];
    let confirmed = RangeDecode::Segments(vec![
        seg(60_000, 76_000, chorus),
        seg(76_000, 92_000, chorus),
    ]);
    for script in [Vec::new(), vec![((0, 2), Answer::Give(confirmed))]] {
        let (texts, _) = recover_cues(song.clone(), script).await;
        assert_eq!(texts, ["intro words", chorus, chorus, "outro words"]);
    }
}

/// A clip that says more but not what was there does not take the words away.
#[tokio::test]
async fn a_suspect_cue_whose_words_disappear_is_kept() {
    let track = vec![
        seg(0, 8_000, "Listen to the task carefully."),
        seg(8_000, 20_000, "Children, attention."),
        seg(20_000, 28_000, "Write the answer down."),
    ];
    let clip = RangeDecode::Segments(vec![
        seg(0, 8_000, "Listen to the task carefully."),
        seg(8_000, 20_000, "To be continued in the next broadcast of ours."),
        seg(20_000, 28_000, "Write the answer down."),
    ]);
    let (texts, _) = recover_cues(track.clone(), vec![((0, 1), Answer::Give(clip))]).await;
    assert_eq!(texts, track.iter().map(|c| c.text.clone()).collect::<Vec<_>>());
}

#[tokio::test]
async fn a_sparse_cue_next_to_a_sure_loop_is_not_lost() {
    let mut track = vec![seg(0, 2_000, "We start.")];
    track.extend((0..8u64).map(|i| seg((2 + i) * 1_000, (3 + i) * 1_000, "Wind.")));
    track.push(seg(10_000, 22_000, "Attention, the main question!"));
    track.push(seg(22_000, 30_000, "Who answers first?"));
    let clip = RangeDecode::Segments(vec![
        seg(0, 2_000, "We start."),
        seg(2_000, 10_000, "Well."),
        seg(10_000, 22_000, "Ah."),
        seg(22_000, 30_000, "Who answers first?"),
    ]);
    let again = RangeDecode::Segments(vec![seg(10_000, 22_000, "Er.")]);
    let script = vec![((0, 1), Answer::Give(clip)), ((0, 2), Answer::Give(again))];
    let (texts, _) = recover_cues(track, script).await;
    assert_eq!(
        texts,
        ["We start.", "Well.", "Attention, the main question!", "Who answers first?"]
    );
}

/// A clip cue that belongs to the margin is not brought into the span.
#[tokio::test]
async fn a_margin_cue_of_the_clip_does_not_duplicate_the_neighbour() {
    let track = vec![
        seg(0, 8_000, "Today we talk about fractions."),
        seg(8_000, 22_000, "Music."),
        seg(22_000, 30_000, "So the lesson begins."),
    ];
    let clip = RangeDecode::Segments(vec![
        seg(0, 8_500, "Today we talk about fractions."),
        seg(8_500, 22_000, "Music."),
        seg(22_000, 30_000, "So the lesson begins."),
    ]);
    let (texts, _) = recover_cues(track.clone(), vec![((0, 1), Answer::Give(clip))]).await;
    assert_eq!(texts, track.iter().map(|c| c.text.clone()).collect::<Vec<_>>());
}

/// What a loop repeats is not a previous word to protect.
#[tokio::test]
async fn repeated_junk_gives_way_to_a_clip_with_more_text() {
    let mut track = vec![seg(0, 5_000, "intro words")];
    track.extend((0..5u64).map(|i| seg(100_000 + i * 25_000, 125_000 + i * 25_000, "DimaTorzok")));
    let clip = RangeDecode::Segments(vec![seg(60_000, 180_000, "the lecture about the chess king")]);
    let again = RangeDecode::Segments(vec![seg(60_000, 180_000, "the lecture about the chess king")]);
    let script = vec![((0, 1), Answer::Give(clip)), ((0, 2), Answer::Give(again))];
    let (texts, _) = recover_cues(track, script).await;
    assert_eq!(texts, ["intro words", "the lecture about the chess king"]);
}

/// A word of the loop that a retry hears somewhere else, far from the loop, does
/// not make the loop's cues speech to keep.
#[tokio::test]
async fn a_looped_word_heard_far_away_does_not_hold_the_repair() {
    let mut track = vec![seg(0, 5_000, "intro words"), seg(100_000, 190_000, "Snow.")];
    track.extend((0..3u64).map(|i| seg(200_000 + i * 15_000, 215_000 + i * 15_000, "Horror!")));
    // The clip starts at 40 s: it says "horror" at 110 s, the loop is at 200 s.
    let answer = || {
        Answer::Give(RangeDecode::Segments(vec![
            seg(60_000, 68_000, "snow fell on the emperor and his court"),
            seg(70_000, 72_000, "what a horror"),
            seg(160_000, 190_000, "the court advised to execute the envoy"),
        ]))
    };
    let (texts, _) = recover_cues(track, vec![((0, 1), answer()), ((0, 2), answer())]).await;
    assert!(!texts.iter().any(|t| t == "Horror!"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "the court advised to execute the envoy"), "{texts:?}");
}

/// More letters do not decide: two decodes that disagree replace nothing.
#[tokio::test]
async fn a_suspect_cue_stays_when_the_two_retries_disagree() {
    let one = RangeDecode::Segments(vec![seg(60_000, 100_000, "король moves one square in any direction")]);
    let other = RangeDecode::Segments(vec![seg(60_000, 100_000, "thank you for watching this video")]);
    let script = vec![((0, 1), Answer::Give(one)), ((0, 2), Answer::Give(other))];
    let (texts, _) = recover_cues(sparse_track(), script).await;
    assert_eq!(texts, ["intro words", "Король.....", "outro words"]);
}

/// Words are counted: a line sung twice does not become a line sung once.
#[tokio::test]
async fn a_chorus_sung_twice_does_not_become_one() {
    let chorus = "We are together and the sun rises over the river";
    let song = vec![
        seg(0, 5_000, "intro words"),
        seg(100_000, 116_000, chorus),
        seg(116_000, 132_000, chorus),
        seg(220_000, 225_000, "outro words"),
    ];
    let answer = || {
        Answer::Give(RangeDecode::Segments(vec![
            seg(60_000, 76_000, chorus),
            seg(76_000, 92_000, "and then a brand new line appears"),
        ]))
    };
    let (texts, _) = recover_cues(song, vec![((0, 1), answer()), ((0, 2), answer())]).await;
    assert_eq!(texts.iter().filter(|t| *t == chorus).count(), 2, "{texts:?}");
}

/// A loop that cannot be repaired keeps the first copy of the phrase.
#[tokio::test]
async fn an_unrepaired_loop_keeps_the_first_copy() {
    let (texts, _) = recover_cues(looped().segments, Vec::new()).await;
    assert_eq!(texts[1], "loop phrase");
    assert!(texts[2].starts_with("[unrecoverable 00:00:01–00:00:09"), "{texts:?}");
    assert_eq!(texts.len(), 4);
}

/// The job log says what a repair took away, what it put there and why.
#[tokio::test]
async fn a_replacement_is_logged_with_the_old_and_the_new_text() {
    let cancel = CancellationToken::new();
    let answer = || Answer::Give(RangeDecode::Segments(vec![seg(60_000, 100_000, "король moves one square")]));
    let mut decoder =
        FakeRangeDecoder::new(&cancel, vec![((0, 1), answer()), ((0, 2), answer())]);
    let mut notes = Vec::new();
    recover_lost_spans(
        speech_cues(sparse_track()),
        600_000,
        &cancel,
        &mut decoder,
        &mut |note| notes.push(note.message()),
    )
    .await
    .unwrap();
    let line = notes.iter().find(|n| n.starts_with("Replaced ")).expect("a line");
    assert!(line.contains("Король....."), "{line}");
    assert!(line.contains("король moves one square"), "{line}");
    assert!(line.contains("both retries agree"), "{line}");
}

#[tokio::test]
async fn a_failed_loop_does_not_take_the_thin_cues_after_it() {
    let mut track = looped().segments;
    for (i, text) in ["thin one", "thin two", "thin three"].iter().enumerate() {
        let from = 10_000 + i as u64 * 9_000;
        track.push(seg(from, from + 9_000, text));
    }
    let (texts, _) = recover_cues(track, Vec::new()).await;
    assert!(texts.iter().any(|t| t.starts_with("[unrecoverable ")), "{texts:?}");
    for kept in ["thin one", "thin two", "thin three"] {
        assert!(texts.iter().any(|t| t == kept), "{texts:?}");
    }
}

#[tokio::test]
async fn a_clip_with_one_sparse_cue_still_repairs_a_loop() {
    let clip = RangeDecode::Segments(vec![
        seg(1_000, 3_000, "recovered speech of the lecture"),
        seg(3_000, 4_000, "more recovered words"),
    ]);
    let (texts, _) = recover_cues(looped().segments, vec![((0, 1), Answer::Give(clip))]).await;
    assert!(texts.iter().any(|t| t == "more recovered words"), "{texts:?}");
}

/// The clips of [`recover_cues`] for a target at 100 s start at 40 s.
fn both(segments: Vec<TimedSegment>) -> Vec<((usize, u32), Answer)> {
    [1, 2]
        .into_iter()
        .map(|attempt| {
            ((0, attempt), Answer::Give(RangeDecode::Segments(segments.clone())))
        })
        .collect()
}

/// A real exclamation goes through the whole recovery, whatever the clips say.
#[tokio::test]
async fn an_exclamation_is_not_taken_away() {
    let shout = "Нет, нет, нет, нет, нет, нет, нет, нет!";
    let track = vec![
        seg(0, 5_000, "intro words"),
        seg(100_000, 105_000, shout),
        seg(220_000, 225_000, "outro words"),
    ];
    let other = vec![seg(60_000, 65_000, "Нет, нет! Хватит, уходите отсюда.")];
    for script in [Vec::new(), both(other)] {
        let (texts, _) = recover_cues(track.clone(), script).await;
        assert_eq!(texts, ["intro words", shout, "outro words"]);
    }
}

/// A retry cue that starts well before the span: what it says in the span is
/// told by nothing else.
#[tokio::test]
async fn a_retry_cue_with_its_middle_outside_the_span_is_not_lost() {
    let mut track = sparse_track();
    track.insert(1, seg(92_000, 100_000, "сегодня мы говорим о том как ходят фигуры."));
    let clip = vec![
        seg(46_000, 72_000, "Сегодня мы говорим о том, как ходят фигура. Начнём с доски и пешек."),
        seg(80_000, 100_000, "король ходит на одну клетку"),
    ];
    let (texts, _) = recover_cues(track, both(clip)).await;
    assert_eq!(
        texts,
        [
            "intro words",
            "сегодня мы говорим о том как ходят фигуры.",
            "Начнём с доски и пешек.",
            "король ходит на одну клетку",
            "outro words"
        ]
    );
}

#[tokio::test]
async fn one_long_retry_cue_over_a_short_loop_repairs_it() {
    for text in [
        "recovered speech",
        "Important introduction, recovered speech, important conclusion.",
    ] {
        let clip = RangeDecode::Segments(vec![seg(0, 30_000, text)]);
        let (texts, quality) =
            recover_cues(looped().segments, vec![((0, 1), Answer::Give(clip))]).await;
        assert_eq!(texts.len(), 3, "{texts:?}");
        assert_eq!(texts[1].trim_end_matches(','), "recovered speech");
        assert_eq!(quality.minutes_unrecoverable, 0.0);
    }
}

/// One new word after a loop repairs the place of the word, not the loop.
#[tokio::test]
async fn a_loop_the_retries_do_not_hear_stays_marked() {
    let mut track = looped().segments;
    // Three sentences: the clip replaces a sentence as a whole.
    for (i, text) in ["Thin one.", "Thin two.", "Thin three."].iter().enumerate() {
        let from = 10_000 + i as u64 * 9_000;
        track.push(seg(from, from + 9_000, text));
    }
    let clip = vec![seg(19_000, 28_000, "Thin two indeed.")];
    let (texts, quality) = recover_cues(track, both(clip)).await;
    assert_eq!(texts.iter().filter(|t| *t == "loop phrase").count(), 1, "{texts:?}");
    assert!(texts.iter().any(|t| t.starts_with("[unrecoverable 00:00:01–00:00:09")), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Thin two indeed."), "{texts:?}");
    assert!((quality.minutes_unrecoverable - 8.0 / 60.0).abs() < 1e-9, "{quality:?}");
    assert!((quality.minutes_recovered - 28.0 / 60.0).abs() < 1e-9, "{quality:?}");
}

/// Words said minutes away, or in another order, do not say the cue.
#[tokio::test]
async fn a_cue_is_not_said_by_words_from_elsewhere() {
    let track = vec![
        seg(0, 5_000, "intro words"),
        seg(100_000, 200_000, "Ага."),
        seg(200_000, 300_000, "Ну."),
        seg(300_000, 490_000, "Вот."),
        seg(490_000, 510_000, "Не надо."),
    ];
    let far = vec![seg(60_000, 70_000, "Ага, надо же, не спорь со мной")];
    let (texts, _) = recover_cues(track.clone(), both(far)).await;
    assert!(texts.iter().any(|t| t == "Не надо."), "{texts:?}");
    let swapped = vec![
        seg(60_000, 70_000, "Ага, вот новые слова"),
        seg(450_000, 470_000, "надо, а он не идёт"),
    ];
    let (texts, _) = recover_cues(track, both(swapped)).await;
    assert!(texts.iter().any(|t| t == "Не надо."), "{texts:?}");
}

/// A thin loop stretches one phrase over half a minute. A word that goes on from
/// what the retry said for the cue before is said, however late its cue is.
#[tokio::test]
async fn a_phrase_the_loop_stretched_is_said_by_the_retry() {
    let track = vec![
        seg(0, 5_000, "intro words."),
        seg(100_000, 110_000, "к народному"),
        seg(110_000, 115_000, "такому"),
        seg(115_000, 120_000, "эпосу"),
        seg(120_000, 130_000, "мифологии."),
    ];
    let clip = vec![
        seg(60_000, 63_000, "общество повернулось к народному такому эпосу, понимаете, к мифологии."),
        seg(63_000, 88_000, "Былины начали записывать только в конце века."),
    ];
    let said: Vec<String> = clip.iter().map(|c| c.text.clone()).collect();
    let (texts, _) = recover_cues(track, both(clip)).await;
    assert_eq!(texts[1..], said);
}

/// Two decodes do not cut a phrase at the same instant: both words are said close
/// by, so their order between cues does not hold the repair.
#[tokio::test]
async fn neighbouring_cues_said_the_other_way_round_are_said() {
    let track = vec![
        seg(0, 5_000, "intro words"),
        seg(100_000, 106_000, "Да."),
        seg(106_000, 130_000, "Мастер."),
    ];
    let clip = vec![
        seg(68_000, 70_000, "Мастер с фамилией Рамзан."),
        seg(70_000, 71_000, "Да, конечно."),
    ];
    let (texts, _) = recover_cues(track, both(clip)).await;
    assert_eq!(texts, ["intro words", "Мастер с фамилией Рамзан.", "Да, конечно."]);
}

/// A retry cue that begins with the words of a cue that stays gives only the rest.
#[tokio::test]
async fn a_kept_cue_is_not_said_twice() {
    let track = vec![
        seg(0, 5_000, "intro words"),
        seg(100_000, 110_000, "Дети, садитесь за парты."),
        seg(119_000, 129_000, "На."),
    ];
    let clip = vec![seg(65_000, 85_000, "Дети, садитесь за парту. Открываем тетради, пишем число.")];
    let (texts, _) = recover_cues(track, both(clip)).await;
    assert_eq!(
        texts,
        [
            "intro words",
            "Дети, садитесь за парты.",
            "Открываем тетради, пишем число.",
            "На."
        ]
    );
}

/// Outside a sure loop three equal words are speech like any other.
#[tokio::test]
async fn a_short_exclamation_the_retries_skipped_stays() {
    let track = vec![
        seg(0, 5_000, "intro words"),
        seg(100_000, 110_000, "Нет, нет, нет!"),
        seg(110_000, 190_000, "Король....."),
    ];
    let clip = vec![seg(80_000, 100_000, "король ходит на одну клетку")];
    let (texts, _) = recover_cues(track, both(clip)).await;
    assert_eq!(texts, ["intro words", "Нет, нет, нет!", "король ходит на одну клетку"]);
}

/// A chorus both retries hear as it stands is not a loss.
#[tokio::test]
async fn a_confirmed_chorus_is_not_counted_as_lost() {
    let chorus = "We are together and the sun rises over the river";
    let song = vec![
        seg(0, 5_000, "intro words"),
        seg(100_000, 116_000, chorus),
        seg(116_000, 132_000, chorus),
    ];
    let sung = vec![seg(60_000, 76_000, chorus), seg(76_000, 92_000, chorus)];
    let (texts, quality) = recover_cues(song.clone(), both(sung)).await;
    assert_eq!(texts, ["intro words", chorus, chorus]);
    assert_eq!(quality.loop_spans_found, 1);
    assert_eq!(quality.minutes_unrecoverable, 0.0);
    // Once is not twice: that does not confirm the text.
    let once = vec![seg(60_000, 76_000, chorus)];
    let (_, quality) = recover_cues(song, both(once)).await;
    assert!(quality.minutes_unrecoverable > 0.0);
}

/// The two places of a real lesson where card 221 put retry text inside a kept
/// sentence: whisper stretched one sentence over cues of 8-11 s each. Decoder
/// output as it came (first pass, then both retries).
fn chutye() -> (Vec<TimedSegment>, Vec<((usize, u32), Answer)>) {
    let track = vec![
        seg(66340, 67370, "11 уже точно."),
        seg(67530, 68490, "Во, молодец."),
        seg(68490, 71150, "Чутье тебя не обманывает."),
        seg(74760, 85310, "Необычным"),
        seg(85390, 94710, "способом"),
        seg(94720, 104760, "пытался."),
        seg(110190, 116900, "Чутье."),
        seg(116900, 126190, "Чутье тебя"),
        seg(126190, 127900, "не"),
        seg(128270, 140190, "обманывает."),
        seg(147110, 148250, "101 опять же."),
        seg(148250, 149380, "Опять же 101."),
        seg(149380, 150870, "Только теперь нужно"),
    ];
    let first = vec![
        seg(51250, 51870, "точно."),
        seg(51870, 52980, "Во, молодец."),
        seg(52980, 55140, "Чутье тебя не обманывает."),
        seg(55140, 59490, "Я сначала таким способом пытался, но что-то он долгий"),
        seg(63210, 63880, "очень-то."),
        seg(63890, 65190, "Ну, если ты..."),
        seg(65350, 66021, "Понятно."),
        seg(66020, 70990, "Если ты слышал про такую историю, что в свое время учитель"),
        seg(72510, 77560, "одного выдающегося в будущем математика ученика, так вот этот"),
        seg(77560, 78120, "учитель"),
        seg(78940, 81620, "решил заняться своими делами на уроке."),
        seg(81620, 82190, "И детям на"),
        seg(83450, 87580, "математике, чтобы они не бездельничали, поставил им задачу"),
        seg(87670, 90180, "сосчитать все числа от одного до ста."),
        seg(90180, 94360, "И тут прошло немного времени, учитель не смог позаниматься"),
        seg(95890, 96970, "своими делами."),
        seg(96970, 99230, "И один ученик сказал, вот такое-то"),
        seg(100770, 101720, "количество."),
        seg(101720, 105960, "Не поверил, говорит, подожди, как ты посчитал так быстро?"),
        seg(106050, 107380, "А он говорит, я..."),
        seg(107380, 107780, "Можно"),
        seg(108390, 110980, "делать по сто, чтобы было там."),
        seg(110980, 115970, "Сразу собрать сколько по 100, а потом взять уже"),
        seg(117010, 118000, "50 и все."),
        seg(118000, 120030, "Это кончается так."),
        seg(120030, 121750, "Ну вот ты понимаешь"),
        seg(122760, 124870, "же, он сложил 1 и 100."),
        seg(124920, 126340, "Получилось?"),
        seg(126340, 127080, "101."),
        seg(127080, 128050, "Он сложил"),
        seg(130530, 132710, "2 и 99 и получилось?"),
        seg(132740, 134320, "101 опять же."),
        seg(134330, 135920, "Опять же 101."),
    ];
    let second = vec![
        seg(49230, 52920, "Так сколько же пакетов получится?"),
        seg(52920, 55260, "Больше 11 уже точно."),
        seg(55270, 56710, "Во, молодец."),
        seg(56710, 60000, "Чутье тебя не обманывает."),
        seg(60000, 64330, "способом пытался, но что-то он долгий очень там."),
        seg(64330, 65770, "Ну, если ты..."),
        seg(65770, 66990, "Ну, понятно."),
        seg(66990, 71760, "Если ты слышал про такую историю, что в свое время учитель"),
        seg(72070, 77690, "одного выдающегося в будущем математика ученика, так вот этот"),
        seg(77690, 81980, "учитель решил заняться своими делами на уроке."),
        seg(81980, 87370, "И детям на математике, чтобы они не бездельничали, поставил"),
        seg(87370, 91700, "им задачу сосчитать все числа от 1 до 100."),
        seg(91700, 94330, "И тут прошло немного времени."),
        seg(94330, 98310, "Учитель не смог позаниматься своими делами."),
        seg(98310, 102460, "И один ученик сказал, вот такое-то количество."),
        seg(102460, 104360, "Не поверил, говорит."),
        seg(104360, 107600, "Подожди, как ты посчитал так быстро?"),
        seg(107600, 109310, "А он говорит, я..."),
        seg(109310, 112640, "Можно делать по 100, чтобы было там."),
        seg(112640, 117700, "Сразу собрать сколько по 100, а потом взять уже 50 и все."),
        seg(117700, 120000, "Это окончаться так."),
        seg(120000, 126070, "Ну вот, ты понимаешь же, он сложил 1 и 100."),
        seg(126070, 127990, "Получилось?"),
        seg(128500, 128980, "101."),
        seg(129000, 131490, "Он сложил 2 и 99."),
        seg(131490, 133580, "И получилось?"),
        seg(133580, 135750, "101 опять же."),
    ];
    (track, retries(first, second))
}

fn masha() -> (Vec<TimedSegment>, Vec<((usize, u32), Answer)>) {
    let track = vec![
        seg(137860, 138630, "Продолжаем."),
        seg(139120, 141940, "Мы с Денисом Евгеньевичем подновлением в себя."),
        seg(141940, 144020, "Маша, город Владимир."),
        seg(144020, 152010, "Там очень много"),
        seg(152050, 160070, "исторических,"),
        seg(160070, 168440, "математических"),
        seg(168900, 174020, "загадок."),
        seg(179500, 180370, "Можно найти."),
        seg(180370, 181380, "Их можно найти."),
        seg(181380, 182370, "Если ты поищешь,"),
        seg(182920, 185530, "обязательно что-нибудь интересное найдешь."),
    ];
    let first = vec![
        seg(52770, 54330, "Каникулы с пользой."),
        seg(54330, 55160, "Продолжаем."),
        seg(55160, 58070, "Мы с Денисом Евгеньевичем подновлением в себя."),
        seg(58070, 60260, "Маша, город Владимир у нас на связи."),
        seg(60260, 60800, "А, Маша."),
        seg(60800, 61920, "Маша, прекрасно."),
        seg(61920, 62830, "Маша, привет."),
        seg(62830, 64480, "Здравствуйте."),
        seg(65240, 67120, "Здравствуй, друг дорогой."),
        seg(67120, 69720, "Скажи нам, товарищ, сколько тебе лет?"),
        seg(69720, 70280, "Десять."),
        seg(70350, 71400, "Молодец, пять."),
        seg(71400, 71960, "Садись,"),
        seg(72820, 75380, "Денис Евгеньевич, отдавайте книжку."),
        seg(75430, 76100, "Не-не-не."),
        seg(76100, 77660, "Все правильно сказал?"),
        seg(77660, 78970, "Маша, здравствуй."),
        seg(78980, 79820, "Ну, хорошо."),
        seg(81090, 81770, "Здрасте."),
        seg(81770, 85960, "Маша, какой прекрасный город у тебя, в котором ты живешь."),
        seg(85960, 87180, "Тебе он нравится?"),
        seg(87240, 87480, "Да."),
        seg(87480, 87860, "Город"),
        seg(90110, 90800, "Владимир."),
        seg(90800, 95120, "Там очень много исторических, математических загадок можно"),
        seg(95120, 95640, "найти."),
        seg(95640, 100000, "Если ты поищешь, обязательно что-нибудь интересное найдешь."),
        seg(100120, 101790, "У нас для тебя задачка."),
    ];
    let second = vec![
        seg(53940, 54750, "Продолжаем."),
        seg(54750, 57740, "Мы с Денисом Евгеньевичем подновлением в себя."),
        seg(57740, 59970, "Маши, город Владимир."),
        seg(60000, 61700, "Маша, прекрасно."),
        seg(61700, 63010, "Маша, привет."),
        seg(63070, 64560, "Здравствуйте."),
        seg(64560, 67140, "Здравствуй, друг дорогой."),
        seg(67140, 70710, "Скажи нам, товарищ, сколько тебе лет?"),
        seg(70710, 71530, "Десять."),
        seg(71530, 73010, "Молодец, пять."),
        seg(73010, 77350, "Садись, Денис Евгеньевич, отдавайте книжку."),
        seg(77350, 78230, "Не-не-не."),
        seg(78290, 80010, "Маша, здравствуй."),
        seg(80160, 81230, "Ну, хорошо."),
        seg(81230, 82160, "Здрасте."),
        seg(82160, 87490, "Маша, какой прекрасный город у тебя, в котором ты живешь."),
        seg(87490, 89200, "Тебе он нравится?"),
        seg(89230, 89970, "Да."),
        seg(90320, 91160, "город Владимир."),
        seg(91170, 95390, "Там очень много исторических, математических загадок можно"),
        seg(95390, 95920, "найти."),
        seg(95920, 100200, "Если ты поищешь, обязательно что-нибудь интересное найдешь."),
        seg(100200, 101770, "У нас для тебя задачка."),
    ];
    (track, retries(first, second))
}

fn retries(first: Vec<TimedSegment>, second: Vec<TimedSegment>) -> Vec<((usize, u32), Answer)> {
    vec![
        ((0, 1), Answer::Give(RangeDecode::Segments(first))),
        ((0, 2), Answer::Give(RangeDecode::Segments(second))),
    ]
}

/// The retry says the kept sentence after everything it heard: its order decides,
/// not the stretched times.
#[tokio::test]
async fn a_stretched_sentence_goes_where_the_retry_says_it() {
    let (track, script) = masha();
    let (texts, _) = recover_cues(track, script).await;
    let text = texts.join(" ");
    let city = text.find("Маша, какой прекрасный город у тебя, в котором ты живешь.");
    let kept = text.find("Там очень много исторических, математических загадок. Можно найти.");
    assert!(city.is_some() && city < kept, "{text}");
    assert!(text.contains("Скажи нам, товарищ, сколько тебе лет? Десять."), "{text}");
    // The span ends inside "Город Владимир.": half a sentence does not go in.
    assert!(text.contains("Тебе он нравится? Да. Там очень много"), "{text}");
    assert_eq!(text.matches("математических").count(), 1, "{text}");
    assert_eq!(text.matches("Там очень много").count(), 1, "{text}");
}

/// No retry says the kept sentences near their place. What was heard at the time
/// of a sentence stays out; a whole sentence heard in the pause goes in.
#[tokio::test]
async fn a_stretched_sentence_the_retries_do_not_say_is_not_split() {
    let (track, script) = chutye();
    let mut expected: Vec<String> = track.iter().map(|cue| cue.text.clone()).collect();
    let pause = expected.iter().position(|text| text == "Чутье.").expect("the cue");
    expected.insert(pause, "И тут прошло немного времени.".into());
    let (texts, _) = recover_cues(track, script).await;
    assert_eq!(texts, expected);
}

/// The sentences of `track` (each a list of lines) that are still whole have to
/// stand in the text in one piece, and no word may go missing or be said twice.
fn assert_not_scrambled(name: &str, sentences: &[&[&str]], new: &[&str], texts: &[String]) {
    let text = texts.join(" ");
    let mut from = 0;
    for sentence in sentences {
        let whole = sentence.join(" ");
        let at = text[from..].find(&whole);
        assert!(at.is_some(), "{name}: \"{whole}\" is split, lost or moved: {texts:?}");
        // "Ну." may be said again elsewhere; a phrase is not.
        if whole.split_whitespace().count() > 2 {
            assert_eq!(text.matches(&whole).count(), 1, "{name}: {texts:?}");
        }
        from += at.unwrap_or_default() + whole.len();
    }
    let mut last = 0;
    for said in new {
        assert!(text.matches(said).count() <= 1, "{name}: {texts:?}");
        if let Some(at) = text.find(said) {
            assert!(at >= last, "{name}: the retry said \"{said}\" later: {texts:?}");
            last = at;
        }
    }
}

/// Whatever the retries say and whenever they say it, a kept sentence stays whole.
#[tokio::test]
async fn a_kept_sentence_is_never_split() {
    let shapes: &[(&str, &[&[&str]])] = &[
        ("one sentence", &[&["В старом", "городе", "много", "тайн."]]),
        ("two sentences", &[&["В старом", "городе"], &["Много", "разных", "тайн."]]),
        ("ends with dots", &[&["В старом", "городе...", "много", "тайн."]]),
        ("no full stops", &[&["в старом", "городе", "много", "тайн"]]),
        ("short lines", &[&["Ну."], &["В старом", "городе", "тайны."], &["Вот."]]),
    ];
    let new = [
        "Ребята открыли тетради.",
        "Учитель пишет условие,",
        "а класс считает.",
        "Кто решил первым?",
    ];
    let mut added = 0;
    for (name, sentences) in shapes {
        // What the retries say of the kept text: nothing, all of it, a part.
        for own in [None, Some(sentences.concat().join(" ")), Some(sentences[0][0].to_string())] {
            for own_at in 0..=new.len() {
                for shift in (0..=44_000).step_by(1_500) {
                    let mut track = vec![seg(90_000, 95_000, "Мы начинаем урок.")];
                    let mut at = 100_000;
                    for line in sentences.concat() {
                        track.push(seg(at, at + 9_000, line));
                        at += 9_000;
                    }
                    track.push(seg(at + 4_000, at + 6_000, "Урок закончен."));
                    let mut lines: Vec<&str> = new.to_vec();
                    if let Some(own) = &own {
                        lines.insert(own_at, own);
                    }
                    let clip: Vec<TimedSegment> = lines
                        .iter()
                        .enumerate()
                        .map(|(i, line)| {
                            let from = 50_000 + shift + i as u64 * 3_000;
                            seg(from, from + 3_000, line)
                        })
                        .collect();
                    let (texts, _) = recover_cues(track, both(clip)).await;
                    let case = format!("{name}, own {own:?} at {own_at}, shift {shift}");
                    let mut all: Vec<&[&str]> = vec![&["Мы начинаем урок."]];
                    all.extend(sentences.iter());
                    all.push(&["Урок закончен."]);
                    assert_not_scrambled(&case, &all, &new, &texts);
                    added += texts.iter().filter(|text| new.contains(&text.as_str())).count();
                }
            }
        }
    }
    assert!(added > 1_000, "the shapes have to bring new text: {added}");
}

/// A sentence that begins before the span or ends after it is kept whole too.
#[tokio::test]
async fn a_sentence_over_the_edge_of_the_span_is_not_split() {
    let new = ["Ребята открыли тетради.", "Кто решил первым?"];
    for shift in (0..=50_000).step_by(1_000) {
        for (from, to) in [(60_000 + shift, 63_000 + shift), (58_000 + shift, 59_000 + shift)] {
            let track = vec![
                seg(95_000, 100_000, "Сегодня мы пойдём с вами в наш старый"),
                seg(100_000, 111_000, "добрый"),
                seg(111_000, 122_000, "музей."),
                seg(122_000, 133_000, "Там"),
                seg(133_000, 144_000, "есть"),
                seg(144_000, 146_000, "настоящая старинная карета и много картин."),
            ];
            let clip = vec![seg(from, to, new[0]), seg(to, to + 2_000, new[1])];
            let (texts, _) = recover_cues(track, both(clip)).await;
            let kept: &[&[&str]] = &[
                &["Сегодня мы пойдём с вами в наш старый", "добрый", "музей."],
                &["Там", "есть", "настоящая старинная карета и много картин."],
            ];
            assert_not_scrambled(&format!("shift {shift}"), kept, &new, &texts);
        }
    }
}

/// A retry that says the end of such a sentence only after new words does not
/// replace that end: the new words would stand inside the sentence.
#[tokio::test]
async fn new_words_do_not_go_between_the_parts_of_a_sentence_over_the_edge() {
    let track = vec![
        seg(95_000, 100_000, "Сегодня мы пойдём с вами в наш старый"),
        seg(100_000, 112_000, "музей."),
        seg(130_000, 132_000, "Вот и всё на сегодня, друзья."),
    ];
    let clip = vec![
        seg(60_000, 64_000, "Ребята открыли тетради."),
        seg(64_000, 68_000, "Вот и музей."),
    ];
    let (texts, _) = recover_cues(track, both(clip)).await;
    assert!(texts.join(" ").contains("в наш старый музей."), "{texts:?}");

    let track = vec![
        seg(80_000, 82_000, "Мы начинаем урок, друзья."),
        seg(100_000, 112_000, "Музей"),
        seg(112_000, 116_000, "нашего города открыт для всех школьников."),
    ];
    let clip = vec![
        seg(60_000, 64_000, "Музей открыт."),
        seg(64_000, 68_000, "Ребята открыли тетради."),
    ];
    let (texts, _) = recover_cues(track, both(clip)).await;
    assert!(texts.join(" ").contains("Музей нашего города открыт"), "{texts:?}");
}

/// Said twice, a sentence does not tell where the words between belong.
#[tokio::test]
async fn a_sentence_the_retry_says_twice_names_no_place() {
    let track = vec![
        seg(80_000, 82_000, "Мы начинаем урок, друзья."),
        seg(100_000, 112_000, "В старом"),
        seg(112_000, 124_000, "городе тайны."),
        seg(140_000, 142_000, "Вот и всё на сегодня, друзья."),
    ];
    let clip = vec![
        seg(54_000, 58_000, "В старом городе тайны."),
        seg(70_000, 74_000, "Ребята открыли тетради."),
        seg(85_000, 89_000, "В старом городе тайны."),
    ];
    let before: Vec<String> = track.iter().map(|cue| cue.text.clone()).collect();
    let (texts, _) = recover_cues(track, both(clip)).await;
    assert_eq!(texts, before);
}

/// A sentence of the retry is not cut in two by a kept one either.
#[tokio::test]
async fn a_retry_sentence_around_a_kept_one_stays_out() {
    let track = vec![
        seg(80_000, 82_000, "Мы начинаем урок, друзья."),
        seg(100_000, 110_000, "Ну что ж."),
        seg(116_000, 126_000, "В старом городе."),
        seg(132_000, 142_000, "Вот так."),
    ];
    let whole = vec![
        seg(71_000, 75_000, "Учитель пишет условие."),
        seg(87_000, 91_000, "А класс считает."),
    ];
    let (texts, _) = recover_cues(track.clone(), both(whole)).await;
    assert_eq!(
        texts[1..],
        [
            "Ну что ж.",
            "Учитель пишет условие.",
            "В старом городе.",
            "А класс считает.",
            "Вот так."
        ]
    );
    let cut = vec![
        seg(71_000, 75_000, "Учитель пишет условие,"),
        seg(87_000, 91_000, "а класс считает."),
    ];
    let before: Vec<String> = track.iter().map(|cue| cue.text.clone()).collect();
    let (texts, _) = recover_cues(track, both(cut)).await;
    assert_eq!(texts, before);
}
