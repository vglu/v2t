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

/// The real file to open for a path the window names (card 63, S1): a document of a
/// type the app writes, lying in the results folder, or the very file a stored
/// record names. Links are resolved first, so a link or junction leading out is
/// refused; the type is judged on the resolved path too.
pub(crate) fn locate_openable_result(
    path: &str,
    results: Option<&str>,
    records: &[String],
) -> Result<PathBuf, String> {
    use crate::api_folders::{is_inside, is_network, plain_path};
    let refuse = || format!("Not an openable result file: {path}");
    let of_openable_type = |p: &Path| has_openable_extension(p);
    let of_record = |real: &Path| {
        records.iter().any(|stored| {
            plain_path(stored)
                .ok()
                .filter(|s| !is_network(s))
                .is_some_and(|s| is_inside(real, &s) && is_inside(&s, real))
        })
    };
    let real = crate::record_text::locate(path, results, &of_openable_type, &of_record)
        .map_err(|_| refuse())?;
    // The form the system opens: no `\\?\` prefix.
    let plain = plain_path(&real.to_string_lossy()).map_err(|_| refuse())?;
    if !has_openable_extension(&plain) || !is_openable_result(&plain) {
        return Err(refuse());
    }
    Ok(plain)
}

/// Where the failed links may be written (card 63, S2): a `.txt` file inside the
/// results folder, a copy only in the results folder. Missing folders are created
/// later, and only below it. Nothing is touched here.
pub(crate) fn check_links_target(
    file: &Path,
    copy: Option<&Path>,
    results: Option<&str>,
) -> Result<(), String> {
    use crate::api_folders::{is_inside, plain_path, resolve};
    let results = results
        .map(str::trim)
        .filter(|r| Path::new(r).is_absolute())
        .and_then(|r| plain_path(r).ok())
        .and_then(|r| resolve(&r).ok())
        .ok_or_else(|| "The results folder is not set".to_string())?;
    let inside = |p: &Path| -> bool {
        p.is_absolute()
            && plain_path(&p.to_string_lossy())
                .ok()
                .and_then(|p| resolve(&p).ok())
                .is_some_and(|real| is_inside(&real, &results))
    };
    let is_txt = file
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("txt"));
    if !is_txt {
        return Err("The links file must be a .txt file".to_string());
    }
    if !inside(file) {
        return Err("The links file must be in the results folder".to_string());
    }
    if let Some(copy) = copy {
        if !inside(copy) {
            return Err("The copy of the links must go to the results folder".to_string());
        }
    }
    Ok(())
}

/// Paths of programs and folders that come with the settings the window sends to a
/// job command (card 131, A). Checked before anything is started or touched.
pub(crate) fn check_window_settings(
    window: &crate::settings::AppSettings,
    saved_output: Option<&str>,
) -> Result<(), String> {
    // An empty path means the app's own choice. A path that does not exist falls
    // back to it later (deps.rs), so only the form of the path is judged here.
    let local = [
        ("ffmpeg", &window.ffmpeg_path),
        ("yt-dlp", &window.yt_dlp_path),
        ("whisper-cli", &window.whisper_cli_path),
        ("diarize python", &window.diarize_python_path),
        ("diarize script", &window.diarize_script_path),
        ("whisper models folder", &window.whisper_models_dir),
    ];
    for (label, value) in local {
        let Some(value) = given(value.as_deref()) else { continue };
        let path = Path::new(value);
        if !is_plain_absolute(path) || is_unc(path) {
            return Err(format!("The {label} path must be a full local path: {value}"));
        }
    }
    match given(window.output_dir.as_deref()) {
        Some(dir) => check_window_output_dir(dir, saved_output),
        None => Ok(()),
    }
}

/// The results folder the window names for a job (card 131, A): a full path without
/// `..`; a network folder only when it is the saved results folder.
pub(crate) fn check_window_output_dir(dir: &str, saved_output: Option<&str>) -> Result<(), String> {
    let dir = dir.trim();
    let path = Path::new(dir);
    if !is_plain_absolute(path) {
        return Err(format!("The results folder must be a full path: {dir}"));
    }
    if is_unc(path) && given(saved_output) != Some(dir) {
        return Err(format!("The results folder is not the saved one: {dir}"));
    }
    Ok(())
}

fn given(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

fn is_plain_absolute(path: &Path) -> bool {
    path.is_absolute() && !path.components().any(|c| matches!(c, Component::ParentDir))
}

fn has_openable_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| OPENABLE_EXTENSIONS.iter().any(|ok| e.eq_ignore_ascii_case(ok)))
}

const OPENABLE_EXTENSIONS: &[&str] = &["txt", "md", "vtt", "srt", "json", "pdf", "docx"];

/// Whether a path sent from the webview may be opened with the default program:
/// an existing local file of a document type the app writes. Never a program,
/// a script or a shortcut.
pub(crate) fn is_openable_result(path: &Path) -> bool {
    if !path.is_absolute() || is_unc(path) || !path.is_file() {
        return false;
    }
    has_openable_extension(path)
}
