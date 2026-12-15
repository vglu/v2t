//! Card 156: the local adapter against stand-in programs (scripts), no model and no network.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;

/// A script that stands in for a program: `windows` as a batch file, `unix` as a shell script.
fn script(dir: &Path, name: &str, windows: &str, unix: &str) -> PathBuf {
    let path = dir.join(if cfg!(windows) { format!("{name}.cmd") } else { name.to_string() });
    let body = if cfg!(windows) {
        format!("@echo off\r\n{}\r\n", windows.replace('\n', "\r\n"))
    } else {
        format!("#!/bin/sh\n{unix}\n")
    };
    std::fs::write(&path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

fn separator(dir: &Path, program: PathBuf) -> LocalSeparator {
    for model in ["seg.onnx", "emb.onnx"] {
        std::fs::write(dir.join(model), model).unwrap();
    }
    LocalSeparator {
        program,
        segmentation: dir.join("seg.onnx"),
        embedding: dir.join("emb.onnx"),
        // Stands for the conversion: any file under the last name is "the sound".
        ffmpeg: script(dir, "ffmpeg", "echo sound> audio.wav", "echo sound > audio.wav"),
        version: "2.0.4".to_string(),
    }
}

#[tokio::test]
async fn the_turns_and_the_progress_of_the_program_are_read() {
    let dir = tempfile::tempdir().unwrap();
    // It fails unless the sound and both models lie in its working folder under plain names.
    let program = script(
        dir.path(),
        "diarize",
        "if not exist audio.wav exit 3\nif not exist segmentation.onnx exit 4\nif not exist embedding.onnx exit 5\n\
         echo OfflineSpeakerDiarizationConfig\necho 0.318 -- 6.865 speaker_00\necho 7.000 -- 9.500 speaker_01\n\
         echo progress 50.00%% 1>&2\necho progress 100.00%% 1>&2",
        "[ -f audio.wav ] && [ -f segmentation.onnx ] && [ -f embedding.onnx ] || exit 3\n\
         echo OfflineSpeakerDiarizationConfig\necho '0.318 -- 6.865 speaker_00'\necho '7.000 -- 9.500 speaker_01'\n\
         echo 'progress 50.00%' >&2\necho 'progress 100.00%' >&2",
    );
    let audio = dir.path().join("audio.m4a");
    std::fs::write(&audio, b"m4a").unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let told = seen.clone();
    let turns = separator(dir.path(), program)
        .separate(
            SeparationInput { audio: &audio, speakers: None },
            &CancellationToken::new(),
            &move |p| told.lock().unwrap().push(p),
        )
        .await
        .unwrap();
    assert_eq!(
        turns,
        [
            Turn { start_ms: 318, end_ms: 6_865, label: "speaker_00".into() },
            Turn { start_ms: 7_000, end_ms: 9_500, label: "speaker_01".into() },
        ]
    );
    assert_eq!(*seen.lock().unwrap(), [50.0, 100.0]);
}

#[tokio::test]
async fn a_program_that_fails_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let program = script(
        dir.path(),
        "diarize",
        "echo Failed to read the model 1>&2\nexit 2",
        "echo 'Failed to read the model' >&2\nexit 2",
    );
    let audio = dir.path().join("audio.m4a");
    std::fs::write(&audio, b"m4a").unwrap();
    let error = separator(dir.path(), program)
        .separate(SeparationInput { audio: &audio, speakers: None }, &CancellationToken::new(), &|_| {})
        .await
        .unwrap_err();
    assert!(matches!(&error, SeparationError::Failed(m) if m.contains("Failed to read the model")), "{error}");
}

/// The card: cancel ends the process (and what it started) in under 2 s.
#[tokio::test]
async fn cancel_ends_the_program_and_what_it_started() {
    let dir = tempfile::tempdir().unwrap();
    let (started, survived) = (dir.path().join("started"), dir.path().join("survived"));
    let program = script(
        dir.path(),
        "diarize",
        &format!(
            "echo x> \"{}\"\nping -n 5 127.0.0.1 >nul\necho x> \"{}\"",
            started.display(),
            survived.display()
        ),
        &format!("echo x > '{}'\nsleep 4\necho x > '{}'", started.display(), survived.display()),
    );
    let audio = dir.path().join("audio.m4a");
    std::fs::write(&audio, b"m4a").unwrap();
    let separator = separator(dir.path(), program);
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let pressed = tokio::spawn(async move {
        while !started.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        stop.cancel();
        Instant::now()
    });
    let error = separator
        .separate(SeparationInput { audio: &audio, speakers: None }, &cancel, &|_| {})
        .await
        .unwrap_err();
    assert_eq!(error, SeparationError::Cancelled);
    let pressed = pressed.await.unwrap();
    assert!(pressed.elapsed() < Duration::from_secs(2), "{:?}", pressed.elapsed());
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(!survived.exists(), "the program went on");
}

#[test]
fn the_computer_keeps_half_of_its_threads_and_never_more_than_four_are_used() {
    assert_eq!([1, 2, 4, 8, 24].map(threads), [1, 1, 2, 4, 4]);
}

#[test]
fn the_number_of_people_replaces_the_threshold() {
    let auto = arguments(None, 4);
    assert!(auto.contains(&"--clustering.cluster-threshold=1.0".to_string()), "{auto:?}");
    assert!(auto.contains(&"--segmentation.num-threads=4".to_string()));
    assert!(auto.contains(&"--embedding.num-threads=4".to_string()));
    // Plain names only: the program cannot read a path outside the ANSI code page.
    assert!(auto.iter().all(|a| !a.contains('\\') && !a.contains('/')), "{auto:?}");
    assert_eq!(auto.last().map(String::as_str), Some("audio.wav"));
    let three = arguments(Some(3), 4);
    assert!(three.contains(&"--clustering.num-clusters=3".to_string()));
    assert!(!three.iter().any(|a| a.contains("threshold")));
}

#[test]
fn only_the_lines_of_turns_are_turns() {
    let out = "Started\r\n\r\n0.318 -- 6.865 speaker_00\r\nDuration : 56.861 s\r\nbad -- 1 speaker_01\r\n";
    assert_eq!(parse_turns(out), [Turn { start_ms: 318, end_ms: 6_865, label: "speaker_00".into() }]);
}
