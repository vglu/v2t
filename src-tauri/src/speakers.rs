//! Telling speakers apart (card 156, design §9.1, ADR 0011): the seam of the adapters, the one
//! rule that gives the turns of a separation to the phrases of a record, and the one run from the
//! record's saved audio to a stored separation.

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use crate::record_store::{NewSeparation, RecordStore, Records, StoreError};
use crate::send_consent::{Gate, Outgoing};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SeparationMethod {
    Local,
}

impl SeparationMethod {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
        }
    }
}

pub(crate) struct SeparationInput<'a> {
    /// The record's saved audio.
    pub audio: &'a Path,
    /// "How many people spoke?", when the person said.
    pub speakers: Option<u8>,
}

/// One stretch of one voice, on the time line of the track.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Turn {
    pub start_ms: u64,
    pub end_ms: u64,
    pub label: String,
}

/// Every failure starts with a code the window translates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SeparationError {
    NoAudio,
    NotInstalled,
    Cancelled,
    NoSpeech,
    Consent(String),
    Failed(String),
}

impl std::fmt::Display for SeparationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoAudio => {
                f.write_str("speakers-no-audio: Separating speakers needs the record's audio. Make the record again.")
            }
            Self::NotInstalled => f.write_str("speakers-not-installed: the program that tells speakers apart is not installed"),
            Self::Cancelled => f.write_str("speakers-cancelled: stopped; the record was not changed"),
            Self::NoSpeech => f.write_str("speakers-no-speech: no speech was found in the audio"),
            Self::Consent(m) => f.write_str(m),
            Self::Failed(m) => write!(f, "speakers-failed: {m}"),
        }
    }
}

#[async_trait]
pub(crate) trait SpeakerSeparator: Send + Sync {
    fn method(&self) -> SeparationMethod;
    /// The version of the program and its models, kept with the result.
    fn version(&self) -> String;
    /// `None` for a local adapter. `Some` passes `send_consent` in [`separate_record`] before any
    /// byte leaves (ADR 0011).
    fn outgoing(&self) -> Option<Outgoing>;
    async fn separate(
        &self,
        input: SeparationInput<'_>,
        cancel: &CancellationToken,
        progress: &(dyn Fn(f32) + Send + Sync),
    ) -> Result<Vec<Turn>, SeparationError>;
}

/// Runs a separation of the record's audio and stores it. The document is not changed here: the
/// window applies the stored result (`Op::ApplySeparation`) after it has saved what was typed.
pub(crate) async fn separate_record(
    records: Arc<Records>,
    separator: &dyn SpeakerSeparator,
    gate: impl FnOnce() -> Result<Gate, String>,
    record_id: &str,
    speakers: Option<u8>,
    cancel: &CancellationToken,
    progress: &(dyn Fn(f32) + Send + Sync),
) -> Result<i64, SeparationError> {
    let id = record_id.to_string();
    let audio = with_store(records.clone(), move |store| store.audio_copy(&id))
        .await?
        .ok_or(SeparationError::NoAudio)?;
    if let Some(outgoing) = separator.outgoing() {
        gate()
            .and_then(|gate| gate.require(Some(&outgoing)))
            .map_err(SeparationError::Consent)?;
    }
    let turns = separator
        .separate(SeparationInput { audio: &audio, speakers }, cancel, progress)
        .await?;
    if cancel.is_cancelled() {
        return Err(SeparationError::Cancelled);
    }
    if turns.is_empty() {
        return Err(SeparationError::NoSpeech);
    }
    let separation = NewSeparation {
        method: separator.method(),
        method_version: separator.version(),
        speaker_count_hint: speakers,
        turns,
    };
    let id = record_id.to_string();
    with_store(records, move |store| store.add_separation(&id, &separation)).await
}

pub(crate) async fn with_store<T: Send + 'static>(
    records: Arc<Records>,
    work: impl FnOnce(&RecordStore) -> Result<T, StoreError> + Send + 'static,
) -> Result<T, SeparationError> {
    let failed = |e: &dyn std::fmt::Display| SeparationError::Failed(e.to_string());
    tokio::task::spawn_blocking(move || {
        let store = records.store().map_err(|e| failed(e))?;
        work(store).map_err(|e| failed(&e))
    })
    .await
    .map_err(|e| failed(&e))?
}

// ── Turns to phrases ─────────────────────────────────────────────────────────

/// A phrase as the rule sees it.
pub(crate) struct Heard {
    pub id: i64,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
    /// Start and end of each word, when the text is still the one they were heard as.
    pub words: Vec<(u64, u64)>,
    /// May be cut where the voice changes.
    pub splittable: bool,
}

/// Who says a phrase: runs of `(index of the first word, speaker)`; one run unless it is split.
/// A speaker is an index into [`Assignment::labels`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Assigned {
    pub id: i64,
    pub runs: Vec<(usize, Option<usize>)>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Assignment {
    pub phrases: Vec<Assigned>,
    /// The labels of the turns that got text, in the order of their first appearance.
    pub labels: Vec<String>,
}

/// A turn this close to a word that no turn covers is taken for it.
const NEAR_MS: u64 = 1_000;
/// A run of this many words or fewer inside another voice's phrase is noise.
const ISLAND_WORDS: usize = 2;

/// The one rule (design §9.1): by the words where there are any, else by the phrase; the voice
/// with the largest overlap, else the nearest turn within a second, else nobody.
pub(crate) fn assign_speakers(phrases: &[Heard], turns: &[Turn]) -> Assignment {
    // The voices in the order the turns name them: it settles a tie.
    let mut voices: Vec<&str> = Vec::new();
    for turn in turns {
        if !voices.contains(&turn.label.as_str()) {
            voices.push(&turn.label);
        }
    }
    let voice_of = |turn: &Turn| voices.iter().position(|v| *v == turn.label);
    let loudest = |spans: &[(u64, u64)]| -> Option<usize> {
        let mut overlap = vec![0u64; voices.len()];
        for turn in turns {
            let Some(voice) = voice_of(turn) else { continue };
            for &(start, end) in spans {
                overlap[voice] += end.min(turn.end_ms).saturating_sub(start.max(turn.start_ms));
            }
        }
        let most = overlap.iter().copied().max().filter(|most| *most > 0);
        if let Some(most) = most {
            return overlap.iter().position(|o| *o == most);
        }
        let gap = |turn: &Turn| {
            spans
                .iter()
                .map(|&(start, end)| turn.start_ms.saturating_sub(end).max(start.saturating_sub(turn.end_ms)))
                .min()
        };
        turns
            .iter()
            .filter_map(|turn| Some((gap(turn)?, turn)))
            .filter(|(gap, _)| *gap <= NEAR_MS)
            .min_by_key(|(gap, _)| *gap)
            .and_then(|(_, turn)| voice_of(turn))
    };

    let mut labels: Vec<String> = Vec::new();
    let phrases = phrases
        .iter()
        .map(|phrase| {
            let runs = match (phrase.start_ms, phrase.end_ms) {
                (Some(_), Some(_)) if phrase.splittable && !phrase.words.is_empty() => {
                    runs(phrase.words.iter().map(|word| loudest(&[*word])).collect())
                }
                (Some(start), Some(end)) => {
                    let spans = if phrase.words.is_empty() { &[(start, end)][..] } else { &phrase.words };
                    vec![(0, loudest(spans))]
                }
                _ => vec![(0, None)],
            };
            let runs = runs
                .into_iter()
                .map(|(at, voice)| {
                    let speaker = voice.map(|voice| {
                        let label = voices[voice];
                        labels.iter().position(|l| l == label).unwrap_or_else(|| {
                            labels.push(label.to_string());
                            labels.len() - 1
                        })
                    });
                    (at, speaker)
                })
                .collect();
            Assigned { id: phrase.id, runs }
        })
        .collect();
    Assignment { phrases, labels }
}

/// The voices of the words of one phrase as runs. A word of nobody goes with the one before it
/// (the first ones with the one after); an island of two words or fewer goes to its neighbour.
fn runs(mut words: Vec<Option<usize>>) -> Vec<(usize, Option<usize>)> {
    for i in 1..words.len() {
        words[i] = words[i].or(words[i - 1]);
    }
    for i in (1..words.len()).rev() {
        words[i - 1] = words[i - 1].or(words[i]);
    }
    let mut runs: Vec<(Option<usize>, usize)> = Vec::new();
    for voice in words {
        match runs.last_mut() {
            Some((last, length)) if *last == voice => *length += 1,
            _ => runs.push((voice, 1)),
        }
    }
    while runs.len() > 1 {
        // An island inside goes first, then what hangs at an end; the shortest of them.
        let inside = |i: usize| i > 0 && i + 1 < runs.len();
        let Some(shortest) = (0..runs.len())
            .filter(|&i| runs[i].1 <= ISLAND_WORDS)
            .min_by_key(|&i| (!inside(i), runs[i].1))
        else {
            break;
        };
        let before = shortest.checked_sub(1).map(|i| (i, runs[i].1));
        let after = runs.get(shortest + 1).map(|r| (shortest + 1, r.1));
        // The longer neighbour; of two equal ones the voice that was speaking.
        let into = match (before, after) {
            (Some((b, long)), Some((a, other))) => if other > long { a } else { b },
            (Some((i, _)), None) | (None, Some((i, _))) => i,
            (None, None) => break,
        };
        let length = runs.remove(shortest).1;
        runs[if into > shortest { into - 1 } else { into }].1 += length;
        // The two sides of the island may be one voice.
        runs.dedup_by(|next, first| {
            let same = next.0 == first.0;
            if same {
                first.1 += next.1;
            }
            same
        });
    }
    let mut at = 0;
    runs.into_iter()
        .map(|(voice, length)| {
            let run = (at, voice);
            at += length;
            run
        })
        .collect()
}

#[cfg(test)]
#[path = "speakers_tests.rs"]
mod tests;
