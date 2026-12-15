//! Card 156: the rule that gives turns to phrases, and the run around the seam.

use super::*;

fn turn(start_ms: u64, end_ms: u64, label: &str) -> Turn {
    Turn { start_ms, end_ms, label: label.to_string() }
}

/// A phrase of `count` words of 1 s each, from `start_ms`.
fn phrase(id: i64, start_ms: u64, count: u64) -> Heard {
    Heard {
        id,
        start_ms: Some(start_ms),
        end_ms: Some(start_ms + count * 1_000),
        words: (0..count).map(|i| (start_ms + i * 1_000, start_ms + (i + 1) * 1_000)).collect(),
        splittable: true,
    }
}

/// The label of each run of each phrase, with the word it starts at.
fn said(a: &Assignment) -> Vec<Vec<(usize, Option<&str>)>> {
    a.phrases
        .iter()
        .map(|p| p.runs.iter().map(|&(at, s)| (at, s.map(|s| a.labels[s].as_str()))).collect())
        .collect()
}

#[test]
fn a_phrase_goes_to_the_voice_that_overlaps_its_words_most() {
    // The phrase span is mostly silence covered by B; its words lie under A.
    let heard = Heard {
        id: 1,
        start_ms: Some(0),
        end_ms: Some(10_000),
        words: vec![(0, 1_000), (1_000, 2_000), (9_500, 10_000)],
        splittable: false,
    };
    let turns = [turn(0, 2_000, "a"), turn(2_000, 9_900, "b")];
    assert_eq!(said(&assign_speakers(&[heard], &turns)), [[(0, Some("a"))]]);
}

#[test]
fn without_words_the_phrase_span_decides() {
    let heard = Heard { id: 1, start_ms: Some(0), end_ms: Some(10_000), words: Vec::new(), splittable: true };
    let turns = [turn(0, 3_000, "a"), turn(3_000, 10_000, "b")];
    assert_eq!(said(&assign_speakers(&[heard], &turns)), [[(0, Some("b"))]]);
}

#[test]
fn with_no_overlap_the_nearest_turn_within_a_second_is_taken() {
    let phrases = [phrase(1, 5_000, 1), phrase(2, 20_000, 1)];
    let turns = [turn(0, 4_100, "a"), turn(6_800, 7_000, "b"), turn(22_500, 23_000, "b")];
    // 0.8 s after "b" is nearer than 0.9 s after "a"; 1.5 s away is too far.
    assert_eq!(said(&assign_speakers(&phrases, &turns)), [[(0, Some("b"))], [(0, None)]]);
}

#[test]
fn an_island_of_two_words_goes_to_its_neighbour() {
    // Seven words: a a b b a a a.
    let turns = [turn(0, 2_000, "a"), turn(2_000, 4_000, "b"), turn(4_000, 7_000, "a")];
    let a = assign_speakers(&[phrase(1, 0, 7)], &turns);
    assert_eq!(said(&a), [[(0, Some("a"))]]);
    assert_eq!(a.labels, ["a"], "a voice that got no text is no speaker");
}

#[test]
fn a_phrase_of_two_voices_is_split_at_a_word() {
    let turns = [turn(0, 3_000, "a"), turn(3_000, 7_000, "b")];
    let a = assign_speakers(&[phrase(1, 0, 7)], &turns);
    assert_eq!(said(&a), [[(0, Some("a")), (3, Some("b"))]]);
}

#[test]
fn an_edited_phrase_and_one_with_a_hand_set_speaker_are_not_split() {
    let turns = [turn(0, 3_000, "a"), turn(3_000, 7_000, "b")];
    let mut heard = phrase(1, 0, 7);
    // What the store says of an edited phrase and of one the person gave a speaker.
    heard.splittable = false;
    assert_eq!(said(&assign_speakers(&[heard], &turns)), [[(0, Some("b"))]]);
}

#[test]
fn speakers_are_numbered_by_first_appearance_and_a_phrase_without_times_has_none() {
    let untimed = Heard { id: 9, start_ms: None, end_ms: None, words: Vec::new(), splittable: true };
    let turns = [turn(0, 3_000, "speaker_01"), turn(3_000, 6_000, "speaker_00")];
    let a = assign_speakers(&[untimed, phrase(1, 0, 3), phrase(2, 3_000, 3)], &turns);
    assert_eq!(a.labels, ["speaker_01", "speaker_00"]);
    assert_eq!(said(&a), [[(0, None)], [(0, Some("speaker_01"))], [(0, Some("speaker_00"))]]);
}
