//! Card 116: a job error says by a code which component it is about.

use std::io::{Error, ErrorKind};
use std::path::Path;

use crate::component_fault::{missing, spawn_failed};

#[test]
fn a_missing_program_carries_its_code() {
    assert_eq!(
        missing("ffmpeg", "ffmpeg not found (x)"),
        "ffmpeg not found (x) [componentMissing:ffmpeg]"
    );
}

#[test]
fn a_program_that_is_not_there_to_start_is_missing() {
    let e = Error::from(ErrorKind::NotFound);
    let text = spawn_failed(Path::new("C:/a/yt-dlp.exe"), "Failed to spawn process", &e);
    assert!(text.starts_with("Failed to spawn process: "), "{text}");
    assert!(text.ends_with(" [componentMissing:yt-dlp]"), "{text}");
}

#[test]
fn a_program_that_does_not_start_is_broken() {
    let e = Error::other("not a valid application");
    for (program, name) in [
        ("C:/a/ffmpeg.exe", "ffmpeg"),
        ("C:/a/ffprobe.exe", "ffmpeg"),
        ("/opt/yt-dlp_macos", "yt-dlp"),
        ("C:/a/whisper-cli.exe", "whisper-cli"),
        ("C:/a/main.exe", "whisper-cli"),
        ("C:/a/deno.exe", "deno"),
    ] {
        let text = spawn_failed(Path::new(program), "Failed to spawn process", &e);
        assert!(text.ends_with(&format!(" [componentBroken:{name}]")), "{text}");
    }
}

#[test]
fn another_program_gets_no_code() {
    let e = Error::other("x");
    assert_eq!(
        spawn_failed(Path::new("C:/a/python.exe"), "Failed to spawn process", &e),
        "Failed to spawn process: x"
    );
}
