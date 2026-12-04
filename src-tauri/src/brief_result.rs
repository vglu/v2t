//! The summary as data (card 87): the one source of the PDF, the Markdown, what
//! the window shows and the text for the clipboard. Saved next to the documents
//! as `<name>.brief.json`.

use serde::{Deserialize, Serialize};

use crate::brief_provider::{
    BriefBusinessRule, BriefEdgeCase, BriefFormula, BriefGlossaryEntry, BriefRisk, BriefWorkItem,
    BriefWorkedExample,
};
use crate::settings::BriefDocMode;

/// A decision or an open question.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultItem {
    pub text: String,
    /// Place in the transcript, `HH:MM:SS`, when known.
    pub time: Option<String>,
}

/// A task. Who was not named and what has no deadline stay empty.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultTask {
    pub description: String,
    pub assignee: Option<String>,
    pub deadline: Option<String>,
    pub time: Option<String>,
}

/// Who made the summary; empty when no service is named in the settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MadeBy {
    pub provider: String,
    pub model: String,
    pub host: String,
}

/// What the summary lacks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Incomplete {
    /// Made from the text only.
    pub without_frames: bool,
    pub transcript_gaps: bool,
    /// What the user should be told about the missing screenshots.
    pub note: Option<String>,
    /// Parts of the export that did not come out, e.g. `markdown`. A part of a
    /// long transcript is never listed: its failure fails the whole summary.
    pub missing_parts: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BriefResult {
    pub version: u32,
    pub kind: BriefDocMode,
    pub title: String,
    pub date: String,
    pub duration_secs: f64,
    pub source: String,
    pub summary: String,
    pub purpose: String,
    pub decisions: Vec<ResultItem>,
    pub tasks: Vec<ResultTask>,
    pub open_questions: Vec<ResultItem>,
    pub attendees: Vec<String>,
    pub scope_in: Vec<String>,
    pub scope_out: Vec<String>,
    pub acceptance_criteria: Vec<String>,
    pub release_notes: Vec<String>,
    pub risks: Vec<BriefRisk>,
    pub glossary: Vec<BriefGlossaryEntry>,
    pub business_rules: Vec<BriefBusinessRule>,
    pub formulas: Vec<BriefFormula>,
    pub worked_examples: Vec<BriefWorkedExample>,
    pub edge_cases: Vec<BriefEdgeCase>,
    pub work_items: Vec<BriefWorkItem>,
    pub made_by: MadeBy,
    pub incomplete: Incomplete,
}

/// The summary as plain text, for the clipboard.
pub(crate) fn brief_plain_text(_result: &BriefResult) -> String {
    String::new()
}

/// A saved summary, for the window.
pub(crate) fn read(
    _path: &str,
    _results: Option<&str>,
    _records: &[String],
) -> Result<BriefResult, String> {
    Err("brief-unread: not implemented".to_string())
}
