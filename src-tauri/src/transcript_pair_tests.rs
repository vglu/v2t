//! A failed txt+vtt publish must keep the previous pair, or leave the new text on disk.

use super::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const OLD_TXT: &str = "old text";
const OLD_VTT: &str = "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nold cue\n";
const NEW_PLAIN_TXT: &str = "new text";
const NEW_STAMPED_TXT: &str = "[00:00:00] new text";

fn test_dir(name: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("v2t-pair-{}-{nonce}-{name}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn new_transcript() -> TimedTranscript {
    TimedTranscript {
        text: NEW_PLAIN_TXT.to_string(),
        segments: vec![TimedSegment {
            start_ms: 10,
            end_ms: 20,
            text: NEW_PLAIN_TXT.to_string(),
            speaker: None,
        }],
    }
}

fn expected_new_txt(export_webvtt: bool) -> &'static str {
    if export_webvtt {
        NEW_STAMPED_TXT
    } else {
        NEW_PLAIN_TXT
    }
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn fail_after_vtt(txt: &Path) -> String {
    test_set_fail_pair_publish_after_vtt(true);
    let result = write_transcript_pair(txt, &new_transcript(), true);
    test_set_fail_pair_publish_after_vtt(false);
    result.unwrap_err()
}

/// The new text survives in a file of its own and the error says where it is.
fn assert_new_text_reported(dir: &Path, error: &str, expected: &str) {
    let holders: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_file())
        .filter(|path| fs::read_to_string(path).is_ok_and(|body| body == expected))
        .collect();
    assert_eq!(
        holders.len(),
        1,
        "new text must stay on disk exactly once; entries: {:?}; error: {error}",
        entries(dir)
    );
    assert!(
        error.contains(&holders[0].display().to_string()),
        "error must name {}: {error}",
        holders[0].display()
    );
}

fn make_dir_in_the_way(path: &Path, non_empty: bool) {
    fs::create_dir(path).unwrap();
    if non_empty {
        fs::write(path.join("keep.bin"), "user data").unwrap();
    }
}

fn assert_dir_untouched(path: &Path, non_empty: bool) {
    assert!(path.is_dir(), "{} must stay a directory", path.display());
    if non_empty {
        assert_eq!(entries(path), ["keep.bin"]);
        assert_eq!(
            fs::read_to_string(path.join("keep.bin")).unwrap(),
            "user data"
        );
    } else {
        assert!(entries(path).is_empty());
    }
}

#[test]
fn failure_after_vtt_publish_restores_the_previous_pair() {
    let dir = test_dir("restore-pair");
    let txt = dir.join("a.txt");
    fs::write(&txt, OLD_TXT).unwrap();
    fs::write(dir.join("a.vtt"), OLD_VTT).unwrap();

    let error = fail_after_vtt(&txt);

    assert!(error.contains("injected"), "{error}");
    assert_eq!(entries(&dir), ["a.txt", "a.vtt"]);
    assert_eq!(fs::read_to_string(&txt).unwrap(), OLD_TXT);
    assert_eq!(fs::read_to_string(dir.join("a.vtt")).unwrap(), OLD_VTT);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failure_after_vtt_publish_restores_a_lone_previous_txt() {
    let dir = test_dir("restore-lone-txt");
    let txt = dir.join("a.txt");
    fs::write(&txt, OLD_TXT).unwrap();

    fail_after_vtt(&txt);

    assert_eq!(entries(&dir), ["a.txt"]);
    assert_eq!(fs::read_to_string(&txt).unwrap(), OLD_TXT);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failure_without_previous_files_keeps_the_new_text() {
    let dir = test_dir("no-previous");
    let txt = dir.join("a.txt");

    let error = fail_after_vtt(&txt);

    assert!(!txt.exists());
    assert!(!dir.join("a.vtt").exists());
    assert_eq!(entries(&dir).len(), 1, "{:?}", entries(&dir));
    assert_new_text_reported(&dir, &error, NEW_STAMPED_TXT);
    assert!(!outputs_complete_for_resume(&txt, true).unwrap());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failure_with_only_a_previous_vtt_restores_it_and_keeps_the_new_text() {
    let dir = test_dir("lone-vtt");
    let txt = dir.join("a.txt");
    fs::write(dir.join("a.vtt"), OLD_VTT).unwrap();

    let error = fail_after_vtt(&txt);

    assert!(!txt.exists());
    assert_eq!(fs::read_to_string(dir.join("a.vtt")).unwrap(), OLD_VTT);
    assert_eq!(entries(&dir).len(), 2, "{:?}", entries(&dir));
    assert_new_text_reported(&dir, &error, NEW_STAMPED_TXT);
    fs::remove_dir_all(dir).unwrap();
}

/// Segments that WebVTT rejects (empty interval); the text itself is still good.
fn transcript_rejected_by_webvtt() -> TimedTranscript {
    let mut transcript = new_transcript();
    transcript.segments[0].end_ms = transcript.segments[0].start_ms;
    transcript
}

#[test]
fn webvtt_format_error_keeps_the_new_text_when_there_is_no_previous_txt() {
    let dir = test_dir("format-error");
    let txt = dir.join("a.txt");

    let error = write_transcript_pair(&txt, &transcript_rejected_by_webvtt(), true).unwrap_err();

    assert!(!txt.exists());
    assert_eq!(entries(&dir).len(), 1, "{:?}", entries(&dir));
    assert_new_text_reported(&dir, &error, NEW_STAMPED_TXT);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn webvtt_format_error_leaves_the_previous_pair_alone() {
    let dir = test_dir("format-error-old-pair");
    let txt = dir.join("a.txt");
    fs::write(&txt, OLD_TXT).unwrap();
    fs::write(dir.join("a.vtt"), OLD_VTT).unwrap();

    write_transcript_pair(&txt, &transcript_rejected_by_webvtt(), true).unwrap_err();

    assert_eq!(entries(&dir), ["a.txt", "a.vtt"]);
    assert_eq!(fs::read_to_string(&txt).unwrap(), OLD_TXT);
    assert_eq!(fs::read_to_string(dir.join("a.vtt")).unwrap(), OLD_VTT);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn non_empty_directory_at_vtt_keeps_the_previous_txt() {
    for export_webvtt in [true, false] {
        for non_empty in [true, false] {
            let dir = test_dir("vtt-dir-old-txt");
            let txt = dir.join("a.txt");
            fs::write(&txt, OLD_TXT).unwrap();
            make_dir_in_the_way(&dir.join("a.vtt"), non_empty);

            write_transcript_pair(&txt, &new_transcript(), export_webvtt).unwrap_err();

            assert_eq!(
                entries(&dir),
                ["a.txt", "a.vtt"],
                "export_webvtt={export_webvtt} non_empty={non_empty}"
            );
            assert_eq!(fs::read_to_string(&txt).unwrap(), OLD_TXT);
            assert_dir_untouched(&dir.join("a.vtt"), non_empty);
            fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn directory_at_vtt_without_previous_txt_keeps_the_new_text() {
    for export_webvtt in [true, false] {
        let dir = test_dir("vtt-dir-no-txt");
        let txt = dir.join("a.txt");
        make_dir_in_the_way(&dir.join("a.vtt"), true);

        let error = write_transcript_pair(&txt, &new_transcript(), export_webvtt).unwrap_err();

        assert!(!txt.exists());
        assert_dir_untouched(&dir.join("a.vtt"), true);
        assert_eq!(entries(&dir).len(), 2, "{:?}", entries(&dir));
        assert_new_text_reported(&dir, &error, expected_new_txt(export_webvtt));
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn directory_at_txt_keeps_the_previous_vtt_and_the_new_text() {
    for export_webvtt in [true, false] {
        for non_empty in [true, false] {
            let dir = test_dir("txt-dir");
            let txt = dir.join("a.txt");
            make_dir_in_the_way(&txt, non_empty);
            fs::write(dir.join("a.vtt"), OLD_VTT).unwrap();

            let error = write_transcript_pair(&txt, &new_transcript(), export_webvtt).unwrap_err();

            assert_dir_untouched(&txt, non_empty);
            assert_eq!(
                fs::read_to_string(dir.join("a.vtt")).ok().as_deref(),
                Some(OLD_VTT),
                "export_webvtt={export_webvtt} non_empty={non_empty}"
            );
            assert_eq!(entries(&dir).len(), 3, "{:?}", entries(&dir));
            assert_new_text_reported(&dir, &error, expected_new_txt(export_webvtt));
            fs::remove_dir_all(dir).unwrap();
        }
    }
}

/// A handle without `FILE_SHARE_DELETE` (editor, antivirus) blocks rename and delete.
#[cfg(windows)]
fn lock_against_replace(path: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 0x1;
    fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .unwrap()
}

#[cfg(windows)]
#[test]
fn locked_output_file_keeps_the_previous_pair() {
    for export_webvtt in [true, false] {
        for locked_name in ["a.txt", "a.vtt"] {
            let dir = test_dir("locked");
            let txt = dir.join("a.txt");
            fs::write(&txt, OLD_TXT).unwrap();
            fs::write(dir.join("a.vtt"), OLD_VTT).unwrap();
            let lock = lock_against_replace(&dir.join(locked_name));

            let result = write_transcript_pair(&txt, &new_transcript(), export_webvtt);
            drop(lock);

            let case = format!("export_webvtt={export_webvtt} locked={locked_name}");
            result.expect_err(&case);
            assert_eq!(entries(&dir), ["a.txt", "a.vtt"], "{case}");
            assert_eq!(fs::read_to_string(&txt).unwrap(), OLD_TXT, "{case}");
            assert_eq!(
                fs::read_to_string(dir.join("a.vtt")).unwrap(),
                OLD_VTT,
                "{case}"
            );
            fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn replace_file_keeps_the_destination_when_publish_fails() {
    let dir = test_dir("replace-file");
    let destination = dir.join("a.txt");
    fs::write(&destination, OLD_TXT).unwrap();

    replace_file(&dir.join("missing.tmp"), &destination).unwrap_err();

    assert_eq!(entries(&dir), ["a.txt"]);
    assert_eq!(fs::read_to_string(&destination).unwrap(), OLD_TXT);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn successful_writes_leave_no_temporary_or_backup_files() {
    let dir = test_dir("clean-success");
    let txt = dir.join("a.txt");

    // Fresh pair, then overwrite of an existing pair.
    for _ in 0..2 {
        write_transcript_pair(&txt, &new_transcript(), true).unwrap();
        assert_eq!(entries(&dir), ["a.txt", "a.vtt"]);
        assert_eq!(fs::read_to_string(&txt).unwrap(), NEW_STAMPED_TXT);
    }

    // Plain branch drops the stale sibling, then overwrites a lone txt.
    for _ in 0..2 {
        write_transcript_pair(&txt, &new_transcript(), false).unwrap();
        assert_eq!(entries(&dir), ["a.txt"]);
        assert_eq!(fs::read_to_string(&txt).unwrap(), NEW_PLAIN_TXT);
    }
    fs::remove_dir_all(dir).unwrap();
}
