//! Where one chunk of a track hands over to the next (card 222).
//!
//! Neighbouring chunks share 45 s of sound and both say what is spoken there,
//! cut into cues in different places, so cue texts cannot be compared one by one.
//! The words are: where the two agree, the earlier chunk is kept up to one cue
//! end and the later one from a cue start, at the place that loses and doubles the
//! fewest words. A cue left out is taken back when the other chunk has nothing in
//! its place. Where the two do not agree, everything stays.

use crate::timed_transcript::LoopCue;
use crate::transcript_cleanup::{alike, words_in};

/// How far apart the cues of one word may stand in the two chunks.
const SLACK_MS: u64 = 1_500;
/// Fewer equal words than this prove nothing.
const MIN_AGREED: usize = 3;

/// The words of the cues of one chunk in the shared sound.
struct Side {
    words: Vec<String>,
    /// The cue (its place in the chunk) of each word.
    cue_of: Vec<usize>,
    /// For each word, how many agreed words stand before it.
    gap: Vec<usize>,
    agreed: Vec<bool>,
}

impl Side {
    fn new<C: LoopCue>(cues: &[C], places: impl Iterator<Item = usize>) -> Self {
        let mut side = Side {
            words: Vec::new(),
            cue_of: Vec::new(),
            gap: Vec::new(),
            agreed: Vec::new(),
        };
        for at in places {
            for (word, _) in words_in(cues[at].speech().unwrap_or_default()) {
                side.words.push(word);
                side.cue_of.push(at);
            }
        }
        side
    }

    /// `pairs`: the places of the agreed words of this side, in order.
    fn mark(&mut self, pairs: &[usize]) {
        self.agreed = vec![false; self.words.len()];
        for at in pairs {
            self.agreed[*at] = true;
        }
        self.gap = (0..self.words.len())
            .map(|at| pairs.partition_point(|pair| *pair < at))
            .collect();
    }

    /// The words only this side has, by gap, in the cues `kept` lets through.
    fn alone(&self, gaps: usize, kept: impl Fn(usize) -> bool) -> Vec<usize> {
        let mut count = vec![0; gaps];
        for (at, cue) in self.cue_of.iter().enumerate() {
            if !self.agreed[at] && kept(*cue) {
                count[self.gap[at]] += 1;
            }
        }
        count
    }
}

/// The longest row of equal words in both sides, close in time: `(earlier, later)`.
fn agreed_words<C: LoopCue>(a: &Side, b: &Side, earlier: &[C], later: &[C]) -> Vec<(usize, usize)> {
    let same = |i: usize, k: usize| {
        let (x, y) = (&earlier[a.cue_of[i]], &later[b.cue_of[k]]);
        x.start_ms() <= y.end_ms().saturating_add(SLACK_MS)
            && y.start_ms() <= x.end_ms().saturating_add(SLACK_MS)
            && alike(&a.words[i], &b.words[k])
    };
    let (n, m) = (a.words.len(), b.words.len());
    let mut best = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for k in (0..m).rev() {
            best[i][k] = best[i + 1][k].max(best[i][k + 1]);
            if same(i, k) {
                best[i][k] = best[i][k].max(best[i + 1][k + 1] + 1);
            }
        }
    }
    let (mut i, mut k, mut pairs) = (0, 0, Vec::new());
    while i < n && k < m {
        if best[i][k] == best[i + 1][k + 1] + 1 && same(i, k) {
            pairs.push((i, k));
            i += 1;
            k += 1;
        } else if best[i + 1][k] >= best[i][k + 1] {
            i += 1;
        } else {
            k += 1;
        }
    }
    pairs
}

/// The cues of `cues` left out that hold speech the kept cues of the `other` chunk
/// do not: most of their words are in none of these, and at the time of the cue
/// they say nothing else instead.
fn only_here<C: LoopCue>(
    (cues, side, kept): (&[C], &Side, &[bool]),
    (other_cues, other, other_kept): (&[C], &Side, &[bool]),
    said: &[bool],
) -> Vec<usize> {
    let mut back = Vec::new();
    let mut taken = vec![false; other.words.len()];
    let mut at = 0;
    while at < side.words.len() {
        let cue = side.cue_of[at];
        let end = side.cue_of.partition_point(|c| *c <= cue);
        if !kept[cue] {
            let missing = (at..end)
                .filter(|word| {
                    if side.agreed[*word] {
                        return !said[*word];
                    }
                    let instead = (0..other.words.len()).find(|o| {
                        let there = &other_cues[other.cue_of[*o]];
                        other_kept[other.cue_of[*o]]
                            && !other.agreed[*o]
                            && !taken[*o]
                            && other.gap[*o] == side.gap[*word]
                            && there.start_ms() < cues[cue].end_ms()
                            && there.end_ms() > cues[cue].start_ms()
                    });
                    if let Some(o) = instead {
                        taken[o] = true;
                    }
                    instead.is_none()
                })
                .count();
            // 3 words of 5: the rest are taken for another hearing of the same.
            if missing * 5 >= (end - at) * 3 {
                back.push(cue);
            }
        }
        at = end;
    }
    back
}

/// What stays of two chunks that overlap from `overlap_from_ms`, the start of the
/// later one: a flag for each cue of `earlier` and of `later`. Both are in time
/// order on the track timeline. Lost spans always stay.
pub(crate) fn keep_at_seam<C: LoopCue>(
    earlier: &[C],
    later: &[C],
    overlap_from_ms: u64,
) -> (Vec<bool>, Vec<bool>) {
    let mut kept = (vec![true; earlier.len()], vec![true; later.len()]);
    let overlap_to_ms = earlier.iter().map(LoopCue::end_ms).max().unwrap_or(0);
    let speech_in = |cues: &[C], shared: &dyn Fn(&C) -> bool| -> Vec<usize> {
        (0..cues.len())
            .filter(|at| cues[*at].speech().is_some() && shared(&cues[*at]))
            .collect()
    };
    let first = speech_in(earlier, &|cue| cue.end_ms() > overlap_from_ms);
    let second = speech_in(later, &|cue| cue.start_ms() < overlap_to_ms);
    let mut a = Side::new(earlier, first.iter().copied());
    let mut b = Side::new(later, second.iter().copied());
    let pairs = agreed_words(&a, &b, earlier, later);
    if pairs.len() < MIN_AGREED || pairs.len() * 2 < a.words.len().min(b.words.len()) {
        return kept;
    }
    a.mark(&pairs.iter().map(|pair| pair.0).collect::<Vec<_>>());
    b.mark(&pairs.iter().map(|pair| pair.1).collect::<Vec<_>>());
    let gaps = pairs.len() + 1;
    let (all_a, all_b) = (a.alone(gaps, |_| true), b.alone(gaps, |_| true));

    let middle_ms = overlap_from_ms + overlap_to_ms.saturating_sub(overlap_from_ms) / 2;
    let mut best: Option<((usize, bool, u64), usize, usize)> = None;
    // The earlier chunk up to the cue before `i`, the later one from cue `k`.
    for i in 0..=first.len() {
        let from_a = first.get(i).copied().unwrap_or(usize::MAX);
        let kept_a = a.alone(gaps, |cue| cue < from_a);
        for k in 0..=second.len() {
            let from_b = second.get(k).copied().unwrap_or(usize::MAX);
            let kept_b = b.alone(gaps, |cue| cue >= from_b);
            let (mut lost, mut doubled) = (0, 0);
            for &(x, y) in &pairs {
                match (a.cue_of[x] < from_a, b.cue_of[y] >= from_b) {
                    (true, true) => doubled += 1,
                    (false, false) => lost += 1,
                    _ => {}
                }
            }
            for gap in 0..gaps {
                lost += (all_a[gap] - kept_a[gap]).saturating_sub(kept_b[gap]);
                lost += (all_b[gap] - kept_b[gap]).saturating_sub(kept_a[gap]);
                doubled += kept_a[gap].min(kept_b[gap]);
            }
            let end = i.checked_sub(1).map(|i| &earlier[first[i]]);
            let whole = end
                .and_then(LoopCue::speech)
                .is_some_and(|text| text.trim_end().ends_with(['.', '!', '?', '…', '。']));
            let place = end.map_or(overlap_from_ms, LoopCue::end_ms);
            let rank = (2 * lost + doubled, !whole, place.abs_diff(middle_ms));
            if best.is_none_or(|(least, _, _)| rank < least) {
                best = Some((rank, from_a, from_b));
            }
        }
    }
    let Some((_, from_a, from_b)) = best else {
        return kept;
    };
    first.iter().filter(|at| **at >= from_a).for_each(|at| kept.0[*at] = false);
    second.iter().filter(|at| **at < from_b).for_each(|at| kept.1[*at] = false);

    let (mut said_a, mut said_b) = (vec![false; a.words.len()], vec![false; b.words.len()]);
    for &(x, y) in &pairs {
        let said = a.cue_of[x] < from_a || b.cue_of[y] >= from_b;
        said_a[x] = said;
        said_b[y] = said;
    }
    let (one, two) = ((earlier, &a, &kept.0[..]), (later, &b, &kept.1[..]));
    let back_a = only_here(one, two, &said_a);
    let back_b = only_here(two, one, &said_b);
    back_a.into_iter().for_each(|at| kept.0[at] = true);
    back_b.into_iter().for_each(|at| kept.1[at] = true);
    kept
}

#[cfg(test)]
#[path = "chunk_seam_tests.rs"]
mod tests;
