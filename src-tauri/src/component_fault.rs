//! Card 116: the code a job error carries when it is about a component. The window reads the code,
//! never the words, and offers the matching button. It stands at the end, so the text before it
//! keeps its shape.

use std::path::Path;

use crate::components::{self, UsedCopy};
use crate::process_kill::SpawnError;

/// `text` of a program that was not found.
pub fn missing(component: &str, text: &str) -> String {
    format!("{text} [componentMissing:{component}]")
}

/// `text` and the system's words for a program that could not be started. A copy that a new
/// download would not replace is told apart: `componentBundled`, `componentOwn`.
pub fn spawn_failed(program: &Path, text: &str, error: &std::io::Error) -> String {
    let text = format!("{text}: {error}");
    let Some(component) = component_of(program) else { return text };
    let code = match components::copy_of(component, program) {
        UsedCopy::Bundled => "componentBundled",
        UsedCopy::Own => "componentOwn",
        UsedCopy::Replaceable if error.kind() == std::io::ErrorKind::NotFound => {
            return missing(component, &text)
        }
        UsedCopy::Replaceable => "componentBroken",
    };
    format!("{text} [{code}:{component}]")
}

/// Like `spawn_failed` for a process tree: a failure to control a started program is not the
/// program's, so it carries no code.
pub fn tree_failed(program: &Path, text: &str, error: &SpawnError) -> String {
    match error {
        SpawnError::Start(e) => spawn_failed(program, text, e),
        SpawnError::Contain(e) => format!("{text}: {e}"),
    }
}

fn component_of(program: &Path) -> Option<&'static str> {
    let stem = program.file_stem()?.to_str()?.to_ascii_lowercase();
    if stem.starts_with("yt-dlp") {
        Some("yt-dlp")
    } else if stem == "ffmpeg" || stem == "ffprobe" {
        Some("ffmpeg")
    } else if stem == "deno" {
        Some("deno")
    } else if stem.starts_with("whisper") || stem == "main" {
        Some("whisper-cli")
    } else {
        None
    }
}
