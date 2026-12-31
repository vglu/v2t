//! Files the tests of several modules make: stand-in programs, linked folders, short names.

use std::path::{Path, PathBuf};

/// Writes a script that a test then runs. On unix a child process writes it: a file
/// this process holds open for writing can be inherited by a program another test
/// starts at that moment, and running it then fails with "Text file busy".
pub(crate) fn write_program(path: &Path, script: &str) {
    #[cfg(not(unix))]
    std::fs::write(path, script).unwrap();
    #[cfg(unix)]
    {
        use std::io::Write;
        let mut writer = std::process::Command::new("/bin/sh")
            .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
            .arg(path)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        writer.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        assert!(writer.wait().unwrap().success(), "{path:?}");
    }
}

/// The path as the app stores it: no links, no short names, no `\\?\` prefix. The
/// temporary folder of a computer may stand behind a link (macOS, CI).
pub(crate) fn on_disk(path: &Path) -> PathBuf {
    let real = std::fs::canonicalize(path).unwrap();
    crate::api_folders::plain_path(real.to_str().unwrap()).unwrap()
}

/// A link to a folder: a junction on Windows (needs no rights), else a symlink.
pub(crate) fn link_folder(link: &Path, target: &Path) {
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([link, target])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// A link to a file. Windows does not let everybody make one: `false` then.
pub(crate) fn link_file(link: &Path, target: &Path) -> bool {
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(target, link);
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link);
    if made.is_err() {
        eprintln!("NOT VERIFIED: a file link cannot be made here");
    }
    made.is_ok()
}

/// The path with its short (8.3) names; `None` on a volume that keeps none.
#[cfg(windows)]
pub(crate) fn short_name(path: &Path) -> Option<PathBuf> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

    let long: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut short = vec![0u16; 1_024];
    // SAFETY: both buffers live through the call, and its length is given.
    let length = unsafe { GetShortPathNameW(long.as_ptr(), short.as_mut_ptr(), 1_024) } as usize;
    assert!((1..1_024).contains(&length), "{}", std::io::Error::last_os_error());
    let short = PathBuf::from(std::ffi::OsString::from_wide(&short[..length]));
    let kept = short.file_name() != path.file_name();
    if !kept {
        eprintln!("NOT VERIFIED: this volume keeps no short names");
    }
    kept.then_some(short)
}

#[cfg(not(windows))]
#[allow(dead_code)]
pub(crate) fn short_name(_: &Path) -> Option<PathBuf> {
    None
}
