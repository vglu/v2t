//! The text of a finished record, for the window to show and copy (card 98).

use std::path::Path;

/// `path` is what the window names; `results` is the saved results folder and
/// `record` the transcript of the stored row of that record.
pub(crate) fn read(
    _path: &str,
    _results: Option<&str>,
    _record: Option<&str>,
) -> Result<String, String> {
    Err("not implemented".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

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
        #[cfg(windows)]
        {
            let made = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J", link, target])
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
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
