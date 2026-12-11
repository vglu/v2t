//! Card 15, step G0: golden snapshots taken before the decode plan exists.
//!
//! G0-K: the checkpoint key of every case of the decode matrix. A key that
//! changes orphans the checkpoints of a running job (HTTP would pay again), so
//! these literals must never change.
//! G0-P: the provenance block of `.info.json` and its `language` field.

use super::*;
use crate::decode_matrix_tests::{case, cases};

const WAV_BYTES: &[u8] = b"test audio";
const VAD_BYTES: &[u8] = b"vad model bytes";

/// The checkpoint key of `case`, from the files the key hashes.
fn key_of(case: &crate::decode_matrix_tests::Case) -> String {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("audio.wav");
    let vad = dir.path().join("vad.bin");
    std::fs::write(&wav, WAV_BYTES).unwrap();
    std::fs::write(&vad, VAD_BYTES).unwrap();
    stable_checkpoint_key(&wav, &case.settings, case.vad.then_some(vad.as_path())).unwrap()
}

fn check(name: &str, actual: String, expected: &str) {
    let expected = expected.strip_prefix('\n').unwrap_or(expected);
    if actual != expected {
        panic!("G0 snapshot {name} changed.\n<<<<<<< actual\n{actual}>>>>>>> end");
    }
}

#[test]
fn g0_k_checkpoint_keys_of_the_decode_matrix() {
    let mut actual = String::new();
    for case in cases() {
        actual.push_str(&format!("{} {}\n", case.name, key_of(&case)));
    }
    check(
        "G0-K",
        actual,
        r##"
a 439f17e0da5b948f86dd554973d3ea3f9f2f7359636d214eaf166fe5d67c9ed6
a2 439f17e0da5b948f86dd554973d3ea3f9f2f7359636d214eaf166fe5d67c9ed6
b 5b8940ec9051fbbb76531ed4fb69cbb0018d9e2c28886eae70eb677d28e9f8b2
c 93c4b5be1a350ab97fea4cdc02c0114c23834acc96f1a55ab2f354e62f5d179b
c0 d3b49ad99b8250151f520d0643bb483b1fa67592dab300b06b671da333aaec02
c2 4df5f409c988080511ef820e28795e2fd57664d700db36d5e86080a89a611b11
d 9a7d774195112f507c8a93dbddcaf165fda7726c19cb38ce643afff2937be5be
e 28d8c854bc783e39484a0379baab1be15e361bff3ceeaec5dfccb70786fcf42d
f cecde16eb9b66c8bdf5a5c99050b67c4f55314900680db1e7bef51522369fb31
f2 cecde16eb9b66c8bdf5a5c99050b67c4f55314900680db1e7bef51522369fb31
g ea7ac0586993f073c4e78d8d453ac039089e74ea020a6a8a86d972672b777698
h 3480e668d770a4cbf0e8b5430dbe5c4ce6e84e61541c1a375a8ede49edb10d10
"##,
    );
}

/// `None` and `Some("")` hash to one key (`unwrap_or("")`).
#[test]
fn g0_k_an_empty_saved_language_is_the_same_key_as_none() {
    assert_eq!(key_of(&case("a")), key_of(&case("a2")));
}

/// Card 15 (P1): the language of the record reads the plan, and gives what the
/// settings-based rule gave: only an auto-language local decode keeps it.
#[test]
fn the_record_language_by_plan_equals_the_rule_by_settings() {
    use crate::timed_transcript::AsrDecodeRun;
    let runs = vec![AsrDecodeRun {
        detected_language: Some("ru".into()),
        ..run(0.0, false)
    }];
    for case in cases() {
        let settings = &case.settings;
        let auto = settings
            .language
            .as_deref()
            .is_none_or(|l| l.trim().is_empty());
        let by_settings = if auto && settings.transcription_mode == TranscriptionMode::LocalWhisper
        {
            whisper_local::record_detected_language(&runs)
        } else {
            None
        };
        let plan = decode_plan_for_track(settings, None).unwrap();
        assert_eq!(
            detected_language_for_record(plan.as_ref(), settings, &runs),
            by_settings,
            "case {}",
            case.name
        );
    }
}

/// The in-app engine has no plan: the stage answers it with its own error.
#[test]
fn the_browser_engine_gets_no_plan_from_the_job() {
    let settings = AppSettings {
        transcription_mode: TranscriptionMode::BrowserWhisper,
        ..AppSettings::default()
    };
    assert!(decode_plan_for_track(&settings, None).unwrap().is_none());
}

fn run(temperature: f64, vad: bool) -> crate::timed_transcript::AsrDecodeRun {
    crate::timed_transcript::AsrDecodeRun {
        temperature,
        selected: true,
        condition_on_previous_text: true,
        isolated_clip: false,
        suppress_nst: true,
        vad_enabled: vad,
        vad_model: vad.then(|| "vad.bin".to_string()),
        vad_min_speech_ms: vad.then_some(300),
        detected_language: None,
    }
}

#[test]
fn g0_p_provenance_and_the_record_language() {
    let mut actual = String::new();
    for name in ["a", "d", "f", "g"] {
        let case = case(name);
        let provenance =
            build_asr_provenance(&case.settings, &[run(0.0, false), run(0.2, true)]).unwrap();
        actual.push_str(&format!(
            "{name} {}\n",
            serde_json::to_string(&provenance).unwrap()
        ));
    }
    // The top-level `language` of `.info.json` is the saved setting as is.
    for name in ["c", "f2"] {
        let case = case(name);
        let document = media_info::build_document_with_asr(
            "title",
            "source",
            "file",
            "2026-01-01",
            case.settings.language.as_deref(),
            "job",
            1,
            1,
            Path::new("out.txt"),
            case.settings.export_webvtt,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        );
        let json = serde_json::to_value(&document).unwrap();
        actual.push_str(&format!("doc {name} language {}\n", json["language"]));
    }
    check(
        "G0-P",
        actual,
        r##"
a {"mode":"httpApi","model":"whisper-1","temperature":null,"conditionOnPreviousText":true,"suppressNst":true,"vadEnabled":null,"exportWebvtt":true,"decodeRuns":[{"temperature":0.0,"selected":true,"conditionOnPreviousText":true,"isolatedClip":false,"suppressNst":true,"vadEnabled":false},{"temperature":0.2,"selected":true,"conditionOnPreviousText":true,"isolatedClip":false,"suppressNst":true,"vadEnabled":true,"vadModel":"vad.bin","vadMinSpeechMs":300}]}
d {"mode":"localWhisper","model":"base","temperature":null,"conditionOnPreviousText":true,"suppressNst":true,"vadEnabled":null,"exportWebvtt":true,"decodeRuns":[{"temperature":0.0,"selected":true,"conditionOnPreviousText":true,"isolatedClip":false,"suppressNst":true,"vadEnabled":false},{"temperature":0.2,"selected":true,"conditionOnPreviousText":true,"isolatedClip":false,"suppressNst":true,"vadEnabled":true,"vadModel":"vad.bin","vadMinSpeechMs":300}]}
f {"mode":"localWhisper","model":"small.en-tdrz","language":"en","temperature":null,"conditionOnPreviousText":true,"suppressNst":true,"vadEnabled":null,"exportWebvtt":true,"decodeRuns":[{"temperature":0.0,"selected":true,"conditionOnPreviousText":true,"isolatedClip":false,"suppressNst":true,"vadEnabled":false},{"temperature":0.2,"selected":true,"conditionOnPreviousText":true,"isolatedClip":false,"suppressNst":true,"vadEnabled":true,"vadModel":"vad.bin","vadMinSpeechMs":300}]}
g {"mode":"localWhisper","model":"base","language":"en","temperature":null,"conditionOnPreviousText":true,"suppressNst":true,"vadEnabled":null,"exportWebvtt":true,"decodeRuns":[{"temperature":0.0,"selected":true,"conditionOnPreviousText":true,"isolatedClip":false,"suppressNst":true,"vadEnabled":false},{"temperature":0.2,"selected":true,"conditionOnPreviousText":true,"isolatedClip":false,"suppressNst":true,"vadEnabled":true,"vadModel":"vad.bin","vadMinSpeechMs":300}]}
doc c language " en "
doc f2 language " EN "
"##,
    );
}
