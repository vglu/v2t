use super::*;
use crate::record_store::Word;

fn speech(start_ms: u64, end_ms: u64) -> RecordCue {
    RecordCue::Speech { start_ms, end_ms, text: "x".into(), speaker: None }
}

fn times(cues: &[RecordCue]) -> Vec<(u64, u64)> {
    cues.iter()
        .filter_map(|c| match c {
            RecordCue::Speech { start_ms, end_ms, .. } => Some((*start_ms, *end_ms)),
            _ => None,
        })
        .collect()
}

fn word(from: u64, to: u64) -> Word {
    (from, to, "w".into())
}

#[test]
fn a_phrase_with_three_seconds_of_silence_in_front_starts_at_the_speech() {
    let map = SpeechMap::from_spans(&[(3_000, 6_000)], 7_000);
    let mut cues = vec![speech(0, 6_000)];
    snap(&mut cues, &mut [vec![]], &[false], &map, true, &[]);
    assert_eq!(times(&cues), [(2_960, 6_120.min(6_000))]);
}

#[test]
fn a_phrase_that_has_no_silence_is_not_changed() {
    let map = SpeechMap::from_spans(&[(900, 4_100)], 5_000);
    let mut cues = vec![speech(1_000, 4_000)];
    snap(&mut cues, &mut [vec![word(1_000, 1_500)]], &[false], &map, true, &[]);
    assert_eq!(times(&cues), [(1_000, 4_000)]);
}

#[test]
fn the_end_comes_back_to_the_last_sound_and_words_on_the_real_timeline_are_kept() {
    let map = SpeechMap::from_spans(&[(1_000, 2_000)], 8_000);
    let mut cues = vec![speech(500, 6_000)];
    let mut words = vec![vec![word(500, 900), word(1_000, 1_400), word(5_000, 5_900)]];
    snap(&mut cues, &mut words, &[false], &map, true, &[]);
    assert_eq!(times(&cues), [(960, 2_120)]);
    // Their span is far more than the speech there is: they are whisper's own times.
    assert_eq!(words[0], [word(960, 960), word(1_000, 1_400), word(5_000, 5_900)]);
}

#[test]
fn words_timed_without_the_silence_are_laid_on_the_speech() {
    // Two sentences with 2 s between: the words of a phrase over both, counted in speech only.
    let map = SpeechMap::from_spans(&[(1_000, 2_000), (4_000, 5_000)], 7_000);
    let mut cues = vec![speech(1_000, 5_000)];
    let mut words = vec![vec![word(1_000, 1_400), word(1_600, 2_000), word(2_100, 2_500), word(2_600, 3_000)]];
    snap(&mut cues, &mut words, &[false], &map, true, &[]);
    let at: Vec<u64> = words[0].iter().map(|w| w.0).collect();
    assert!(at[1] < 2_000 && at[2] >= 4_000 && at[3] >= 4_000, "{at:?}");
}

#[test]
fn a_phrase_heard_in_silence_goes_to_the_speech_before_the_next_one() {
    let map = SpeechMap::from_spans(&[(1_000, 2_000), (6_000, 8_000)], 9_000);
    let mut cues = vec![speech(1_000, 2_000), speech(3_000, 4_500), speech(7_000, 8_000)];
    let mut words = vec![vec![], vec![word(3_000, 3_500), word(3_600, 4_500)], vec![]];
    snap(&mut cues, &mut words, &[false; 3], &map, true, &[]);
    assert_eq!(times(&cues)[1].0, 5_960);
    assert!(words[1][0].0 >= 5_960, "{:?}", words[1]);
    // Without VAD the times are on the real timeline and stay.
    let mut cues = vec![speech(1_000, 2_000), speech(3_000, 4_500), speech(7_000, 8_000)];
    snap(&mut cues, &mut [vec![], vec![], vec![]], &[false; 3], &map, false, &[]);
    assert_eq!(times(&cues)[1], (3_000, 4_500));
}

#[test]
fn a_phrase_that_starts_in_the_tail_of_the_one_before_is_heard_further_on() {
    // 1.0-1.2 s is the end of what the first phrase said; the second is spoken at 4 s.
    let map = SpeechMap::from_spans(&[(500, 1_200), (4_000, 4_900)], 7_000);
    let mut cues = vec![speech(500, 1_100), speech(1_100, 2_000), speech(5_000, 6_000)];
    snap(&mut cues, &mut [vec![], vec![], vec![]], &[false; 3], &map, true, &[]);
    assert_eq!(times(&cues)[1].0, 3_960);
}

#[test]
fn a_phrase_over_what_the_one_before_said_is_heard_after_it() {
    let map = SpeechMap::from_spans(&[(1_000, 3_000), (6_000, 7_000)], 8_000);
    let mut cues = vec![speech(1_000, 3_000), speech(2_000, 3_500), speech(7_500, 8_000)];
    snap(&mut cues, &mut [vec![], vec![], vec![]], &[false; 3], &map, true, &[]);
    assert!(times(&cues)[1].0 >= 5_960, "{:?}", times(&cues));
}

#[test]
fn phrases_without_speech_and_approximate_ones_stay() {
    let map = SpeechMap::from_spans(&[(9_000, 9_500)], 10_000);
    let mut cues = vec![speech(0, 2_000), speech(3_000, 8_000)];
    snap(&mut cues, &mut [vec![], vec![]], &[false, true], &map, true, &[]);
    assert_eq!(times(&cues), [(0, 2_000), (3_000, 8_000)]);
}

#[test]
fn starts_stay_in_order_and_before_what_follows() {
    // The speech inside the first phrase is only found after the second one begins.
    let map = SpeechMap::from_spans(&[(4_000, 5_000), (6_000, 7_000)], 9_000);
    let mut cues = vec![speech(0, 5_000), speech(1_000, 3_000), speech(3_500, 8_000)];
    snap(&mut cues, &mut [vec![], vec![], vec![]], &[false; 3], &map, true, &[]);
    let t = times(&cues);
    assert!(t.windows(2).all(|w| w[0].0 <= w[1].0), "{t:?}");
    assert!(t.iter().all(|(a, b)| a < b), "{t:?}");
}

#[test]
fn a_lost_span_bounds_the_start_of_the_phrase_before_it() {
    let map = SpeechMap::from_spans(&[(4_000, 5_000)], 9_000);
    let lost = RecordCue::Lost { from_ms: 2_000, to_ms: 3_000, cue_from_ms: 2_000, cue_to_ms: 3_000, unrecoverable: false };
    let mut cues = vec![speech(0, 5_000), lost];
    snap(&mut cues, &mut [vec![], vec![]], &[false, false], &map, true, &[]);
    assert_eq!(times(&cues)[0].0, 2_000);
}

#[test]
fn a_phrase_is_carried_no_further_than_whisper_can_be_wrong() {
    let map = SpeechMap::from_spans(&[(1_000, 2_000), (13_000, 14_000)], 22_000);
    let mut cues = vec![speech(3_000, 4_000), speech(20_000, 21_000)];
    snap(&mut cues, &mut [vec![], vec![]], &[false; 2], &map, true, &[]);
    assert_eq!(times(&cues), [(3_000, 4_000), (20_000, 21_000)]);
    let near = SpeechMap::from_spans(&[(9_000, 10_000)], 22_000);
    let mut cues = vec![speech(3_000, 4_000), speech(20_000, 21_000)];
    snap(&mut cues, &mut [vec![], vec![]], &[false; 2], &near, true, &[]);
    assert_eq!(times(&cues)[0].0, 8_960);
}

#[test]
fn a_short_phrase_of_its_own_is_not_taken_for_a_tail() {
    let map = SpeechMap::from_spans(&[(950, 1_300), (3_000, 3_500)], 6_000);
    let mut cues = vec![speech(500, 950), speech(1_000, 2_500), speech(4_000, 5_000)];
    snap(&mut cues, &mut [vec![], vec![], vec![]], &[false; 3], &map, true, &[]);
    assert_eq!(times(&cues)[1].0, 1_000);
}

#[test]
fn phrases_decoded_again_without_vad_are_not_carried() {
    let map = SpeechMap::from_spans(&[(6_000, 7_000)], 9_000);
    let mut cues = vec![speech(3_000, 4_000), speech(8_000, 8_500)];
    snap(&mut cues, &mut [vec![], vec![]], &[false; 2], &map, true, &[true, false]);
    assert_eq!(times(&cues)[0], (3_000, 4_000));
}
