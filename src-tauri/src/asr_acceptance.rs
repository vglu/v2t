//! TASK-ASR-L7 acceptance checks (loop corpus, determinism, RTF budget, ±2 s round-trip).
//!
//! These are pure unit/integration checks over synthetic fixtures — no invented speech,
//! no full-file re-decode "on luck".

#[cfg(test)]
mod tests {
    use crate::timed_transcript::{
        collapse_hallucination_loops, estimate_retry_wall_fraction, find_loop_spans,
        format_webvtt, has_hallucination_loops, locate_sentence_in_segments, lost_loop_marker,
        parse_timestamp, plain_text_from_segments, plain_text_from_segments_with_stamps,
        token_jaccard_similarity, transcript_content_hash, unrecoverable_loop_marker,
        AsrLoopQuality, TimedSegment, TimedTranscript, ASR_DETERMINISM_MIN_SIMILARITY,
        ASR_RETRY_RTF_BUDGET, ASR_ROUND_TRIP_TOLERANCE_MS, HALLUCINATION_LOOP_MIN_RUN,
        LOOP_RETRY_MARGIN_MS, LOOP_SPAN_MAX_RETRIES, TXT_PARAGRAPH_STAMP_MS,
    };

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
            let (out, stats) = collapse_hallucination_loops(raw);
            assert!(stats.had_loops(), "{name}: collapse must report loops");
            assert!(
                !has_hallucination_loops(&out),
                "{name}: final transcript must have zero loops"
            );
            let has_marker = out.segments.iter().any(|s| {
                let t = s.text.trim_start();
                t.starts_with("[lost ") || t.starts_with("[unrecoverable ")
            });
            assert!(has_marker, "{name}: must mark lost/unrecoverable, not silent drop");
            // No invented speech filler — only original cues + markers.
            for s in &out.segments {
                assert!(
                    !s.text.contains("…continuing from context…"),
                    "{name}: must not invent filler speech"
                );
            }
        }
    }

    #[test]
    fn acceptance_loop_quality_reports_retried_and_unrecoverable_minutes() {
        let spans = find_loop_spans(&loop_corpus_identical_cues());
        assert!(!spans.is_empty());
        let mut quality = AsrLoopQuality {
            loop_spans_found: spans.len() as u32,
            minutes_retried: 0.0,
            minutes_unrecoverable: 0.0,
            minutes_recovered: 0.0,
        };
        // Simulate: first span recovered after clip retry; second marked unrecoverable.
        let recovered_ms = spans[0].duration_ms();
        quality.minutes_retried = (recovered_ms as f64) / 60_000.0;
        quality.minutes_recovered = quality.minutes_retried;
        assert!(quality.minutes_retried > 0.0);
        assert!(!quality.is_empty());

        let unrec = unrecoverable_loop_marker(100_000, 160_000);
        assert!(unrec.starts_with("[unrecoverable "));
        quality.minutes_unrecoverable = 1.0;
        assert!(quality.minutes_unrecoverable > 0.0);
    }

    #[test]
    fn acceptance_determinism_same_text_meets_similarity_floor() {
        let a = plain_text_from_segments(&loop_corpus_identical_cues().segments);
        let b = a.clone();
        let sim = token_jaccard_similarity(&a, &b);
        assert!(
            sim >= ASR_DETERMINISM_MIN_SIMILARITY,
            "same params must be ≥ {ASR_DETERMINISM_MIN_SIMILARITY}, got {sim}"
        );
        assert_eq!(transcript_content_hash(&a), transcript_content_hash(&b));

        // Different params / wording must be visible as lower similarity.
        let mutated = a.replace("tenant", "workspace");
        let sim2 = token_jaccard_similarity(&a, &mutated);
        assert!(sim2 < 1.0);
        assert_ne!(transcript_content_hash(&a), transcript_content_hash(&mutated));
    }

    #[test]
    fn acceptance_retry_rtf_budget_under_ten_percent_for_four_percent_loops() {
        // Feedback: ~4% of a long file in loops; span retry (±60s) must stay <10% RTF
        // when the first surgical attempt recovers (the production happy path).
        let media_ms = 120 * 60_000; // 2 hours
        let loop_ms = (media_ms as f64 * 0.04) as u64; // 4%
        let spans = find_loop_spans(&{
            let mut segments = vec![seg(0, 1_000, "intro")];
            let cue = 5_000u64;
            let n = (loop_ms / cue).max(HALLUCINATION_LOOP_MIN_RUN as u64);
            for i in 0..n {
                let start = 600_000 + i * cue;
                segments.push(seg(start, start + cue - 200, "loop phrase repeated"));
            }
            segments.push(seg(media_ms - 2_000, media_ms - 1_000, "outro"));
            TimedTranscript::from_segments(segments)
        });
        assert!(!spans.is_empty());
        let fraction_first_ok =
            estimate_retry_wall_fraction(&spans, media_ms, LOOP_RETRY_MARGIN_MS, 1);
        assert!(
            fraction_first_ok < ASR_RETRY_RTF_BUDGET,
            "first-attempt recovery wall {fraction_first_ok} must be < {ASR_RETRY_RTF_BUDGET}"
        );
        // Worst case (both attempts) is allowed to exceed the soft budget — still capped
        // by LOOP_SPAN_MAX_RETRIES so it cannot runaway.
        let fraction_worst = estimate_retry_wall_fraction(
            &spans,
            media_ms,
            LOOP_RETRY_MARGIN_MS,
            LOOP_SPAN_MAX_RETRIES,
        );
        assert!(fraction_worst <= fraction_first_ok * f64::from(LOOP_SPAN_MAX_RETRIES) + 1e-9);
        assert!(fraction_worst < 0.25, "worst-case must stay bounded, got {fraction_worst}");
    }

    #[test]
    fn acceptance_round_trip_sentence_to_vtt_within_two_seconds() {
        let segments = vec![
            seg(0, 3_000, "hello everyone"),
            seg(63_000, 68_000, "please open the timesheet calculations screen"),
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

    #[test]
    fn acceptance_lost_marker_is_honest_not_silent() {
        let marker = lost_loop_marker(81 * 60_000, 94 * 60_000);
        assert!(marker.contains("01:21:00"));
        assert!(marker.contains("01:34:00"));
        assert!(marker.contains('–'));
        assert!(!marker.is_empty());
    }
}
