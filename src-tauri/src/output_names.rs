//! Output name law: which file a job writes, and when an existing result counts as done.
//!
//! The caller picks the policy. Window commands use [`NamePolicy::Protect`]; the REST API
//! uses [`NamePolicy::Legacy`], which keeps the template names and resume decisions it
//! has always had.

use std::fs;
use std::path::{Path, PathBuf};

use crate::media_info;
use crate::timed_transcript::outputs_complete_for_resume;

/// File name of the owner registry inside the app data folder.
pub const REGISTRY_FILE_NAME: &str = "output-owners.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamePolicy {
    /// Window: never write over a file of another source.
    Protect,
    /// REST: template name as is, resume as before.
    Legacy,
}

/// What kind of result is written on a transcript name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscriptUse {
    /// Speech recognition track (HTTP, whisper-cli, browser).
    Asr,
    /// Subtitle fast-path.
    Subtitles,
    /// Vision / OCR / document text.
    Ocr,
}

#[derive(Debug, Clone)]
pub struct OutputLaw {
    policy: NamePolicy,
    registry_file: Option<PathBuf>,
}

/// Every file a transcript job may write or delete on one name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptNames {
    pub txt: PathBuf,
    pub vtt: PathBuf,
    pub srt: PathBuf,
    pub info: PathBuf,
}

#[derive(Debug, Clone)]
pub struct TranscriptPlan {
    pub names: TranscriptNames,
    /// A complete result of this source is already there: write nothing.
    pub skip: bool,
    /// The template name that was taken, when another name was chosen.
    pub renamed_from: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct MediaPlan {
    pub path: PathBuf,
    /// `path` relative to the output folder.
    pub file_name: String,
    pub renamed_from: Option<PathBuf>,
}

pub struct TranscriptRequest<'a> {
    pub out_dir: &'a Path,
    /// Template name of the transcript (normally ends with `.txt`).
    pub file_name: &'a str,
    /// Template name of the `.srt` copy, when one will be written.
    pub srt_file_name: Option<&'a str>,
    pub source: &'a str,
    pub track: u32,
    pub purpose: TranscriptUse,
    pub export_webvtt: bool,
    /// The `.info.json` sidecar will be written.
    pub writes_info: bool,
}

pub struct MediaRequest<'a> {
    pub out_dir: &'a Path,
    /// Template name of the media file.
    pub file_name: &'a str,
    /// Template name of the transcript of the same track.
    pub base_name: &'a str,
    pub ext: &'a str,
    pub source: &'a str,
    pub track: u32,
}

fn create_parent(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create_dir_all: {e}"))?;
    }
    Ok(())
}

fn template_names(req: &TranscriptRequest<'_>) -> TranscriptNames {
    let txt = req.out_dir.join(req.file_name);
    let srt = match req.srt_file_name {
        Some(name) => req.out_dir.join(name),
        None => txt.with_extension("srt"),
    };
    TranscriptNames {
        vtt: txt.with_extension("vtt"),
        info: media_info::info_path_for_transcript(&txt),
        srt,
        txt,
    }
}

impl OutputLaw {
    pub fn new(policy: NamePolicy, registry_file: Option<PathBuf>) -> Self {
        Self {
            policy,
            registry_file,
        }
    }

    /// Law with the owner registry in the app data folder.
    pub fn for_app(app: &tauri::AppHandle, policy: NamePolicy) -> Self {
        use tauri::Manager;
        let registry_file = app
            .path()
            .app_data_dir()
            .ok()
            .map(|dir| dir.join(REGISTRY_FILE_NAME));
        Self::new(policy, registry_file)
    }

    pub fn policy(&self) -> NamePolicy {
        self.policy
    }

    pub fn registry_file(&self) -> Option<&Path> {
        self.registry_file.as_deref()
    }

    /// Choose the transcript name and decide whether the track is already done.
    pub fn plan_transcript(&self, req: &TranscriptRequest<'_>) -> Result<TranscriptPlan, String> {
        let names = template_names(req);
        create_parent(&names.txt)?;
        let skip = req.purpose == TranscriptUse::Asr
            && outputs_complete_for_resume(&names.txt, req.export_webvtt)?;
        Ok(TranscriptPlan {
            names,
            skip,
            renamed_from: None,
        })
    }

    /// Choose the name of a saved audio or video file.
    pub fn plan_media(&self, req: &MediaRequest<'_>) -> Result<MediaPlan, String> {
        Ok(MediaPlan {
            path: req.out_dir.join(req.file_name),
            file_name: req.file_name.to_string(),
            renamed_from: None,
        })
    }
}
