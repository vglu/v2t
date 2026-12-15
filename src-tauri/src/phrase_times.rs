//! Phrase times a record must not keep as they are (card 153).
//!
//! With `--vad` and `-ml`, whisper.cpp can give the pieces of one segment the
//! same slot of 0.1 s, the last piece keeping the whole span (#4211, design
//! §11). Such phrases, and any that are nearly of no length or start before the
//! one ahead of them, are spread over the span they belong to by the length of
//! their text and marked approximate. Result files are not touched.

use crate::timed_transcript::extract_voice_speaker;
use crate::transcript_cleanup::RecordCue;

/// A phrase shorter than this is suspect.
const SHORT_MS: u64 = 200;
/// The length whisper.cpp gives a piece it could not place.
const PIECE_MS: u64 = 100;
/// Speech at an ordinary pace, about 14 characters a second: the room given to
/// phrases when nothing says where their span ends.
const CHAR_MS: u64 = 70;

/// The spans shared by collapsed pieces, out of the segments of one decode in
/// their order: pieces with one start, at least one of them 0.1 s long.
pub(crate) fn collapsed_spans(segments: &[(u64, u64)]) -> Vec<(u64, u64)> {
    segments
        .chunk_by(|a, b| a.0 == b.0)
        .filter(|run| run.len() > 1 && run.iter().any(|(from, to)| to - from <= PIECE_MS))
        .filter_map(|run| Some((run[0].0, run.iter().map(|(_, to)| *to).max()?)))
        .collect()
}

/// A timed speech phrase.
#[derive(Debug, Clone, Copy)]
struct Timed {
    /// Its place among the cues.
    at: usize,
    from: u64,
    to: u64,
    chars: u64,
    approx: bool,
}

impl Timed {
    fn short(&self) -> bool {
        self.to.saturating_sub(self.from) < SHORT_MS
    }
}

/// Lays `phrases` end to end over `from..to`, each by the length of its text.
/// Times that are already those are not called approximate.
fn spread(phrases: &mut [Timed], from: u64, to: u64) {
    let span = u128::from(to.saturating_sub(from));
    let total: u128 = phrases.iter().map(|p| u128::from(p.chars)).sum();
    if span < phrases.len() as u128 || total == 0 {
        return;
    }
    let place = |chars: u128| from + (span * chars / total) as u64;
    let mut before = 0;
    for phrase in phrases {
        let start = place(before);
        before += u128::from(phrase.chars);
        let end = place(before).max(start + 1);
        phrase.approx |= (start, end) != (phrase.from, phrase.to);
        (phrase.from, phrase.to) = (start, end);
    }
}

/// Puts the times of the speech cues right and says, cue by cue, which ones are
/// now approximate. `collapsed` are the spans a decoder gave to several pieces
/// at once; `end_ms` is the length of the track, where known. Untimed cues and
/// lost spans stay as they are, and no phrase is moved across a lost span.
pub(crate) fn guard(
    cues: &mut [RecordCue],
    collapsed: &[(u64, u64)],
    end_ms: Option<u64>,
) -> Vec<bool> {
    // Where each timed cue starts, lost spans included: a phrase ends by then.
    let starts: Vec<Option<u64>> = cues
        .iter()
        .map(|cue| match cue {
            RecordCue::Speech { start_ms, .. } => Some(*start_ms),
            RecordCue::Lost { cue_from_ms, .. } => Some(*cue_from_ms),
            RecordCue::Untimed { .. } => None,
        })
        .collect();
    let mut phrases: Vec<Timed> = cues
        .iter()
        .enumerate()
        .filter_map(|(at, cue)| match cue {
            RecordCue::Speech {
                start_ms,
                end_ms,
                text,
                ..
            } => Some(Timed {
                at,
                from: *start_ms,
                to: *end_ms,
                chars: extract_voice_speaker(text).1.trim().chars().count().max(1) as u64,
                approx: false,
            }),
            _ => None,
        })
        .collect();

    // Stretches with no lost span inside.
    for stretch in phrases.chunk_by_mut(|a, b| b.at == a.at + 1) {
        for &(from, to) in collapsed {
            let first = stretch.partition_point(|p| p.from < from);
            let count = stretch[first..].iter().take_while(|p| p.from < to).count();
            let members = &mut stretch[first..first + count];
            // The last cue may run on into the next segment.
            let to = members.last().map_or(to, |last| last.to.max(to));
            spread(members, from, to);
        }
        put_in_order(stretch, &starts, end_ms);
    }

    let mut approx = vec![false; cues.len()];
    for phrase in phrases {
        approx[phrase.at] = phrase.approx;
        if let RecordCue::Speech {
            start_ms, end_ms, ..
        } = &mut cues[phrase.at]
        {
            (*start_ms, *end_ms) = (phrase.from, phrase.to);
        }
    }
    approx
}

/// What is left to see from the phrases alone: a phrase of nearly no length, or
/// one that starts before the phrase ahead of it, shares a span with its
/// neighbours.
fn put_in_order(phrases: &mut [Timed], starts: &[Option<u64>], end_ms: Option<u64>) {
    let back = |phrases: &[Timed], i: usize| i > 0 && phrases[i].from < phrases[i - 1].from;
    let mut next = 0;
    while next < phrases.len() {
        if !phrases[next].short() && !back(phrases, next) {
            next += 1;
            continue;
        }
        let mut first = if back(phrases, next) { next - 1 } else { next };
        let mut last = next;
        let mut from = phrases[first..=last].iter().map(|p| p.from).min().unwrap_or(0);
        let mut to = phrases[first..=last].iter().map(|p| p.to).max().unwrap_or(0);
        // Taking in a phrase later in the list can lower `from`: look back again until it settles.
        loop {
            let settled = (first, last);
            while first > 0 && phrases[first - 1].from > from {
                first -= 1;
                to = to.max(phrases[first].to);
            }
            while let Some(phrase) = phrases.get(last + 1) {
                let members = (last + 1 - first) as u64;
                let cramped = to - from.min(to) < members * SHORT_MS;
                let shares = back(phrases, last + 1)
                    || phrase.from < to
                    || (phrase.from == to && (phrase.short() || (members > 1 && cramped)));
                if !shares {
                    break;
                }
                last += 1;
                from = from.min(phrase.from);
                to = to.max(phrase.to);
            }
            if (first, last) == settled {
                break;
            }
        }
        let members = (last + 1 - first) as u64;
        if to.saturating_sub(from) < members * SHORT_MS {
            let chars: u64 = phrases[first..=last].iter().map(|p| p.chars).sum();
            let wanted = from + (members * SHORT_MS).max(chars * CHAR_MS);
            let bound = starts[phrases[last].at + 1..]
                .iter()
                .find_map(|start| *start)
                .or(end_ms);
            to = to.max(bound.map_or(wanted, |bound| wanted.min(bound)));
        }
        spread(&mut phrases[first..=last], from, to);
        next = last + 1;
    }
}
