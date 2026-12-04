//! Which local paths a REST request may name (card 46, part B).
//!
//! Allowed: the results folder from Settings plus `apiServer.allowedFolders`.
//! A path is judged by where it really leads: links and junctions are resolved,
//! and folders are compared segment by segment, never as string prefixes. What
//! cannot be judged is refused: `..`, device paths, alternate data streams,
//! links without a target. A network path that is not listed is refused before
//! it is touched, so a request cannot make this computer sign in to a server.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::pipeline;
use crate::settings::AppSettings;

const WHERE: &str = "Settings → REST API → Allowed folders";

/// The folders of one request, from the settings as they were saved.
pub(crate) struct AllowedFolders(Vec<PathBuf>);

impl AllowedFolders {
    /// Listed entries must be absolute; others are ignored.
    pub(crate) fn from_settings(settings: &AppSettings) -> Self {
        let results = settings
            .output_dir
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .and_then(|d| std::path::absolute(d).ok())
            .and_then(|d| d.to_str().map(str::to_string));
        let listed = settings
            .api_server
            .allowed_folders
            .iter()
            .map(|f| f.trim().to_string())
            .filter(|f| Path::new(f).is_absolute());
        Self(
            results
                .into_iter()
                .chain(listed)
                .filter_map(|f| plain_path(&f).ok())
                .collect(),
        )
    }

    /// `Ok` when `path` leads into one of the folders.
    fn contains(&self, path: &str) -> Result<bool, &'static str> {
        let path = plain_path(path)?;
        // As it would be opened: relative to the working folder of the app.
        let path = std::path::absolute(&path).map_err(|_| "it is not a usable path")?;
        // Judge a network path by its spelling first: resolving it connects.
        if is_network(&path) && !self.0.iter().any(|folder| is_inside(&path, folder)) {
            return Ok(false);
        }
        let real = resolve(&path)?;
        Ok(self.0.iter().any(|folder| {
            resolve(folder).is_ok_and(|folder| is_inside(&real, &folder))
        }))
    }

    /// `options.outputDir` of a request.
    pub(crate) fn check_output_dir(&self, dir: &str) -> Result<(), String> {
        self.require("options.outputDir", dir, dir)
    }

    /// The `source` of a job. Links are not paths; everything the pipeline would
    /// open as a file is checked.
    pub(crate) fn check_source(&self, source: &str, source_kind: &str) -> Result<(), String> {
        // Documents and images are read from disk whatever the kind says.
        let read_as_file = source_kind == "file" || crate::vision::has_vision_extension(source);
        if source
            .get(..5)
            .is_some_and(|p| p.eq_ignore_ascii_case("file:"))
        {
            return Err("source is not accepted: pass a local file as a path, not as a file: URL".into());
        }
        if pipeline::is_http_url(source) || is_link(source) {
            // "https://../../x" is also a relative path that climbs out.
            return if read_as_file && has_dot_segment(source) {
                Err("source is not accepted: it would be opened as a path with \"..\" in it".into())
            } else {
                Ok(())
            };
        }
        // A path given as `url` would reach yt-dlp: judge it all the same.
        if !read_as_file && !looks_like_path(source) {
            return Ok(());
        }
        if !Path::new(source).is_absolute() && !matches!(self.contains(source), Ok(true)) {
            return Err(format!(
                "source \"{source}\" is not accepted: pass the full path of a file inside the \
                 results folder or a folder listed in {WHERE}"
            ));
        }
        let folder = Path::new(source)
            .parent()
            .and_then(Path::to_str)
            .filter(|p| !p.is_empty())
            .unwrap_or(source);
        self.require("source", source, folder)
    }

    fn require(&self, field: &str, path: &str, folder_to_add: &str) -> Result<(), String> {
        match self.contains(path) {
            Ok(true) => Ok(()),
            Ok(false) => Err(format!(
                "{field} \"{path}\" is not inside a folder REST may use. Add \"{folder_to_add}\" \
                 to {WHERE} (the results folder from Settings is always allowed)"
            )),
            Err(why) => Err(format!(
                "{field} \"{path}\" is not accepted: {why}. Pass a plain full path inside the \
                 results folder or a folder listed in {WHERE}"
            )),
        }
    }
}

/// `scheme://…`. A drive letter is one character, so it is not a scheme.
fn is_link(source: &str) -> bool {
    source.split_once("://").is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

/// A drive, a root or a backslash: nothing a link without a scheme has.
fn looks_like_path(source: &str) -> bool {
    source.starts_with('/') || source.contains('\\') || starts_with_drive(source)
}

/// Case folding of one name as Windows compares them: upper case, character by
/// character. A mapping from outside ASCII into it (the Kelvin sign, dotless i)
/// would merge folders NTFS keeps apart.
fn fold_case(name: &str) -> String {
    name.chars()
        .map(|c| {
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(u), None) if c.is_ascii() || !u.is_ascii() => u,
                _ => c,
            }
        })
        .collect()
}

fn is_separator(c: char) -> bool {
    c == '/' || (cfg!(windows) && c == '\\')
}

/// A segment such as `..`; on Windows also `.. ` or `...`, which it trims.
fn has_dot_segment(path: &str) -> bool {
    path.split(['/', '\\'])
        .any(|s| s != "." && !s.is_empty() && s.trim_end_matches(['.', ' ']).is_empty())
}

/// The path without the `\\?\` form, or why it cannot be judged.
pub(crate) fn plain_path(path: &str) -> Result<PathBuf, &'static str> {
    if path.contains('\0') {
        return Err("it contains a zero byte");
    }
    if path.split(is_separator).any(|s| s == "..") {
        return Err("it contains \"..\"");
    }
    if !cfg!(windows) {
        return Ok(PathBuf::from(path));
    }
    let path = path.replace('/', "\\");
    let plain = if let Some(rest) = path.strip_prefix(r"\\?\") {
        match rest.get(..4) {
            Some(unc) if unc.eq_ignore_ascii_case("UNC\\") => format!(r"\\{}", &rest[4..]),
            _ if starts_with_drive(rest) && rest[2..].starts_with('\\') => rest.to_string(),
            _ => return Err("device paths are not allowed"),
        }
    } else if path.starts_with(r"\\.\") || path.starts_with(r"\??\") {
        return Err("device paths are not allowed");
    } else {
        path
    };
    let tail = if starts_with_drive(&plain) {
        &plain[2..]
    } else {
        &plain[..]
    };
    if tail.contains(':') {
        return Err("\":\" is only allowed after the drive letter");
    }
    if tail
        .split('\\')
        .any(|s| s != "." && s.ends_with(['.', ' ']))
    {
        return Err("a name must not end with a dot or a space");
    }
    Ok(PathBuf::from(plain))
}

fn starts_with_drive(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

pub(crate) fn is_network(path: &Path) -> bool {
    cfg!(windows) && path.as_os_str().to_string_lossy().starts_with(r"\\")
}

/// `path` with every link resolved. The part that does not exist yet is kept as
/// written.
pub(crate) fn resolve(path: &Path) -> Result<PathBuf, &'static str> {
    let mut existing = path;
    let mut missing = Vec::new();
    loop {
        match fs::canonicalize(existing) {
            Ok(mut real) => {
                real.extend(missing.iter().rev());
                return Ok(real);
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                // A link whose target is missing would still be followed later.
                if fs::symlink_metadata(existing).is_ok() {
                    return Err("it goes through a link that leads nowhere");
                }
                let (Some(parent), Some(name)) = (existing.parent(), existing.file_name()) else {
                    return Ok(path.to_path_buf());
                };
                missing.push(name.to_os_string());
                existing = parent;
            }
            Err(_) => return Err("it cannot be checked"),
        }
    }
}

/// The segments of a path, comparable between its plain and `\\?\` forms.
fn segments(path: &Path) -> Vec<String> {
    let text = path.to_string_lossy();
    if !cfg!(windows) {
        return text.split('/').filter(|s| !s.is_empty()).map(str::to_string).collect();
    }
    let (network, rest) = if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        (true, rest)
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        (false, rest)
    } else if let Some(rest) = text.strip_prefix(r"\\") {
        (true, rest)
    } else {
        (false, &text[..])
    };
    network
        .then(|| r"\\".to_string())
        .into_iter()
        .chain(
            rest.split(['\\', '/'])
                .filter(|s| !s.is_empty() && *s != ".")
                .map(fold_case),
        )
        .collect()
}

pub(crate) fn is_inside(path: &Path, folder: &Path) -> bool {
    let (path, folder) = (segments(path), segments(folder));
    !folder.is_empty() && path.starts_with(&folder)
}
