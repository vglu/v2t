//! What the player of a record may open (card 151, design §7). The window names
//! a record and nothing else: every path comes from the record store, is checked
//! on each call and only then allowed to the asset protocol, one file at a time.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::api_folders::{is_inside, is_network, plain_path, resolve};
use crate::record_store::{media_facts, MediaFiles, RecordStore};
use crate::record_text::{locate, names_file};
use crate::scan::is_media_file;

const NOTHING: &str = "record-no-media: this record has nothing to play";
const MOVED: &str = "record-original-missing: the original file is not where it was";

/// Sound without a table of its samples: the window seeks in it by estimate,
/// seconds off in a long file (card 151 QA).
const SEEKS_BY_ESTIMATE: &[&str] = &["mp3", "aac"];

/// Containers that may hold a picture; the rest of the media list is sound only.
const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mkv", "mov", "webm", "avi", "wmv", "m4v"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MediaAccess {
    pub path: String,
    /// `video` or `audio`.
    pub kind: &'static str,
    /// `original`, `keptVideo`, `copy` or `playback`.
    pub from: &'static str,
    /// The window should ask for a playback copy before it plays this.
    pub wants_copy: bool,
    /// The original was moved or changed: "Locate file…" can point at it again.
    pub original_missing: bool,
    /// Where the sound starts on this file's clock (card 153).
    pub sound_start_ms: u64,
}

/// The file to play: the video (the playback copy, else the original where it
/// lies, unchanged, or the kept video of a link), else the saved audio copy,
/// else a sound-only playback copy, else an original that is sound only.
/// `sound_only` skips the video, for a window that could not play it. `allow`
/// is called for the one file given, and for no other.
pub(crate) fn open(
    store: &RecordStore,
    record_id: &str,
    sound_only: bool,
    allow: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<MediaAccess, String> {
    let files = store.media_files(record_id).map_err(|e| e.to_string())?;
    let original = usable_original(&files);
    // Gone or changed; one that is there but refused by a check was not moved.
    let original_missing = original.is_none()
        && files.original.as_ref().is_some_and(|(path, size, mtime)| {
            // A network folder is not looked at, so nothing is known about it.
            let local = path
                .to_str()
                .and_then(|p| plain_path(p).ok())
                .filter(|p| !is_network(p));
            local.is_some_and(|p| {
                !media_facts(&p).is_some_and(|(_, s, m)| (s, m) == (*size, *mtime))
            })
        });
    let nothing = || if original_missing { MOVED } else { NOTHING }.to_string();
    let (file, from) = choose(&files, original, sound_only).ok_or_else(nothing)?;
    // The form the asset protocol and the window take: no `\\?\` prefix.
    let plain = plain_path(&file.to_string_lossy()).map_err(|_| NOTHING.to_string())?;
    allow(&plain)?;
    Ok(MediaAccess {
        path: plain.to_string_lossy().into_owned(),
        kind: if is_video(&plain) { "video" } else { "audio" },
        from,
        wants_copy: from == "original" && has_extension(&plain, SEEKS_BY_ESTIMATE),
        original_missing,
        sound_start_ms: 0,
    })
}

/// The original, when it lies where it did and is the file that was recognised.
pub(crate) fn usable_original(files: &MediaFiles) -> Option<PathBuf> {
    files.original.as_ref().and_then(|(path, size, mtime)| {
        let real = checked(path)?;
        // Another file under the same name is not the one that was recognised.
        let (_, now_size, now_mtime) = media_facts(&real)?;
        ((now_size, now_mtime) == (*size, *mtime)).then_some(real)
    })
}

/// The kept video of a link, when it may be played.
pub(crate) fn usable_kept_video(files: &MediaFiles) -> Option<PathBuf> {
    files
        .kept_video
        .as_deref()
        .and_then(checked)
        .filter(|p| is_video(p))
}

/// The video a record has to show pictures from (card 166): the original where
/// it lies, when it is a video, else the kept video of a link. A sound-only
/// original, a moved one and a playback copy do not count.
pub(crate) fn video_source(files: &MediaFiles) -> Option<PathBuf> {
    usable_original(files)
        .filter(|p| is_video(p))
        .or_else(|| usable_kept_video(files))
}

/// A file of the store's own, and only inside the folder of this record.
pub(crate) fn own_file(entry: &Option<(PathBuf, PathBuf)>) -> Option<PathBuf> {
    let (file, folder) = entry.as_ref()?;
    let folder = resolve(folder).ok()?;
    locate(file.to_str()?, None, &is_media_file, &|real| {
        is_inside(real, &folder)
    })
    .ok()
}

/// The first of the record's files that passes every check, and where it is from.
fn choose(
    files: &MediaFiles,
    original: Option<PathBuf>,
    sound_only: bool,
) -> Option<(PathBuf, &'static str)> {
    let playback = own_file(&files.playback);
    if !sound_only {
        // A playback copy was made because what follows did not play.
        if let Some(video) = playback.as_ref().filter(|p| is_video(p)) {
            return Some((video.clone(), "playback"));
        }
    }
    if !sound_only && playback.is_none() {
        if let Some(video) = original.as_deref().filter(|p| is_video(p)) {
            return Some((video.to_path_buf(), "original"));
        }
        if let Some(video) = usable_kept_video(files) {
            return Some((video, "keptVideo"));
        }
    }
    if let Some(copy) = own_file(&files.audio) {
        return Some((copy, "copy"));
    }
    if let Some(sound) = playback.filter(|p| !is_video(p)) {
        return Some((sound, "playback"));
    }
    original
        .filter(|p| !is_video(p))
        .map(|sound| (sound, "original"))
}

/// A file of the user the store names, when it may be played: a media file of
/// this computer (a network folder is not touched), not a link and with no
/// second name. Its folder may lie behind a link (card 224).
pub(crate) fn checked(path: &Path) -> Option<PathBuf> {
    let stored = plain_path(path.to_str()?).ok()?;
    if is_network(&stored) {
        return None;
    }
    locate(stored.to_str()?, None, &is_media_file, &|real| {
        names_file(path.to_str().unwrap_or_default(), real, None)
    })
    .ok()
}

fn is_video(path: &Path) -> bool {
    has_extension(path, VIDEO_EXTENSIONS)
}

fn has_extension(path: &Path, list: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| list.iter().any(|v| v.eq_ignore_ascii_case(e)))
}

#[cfg(test)]
#[path = "record_media_tests.rs"]
mod tests;
