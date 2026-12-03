//! Dependency rules between settings (card 78): saved settings + input →
//! effective settings + why. Stub: no rule yet.

use serde::Serialize;
use serde_json::Value;

use crate::settings::{AppSettings, BriefModelProfile};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Url,
    File,
    /// A local image / PDF / DOCX read by the OCR pipeline.
    Vision,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reason {
    pub field: &'static str,
    pub requested: Value,
    pub effective: Value,
    pub reason_code: &'static str,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Effective {
    #[serde(rename = "exportWebVtt")]
    pub export_webvtt: bool,
    pub label_speakers: bool,
    pub diarize_speakers: bool,
    pub generate_brief: bool,
    pub keep_media_info: bool,
    pub use_subtitles_when_available: bool,
    pub keep_srt: bool,
    pub keep_downloaded_video: bool,
    pub keep_downloaded_audio: bool,
    pub brief_model_profile: BriefModelProfile,
    pub reasons: Vec<Reason>,
}

pub fn effective_settings(saved: &AppSettings, _source: SourceKind) -> Effective {
    Effective {
        export_webvtt: saved.export_webvtt,
        label_speakers: saved.label_speakers,
        diarize_speakers: saved.diarize_speakers,
        generate_brief: saved.generate_brief,
        keep_media_info: saved.keep_media_info,
        use_subtitles_when_available: saved.use_subtitles_when_available,
        keep_srt: saved.keep_srt,
        keep_downloaded_video: saved.keep_downloaded_video,
        keep_downloaded_audio: saved.keep_downloaded_audio,
        brief_model_profile: saved.brief_model_profile,
        reasons: Vec::new(),
    }
}

/// Lay the REST output options over the saved settings.
pub fn apply_rest_output_options(
    settings: &mut AppSettings,
    export_webvtt: Option<bool>,
    label_speakers: Option<bool>,
) -> Option<Reason> {
    if let Some(value) = export_webvtt {
        settings.export_webvtt = value;
    }
    if let Some(value) = label_speakers {
        settings.label_speakers = value;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const CASES: &str = include_str!("../../src/types/effective-settings.cases.json");

    fn settings_from(base: &Value, overrides: &Value) -> AppSettings {
        let mut value = serde_json::to_value(AppSettings::default()).unwrap();
        for layer in [base, overrides] {
            for (key, v) in layer.as_object().unwrap() {
                value[key.as_str()] = v.clone();
            }
        }
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn card78_shared_case_table() {
        let table: Value = serde_json::from_str(CASES).unwrap();
        let cases = table["cases"].as_array().unwrap();
        assert!(!cases.is_empty());
        let mut failures = Vec::new();
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let source = match case["source"].as_str().unwrap() {
                "url" => SourceKind::Url,
                "file" => SourceKind::File,
                "vision" => SourceKind::Vision,
                other => panic!("{name}: unknown source {other}"),
            };
            let mut settings = settings_from(&table["base"], &case["settings"]);
            let mut forced = None;
            if let Some(rest) = case.get("rest") {
                forced = apply_rest_output_options(
                    &mut settings,
                    rest["exportWebVtt"].as_bool(),
                    rest["labelSpeakers"].as_bool(),
                );
            }

            // What was asked for, with each listed change laid over it.
            let asked = serde_json::to_value(&settings).unwrap();
            let mut expected = serde_json::json!({});
            for key in [
                "exportWebVtt",
                "labelSpeakers",
                "diarizeSpeakers",
                "generateBrief",
                "keepMediaInfo",
                "useSubtitlesWhenAvailable",
                "keepSrt",
                "keepDownloadedVideo",
                "keepDownloadedAudio",
                "briefModelProfile",
            ] {
                expected[key] = asked[key].clone();
            }
            // A forced value is not what was asked for.
            let rest_asked_webvtt = case["reasons"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["reasonCode"] == "restSpeakerLabelsNeedWebvtt");
            if let Some(reason) = rest_asked_webvtt {
                expected["exportWebVtt"] = reason["requested"].clone();
            }
            for reason in case["reasons"].as_array().unwrap() {
                expected[reason["field"].as_str().unwrap()] = reason["effective"].clone();
            }
            expected["reasons"] = case["reasons"].clone();

            let mut got = effective_settings(&settings, source);
            if let Some(reason) = forced {
                got.reasons.insert(0, reason);
            }
            let got = serde_json::to_value(&got).unwrap();
            if got != expected {
                failures.push(format!("{name}:\n  got      {got}\n  expected {expected}"));
            }
        }
        assert!(
            failures.is_empty(),
            "{} of {} cases failed\n{}",
            failures.len(),
            cases.len(),
            failures.join("\n")
        );
    }
}
