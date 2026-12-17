//! Card 159 (design §3.5): the versions of a record and what they are made of.
//!
//! A version is a row of `versions`: the phrases and speakers of the document at
//! one revision. They feed the list of versions and the comparison "was / is"; the
//! stack of undo (`ops`) does not use them, each operation keeps its own way back.
//! "Original" is no row: it is read from the recognition, which never changes, so
//! it is there for any record whatever became of the snapshots.

use std::collections::HashMap;

use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::edit::{invalid, phrases_of, revision_of, speakers_of, Change, PhraseRow, SpeakerRow};
use super::{RecordStore, StoreError};

/// How many automatic snapshots a record keeps; the ones made by hand are all kept.
pub(super) const AUTOMATIC_KEPT: i64 = 20;
/// The longest label of a snapshot, in characters.
const LABEL_LIMIT: usize = 100;

pub(super) const MANUAL: &str = "manual";
const SESSION_START: &str = "session-start";

/// What `body_json` holds: the document, whole.
#[derive(Serialize, Deserialize)]
struct Stored {
    phrases: Vec<PhraseRow>,
    speakers: Vec<SpeakerRow>,
}

/// Which text of a record is meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum VersionRef {
    /// What the recognition produced.
    Original,
    /// A snapshot (a row of `versions`).
    Saved { id: i64 },
    /// The document as it is.
    Now,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VersionInfo {
    pub version: VersionRef,
    /// Why a snapshot was taken; `None` for "Original" and "Now".
    pub reason: Option<String>,
    pub label: Option<String>,
    /// The revision of the document the snapshot holds.
    pub revision: Option<i64>,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BodyPhrase {
    pub id: i64,
    pub kind: String,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub text: String,
    pub speaker_id: Option<i64>,
    /// `(recognition, seq)` of what this phrase was made of: how "Original" is
    /// joined to the phrases of any later text.
    pub sources: Vec<(i64, i64)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BodySpeaker {
    pub id: i64,
    pub name: Option<String>,
    pub ordinal: i64,
}

/// One text of a record, to compare.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DocBody {
    /// The numbers of the phrases are those of the recognition's spans, not of
    /// the document: join by `sources`.
    pub original: bool,
    pub phrases: Vec<BodyPhrase>,
    pub speakers: Vec<BodySpeaker>,
}

fn parse_sources(json: &str) -> Vec<(i64, i64)> {
    serde_json::from_str(json).unwrap_or_default()
}

fn body_of(phrases: &[PhraseRow], speakers: &[SpeakerRow], original: bool) -> DocBody {
    DocBody {
        original,
        phrases: phrases
            .iter()
            .map(|p| BodyPhrase {
                id: p.id,
                kind: p.kind.clone(),
                start_ms: p.start_ms,
                end_ms: p.end_ms,
                text: p.text.clone(),
                speaker_id: p.speaker_id,
                sources: parse_sources(&p.sources),
            })
            .collect(),
        speakers: speakers
            .iter()
            .map(|s| BodySpeaker { id: s.id, name: s.name.clone(), ordinal: s.ordinal })
            .collect(),
    }
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Keeps the document as it is now. An automatic one pushes out the oldest
/// automatic ones beyond the last [`AUTOMATIC_KEPT`]; the manual ones stay.
pub(super) fn snapshot(
    tx: &Connection,
    record: &str,
    reason: &str,
    label: Option<&str>,
) -> Result<i64, StoreError> {
    let revision = revision_of(tx, record)?;
    let body = Stored { phrases: phrases_of(tx, record)?, speakers: speakers_of(tx, record)? };
    let json = serde_json::to_string(&body)
        .map_err(|e| StoreError::Failed(format!("version: {e}")))?;
    tx.execute(
        "INSERT INTO versions (record_id, revision, reason, label, body_json, created_at)
         VALUES (?1,?2,?3,?4,?5,?6)",
        params![record, revision, reason, label, json, now()],
    )?;
    let id = tx.last_insert_rowid();
    if reason != MANUAL {
        tx.execute(
            "DELETE FROM versions WHERE record_id = ?1 AND reason <> ?2 AND id NOT IN (
                 SELECT id FROM versions WHERE record_id = ?1 AND reason <> ?2
                 ORDER BY id DESC LIMIT ?3)",
            params![record, MANUAL, AUTOMATIC_KEPT],
        )?;
    }
    Ok(id)
}

/// Card 159: the document becomes a snapshot or the original. Only what differs
/// is written, and the way back holds the present rows of exactly those.
pub(super) fn restore(
    tx: &Connection,
    record: &str,
    version: VersionRef,
) -> Result<(Change, Change), StoreError> {
    let present = phrases_of(tx, record)?;
    let present_speakers = speakers_of(tx, record)?;
    let kept: Stored = match version {
        VersionRef::Saved { id } => {
            let json: String = tx
                .query_row(
                    "SELECT body_json FROM versions WHERE id = ?1 AND record_id = ?2",
                    params![id, record],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or_else(|| invalid("there is no such version"))?;
            serde_json::from_str(&json).map_err(|e| StoreError::Failed(format!("version: {e}")))?
        }
        VersionRef::Original => {
            let mut rows = original_rows(tx, record)?;
            // Not stored with the recognition: kept where the span is the same.
            for row in &mut rows.phrases {
                row.time_approx = present.iter().any(|p| {
                    p.id == row.id
                        && p.time_approx
                        && (p.start_ms, p.end_ms) == (row.start_ms, row.end_ms)
                });
            }
            rows
        }
        VersionRef::Now => return Err(invalid("the text is already as it is now")),
    };

    let now_by_id: HashMap<i64, &PhraseRow> = present.iter().map(|p| (p.id, p)).collect();
    let (mut forward, mut inverse) = (Change::default(), Change::default());
    for row in &kept.phrases {
        match now_by_id.get(&row.id) {
            Some(now) if *now == row => {}
            Some(now) => {
                forward.put.push(row.clone());
                inverse.put.push((*now).clone());
            }
            None => {
                forward.put.push(row.clone());
                inverse.delete.push(row.id);
            }
        }
    }
    let wanted: std::collections::HashSet<i64> = kept.phrases.iter().map(|p| p.id).collect();
    for row in &present {
        if !wanted.contains(&row.id) {
            forward.delete.push(row.id);
            inverse.put.push(row.clone());
        }
    }
    if kept.speakers != present_speakers {
        forward.speakers = Some(kept.speakers);
        inverse.speakers = Some(present_speakers);
    }
    Ok((forward, inverse))
}

/// What a label of a snapshot may hold: one line, cut.
fn clean_label(label: &str) -> Option<String> {
    let label: String = label
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .chars()
        .take(LABEL_LIMIT)
        .collect();
    let label = label.trim().to_string();
    (!label.is_empty()).then_some(label)
}

impl RecordStore {
    /// A snapshot the window asks for: `manual` (a button) or `session-start` (the
    /// first change of a record in this session). The others are the store's own.
    /// A session-start of a state that is already kept is not made again; the
    /// answer is then `None`.
    pub(crate) fn save_version(
        &self,
        id: &str,
        reason: &str,
        label: Option<&str>,
    ) -> Result<Option<i64>, StoreError> {
        if reason != MANUAL && reason != SESSION_START {
            return Err(invalid("a version is taken for another reason"));
        }
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        let revision = revision_of(&tx, id)?;
        if reason == SESSION_START {
            // Revision 0 is the original, which is always there; the same
            // revision twice is the same document.
            let known: bool = revision == 0
                || tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM versions WHERE record_id = ?1 AND revision = ?2)",
                    params![id, revision],
                    |r| r.get(0),
                )?;
            if known {
                return Ok(None);
            }
        }
        let label = (reason == MANUAL).then(|| label.and_then(clean_label)).flatten();
        let made = snapshot(&tx, id, reason, label.as_deref())?;
        tx.commit()?;
        Ok(Some(made))
    }

    /// "Original", the snapshots from the oldest, and "Now".
    pub(crate) fn versions(&self, id: &str) -> Result<Vec<VersionInfo>, StoreError> {
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        let revision = revision_of(&tx, id)?;
        let created: Option<String> = tx
            .query_row(
                "SELECT r.created_at FROM recognitions r JOIN records c
                     ON r.id = c.current_recognition_id WHERE c.id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let mut out = vec![VersionInfo {
            version: VersionRef::Original,
            reason: None,
            label: None,
            revision: None,
            created_at: created,
        }];
        let mut statement = tx.prepare(
            "SELECT id, revision, reason, label, created_at FROM versions
             WHERE record_id = ?1 ORDER BY id",
        )?;
        let rows = statement.query_map([id], |r| {
            Ok(VersionInfo {
                version: VersionRef::Saved { id: r.get(0)? },
                revision: Some(r.get(1)?),
                reason: Some(r.get(2)?),
                label: r.get(3)?,
                created_at: Some(r.get(4)?),
            })
        })?;
        for row in rows {
            out.push(row?);
        }
        out.push(VersionInfo {
            version: VersionRef::Now,
            reason: None,
            label: None,
            revision: Some(revision),
            created_at: None,
        });
        Ok(out)
    }

    pub(crate) fn version_body(&self, id: &str, version: VersionRef) -> Result<DocBody, StoreError> {
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        revision_of(&tx, id)?;
        match version {
            VersionRef::Now => {
                Ok(body_of(&phrases_of(&tx, id)?, &speakers_of(&tx, id)?, false))
            }
            VersionRef::Saved { id: version } => {
                let json: String = tx
                    .query_row(
                        "SELECT body_json FROM versions WHERE id = ?1 AND record_id = ?2",
                        params![version, id],
                        |r| r.get(0),
                    )
                    .optional()?
                    .ok_or(StoreError::NotFound)?;
                let kept: Stored = serde_json::from_str(&json)
                    .map_err(|e| StoreError::Failed(format!("version: {e}")))?;
                Ok(body_of(&kept.phrases, &kept.speakers, false))
            }
            VersionRef::Original => original(&tx, id),
        }
    }
}

/// The recognition as it was written, with the speakers it named, numbered as
/// they were when the record was made.
fn original(tx: &Connection, record: &str) -> Result<DocBody, StoreError> {
    let rows = original_rows(tx, record)?;
    Ok(body_of(&rows.phrases, &rows.speakers, true))
}

/// The document as the record was made: what `insert` wrote, before any change.
fn original_rows(tx: &Connection, record: &str) -> Result<Stored, StoreError> {
    let (recognition, made_by): (Option<i64>, String) = tx.query_row(
        "SELECT current_recognition_id, made_by FROM records WHERE id = ?1",
        [record],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let Some(recognition) = recognition else {
        return Ok(Stored { phrases: Vec::new(), speakers: Vec::new() });
    };
    let named = made_by == "subtitles" || made_by == "imported";
    let mut labels: Vec<String> = Vec::new();
    let mut phrases = Vec::new();
    let mut statement = tx.prepare(
        "SELECT seq, kind, start_ms, end_ms, text, voice FROM recognition_phrases
         WHERE recognition_id = ?1 ORDER BY seq",
    )?;
    let rows = statement.query_map([recognition], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<i64>>(2)?,
            r.get::<_, Option<i64>>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, Option<String>>(5)?,
        ))
    })?;
    for row in rows {
        let (seq, kind, start_ms, end_ms, text, voice) = row?;
        let speaker_id = voice.map(|label| {
            let at = labels.iter().position(|l| *l == label).unwrap_or_else(|| {
                labels.push(label);
                labels.len() - 1
            });
            at as i64 + 1
        });
        phrases.push(PhraseRow {
            id: seq + 1,
            ord: (seq + 1) as f64,
            kind,
            start_ms,
            end_ms,
            text,
            speaker_id,
            speaker_manual: false,
            sources: format!("[[{recognition},{seq}]]"),
            time_approx: false,
        });
    }
    // The separation that named the voices is the first one of the record.
    let separation: Option<i64> = tx
        .query_row(
            "SELECT MIN(id) FROM separations WHERE record_id = ?1",
            [record],
            |r| r.get(0),
        )?;
    let speakers = labels
        .into_iter()
        .enumerate()
        .map(|(i, label)| SpeakerRow {
            id: i as i64 + 1,
            name: named.then(|| label.clone()),
            ordinal: i as i64 + 1,
            from_separation: separation,
            from_label: Some(label),
        })
        .collect();
    Ok(Stored { phrases, speakers })
}
