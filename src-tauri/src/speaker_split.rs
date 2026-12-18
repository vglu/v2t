//! Card 158: "Try to split this speaker in two". Local only: nothing leaves the computer.
//!
//! The phrases of the chosen speaker are cut out of the record's own audio, each one gets a voice
//! vector (`voice_embed`, the model of the `speakers` component), and the vectors are put in two
//! groups (`voice_cluster`). The smaller group is the other voice, but only when the guard of
//! `voice_cluster::minority_of` agrees that there is one (ADR 0013). The vectors live in memory
//! for the length of the call: this application never stores them and never writes them down.
//! The diarization of card 156 is not used here.

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use crate::record_store::{Phrase, Records};
use crate::speakers::{with_store, SeparationError};
use crate::voice_cluster::{minority_of, MIN_PHRASE_MS};
use crate::voice_embed::EmbeddingExtractor;

/// The most that is cut from one phrase: a long monologue in one phrase is not worth the wait.
const MAX_PHRASE_MS: u64 = 60_000;

/// Every failure starts with a code the window translates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SplitError {
    /// The speaker has fewer than two phrases with times: there is nothing to tell apart.
    TooFew,
    /// The vectors of the phrases give one voice only (or no split that can be trusted).
    NoSecondVoice,
    Separation(SeparationError),
}

impl From<SeparationError> for SplitError {
    fn from(e: SeparationError) -> Self {
        SplitError::Separation(e)
    }
}

impl std::fmt::Display for SplitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooFew => f.write_str("split-too-few: the speaker has too few phrases with times to tell apart"),
            Self::NoSecondVoice => f.write_str("split-one-voice: the phrases of this speaker sound like one voice"),
            Self::Separation(e) => e.fmt(f),
        }
    }
}

/// Turns a stretch of the record's audio into 16 kHz mono PCM in a WAV file.
#[async_trait]
pub(crate) trait Decoder: Send + Sync {
    async fn to_wav(&self, audio: &Path, dest: &Path, cancel: &CancellationToken) -> Result<(), SeparationError>;
}

/// A phrase of the speaker, on the time line of the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    pub id: i64,
    pub start_ms: u64,
    pub end_ms: u64,
}

/// The phrases of the speaker that can be cut out of the audio, in the order of time.
pub(crate) fn spans_of(phrases: &[Phrase], speaker_id: i64) -> Vec<Span> {
    let mut spans: Vec<Span> = phrases
        .iter()
        .filter(|p| p.kind == "speech" && p.speaker_id == Some(speaker_id))
        .filter_map(|p| {
            let (start_ms, end_ms) = (p.start_ms?, p.end_ms?);
            (end_ms > start_ms).then_some(Span { id: p.id, start_ms, end_ms: end_ms.min(start_ms + MAX_PHRASE_MS) })
        })
        .collect();
    spans.sort_by_key(|s| s.start_ms);
    spans
}

/// The line of the journal: the outcome and the time only. Neither a vector nor an id of a
/// phrase or a speaker goes into it (and a failure is told by its code and its own words).
pub(crate) fn journal_line(result: &Result<Vec<i64>, SplitError>, seconds: u64) -> String {
    let outcome = match result {
        Ok(ids) => format!("{} phrases offered", ids.len()),
        Err(e) => e.to_string(),
    };
    format!("speaker split: {outcome} after {seconds} s")
}

/// The ids of the phrases of the speaker that look like another voice. Reads the record and
/// writes nothing of it: the answer is for the person to hear and to agree to.
pub(crate) async fn propose_split(
    records: Arc<Records>,
    decoder: &dyn Decoder,
    extractor: &dyn EmbeddingExtractor,
    record_id: &str,
    speaker_id: i64,
    cancel: &CancellationToken,
    progress: &(dyn Fn(f32) + Send + Sync),
) -> Result<Vec<i64>, SplitError> {
    let id = record_id.to_string();
    let (audio, spans) = with_store(records, move |store| {
        let audio = store.audio_copy(&id)?;
        let spans = spans_of(&store.read(&id)?.phrases, speaker_id);
        Ok((audio, spans))
    })
    .await?;
    let audio = audio.ok_or(SeparationError::NoAudio)?;
    if spans.len() < 2 {
        return Err(SplitError::TooFew);
    }
    // Removed on drop; the start-up cleanup takes what a crash leaves.
    let work = tempfile::Builder::new()
        .prefix("v2t-subs-speakers-")
        .tempdir()
        .map_err(|e| SeparationError::Failed(format!("temporary folder: {e}")))?;
    let whole = work.path().join("whole.wav");
    decoder.to_wav(&audio, &whole, cancel).await?;
    let samples = tokio::task::spawn_blocking(move || crate::wav16::read(&whole))
        .await
        .map_err(|e| SeparationError::Failed(e.to_string()))?
        .map_err(SeparationError::Failed)?;
    // A phrase shorter than a second has no reliable voice: it is left out of the count and is
    // never offered. A phrase of exactly a second is kept.
    let spans: Vec<Span> = spans.into_iter().filter(|s| s.end_ms - s.start_ms >= MIN_PHRASE_MS).collect();
    if spans.len() < 2 {
        return Err(SplitError::TooFew);
    }
    if cancel.is_cancelled() {
        return Err(SeparationError::Cancelled.into());
    }
    let vectors = extractor.embed(Arc::new(samples), &spans, cancel, progress).await?;
    if cancel.is_cancelled() {
        return Err(SeparationError::Cancelled.into());
    }
    // A span with no sound has no vector: it is left out as well.
    let (ids, (vectors, weights)): (Vec<i64>, (Vec<Vec<f32>>, Vec<u64>)) = spans
        .iter()
        .zip(vectors)
        .filter_map(|(span, vector)| Some((span.id, (vector?, span.end_ms - span.start_ms))))
        .unzip();
    if ids.len() < 2 {
        return Err(SplitError::TooFew);
    }
    let minority = minority_of(&vectors, &weights).ok_or(SplitError::NoSecondVoice)?;
    Ok(minority.into_iter().map(|i| ids[i]).collect())
}

#[cfg(test)]
#[path = "speaker_split_tests.rs"]
mod tests;
