//! The text of a finished record, for the window to show and copy (card 98).
//!
//! The window names a path, so it is not trusted: only a `.txt` that really lies
//! in the results folder, or is the very file the stored record names (the
//! folder may have been changed since), is read. The file is only read.

use std::fs;
use std::path::{Path, PathBuf};

use crate::api_folders::{is_inside, is_network, plain_path, resolve};

/// The refusals begin with a code the window translates.
const OUTSIDE: &str = "transcript-outside: this file is not the text of a record";

/// `path` is what the window names; `results` is the saved results folder and
/// `record` the transcript of the stored row of that record.
pub(crate) fn read(
    path: &str,
    results: Option<&str>,
    record: Option<&str>,
) -> Result<String, String> {
    let real = text_file(path, results, record).map_err(|refusal| {
        match refusal {
            Refusal::Outside => OUTSIDE,
            Refusal::TooLong => "transcript-path-too-long: the path of this file is too long",
            Refusal::Missing => "transcript-missing: the file of this text is not there",
        }
        .to_string()
    })?;
    crate::brief_input::read(&real)
}

/// The `.txt` the window names, when it is the text of a record (see [`read`]).
pub(crate) fn text_file(
    path: &str,
    results: Option<&str>,
    record: Option<&str>,
) -> Result<PathBuf, Refusal> {
    let is_text = |path: &Path| {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("txt"))
    };
    let of_record = |real: &Path| record.is_some_and(|stored| names_file(stored, real, results));
    locate(path, results, &is_text, &of_record)
}

/// Whether `real`, a path without links, is the file a stored path names. The
/// stored path may go through a linked folder or a short (8.3) name (card 224).
/// A stored file that is a link itself names nothing.
pub(crate) fn names_file(stored: &str, real: &Path, results: Option<&str>) -> bool {
    let Ok(plain) = plain_path(stored) else {
        return false;
    };
    let is_link =
        || fs::symlink_metadata(&plain).is_ok_and(|m| m.file_type().is_symlink());
    if is_network(&plain) || !may_be_named(&plain, real) {
        return false;
    }
    same_place(&plain, real) || (!is_link() && leads_to(stored, &plain, real, results))
}

/// The same for `real_folder` and the folder a stored path lies in.
pub(crate) fn names_folder_of(stored: &str, real_folder: &Path, results: Option<&str>) -> bool {
    let Ok(plain) = plain_path(stored) else {
        return false;
    };
    let Some(folder) = plain.parent().filter(|_| !is_network(&plain)) else {
        return false;
    };
    same_place(folder, real_folder) || leads_to(stored, folder, real_folder, results)
}

/// Segment for segment.
fn same_place(a: &Path, b: &Path) -> bool {
    is_inside(a, b) && is_inside(b, a)
}

/// A look at the names alone, so that the disk is not asked about every stored
/// path. A short name may stand for any.
fn may_be_named(stored: &Path, real: &Path) -> bool {
    match (stored.file_name(), real.file_name()) {
        (Some(a), Some(b)) => {
            same_place(Path::new(a), Path::new(b)) || a.to_string_lossy().contains('~')
        }
        _ => false,
    }
}

/// Whether `place`, `stored` or its folder, is `real` once its links are followed.
fn leads_to(stored: &str, place: &Path, real: &Path, results: Option<&str>) -> bool {
    // Stored with its links resolved: one that is in its way now was put there since.
    if stored.starts_with(r"\\?\") {
        return false;
    }
    let Ok(found) = fs::canonicalize(place) else {
        return false;
    };
    let on_network = found
        .to_str()
        .and_then(|f| plain_path(f).ok())
        .is_none_or(|f| is_network(&f));
    if on_network || !same_place(&found, real) {
        return false;
    }
    let results = results
        .map(str::trim)
        .filter(|folder| Path::new(folder).is_absolute())
        .and_then(|folder| plain_path(folder).ok())
        .and_then(|folder| resolve(&folder).ok());
    // A path through the results folder to a place outside it: a link leading out.
    results.is_none_or(|results| {
        is_inside(real, &results)
            || !place
                .ancestors()
                .filter_map(|folder| fs::canonicalize(folder).ok())
                .any(|folder| is_inside(&folder, &results))
    })
}

/// Why a path named by the window is not read.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    Outside,
    TooLong,
    Missing,
}

/// The real file behind a path the window names, when it may be read: of the
/// kind `is_kind` accepts, and in the results folder or `of_record`.
pub(crate) fn locate(
    path: &str,
    results: Option<&str>,
    is_kind: &dyn Fn(&Path) -> bool,
    of_record: &dyn Fn(&Path) -> bool,
) -> Result<PathBuf, Refusal> {
    let spelled = spelled(path, results, is_kind)?;
    let real = allowed(spelled, of_record).ok_or(Refusal::Outside)?;
    if !real.is_file() {
        return Err(Refusal::Missing);
    }
    // A second name of a file may be a door to one that lies elsewhere.
    if !links(&real).is_ok_and(|count| count == 1) {
        return Err(Refusal::Outside);
    }
    Ok(real)
}

/// A path judged by its spelling alone, and the results folder to hold it to.
#[derive(Debug)]
struct Spelled {
    plain: PathBuf,
    results: Option<PathBuf>,
}

/// What can be refused without looking at the disk. A network path is judged
/// here, before it is touched: looking at it would make this computer sign in to
/// the server. Only the results folder of the user may name one.
fn spelled(
    path: &str,
    results: Option<&str>,
    is_kind: &dyn Fn(&Path) -> bool,
) -> Result<Spelled, Refusal> {
    let plain = plain_path(path).map_err(|_| Refusal::Outside)?;
    if !is_kind(&plain) || !plain.is_absolute() {
        return Err(Refusal::Outside);
    }
    if too_long(&plain) {
        return Err(Refusal::TooLong);
    }
    let results = results
        .map(str::trim)
        .filter(|folder| Path::new(folder).is_absolute())
        .and_then(|folder| plain_path(folder).ok());
    if is_network(&plain) && !results.as_deref().is_some_and(|f| is_inside(&plain, f)) {
        return Err(Refusal::Outside);
    }
    Ok(Spelled { plain, results })
}

/// Longer than the file system takes: Windows counts UTF-16 units, others bytes.
fn too_long(path: &Path) -> bool {
    let (name, whole) = if cfg!(windows) {
        (255, 32_767)
    } else {
        (255, 4_096)
    };
    let length = |text: &std::ffi::OsStr| {
        if cfg!(windows) {
            text.to_string_lossy().encode_utf16().count()
        } else {
            text.len()
        }
    };
    length(path.as_os_str()) >= whole || path.iter().any(|part| length(part) > name)
}

/// How many names the file has on its volume.
#[cfg(windows)]
fn links(path: &Path) -> std::io::Result<u64> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };

    let file = fs::File::open(path)?;
    // SAFETY: the structure is plain numbers, and the handle is open.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(u64::from(info.nNumberOfLinks))
}

#[cfg(unix)]
fn links(path: &Path) -> std::io::Result<u64> {
    use std::os::unix::fs::MetadataExt;
    Ok(fs::metadata(path)?.nlink())
}

/// Where the path really leads, when it may be read.
fn allowed(spelled: Spelled, of_record: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    let Spelled { plain, results } = spelled;
    if fs::symlink_metadata(&plain).is_ok_and(|m| m.file_type().is_symlink()) {
        return None;
    }
    let real = resolve(&plain).ok()?;
    let in_results = results
        .and_then(|folder| resolve(&folder).ok())
        .is_some_and(|folder| is_inside(&real, &folder));
    (in_results || of_record(&real)).then_some(real)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `<temp>/…/out` is the results folder, `<temp>/…/other` is not.
    struct Disk(PathBuf);

    impl Disk {
        fn new(name: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir().join(format!("record-text-{name}-{nanos}"));
            std::fs::create_dir_all(root.join("out")).unwrap();
            std::fs::create_dir_all(root.join("other")).unwrap();
            Self(root)
        }

        fn path(&self, relative: &str) -> String {
            self.0
                .join(relative.replace('/', std::path::MAIN_SEPARATOR_STR))
                .to_string_lossy()
                .into_owned()
        }

        fn file(&self, relative: &str, bytes: &[u8]) -> String {
            let path = self.path(relative);
            std::fs::write(&path, bytes).unwrap();
            path
        }

        fn read(&self, path: &str) -> Result<String, String> {
            read(path, Some(&self.path("out")), None)
        }
    }

    impl Drop for Disk {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn code(result: Result<String, String>) -> String {
        let error = result.expect_err("refused");
        error.split(':').next().unwrap().to_string()
    }

    fn link_folder(link: &str, target: &str) {
        crate::test_files::link_folder(Path::new(link), Path::new(target));
    }

    /// Card 224.
    #[test]
    fn the_file_of_a_record_stored_through_a_linked_folder_is_read_and_no_other() {
        let disk = Disk::new("record-link");
        disk.file("other/a.txt", b"old folder");
        disk.file("other/b.txt", b"neighbour");
        link_folder(&disk.path("door"), &disk.path("other"));
        link_folder(&disk.path("out/door"), &disk.path("other"));
        let results = disk.path("out");
        let read = |path: &str, stored: &str| read(&disk.path(path), Some(&results), Some(&disk.path(stored)));

        assert_eq!(read("door/a.txt", "door/a.txt").unwrap(), "old folder");
        for (path, stored) in [
            ("door/b.txt", "door/a.txt"),
            ("other/b.txt", "door/a.txt"),
            // Out of the results folder by a link in it, stored so or not.
            ("out/door/a.txt", "out/door/a.txt"),
            ("out/door/b.txt", "door/a.txt"),
        ] {
            assert_eq!(code(read(path, stored)), "transcript-outside", "{path} {stored}");
        }
    }

    #[test]
    fn reads_a_text_of_the_results_folder_without_the_bom_and_leaves_the_file() {
        let disk = Disk::new("read");
        let bytes = "\u{feff}Привет.\r\n\r\nВторой абзац.".as_bytes();
        let path = disk.file("out/a.txt", bytes);

        assert_eq!(disk.read(&path).unwrap(), "Привет.\r\n\r\nВторой абзац.");
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        // The form the pipeline stores.
        let canonical = std::fs::canonicalize(&path).unwrap();
        assert!(disk.read(canonical.to_str().unwrap()).is_ok());
    }

    #[test]
    fn the_file_of_the_record_is_read_after_the_results_folder_was_changed() {
        let disk = Disk::new("record");
        let path = disk.file("other/a.txt", b"old folder");
        let stored = std::fs::canonicalize(&path).unwrap();
        let results = disk.path("out");

        let text = read(&path, Some(&results), stored.to_str());
        assert_eq!(text.unwrap(), "old folder");
        // Another file next to it is not the record's.
        let neighbour = disk.file("other/b.txt", b"neighbour");
        assert_eq!(
            code(read(&neighbour, Some(&results), stored.to_str())),
            "transcript-outside"
        );
    }

    #[test]
    fn a_path_outside_is_refused_however_it_is_spelled() {
        let disk = Disk::new("outside");
        let secret = disk.file("other/secret.txt", b"secret");
        assert_eq!(code(disk.read(&secret)), "transcript-outside");
        let climbing = disk.path("out/../other/secret.txt");
        assert_eq!(code(disk.read(&climbing)), "transcript-outside");
        assert_eq!(code(disk.read("secret.txt")), "transcript-outside");
        assert_eq!(code(read(&secret, None, None)), "transcript-outside");
    }

    #[test]
    fn a_stored_row_that_names_a_folder_allows_no_file_in_it() {
        let disk = Disk::new("row-folder");
        let path = disk.file("other/a.txt", b"not the record's");
        let folder = std::fs::canonicalize(disk.path("other")).unwrap();
        assert_eq!(
            code(read(&path, Some(&disk.path("out")), folder.to_str())),
            "transcript-outside"
        );
    }

    #[test]
    fn a_hard_link_in_the_results_folder_to_a_file_outside_is_refused() {
        let disk = Disk::new("hard");
        let secret = disk.file("other/secret.txt", b"secret");
        let door = disk.path("out/door.txt");
        std::fs::hard_link(&secret, &door).unwrap();
        assert_eq!(code(disk.read(&door)), "transcript-outside");
    }

    #[test]
    fn a_path_too_long_for_the_system_says_so() {
        let disk = Disk::new("long");
        let name = disk.path(&format!("out/{}.txt", "a".repeat(300)));
        assert_eq!(code(disk.read(&name)), "transcript-path-too-long");
        let deep = disk.path(&format!("out{}/a.txt", "/abcdefghij".repeat(3500)));
        assert_eq!(code(disk.read(&deep)), "transcript-path-too-long");
    }

    /// `spelled` does no IO: what it refuses never reaches the disk or a server.
    #[cfg(windows)]
    #[test]
    fn a_network_path_is_refused_by_its_spelling_alone() {
        let any = |_: &Path| true;
        for path in [r"\\server\share\a.txt", r"\\?\UNC\server\share\a.txt"] {
            let refused = spelled(path, Some(r"C:\Out"), &any).expect_err("refused");
            assert_eq!(refused, Refusal::Outside, "{path}");
        }
        // The user's own results folder may be on a server.
        let results = Some(r"\\server\share\out");
        assert!(spelled(r"\\server\share\out\a.txt", results, &any).is_ok());
        assert!(spelled(r"\\server\share\a.txt", results, &any).is_err());
    }

    #[test]
    fn only_a_text_file_is_read() {
        let disk = Disk::new("kind");
        let key = disk.file("out/keys.json", b"{}");
        assert_eq!(code(disk.read(&key)), "transcript-outside");
    }

    #[test]
    fn a_link_inside_the_results_folder_does_not_lead_out() {
        let disk = Disk::new("link");
        disk.file("other/secret.txt", b"secret");
        link_folder(&disk.path("out/door"), &disk.path("other"));
        assert_eq!(
            code(disk.read(&disk.path("out/door/secret.txt"))),
            "transcript-outside"
        );
        // A file link needs a right Windows does not give by default.
        let link = disk.path("out/file.txt");
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(disk.path("other/secret.txt"), &link);
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(disk.path("other/secret.txt"), &link);
        if made.is_ok() {
            assert_eq!(code(disk.read(&link)), "transcript-outside");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_network_or_device_path_is_refused() {
        let disk = Disk::new("unc");
        for path in [
            r"\\server\share\a.txt",
            r"\\?\UNC\server\share\a.txt",
            r"\\.\C:\a.txt",
        ] {
            assert_eq!(code(disk.read(path)), "transcript-outside", "{path}");
            // Not even when a stored row names it.
            assert_eq!(
                code(read(path, Some(&disk.path("out")), Some(path))),
                "transcript-outside",
                "{path}"
            );
        }
    }

    #[test]
    fn a_missing_a_large_and_a_binary_file_each_say_what_is_wrong() {
        let disk = Disk::new("bad");
        assert_eq!(
            code(disk.read(&disk.path("out/gone.txt"))),
            "transcript-missing"
        );
        let large = disk.file("out/large.txt", &vec![b'a'; 5 * 1024 * 1024 + 1]);
        assert_eq!(code(disk.read(&large)), "transcript-too-large");
        let binary = disk.file("out/binary.txt", &[0xff, 0xfe, 0x00, 0x41]);
        assert_eq!(code(disk.read(&binary)), "transcript-not-utf8");
    }
}
