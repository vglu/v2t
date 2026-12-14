//! Word times for the record store (card 145).
//!
//! Recognised words are folded into cues and dropped; no result file carries
//! them, and the cue types (checkpoints, REST) must not change. So a job that
//! keeps a record runs its recognition inside [`capture`], and every cue built
//! from words notes them here. Outside `capture` nothing is kept.
//!
//! A cue is found again by its text and length: putting a chunk on the track
//! timeline moves a cue but changes neither. A cue without a match (resumed
//! from a checkpoint, cut to its chunk) simply has no words.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};

use crate::record_store::Word;
use crate::timed_transcript::{extract_voice_speaker, TimedSegment, TimedWord};
use crate::transcript_cleanup::{RecordCue, RecordCues};

/// Word times relative to the start of their cue, by cue text and length.
#[derive(Debug, Default)]
pub(crate) struct WordLog(HashMap<(String, u64), Vec<Vec<Word>>>);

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
        log.0
            .entry(key(&cue.text, cue.start_ms, cue.end_ms))
            .or_default()
            .push(relative);
    });
}

fn key(text: &str, start_ms: u64, end_ms: u64) -> (String, u64) {
    (
        extract_voice_speaker(text).1.trim().to_string(),
        end_ms.saturating_sub(start_ms),
    )
}

impl WordLog {
    /// The words of each cue on the track timeline, by index; empty where
    /// unknown.
    pub(crate) fn words_for(mut self, cues: &RecordCues) -> Vec<Vec<Word>> {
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
                let Some(found) = self.0.get_mut(&key(text, *start_ms, *end_ms)) else {
                    return Vec::new();
                };
                // Equal cues are built in track order; the last one stays for a
                // cue decoded twice (overlapping chunks).
                let words = if found.len() > 1 {
                    found.remove(0)
                } else {
                    found[0].clone()
                };
                words
                    .into_iter()
                    .map(|(from, to, word)| (start_ms + from, start_ms + to, word))
                    .collect()
            })
            .collect()
    }
}
