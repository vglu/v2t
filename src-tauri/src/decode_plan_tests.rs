//! Card 15, step P1: the checkpoint key, the launch and the provenance of a
//! decode come from one plan (design-15, invariants P1-P6).

use super::*;
use crate::decode_matrix_tests::{cases, Case};
use crate::settings::TranscriptionMode;
use crate::timed_transcript::AsrDecodeRun;

fn plan_of(case: &Case, vad_path: &Path) -> DecodePlan {
    DecodePlan::from_settings(&case.settings, case.vad.then_some(vad_path)).unwrap()
}

fn selected_run() -> AsrDecodeRun {
    AsrDecodeRun {
        temperature: 0.0,
        selected: true,
        condition_on_previous_text: true,
        isolated_clip: false,
        suppress_nst: true,
        vad_enabled: false,
        vad_model: None,
        vad_min_speech_ms: None,
        detected_language: None,
    }
}

fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let at = args.iter().position(|a| a == flag)?;
    args.get(at + 1).map(String::as_str)
}

/// The same matrix as G0: P1-P3 and P6 for every case.
#[test]
fn one_plan_gives_key_launch_and_provenance() {
    let dir = tempfile::tempdir().unwrap();
    let vad_path = dir.path().join("vad.bin");
    std::fs::write(&vad_path, b"vad model bytes").unwrap();
    let models_dir = dir.path().join("models");
    for case in cases() {
        let plan = plan_of(&case, &vad_path);
        let name = case.name;
        let settings = &case.settings;
        let key = plan.key_inputs().unwrap();
        let provenance = plan.provenance(&[selected_run()]);
        let saved_language = settings
            .language
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string);

        // P1: one model in the key and in the provenance.
        assert_eq!(key.model, provenance.model, "{name}: P1");
        assert_eq!(key.export_webvtt, settings.export_webvtt, "{name}");
        assert_eq!(provenance.export_webvtt, settings.export_webvtt, "{name}");
        // P2: the language of the key (trimmed) is the language of the provenance.
        assert_eq!(
            key.language
                .as_deref()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string),
            provenance.language,
            "{name}: P2 key"
        );

        match settings.transcription_mode {
            TranscriptionMode::HttpApi => {
                assert_eq!(plan.kind(), EngineKind::Http, "{name}");
                assert!(!plan.is_local() && !plan.tdrz(), "{name}");
                assert!(plan.whisper_launch(&models_dir).is_none(), "{name}");
                let launch = plan.http_launch().unwrap();
                assert_eq!(key.mode, "httpApi");
                assert_eq!(provenance.mode, "httpApi");
                // P6: the request carries the raw settings; only the key normalizes.
                assert_eq!(launch.base_url, settings.api_base_url, "{name}: P6");
                assert_eq!(launch.model, settings.api_model, "{name}: P6");
                assert_eq!(provenance.model, launch.model, "{name}: P1");
                assert_eq!(
                    key.provider_scope,
                    settings.api_base_url.trim().trim_end_matches('/'),
                    "{name}"
                );
                assert_eq!(key.language, settings.language, "{name}: key keeps the saved value");
                assert_eq!(launch.language, saved_language, "{name}: P2");
                assert_eq!(provenance.language, launch.language, "{name}: P2");
                assert_eq!(launch.export_webvtt, settings.export_webvtt, "{name}");
            }
            TranscriptionMode::LocalWhisper => {
                assert_eq!(plan.kind(), EngineKind::Local, "{name}");
                assert!(plan.is_local(), "{name}");
                assert!(plan.http_launch().is_none(), "{name}");
                let launch = plan.whisper_launch(&models_dir).unwrap();
                assert_eq!(key.mode, "localWhisper");
                assert_eq!(provenance.mode, "localWhisper");
                // P1: the catalog entry gives the id of the key and the file of the launch.
                assert_eq!(launch.model.id, key.model, "{name}: P1");
                assert_eq!(launch.model_path, models_dir.join(launch.model.file_name), "{name}");
                // P3: tinydiarize, the model, the key scope and the labels agree.
                let tdrz = plan.tdrz();
                assert_eq!(launch.tdrz, tdrz, "{name}: P3");
                assert_eq!(launch.model.id == "small.en-tdrz", tdrz, "{name}: P3");
                assert!(
                    key.provider_scope.contains(if tdrz { ":tdrz:" } else { ":plain:" }),
                    "{name}: P3 {}",
                    key.provider_scope
                );
                // P2: "auto" in the launch is no language in the provenance.
                match provenance.language.as_deref() {
                    Some(language) => assert_eq!(launch.language, language, "{name}: P2"),
                    None => assert_eq!(launch.language, "auto", "{name}: P2"),
                }
                if tdrz {
                    assert_eq!(launch.language, "en", "{name}");
                    assert_eq!(key.language.as_deref(), Some("en"), "{name}");
                }
                assert_eq!(launch.vad_model.is_some(), case.vad, "{name}");
                assert_eq!(launch.export_webvtt, settings.export_webvtt, "{name}");
                assert_eq!(
                    key.provider_scope.ends_with("no-vad"),
                    !case.vad,
                    "{name}: VAD in the key"
                );

                // The launch reaches whisper-cli as it is: chunk, clip and retry.
                let args = crate::whisper_local::build_whisper_args(
                    Path::new("in.wav"),
                    Path::new("out"),
                    &launch,
                    false,
                );
                assert_eq!(
                    flag_value(&args, "-m"),
                    Some(launch.model_path.to_string_lossy().as_ref()),
                    "{name}"
                );
                assert_eq!(flag_value(&args, "-l"), Some(launch.language.as_str()), "{name}");
                assert_eq!(args.iter().any(|a| a == "-tdrz"), tdrz, "{name}: P3 args");
                let vad_arg = flag_value(&args, "--vad-model");
                assert_eq!(
                    vad_arg.is_some(),
                    case.vad && settings.export_webvtt,
                    "{name}: VAD args"
                );
                let clip = crate::whisper_local::build_whisper_args(
                    Path::new("in.wav"),
                    Path::new("out"),
                    &launch,
                    true,
                );
                assert!(flag_value(&clip, "--vad-model").is_none(), "{name}: clip without VAD");
                assert_eq!(flag_value(&clip, "-l"), flag_value(&args, "-l"), "{name}");
                let retry = crate::whisper_local::build_retry_args(
                    &args,
                    Path::new("retry"),
                    false,
                    || launch.vad_model.clone(),
                );
                assert_eq!(flag_value(&retry, "-m"), flag_value(&args, "-m"), "{name}: retry");
                assert_eq!(flag_value(&retry, "-l"), flag_value(&args, "-l"), "{name}: retry");
                assert_eq!(retry.iter().any(|a| a == "-tdrz"), tdrz, "{name}: retry");
            }
            TranscriptionMode::BrowserWhisper => unreachable!("the matrix has no browser case"),
        }
    }
}

/// The key reads the files it hashes: the WAV and, for local, the VAD model.
#[test]
fn the_key_is_built_only_from_the_key_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("audio.wav");
    let vad = dir.path().join("vad.bin");
    std::fs::write(&wav, b"test audio").unwrap();
    std::fs::write(&vad, b"vad model bytes").unwrap();
    for case in cases() {
        let plan = plan_of(&case, &vad);
        let inputs = plan.key_inputs().unwrap();
        let by_hand = crate::transcribe::build_chunk_checkpoint_key(
            &wav,
            inputs.mode,
            &inputs.provider_scope,
            &inputs.model,
            inputs.language.as_deref(),
            inputs.export_webvtt,
        )
        .unwrap();
        assert_eq!(plan.checkpoint_key(&wav).unwrap(), by_hand, "{}", case.name);
    }
}

/// Card 147: asking for times changes no checkpoint key.
#[test]
fn keeping_timings_does_not_change_the_key() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("audio.wav");
    let vad = dir.path().join("vad.bin");
    std::fs::write(&wav, b"test audio").unwrap();
    std::fs::write(&vad, b"vad model bytes").unwrap();
    for case in cases() {
        let plan = plan_of(&case, &vad);
        let key = plan.checkpoint_key(&wav).unwrap();
        let kept = plan.keeping_timings(true);
        assert_eq!(kept.checkpoint_key(&wav).unwrap(), key, "{}", case.name);
        let webvtt = case.settings.export_webvtt;
        if let Some(launch) = kept.whisper_launch(dir.path()) {
            assert_eq!(launch.shadow_timings, !webvtt, "{}", case.name);
        }
        if let Some(launch) = kept.http_launch() {
            assert_eq!(launch.shadow_timings, !webvtt, "{}", case.name);
        }
    }
}

#[test]
fn an_unknown_local_model_fails_where_the_key_used_to() {
    let settings = AppSettings {
        transcription_mode: TranscriptionMode::LocalWhisper,
        whisper_model: "no-such-model".into(),
        ..AppSettings::default()
    };
    assert_eq!(
        DecodePlan::from_settings(&settings, None).unwrap_err(),
        "Unknown whisper model 'no-such-model' (pick a model in Settings)"
    );
}

/// The in-app engine has no plan; the job answers it with this text.
#[test]
fn the_browser_engine_has_no_plan() {
    let settings = AppSettings {
        transcription_mode: TranscriptionMode::BrowserWhisper,
        ..AppSettings::default()
    };
    assert_eq!(
        DecodePlan::from_settings(&settings, None).unwrap_err(),
        BROWSER_HAS_NO_PLAN
    );
    assert_eq!(
        BROWSER_HAS_NO_PLAN,
        "BrowserWhisper cannot be used in the Transcribe stage directly"
    );
}

/// The plan carries no secret: the API key is not in it, not even in `Debug`.
#[test]
fn the_plan_does_not_hold_the_api_key() {
    let settings = AppSettings {
        transcription_mode: TranscriptionMode::HttpApi,
        api_key: "sk-secret-value".into(),
        ..AppSettings::default()
    };
    let plan = DecodePlan::from_settings(&settings, None).unwrap();
    assert!(!format!("{plan:?}").contains("sk-secret-value"));
}

/// Card 221: the sidecar describes the decode of the track; a clip decoded
/// without the previous text does not turn its fields into "mixed".
#[test]
fn card221_a_clip_run_does_not_change_the_provenance_of_the_track() {
    let clip = AsrDecodeRun {
        condition_on_previous_text: false,
        temperature: 0.2,
        isolated_clip: true,
        vad_enabled: true,
        ..selected_run()
    };
    let dir = tempfile::tempdir().unwrap();
    let vad_path = dir.path().join("vad.bin");
    std::fs::write(&vad_path, b"vad model bytes").unwrap();
    for case in cases() {
        let got = plan_of(&case, &vad_path).provenance(&[selected_run(), clip.clone()]);
        assert_eq!(got.condition_on_previous_text, Some(true), "{}", case.name);
        assert_eq!(got.temperature, Some(0.0), "{}", case.name);
    }
}
