//! Card 156 (design §3.4, §9.1): the stored results of a speaker separation and
//! how one is applied to the current document of a record.

use std::collections::HashSet;
use std::path::PathBuf;

use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection};

use super::edit::{invalid, letters, next_of, phrases_of, revision_of, speakers_of, Change, PhraseRow, SpeakerRow};
use super::{RecordStore, StoreError, Word, AUDIO_FILE};
use crate::speakers::{assign_speakers, Heard, SeparationMethod, Turn};

/// One finished separation, before it is stored.
pub(crate) struct NewSeparation {
    pub method: SeparationMethod,
    pub method_version: String,
    pub speaker_count_hint: Option<u8>,
    pub turns: Vec<Turn>,
}

impl RecordStore {
    /// The record's own copy of the sound, when its file is there.
    pub(crate) fn audio_copy(&self, id: &str) -> Result<Option<PathBuf>, StoreError> {
        // Only an id that names a record becomes a folder name.
        self.exists(id)?;
        let path = self.media_root.join(id).join(AUDIO_FILE);
        Ok(path.is_file().then_some(path))
    }

    /// Keeps a separation as it came; nothing of the document changes.
    pub(crate) fn add_separation(&self, id: &str, new: &NewSeparation) -> Result<i64, StoreError> {
        self.exists(id)?;
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO separations (record_id, method, method_version, speaker_count_hint,
                 created_at) VALUES (?1,?2,?3,?4,?5)",
            params![id, new.method.as_str(), new.method_version, new.speaker_count_hint, now()],
        )?;
        let separation = tx.last_insert_rowid();
        for turn in &new.turns {
            tx.execute(
                "INSERT INTO separation_turns (separation_id, start_ms, end_ms, label)
                 VALUES (?1,?2,?3,?4)",
                params![separation, turn.start_ms as i64, turn.end_ms as i64, turn.label],
            )?;
        }
        tx.commit()?;
        Ok(separation)
    }
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn turns_of(tx: &Connection, record: &str, separation: i64) -> Result<Vec<Turn>, StoreError> {
    let turns: Vec<Turn> = tx
        .prepare(
            "SELECT t.start_ms, t.end_ms, t.label FROM separation_turns t
             JOIN separations s ON s.id = t.separation_id
             WHERE s.id = ?1 AND s.record_id = ?2 ORDER BY t.start_ms, t.rowid",
        )?
        .query_map(params![separation, record], |r| {
            Ok(Turn {
                start_ms: r.get::<_, i64>(0)? as u64,
                end_ms: r.get::<_, i64>(1)? as u64,
                label: r.get(2)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    if turns.is_empty() {
        return Err(invalid("there is no such separation"));
    }
    Ok(turns)
}

/// The words of a phrase, while it reads as it was heard: a stretch of the words
/// of its sources that spells exactly its text (a half of a split phrase has
/// one too). `None` for an edited phrase or one without word times.
fn words_of(tx: &Connection, row: &PhraseRow) -> Result<Option<Vec<Word>>, StoreError> {
    let sources: Vec<(i64, i64)> = serde_json::from_str(&row.sources)
        .map_err(|e| StoreError::Failed(format!("phrase sources: {e}")))?;
    let mut words: Vec<Word> = Vec::new();
    for (recognition, seq) in sources {
        let json: Option<String> = tx.query_row(
            "SELECT words_json FROM recognition_phrases WHERE recognition_id = ?1 AND seq = ?2",
            params![recognition, seq],
            |r| r.get(0),
        )?;
        let Some(own) = json.and_then(|j| serde_json::from_str::<Vec<Word>>(&j).ok()) else {
            return Ok(None);
        };
        words.extend(own);
    }
    let spelled = |text: &str| text.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let text = spelled(&row.text);
    if text.is_empty() {
        return Ok(None);
    }
    // The stretch nearest to the phrase in time, should the text repeat.
    let start = row.start_ms.unwrap_or(0);
    let mut best: Option<(u64, Vec<Word>)> = None;
    for from in 0..words.len() {
        let mut heard = String::new();
        for to in from..words.len() {
            heard.push_str(&spelled(&words[to].2));
            if heard == text {
                let away = (words[from].0 as i64).abs_diff(start);
                if best.as_ref().is_none_or(|(least, _)| away < *least) {
                    best = Some((away, words[from..=to].to_vec()));
                }
            }
            if !text.starts_with(&heard) || heard == text {
                break;
            }
        }
    }
    Ok(best.map(|(_, words)| words))
}

/// The byte where the text goes on after `before` letters.
fn after_letters(text: &str, before: usize) -> usize {
    text.char_indices()
        .filter(|(_, c)| !c.is_whitespace())
        .nth(before)
        .map_or(text.len(), |(at, _)| at)
}

pub(super) fn next_id(tx: &Connection, record: &str, column: &str) -> Result<i64, StoreError> {
    Ok(tx.query_row(
        &format!("UPDATE records SET {column} = {column} + 1 WHERE id = ?1 RETURNING {column} - 1"),
        [record],
        |r| r.get(0),
    )?)
}

/// What applying a stored separation changes, both ways, with a snapshot of the
/// document as it was. A speaker the person set by hand stays, and its phrases
/// are not touched.
pub(super) fn apply(
    tx: &Connection,
    record: &str,
    separation: i64,
) -> Result<(Change, Change), StoreError> {
    let turns = turns_of(tx, record, separation)?;
    let rows = phrases_of(tx, record)?;
    let speakers = speakers_of(tx, record)?;
    let snapshot = serde_json::json!({ "phrases": rows, "speakers": speakers });
    tx.execute(
        "INSERT INTO versions (record_id, revision, reason, body_json, created_at)
         VALUES (?1,?2,'before-separation',?3,?4)",
        params![record, revision_of(tx, record)?, snapshot.to_string(), now()],
    )?;

    let mut spoken = Vec::new();
    let mut heard = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if row.kind != "speech" || row.speaker_manual {
            continue;
        }
        let words = words_of(tx, row)?;
        heard.push(Heard {
            id: row.id,
            start_ms: row.start_ms.map(|v| v as u64),
            end_ms: row.end_ms.map(|v| v as u64),
            words: words.iter().flatten().map(|w| (w.0, w.1)).collect(),
            splittable: words.is_some(),
        });
        spoken.push((index, words.unwrap_or_default()));
    }
    let assignment = assign_speakers(&heard, &turns);

    // The speakers of hand-set phrases stay; the new ones take the free numbers.
    let by_hand: HashSet<i64> = rows.iter().filter(|r| r.speaker_manual).filter_map(|r| r.speaker_id).collect();
    let mut kept: Vec<SpeakerRow> = speakers.iter().filter(|s| by_hand.contains(&s.id)).cloned().collect();
    let mut taken: HashSet<i64> = kept.iter().map(|s| s.ordinal).collect();
    let mut ids = Vec::new();
    let mut ordinal = 1;
    for label in &assignment.labels {
        while !taken.insert(ordinal) {
            ordinal += 1;
        }
        let id = next_id(tx, record, "next_speaker_id")?;
        kept.push(SpeakerRow {
            id,
            name: None,
            ordinal,
            from_separation: Some(separation),
            from_label: Some(label.clone()),
        });
        ids.push(id);
    }

    let mut forward = Change { speakers: Some(kept), ..Change::default() };
    let mut inverse = Change { speakers: Some(speakers), ..Change::default() };
    for ((index, words), assigned) in spoken.into_iter().zip(assignment.phrases) {
        let row = &rows[index];
        let speaker = |run: &(usize, Option<usize>)| run.1.map(|label| ids[label]);
        let mut first = row.clone();
        first.speaker_id = assigned.runs.first().and_then(speaker);
        let mut pieces = vec![first];
        if assigned.runs.len() > 1 {
            // Cut in order: each piece ends where the next voice's first word starts.
            let next = next_of(tx, record, row)?.map_or(row.ord + 1.0, |(_, ord)| ord);
            let step = (next - row.ord) / assigned.runs.len() as f64;
            let cut = |word: usize| after_letters(&row.text, words[..word].iter().map(|w| letters(&w.2)).sum());
            for (n, run) in assigned.runs.iter().enumerate().skip(1) {
                let id = next_id(tx, record, "next_phrase_id")?;
                // Not `clamp`: it panics on a phrase that ends before it starts.
                let start = (words[run.0].0 as i64)
                    .max(row.start_ms.unwrap_or(0))
                    .min(row.end_ms.unwrap_or(i64::MAX));
                let end_of_text = assigned.runs.get(n + 1).map_or(row.text.len(), |later| cut(later.0));
                if let Some(before) = pieces.last_mut() {
                    before.end_ms = Some(start);
                }
                pieces.push(PhraseRow {
                    id,
                    ord: row.ord + step * n as f64,
                    start_ms: Some(start),
                    text: row.text[cut(run.0)..end_of_text].trim().to_string(),
                    speaker_id: speaker(run),
                    ..row.clone()
                });
                inverse.delete.push(id);
            }
            pieces[0].text = row.text[..cut(assigned.runs[1].0)].trim().to_string();
        }
        if pieces.len() > 1 || pieces[0].speaker_id != row.speaker_id {
            forward.put.extend(pieces);
            inverse.put.push(row.clone());
        }
    }
    Ok((forward, inverse))
}

#[cfg(test)]
#[path = "record_separation_tests.rs"]
mod tests;
