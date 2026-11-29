//! Card 35: the subtitle parser must not silently lose cue text.
//!
//! Every parser case goes through `srt_to_timed_transcript`, the entry point of
//! the subtitle fast path, in both modes (`export_webvtt` off and on). Both
//! outputs are checked: `.text` and the segments the published files are built
//! from.

use super::*;
use crate::timed_transcript::{write_transcript_pair, TimedTranscript};

/// One-cue document with a real timing line (1 s to 4 s).
fn one_cue(body: &str) -> String {
    format!("1\n00:00:01,000 --> 00:00:04,000\n{body}\n")
}

fn parse_both_modes(srt: &str) -> [TimedTranscript; 2] {
    [false, true].map(|export_webvtt| {
        srt_to_timed_transcript(srt, export_webvtt)
            .unwrap_or_else(|e| panic!("export_webvtt={export_webvtt}: {e}"))
    })
}

/// The cue must keep its own timing and give `expected` in text and segment.
fn assert_one_cue(body: &str, expected: &str) {
    for timed in parse_both_modes(&one_cue(body)) {
        assert_eq!(timed.text, expected, "plain text for {body:?}");
        assert_eq!(timed.segments.len(), 1, "segment count for {body:?}");
        let segment = &timed.segments[0];
        assert_eq!(
            (segment.start_ms, segment.end_ms),
            (1_000, 4_000),
            "timing for {body:?}"
        );
        assert_eq!(segment.text, expected, "segment text for {body:?}");
    }
}

// --- Defect 1: a cue line with an arrow is not a timing line ---

#[test]
fn cue_line_with_arrow_and_colons_is_kept_as_text() {
    assert_one_cue(
        "Note: input --> output: done",
        "Note: input --> output: done",
    );
}

#[test]
fn cue_line_that_is_a_clock_range_does_not_replace_the_timing() {
    assert_one_cue("10:00 --> 11:00", "10:00 --> 11:00");
}

#[test]
fn cue_line_with_a_clock_range_inside_a_sentence_is_kept() {
    assert_one_cue("Lunch 12:00 --> 13:00 today", "Lunch 12:00 --> 13:00 today");
}

#[test]
fn cue_line_with_a_full_srt_range_after_the_timing_is_kept() {
    assert_one_cue(
        "00:10:00,000 --> 00:11:00,000",
        "00:10:00,000 --> 00:11:00,000",
    );
}

// --- Defect 2: a cue made of digits is not a block index ---

#[test]
fn cue_of_digits_only_is_kept() {
    assert_one_cue("2024", "2024");
}

#[test]
fn digit_line_inside_a_multi_line_cue_is_kept() {
    assert_one_cue("The answer is\n42\nof course", "The answer is 42 of course");
}

#[test]
fn digit_cue_is_kept_next_to_ordinary_cues() {
    let srt = "1\r\n00:00:01,000 --> 00:00:02,000\r\nCount\r\n\r\n2\r\n00:00:03,000 --> 00:00:04,000\r\n3\r\n";
    for timed in parse_both_modes(srt) {
        assert_eq!(timed.text, "Count\n3");
        assert_eq!(timed.segments.len(), 2);
        assert_eq!(timed.segments[1].text, "3");
        assert_eq!(timed.segments[1].start_ms, 3_000);
    }
}

// --- Defect 3: a bare `<` or `{` is not the start of a tag ---

#[test]
fn less_than_before_a_digit_is_text() {
    assert_one_cue("I <3 you", "I <3 you");
}

#[test]
fn lone_less_than_is_text() {
    assert_one_cue("if a < b then stop", "if a < b then stop");
}

#[test]
fn less_than_and_greater_than_in_a_comparison_are_text() {
    assert_one_cue("5 < 7 and 9 > 2", "5 < 7 and 9 > 2");
}

#[test]
fn unterminated_tag_like_text_is_kept() {
    assert_one_cue("press <enter to continue", "press <enter to continue");
}

#[test]
fn bare_less_than_does_not_swallow_a_following_real_tag() {
    for timed in parse_both_modes(&one_cue("I <3 <i>you</i>")) {
        assert_eq!(timed.text, "I <3 you");
        assert_eq!(timed.segments[0].text, "I <3 <i>you</i>");
    }
}

#[test]
fn braces_without_a_backslash_are_text() {
    assert_one_cue("the set {a, b} is small", "the set {a, b} is small");
}

#[test]
fn unterminated_brace_is_text() {
    assert_one_cue("open { and never close", "open { and never close");
    assert_one_cue("broken {\\an8 override", "broken {\\an8 override");
}

// --- The same chain as the app: parser, then the published `.txt` ---

#[test]
fn published_txt_keeps_every_lost_input() {
    let srt = "1\n00:00:01,000 --> 00:00:02,000\nNote: input --> output: done\n\n\
               2\n00:00:03,000 --> 00:00:04,000\n2024\n\n\
               3\n00:00:05,000 --> 00:00:06,000\nI <3 {you}\n";
    let timed = srt_to_timed_transcript(srt, false).unwrap();
    let dir = std::env::temp_dir().join(format!("v2t-test-subs-text-loss-{}", std::process::id()));
    let txt = dir.join("result.txt");
    write_transcript_pair(&txt, &timed, false).unwrap();
    let published = std::fs::read_to_string(&txt);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        published.unwrap(),
        "Note: input --> output: done 2024 I <3 {you}"
    );
}

// --- Real timing lines and real tags behave as before ---

#[test]
fn real_tags_are_removed_from_plain_text_as_before() {
    let cases = [
        ("<i>Hello</i> there", "Hello there"),
        ("<font color=\"#ffffff\">Hello</font> there", "Hello there"),
        ("{\\an8}Hello there", "Hello there"),
        ("{\\pos(10,20)}Hello {\\i1}there{\\i0}", "Hello there"),
        ("<B>Hello</B><br/> there<br />", "Hello there"),
        ("<c.colorE5E5E5>Hello</c> there", "Hello there"),
        ("Hello<00:00:01.500> there", "Hello there"),
        ("<v.loud Alice>Hello there</v>", "Hello there"),
    ];
    for (body, expected) in cases {
        for timed in parse_both_modes(&one_cue(body)) {
            assert_eq!(timed.text, expected, "plain text for {body:?}");
        }
    }
}

#[test]
fn segments_keep_angle_tags_and_drop_ssa_blocks_as_before() {
    let body = "{\\an8}<i>Hello</i> <font color=\"red\">there</font>";
    for timed in parse_both_modes(&one_cue(body)) {
        assert_eq!(
            timed.segments[0].text,
            "<i>Hello</i> <font color=\"red\">there</font>"
        );
    }
}

#[test]
fn timing_line_variants_are_still_recognised() {
    let cases = [
        "00:00:01,000 --> 00:00:04,000",
        "00:00:01.000 --> 00:00:04.000",
        "00:00:01,000-->00:00:04,000",
        "00:00:01,000 --> 00:00:04,000 X1:100 X2:200 Y1:10 Y2:20",
        "00:01.000 --> 00:04.000",
        "00:00:01 --> 00:00:04",
    ];
    for line in cases {
        for timed in parse_both_modes(&format!("1\n{line}\nHello\n")) {
            assert_eq!(timed.text, "Hello", "plain text for {line:?}");
            assert_eq!(
                (timed.segments[0].start_ms, timed.segments[0].end_ms),
                (1_000, 4_000),
                "timing for {line:?}"
            );
        }
    }
}

#[test]
fn broken_timing_line_is_dropped_and_rejected_in_strict_mode_as_before() {
    let srt = "1\n00:00:xx,000 --> 00:00:04,000\nHello\n";
    assert_eq!(srt_to_timed_transcript(srt, false).unwrap().text, "Hello");
    assert!(srt_to_timed_transcript(srt, true).is_err());
}

#[test]
fn index_of_a_cue_without_a_blank_separator_is_still_dropped() {
    // A separator line holding only spaces does not split the blocks.
    let srt =
        "1\n00:00:01,000 --> 00:00:02,000\nFirst\n \n2\n00:00:03,000 --> 00:00:04,000\nSecond\n";
    for timed in parse_both_modes(srt) {
        assert_eq!(timed.text, "First Second");
        assert_eq!(timed.segments.len(), 1);
        assert_eq!(timed.segments[0].start_ms, 3_000);
    }
}

#[test]
fn index_before_a_cue_without_timing_is_still_dropped() {
    let timed = srt_to_timed_transcript("1\nHello without timing\n", false).unwrap();
    assert_eq!(timed.text, "Hello without timing");
}

// --- A byte order mark at the start of the file is not part of the first line ---

/// `srt` prefixed with U+FEFF must give exactly "Hello", timed 1 s to 4 s.
fn assert_hello_after_byte_order_mark(srt: &str) {
    for timed in parse_both_modes(&format!("\u{feff}{srt}")) {
        assert_eq!(timed.text, "Hello", "plain text for {srt:?}");
        assert_eq!(timed.segments.len(), 1, "segment count for {srt:?}");
        let segment = &timed.segments[0];
        assert_eq!(
            (segment.start_ms, segment.end_ms),
            (1_000, 4_000),
            "timing for {srt:?}"
        );
        assert_eq!(segment.text, "Hello", "segment text for {srt:?}");
    }
}

#[test]
fn byte_order_mark_does_not_turn_the_first_index_into_text() {
    assert_hello_after_byte_order_mark(&one_cue("Hello"));
}

#[test]
fn byte_order_mark_keeps_short_timing_after_an_index() {
    assert_hello_after_byte_order_mark("1\n00:01.000 --> 00:04.000\nHello\n");
}

#[test]
fn byte_order_mark_keeps_timing_without_millis_after_an_index() {
    assert_hello_after_byte_order_mark("1\n00:00:01 --> 00:00:04\nHello\n");
}

#[test]
fn byte_order_mark_keeps_timing_of_a_file_without_an_index() {
    for line in [
        "00:00:01,000 --> 00:00:04,000",
        "00:01.000 --> 00:04.000",
        "00:00:01 --> 00:00:04",
    ] {
        assert_hello_after_byte_order_mark(&format!("{line}\nHello\n"));
    }
}

#[test]
fn byte_order_mark_is_handled_in_a_crlf_file() {
    assert_hello_after_byte_order_mark("1\r\n00:00:01,000 --> 00:00:04,000\r\nHello\r\n");
}

// --- Defect 4: language priority ignores letter case ---

fn probe_with_langs(keys: &[&str]) -> SubsProbe {
    SubsProbe {
        id: None,
        title: None,
        subtitles: keys
            .iter()
            .map(|k| (k.to_string(), vec![serde_json::json!({"ext": "vtt"})]))
            .collect(),
        automatic_captions: HashMap::new(),
    }
}

fn pick(priority: &str, keys: &[&str]) -> Option<String> {
    pick_priority_lang(&[priority.to_string()], &probe_with_langs(keys))
}

#[test]
fn regional_priority_matches_the_track_with_upper_case_region() {
    assert_eq!(pick("pt-BR", &["pt-BR"]).as_deref(), Some("pt-BR"));
    assert_eq!(pick("pt-br", &["pt-BR"]).as_deref(), Some("pt-BR"));
    assert_eq!(
        pick(" PT-br ", &["pt-PT", "pt-BR"]).as_deref(),
        Some("pt-BR")
    );
}

#[test]
fn priority_order_wins_over_a_later_language() {
    let priorities = vec!["pt-BR".to_string(), "en".to_string()];
    let probe = probe_with_langs(&["en", "pt-BR"]);
    assert_eq!(
        pick_priority_lang(&priorities, &probe).as_deref(),
        Some("pt-BR")
    );
}

#[test]
fn regional_prefix_ignores_case_and_returns_the_original_key() {
    assert_eq!(
        pick("zh-hant", &["zh-Hant-TW"]).as_deref(),
        Some("zh-Hant-TW")
    );
}

#[test]
fn regional_variant_choice_is_stable() {
    // Every probe gets a freshly seeded map, as every parsed yt-dlp answer does.
    let keys = [
        "en-US", "en-GB", "en-AU", "en-CA", "en-IN", "en-IE", "en-NZ", "en-ZA",
    ];
    for _ in 0..32 {
        assert_eq!(pick("en", &keys).as_deref(), Some("en-AU"));
    }
}
