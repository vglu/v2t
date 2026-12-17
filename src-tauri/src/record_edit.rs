//! Card 154 (design §3.4): the operations on the current document of a record,
//! their log, undo and redo.
//!
//! One operation is one transaction: the phrases, a row of `ops` and a new
//! revision. The log keeps what to do again and what takes it back; undo and
//! redo only walk it. Nothing here touches a file of the result folder.

use std::collections::HashSet;

use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use serde::{Deserialize, Serialize};

use super::{RecordStore, StoreError, Word};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PhraseText {
    pub phrase_id: i64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(crate) enum Op {
    /// New texts of phrases; their times stay.
    SetTexts { texts: Vec<PhraseText> },
    /// One phrase becomes two; `at_char` counts characters of its text.
    SplitPhrase { phrase_id: i64, at_char: usize },
    /// Two neighbouring phrases become one, under the number of the first.
    JoinPhrases { a: i64, b: i64 },
    /// The speakers of a stored separation (card 156).
    ApplySeparation { separation_id: i64 },
    /// Card 157: a speaker gets a name; `None` takes it back to "Speaker N".
    RenameSpeaker { speaker_id: i64, name: Option<String> },
    /// Card 157: `from` was the same person as `into`; all its phrases go to `into`.
    MergeSpeakers { from: i64, into: i64 },
    /// Card 157: phrases are given to a speaker by hand.
    AssignSpeaker { phrases: Vec<i64>, to: AssignTarget },
    /// Card 155: every match in the speech of the record gets `replace`. The
    /// rule of matching is `record_find.rs`.
    ReplaceAll { find: String, replace: String, case_sensitive: bool, whole_word: bool },
    /// Card 159: the document becomes a snapshot or the original, as a new revision. The present
    /// text is kept as a snapshot first.
    RestoreVersion { version: super::VersionRef },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(crate) enum AssignTarget {
    Existing { speaker_id: i64 },
    /// A new speaker with the next free number: the manual split of one voice.
    New,
}

/// The longest name of a speaker, in characters.
const NAME_LIMIT: usize = 100;
/// Giving more phrases than this to a speaker keeps a version first.
const ASSIGN_WITHOUT_SNAPSHOT: usize = 20;

impl Op {
    fn name(&self) -> &'static str {
        match self {
            Op::SetTexts { .. } => "setTexts",
            Op::SplitPhrase { .. } => "splitPhrase",
            Op::JoinPhrases { .. } => "joinPhrases",
            Op::ApplySeparation { .. } => "applySeparation",
            Op::RenameSpeaker { .. } => "renameSpeaker",
            Op::MergeSpeakers { .. } => "mergeSpeakers",
            Op::AssignSpeaker { .. } => "assignSpeaker",
            Op::ReplaceAll { .. } => "replaceAll",
            Op::RestoreVersion { .. } => "restoreVersion",
        }
    }

    /// Card 159: why the document is kept as a version before this operation.
    /// Undo does not use it: every operation carries its own way back.
    fn snapshot_reason(&self) -> Option<&'static str> {
        match self {
            Op::ReplaceAll { .. } => Some("before-replace-all"),
            Op::MergeSpeakers { .. } => Some("before-merge"),
            Op::ApplySeparation { .. } => Some("before-separation"),
            Op::RestoreVersion { .. } => Some("before-restore"),
            Op::AssignSpeaker { phrases, .. } if phrases.len() > ASSIGN_WITHOUT_SNAPSHOT => {
                Some("before-assign-speaker")
            }
            _ => None,
        }
    }
}

/// A row of `phrases`, whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct PhraseRow {
    pub(super) id: i64,
    pub(super) ord: f64,
    pub(super) kind: String,
    pub(super) start_ms: Option<i64>,
    pub(super) end_ms: Option<i64>,
    pub(super) text: String,
    pub(super) speaker_id: Option<i64>,
    pub(super) speaker_manual: bool,
    /// JSON `[[recognition_id, seq], …]`.
    pub(super) sources: String,
    pub(super) time_approx: bool,
}

/// A row of `speakers`, whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SpeakerRow {
    pub(super) id: i64,
    pub(super) name: Option<String>,
    pub(super) ordinal: i64,
    pub(super) from_separation: Option<i64>,
    pub(super) from_label: Option<String>,
}

pub(super) fn speakers_of(tx: &Connection, record: &str) -> Result<Vec<SpeakerRow>, StoreError> {
    Ok(tx
        .prepare(
            "SELECT id, name, ordinal, from_separation, from_label FROM speakers
             WHERE record_id = ?1 ORDER BY ordinal, id",
        )?
        .query_map([record], |r| {
            Ok(SpeakerRow {
                id: r.get(0)?,
                name: r.get(1)?,
                ordinal: r.get(2)?,
                from_separation: r.get(3)?,
                from_label: r.get(4)?,
            })
        })?
        .collect::<Result<_, _>>()?)
}

pub(super) fn phrases_of(tx: &Connection, record: &str) -> Result<Vec<PhraseRow>, StoreError> {
    Ok(tx
        .prepare(&format!("SELECT {COLUMNS} FROM phrases WHERE record_id = ?1 ORDER BY ord, id"))?
        .query_map([record], PhraseRow::of)?
        .collect::<Result<_, _>>()?)
}

const COLUMNS: &str =
    "id, ord, kind, start_ms, end_ms, text, speaker_id, speaker_manual, sources, time_approx";

impl PhraseRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<PhraseRow> {
        Ok(PhraseRow {
            id: row.get(0)?,
            ord: row.get(1)?,
            kind: row.get(2)?,
            start_ms: row.get(3)?,
            end_ms: row.get(4)?,
            text: row.get(5)?,
            speaker_id: row.get(6)?,
            speaker_manual: row.get(7)?,
            sources: row.get(8)?,
            time_approx: row.get(9)?,
        })
    }
}

/// What one direction of an operation does to the phrases.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Change {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) texts: Vec<(i64, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) put: Vec<PhraseRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) delete: Vec<i64>,
    /// The speakers of the record from now on; `None`: they stay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) speakers: Option<Vec<SpeakerRow>>,
}

pub(super) fn invalid(why: &str) -> StoreError {
    StoreError::Invalid(why.to_string())
}

/// A phrase the user may change: a span that was not recognised is data.
fn speech(tx: &Connection, record: &str, id: i64) -> Result<PhraseRow, StoreError> {
    let row = tx
        .query_row(
            &format!("SELECT {COLUMNS} FROM phrases WHERE record_id = ?1 AND id = ?2"),
            params![record, id],
            PhraseRow::of,
        )
        .optional()?
        .ok_or_else(|| invalid("there is no such phrase"))?;
    if row.kind != "speech" {
        return Err(invalid("a span that was not recognised cannot be edited"));
    }
    Ok(row)
}

/// The phrase after `row`, in the order of the document.
pub(super) fn next_of(tx: &Connection, record: &str, row: &PhraseRow) -> Result<Option<(i64, f64)>, StoreError> {
    Ok(tx
        .query_row(
            "SELECT id, ord FROM phrases WHERE record_id = ?1 AND (ord, id) > (?2, ?3)
             ORDER BY ord, id LIMIT 1",
            params![record, row.ord, row.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

pub(super) fn letters(text: &str) -> usize {
    text.chars().filter(|c| !c.is_whitespace()).count()
}

/// Where the word that starts after `before` letters starts, by the words of
/// the recognition. Only while the phrase reads as it was heard: the words
/// describe that text, not an edited one.
fn word_start(
    tx: &Connection,
    row: &PhraseRow,
    before: usize,
) -> Result<Option<i64>, StoreError> {
    let sources: Vec<(i64, i64)> = serde_json::from_str(&row.sources)
        .map_err(|e| StoreError::Failed(format!("phrase sources: {e}")))?;
    let mut heard = Vec::new();
    let mut words: Vec<Word> = Vec::new();
    for (recognition, seq) in sources {
        let (text, json): (String, Option<String>) = tx.query_row(
            "SELECT text, words_json FROM recognition_phrases
             WHERE recognition_id = ?1 AND seq = ?2",
            params![recognition, seq],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let Some(own) = json.and_then(|j| serde_json::from_str::<Vec<Word>>(&j).ok()) else {
            return Ok(None);
        };
        heard.push(text);
        words.extend(own);
    }
    if heard.join(" ") != row.text {
        return Ok(None);
    }
    let mut counted = 0;
    for (start, _, word) in &words {
        let own = letters(word);
        // A word without letters is no place to cut at.
        if own == 0 {
            continue;
        }
        if counted == before {
            return Ok(Some(*start as i64));
        }
        counted += own;
    }
    Ok(None)
}

fn split(
    tx: &Transaction<'_>,
    record: &str,
    id: i64,
    at_char: usize,
) -> Result<(Change, Change), StoreError> {
    let row = speech(tx, record, id)?;
    let at = row
        .text
        .char_indices()
        .nth(at_char)
        .map(|(at, _)| at)
        .ok_or_else(|| invalid("the place is past the end of the phrase"))?;
    let (left, right) = (row.text[..at].trim_end(), row.text[at..].trim_start());
    if left.is_empty() || right.is_empty() {
        return Err(invalid("a split leaves text on both sides"));
    }

    let (mut middle, mut approx) = (None, false);
    if let (Some(start), Some(end)) = (row.start_ms, row.end_ms) {
        let before = letters(left);
        middle = word_start(tx, &row, before)?.filter(|t| (start..=end).contains(t));
        if middle.is_none() {
            let total = (before + letters(right)) as i64;
            middle = Some(start + (end - start) * before as i64 / total.max(1));
            approx = true;
        }
    }

    let new_id: i64 = tx.query_row(
        "UPDATE records SET next_phrase_id = next_phrase_id + 1 WHERE id = ?1
         RETURNING next_phrase_id - 1",
        [record],
        |r| r.get(0),
    )?;
    // The middle of two numbers; after enough splits of one place there is none
    // left between them, and the whole document is numbered again.
    let ord = match next_of(tx, record, &row)? {
        Some((_, next)) => {
            let middle = (row.ord + next) / 2.0;
            (middle > row.ord && middle < next).then_some(middle)
        }
        None => Some(row.ord + 1.0),
    };
    let first = PhraseRow {
        text: left.to_string(),
        end_ms: middle.or(row.end_ms),
        time_approx: row.time_approx || approx,
        ..row.clone()
    };
    let second = PhraseRow {
        id: new_id,
        ord: ord.unwrap_or(row.ord),
        text: right.to_string(),
        start_ms: middle.or(row.start_ms),
        time_approx: row.time_approx || approx,
        ..row.clone()
    };
    if ord.is_some() {
        return Ok((
            Change {
                put: vec![first, second],
                ..Change::default()
            },
            Change {
                put: vec![row],
                delete: vec![new_id],
                ..Change::default()
            },
        ));
    }
    let all = phrases_of(tx, record)?;
    let mut numbered = Vec::with_capacity(all.len() + 1);
    for old in &all {
        let mut kept = if old.id == row.id { first.clone() } else { old.clone() };
        kept.ord = numbered.len() as f64 + 1.0;
        numbered.push(kept);
        if old.id == row.id {
            let mut after = second.clone();
            after.ord = numbered.len() as f64 + 1.0;
            numbered.push(after);
        }
    }
    Ok((
        Change {
            put: numbered,
            ..Change::default()
        },
        Change {
            put: all,
            delete: vec![new_id],
            ..Change::default()
        },
    ))
}

fn speaker_named(speakers: &[SpeakerRow], id: i64) -> Result<usize, StoreError> {
    speakers
        .iter()
        .position(|s| s.id == id)
        .ok_or_else(|| invalid("there is no such speaker"))
}

fn rename_speaker(
    tx: &Connection,
    record: &str,
    speaker_id: i64,
    name: &Option<String>,
) -> Result<(Change, Change), StoreError> {
    let speakers = speakers_of(tx, record)?;
    let at = speaker_named(&speakers, speaker_id)?;
    let name = name
        .as_deref()
        .map(|n| n.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>())
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());
    if name.as_deref().is_some_and(|n| n.chars().count() > NAME_LIMIT) {
        return Err(invalid("a name of a speaker is too long"));
    }
    if speakers[at].name == name {
        return Ok((Change::default(), Change::default()));
    }
    let mut renamed = speakers.clone();
    renamed[at].name = name;
    Ok((
        Change { speakers: Some(renamed), ..Change::default() },
        Change { speakers: Some(speakers), ..Change::default() },
    ))
}

fn merge_speakers(
    tx: &Connection,
    record: &str,
    from: i64,
    into: i64,
) -> Result<(Change, Change), StoreError> {
    if from == into {
        return Err(invalid("a speaker is not merged into itself"));
    }
    let speakers = speakers_of(tx, record)?;
    speaker_named(&speakers, from)?;
    speaker_named(&speakers, into)?;
    let (mut moved, mut before) = (Vec::new(), Vec::new());
    for row in phrases_of(tx, record)? {
        if row.speaker_id == Some(from) {
            moved.push(PhraseRow {
                speaker_id: Some(into),
                speaker_manual: true,
                ..row.clone()
            });
            before.push(row);
        }
    }
    let rest: Vec<SpeakerRow> = speakers.iter().filter(|s| s.id != from).cloned().collect();
    Ok((
        Change { put: moved, speakers: Some(rest), ..Change::default() },
        Change { put: before, speakers: Some(speakers), ..Change::default() },
    ))
}

fn assign_speaker(
    tx: &Connection,
    record: &str,
    phrases: &[i64],
    to: &AssignTarget,
) -> Result<(Change, Change), StoreError> {
    if phrases.is_empty() {
        return Err(invalid("no phrase is named"));
    }
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for id in phrases {
        if seen.insert(*id) {
            rows.push(speech(tx, record, *id)?);
        }
    }
    let speakers = speakers_of(tx, record)?;
    let (target, grown) = match to {
        AssignTarget::Existing { speaker_id } => {
            speaker_named(&speakers, *speaker_id)?;
            (*speaker_id, None)
        }
        AssignTarget::New => {
            let id = super::separation::next_id(tx, record, "next_speaker_id")?;
            let ordinal = speakers.iter().map(|s| s.ordinal).max().unwrap_or(0) + 1;
            let mut all = speakers.clone();
            all.push(SpeakerRow { id, name: None, ordinal, from_separation: None, from_label: None });
            (id, Some(all))
        }
    };
    let (mut put, mut before) = (Vec::new(), Vec::new());
    for row in rows {
        if row.speaker_id != Some(target) || !row.speaker_manual {
            put.push(PhraseRow { speaker_id: Some(target), speaker_manual: true, ..row.clone() });
            before.push(row);
        }
    }
    let inverse_speakers = grown.is_some().then_some(speakers);
    Ok((
        Change { put, speakers: grown, ..Change::default() },
        Change { put: before, speakers: inverse_speakers, ..Change::default() },
    ))
}

fn join(tx: &Connection, record: &str, a: i64, b: i64) -> Result<(Change, Change), StoreError> {
    let first = speech(tx, record, a)?;
    let second = speech(tx, record, b)?;
    if next_of(tx, record, &first)?.map(|(id, _)| id) != Some(b) {
        return Err(invalid("only neighbouring phrases are joined"));
    }
    let sources = |json: &str| {
        serde_json::from_str::<Vec<(i64, i64)>>(json)
            .map_err(|e| StoreError::Failed(format!("phrase sources: {e}")))
    };
    let mut all = sources(&first.sources)?;
    for source in sources(&second.sources)? {
        // The two halves of a split share their source.
        if !all.contains(&source) {
            all.push(source);
        }
    }
    let text = [first.text.as_str(), second.text.as_str()]
        .into_iter()
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let joined = PhraseRow {
        text,
        start_ms: first.start_ms.or(second.start_ms),
        end_ms: first.end_ms.max(second.end_ms),
        sources: serde_json::to_string(&all)
            .map_err(|e| StoreError::Failed(format!("phrase sources: {e}")))?,
        time_approx: first.time_approx || second.time_approx,
        ..first.clone()
    };
    Ok((
        Change {
            put: vec![joined],
            delete: vec![b],
            ..Change::default()
        },
        Change {
            put: vec![first, second],
            ..Change::default()
        },
    ))
}

fn set_texts(
    tx: &Connection,
    record: &str,
    texts: &[PhraseText],
) -> Result<(Change, Change), StoreError> {
    let (mut forward, mut inverse) = (Change::default(), Change::default());
    let mut seen = HashSet::new();
    for PhraseText { phrase_id, text } in texts {
        if !seen.insert(*phrase_id) {
            return Err(invalid("a phrase is named twice"));
        }
        let row = speech(tx, record, *phrase_id)?;
        if row.text == *text {
            continue;
        }
        forward.texts.push((*phrase_id, text.clone()));
        inverse.texts.push((*phrase_id, row.text));
    }
    Ok((forward, inverse))
}

/// Card 155: the texts of all the speech of the record, changed at once; the
/// snapshot to take back is the old text of each phrase that changed.
fn replace_all(
    tx: &Connection,
    record: &str,
    find: &str,
    replace: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Result<(Change, Change), StoreError> {
    let (mut forward, mut inverse) = (Change::default(), Change::default());
    let Some(finder) = super::find::Finder::new(find, case_sensitive, whole_word) else {
        return Ok((forward, inverse));
    };
    for row in phrases_of(tx, record)? {
        // A span that was not recognised is data.
        if row.kind != "speech" {
            continue;
        }
        let (text, count) = finder.replace(&row.text, replace);
        if count == 0 || text == row.text {
            continue;
        }
        forward.texts.push((row.id, text));
        inverse.texts.push((row.id, row.text));
    }
    Ok((forward, inverse))
}

/// Makes `change` to the phrases of the record.
fn run(tx: &Connection, record: &str, change: &Change) -> Result<(), StoreError> {
    if let Some(speakers) = &change.speakers {
        tx.execute("DELETE FROM speakers WHERE record_id = ?1", [record])?;
        for s in speakers {
            tx.execute(
                "INSERT INTO speakers (record_id, id, name, ordinal, from_separation, from_label)
                 VALUES (?1,?2,?3,?4,?5,?6)",
                params![record, s.id, s.name, s.ordinal, s.from_separation, s.from_label],
            )?;
        }
    }
    for (id, text) in &change.texts {
        tx.execute(
            "UPDATE phrases SET text = ?1 WHERE record_id = ?2 AND id = ?3",
            params![text, record, id],
        )?;
    }
    for id in &change.delete {
        tx.execute(
            "DELETE FROM phrases WHERE record_id = ?1 AND id = ?2",
            params![record, id],
        )?;
    }
    for row in &change.put {
        tx.execute(
            &format!(
                "INSERT OR REPLACE INTO phrases (record_id, {COLUMNS})
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)"
            ),
            params![
                record,
                row.id,
                row.ord,
                row.kind,
                row.start_ms,
                row.end_ms,
                row.text,
                row.speaker_id,
                row.speaker_manual,
                row.sources,
                row.time_approx,
            ],
        )?;
    }
    Ok(())
}

pub(super) fn revision_of(tx: &Connection, record: &str) -> Result<i64, StoreError> {
    tx.query_row("SELECT revision FROM records WHERE id = ?1", [record], |r| {
        r.get(0)
    })
    .optional()?
    .ok_or(StoreError::NotFound)
}

fn bump(tx: &Connection, record: &str) -> Result<i64, StoreError> {
    Ok(tx.query_row(
        "UPDATE records SET revision = revision + 1 WHERE id = ?1 RETURNING revision",
        [record],
        |r| r.get(0),
    )?)
}

/// Whether there is something to undo and to redo.
pub(super) fn history(tx: &Connection, record: &str) -> Result<(bool, bool), StoreError> {
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM ops WHERE record_id = ?1 AND undone = 0),
                EXISTS (SELECT 1 FROM ops WHERE record_id = ?1 AND undone = 1)",
        [record],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

#[derive(Clone, Copy)]
enum Walk {
    Undo,
    Redo,
}

impl RecordStore {
    /// One change of the document, made on the revision the caller saw. The
    /// answer is the revision after it; a change of nothing is not logged.
    pub(crate) fn apply(
        &self,
        id: &str,
        base_revision: i64,
        op: Op,
    ) -> Result<i64, StoreError> {
        let conn = self.conn();
        // Dropped without a commit, nothing of a refused operation stays.
        let tx = conn.unchecked_transaction()?;
        let revision = revision_of(&tx, id)?;
        if revision != base_revision {
            return Err(StoreError::Conflict);
        }
        let (forward, inverse) = match &op {
            Op::SetTexts { texts } => set_texts(&tx, id, texts)?,
            Op::SplitPhrase { phrase_id, at_char } => split(&tx, id, *phrase_id, *at_char)?,
            Op::JoinPhrases { a, b } => join(&tx, id, *a, *b)?,
            Op::ApplySeparation { separation_id } => {
                super::separation::apply(&tx, id, *separation_id)?
            }
            Op::RenameSpeaker { speaker_id, name } => rename_speaker(&tx, id, *speaker_id, name)?,
            Op::MergeSpeakers { from, into } => merge_speakers(&tx, id, *from, *into)?,
            Op::AssignSpeaker { phrases, to } => assign_speaker(&tx, id, phrases, to)?,
            Op::ReplaceAll { find, replace, case_sensitive, whole_word } => {
                replace_all(&tx, id, find, replace, *case_sensitive, *whole_word)?
            }
            Op::RestoreVersion { version } => super::versions::restore(&tx, id, *version)?,
        };
        if forward.texts.is_empty()
            && forward.put.is_empty()
            && forward.delete.is_empty()
            && forward.speakers.is_none()
        {
            return Ok(revision);
        }
        let json = |change: &Change| {
            serde_json::to_string(change).map_err(|e| StoreError::Failed(format!("operation: {e}")))
        };
        // Card 159: the text as it is, kept before it is changed.
        if let Some(reason) = op.snapshot_reason() {
            super::versions::snapshot(&tx, id, reason, None)?;
        }
        // A new operation ends what could be done again.
        tx.execute("DELETE FROM ops WHERE record_id = ?1 AND undone = 1", [id])?;
        tx.execute(
            "INSERT INTO ops (record_id, seq, kind, forward_json, inverse_json, at)
             VALUES (?1, (SELECT COALESCE(MAX(seq), 0) + 1 FROM ops WHERE record_id = ?1),
                     ?2, ?3, ?4, ?5)",
            params![
                id,
                op.name(),
                json(&forward)?,
                json(&inverse)?,
                Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            ],
        )?;
        run(&tx, id, &forward)?;
        let revision = bump(&tx, id)?;
        tx.commit()?;
        Ok(revision)
    }

    /// Takes the last operation back. With nothing to take back, nothing changes.
    pub(crate) fn undo(&self, id: &str) -> Result<i64, StoreError> {
        self.walk(id, Walk::Undo)
    }

    /// Does again the earliest operation that was taken back.
    pub(crate) fn redo(&self, id: &str) -> Result<i64, StoreError> {
        self.walk(id, Walk::Redo)
    }

    fn walk(&self, id: &str, walk: Walk) -> Result<i64, StoreError> {
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        let revision = revision_of(&tx, id)?;
        let query = match walk {
            Walk::Undo => {
                "SELECT seq, inverse_json FROM ops WHERE record_id = ?1 AND undone = 0
                 ORDER BY seq DESC LIMIT 1"
            }
            Walk::Redo => {
                "SELECT seq, forward_json FROM ops WHERE record_id = ?1 AND undone = 1
                 ORDER BY seq LIMIT 1"
            }
        };
        let Some((seq, json)) = tx
            .query_row(query, [id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })
            .optional()?
        else {
            return Ok(revision);
        };
        let change: Change = serde_json::from_str(&json)
            .map_err(|e| StoreError::Failed(format!("operation: {e}")))?;
        run(&tx, id, &change)?;
        tx.execute(
            "UPDATE ops SET undone = ?1 WHERE record_id = ?2 AND seq = ?3",
            params![matches!(walk, Walk::Undo), id, seq],
        )?;
        let revision = bump(&tx, id)?;
        tx.commit()?;
        Ok(revision)
    }
}
