//! Local paths: which of them a REST request may name, and the helpers that
//! compare paths.
//!
//! A REST request may name any file and any results folder (ADR 0015): the
//! server listens on 127.0.0.1 only and asks for the token. Refused is only a
//! path that is not a plain one: `..`, device paths, alternate data streams.
//! A relative path is read from the working folder of the app.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::pipeline;

/// `options.outputDir` of a request.
pub(crate) fn check_output_dir(dir: &str) -> Result<(), String> {
    require_plain("options.outputDir", dir)
}

/// The `source` of a job. Links are not paths; everything the pipeline would
/// open as a file is checked.
pub(crate) fn check_source(source: &str, source_kind: &str) -> Result<(), String> {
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
    if !read_as_file && !looks_like_path(source) {
        return Ok(());
    }
    require_plain("source", source)
}

fn require_plain(field: &str, path: &str) -> Result<(), String> {
    plain_path(path)
        .map(|_| ())
        .map_err(|why| format!("{field} \"{path}\" is not accepted: {why}. Pass a plain path"))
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
