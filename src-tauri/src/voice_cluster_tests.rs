//! Card 158: the clustering on stand-in vectors of two clear groups.

use super::*;

/// A vector near `axis` of 8 dimensions, moved a little by `seed`.
fn near(axis: usize, seed: usize) -> Vec<f32> {
    let mut v = vec![0.0f32; 8];
    v[axis] = 1.0;
    v[(axis + 1 + seed % 5) % 8] += 0.05 * (seed % 4) as f32;
    v[(axis + 3) % 8] -= 0.03 * (seed % 3) as f32;
    v
}

#[test]
fn two_clear_groups_give_exactly_the_phrases_of_the_second() {
    // Phrases 0..12: a voice; 3, 7 and 9 are another one.
    let other = [3usize, 7, 9];
    let vectors: Vec<Vec<f32>> = (0..12).map(|i| near(usize::from(other.contains(&i)) * 4, i)).collect();
    let labels = cluster_in_two(&vectors).expect("two voices");
    let weights = vec![4_000u64; 12];
    assert_eq!(second_group(&labels, &weights), other);
}

#[test]
fn the_second_group_is_the_smaller_even_when_the_first_phrase_is_in_it() {
    let other = [0usize, 1];
    let vectors: Vec<Vec<f32>> = (0..9).map(|i| near(usize::from(!other.contains(&i)) * 4, i)).collect();
    let labels = cluster_in_two(&vectors).unwrap();
    assert_eq!(labels[0], 0, "the first vector is always in group 0");
    assert_eq!(second_group(&labels, &[1_000; 9]), vec![0, 1]);
}

#[test]
fn the_smaller_group_is_by_talk_time_not_by_count() {
    // Three short phrases of one voice against one long phrase of the other.
    let vectors = vec![near(0, 0), near(0, 1), near(0, 2), near(4, 3)];
    let labels = cluster_in_two(&vectors).unwrap();
    assert_eq!(second_group(&labels, &[1_000, 1_000, 1_000, 60_000]), vec![0, 1, 2]);
    assert_eq!(second_group(&labels, &[1_000, 1_000, 1_000, 2_000]), vec![3]);
}

#[test]
fn the_answer_is_the_same_every_time() {
    let vectors: Vec<Vec<f32>> = (0..20).map(|i| near(if i % 3 == 0 { 2 } else { 6 }, i)).collect();
    let first = cluster_in_two(&vectors);
    for _ in 0..5 {
        assert_eq!(cluster_in_two(&vectors), first);
    }
}

#[test]
fn nothing_to_split_gives_none() {
    assert_eq!(cluster_in_two(&[]), None);
    assert_eq!(cluster_in_two(&[near(0, 0)]), None);
    // Different lengths and a vector of zeros are not voices.
    assert_eq!(cluster_in_two(&[vec![1.0, 0.0], vec![1.0]]), None);
    assert_eq!(cluster_in_two(&[vec![1.0, 0.0], vec![0.0, 0.0]]), None);
    // One voice twice: the same vector.
    assert_eq!(cluster_in_two(&[near(0, 0), near(0, 0), near(0, 0)]), None);
}

#[test]
fn a_tie_gives_the_group_without_the_first_phrase() {
    assert_eq!(second_group(&[0, 1, 0, 1], &[5, 5, 5, 5]), vec![1, 3]);
}

// ---- The guard against a split that is not there (card 158, ADR 0013) -----------------------
// The numbers of the guard are a first guess (not checked on live records).

/// `count` copies of the same voice at the angle `degrees` from the first axis.
fn voice(degrees: f32, count: usize) -> Vec<Vec<f32>> {
    let (s, c) = degrees.to_radians().sin_cos();
    vec![vec![c, s, 0.0, 0.0]; count]
}

/// Phrases in the order of time, by the groups of the runs: `[(angle, how many phrases)]`.
fn timeline(runs: &[(f32, usize)]) -> Vec<Vec<f32>> {
    runs.iter().flat_map(|(angle, count)| voice(*angle, *count)).collect()
}

#[test]
fn two_voices_with_enough_talk_and_turns_give_the_minority() {
    // Voice 0 speaks 3 times 4 phrases, the other 3 times 2 phrases: 6 of 18 phrases, three turns.
    let vectors = timeline(&[(0.0, 4), (90.0, 2), (0.0, 4), (90.0, 2), (0.0, 4), (90.0, 2)]);
    let weights = vec![4_000u64; vectors.len()];
    let minority: Vec<usize> = vec![4, 5, 10, 11, 16, 17];
    assert_eq!(minority_of(&vectors, &weights), Some(minority));
}

#[test]
fn a_vector_among_a_hundred_is_not_a_second_voice() {
    // The calibration case of the trial: two clusters were asked for and the program gave 99 / 1.
    let mut vectors = voice(0.0, 99);
    vectors.insert(40, voice(90.0, 1).remove(0));
    assert_eq!(minority_of(&vectors, &vec![3_000; 100]), None);
}

#[test]
fn too_few_turns_of_the_other_voice_give_nothing() {
    // The other voice is a quarter of the talk, but it speaks in two turns only.
    let two = timeline(&[(0.0, 6), (90.0, 3), (0.0, 6), (90.0, 3)]);
    assert_eq!(minority_of(&two, &vec![3_000; two.len()]), None);
    // The same share in three turns is offered.
    let three = timeline(&[(0.0, 4), (90.0, 2), (0.0, 4), (90.0, 2), (0.0, 4), (90.0, 2)]);
    assert!(minority_of(&three, &vec![3_000; three.len()]).is_some());
}

#[test]
fn a_run_of_phrases_is_one_turn() {
    // Many phrases of the other voice, one after the other, are still one turn.
    let vectors = timeline(&[(0.0, 6), (90.0, 12), (0.0, 6)]);
    assert_eq!(minority_of(&vectors, &vec![3_000; vectors.len()]), None);
}

#[test]
fn the_share_of_talk_has_a_border_at_fifteen_percent() {
    // Three turns of the other voice; the weights set the share: 15 000 of 100 000 ms.
    let vectors = timeline(&[(0.0, 2), (90.0, 1), (0.0, 2), (90.0, 1), (0.0, 2), (90.0, 1)]);
    let other = [2usize, 5, 8];
    let weights = |other_ms: u64, rest_ms: u64| -> Vec<u64> {
        (0..vectors.len()).map(|i| if other.contains(&i) { other_ms } else { rest_ms }).collect()
    };
    // The other voice has 3 * 5 000 = 15 000 ms, the rest 6 * 14 000 + 1 000 = 85 000 ms.
    let on_border = {
        let mut w = weights(5_000, 14_000);
        w[0] += 1_000;
        w
    };
    assert_eq!(on_border.iter().sum::<u64>(), 100_000);
    assert_eq!(minority_of(&vectors, &on_border), Some(other.to_vec()));
    let mut below = on_border.clone();
    below[2] -= 1; // 14 999 of 99 999 is below 15 %
    assert_eq!(minority_of(&vectors, &below), None);
}

#[test]
fn the_other_voice_must_be_far_enough_from_the_first() {
    let shape = |degrees: f32| timeline(&[(0.0, 4), (degrees, 2), (0.0, 4), (degrees, 2), (0.0, 4), (degrees, 2)]);
    let weights = vec![3_000u64; 18];
    // The border is cos 0.7: 40 degrees (cos 0.766) is one voice, 50 degrees (cos 0.643) two.
    assert_eq!(minority_of(&shape(40.0), &weights), None);
    assert!(minority_of(&shape(50.0), &weights).is_some());
}

#[test]
fn one_voice_with_a_little_noise_gives_nothing() {
    let vectors: Vec<Vec<f32>> = (0..30).map(|i| near(0, i)).collect();
    assert_eq!(minority_of(&vectors, &vec![3_000; 30]), None);
}

#[test]
fn nothing_to_weigh_gives_nothing() {
    assert_eq!(minority_of(&[], &[]), None);
    let vectors = timeline(&[(0.0, 4), (90.0, 2), (0.0, 4), (90.0, 2), (0.0, 4), (90.0, 2)]);
    assert_eq!(minority_of(&vectors, &vec![0; vectors.len()]), None);
}
