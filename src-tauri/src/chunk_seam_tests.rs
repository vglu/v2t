use super::*;
use crate::timed_transcript::TimedSegment;

fn cues(list: &[(u64, u64, &str)]) -> Vec<TimedSegment> {
    list.iter()
        .map(|(from, to, text)| TimedSegment {
            start_ms: from * 100,
            end_ms: to * 100,
            text: text.to_string(),
            speaker: None,
        })
        .collect()
}

/// The words of both chunks as the merge gives them: kept cues in time order.
fn merged(earlier: &[TimedSegment], later: &[TimedSegment], from_ms: u64) -> String {
    let (a, b) = keep_at_seam(earlier, later, from_ms);
    let mut out: Vec<&TimedSegment> = earlier
        .iter()
        .zip(a)
        .chain(later.iter().zip(b))
        .filter_map(|(cue, kept)| kept.then_some(cue))
        .collect();
    out.sort_by_key(|cue| (cue.start_ms, cue.end_ms));
    out.iter().map(|cue| cue.text.as_str()).collect::<Vec<_>>().join(" ")
}

/// The same speech cut into cues in different places is said once. The cut words at
/// the two chunk edges go, as the other chunk has them whole.
#[test]
fn speech_in_the_overlap_is_said_once() {
    let earlier = cues(&[
        (0, 90, "Before the overlap."),
        (100, 126, "Take the one digit numbers or what are they"),
        (126, 170, "called, Denis, when there is one figure."),
        (178, 210, "Which numbers give ten?"),
        (210, 240, "Let me help you a little, Ars"),
    ]);
    let later = cues(&[
        (100, 116, "the one digit numbers."),
        (116, 129, "Or what are they called, Denis,"),
        (129, 171, "when there is one figure."),
        (178, 199, "Which numbers"),
        (199, 212, "give ten?"),
        (212, 260, "Let me help you a little, Arseny, may I?"),
        (260, 300, "After the overlap."),
    ]);
    assert_eq!(
        merged(&earlier, &later, 10_000),
        "Before the overlap. Take the one digit numbers or what are they called, Denis, \
         when there is one figure. Which numbers give ten? \
         Let me help you a little, Arseny, may I? After the overlap."
    );
}

/// One chunk stopped early, or missed a phrase: the other one's speech stays.
#[test]
fn speech_only_one_chunk_heard_stays() {
    let whole = cues(&[
        (100, 130, "First they counted the apples."),
        (130, 160, "Then somebody rang the bell."),
        (160, 190, "Nobody opened the green door."),
        (190, 220, "At last the guests went home."),
    ]);
    let all = "First they counted the apples. Then somebody rang the bell. \
               Nobody opened the green door. At last the guests went home.";
    for missing in 0..whole.len() {
        let mut part = whole.clone();
        part.remove(missing);
        assert_eq!(merged(&part, &whole, 10_000), all, "the earlier one lacks {missing}");
        assert_eq!(merged(&whole, &part, 10_000), all, "the later one lacks {missing}");
    }
    assert_eq!(merged(&whole[..1], &whole, 10_000), all);
    // Each lacks another phrase: neither is lost.
    let (mut one, mut other) = (whole.clone(), whole.clone());
    one.remove(1);
    other.remove(2);
    assert_eq!(merged(&one, &other, 10_000), all);
    assert_eq!(merged(&other, &one, 10_000), all);
}

/// Two decodes that do not agree prove nothing about each other.
#[test]
fn chunks_that_disagree_both_stay() {
    let one = cues(&[(100, 130, "one two three four"), (130, 160, "five six seven")]);
    let other = cues(&[(100, 130, "red green blue"), (130, 160, "white six black")]);
    let (a, b) = keep_at_seam(&one, &other, 10_000);
    assert!(a.iter().chain(&b).all(|kept| *kept));
}

/// The same words far apart in time are two utterances.
#[test]
fn a_repeat_at_another_time_is_not_a_copy() {
    let one = cues(&[(100, 120, "now we count to ten")]);
    let other = cues(&[(300, 320, "now we count to ten")]);
    let mut earlier = one.clone();
    earlier.extend(cues(&[(400, 410, "good")]));
    let (a, b) = keep_at_seam(&earlier, &other, 10_000);
    assert!(a.iter().chain(&b).all(|kept| *kept));
}
