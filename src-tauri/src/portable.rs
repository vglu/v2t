//! Card 120: the Portable ZIP.
//!
//! A portable copy is a folder unpacked from the ZIP with the marker file [`PORTABLE_MARKER`] beside
//! the program. The marker changes one thing: the app does not offer to install a new version of
//! itself (there is no installer to run). Data, settings and keys stay where an installed copy keeps
//! them (the per-user data folder and the OS credential store), never in the program folder.

use std::path::Path;

/// Name of the marker file beside the program (`v2t.exe`) in the Portable ZIP.
pub const PORTABLE_MARKER: &str = "portable.txt";

/// True when `exe_dir` (the folder of the program) holds the portable marker file.
pub fn is_portable(exe_dir: &Path) -> bool {
    let _ = exe_dir;
    unimplemented!("card 120")
}

/// May the app offer to install a new version of itself? Not from a portable folder.
/// Card 122 (updater) must call [`app_update_allowed`] before it offers an install.
#[allow(dead_code)]
pub fn app_update_allowed_in(exe_dir: Option<&Path>) -> bool {
    let _ = exe_dir;
    unimplemented!("card 120")
}

/// [`app_update_allowed_in`] for the folder of the running program.
#[allow(dead_code)]
pub fn app_update_allowed() -> bool {
    app_update_allowed_in(crate::components::exe_dir().as_deref())
}

/// The readable text shown when the window cannot be opened (most often: no WebView2 Runtime).
pub fn startup_failure_text(error: &str) -> String {
    let _ = error;
    unimplemented!("card 120")
}

#[cfg(test)]
#[path = "portable_tests.rs"]
mod tests;
