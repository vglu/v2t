//! What the player of a record may open (card 151, design §7). The window names
//! a record and nothing else: every path comes from the record store, is checked
//! on each call and only then allowed to the asset protocol, one file at a time.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::api_folders::{is_inside, is_network, plain_path, resolve};
use crate::record_store::{media_facts, MediaFiles, RecordStore};
use crate::record_text::locate;
use crate::scan::is_media_file;

const NOTHING: &str = "record-no-media: this record has nothing to play";

/// Containers that may hold a picture; the rest of the media list is sound only.
const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mkv", "mov", "webm", "avi", "wmv", "m4v"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MediaAccess {
    pub path: String,
    /// `video` or `audio`.
    pub kind: &'static str,
    /// `original`, `keptVideo` or `copy`.
    pub from: &'static str,
}

/// The file to play: the video (the original where it lies, unchanged, or the
/// kept video of a link), else the saved audio copy, else an original that is
/// sound only. `sound_only` skips the video, for a window that could not play
/// it. `allow` is called for the one file given, and for no other.
pub(crate) fn open(
    store: &RecordStore,
    record_id: &str,
    sound_only: bool,
    allow: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<MediaAccess, String> {
    let files = store.media_files(record_id).map_err(|e| e.to_string())?;
    let (file, from) = choose(&files, sound_only).ok_or_else(|| NOTHING.to_string())?;
    // The form the asset protocol and the window take: no `\\?\` prefix.
    let plain = plain_path(&file.to_string_lossy()).map_err(|_| NOTHING.to_string())?;
    allow(&plain)?;
    Ok(MediaAccess {
        path: plain.to_string_lossy().into_owned(),
        kind: if is_video(&plain) { "video" } else { "audio" },
        from,
    })
}

/// The first of the record's files that passes every check, and where it is from.
fn choose(files: &MediaFiles, sound_only: bool) -> Option<(PathBuf, &'static str)> {
    let original = files.original.as_ref().and_then(|(path, size, mtime)| {
        let real = checked(path)?;
        // Another file under the same name is not the one that was recognised.
        let (_, now_size, now_mtime) = media_facts(&real)?;
        ((now_size, now_mtime) == (*size, *mtime)).then_some(real)
    });
    if !sound_only {
        if let Some(video) = original.as_deref().filter(|p| is_video(p)) {
            return Some((video.to_path_buf(), "original"));
        }
        let kept = files.kept_video.as_deref().and_then(checked);
        if let Some(video) = kept.filter(|p| is_video(p)) {
            return Some((video, "keptVideo"));
        }
    }
    let copy = files.audio.as_ref().and_then(|(file, folder)| {
        let folder = resolve(folder).ok()?;
        // The store's own file, and only inside the folder of this record.
        locate(file.to_str()?, None, &is_media_file, &|real| {
            is_inside(real, &folder)
        })
        .ok()
    });
    if let Some(copy) = copy {
        return Some((copy, "copy"));
    }
    original
        .filter(|p| !is_video(p))
        .map(|sound| (sound, "original"))
}

/// A file of the user the store names, when it may be played: a media file of
/// this computer (a network folder is not touched), not a link and with no
/// second name.
fn checked(path: &Path) -> Option<PathBuf> {
    let stored = plain_path(path.to_str()?).ok()?;
    if is_network(&stored) {
        return None;
    }
    locate(stored.to_str()?, None, &is_media_file, &|real| {
        is_inside(real, &stored) && is_inside(&stored, real)
    })
    .ok()
}

fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| VIDEO_EXTENSIONS.iter().any(|v| v.eq_ignore_ascii_case(e)))
}

#[cfg(test)]
#[path = "record_media_tests.rs"]
mod tests;
