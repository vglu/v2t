//! Output name law: which file a job writes, and when an existing result counts as done.
//!
//! The caller picks the policy. Window commands use [`NamePolicy::Protect`]; the REST API
//! uses [`NamePolicy::Legacy`], which keeps the template names and resume decisions it
//! has always had.
//!
//! Protect:
//! - The first candidate is the template name. It is kept when it is free or belongs to
//!   the same source, so without a collision nobody sees a new name.
//! - A name is taken when any file the job may write or delete there (`.txt`, the sibling
//!   `.vtt`, and `.srt` / `.info.json` when they will be written) exists and is not owned
//!   by this source. The next candidates are `<name> (2).txt`, `(3)`, …; they always end in
//!   `.txt`, so a template without `{ext}` and a title with a dot do not share siblings.
//! - A name is reserved under one process-wide lock, so two jobs never get the same name.
//! - "Same source" comes from the owner registry (a JSON file in the app data folder):
//!   normalized output path → source (URL or absolute local path) plus track number. If
//!   the registry cannot be read, every existing file counts as unknown: that is neither a
//!   job error nor a permission to write over it.
//! - Files without a record are never written over. For an ASR track, a complete old
//!   result without a record still counts as done (as before), unless its `.info.json`
//!   names another source. OCR and subtitles never take an unknown file as done.
//!
//! Legacy writes the owner records too, so the window can tell REST results apart.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde::{Deserialize, Serialize};

use crate::media_info;
use crate::timed_transcript::outputs_complete_for_resume;

/// File name of the owner registry inside the app data folder.
pub const REGISTRY_FILE_NAME: &str = "output-owners.json";

const MAX_CANDIDATES: u32 = 999;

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
    reserved: Reservations,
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

fn file_label(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

impl TranscriptPlan {
    /// Line for the job log when the template name was taken.
    pub fn journal_line(&self) -> Option<String> {
        let old = self.renamed_from.as_deref()?;
        Some(if self.skip {
            format!(
                "{} belongs to another file — using the finished {}",
                file_label(old),
                file_label(&self.names.txt)
            )
        } else {
            format!(
                "{} is taken by another file — saving as {}",
                file_label(old),
                file_label(&self.names.txt)
            )
        })
    }
}

impl MediaPlan {
    /// Line for the job log when the template name was taken.
    pub fn journal_line(&self) -> Option<String> {
        let old = self.renamed_from.as_deref()?;
        Some(format!(
            "{} is taken by another file — saving as {}",
            file_label(old),
            file_label(&self.path)
        ))
    }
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

fn strip_txt(name: &str) -> &str {
    name.strip_suffix(".txt").unwrap_or(name)
}

/// Candidate `k` (1 = template name; later ones always end in `.txt`).
fn transcript_candidate(req: &TranscriptRequest<'_>, k: u32) -> TranscriptNames {
    if k == 1 {
        return template_names(req);
    }
    let txt = req
        .out_dir
        .join(format!("{} ({k}).txt", strip_txt(req.file_name)));
    TranscriptNames {
        vtt: txt.with_extension("vtt"),
        srt: txt.with_extension("srt"),
        info: media_info::info_path_for_transcript(&txt),
        txt,
    }
}

/// Files that decide whether a name is taken.
fn checked_files<'n>(names: &'n TranscriptNames, req: &TranscriptRequest<'_>) -> Vec<&'n Path> {
    let mut files = vec![names.txt.as_path(), names.vtt.as_path()];
    if req.srt_file_name.is_some() {
        files.push(&names.srt);
    }
    if req.writes_info {
        files.push(&names.info);
    }
    files
}

/// Files the job writes or deletes, and therefore owns afterwards.
fn claimed_files<'n>(names: &'n TranscriptNames, req: &TranscriptRequest<'_>) -> Vec<&'n Path> {
    match req.purpose {
        // OCR writes only the text; a sibling `.vtt` is checked, never touched.
        TranscriptUse::Ocr => vec![names.txt.as_path()],
        TranscriptUse::Asr | TranscriptUse::Subtitles => checked_files(names, req),
    }
}

// ── Identity ────────────────────────────────────────────────────────────────

fn normalize_text(raw: &str) -> String {
    let mut s = raw.replace('\\', "/");
    if let Some(rest) = s.strip_prefix("//?/") {
        s = rest.to_string();
    }
    if cfg!(any(windows, target_os = "macos")) {
        s = s.to_lowercase();
    }
    s
}

/// Registry key of an output file: absolute, folder resolved, case-folded on
/// Windows and macOS.
fn path_key(path: &Path) -> String {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let resolved = match (abs.parent(), abs.file_name()) {
        (Some(parent), Some(name)) => parent
            .canonicalize()
            .map(|p| p.join(name))
            .unwrap_or_else(|_| abs.clone()),
        _ => abs.clone(),
    };
    normalize_text(&resolved.to_string_lossy())
}

fn is_url(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// URL as given (trimmed), or the absolute path of a local file.
fn source_identity(source: &str) -> String {
    let trimmed = source.trim();
    if is_url(trimmed) {
        return trimmed.to_string();
    }
    let abs = std::path::absolute(Path::new(trimmed)).unwrap_or_else(|_| PathBuf::from(trimmed));
    normalize_text(&abs.to_string_lossy())
}

fn source_key(source: &str, track: u32) -> String {
    format!("{}#track={track}", source_identity(source))
}

/// True when an `.info.json` exists and names another source or track.
fn info_names_other_source(info: &Path, source: &str, track: u32) -> bool {
    let Ok(raw) = fs::read_to_string(info) else {
        return false;
    };
    let Ok(doc) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return false;
    };
    let Some(recorded) = doc.get("source").and_then(|s| s.as_str()) else {
        return false;
    };
    if source_identity(recorded) != source_identity(source) {
        return true;
    }
    doc.get("track")
        .and_then(|t| t.as_u64())
        .is_some_and(|t| t != u64::from(track))
}

// ── Registry and reservations ──────────────────────────────────────────────

#[derive(Debug, Default, Serialize, Deserialize)]
struct RegistryFile {
    version: u32,
    owners: HashMap<String, String>,
}

enum Owners {
    Known(HashMap<String, String>),
    /// Missing path, unreadable file or damaged JSON: every file is unknown.
    Unreadable,
}

fn load_owners(file: Option<&Path>) -> Owners {
    let Some(file) = file else {
        return Owners::Unreadable;
    };
    match fs::read_to_string(file) {
        Ok(raw) => match serde_json::from_str::<RegistryFile>(&raw) {
            Ok(registry) => Owners::Known(registry.owners),
            Err(_) => Owners::Unreadable,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Owners::Known(HashMap::new()),
        Err(_) => Owners::Unreadable,
    }
}

/// Best effort: a registry problem never fails the job.
fn record_owners(file: Option<&Path>, entries: &[(String, String)]) {
    let Some(file) = file else {
        return;
    };
    let mut owners = match fs::read_to_string(file) {
        Ok(raw) => match serde_json::from_str::<RegistryFile>(&raw) {
            Ok(registry) => registry.owners,
            Err(_) => {
                // Keep the damaged file for inspection; start a new registry.
                let _ = fs::rename(file, file.with_extension("json.unreadable"));
                HashMap::new()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
        // Locked or not a file: leave it alone.
        Err(_) => return,
    };
    for (key, owner) in entries {
        owners.insert(key.clone(), owner.clone());
    }
    let Ok(raw) = serde_json::to_string(&RegistryFile { version: 1, owners }) else {
        return;
    };
    if let Some(parent) = file.parent() {
        if fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp = file.with_file_name(format!(
        ".{}.{}.{nonce}.tmp",
        file_label(file),
        std::process::id()
    ));
    if fs::write(&temp, raw).is_err() || fs::rename(&temp, file).is_err() {
        let _ = fs::remove_file(&temp);
    }
}

/// Names reserved by running jobs (path key → source key). The same lock also
/// serializes registry reads and writes. The app uses one process-wide set
/// ([`Reservations::process`]); tests use their own set to model a restart.
#[derive(Clone, Default)]
pub struct Reservations(Arc<Mutex<HashMap<String, String>>>);

impl std::fmt::Debug for Reservations {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Reservations")
    }
}

impl Reservations {
    /// A new, empty set (what a fresh process starts with).
    pub fn new() -> Self {
        Self::default()
    }

    /// The set shared by every job of this process.
    pub fn process() -> Self {
        static PROCESS: OnceLock<Reservations> = OnceLock::new();
        PROCESS.get_or_init(Reservations::new).clone()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, String>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holder {
    Free,
    Mine,
    Other,
    Unknown,
}

fn holder(path: &Path, me: &str, owners: &Owners, reserved: &HashMap<String, String>) -> Holder {
    let key = path_key(path);
    if reserved.get(&key).is_some_and(|owner| owner != me) {
        return Holder::Other;
    }
    if fs::symlink_metadata(path).is_err() {
        return Holder::Free;
    }
    match owners {
        Owners::Known(map) => match map.get(&key) {
            Some(owner) if owner == me => Holder::Mine,
            Some(_) => Holder::Other,
            None => Holder::Unknown,
        },
        Owners::Unreadable => Holder::Unknown,
    }
}

impl OutputLaw {
    pub fn new(policy: NamePolicy, registry_file: Option<PathBuf>) -> Self {
        Self::with_reservations(policy, registry_file, Reservations::process())
    }

    /// Law with its own reservation set (tests).
    pub fn with_reservations(
        policy: NamePolicy,
        registry_file: Option<PathBuf>,
        reserved: Reservations,
    ) -> Self {
        Self {
            policy,
            registry_file,
            reserved,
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

    fn claim(&self, reserved: &mut HashMap<String, String>, files: &[&Path], me: &str) {
        let entries: Vec<(String, String)> = files
            .iter()
            .map(|p| (path_key(p), me.to_string()))
            .collect();
        for (key, owner) in &entries {
            reserved.insert(key.clone(), owner.clone());
        }
        record_owners(self.registry_file.as_deref(), &entries);
    }

    /// Choose the transcript name and decide whether the track is already done.
    pub fn plan_transcript(&self, req: &TranscriptRequest<'_>) -> Result<TranscriptPlan, String> {
        let first = template_names(req);
        create_parent(&first.txt)?;
        let me = source_key(req.source, req.track);
        let mut reserved = self.reserved.lock();

        if self.policy == NamePolicy::Legacy {
            let skip = req.purpose == TranscriptUse::Asr
                && outputs_complete_for_resume(&first.txt, req.export_webvtt)?;
            if !skip {
                self.claim(&mut reserved, &claimed_files(&first, req), &me);
            }
            return Ok(TranscriptPlan {
                names: first,
                skip,
                renamed_from: None,
            });
        }

        let owners = load_owners(self.registry_file.as_deref());
        for k in 1..=MAX_CANDIDATES {
            let names = transcript_candidate(req, k);
            let holders: Vec<Holder> = checked_files(&names, req)
                .iter()
                .map(|p| holder(p, &me, &owners, &reserved))
                .collect();
            if holders.contains(&Holder::Other) {
                continue;
            }
            let renamed_from = (k > 1).then(|| first.txt.clone());
            let txt_holder = holders[0];
            if req.purpose != TranscriptUse::Ocr
                && txt_holder != Holder::Free
                && outputs_complete_for_resume(&names.txt, req.export_webvtt)?
            {
                let done = match req.purpose {
                    TranscriptUse::Asr => {
                        txt_holder == Holder::Mine
                            || (txt_holder == Holder::Unknown
                                && !info_names_other_source(&names.info, req.source, req.track))
                    }
                    TranscriptUse::Subtitles => txt_holder == Holder::Mine,
                    TranscriptUse::Ocr => false,
                };
                if done {
                    return Ok(TranscriptPlan {
                        names,
                        skip: true,
                        renamed_from,
                    });
                }
            }
            if holders.contains(&Holder::Unknown) {
                continue;
            }
            self.claim(&mut reserved, &claimed_files(&names, req), &me);
            return Ok(TranscriptPlan {
                names,
                skip: false,
                renamed_from,
            });
        }
        Err(format!(
            "No free output name next to {}",
            first.txt.display()
        ))
    }

    /// Choose the name of a saved audio or video file.
    pub fn plan_media(&self, req: &MediaRequest<'_>) -> Result<MediaPlan, String> {
        let first = req.out_dir.join(req.file_name);
        create_parent(&first)?;
        let me = source_key(req.source, req.track);
        let mut reserved = self.reserved.lock();

        if self.policy == NamePolicy::Legacy {
            self.claim(&mut reserved, &[first.as_path()], &me);
            return Ok(MediaPlan {
                path: first,
                file_name: req.file_name.to_string(),
                renamed_from: None,
            });
        }

        let owners = load_owners(self.registry_file.as_deref());
        for k in 1..=MAX_CANDIDATES {
            let file_name = if k == 1 {
                req.file_name.to_string()
            } else {
                format!("{} ({k}).{}", strip_txt(req.base_name), req.ext)
            };
            let path = req.out_dir.join(&file_name);
            match holder(&path, &me, &owners, &reserved) {
                Holder::Free | Holder::Mine => {
                    self.claim(&mut reserved, &[path.as_path()], &me);
                    return Ok(MediaPlan {
                        path,
                        file_name,
                        renamed_from: (k > 1).then(|| first.clone()),
                    });
                }
                Holder::Other | Holder::Unknown => {}
            }
        }
        Err(format!("No free output name next to {}", first.display()))
    }
}
