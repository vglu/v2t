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

use std::collections::{HashMap, HashSet};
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
    /// Spans the decoder gave to several pieces at once (card 153).
    collapsed: Vec<Collapsed>,
    /// Cues decoded without VAD: their times are on the real timeline (card 170).
    real: HashSet<Key>,
    /// This pass ran with VAD: its times are on a timeline with the silence cut out.
    vad: bool,
}

/// A collapsed span and the cues of the decode that told of it. It says nothing
/// about the cues another decode gave for the same time.
#[derive(Debug)]
struct Collapsed {
    from: u64,
    to: u64,
    cues: HashSet<Key>,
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

/// Called where a decode is read: the spans its pieces collapsed into, and the
/// cues it built.
pub(crate) fn note_collapsed(spans: Vec<(u64, u64)>, cues: &[TimedSegment]) {
    let _ = LOG.try_with(|log| {
        let Ok(mut log) = log.lock() else { return };
        log.collapsed.extend(spans.into_iter().map(|(from, to)| Collapsed {
            from,
            to,
            cues: cues
                .iter()
                .filter(|cue| (from..to).contains(&cue.start_ms))
                .map(|cue| key(&cue.text, cue.start_ms, cue.end_ms))
                .collect(),
        }));
    });
}

/// Called where a decode runs with VAD.
pub(crate) fn note_vad() {
    let _ = LOG.try_with(|log| {
        if let Ok(mut log) = log.lock() {
            log.vad = true;
        }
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
    file(pass, offset_ms, cues, false, false);
}

/// Files the cues of a decode that replaced what was there.
pub(crate) fn redecoded(pass: WordLog, offset_ms: u64, cues: &[TimedSegment]) {
    file(pass, offset_ms, cues, true, false);
}

/// Files the cues of a clip. Decoded without VAD, their times are on the real
/// timeline; the first attempt at a clip may run with it (card 221).
pub(crate) fn redecoded_clip(pass: WordLog, offset_ms: u64, cues: &[TimedSegment]) {
    let real = !pass.vad;
    file(pass, offset_ms, cues, true, real);
}

fn file(mut pass: WordLog, offset_ms: u64, cues: &[TimedSegment], replaces: bool, real: bool) {
    let _ = LOG.try_with(|log| {
        let Ok(mut log) = log.lock() else { return };
        if log.untimed.is_none() {
            log.untimed = pass.untimed.take();
        }
        // The cues this pass gave to the record, on the track timeline.
        let mut given = HashSet::new();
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
            if replaces || !log.words.contains_key(&at) {
                given.insert(at.clone());
                if real {
                    log.real.insert(at.clone());
                } else {
                    log.real.remove(&at);
                }
                log.words.insert(at, words);
            }
        }
        for span in pass.collapsed {
            let cues = span
                .cues
                .into_iter()
                .map(|(text, from, to)| {
                    (text, from.saturating_add(offset_ms), to.saturating_add(offset_ms))
                })
                .filter(|cue| given.contains(cue))
                .collect();
            log.collapsed.push(Collapsed {
                from: span.from.saturating_add(offset_ms),
                to: span.to.saturating_add(offset_ms),
                cues,
            });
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

    /// The collapsed spans that hold for `cues`: those where every phrase
    /// starting inside was given by the decode that collapsed.
    pub(crate) fn collapsed_for(&self, cues: &RecordCues) -> Vec<(u64, u64)> {
        self.collapsed
            .iter()
            .filter(|span| {
                let mut inside = cues.cues.iter().filter_map(|cue| match cue {
                    RecordCue::Speech {
                        start_ms,
                        end_ms,
                        text,
                        ..
                    } if (span.from..span.to).contains(start_ms) => {
                        Some(key(text, *start_ms, *end_ms))
                    }
                    _ => None,
                });
                inside.all(|cue| span.cues.contains(&cue))
            })
            .map(|span| (span.from, span.to))
            .collect()
    }

    /// Which cues have times on the real timeline, by index (card 170).
    pub(crate) fn real_for(&self, cues: &RecordCues) -> Vec<bool> {
        cues.cues
            .iter()
            .map(|cue| match cue {
                RecordCue::Speech { start_ms, end_ms, text, .. } => {
                    self.real.contains(&key(text, *start_ms, *end_ms))
                }
                _ => false,
            })
            .collect()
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
