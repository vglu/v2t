//! Card 158: the pure part of "Try to split this speaker in two". Voice vectors of the turns of
//! one speaker go in, two groups come out, and the second group (the smaller one, the other
//! voice) is named. No state and no storage: the vectors are only ever arguments of these
//! functions (they are not kept in the database or written to the journal).
//! `minority_of` is the whole decision: the clustering and the guard against a split that is not there.

/// Cosine similarity; `None` for a vector of zero length.
fn unit(vector: &[f32]) -> Option<Vec<f32>> {
    let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    (norm.is_finite() && norm > 0.0).then(|| vector.iter().map(|v| v / norm).collect())
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// More rounds than this is a loop on a tie: the centres of two groups settle in a few.
const ROUNDS: usize = 50;

/// Splits the vectors into two groups by k-means with k = 2 on the cosine distance. Starts
/// from the two vectors farthest from each other, so the same input always gives the same
/// answer. `None` when there is nothing to split: fewer than two vectors, vectors of different
/// length or of zero length, or all of them one voice (a group would stay empty).
///
/// The label of each vector: 0 for the group that holds the first vector, 1 for the other.
pub(crate) fn cluster_in_two(vectors: &[Vec<f32>]) -> Option<Vec<u8>> {
    let first = vectors.first()?;
    if vectors.len() < 2 || vectors.iter().any(|v| v.len() != first.len()) {
        return None;
    }
    let points = vectors.iter().map(|v| unit(v)).collect::<Option<Vec<_>>>()?;
    // The farthest pair, ties to the earliest.
    let mut best = (f32::INFINITY, 0, 1);
    for i in 0..points.len() {
        for j in i + 1..points.len() {
            let similarity = dot(&points[i], &points[j]);
            if similarity < best.0 {
                best = (similarity, i, j);
            }
        }
    }
    let mut centres = [points[best.1].clone(), points[best.2].clone()];
    let mut labels = vec![0u8; points.len()];
    for _ in 0..ROUNDS {
        let next: Vec<u8> = points
            .iter()
            .map(|p| u8::from(dot(p, &centres[1]) > dot(p, &centres[0])))
            .collect();
        let changed = next != labels;
        labels = next;
        for (group, centre) in centres.iter_mut().enumerate() {
            let mut sum = vec![0.0f32; first.len()];
            let mut any = false;
            for (p, _) in points.iter().zip(&labels).filter(|(_, l)| **l as usize == group) {
                any = true;
                sum.iter_mut().zip(p).for_each(|(s, v)| *s += v);
            }
            if !any {
                return None;
            }
            *centre = unit(&sum)?;
        }
        if !changed {
            break;
        }
    }
    // One of the groups may be empty: all of the vectors are one voice.
    if !labels.contains(&0) || !labels.contains(&1) {
        return None;
    }
    // The group of the first vector is 0, whatever k-means called it.
    let flip = labels[0] == 1;
    Some(labels.into_iter().map(|l| if flip { 1 - l } else { l }).collect())
}

/// The places (indexes) of the second group: the group with the smaller weight (talk time) in
/// the order the input has them. Equal weights: the group that does not hold the first one.
pub(crate) fn second_group(labels: &[u8], weights: &[u64]) -> Vec<usize> {
    let weight = |group: u8| -> u64 { labels.iter().zip(weights).filter(|(l, _)| **l == group).map(|(_, w)| *w).sum() };
    let first = labels.first().copied().unwrap_or(0);
    let other = 1 - first.min(1);
    let second = if weight(first) < weight(other) { first } else { other };
    labels.iter().enumerate().filter(|(_, l)| **l == second).map(|(i, _)| i).collect()
}

/// Phrases shorter than this are not told apart: a voice vector of less than one second is not
/// reliable (ADR 0013). A phrase of exactly one second is kept. The numbers below are a first
/// guess, to be set on live records.
pub(crate) const MIN_PHRASE_MS: u64 = 1_000;
/// The other voice must have at least this share (percent) of the talk of the speaker.
const MIN_SHARE_PERCENT: u64 = 15;
/// ... and at least this many turns (runs of phrases one after the other).
const MIN_TURNS: usize = 3;
/// ... and the centres of the two groups must be farther apart than this cosine: above it, the
/// two groups are halves of one voice.
const MAX_CENTRE_COSINE: f32 = 0.7;

/// The cosine between the centres of the two groups, `None` when a group has no centre.
fn centre_cosine(vectors: &[Vec<f32>], labels: &[u8]) -> Option<f32> {
    let mut centres = Vec::new();
    for group in 0..2u8 {
        let mut sum = vec![0.0f32; vectors.first()?.len()];
        for (v, _) in vectors.iter().zip(labels).filter(|(_, l)| **l == group) {
            sum.iter_mut().zip(unit(v)?).for_each(|(s, x)| *s += x);
        }
        centres.push(unit(&sum)?);
    }
    Some(dot(&centres[0], &centres[1]))
}

/// How many runs of the places in `minority` there are in the order of the input.
fn turns_of(minority: &[usize]) -> usize {
    minority.iter().enumerate().filter(|(n, &i)| *n == 0 || minority[n - 1] + 1 != i).count()
}

/// The places (indexes) of the phrases of the other voice, or `None` when there is none to offer:
/// the vectors are one voice, or the smaller group is a few phrases only (the 99 / 1 split that
/// the program gives on one voice, see the trial of card 144), or it is less than a share of the
/// talk, or it has too few turns. `vectors` and `weights` (talk time) are in the order of time.
pub(crate) fn minority_of(vectors: &[Vec<f32>], weights: &[u64]) -> Option<Vec<usize>> {
    if vectors.len() != weights.len() {
        return None;
    }
    let labels = cluster_in_two(vectors)?;
    let minority = second_group(&labels, weights);
    let total: u64 = weights.iter().sum();
    let part: u64 = minority.iter().map(|&i| weights[i]).sum();
    if total == 0 || part * 100 < total * MIN_SHARE_PERCENT || turns_of(&minority) < MIN_TURNS {
        return None;
    }
    (centre_cosine(vectors, &labels)? < MAX_CENTRE_COSINE).then_some(minority)
}

#[cfg(test)]
#[path = "voice_cluster_tests.rs"]
mod tests;
