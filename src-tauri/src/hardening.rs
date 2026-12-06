//! Rules that keep the webview from steering the app into running or opening
//! arbitrary things (card 63). Pure functions, so that tests can check them.

use std::path::{Component, Path, PathBuf};

/// The absolute path of a Windows system program, never a search by name
/// (a same-named file next to the exe or in the working directory is not run).
pub(crate) fn windows_system_tool(relative: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32").join(relative)
}

fn is_unc(path: &Path) -> bool {
    let s = path.to_string_lossy();
    s.starts_with(r"\\") || s.starts_with("//")
}

/// Whether a path sent from the webview may be run as `yt-dlp --version`:
/// an absolute local path to a file named like the yt-dlp release binaries.
pub(crate) fn is_yt_dlp_candidate(path: &Path) -> bool {
    if !path.is_absolute() || is_unc(path) {
        return false;
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return false;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    let extension = Path::new(&name).extension().and_then(|e| e.to_str());
    name.starts_with("yt-dlp") && matches!(extension, None | Some("exe"))
}

const OPENABLE_EXTENSIONS: &[&str] = &["txt", "md", "vtt", "srt", "json", "pdf", "docx"];

/// Whether a path sent from the webview may be opened with the default program:
/// an existing local file of a document type the app writes. Never a program,
/// a script or a shortcut.
pub(crate) fn is_openable_result(path: &Path) -> bool {
    if !path.is_absolute() || is_unc(path) || !path.is_file() {
        return false;
    }
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| OPENABLE_EXTENSIONS.iter().any(|ok| e.eq_ignore_ascii_case(ok)))
}
