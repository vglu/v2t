//! Dependency rules between settings (card 78): saved settings + input →
//! effective settings + why. The one place for these rules on the Rust side;
//! `src/lib/effectiveSettings.ts` mirrors it and both read
//! `src/types/effective-settings.cases.json`.
//!
//! The values describe the speech recognition route (and OCR for
//! [`SourceKind::Vision`]). The subtitle shortcut, when it finds subtitles,
//! never reaches that route.

use serde::Serialize;
use serde_json::Value;

use crate::settings::{AppSettings, BriefDocMode, BriefModelProfile, TranscriptionMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Url,
    File,
    /// A local image / PDF / DOCX read by the OCR pipeline.
    Vision,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ReasonCode {
    /// OCR writes only the text.
    VisionInput,
    /// In-app recognition writes only the transcript pair.
    BrowserWhisper,
    WebvttOff,
    /// tinydiarize is English-only.
    LanguageNotEnglish,
    /// tinydiarize is a local Whisper model.
    LocalWhisperOnly,
    DiarizeReplacesSpeakerLabels,
    DiarizeNeedsToken,
    DiarizeNeedsPython,
    /// Brief needs the audio and the video, so subtitles are not enough.
    BriefNeedsAudio,
    /// `.srt` is a copy of the downloaded subtitles.
    NeedsSubtitles,
    LinkOnly,
    AccurateOnlyForFdd,
    RestSpeakerLabelsNeedWebvtt,
    /// The run on the graphics card failed; recognition goes on on the processor, slower.
    /// Only a running job learns this, so it is not in the TypeScript mirror of these rules.
    AccelerationFailed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reason {
    /// Field name as in the settings JSON.
    pub field: &'static str,
    pub requested: Value,
    pub effective: Value,
    pub reason_code: ReasonCode,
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

/// Turn a requested flag off when `block` names why.
fn gate(
    reasons: &mut Vec<Reason>,
    field: &'static str,
    requested: bool,
    block: Option<ReasonCode>,
) -> bool {
    match block {
        Some(reason_code) if requested => {
            reasons.push(Reason {
                field,
                requested: Value::Bool(true),
                effective: Value::Bool(false),
                reason_code,
            });
            false
        }
        _ => requested,
    }
}

fn english(language: Option<&str>) -> bool {
    language.is_some_and(|l| l.trim().eq_ignore_ascii_case("en"))
}

/// Whether tinydiarize speaker labels may run for this language.
///
/// `small.en-tdrz` forces English decoding. Applying it when the operator set
/// Russian (or left language on auto) produces garbage like
/// `(speaking in foreign language)`. Only an explicit `en` unlocks speakers.
pub fn label_speakers_effective(
    export_webvtt: bool,
    label_speakers: bool,
    language: Option<&str>,
) -> bool {
    export_webvtt && label_speakers && english(language)
}

fn diarize_block(settings: &AppSettings) -> Option<ReasonCode> {
    if !settings.export_webvtt {
        Some(ReasonCode::WebvttOff)
    } else if settings.hf_token.trim().is_empty() {
        Some(ReasonCode::DiarizeNeedsToken)
    } else if settings
        .diarize_python_path
        .as_deref()
        .map_or(true, |p| p.trim().is_empty())
    {
        Some(ReasonCode::DiarizeNeedsPython)
    } else {
        None
    }
}

fn accurate_block(settings: &AppSettings) -> Option<ReasonCode> {
    (settings.brief_model_profile == BriefModelProfile::Accurate
        && settings.brief_doc_mode != BriefDocMode::Fdd)
        .then_some(ReasonCode::AccurateOnlyForFdd)
}

/// A saved Brief turns the shortcut off even where Brief itself does not run.
fn subtitles_block(settings: &AppSettings, source: SourceKind) -> Option<ReasonCode> {
    match source {
        SourceKind::Vision => Some(ReasonCode::VisionInput),
        SourceKind::File => Some(ReasonCode::LinkOnly),
        SourceKind::Url => settings
            .generate_brief
            .then_some(ReasonCode::BriefNeedsAudio),
    }
}

pub fn effective_settings(saved: &AppSettings, source: SourceKind) -> Effective {
    let vision = source == SourceKind::Vision;
    let ocr = vision.then_some(ReasonCode::VisionInput);
    let browser = (saved.transcription_mode == TranscriptionMode::BrowserWhisper)
        .then_some(ReasonCode::BrowserWhisper);
    let transcript_pair_only = ocr.or(browser);
    let mut reasons = Vec::new();
    let r = &mut reasons;

    let export_webvtt = gate(r, "exportWebVtt", saved.export_webvtt, ocr);

    let diarize_blocked = transcript_pair_only.or_else(|| diarize_block(saved));
    let diarize_runs = saved.diarize_speakers && diarize_blocked.is_none();
    let labels_blocked = transcript_pair_only.or_else(|| {
        if !saved.export_webvtt {
            Some(ReasonCode::WebvttOff)
        } else if diarize_runs {
            Some(ReasonCode::DiarizeReplacesSpeakerLabels)
        } else if saved.transcription_mode != TranscriptionMode::LocalWhisper {
            Some(ReasonCode::LocalWhisperOnly)
        } else if !english(saved.language.as_deref()) {
            Some(ReasonCode::LanguageNotEnglish)
        } else {
            None
        }
    });
    let label_speakers = gate(r, "labelSpeakers", saved.label_speakers, labels_blocked);
    let diarize_speakers = gate(r, "diarizeSpeakers", saved.diarize_speakers, diarize_blocked);

    let generate_brief = gate(r, "generateBrief", saved.generate_brief, transcript_pair_only);
    let keep_media_info = gate(r, "keepMediaInfo", saved.keep_media_info, transcript_pair_only);

    let subs_blocked = subtitles_block(saved, source);
    let use_subtitles_when_available = gate(
        r,
        "useSubtitlesWhenAvailable",
        saved.use_subtitles_when_available,
        subs_blocked,
    );
    let srt_blocked = match source {
        SourceKind::Url => (!use_subtitles_when_available).then_some(ReasonCode::NeedsSubtitles),
        _ => subs_blocked,
    };
    let keep_srt = gate(r, "keepSrt", saved.keep_srt, srt_blocked);

    let keep_downloaded_video = gate(
        r,
        "keepDownloadedVideo",
        saved.keep_downloaded_video,
        ocr.or((source == SourceKind::File).then_some(ReasonCode::LinkOnly)),
    );
    let keep_downloaded_audio = gate(r, "keepDownloadedAudio", saved.keep_downloaded_audio, ocr);

    let brief_model_profile = match accurate_block(saved) {
        Some(reason_code) => {
            reasons.push(Reason {
                field: "briefModelProfile",
                requested: Value::from("accurate"),
                effective: Value::from("fast"),
                reason_code,
            });
            BriefModelProfile::Fast
        }
        None => saved.brief_model_profile,
    };

    Effective {
        export_webvtt,
        label_speakers,
        diarize_speakers,
        generate_brief,
        keep_media_info,
        use_subtitles_when_available,
        keep_srt,
        keep_downloaded_video,
        keep_downloaded_audio,
        brief_model_profile,
        reasons,
    }
}

/// What was asked for and a job on this route will not write at all, so the job
/// has to say it (card 52).
pub fn unmet_requests(saved: &AppSettings, source: SourceKind) -> Vec<Reason> {
    let mut reasons = effective_settings(saved, source).reasons;
    reasons.retain(|r| {
        matches!(r.field, "generateBrief" | "keepMediaInfo")
            && matches!(
                r.reason_code,
                ReasonCode::BrowserWhisper | ReasonCode::VisionInput
            )
    });
    reasons
}

/// Lay the REST output options over the saved settings. Speaker labels are
/// written into the WebVTT pair, so asking for them turns the export on; the
/// returned reason is set when that changed what was asked.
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
    if label_speakers != Some(true) || settings.export_webvtt {
        return None;
    }
    settings.export_webvtt = true;
    Some(Reason {
        field: "exportWebVtt",
        requested: Value::Bool(false),
        effective: Value::Bool(true),
        reason_code: ReasonCode::RestSpeakerLabelsNeedWebvtt,
    })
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
