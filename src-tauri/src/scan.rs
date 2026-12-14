use std::fs;
use std::path::Path;

/// Audio/video only — used when enqueueing a folder for speech transcription.
/// Images/PDF/DOCX are vision/OCR inputs and must not block the Whisper queue.
pub(crate) const MEDIA_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "mov", "webm", "avi", "wmv", "m4v", "mp3", "wav", "m4a", "flac", "ogg", "opus",
    "aac", "wma",
];

pub(crate) fn is_media_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .and_then(|name| Path::new(name).extension())
        .and_then(|e| e.to_str())
        .map(|ext| {
            let lower = ext.to_ascii_lowercase();
            MEDIA_EXTENSIONS.iter().any(|m| *m == lower.as_str())
        })
        .unwrap_or(false)
}

fn resolve_dir(root: &Path) -> Result<std::path::PathBuf, String> {
    match root.canonicalize() {
        Ok(p) if p.is_dir() => Ok(p),
        Ok(_) => Err("Path is not a directory".to_string()),
        // OneDrive / cloud placeholders often fail canonicalize while still listing.
        Err(e) => {
            if root.is_dir() {
                Ok(root.to_path_buf())
            } else if root.is_file() {
                Err("Path is not a directory".to_string())
            } else {
                Err(format!("Invalid folder path: {e}"))
            }
        }
    }
}

/// How far a walk goes.
#[derive(Debug, Clone, Copy)]
pub struct ScanLimits {
    /// Files looked at, of any kind, over all folders of one call.
    pub max_files: usize,
    /// Levels of folders below the chosen one.
    pub max_depth: usize,
}

const LIMITS: ScanLimits = ScanLimits {
    max_files: 10_000,
    max_depth: 32,
};

/// Left-out files named to the person; the rest are only counted.
const MAX_SKIPPED_NAMES: usize = 100;

/// What a walk looked at and left out.
#[derive(Default)]
struct Walked {
    files: usize,
    skipped: usize,
    skipped_names: Vec<String>,
    folder_links: usize,
    too_deep: usize,
    too_many: bool,
}

/// List media files under `root`. Sorted for stable output. Links to folders are
/// not followed; more files than the limit is an error.
pub fn scan_media_folder(root: &Path, recursive: bool) -> Result<Vec<String>, String> {
    let mut walked = Walked::default();
    let found = scan_walking(root, recursive, LIMITS, &mut walked)?;
    if walked.too_many {
        return Err(format!(
            "Too many files in the folder (more than {})",
            LIMITS.max_files
        ));
    }
    Ok(found)
}

fn scan_walking(
    root: &Path,
    recursive: bool,
    limits: ScanLimits,
    walked: &mut Walked,
) -> Result<Vec<String>, String> {
    // The chosen folder itself may be a link: the person named it.
    let root = resolve_dir(root)?;
    let mut out: Vec<String> = Vec::new();
    let depth = if recursive { limits.max_depth } else { 0 };
    walk(&root, recursive, depth, limits, &mut out, walked)?;
    out.sort();
    out.dedup();
    Ok(out)
}

fn walk(
    current: &Path,
    recursive: bool,
    depth_left: usize,
    limits: ScanLimits,
    out: &mut Vec<String>,
    walked: &mut Walked,
) -> Result<(), String> {
    for entry in fs::read_dir(current).map_err(|e| format!("read_dir: {e}"))? {
        if walked.too_many {
            break;
        }
        let entry = entry.map_err(|e| format!("entry: {e}"))?;
        let p = entry.path();
        // The type of the entry itself: a symlink or a junction is not followed here.
        let kind = entry.file_type().map_err(|e| format!("file type: {e}"))?;
        if kind.is_symlink() && p.is_dir() {
            if recursive {
                walked.folder_links += 1;
            }
        } else if kind.is_dir() {
            if !recursive {
                continue;
            }
            match depth_left.checked_sub(1) {
                Some(left) => walk(&p, recursive, left, limits, out, walked)?,
                None => walked.too_deep += 1,
            }
        } else if p.is_file() {
            if walked.files >= limits.max_files {
                walked.too_many = true;
                break;
            }
            walked.files += 1;
            if is_media_file(&p) {
                push_path(out, &p)?;
            } else {
                walked.skipped += 1;
                if walked.skipped_names.len() < MAX_SKIPPED_NAMES {
                    walked
                        .skipped_names
                        .push(entry.file_name().to_string_lossy().into_owned());
                }
            }
        }
    }
    Ok(())
}

fn push_path(out: &mut Vec<String>, p: &Path) -> Result<(), String> {
    let s = p
        .to_str()
        .ok_or_else(|| "Path is not valid UTF-8".to_string())?
        .to_string();
    out.push(s);
    Ok(())
}

/// Expand a drop/paste mix of files and folders into concrete media file paths.
///
/// - Directories → scanned (same rules as [`scan_media_folder`]).
/// - Media files, images, PDF and DOCX → included as-is.
/// - Other files → skipped (listed in `skipped_non_media`).
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpandMediaPathsResult {
    pub files: Vec<String>,
    pub empty_folders: Vec<String>,
    pub skipped_non_media: Vec<String>,
    /// Files inside the scanned folders that are neither video nor sound.
    pub skipped_in_folders: usize,
    /// Names of the first of them.
    pub skipped_names: Vec<String>,
    /// Links and junctions to folders, which are not opened.
    pub skipped_folder_links: usize,
    /// Folders below the depth limit.
    pub skipped_too_deep: usize,
    /// The walk stopped at the file limit: only a part was taken.
    pub too_many_files: bool,
    pub errors: Vec<String>,
}

pub fn expand_media_paths(paths: &[String], recursive: bool) -> ExpandMediaPathsResult {
    expand_with(paths, recursive, LIMITS)
}

fn expand_with(paths: &[String], recursive: bool, limits: ScanLimits) -> ExpandMediaPathsResult {
    let mut files: Vec<String> = Vec::new();
    let mut empty_folders: Vec<String> = Vec::new();
    let mut skipped_non_media: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut walked = Walked::default();

    for raw in paths {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let p = std::path::PathBuf::from(trimmed);
        if p.is_dir() {
            match scan_walking(&p, recursive, limits, &mut walked) {
                // Cut short by the limit is not the same as empty.
                Ok(found) if found.is_empty() && !walked.too_many => {
                    empty_folders.push(trimmed.to_string())
                }
                Ok(found) => files.extend(found),
                Err(e) => errors.push(format!("{trimmed}: {e}")),
            }
            continue;
        }
        if p.is_file() {
            // A file named directly may also be one text is read from, as over REST.
            if is_media_file(&p) || crate::vision::has_vision_extension(trimmed) {
                match push_path(&mut files, &p) {
                    Ok(()) => {}
                    Err(e) => errors.push(format!("{trimmed}: {e}")),
                }
            } else {
                skipped_non_media.push(trimmed.to_string());
            }
            continue;
        }
        errors.push(format!("{trimmed}: path not found"));
    }

    files.sort();
    files.dedup();
    ExpandMediaPathsResult {
        files,
        empty_folders,
        skipped_non_media,
        skipped_in_folders: walked.skipped,
        skipped_names: walked.skipped_names,
        skipped_folder_links: walked.folder_links,
        skipped_too_deep: walked.too_deep,
        too_many_files: walked.too_many,
        errors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    #[test]
    fn non_recursive_picks_only_media_in_root() {
        let dir = std::env::temp_dir().join("v2t-scan-test-flat");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        File::create(dir.join("a.mp3")).unwrap();
        File::create(dir.join("readme.txt")).unwrap();
        File::create(dir.join("b.mp4")).unwrap();

        let mut got = scan_media_folder(&dir, false).unwrap();
        got.sort();
        assert_eq!(got.len(), 2);
        assert!(got.iter().any(|p| p.ends_with("a.mp3")));
        assert!(got.iter().any(|p| p.ends_with("b.mp4")));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recursive_finds_nested() {
        let dir = std::env::temp_dir().join("v2t-scan-test-rec");
        let _ = fs::remove_dir_all(&dir);
        let sub = dir.join("inner");
        fs::create_dir_all(&sub).unwrap();
        File::create(sub.join("x.wav")).unwrap();
        File::create(dir.join("y.opus")).unwrap();

        let got = scan_media_folder(&dir, true).unwrap();
        assert_eq!(got.len(), 2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn card52_a_named_image_or_document_is_taken_a_folder_gives_recordings() {
        let dir = tempfile::tempdir().unwrap();
        let names = [
            "a.jpg", "b.JPEG", "c.png", "d.gif", "e.webp", "f.bmp", "g.tif", "h.tiff", "i.pdf",
            "j.docx",
        ];
        let paths: Vec<String> = names
            .iter()
            .map(|name| {
                let p = dir.path().join(name);
                File::create(&p).unwrap();
                p.to_string_lossy().into_owned()
            })
            .collect();

        let named = expand_media_paths(&paths, false);
        assert_eq!(named.files.len(), names.len(), "{:?}", named.skipped_non_media);
        assert!(named.skipped_non_media.is_empty());

        // A folder is still scanned for recordings only.
        let folder = expand_media_paths(&[dir.path().to_string_lossy().into_owned()], false);
        assert!(folder.files.is_empty(), "{:?}", folder.files);
        assert!(scan_media_folder(dir.path(), true).unwrap().is_empty());
    }

    /// A link to a folder: a junction on Windows (needs no rights), else a symlink.
    fn link_dir(target: &Path, link: &Path) {
        #[cfg(windows)]
        {
            let made = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    fn named(dir: &Path) -> Vec<String> {
        vec![dir.to_string_lossy().into_owned()]
    }

    #[test]
    fn card96_a_link_to_a_folder_is_not_walked_but_counted() {
        let outside = tempfile::tempdir().unwrap();
        File::create(outside.path().join("private.mp3")).unwrap();
        let dir = tempfile::tempdir().unwrap();
        File::create(dir.path().join("a.mp3")).unwrap();
        // A loop back to the folder itself, and a way out of it.
        link_dir(dir.path(), &dir.path().join("loop"));
        link_dir(outside.path(), &dir.path().join("away"));

        let got = expand_media_paths(&named(dir.path()), true);

        assert!(got.errors.is_empty(), "{:?}", got.errors);
        assert_eq!(got.files.len(), 1, "{:?}", got.files);
        assert_eq!(got.skipped_folder_links, 2);
        assert_eq!(scan_media_folder(dir.path(), true).unwrap().len(), 1);
    }

    #[test]
    fn card96_left_out_files_are_named() {
        let dir = tempfile::tempdir().unwrap();
        File::create(dir.path().join("notes.txt")).unwrap();
        File::create(dir.path().join("a.mp3")).unwrap();

        let got = expand_media_paths(&named(dir.path()), false);

        assert_eq!(got.skipped_in_folders, 1);
        assert_eq!(got.skipped_names, ["notes.txt"]);
        assert!(!got.too_many_files);
    }

    #[test]
    fn card96_the_walk_stops_at_the_file_limit_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..5 {
            File::create(dir.path().join(format!("{i}.mp3"))).unwrap();
        }
        let limits = ScanLimits {
            max_files: 3,
            max_depth: 8,
        };

        let got = expand_with(&named(dir.path()), true, limits);
        assert_eq!(got.files.len(), 3);
        assert!(got.too_many_files);

        let exact = ScanLimits {
            max_files: 5,
            max_depth: 8,
        };
        assert!(!expand_with(&named(dir.path()), true, exact).too_many_files);
    }

    #[test]
    fn card96_folders_below_the_depth_limit_are_counted_not_walked() {
        let dir = tempfile::tempdir().unwrap();
        let deep = dir.path().join("one").join("two");
        fs::create_dir_all(&deep).unwrap();
        File::create(dir.path().join("one").join("a.mp3")).unwrap();
        File::create(deep.join("b.mp3")).unwrap();
        let limits = ScanLimits {
            max_files: 100,
            max_depth: 1,
        };

        let got = expand_with(&named(dir.path()), true, limits);

        assert_eq!(got.files.len(), 1, "{:?}", got.files);
        assert_eq!(got.skipped_too_deep, 1);
    }

    #[test]
    fn expand_mixes_folder_and_file() {
        let dir = std::env::temp_dir().join("v2t-scan-test-expand");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let nested = dir.join("clip.mp4");
        File::create(&nested).unwrap();
        let loose = std::env::temp_dir().join("v2t-scan-test-expand-loose.mp3");
        File::create(&loose).unwrap();
        let txt = dir.join("notes.txt");
        File::create(&txt).unwrap();

        let result = expand_media_paths(
            &[
                dir.to_string_lossy().to_string(),
                loose.to_string_lossy().to_string(),
                txt.to_string_lossy().to_string(),
            ],
            false,
        );
        assert_eq!(result.files.len(), 2);
        assert!(result.files.iter().any(|p| p.ends_with("clip.mp4")));
        assert!(result.files.iter().any(|p| p.ends_with("v2t-scan-test-expand-loose.mp3")));
        assert_eq!(result.skipped_non_media.len(), 1);
        assert!(result.empty_folders.is_empty());
        assert!(result.errors.is_empty());
        // The folder's `notes.txt` is counted; the one named directly is listed.
        assert_eq!(result.skipped_in_folders, 1);

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&loose);
    }
}
