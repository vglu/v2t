//! TASK-ASR-L7 acceptance checks (loop corpus, determinism, RTF budget, ±2 s round-trip).
//!
//! These are pure unit/integration checks over synthetic fixtures — no invented speech,
//! no full-file re-decode "on luck". Card 14: the loop checks go through the
//! transcript cleanup interface with a scripted range decoder, not through
//! numbers the test sets itself. Decoder determinism (same parameters, same
//! words) cannot be checked without whisper; it is a live check (docs/TASKS.md, L7).

#[cfg(test)]
mod tests {
    use crate::timed_transcript::{
        extract_voice_speaker, format_webvtt, has_hallucination_loops, lost_loop_marker, normalize_cue_text,
        parse_timestamp, plain_text_from_segments_with_stamps, transcript_content_hash,
        AsrLoopQuality, TimedSegment, TimedTranscript, ASR_RETRY_RTF_BUDGET,
        ASR_ROUND_TRIP_TOLERANCE_MS, HALLUCINATION_LOOP_MIN_RUN, LOOP_RETRY_MARGIN_MS,
        LOOP_SPAN_MAX_RETRIES, TXT_PARAGRAPH_STAMP_MS,
    };
    use crate::transcript_cleanup::{
        clean_transcript, clean_transcript_without_redecode, ChunkBody, CleanTranscript,
        CleanupRequest, ClipRequest, DecodedChunk, RangeAbort, RangeDecode, RangeDecoder,
    };
    use tokio_util::sync::CancellationToken;

    fn seg(start_ms: u64, end_ms: u64, text: &str) -> TimedSegment {
        TimedSegment {
            start_ms,
            end_ms,
            text: text.to_string(),
            speaker: None,
        }
    }

    /// Production-shaped loop: 8+ identical cues in the middle of a session.
    fn loop_corpus_identical_cues() -> TimedTranscript {
        let mut segments = vec![seg(0, 2_000, "good morning everyone welcome to training")];
        for i in 0..(HALLUCINATION_LOOP_MIN_RUN as u64) {
            let start = 300_000 + i * 5_000;
            segments.push(seg(start, start + 4_500, "URL, and tenant ID ."));
        }
        segments.push(seg(400_000, 402_000, "and now we continue with the next topic"));
        TimedTranscript::from_segments(segments)
    }

    /// Partner §7 shape: phrase split across cues, repeated as a token-stream loop.
    fn loop_corpus_ngram_across_cues() -> TimedTranscript {
        let phrase = [
            "the", "ukg", "based", "tenant", "so", "i", "will", "log", "in", "to",
        ];
        let mut segments = Vec::new();
        let mut t = 60_000u64;
        for _ in 0..40 {
            for chunk in phrase.chunks(3) {
                segments.push(seg(t, t + 900, &chunk.join(" ")));
                t += 900;
            }
        }
        segments.insert(0, seg(0, 1_500, "session intro unique words"));
        segments.push(seg(t, t + 1_500, "session outro unique words"));
        TimedTranscript::from_segments(segments)
    }

    fn one_chunk(transcript: TimedTranscript, duration_ms: u64) -> DecodedChunk {
        DecodedChunk {
            start_ms: 0,
            duration_ms,
            body: ChunkBody::Timed(transcript),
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

    /// Answers by `(span index, attempt)`; anything not scripted fails.
    /// Records every clip window asked for.
    struct ScriptedDecoder {
        script: Vec<((usize, u32), Vec<TimedSegment>)>,
        requests: Vec<ClipRequest>,
    }

    impl ScriptedDecoder {
        fn new(script: Vec<((usize, u32), Vec<TimedSegment>)>) -> Self {
            Self {
                script,
                requests: Vec::new(),
            }
        }

        fn window_ms(&self) -> u64 {
            self.requests.iter().map(|r| r.to_ms - r.from_ms).sum()
        }
    }

    impl RangeDecoder for ScriptedDecoder {
        async fn decode_range(&mut self, clip: ClipRequest) -> Result<RangeDecode, RangeAbort> {
            self.requests.push(clip);
            Ok(self
                .script
                .iter()
                .find(|(key, _)| *key == (clip.span_index, clip.attempt))
                .map(|(_, segments)| RangeDecode::Segments(segments.clone()))
                .unwrap_or(RangeDecode::Failed))
        }
    }

    async fn cleaned(
        chunks: Vec<DecodedChunk>,
        media_end_ms: u64,
        decoder: &mut ScriptedDecoder,
    ) -> CleanTranscript {
        let cancel = CancellationToken::new();
        clean_transcript(request(chunks, media_end_ms, &cancel), decoder, &mut |_| {})
            .await
            .expect("cleanup")
    }

    #[test]
    fn acceptance_loop_corpus_collapse_leaves_zero_loops() {
        for (name, raw) in [
            ("identical_cues", loop_corpus_identical_cues()),
            ("ngram_across_cues", loop_corpus_ngram_across_cues()),
        ] {
            assert!(
                has_hallucination_loops(&raw),
                "{name}: fixture must contain a detectable loop"
            );
            let cancel = CancellationToken::new();
            let clean = clean_transcript_without_redecode(
                request(vec![one_chunk(raw.clone(), 600_000)], 600_000, &cancel),
                &mut |_| {},
            )
            .expect("cleanup");
            let out = clean.render();
            assert!(
                !has_hallucination_loops(&out),
                "{name}: final transcript must have zero loops"
            );
            assert!(
                !clean.lost().is_empty(),
                "{name}: must mark lost, not drop silently"
            );
            // No invented speech: every speech cue of the output is an input cue.
            for s in &out.segments {
                assert!(
                    s.text.starts_with("[lost ") || raw.segments.contains(s),
                    "{name}: invented cue {s:?}"
                );
            }
        }
    }

    /// Two targets: the first clip is accepted, the second span stays a loop.
    /// Minutes come from the windows actually re-decoded, once per target.
    #[tokio::test]
    async fn acceptance_loop_quality_reports_retried_and_unrecoverable_minutes() {
        let mut segments = vec![seg(0, 2_000, "intro")];
        segments.extend((0..8).map(|i| seg(200_000 + i * 5_000, 205_000 + i * 5_000, "first loop")));
        segments.push(seg(300_000, 302_000, "middle"));
        segments.extend((0..8).map(|i| seg(500_000 + i * 4_000, 504_000 + i * 4_000, "second loop")));
        segments.push(seg(560_000, 562_000, "outro"));
        // Recording end as the re-decode sees it: 9 min 50 s.
        let media_end_ms = 590_000;
        let mut decoder = ScriptedDecoder::new(vec![(
            (0, 1),
            vec![seg(60_000, 100_000, "the first part recovered")],
        )]);
        let clean = cleaned(
            vec![one_chunk(TimedTranscript::from_segments(segments), 600_000)],
            media_end_ms,
            &mut decoder,
        )
        .await;

        // Windows: 140-300 s (160 s) and 440-590 s (150 s, cut at the end).
        assert_eq!(decoder.requests.len(), 1 + LOOP_SPAN_MAX_RETRIES as usize);
        assert_eq!(
            clean.report().loops,
            AsrLoopQuality {
                loop_spans_found: 2,
                minutes_retried: 160_000.0 / 60_000.0 + 150_000.0 / 60_000.0,
                minutes_unrecoverable: 32_000.0 / 60_000.0,
                minutes_recovered: 40_000.0 / 60_000.0,
            }
        );
    }

    /// L6: two runs, and a run with the chunks handed over in another order,
    /// give the same transcript and report.
    #[tokio::test]
    async fn cleanup_is_deterministic() {
        let chunks = || {
            let mut second = vec![seg(5_000, 9_000, "second chunk starts")];
            second.extend((0..8).map(|i| seg(60_000 + i * 5_000, 65_000 + i * 5_000, "loop phrase")));
            vec![
                one_chunk(loop_corpus_identical_cues(), 450_000),
                DecodedChunk {
                    start_ms: 405_000,
                    duration_ms: 300_000,
                    body: ChunkBody::Timed(TimedTranscript::from_segments(second)),
                    samples: Vec::new(),
                },
            ]
        };
        let script = || {
            vec![
                ((0, 1), vec![seg(60_000, 110_000, "first span recovered")]),
                ((1, 2), vec![seg(60_000, 100_000, "second span recovered")]),
            ]
        };
        let mut runs = Vec::new();
        for reversed in [false, false, true] {
            let mut input = chunks();
            if reversed {
                input.reverse();
            }
            let mut decoder = ScriptedDecoder::new(script());
            let clean = cleaned(input, 705_000, &mut decoder).await;
            runs.push((clean.render(), clean.report().clone(), decoder.requests));
        }
        assert_eq!(runs[0], runs[1]);
        assert_eq!(runs[0], runs[2]);
        let text = &runs[0].0.text;
        assert_eq!(transcript_content_hash(text), transcript_content_hash(&runs[2].0.text));
    }

    /// About 4% of a two-hour file in loops: the re-decoded windows stay under
    /// 10% of the file when the first attempt is accepted, and at most double
    /// that when it takes both attempts.
    #[tokio::test]
    async fn acceptance_retry_rtf_budget_under_ten_percent_for_four_percent_loops() {
        let media_ms = 120 * 60_000; // 2 hours
        let loop_ms = (media_ms as f64 * 0.04) as u64; // 4%
        let track = || {
            let mut segments = vec![seg(0, 1_000, "intro")];
            let cue = 5_000u64;
            let n = (loop_ms / cue).max(HALLUCINATION_LOOP_MIN_RUN as u64);
            for i in 0..n {
                let start = 600_000 + i * cue;
                segments.push(seg(start, start + cue - 200, "loop phrase repeated"));
            }
            segments.push(seg(media_ms - 2_000, media_ms - 1_000, "outro"));
            vec![one_chunk(TimedTranscript::from_segments(segments), media_ms)]
        };
        let good = vec![seg(60_000, 300_000, "the real talk")];

        let mut first_ok = ScriptedDecoder::new(vec![((0, 1), good.clone())]);
        cleaned(track(), media_ms, &mut first_ok).await;
        let fraction_first_ok = first_ok.window_ms() as f64 / media_ms as f64;
        assert!(
            fraction_first_ok < ASR_RETRY_RTF_BUDGET,
            "first-attempt recovery wall {fraction_first_ok} must be < {ASR_RETRY_RTF_BUDGET}"
        );

        let mut second_ok = ScriptedDecoder::new(vec![((0, LOOP_SPAN_MAX_RETRIES), good)]);
        cleaned(track(), media_ms, &mut second_ok).await;
        let fraction_worst = second_ok.window_ms() as f64 / media_ms as f64;
        assert!(fraction_worst <= fraction_first_ok * f64::from(LOOP_SPAN_MAX_RETRIES) + 1e-9);
        assert!(fraction_worst < 0.25, "worst-case must stay bounded, got {fraction_worst}");
        assert_eq!(
            first_ok.requests[0].to_ms - first_ok.requests[0].from_ms,
            second_ok.requests[0].to_ms - second_ok.requests[0].from_ms
        );
        assert!(first_ok.requests[0].from_ms + LOOP_RETRY_MARGIN_MS == 600_000);
    }

    /// The first cue (or run of up to six cues) whose text holds `needle`
    /// (case-insensitive, whitespace-normalized).
    fn locate_sentence_in_segments(segments: &[TimedSegment], needle: &str) -> Option<(u64, u64)> {
        let needle_norm = normalize_cue_text(needle);
        if needle_norm.is_empty() {
            return None;
        }
        let body = |s: &TimedSegment| normalize_cue_text(&extract_voice_speaker(&s.text).1);
        for seg in segments {
            let body_norm = body(seg);
            if body_norm.contains(&needle_norm) || needle_norm.contains(&body_norm) {
                return Some((seg.start_ms, seg.end_ms));
            }
        }
        for window in 2..=segments.len().min(6) {
            for start in 0..=segments.len().saturating_sub(window) {
                let slice = &segments[start..start + window];
                let joined = slice
                    .iter()
                    .map(body)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                if joined.contains(&needle_norm) {
                    return Some((slice[0].start_ms, slice[window - 1].end_ms));
                }
            }
        }
        None
    }

    #[test]
    fn acceptance_round_trip_sentence_to_vtt_within_two_seconds() {
        let segments = vec![
            seg(0, 3_000, "hello everyone"),
            seg(63_000, 68_000, "<v Ann>please open the timesheet calculations screen"),
            seg(120_000, 125_000, "and then click recalculate"),
        ];
        let vtt = format_webvtt(&segments).unwrap();
        assert!(vtt.starts_with("WEBVTT"));

        let needle = "timesheet calculations";
        let (start_ms, _end_ms) =
            locate_sentence_in_segments(&segments, needle).expect("sentence must locate in cues");
        // Ground truth: the sentence lives at 63s.
        let expected = 63_000u64;
        let delta = start_ms.abs_diff(expected);
        assert!(
            delta <= ASR_ROUND_TRIP_TOLERANCE_MS,
            "round-trip delta {delta} ms exceeds ±{} ms",
            ASR_ROUND_TRIP_TOLERANCE_MS
        );

        // Stamp in derived .txt must parse back to the same bucket (± interval, but cue time is exact).
        let txt = plain_text_from_segments_with_stamps(&segments, TXT_PARAGRAPH_STAMP_MS);
        assert!(txt.contains("timesheet calculations"));
        let stamp_line = txt
            .lines()
            .find(|l| l.contains("timesheet calculations"))
            .unwrap();
        let stamp = stamp_line
            .trim_start_matches('[')
            .split(']')
            .next()
            .unwrap();
        // Stamped as HH:MM:SS (whole seconds) — parse via WebVTT-style with .000
        let stamped_ms = parse_timestamp(&format!("{stamp}.000")).unwrap();
        assert!(stamped_ms.abs_diff(expected) <= TXT_PARAGRAPH_STAMP_MS);
    }

    /// The marker the transcript shows for a loss names its times.
    #[test]
    fn acceptance_lost_marker_is_honest_not_silent() {
        let from_ms = 81 * 60_000;
        let step = 97_500;
        let segments: Vec<TimedSegment> = (0..8)
            .map(|i| seg(from_ms + i * step, from_ms + (i + 1) * step, "silence filler"))
            .collect();
        let cancel = CancellationToken::new();
        let clean = clean_transcript_without_redecode(
            request(vec![one_chunk(TimedTranscript::from_segments(segments), 100 * 60_000)], 100 * 60_000, &cancel),
            &mut |_| {},
        )
        .expect("cleanup");
        let marker = lost_loop_marker(81 * 60_000, 94 * 60_000);
        assert!(marker.contains("01:21:00"));
        assert!(marker.contains("01:34:00"));
        assert!(marker.contains('–'));
        assert!(clean.render().segments.iter().any(|s| s.text == marker));
    }
}
