//! Card 15: the settings matrix shared by the golden (G0) snapshots and the
//! decode-plan tests. Each case is one way a track can be decoded; the names
//! are the letters of design-15 section 5.1.

use crate::settings::{AppSettings, TranscriptionMode};

pub(crate) struct Case {
    pub name: &'static str,
    pub settings: AppSettings,
    /// A VAD model file with fixed bytes is given to the decode.
    pub vad: bool,
}

/// The HTTP defaults of the matrix: a case overrides what it tests.
fn http_base() -> AppSettings {
    AppSettings {
        transcription_mode: TranscriptionMode::HttpApi,
        api_base_url: "https://api.example.test/v1".into(),
        api_model: "whisper-1".into(),
        api_key: "test-key".into(),
        ..AppSettings::default()
    }
}

fn http(name: &'static str, settings: AppSettings) -> Case {
    Case {
        name,
        settings,
        vad: false,
    }
}

fn local(name: &'static str, settings: AppSettings, vad: bool) -> Case {
    Case {
        name,
        settings: AppSettings {
            transcription_mode: TranscriptionMode::LocalWhisper,
            whisper_model: "base".into(),
            ..settings
        },
        vad,
    }
}

/// The matrix of design-15 section 5.1 plus the extra key cases of section 6.
pub(crate) fn cases() -> Vec<Case> {
    let base = AppSettings::default;
    vec![
        // (a) HTTP, WebVTT, no language, URL with a trailing slash.
        http(
            "a",
            AppSettings {
                export_webvtt: true,
                language: None,
                api_base_url: "https://api.example.test/v1/".into(),
                ..http_base()
            },
        ),
        // (a2) the same with an empty saved language: same key as (a).
        http(
            "a2",
            AppSettings {
                export_webvtt: true,
                language: Some(String::new()),
                api_base_url: "https://api.example.test/v1/".into(),
                ..http_base()
            },
        ),
        // (b) HTTP, plain text, Russian.
        http(
            "b",
            AppSettings {
                export_webvtt: false,
                language: Some("ru".into()),
                ..http_base()
            },
        ),
        // (c) HTTP, language with spaces.
        http(
            "c",
            AppSettings {
                export_webvtt: true,
                language: Some(" en ".into()),
                ..http_base()
            },
        ),
        // (c0) the settings whose 3.0.0 key `local_checkpoint_key_changes_scope_but_http_key_does_not` pins.
        http(
            "c0",
            AppSettings {
                export_webvtt: true,
                language: Some("de".into()),
                ..http_base()
            },
        ),
        // (c2) HTTP, URL with spaces and slashes, model with spaces.
        http(
            "c2",
            AppSettings {
                export_webvtt: true,
                language: Some("de".into()),
                api_base_url: "  https://api.example.test/v1///  ".into(),
                api_model: " whisper 1 ".into(),
                ..http_base()
            },
        ),
        // (d) local, WebVTT, language chosen by whisper.
        local(
            "d",
            AppSettings {
                export_webvtt: true,
                language: None,
                ..base()
            },
            false,
        ),
        // (e) local, WebVTT, Russian, VAD model file.
        local(
            "e",
            AppSettings {
                export_webvtt: true,
                language: Some("ru".into()),
                ..base()
            },
            true,
        ),
        // (f) local tinydiarize: speaker labels, English, WebVTT.
        local(
            "f",
            AppSettings {
                export_webvtt: true,
                label_speakers: true,
                language: Some("en".into()),
                ..base()
            },
            false,
        ),
        // (f2) local tinydiarize with the saved language " EN ".
        local(
            "f2",
            AppSettings {
                export_webvtt: true,
                label_speakers: true,
                language: Some(" EN ".into()),
                ..base()
            },
            false,
        ),
        // (g) local, pyannote replaces tinydiarize.
        local(
            "g",
            AppSettings {
                export_webvtt: true,
                label_speakers: true,
                language: Some("en".into()),
                diarize_speakers: true,
                hf_token: "test-token".into(),
                diarize_python_path: Some("python".into()),
                ..base()
            },
            false,
        ),
        // (h) local, no WebVTT.
        local(
            "h",
            AppSettings {
                export_webvtt: false,
                language: Some("ru".into()),
                ..base()
            },
            false,
        ),
    ]
}

/// The case named `name`.
pub(crate) fn case(name: &str) -> Case {
    cases()
        .into_iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no case {name}"))
}
