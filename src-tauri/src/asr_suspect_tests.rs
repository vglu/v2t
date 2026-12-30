//! Card 221: loops shorter than eight cues and cues with almost no text.

use super::{find_loop_spans, find_suspect_spans_in, TimedSegment, TimedTranscript};

fn cue(start_s: u64, end_s: u64, text: &str) -> TimedSegment {
    TimedSegment {
        start_ms: start_s * 1000,
        end_ms: end_s * 1000,
        text: text.into(),
        speaker: None,
    }
}

fn spans(cues: Vec<TimedSegment>) -> Vec<(u64, u64)> {
    find_loop_spans(&TimedTranscript::from_segments(cues))
        .iter()
        .map(|s| (s.from_ms / 1000, s.to_ms / 1000))
        .collect()
}

#[test]
fn a_long_cue_with_almost_no_text_is_found() {
    for text in ["Король.....", "Волшебной.олшеб.олшеб.", "Снегулик."] {
        assert_eq!(spans(vec![cue(100, 190, text)]), vec![(100, 190)], "{text}");
    }
}

#[test]
fn a_short_or_full_cue_is_not_suspect() {
    assert!(spans(vec![cue(0, 9, "Да.")]).is_empty());
    assert!(spans(vec![cue(0, 10, "Ровно двадцать букв тут")]).is_empty());
}

/// What a loop leaves behind: the windows after it give short cues with a word
/// or two each, none of them long enough or repeated enough to be seen alone.
#[test]
fn a_stretch_of_thin_cues_is_found() {
    let cues = vec![
        cue(0, 8, "Обычная речь идёт здесь без всяких потерь и пауз вовсе."),
        cue(10, 18, "На"),
        cue(18, 27, "6."),
        cue(27, 33, "На"),
        cue(34, 42, "Ура."),
        cue(43, 50, "Снова обычная речь идёт здесь без всяких потерь совсем."),
    ];
    assert_eq!(spans(cues), vec![(10, 42)]);
}

#[test]
fn a_short_thin_stretch_and_ordinary_dialogue_are_not_suspect() {
    assert!(spans(vec![cue(0, 8, "На"), cue(8, 16, "6.")]).is_empty());
    let dialogue = (0..12)
        .map(|i| cue(i * 3, i * 3 + 3, &format!("Да, ответ номер {i}.")))
        .collect();
    assert!(spans(dialogue).is_empty());
}

/// A hyphenated line is one sung word, not the same word eight times.
#[test]
fn a_hyphenated_line_is_not_a_loop() {
    let text = "Ля-ля-ля-ля-ля-ля-ля-ля.";
    let track = TimedTranscript::from_segments(vec![cue(0, 8, text)]);
    let (out, stats) = super::collapse_hallucination_loops(track);
    assert!(!stats.had_loops(), "{:?}", out.segments);
    assert_eq!(out.segments.len(), 1);
}

#[test]
fn five_dimatorzok_cues_are_found() {
    let cues = (0..5).map(|i| cue(i * 28, (i + 1) * 28, "DimaTorzok")).collect();
    assert_eq!(spans(cues), vec![(0, 140)]);
}

#[test]
fn two_and_three_equal_cues_over_thirty_seconds_are_found_without_punctuation() {
    let two = vec![
        cue(0, 16, "Ну вот и всё, ребята, на сегодня!"),
        cue(16, 31, "ну вот и всё ребята на сегодня"),
    ];
    assert_eq!(spans(two), vec![(0, 31)]);
    let three = vec![
        cue(0, 8, "Здравствуйте, дорогие радиослушатели."),
        cue(20, 28, "Здравствуйте, дорогие радиослушатели!"),
        cue(40, 48, "«Здравствуйте» — дорогие радиослушатели"),
    ];
    assert_eq!(spans(three), vec![(0, 48)]);
}

#[test]
fn equal_cues_within_thirty_seconds_are_ordinary_speech() {
    let cues = vec![cue(0, 2, "Да, да."), cue(2, 4, "Да, да."), cue(4, 6, "Да да")];
    assert!(spans(cues).is_empty());
}

#[test]
fn eight_equal_cues_compare_without_punctuation() {
    let cues = (0..8)
        .map(|i| cue(i, i + 1, if i % 2 == 0 { "Угу." } else { "угу!" }))
        .collect();
    assert_eq!(spans(cues), vec![(0, 8)]);
}

#[test]
fn a_sparse_cue_is_reported_as_suspect_not_as_a_run() {
    let cues = vec![cue(0, 60, "Король.....")];
    let suspects = find_suspect_spans_in(&cues);
    assert_eq!(suspects.len(), 1);
}
