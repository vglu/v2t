//! Card 15, step G0: golden snapshots of what the local whisper path hands to
//! whisper-cli and writes to disk, taken before the decode plan exists.
//!
//! G0-A: the whisper-cli arguments (chunk, clip without VAD, anti-loop retry),
//! with the inputs assembled the way `job.rs` assembles them today.
//! G0-F: the bytes of a local checkpoint and the texts of its errors.

use super::*;
use crate::decode_matrix_tests::{case, Case};
use crate::effective_settings::{effective_settings, SourceKind};

/// The arguments `job.rs` feeds `build_whisper_args` for `case`.
fn job_args(case: &Case, force_no_vad: bool) -> Vec<String> {
    let label_speakers = effective_settings(&case.settings, SourceKind::File).label_speakers;
    let entry = if label_speakers {
        crate::whisper_catalog::catalog_entry("small.en-tdrz").unwrap()
    } else {
        crate::whisper_catalog::catalog_entry(&case.settings.whisper_model).unwrap()
    };
    let model_path = Path::new("models").join(entry.file_name);
    let vad = Path::new("vad.bin");
    build_whisper_args(
        Path::new("in.wav"),
        &model_path,
        case.vad.then_some(vad),
        case.settings.language.as_deref(),
        Path::new("out"),
        case.settings.export_webvtt,
        label_speakers,
        force_no_vad,
    )
}

fn check(name: &str, actual: String, expected: &str) {
    let expected = expected.strip_prefix('\n').unwrap_or(expected);
    if actual != expected {
        panic!("G0 snapshot {name} changed.\n<<<<<<< actual\n{actual}>>>>>>> end");
    }
}

#[test]
fn g0_a_whisper_cli_arguments() {
    let mut actual = String::new();
    for name in ["d", "e", "f", "h"] {
        let case = case(name);
        actual.push_str(&format!("{name} chunk: {}\n", job_args(&case, false).join(" ")));
        actual.push_str(&format!("{name} clip: {}\n", job_args(&case, true).join(" ")));
        let args = job_args(&case, false);
        let retry = build_retry_args(&args, Path::new("retry"), false, || {
            Some(PathBuf::from("found-vad.bin"))
        });
        actual.push_str(&format!("{name} retry: {}\n", retry.join(" ")));
        let clip_retry = build_retry_args(&job_args(&case, true), Path::new("retry"), true, || {
            Some(PathBuf::from("found-vad.bin"))
        });
        actual.push_str(&format!("{name} clip retry: {}\n", clip_retry.join(" ")));
    }
    check(
        "G0-A",
        actual.replace('\\', "/"),
        r##"
d chunk: -m models/ggml-base.bin -f in.wav -of out -nt -l auto -ojf -ml 50 -sow --suppress-nst -dtw base
d clip: -m models/ggml-base.bin -f in.wav -of out -nt -l auto -ojf -ml 50 -sow --suppress-nst -dtw base
d retry: -m models/ggml-base.bin -f in.wav -of retry -nt -l auto -ojf -ml 50 -sow --suppress-nst -dtw base --vad --vad-model found-vad.bin -vsd 400 -tp 0.20
d clip retry: -m models/ggml-base.bin -f in.wav -of retry -nt -l auto -ojf -ml 50 -sow --suppress-nst -dtw base -tp 0.20
e chunk: -m models/ggml-base.bin -f in.wav -of out -nt -l ru -ojf -ml 50 -sow --suppress-nst -dtw base --vad --vad-model vad.bin -vsd 300
e clip: -m models/ggml-base.bin -f in.wav -of out -nt -l ru -ojf -ml 50 -sow --suppress-nst -dtw base
e retry: -m models/ggml-base.bin -f in.wav -of retry -nt -l ru -ojf -ml 50 -sow --suppress-nst -dtw base --vad --vad-model vad.bin -vsd 300 -tp 0.20
e clip retry: -m models/ggml-base.bin -f in.wav -of retry -nt -l ru -ojf -ml 50 -sow --suppress-nst -dtw base -tp 0.20
f chunk: -m models/ggml-small.en-tdrz.bin -f in.wav -of out -nt -l en -tdrz -ojf -ml 50 -sow --suppress-nst -dtw small.en
f clip: -m models/ggml-small.en-tdrz.bin -f in.wav -of out -nt -l en -tdrz -ojf -ml 50 -sow --suppress-nst -dtw small.en
f retry: -m models/ggml-small.en-tdrz.bin -f in.wav -of retry -nt -l en -tdrz -ojf -ml 50 -sow --suppress-nst -dtw small.en --vad --vad-model found-vad.bin -vsd 400 -tp 0.20
f clip retry: -m models/ggml-small.en-tdrz.bin -f in.wav -of retry -nt -l en -tdrz -ojf -ml 50 -sow --suppress-nst -dtw small.en -tp 0.20
h chunk: -m models/ggml-base.bin -f in.wav -of out -nt -l ru -otxt --suppress-nst
h clip: -m models/ggml-base.bin -f in.wav -of out -nt -l ru -otxt --suppress-nst
h retry: -m models/ggml-base.bin -f in.wav -of retry -nt -l ru -otxt --suppress-nst --vad --vad-model found-vad.bin -vsd 400 -tp 0.20
h clip retry: -m models/ggml-base.bin -f in.wav -of retry -nt -l ru -otxt --suppress-nst -tp 0.20
"##,
    );
}

fn fixed_transcript() -> TimedTranscript {
    TimedTranscript::from_segments(vec![TimedSegment {
        start_ms: 1_000,
        end_ms: 3_500,
        text: "hello there".to_string(),
        speaker: Some("Person 1".to_string()),
    }])
}

fn fixed_run() -> AsrDecodeRun {
    AsrDecodeRun {
        temperature: 0.0,
        selected: true,
        condition_on_previous_text: true,
        isolated_clip: false,
        suppress_nst: true,
        vad_enabled: true,
        vad_model: Some("vad.bin".to_string()),
        vad_min_speech_ms: Some(300),
        detected_language: Some("ru".to_string()),
    }
}

#[test]
fn g0_f_local_checkpoint_bytes_and_error_texts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chunk-0.json");
    write_whisper_checkpoint(
        &path,
        &WhisperCheckpoint {
            transcript: fixed_transcript(),
            chunk_start_ms: 255_000,
            decode_runs: vec![fixed_run()],
            plain_timed_fallback: false,
        },
    )
    .unwrap();
    let plain_fallback = dir.path().join("chunk-1.json");
    write_whisper_checkpoint(
        &plain_fallback,
        &WhisperCheckpoint {
            transcript: TimedTranscript::plain_text_only("just text".to_string()),
            chunk_start_ms: 0,
            decode_runs: vec![fixed_run()],
            plain_timed_fallback: true,
        },
    )
    .unwrap();
    let mut actual = String::new();
    actual.push_str(&std::fs::read_to_string(&path).unwrap());
    actual.push('\n');
    actual.push_str(&std::fs::read_to_string(&plain_fallback).unwrap());
    actual.push('\n');

    // Errors: a missing parent folder (write), a folder where the file should be (read).
    let missing = dir.path().join("nope").join("chunk-0.json");
    let write_error = write_whisper_checkpoint(
        &missing,
        &WhisperCheckpoint {
            transcript: fixed_transcript(),
            chunk_start_ms: 0,
            decode_runs: vec![fixed_run()],
            plain_timed_fallback: false,
        },
    )
    .unwrap_err();
    assert!(
        write_error.starts_with(&format!("write checkpoint {}: ", missing.display())),
        "{write_error}"
    );
    let folder = dir.path().join("chunk-2.json");
    std::fs::create_dir(&folder).unwrap();
    let read_error = read_whisper_checkpoint(&folder, true).err().unwrap();
    assert!(
        read_error.starts_with(&format!("read checkpoint {}: ", folder.display())),
        "{read_error}"
    );
    // A file that does not parse is a miss, not an error.
    let broken = dir.path().join("chunk-3.json");
    std::fs::write(&broken, b"not json").unwrap();
    assert!(read_whisper_checkpoint(&broken, true).unwrap().is_none());
    check(
        "G0-F local",
        actual,
        r##"
{"transcript":{"text":"hello there","segments":[{"startMs":1000,"endMs":3500,"text":"hello there","speaker":"Person 1"}]},"chunk_start_ms":255000,"decode_runs":[{"temperature":0.0,"selected":true,"conditionOnPreviousText":true,"isolatedClip":false,"suppressNst":true,"vadEnabled":true,"vadModel":"vad.bin","vadMinSpeechMs":300,"detectedLanguage":"ru"}]}
{"transcript":{"text":"just text","segments":[]},"chunk_start_ms":0,"decode_runs":[{"temperature":0.0,"selected":true,"conditionOnPreviousText":true,"isolatedClip":false,"suppressNst":true,"vadEnabled":true,"vadModel":"vad.bin","vadMinSpeechMs":300,"detectedLanguage":"ru"}],"plain_timed_fallback":true}
"##,
    );
}
