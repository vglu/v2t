//! The summary as data (card 87): the one source of the PDF, the Markdown, what
//! the window shows and the text for the clipboard. Saved next to the documents
//! as `<name>.brief.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::api_folders::{is_inside, is_network, plain_path};
use crate::brief_pdf::normalize_timestamp_display;
use crate::brief_provider::{
    BriefBusinessRule, BriefDoc, BriefEdgeCase, BriefFormula, BriefGlossaryEntry, BriefRisk,
    BriefWorkItem, BriefWorkedExample,
};
use crate::record_text::{self, Refusal};
use crate::settings::{AppSettings, BriefDocMode, BriefProviderKind};

const VERSION: u32 = 1;

/// Far above any real summary.
const MAX_BYTES: u64 = 5 * 1024 * 1024;

const ENDING: &str = ".brief.json";

/// `talk.brief.json` beside `talk.brief.pdf`, `talk.fdd.brief.json` beside
/// `talk.fdd.pdf`: the two kinds never share a name.
pub(crate) fn file_name(stem: &str, kind: BriefDocMode) -> String {
    match kind {
        BriefDocMode::Brief => format!("{stem}{ENDING}"),
        BriefDocMode::Fdd => format!("{stem}.fdd{ENDING}"),
    }
}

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

impl MadeBy {
    /// The service the settings name. Only the host of an address is kept: the
    /// rest of it may carry a key.
    pub(crate) fn from_settings(settings: &AppSettings) -> Self {
        let (provider, model, host) = match settings.brief_provider {
            BriefProviderKind::NotChosen => return Self::default(),
            BriefProviderKind::Gemini => (
                "gemini",
                settings.effective_brief_model(),
                "generativelanguage.googleapis.com".to_string(),
            ),
            BriefProviderKind::OpenAiCompatible => (
                "openAiCompatible",
                settings.brief_openai_model.clone(),
                reqwest::Url::parse(settings.brief_base_url.trim())
                    .ok()
                    .and_then(|url| url.host_str().map(str::to_string))
                    .unwrap_or_default(),
            ),
        };
        Self {
            provider: provider.to_string(),
            model,
            host,
        }
    }
}

/// What the model wrote for a name or a date that nobody said is no name and no
/// date.
fn stated(value: &str) -> Option<String> {
    let value = value.trim();
    let nothing = ["", "not stated", "not specified", "n/a", "-", "—"];
    (!nothing.contains(&value.to_lowercase().as_str())).then(|| value.to_string())
}

fn mark(timestamp: &str) -> Option<String> {
    Some(normalize_timestamp_display(timestamp)).filter(|time| !time.is_empty())
}

impl BriefResult {
    pub fn from_doc(doc: &BriefDoc, made_by: MadeBy, without_frames: bool) -> Self {
        let item = |item: &crate::brief_provider::BriefItem| ResultItem {
            text: item.text.clone(),
            time: mark(&item.timestamp),
        };
        Self {
            version: VERSION,
            kind: doc.doc_mode,
            title: doc.title.clone(),
            date: doc.date.clone(),
            duration_secs: doc.duration_secs,
            source: doc.source.clone(),
            summary: doc.summary.clone(),
            purpose: doc.purpose.clone(),
            decisions: doc.decisions.iter().map(item).collect(),
            tasks: doc
                .action_items
                .iter()
                .map(|task| ResultTask {
                    description: task.what.clone(),
                    assignee: stated(&task.who),
                    deadline: stated(&task.deadline),
                    time: mark(&task.timestamp),
                })
                .collect(),
            open_questions: doc.open_questions.iter().map(item).collect(),
            attendees: doc.attendees.clone(),
            scope_in: doc.scope_in.clone(),
            scope_out: doc.scope_out.clone(),
            acceptance_criteria: doc.acceptance_criteria.clone(),
            release_notes: doc.release_notes.clone(),
            risks: doc.risks.clone(),
            glossary: doc.glossary.clone(),
            business_rules: doc.business_rules.clone(),
            formulas: doc.formulas.clone(),
            worked_examples: doc.worked_examples.clone(),
            edge_cases: doc.edge_cases.clone(),
            work_items: doc.work_items.clone(),
            made_by,
            incomplete: Incomplete {
                without_frames: without_frames || doc.without_frames,
                transcript_gaps: doc.has_transcript_gaps,
                note: doc.no_video_warning.clone(),
                missing_parts: Vec::new(),
            },
        }
    }

    /// What the reader is told about the gaps of this summary.
    pub(crate) fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        match &self.incomplete.note {
            Some(note) => notes.push(note.clone()),
            None if self.incomplete.without_frames => {
                notes.push("Without frames: this document is made from the text only.".to_string())
            }
            None => {}
        }
        if self.incomplete.transcript_gaps {
            notes.push(
                "Transcript may contain ASR gaps. Verify decisions against the recording."
                    .to_string(),
            );
        }
        notes
    }

    pub(crate) fn made_by_line(&self) -> Option<String> {
        let MadeBy { model, host, .. } = &self.made_by;
        match (model.is_empty(), host.is_empty()) {
            (true, true) => None,
            (false, true) => Some(format!("Made by: {model}")),
            (true, false) => Some(format!("Made by: {host}")),
            (false, false) => Some(format!("Made by: {model} ({host})")),
        }
    }

    /// The summary where the purpose of an FDD took its place.
    pub(crate) fn summary_beside_purpose(&self) -> Option<&str> {
        let summary = self.summary.trim();
        (!self.purpose.is_empty() && !summary.is_empty() && summary != self.purpose.trim())
            .then_some(self.summary.as_str())
    }
}

impl ResultTask {
    /// `Who: … <separator> Deadline: …`, only with what was said.
    pub(crate) fn owner(&self, separator: &str) -> Option<String> {
        let known: Vec<String> = [("Who", &self.assignee), ("Deadline", &self.deadline)]
            .into_iter()
            .filter_map(|(label, value)| value.as_ref().map(|v| format!("{label}: {v}")))
            .collect();
        (!known.is_empty()).then(|| known.join(separator))
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn at(time: Option<&str>) -> String {
    time.filter(|t| !t.is_empty())
        .map(|t| format!(" [{t}]"))
        .unwrap_or_default()
}

/// The summary as plain text, for the clipboard.
pub fn brief_plain_text(result: &BriefResult) -> String {
    let mut head: Vec<String> = vec![one_line(&result.title), result.date.clone()];
    head.extend(result.made_by_line());
    head.extend(result.notes());
    head.retain(|line| !line.is_empty());
    let mut blocks = vec![head.join("\n")];

    let mut section = |heading: &str, lines: Vec<String>| {
        if !lines.is_empty() {
            blocks.push(format!("{heading}\n{}", lines.join("\n")));
        }
    };
    let text = |value: &str| -> Vec<String> {
        value
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect()
    };
    let bullet = |value: String| format!("- {}", one_line(&value));
    let bullets = |all: &[String]| all.iter().map(|s| bullet(s.clone())).collect::<Vec<_>>();
    let items = |all: &[ResultItem]| {
        all.iter()
            .map(|i| bullet(format!("{}{}", i.text, at(i.time.as_deref()))))
            .collect::<Vec<_>>()
    };

    section("Summary", text(&result.summary));
    section("Purpose", text(&result.purpose));
    section("Decisions", items(&result.decisions));
    section(
        "Tasks",
        result
            .tasks
            .iter()
            .map(|task| {
                let owner = task
                    .owner("; ")
                    .map(|o| format!(" ({o})"))
                    .unwrap_or_default();
                let time = at(task.time.as_deref());
                bullet(format!("{}{time}{owner}", task.description))
            })
            .collect(),
    );
    section("Open questions", items(&result.open_questions));
    section("Attendees", bullets(&result.attendees));
    section("In scope", bullets(&result.scope_in));
    section("Out of scope", bullets(&result.scope_out));
    section("Acceptance criteria", bullets(&result.acceptance_criteria));
    section(
        "Risks",
        result
            .risks
            .iter()
            .map(|r| bullet(format!("[{}] {}", r.severity.to_uppercase(), r.text)))
            .collect(),
    );
    section(
        "Glossary",
        result
            .glossary
            .iter()
            .map(|g| bullet(format!("{}: {}", g.term, g.meaning)))
            .collect(),
    );
    section(
        "Business rules",
        result
            .business_rules
            .iter()
            .map(|r| {
                let time = at(mark(&r.timestamp).as_deref());
                bullet(format!("{} — {}{time}", r.id, r.text))
            })
            .collect(),
    );
    section(
        "Formulas",
        result
            .formulas
            .iter()
            .map(|f| {
                let more: String = [("Inputs", &f.inputs), ("Example", &f.example)]
                    .into_iter()
                    .filter(|(_, value)| !value.is_empty())
                    .map(|(label, value)| format!("; {label}: {value}"))
                    .collect();
                bullet(format!("{}: {}{more}", f.name, f.formula))
            })
            .collect(),
    );
    section(
        "Worked examples",
        result
            .worked_examples
            .iter()
            .map(|e| {
                let time = at(mark(&e.timestamp).as_deref());
                bullet(format!("{}{time}: {}", e.title, e.steps.join("; ")))
            })
            .collect(),
    );
    section(
        "Edge cases",
        result
            .edge_cases
            .iter()
            .map(|e| bullet(format!("{}: {}", e.case, e.expected)))
            .collect(),
    );
    section(
        "Work items",
        result
            .work_items
            .iter()
            .map(|w| bullet(format!("#{} {}", w.id, w.title)))
            .collect(),
    );
    section("Release notes", bullets(&result.release_notes));

    blocks.retain(|block| !block.is_empty());
    blocks.join("\n\n")
}

/// The tasks alone, one on a line: `who — what — deadline`, only with what was
/// said (card 87: nothing is written in place of an empty name or date).
pub fn brief_tasks_text(result: &BriefResult) -> String {
    result
        .tasks
        .iter()
        .map(|task| {
            [
                task.assignee.as_deref(),
                Some(task.description.as_str()),
                task.deadline.as_deref(),
            ]
            .into_iter()
            .flatten()
            .map(one_line)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" — ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether `path` is a summary of the record whose transcript is `stored`: beside
/// it, under its name (`name`, `name (2)`, with `.fdd` for an FDD).
fn is_summary_of(path: &Path, stored: &str) -> bool {
    let Ok(stored) = plain_path(stored) else {
        return false;
    };
    let (Some(dir), Some(folder)) = (path.parent(), stored.parent()) else {
        return false;
    };
    // The same folder, segment for segment, as in `record_text`.
    if is_network(&stored) || !is_inside(dir, folder) || !is_inside(folder, dir) {
        return false;
    }
    let (Some(name), Some(stem)) = (
        path.file_name().and_then(|n| n.to_str()),
        stored.file_stem().and_then(|n| n.to_str()),
    ) else {
        return false;
    };
    let Some(name) = name.strip_suffix(ENDING) else {
        return false;
    };
    let unnumbered = |name: &str| {
        name == stem
            || name
                .strip_prefix(stem)
                .and_then(|rest| rest.strip_prefix(" ("))
                .and_then(|rest| rest.strip_suffix(')'))
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    unnumbered(name) || name.strip_suffix(".fdd").is_some_and(unnumbered)
}

/// A saved summary, for the window. The window names the path, so it is held to
/// the rules of `record_text`: a result file in the results folder, or beside the
/// transcript of a stored record (`records`).
pub(crate) fn read(
    path: &str,
    results: Option<&str>,
    records: &[String],
) -> Result<BriefResult, String> {
    let outside = "brief-outside: this file is not the summary of a record";
    let is_result = |path: &Path| {
        path.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(ENDING))
    };
    let of_record = |real: &Path| records.iter().any(|stored| is_summary_of(real, stored));
    let real = record_text::locate(path, results, &is_result, &of_record).map_err(|refusal| {
        match refusal {
            Refusal::Outside => outside,
            Refusal::TooLong => "brief-path-too-long: the path of this file is too long",
            Refusal::Missing => "brief-missing: the file of this summary is not there",
        }
        .to_string()
    })?;
    let unreadable = || "brief-not-readable: this file is not a saved summary".to_string();
    if std::fs::metadata(&real).map_err(|_| unreadable())?.len() > MAX_BYTES {
        return Err("brief-too-large: the file of this summary is over 5 MB".to_string());
    }
    let bytes = std::fs::read(&real).map_err(|_| unreadable())?;
    serde_json::from_slice::<BriefResult>(&bytes)
        .ok()
        .filter(|result| result.version == VERSION)
        .ok_or_else(unreadable)
}

/// The text of a saved summary for the clipboard, under the rules of [`read`].
pub(crate) fn clipboard(
    path: &str,
    results: Option<&str>,
    records: &[String],
) -> Result<String, String> {
    read(path, results, records).map(|result| brief_plain_text(&result))
}

/// The tasks of a saved summary for the clipboard, under the rules of [`read`].
pub(crate) fn tasks_clipboard(
    path: &str,
    results: Option<&str>,
    records: &[String],
) -> Result<String, String> {
    read(path, results, records).map(|result| brief_tasks_text(&result))
}

/// The files of the summary of a record, for the window to show and open.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BriefFiles {
    /// The saved result, for [`read`].
    pub data: String,
    pub pdf: Option<String>,
    pub markdown: Option<String>,
    /// The VTT pair of the transcript: where in the text a time mark points.
    pub timed: Option<String>,
}

/// The newest summary of the record whose transcript is `transcript`. It lies
/// beside it under its name (see `brief_input::free_stem`), so the window does
/// not have to guess. Only what [`read`] accepts is taken.
pub(crate) fn find(
    transcript: &str,
    results: Option<&str>,
    records: &[String],
) -> Option<BriefFiles> {
    let stored = plain_path(transcript).ok()?;
    let results_folder = results.and_then(|folder| plain_path(folder.trim()).ok());
    // A network path is not even listed unless the user's results folder has it.
    if !stored.is_absolute()
        || (is_network(&stored)
            && !results_folder
                .as_deref()
                .is_some_and(|folder| is_inside(&stored, folder)))
    {
        return None;
    }
    let dir = stored.parent()?;
    let stem = stored.file_stem()?.to_str()?;

    let mut best: Option<((std::time::SystemTime, u64), PathBuf, BriefResult)> = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let file = entry.file_name();
        let Some(name) = file.to_str().and_then(|n| n.strip_suffix(ENDING)) else {
            continue;
        };
        let base = name.strip_suffix(".fdd").unwrap_or(name);
        let number = if base == stem {
            1
        } else {
            let numbered = base
                .strip_prefix(stem)
                .and_then(|rest| rest.strip_prefix(" ("))
                .and_then(|rest| rest.strip_suffix(')'))
                .and_then(|n| n.parse::<u64>().ok());
            match numbered {
                // `talk (2).txt` is a record of its own, and so are its files.
                Some(n) if !dir.join(format!("{base}.txt")).is_file() => n,
                _ => continue,
            }
        };
        let path = entry.path();
        let Some(path_text) = path.to_str() else {
            continue;
        };
        let Ok(result) = read(path_text, results, records) else {
            continue;
        };
        let written = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        let order = (written, number);
        if best.as_ref().is_none_or(|(other, ..)| order > *other) {
            best = Some((order, path, result));
        }
    }

    let (_, data, result) = best?;
    let name = data.file_name()?.to_str()?.strip_suffix(ENDING)?;
    let documents = match result.kind {
        BriefDocMode::Brief => format!("{name}.brief"),
        // The name of an FDD result already ends in `.fdd`.
        BriefDocMode::Fdd => name.to_string(),
    };
    let document = |ending: &str| {
        let path = dir.join(format!("{documents}.{ending}"));
        path.is_file()
            .then(|| path.to_str().map(str::to_string))
            .flatten()
    };
    Some(BriefFiles {
        data: data.to_str()?.to_string(),
        pdf: document("pdf"),
        markdown: document("md"),
        timed: timed_pair(transcript, results, records),
    })
}

/// The VTT beside a transcript that may be read, when its words are the same.
fn timed_pair(transcript: &str, results: Option<&str>, records: &[String]) -> Option<String> {
    let is_text = |path: &Path| {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("txt"))
    };
    let of_record = |real: &Path| {
        records
            .iter()
            .filter_map(|stored| plain_path(stored).ok())
            .any(|stored| is_inside(real, &stored) && is_inside(&stored, real))
    };
    let real = record_text::locate(transcript, results, &is_text, &of_record).ok()?;
    crate::brief_input::read_input(&real).ok()?.vtt
}
