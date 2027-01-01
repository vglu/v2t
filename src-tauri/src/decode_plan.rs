//! The decode plan of one track (card 15, design-15 section 3.1).
//!
//! How the HTTP or the local whisper engine decodes a track is decided here,
//! once, from the settings. The checkpoint key, every launch of the decoder
//! (chunk, single pass, temperature retry, clip) and the provenance written to
//! `.info.json` are read from the plan and from nothing else. The in-app
//! (browser) engine has no plan.

use std::path::{Path, PathBuf};

use crate::effective_settings::{effective_settings, SourceKind};
use crate::settings::{AppSettings, TranscriptionMode};
use crate::timed_transcript::{
    normalize_http_provider_scope, sha256_file_hex, AsrDecodeRun, AsrProvenance,
    LOCAL_WHISPER_PROVIDER_SCOPE,
};
use crate::whisper_catalog::{self, WhisperModelCatalogEntry};

/// What the job answers when the in-app engine reaches the Transcribe stage.
pub(crate) const BROWSER_HAS_NO_PLAN: &str =
    "BrowserWhisper cannot be used in the Transcribe stage directly";

/// How one track is decoded by the HTTP or the local whisper engine.
///
/// The API key is not part of the plan: it is a secret and has no place in a
/// value that is logged or compared.
#[derive(Debug, Clone)]
pub(crate) struct DecodePlan {
    engine: EnginePlan,
    /// The saved setting, untrimmed: the checkpoint key hashes it as is, so
    /// the keys of running jobs stay valid.
    saved_language: Option<String>,
    export_webvtt: bool,
    /// The job keeps a record, so it wants phrase times (card 147). Not part
    /// of the checkpoint key: what is decoded and written stays the same.
    keep_timings: bool,
}

#[derive(Debug, Clone)]
enum EnginePlan {
    /// Raw settings values: no trim, no normalization (P6).
    Http { base_url: String, model: String },
    Local {
        /// `small.en-tdrz` when tinydiarize runs.
        model: &'static WhisperModelCatalogEntry,
        /// Effective speaker labels (tinydiarize).
        tdrz: bool,
        vad_model: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EngineKind {
    Http,
    Local,
}

/// What the checkpoint key is made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyInputs {
    pub mode: &'static str,
    pub provider_scope: String,
    pub model: String,
    /// The saved value as is (not trimmed); tinydiarize forces `en`.
    pub language: Option<String>,
    pub export_webvtt: bool,
}

/// One launch of whisper-cli: the model, the language and the speaker labels
/// every run of the track shares.
#[derive(Debug, Clone)]
pub(crate) struct WhisperLaunch {
    /// The catalog entry: the job checks, verifies and downloads the file by it.
    pub model: &'static WhisperModelCatalogEntry,
    /// `models_dir` joined with the file name of `model`.
    pub model_path: PathBuf,
    /// `en` for tinydiarize, else the trimmed saved language, else `auto`.
    pub language: String,
    /// `-tdrz`, and the speaker labels read from the output.
    pub tdrz: bool,
    pub vad_model: Option<PathBuf>,
    pub export_webvtt: bool,
    /// Without WebVTT, ask for times as well, for the record only.
    pub shadow_timings: bool,
}

/// Whether the provider has refused the request for times (`verbose_json`).
///
/// One handle is shared by the tracks of a job (card 168): after a refusal the
/// next tracks go plain at once and are not uploaded twice. It is not kept
/// between jobs: a refusal can be a passing state of the provider or the
/// effect of a setting, and a job that asks again costs one request.
#[derive(Debug, Clone, Default)]
pub(crate) struct TimesRefused(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl TimesRefused {
    pub(crate) fn get(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn set(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The fields of the HTTP request: the raw settings (P6).
#[derive(Debug, Clone)]
pub(crate) struct HttpLaunch {
    /// Shared by the tracks of a job; a plan gives a fresh one.
    pub times_refused: TimesRefused,
    pub base_url: String,
    pub model: String,
    /// Trimmed; `None` when empty.
    pub language: Option<String>,
    pub export_webvtt: bool,
    /// Without WebVTT, ask for times as well, for the record only.
    pub shadow_timings: bool,
}

impl DecodePlan {
    /// For the HTTP and the local engine; the browser engine gives an error.
    /// An unknown model fails here with the text the checkpoint key gave before.
    pub(crate) fn from_settings(
        settings: &AppSettings,
        vad_model: Option<&Path>,
    ) -> Result<Self, String> {
        let engine = match settings.transcription_mode {
            TranscriptionMode::HttpApi => EnginePlan::Http {
                base_url: settings.api_base_url.clone(),
                model: settings.api_model.clone(),
            },
            TranscriptionMode::LocalWhisper => {
                let tdrz = effective_settings(settings, SourceKind::File).label_speakers;
                EnginePlan::Local {
                    model: local_whisper_model(settings, tdrz)?,
                    tdrz,
                    vad_model: vad_model.map(Path::to_path_buf),
                }
            }
            TranscriptionMode::BrowserWhisper => return Err(BROWSER_HAS_NO_PLAN.to_string()),
        };
        Ok(Self {
            engine,
            saved_language: settings.language.clone(),
            export_webvtt: settings.export_webvtt,
            keep_timings: false,
        })
    }

    /// `keep`: the window keeps a record of the result; REST does not.
    pub(crate) fn keeping_timings(mut self, keep: bool) -> Self {
        self.keep_timings = keep;
        self
    }

    pub(crate) fn keeps_timings(&self) -> bool {
        self.keep_timings
    }

    fn shadow_timings(&self) -> bool {
        self.keep_timings && !self.export_webvtt
    }

    pub(crate) fn kind(&self) -> EngineKind {
        match self.engine {
            EnginePlan::Http { .. } => EngineKind::Http,
            EnginePlan::Local { .. } => EngineKind::Local,
        }
    }

    pub(crate) fn is_local(&self) -> bool {
        self.kind() == EngineKind::Local
    }

    /// Whether tinydiarize runs. Never true for HTTP.
    pub(crate) fn tdrz(&self) -> bool {
        matches!(self.engine, EnginePlan::Local { tdrz: true, .. })
    }

    /// The language the engine is told: saved, trimmed, `None` when blank.
    fn trimmed_language(&self) -> Option<String> {
        self.saved_language
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
    }

    /// Reads the VAD model file of a local plan to hash it.
    pub(crate) fn key_inputs(&self) -> Result<KeyInputs, String> {
        Ok(match &self.engine {
            EnginePlan::Http { base_url, model } => KeyInputs {
                mode: "httpApi",
                provider_scope: normalize_http_provider_scope(base_url),
                model: model.clone(),
                language: self.saved_language.clone(),
                export_webvtt: self.export_webvtt,
            },
            EnginePlan::Local {
                model,
                tdrz,
                vad_model,
            } => KeyInputs {
                mode: "localWhisper",
                // Legacy keys cannot distinguish a tinydiarize run from a plain one. Leave the old
                // directories untouched and start a fresh, mode-specific checkpoint set.
                // v5 (card 14): chunk checkpoints hold the raw decode, not a collapsed one.
                // v6 (card 222): decoded with timestamps on; v5 chunks miss speech.
                // v7 (card 225): a timed chunk with VAD saying a block twice is decoded
                // again; v6 ones may hold it. The others are as v6 wrote them.
                provider_scope: format!(
                    "{LOCAL_WHISPER_PROVIDER_SCOPE}:{}:{}:{}",
                    if self.export_webvtt && vad_model.is_some() {
                        "v7"
                    } else {
                        "v6"
                    },
                    if *tdrz { "tdrz" } else { "plain" },
                    match vad_model {
                        Some(path) => sha256_file_hex(path)?,
                        None => "no-vad".to_string(),
                    }
                ),
                model: model.id.to_string(),
                language: if *tdrz {
                    Some("en".to_string())
                } else {
                    self.saved_language.clone()
                },
                export_webvtt: self.export_webvtt,
            },
        })
    }

    /// The key of the checkpoint set of `wav`; built only from [`Self::key_inputs`].
    pub(crate) fn checkpoint_key(&self, wav: &Path) -> Result<String, String> {
        let inputs = self.key_inputs()?;
        crate::transcribe::build_chunk_checkpoint_key(
            wav,
            inputs.mode,
            &inputs.provider_scope,
            &inputs.model,
            inputs.language.as_deref(),
            inputs.export_webvtt,
        )
    }

    /// `None` for the HTTP engine.
    pub(crate) fn whisper_launch(&self, models_dir: &Path) -> Option<WhisperLaunch> {
        let EnginePlan::Local {
            model,
            tdrz,
            vad_model,
        } = &self.engine
        else {
            return None;
        };
        let language = if *tdrz {
            "en".to_string()
        } else {
            self.trimmed_language().unwrap_or_else(|| "auto".to_string())
        };
        Some(WhisperLaunch {
            model,
            model_path: models_dir.join(model.file_name),
            language,
            tdrz: *tdrz,
            vad_model: vad_model.clone(),
            export_webvtt: self.export_webvtt,
            shadow_timings: self.shadow_timings(),
        })
    }

    /// `None` for the local engine.
    pub(crate) fn http_launch(&self) -> Option<HttpLaunch> {
        let EnginePlan::Http { base_url, model } = &self.engine else {
            return None;
        };
        Some(HttpLaunch {
            times_refused: TimesRefused::default(),
            base_url: base_url.clone(),
            model: model.clone(),
            language: self.trimmed_language(),
            export_webvtt: self.export_webvtt,
            shadow_timings: self.shadow_timings(),
        })
    }

    /// The provenance block of `.info.json`, from the plan and the runs that
    /// were really made.
    pub(crate) fn provenance(&self, runs: &[AsrDecodeRun]) -> AsrProvenance {
        let (mode, model, language) = match &self.engine {
            EnginePlan::Local { model, tdrz, .. } => (
                "localWhisper".to_string(),
                model.id.to_string(),
                if *tdrz {
                    Some("en".to_string())
                } else {
                    self.trimmed_language()
                },
            ),
            EnginePlan::Http { model, .. } => {
                ("httpApi".to_string(), model.clone(), self.trimmed_language())
            }
        };
        // The fields below describe the decode of the track. A clip of one span
        // is decoded differently on purpose; it is listed in `decode_runs`.
        let selected: Vec<_> = runs
            .iter()
            .filter(|run| run.selected && !run.isolated_clip)
            .collect();
        let first = selected.first().copied();
        let temperature = first.and_then(|first| {
            selected
                .iter()
                .all(|run| run.temperature == first.temperature)
                .then_some(first.temperature)
        });
        let vad_enabled = first.and_then(|first| {
            selected
                .iter()
                .all(|run| run.vad_enabled == first.vad_enabled)
                .then_some(first.vad_enabled)
        });
        let vad_model = first.and_then(|first| {
            selected
                .iter()
                .all(|run| run.vad_model == first.vad_model)
                .then(|| first.vad_model.clone())
                .flatten()
        });
        let vad_min_speech_ms = first.and_then(|first| {
            selected
                .iter()
                .all(|run| run.vad_min_speech_ms == first.vad_min_speech_ms)
                .then_some(first.vad_min_speech_ms)
                .flatten()
        });
        let condition_on_previous_text = first.and_then(|first| {
            selected
                .iter()
                .all(|run| run.condition_on_previous_text == first.condition_on_previous_text)
                .then_some(first.condition_on_previous_text)
        });
        let suppress_nst = first.and_then(|first| {
            selected
                .iter()
                .all(|run| run.suppress_nst == first.suppress_nst)
                .then_some(first.suppress_nst)
        });
        AsrProvenance {
            audio_shortfall: None,
            mode,
            model,
            language,
            temperature,
            condition_on_previous_text,
            suppress_nst,
            vad_enabled,
            vad_model,
            vad_min_speech_ms,
            seed: None,
            export_webvtt: self.export_webvtt,
            decode_runs: runs.to_vec(),
        }
    }
}

/// The model a local decode uses: `small.en-tdrz` when speaker labels run.
fn local_whisper_model(
    settings: &AppSettings,
    label_speakers: bool,
) -> Result<&'static WhisperModelCatalogEntry, String> {
    if label_speakers {
        whisper_catalog::catalog_entry("small.en-tdrz")
            .ok_or_else(|| "Speaker labels require catalog model 'small.en-tdrz'".to_string())
    } else {
        whisper_catalog::catalog_entry(&settings.whisper_model).ok_or_else(|| {
            format!(
                "Unknown whisper model '{}' (pick a model in Settings)",
                settings.whisper_model
            )
        })
    }
}

#[cfg(test)]
#[path = "decode_plan_tests.rs"]
mod decode_plan_tests;
