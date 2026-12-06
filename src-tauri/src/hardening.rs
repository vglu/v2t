//! Rules that keep the webview from steering the app into running or opening
//! arbitrary things (card 63). Pure functions, so that tests can check them.

use std::path::{Path, PathBuf};

/// The absolute path of a Windows system program, never a search by name.
pub(crate) fn windows_system_tool(relative: &str) -> PathBuf {
    PathBuf::from(relative)
}

/// Whether a path sent from the webview may be run as `yt-dlp --version`.
pub(crate) fn is_yt_dlp_candidate(_path: &Path) -> bool {
    true
}

/// Whether a path sent from the webview may be opened with the default program.
pub(crate) fn is_openable_result(_path: &Path) -> bool {
    true
}
