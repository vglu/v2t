//! Card 116: the code a job error carries when it is about a component. The window reads the code,
//! never the words, and offers the matching button. It stands at the end, so the text before it
//! keeps its shape.

use std::path::Path;

/// `text` of a program that was not found.
pub fn missing(component: &str, text: &str) -> String {
    format!("{text} [componentMissing:{component}]")
}

/// `text` and the system's words for a program that could not be started.
pub fn spawn_failed(program: &Path, text: &str, error: &std::io::Error) -> String {
    let text = format!("{text}: {error}");
    let Some(component) = component_of(program) else { return text };
    if error.kind() == std::io::ErrorKind::NotFound {
        missing(component, &text)
    } else {
        format!("{text} [componentBroken:{component}]")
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
