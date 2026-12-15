//! Phrase and word times put where the sound is (card 170).
//!
//! Whisper's times are its own guess: a phrase can begin seconds before anyone
//! speaks, and with `--vad` the words sit on a timeline with the silence cut out.
//! The normalized WAV says where voice is, so the record's times are moved to it.
//! Result files are not touched.

use crate::record_store::Word;
use crate::speech_edges::{SpeechMap, FRAME_MS};
use crate::transcript_cleanup::RecordCue;

/// What the record needs to put its times right by.
#[derive(Debug, Clone)]
pub(crate) struct Sound {
    pub map: SpeechMap,
    /// Whether the words were timed on a timeline with the silence cut out (`--vad`).
    pub vad: bool,
    /// Cues that were decoded again without VAD, by index: real timeline whatever `vad` says.
    pub real: Vec<bool>,
}

/// The farthest a phrase is carried past its end to its speech. Whisper's error measured 4-6 s;
/// 5 s cost 0.2-4 points of right speakers on the synthetic files, 8 s none worth the name.
const MAX_MOVE_MS: u64 = 8_000;

/// A phrase is not carried to speech that begins less than this before the next one.
const ROOM_MS: u64 = 200;

/// Kept before the first sound of a phrase, so a click does not cut its first letter.
const LEAD_MS: u64 = 40;
/// Kept after its last sound.
const TAIL_MS: u64 = 120;

/// Where a timed cue starts, lost spans included: the phrase before it ends by then.
fn start_of(cue: &RecordCue) -> Option<u64> {
    match cue {
        RecordCue::Speech { start_ms, .. } => Some(*start_ms),
        RecordCue::Lost { cue_from_ms, .. } => Some(*cue_from_ms),
        RecordCue::Untimed { .. } => None,
    }
}

/// Moves the start of each phrase to the first sound inside it and its end to the last, and
/// the times of its words with it. A phrase with no speech inside, one whose time was made up
/// (`approx`), and one that is already right stay as they are. Starts never go back and never
/// pass the start of what follows.
pub(crate) fn snap(
    cues: &mut [RecordCue],
    words: &mut [Vec<Word>],
    approx: &[bool],
    speech: &SpeechMap,
    vad: bool,
    real: &[bool],
) {
    let starts: Vec<Option<u64>> = cues.iter().map(start_of).collect();
    // Where the speech claimed by the phrases so far ends: the next phrase begins after it.
    let mut claimed = 0;
    for (at, cue) in cues.iter_mut().enumerate() {
        let RecordCue::Speech { start_ms, end_ms, .. } = cue else {
            if let RecordCue::Lost { to_ms, .. } = cue {
                claimed = claimed.max(*to_ms);
            }
            continue;
        };
        if approx.get(at).copied().unwrap_or(false) {
            claimed = claimed.max(*end_ms);
            continue;
        }
        let (from, to) = (*start_ms, *end_ms);
        let vad = vad && !real.get(at).copied().unwrap_or(false);
        // Without VAD the times are on the real timeline and only too early or late at the edges;
        // with it whisper has them on a timeline without silence and puts whole phrases astray.
        let after = if vad { from.max(claimed) } else { from };
        let next = starts[at + 1..].iter().find_map(|start| *start).unwrap_or(u64::MAX);
        // Speech inside the phrase, else the next speech before what follows: a phrase heard in
        // silence, or over what the one before it said, is one whose time whisper put on the
        // wrong side of a pause.
        let mut inside = speech.first_in(after, to);
        // A stub of sound at the very start and nothing else of it inside, while the phrase is
        // long: the tail of what was said before, and the phrase itself is heard further on.
        if let Some(stub) = inside.filter(|at| vad && *at == after) {
            let end = speech.run_end(stub);
            // A tail began before what the phrases before it had claimed; a sound that begins
            // there is the phrase's own.
            let tail = speech.run_start(stub, 0) + FRAME_MS < claimed;
            if tail
                && (end - stub) * 2 < to - after
                && speech.first_in(end, to).is_none()
                && speech.first_in(to, next.max(to)).is_some()
            {
                inside = None;
            }
        }
        // Speech that begins right where the next phrase does is that phrase's.
        let ahead = || {
            speech
                .first_in(to.max(after), next.max(to).min(to.max(after) + MAX_MOVE_MS))
                .filter(|at| at.saturating_add(ROOM_MS) <= next)
        };
        let Some(first) = inside.or_else(|| if vad { ahead() } else { None }) else {
            claimed = claimed.max(to);
            continue;
        };
        let new_from = from.max(first.saturating_sub(LEAD_MS)).max(after.min(first)).min(next.max(from));
        let moved = new_from - from;
        let shifted_to = if inside.is_some() { to } else { to + moved };
        let last = speech.last_in(new_from, shifted_to.max(new_from + 1)).unwrap_or(first);
        let new_to = shifted_to.min(last + TAIL_MS).min(next.max(new_from + 1)).max(new_from + 1);
        claimed = last.max(new_from);
        (*start_ms, *end_ms) = (new_from, new_to);
        if let Some(own) = words.get_mut(at) {
            if inside.is_none() {
                for word in own.iter_mut() {
                    word.0 += moved;
                    word.1 += moved;
                }
            }
            place_words(own, new_from, new_to, speech, vad);
        }
    }
}

/// How far the span of the words may differ from the speech inside the phrase, and still be
/// taken for a span with the silence cut out.
const COMPACT_SLACK_MS: u64 = 300;

/// Puts the words of one phrase on the real timeline. With `--vad` whisper times the words on a
/// timeline without the silence, laid from the start of the phrase: the span of the words then
/// is about the speech there is in the phrase, and a word at `r` ms into it is the one heard
/// after `r` ms of speech. Words that already span more than that are on the real timeline and
/// are only kept inside the phrase.
fn place_words(words: &mut [Word], from: u64, to: u64, speech: &SpeechMap, vad: bool) {
    let (Some(first), Some(last)) = (words.first().map(|w| w.0), words.iter().map(|w| w.1).max()) else {
        return;
    };
    let span = last.saturating_sub(first);
    let heard = speech.speech_ms(from, to);
    let compact = vad && heard > 0 && span.abs_diff(heard) <= COMPACT_SLACK_MS.max(heard / 5);
    if compact {
        let scale = |rel: u64| rel * heard / span.max(1);
        for word in words.iter_mut() {
            let start = speech.after_speech(from, to, scale(word.0.saturating_sub(first)));
            let end = speech.after_speech(from, to, scale(word.1.saturating_sub(first)));
            (word.0, word.1) = (start, end.max(start));
        }
    }
    for word in words.iter_mut() {
        if compact {
            word.0 = word.0.clamp(from, to);
            word.1 = word.1.clamp(word.0, to);
        } else {
            // Times on the real timeline are whisper's own: a word is not squeezed into a phrase
            // that was cut short, only kept from starting before it.
            word.0 = word.0.max(from);
            word.1 = word.1.max(word.0);
        }
    }
}

#[cfg(test)]
#[path = "phrase_snap_tests.rs"]
mod tests;
