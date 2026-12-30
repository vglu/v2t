//! Which result files the window may read or open, as Rust itself knows them.
//! The window only names a path; nothing it sends makes a path allowed.

use serde_json::{json, Value};

use crate::api_job_registry::ApiJobRegistry;
use crate::{brief_result, hardening, record_text};

/// The rows Rust knows of: the stored queue of the window and the REST jobs that
/// wrote a transcript (their `options.outputDir` may lie anywhere).
pub(crate) struct Known {
    rows: Vec<Value>,
}

impl Known {
    pub(crate) fn new(queue: Vec<Value>, api: &ApiJobRegistry) -> Self {
        let mut rows = queue;
        rows.extend(api.list().into_iter().filter_map(|job| {
            job.transcript_path.map(|transcript| {
                json!({
                    "id": job.id,
                    "transcriptPath": transcript,
                    "kind": job.source_kind,
                    "source": job.source,
                    "displayLabel": job.display_label,
                })
            })
        }));
        Self { rows }
    }

    pub(crate) fn row(&self, id: &str) -> Option<Value> {
        self.rows.iter().find(|row| row["id"].as_str() == Some(id)).cloned()
    }

    fn transcripts(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter_map(|row| row["transcriptPath"].as_str().map(str::to_string))
            .collect()
    }

    /// `read_record_text`. A row may not be saved yet, or the queue not
    /// readable: then only the results folder allows a file.
    pub(crate) fn text(&self, id: &str, path: &str, results: Option<&str>) -> Result<String, String> {
        let stored = self.row(id);
        record_text::read(path, results, stored.as_ref().and_then(|row| row["transcriptPath"].as_str()))
    }

    /// `open_result_file`: the file to open.
    pub(crate) fn openable(
        &self,
        path: &str,
        results: Option<&str>,
    ) -> Result<std::path::PathBuf, String> {
        hardening::locate_openable_result(path, results, &self.transcripts())
    }

    pub(crate) fn brief(
        &self,
        path: &str,
        results: Option<&str>,
    ) -> Result<brief_result::BriefResult, String> {
        brief_result::read(path, results, &self.transcripts())
    }

    pub(crate) fn brief_clipboard(
        &self,
        path: &str,
        results: Option<&str>,
        tasks: bool,
    ) -> Result<String, String> {
        let text = if tasks {
            brief_result::tasks_clipboard
        } else {
            brief_result::clipboard
        };
        text(path, results, &self.transcripts())
    }

    pub(crate) fn brief_files(
        &self,
        transcript: &str,
        results: Option<&str>,
    ) -> Option<brief_result::BriefFiles> {
        brief_result::find(transcript, results, &self.transcripts())
    }
}
