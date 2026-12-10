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
    exe_dir.join(PORTABLE_MARKER).is_file()
}

/// May the app offer to install a new version of itself? Not from a portable folder.
/// Card 122 (updater) must call [`app_update_allowed`] before it offers an install.
#[allow(dead_code)]
pub fn app_update_allowed_in(exe_dir: Option<&Path>) -> bool {
    !exe_dir.is_some_and(is_portable)
}

/// [`app_update_allowed_in`] for the folder of the running program.
#[allow(dead_code)]
pub fn app_update_allowed() -> bool {
    app_update_allowed_in(crate::components::exe_dir().as_deref())
}

/// The readable text shown when the window cannot be opened (most often: no WebView2 Runtime).
pub fn startup_failure_text(error: &str) -> String {
    const URL: &str = "https://developer.microsoft.com/microsoft-edge/webview2/";
    format!(
        "v2t could not open its window.\n\
         The most likely reason: Microsoft Edge WebView2 Runtime is not installed (the Portable ZIP \
         does not install it). Install the \"Evergreen\" WebView2 Runtime from {URL} and start v2t \
         again.\n\n\
         v2t не смог открыть окно.\n\
         Скорее всего, не установлен Microsoft Edge WebView2 Runtime (Portable ZIP его не ставит). \
         Установите WebView2 Runtime «Evergreen» с {URL} и запустите v2t снова.\n\n\
         Error / Ошибка: {error}"
    )
}

/// Shows [`startup_failure_text`] (stderr, and a message box on Windows) when the app cannot be
/// built, typically because the window cannot be created. Not checked on a machine without WebView2
/// (card 124).
pub fn report_startup_failure(error: &str) {
    let text = startup_failure_text(error);
    eprintln!("{text}");
    #[cfg(windows)]
    message_box(&text, "v2t");
}

/// `MessageBoxW` of user32 (already linked by every windowed program); no new dependency.
#[cfg(windows)]
fn message_box(text: &str, title: &str) {
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(hwnd: *mut core::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
    }
    const MB_ICONERROR: u32 = 0x10;
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (text, title) = (wide(text), wide(title));
    // SAFETY: both buffers are NUL-terminated UTF-16 and live until the call returns; no owner window.
    unsafe {
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_ICONERROR);
    }
}

#[cfg(test)]
#[path = "portable_tests.rs"]
mod tests;
