//! Word times for the record store (card 145).
//!
//! Recognised words are folded into cues and dropped; no result file carries
//! them, and the cue types (checkpoints, REST) must not change. So a job that
//! keeps a record runs its recognition inside [`capture`], and every cue built
//! from words notes them here. Outside `capture` nothing is kept.
//!
//! A cue is found again by its text and its place on the track timeline. A
//! decoding pass whose timeline is not the track's (a chunk, a re-decoded
//! clip), or whose result may be thrown away (a retry), notes into its own
//! [`capture`]; only the cues it really gave are then filed, by [`heard`] or
//! [`redecoded`]. A cue without a match simply has no words.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};

use crate::record_store::Word;
use crate::timed_transcript::{extract_voice_speaker, TimedSegment, TimedWord};
use crate::transcript_cleanup::{RecordCue, RecordCues};

/// What recognition tells the record besides the transcript.
#[derive(Debug, Default)]
pub(crate) struct WordLog {
    /// Word times relative to the start of their cue, by cue text, start and end.
    words: HashMap<Key, Vec<Word>>,
    /// Why there are no phrase times, where the recognizer can say (card 147).
    untimed: Option<String>,
}

type Key = (String, u64, u64);

tokio::task_local! {
    static LOG: Arc<Mutex<WordLog>>;
}

/// Runs `recognition` and returns the words of the cues it built.
pub(crate) async fn capture<F: Future>(recognition: F) -> (F::Output, WordLog) {
    let log: Arc<Mutex<WordLog>> = Arc::default();
    let output = LOG.scope(log.clone(), recognition).await;
    let words = log
        .lock()
        .map(|mut log| std::mem::take(&mut *log))
        .unwrap_or_default();
    (output, words)
}

/// Called where a cue is built from words.
pub(crate) fn note(cue: &TimedSegment, words: &[TimedWord]) {
    let _ = LOG.try_with(|log| {
        let Ok(mut log) = log.lock() else { return };
        let relative: Vec<Word> = words
            .iter()
            .map(|word| {
                (
                    word.start_ms.saturating_sub(cue.start_ms),
                    word.end_ms.saturating_sub(cue.start_ms),
                    word.text.clone(),
                )
            })
            .collect();
        // A later note of the same cue is a later build of it: it replaces.
        log.words
            .insert(key(&cue.text, cue.start_ms, cue.end_ms), relative);
    });
}

/// Says why this recognition gave no phrase times. The first reason stays.
pub(crate) fn note_untimed(reason: impl Into<String>) {
    let _ = LOG.try_with(|log| {
        if let Ok(mut log) = log.lock() {
            log.untimed.get_or_insert_with(|| reason.into());
        }
    });
}

/// Files the cues of one chunk at `offset_ms`. Where chunks overlap, the first
/// one keeps the cue, as the merge does, even when it has no words for it.
pub(crate) fn heard(pass: WordLog, offset_ms: u64, cues: &[TimedSegment]) {
    file(pass, offset_ms, cues, false);
}

/// Files the cues of a decode that replaced what was there.
pub(crate) fn redecoded(pass: WordLog, offset_ms: u64, cues: &[TimedSegment]) {
    file(pass, offset_ms, cues, true);
}

fn file(mut pass: WordLog, offset_ms: u64, cues: &[TimedSegment], replaces: bool) {
    let _ = LOG.try_with(|log| {
        let Ok(mut log) = log.lock() else { return };
        if log.untimed.is_none() {
            log.untimed = pass.untimed.take();
        }
        for cue in cues {
            let words = pass
                .words
                .remove(&key(&cue.text, cue.start_ms, cue.end_ms))
                .unwrap_or_default();
            let at = key(
                &cue.text,
                cue.start_ms.saturating_add(offset_ms),
                cue.end_ms.saturating_add(offset_ms),
            );
            if replaces {
                log.words.insert(at, words);
            } else {
                log.words.entry(at).or_insert(words);
            }
        }
    });
}

fn key(text: &str, start_ms: u64, end_ms: u64) -> Key {
    (
        extract_voice_speaker(text).1.trim().to_string(),
        start_ms,
        end_ms,
    )
}

impl WordLog {
    pub(crate) fn untimed(&self) -> Option<&str> {
        self.untimed.as_deref()
    }

    /// The words of each cue on the track timeline, by index; empty where
    /// unknown.
    pub(crate) fn words_for(self, cues: &RecordCues) -> Vec<Vec<Word>> {
        cues.cues
            .iter()
            .map(|cue| {
                let RecordCue::Speech {
                    start_ms,
                    end_ms,
                    text,
                    ..
                } = cue
                else {
                    return Vec::new();
                };
                self.words
                    .get(&key(text, *start_ms, *end_ms))
                    .into_iter()
                    .flatten()
                    .map(|(from, to, word)| (start_ms + from, start_ms + to, word.clone()))
                    .collect()
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "record_words_tests.rs"]
mod tests;
