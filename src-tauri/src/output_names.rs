//! Output name law: which file a job writes, and when an existing result counts as done.
//!
//! One law for window commands and REST jobs: a file of another source is never
//! written over.
//!
//! - A finished result of this source is looked for first, under every candidate name
//!   (`<name>`, `<name> (2)`, … — also after free gaps). Found → "already done".
//! - Otherwise the first candidate whose files are free or belong to this source is
//!   taken. The first candidate is the template name, so without a collision nobody
//!   sees a new name.
//! - A name is taken when any file the job may write or delete there (`.txt`, the sibling
//!   `.vtt`, and `.srt` / `.info.json` when they will be written) exists and is not owned
//!   by this source, or is held by a running job of another source. The next candidates
//!   are `<name> (2).txt`, `(3)`, …; they always end in `.txt`, so a template without
//!   `{ext}` and a title with a dot do not share siblings.
//! - A planned name is held in memory (a [`Claim`]) until the job writes its files. Only
//!   then is the owner recorded on disk; a job that fails or stops releases the name and
//!   records nothing.
//! - "Same source" comes from the owner registry (a JSON file in the app data folder):
//!   normalized output path → hash of the source identity plus track number. The
//!   identity of a link drops tracking parameters, and a YouTube link is the video (and
//!   list) id. If the registry cannot be read, every existing file counts as unknown:
//!   that is neither a job error nor a permission to write over it.
//! - Files without a record are never written over. For an ASR track, a complete old
//!   result without a record still counts as done (as before), unless its `.info.json`
//!   names another source. OCR and subtitles never take an unknown file as done.
//! - A result made with another speech language is neither done nor written over: the
//!   new one takes the next name. The registry records the language asked for,
//!   automatic included; without that record the `.info.json` is read. Subtitles
//!   follow their own priority list, so the speech language does not hold them back.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde::{Deserialize, Serialize};

use crate::media_info;
use crate::record_store::Records;
use crate::timed_transcript::outputs_complete_for_resume_with_empty;

/// File name of the owner registry inside the app data folder.
pub const REGISTRY_FILE_NAME: &str = "output-owners.json";

/// Registry format: owners are hashes of the source identity. Adding an optional
/// field keeps the version: an older version drops every record.
const REGISTRY_VERSION: u32 = 2;

const MAX_CANDIDATES: u32 = 999;

/// How often a finished media file is planned again when its name was taken meanwhile.
const MAX_PUBLISH_ATTEMPTS: u32 = 3;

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
    registry_file: Option<PathBuf>,
    reserved: Reservations,
    /// The user asked to make a result again: nothing finished is reused, and no
    /// file of the earlier result is written over.
    redo: bool,
    /// Where a published window result keeps its record (card 145); REST has none.
    records: Option<Arc<Records>>,
}

/// Every file a transcript job may write or delete on one name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptNames {
    pub txt: PathBuf,
    pub vtt: PathBuf,
    pub srt: PathBuf,
    pub info: PathBuf,
}

#[derive(Debug)]
pub struct TranscriptPlan {
    pub names: TranscriptNames,
    /// A complete result of this source is already there: write nothing.
    pub skip: bool,
    /// The template name, when another name was chosen.
    pub renamed_from: Option<PathBuf>,
    /// The name of this source holds a text that was changed outside the app (ADR 0010):
    /// it is kept, and the new result took another name.
    pub kept_changed_text: bool,
    /// Held until the files are written; commit it then.
    pub claim: Claim,
}

/// How a finished media file may be moved onto its planned name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteMode {
    /// The name holds a file of this source: replace it.
    Replace,
    /// The name was free: never replace a file that appeared meanwhile.
    NoClobber,
}

#[derive(Debug)]
pub struct MediaPlan {
    pub path: PathBuf,
    pub renamed_from: Option<PathBuf>,
    pub write_mode: WriteMode,
    /// Held until the file is written; commit it then.
    pub claim: Claim,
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
    /// Speech language asked for; `None` is automatic. Not used for OCR.
    pub language: Option<&'a str>,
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

/// Journal line when a text file changed outside the app was not written over.
pub const CHANGED_OUTSIDE_LINE: &str =
    "The text file was changed outside the app, so the new result has a new name.";

fn file_label(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

impl TranscriptPlan {
    /// Line for the job log when the template name was not used.
    pub fn journal_line(&self) -> Option<String> {
        let old = self.renamed_from.as_deref()?;
        if self.kept_changed_text && !self.skip {
            return Some(CHANGED_OUTSIDE_LINE.to_string());
        }
        Some(if self.skip {
            format!(
                "Using the finished {} of this source (not {})",
                file_label(&self.names.txt),
                file_label(old)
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

fn candidate_txt(req: &TranscriptRequest<'_>, k: u32) -> PathBuf {
    if k == 1 {
        req.out_dir.join(req.file_name)
    } else {
        req.out_dir
            .join(format!("{} ({k}).txt", strip_txt(req.file_name)))
    }
}

/// Candidate `k` (1 = template name; later ones always end in `.txt`).
fn transcript_candidate(req: &TranscriptRequest<'_>, k: u32) -> TranscriptNames {
    if k == 1 {
        return template_names(req);
    }
    let txt = candidate_txt(req, k);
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

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn fold_case(name: &str) -> String {
    if cfg!(any(windows, target_os = "macos")) {
        name.to_lowercase()
    } else {
        name.to_string()
    }
}

/// Candidates whose transcript file exists (holes between them are fine).
fn existing_candidates(req: &TranscriptRequest<'_>) -> Vec<u32> {
    let first = candidate_txt(req, 1);
    let listed: Option<HashSet<String>> = first.parent().and_then(|dir| {
        fs::read_dir(dir).ok().map(|entries| {
            entries
                .flatten()
                .map(|e| fold_case(&e.file_name().to_string_lossy()))
                .collect()
        })
    });
    (1..=MAX_CANDIDATES)
        .filter(|&k| {
            let txt = candidate_txt(req, k);
            match (&listed, txt.file_name()) {
                (Some(names), Some(name)) => names.contains(&fold_case(&name.to_string_lossy())),
                _ => exists(&txt),
            }
        })
        .collect()
}

// ── Identity ────────────────────────────────────────────────────────────────

fn normalize_text(raw: &str) -> String {
    let mut s = raw.replace('\\', "/");
    if let Some(rest) = s.strip_prefix("//?/") {
        s = rest.to_string();
    }
    fold_case(&s)
}

/// Registry key of an output file: absolute, folder resolved, case-folded on
/// Windows and macOS.
pub(crate) fn path_key(path: &Path) -> String {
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

/// Query parameters that only say where a link was shared from. `si` and
/// `feature` mean that only on YouTube; elsewhere they may pick the content.
fn is_tracking_param(name: &str, youtube: bool) -> bool {
    let lower = name.to_ascii_lowercase();
    (youtube && matches!(lower.as_str(), "si" | "feature"))
        || lower == "fbclid"
        || lower.starts_with("utm_")
}

fn is_youtube_host(url: &reqwest::Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host
        .trim_start_matches("www.")
        .trim_start_matches("m.")
        .trim_start_matches("music.");
    matches!(host, "youtu.be" | "youtube.com" | "youtube-nocookie.com")
}

/// A fragment that is only a start time (`#t=5`, `#t=1m2s`): the same video.
fn is_time_fragment(fragment: &str) -> bool {
    fragment.strip_prefix("t=").is_some_and(|t| {
        !t.is_empty() && t.chars().all(|c| c.is_ascii_digit() || matches!(c, 'h' | 'm' | 's' | '.' | ':'))
    })
}

/// A YouTube link as its video and/or list id; `None` for other links and for
/// YouTube pages without such an id (channels, search, live stream of a channel).
fn youtube_identity(url: &reqwest::Url) -> Option<String> {
    if !is_youtube_host(url) {
        return None;
    }
    let host = url
        .host_str()?
        .trim_start_matches("www.")
        .trim_start_matches("m.")
        .trim_start_matches("music.");
    let short = host == "youtu.be";
    let param = |name: &str| {
        url.query_pairs()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
            .filter(|v| !v.is_empty())
    };
    let segments: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|seg| !seg.is_empty()).collect())
        .unwrap_or_default();
    let video = if short {
        match segments.as_slice() {
            [id] => Some((*id).to_string()),
            _ => None,
        }
    } else {
        match segments.as_slice() {
            ["watch"] => param("v"),
            // `embed/live_stream?channel=…` names a channel, not a video.
            ["embed", "live_stream"] => None,
            ["shorts", id] | ["embed", id] | ["live", id] | ["v", id] => Some((*id).to_string()),
            _ => None,
        }
    };
    let list = param("list");
    match (video, list) {
        (Some(v), Some(l)) => Some(format!("youtube:v={v}&list={l}")),
        (Some(v), None) => Some(format!("youtube:v={v}")),
        (None, Some(l)) if segments.as_slice() == ["playlist"] => Some(format!("youtube:list={l}")),
        _ => None,
    }
}

/// A link without tracking parameters; YouTube by video/list id. The fragment is
/// dropped on YouTube and when it is only a start time; elsewhere it may be a
/// route (`/#/video/1`) and is kept.
fn link_identity(raw: &str) -> String {
    let Ok(mut url) = reqwest::Url::parse(raw) else {
        return raw.to_string();
    };
    let youtube = is_youtube_host(&url);
    if youtube || url.fragment().is_some_and(|f| f.is_empty() || is_time_fragment(f)) {
        url.set_fragment(None);
    }
    if let Some(id) = youtube_identity(&url) {
        return id;
    }
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| !is_tracking_param(k, youtube))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if kept.is_empty() {
        url.set_query(None);
    } else {
        url.query_pairs_mut().clear().extend_pairs(kept);
    }
    url.to_string()
}

/// Normalized link, or the absolute path of a local file.
fn source_identity(source: &str) -> String {
    let trimmed = source.trim();
    if is_url(trimmed) {
        return link_identity(trimmed);
    }
    let abs = std::path::absolute(Path::new(trimmed)).unwrap_or_else(|_| PathBuf::from(trimmed));
    normalize_text(&abs.to_string_lossy())
}

/// Owner value in the registry: a hash, so links (which may carry tokens) are
/// never stored.
fn source_key(source: &str, track: u32) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(source_identity(source).as_bytes());
    hasher.update(format!("#track={track}").as_bytes());
    hex::encode(hasher.finalize())
}

/// Whether an `.info.json` names this source and track: `None` when there is no
/// readable sidecar with a source.
fn info_names_this_source(info: &Path, source: &str, track: u32) -> Option<bool> {
    let raw = fs::read_to_string(info).ok()?;
    let doc = serde_json::from_str::<serde_json::Value>(&raw).ok()?;
    let recorded = doc.get("source").and_then(|s| s.as_str())?;
    if source_identity(recorded) != source_identity(source) {
        return Some(false);
    }
    let other_track = doc
        .get("track")
        .and_then(|t| t.as_u64())
        .is_some_and(|t| t != u64::from(track));
    Some(!other_track)
}

const AUTOMATIC: &str = "auto";

/// Before the language of a subtitle result: the text follows the subtitle priority
/// list, not the speech language.
const SUBTITLES_MARK: &str = "subs:";

fn language_value(asked: Option<&str>) -> String {
    media_info::chosen_language(asked).unwrap_or_else(|| AUTOMATIC.to_string())
}

fn language_record(req: &TranscriptRequest<'_>) -> Option<String> {
    let value = language_value(req.language);
    match req.purpose {
        TranscriptUse::Asr => Some(value),
        TranscriptUse::Subtitles => Some(format!("{SUBTITLES_MARK}{value}")),
        TranscriptUse::Ocr => None,
    }
}

/// The recorded language of the first of `files` that is there and has one.
fn recorded_language<'o>(owners: &'o Owners, files: &[&Path]) -> Option<&'o str> {
    let Owners::Known(registry) = owners else {
        return None;
    };
    files
        .iter()
        .filter(|path| exists(path))
        .find_map(|path| registry.languages.get(&path_key(path)))
        .map(String::as_str)
}

/// Whether the result on `names` was made with another language than asked for.
fn in_another_language(
    names: &TranscriptNames,
    req: &TranscriptRequest<'_>,
    owners: &Owners,
) -> bool {
    if req.purpose == TranscriptUse::Ocr {
        return false;
    }
    match recorded_language(owners, &checked_files(names, req)) {
        Some(recorded) => match recorded.strip_prefix(SUBTITLES_MARK) {
            // A recognition: the registry is the last word.
            None => recorded != language_value(req.language),
            // Subtitles matter only to a recognition request.
            Some(asked_then) => {
                req.purpose == TranscriptUse::Asr
                    && (asked_then != language_value(req.language)
                        || sidecar_in_another_language(&names.info, req))
            }
        },
        None => sidecar_in_another_language(&names.info, req),
    }
}

/// The same question to the `.info.json`, for a result without a recorded language.
fn sidecar_in_another_language(info: &Path, req: &TranscriptRequest<'_>) -> bool {
    // A sidecar of another source says nothing about this result.
    if info_names_this_source(info, req.source, req.track) == Some(false) {
        return false;
    }
    let Some(doc) = fs::read_to_string(info)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
    else {
        return false;
    };
    let recognized = doc.get("asrProvenance").is_some() || doc.get("contentHash").is_some();
    (req.purpose == TranscriptUse::Asr || recognized)
        && media_info::made_in_another_language(&doc, req.language)
}

// ── Registry ────────────────────────────────────────────────────────────────

#[derive(Debug, Default, Serialize, Deserialize)]
struct RegistryFile {
    version: u32,
    owners: HashMap<String, String>,
    /// Path key → speech language asked for when the file was written: `auto` or a
    /// code, after [`SUBTITLES_MARK`] for subtitles. No entry: not recorded.
    #[serde(default)]
    languages: HashMap<String, String>,
}

enum Owners {
    Known(RegistryFile),
    /// Missing path, unreadable file or damaged JSON: every file is unknown.
    Unreadable,
}

fn load_owners(file: Option<&Path>) -> Owners {
    let Some(file) = file else {
        return Owners::Unreadable;
    };
    match fs::read_to_string(file) {
        Ok(raw) => match serde_json::from_str::<RegistryFile>(&raw) {
            // Older records (raw links) are not used: those files count as unknown.
            Ok(registry) if registry.version < REGISTRY_VERSION => {
                Owners::Known(RegistryFile::default())
            }
            Ok(registry) => Owners::Known(registry),
            Err(_) => Owners::Unreadable,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Owners::Known(RegistryFile::default())
        }
        Err(_) => Owners::Unreadable,
    }
}

/// Best effort: a registry problem never fails the job.
fn record_owners(file: Option<&Path>, entries: &[(String, String)], language: Option<&str>) {
    let Some(file) = file else {
        return;
    };
    if entries.is_empty() {
        return;
    }
    let mut registry = match fs::read_to_string(file) {
        Ok(raw) => match serde_json::from_str::<RegistryFile>(&raw) {
            // Drop older records: they hold raw links.
            Ok(registry) if registry.version < REGISTRY_VERSION => RegistryFile::default(),
            Ok(registry) => registry,
            Err(_) => {
                // Keep the damaged file for inspection; start a new registry.
                let _ = fs::rename(file, file.with_extension("json.unreadable"));
                RegistryFile::default()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => RegistryFile::default(),
        // Locked or not a file: leave it alone.
        Err(_) => return,
    };
    for (key, owner) in entries {
        registry.owners.insert(key.clone(), owner.clone());
        match language {
            Some(language) => registry.languages.insert(key.clone(), language.to_string()),
            None => registry.languages.remove(key),
        };
    }
    registry.version = REGISTRY_VERSION;
    let Ok(raw) = serde_json::to_string(&registry) else {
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

// ── Reservations and claims ─────────────────────────────────────────────────

/// Names held by running jobs: path key → (source key, number of holders). The
/// same lock also serializes registry reads and writes. The app uses one
/// process-wide set ([`Reservations::process`]); tests use their own set to model
/// a restart.
#[derive(Clone, Default)]
pub struct Reservations(Arc<Mutex<HashMap<String, (String, usize)>>>);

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

    fn lock(&self) -> MutexGuard<'_, HashMap<String, (String, usize)>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// A planned name held in memory by a running job. [`Claim::commit`] records the
/// owner of the files that were written and releases the name; dropping it (the
/// job failed or stopped) only releases the name.
#[derive(Debug)]
pub struct Claim {
    reserved: Option<Reservations>,
    registry_file: Option<PathBuf>,
    owner: String,
    /// Speech language to record with the files; `None` for OCR text and media.
    language: Option<String>,
    /// Every claimed file (path key, path).
    files: Vec<(String, PathBuf)>,
    /// Keys this claim counted in the reservation set.
    held: Vec<String>,
    /// The store whose records may name a claimed file.
    records: Option<Arc<Records>>,
}

impl Claim {
    /// Nothing held (a skipped track).
    pub fn none() -> Self {
        Self {
            reserved: None,
            registry_file: None,
            owner: String::new(),
            language: None,
            files: Vec::new(),
            held: Vec::new(),
            records: None,
        }
    }

    fn holds_transcript_pair(&self, txt: &Path) -> bool {
        self.held.contains(&path_key(txt))
            && self.held.contains(&path_key(&txt.with_extension("vtt")))
    }

    fn release(&self, map: &mut HashMap<String, (String, usize)>) {
        for key in &self.held {
            if let Some((owner, count)) = map.get_mut(key) {
                if *owner == self.owner {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        map.remove(key);
                    }
                }
            }
        }
    }

    /// The job wrote its files: record the owner of every claimed file that now
    /// exists, then release the name.
    pub fn commit(mut self) {
        let Some(reserved) = self.reserved.take() else {
            return;
        };
        // What the files hold now is not what an earlier record was made of; a
        // record of this job is saved after this.
        if let Some(records) = &self.records {
            let written: Vec<&Path> = self
                .files
                .iter()
                .map(|(_, path)| path.as_path())
                .filter(|path| exists(path))
                .collect();
            records.release(&written);
        }
        let mut map = reserved.lock();
        let entries: Vec<(String, String)> = self
            .files
            .iter()
            .filter(|(_, path)| exists(path))
            .map(|(key, _)| (key.clone(), self.owner.clone()))
            .collect();
        record_owners(
            self.registry_file.as_deref(),
            &entries,
            self.language.as_deref(),
        );
        self.release(&mut map);
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if let Some(reserved) = self.reserved.take() {
            let mut map = reserved.lock();
            self.release(&mut map);
        }
    }
}

/// Claims of BrowserWhisper jobs: planned on Acquire, written by the browser.
fn job_claims() -> MutexGuard<'static, HashMap<String, Vec<Claim>>> {
    static JOBS: OnceLock<Mutex<HashMap<String, Vec<Claim>>>> = OnceLock::new();
    JOBS.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Keep `claims` until the job writes its results or ends.
pub fn hold_for_job(job_id: &str, claims: Vec<Claim>) {
    // Keep an empty entry for a prepared job whose tracks all skip.
    let claims: Vec<Claim> = claims.into_iter().filter(|c| c.reserved.is_some()).collect();
    let replaced = job_claims().insert(job_id.to_string(), claims);
    drop(replaced);
}

fn claims_cover(claims: &[Claim], transcripts: &[&Path]) -> bool {
    claims.len() == transcripts.len()
        && claims
            .iter()
            .zip(transcripts)
            .all(|(claim, path)| claim.holds_transcript_pair(path))
}

pub fn has_job_claims(job_id: &str, transcripts: &[&Path]) -> bool {
    job_claims()
        .get(job_id)
        .is_some_and(|claims| claims_cover(claims, transcripts))
}

/// Transfer the reservations to the writer so slot cleanup cannot free them mid-write.
pub fn take_job_claims(job_id: &str, transcripts: &[&Path]) -> Option<Vec<Claim>> {
    let mut jobs = job_claims();
    if jobs
        .get(job_id)
        .is_some_and(|claims| claims_cover(claims, transcripts))
    {
        jobs.remove(job_id)
    } else {
        None
    }
}

/// The job ended: release whatever it still holds.
pub fn release_job_claims(job_id: &str) {
    let claims = job_claims().remove(job_id);
    drop(claims);
}

// ── Writing finished files ──────────────────────────────────────────────────

/// Short temp file name in `dir` that keeps `ext` (ffmpeg picks the format by it).
/// Its length does not depend on the title.
pub fn temp_path_in(dir: &Path, ext: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let name = if ext.is_empty() {
        format!(".v2t-{pid:x}-{seq:x}-{stamp:x}")
    } else {
        format!(".v2t-{pid:x}-{seq:x}-{stamp:x}.{ext}")
    };
    dir.join(name)
}

#[derive(Debug)]
pub enum PublishError {
    /// A file appeared under the planned name.
    Taken,
    Io(String),
}

/// Move a finished temp file onto `dest`. [`WriteMode::NoClobber`] never replaces
/// an existing file.
pub fn publish_file(temp: &Path, dest: &Path, mode: WriteMode) -> Result<(), PublishError> {
    let io = |e: std::io::Error| PublishError::Io(format!("save {}: {e}", dest.display()));
    match mode {
        WriteMode::Replace => fs::rename(temp, dest).map_err(io),
        WriteMode::NoClobber => match fs::hard_link(temp, dest) {
            Ok(()) => {
                let _ = fs::remove_file(temp);
                Ok(())
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(PublishError::Taken),
            Err(_) => {
                // No hard links on this volume (FAT / exFAT): check, then move.
                if exists(dest) {
                    return Err(PublishError::Taken);
                }
                fs::rename(temp, dest).map_err(io)
            }
        },
    }
}

/// Move `temp` onto the name `next_plan` gives; when a file appeared under that
/// name, plan again. The claim is committed after the move; `temp` is removed on
/// failure.
pub fn publish_planned(
    temp: &Path,
    mut next_plan: impl FnMut() -> Result<MediaPlan, String>,
) -> Result<PathBuf, String> {
    for _ in 0..MAX_PUBLISH_ATTEMPTS {
        let plan = match next_plan() {
            Ok(plan) => plan,
            Err(e) => {
                let _ = fs::remove_file(temp);
                return Err(e);
            }
        };
        match publish_file(temp, &plan.path, plan.write_mode) {
            Ok(()) => {
                plan.claim.commit();
                return Ok(plan.path);
            }
            Err(PublishError::Taken) => continue,
            Err(PublishError::Io(e)) => {
                let _ = fs::remove_file(temp);
                return Err(e);
            }
        }
    }
    let _ = fs::remove_file(temp);
    Err("The output name was taken several times while saving".to_string())
}

// ── The law ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holder {
    Free,
    Mine,
    Other,
    Unknown,
}

/// Owner of an existing file by the registry; `Free` when there is no file.
fn disk_holder(path: &Path, me: &str, owners: &Owners) -> Holder {
    if !exists(path) {
        return Holder::Free;
    }
    match owners {
        Owners::Known(registry) => match registry.owners.get(&path_key(path)) {
            Some(owner) if owner == me => Holder::Mine,
            Some(_) => Holder::Other,
            None => Holder::Unknown,
        },
        Owners::Unreadable => Holder::Unknown,
    }
}

/// A running job of another source holds this name.
fn held_by_another(path: &Path, me: &str, reserved: &HashMap<String, (String, usize)>) -> bool {
    reserved
        .get(&path_key(path))
        .is_some_and(|(owner, _)| owner != me)
}

/// Like [`disk_holder`], but a name held by a running job of another source is taken.
fn holder(
    path: &Path,
    me: &str,
    owners: &Owners,
    reserved: &HashMap<String, (String, usize)>,
) -> Holder {
    if held_by_another(path, me, reserved) {
        return Holder::Other;
    }
    disk_holder(path, me, owners)
}

impl OutputLaw {
    pub fn new(registry_file: Option<PathBuf>) -> Self {
        Self::with_reservations(registry_file, Reservations::process())
    }

    /// Law with its own reservation set (tests).
    pub fn with_reservations(registry_file: Option<PathBuf>, reserved: Reservations) -> Self {
        Self {
            registry_file,
            reserved,
            redo: false,
            records: None,
        }
    }

    pub(crate) fn recording(mut self, records: Option<Arc<Records>>) -> Self {
        self.records = records;
        self
    }

    pub(crate) fn records(&self) -> Option<&Records> {
        self.records.as_deref()
    }

    pub fn redoing(mut self, redo: bool) -> Self {
        self.redo = redo;
        self
    }

    /// Whether an export must leave this file alone: it is the owner registry, a
    /// file the registry names, or one a running job holds. A registry that
    /// cannot be read names every file.
    pub(crate) fn is_recorded(&self, path: &Path) -> bool {
        let key = path_key(path);
        let held = self.reserved.lock();
        if held.contains_key(&key) {
            return true;
        }
        if self.registry_file.as_deref().is_some_and(|file| path_key(file) == key) {
            return true;
        }
        match load_owners(self.registry_file.as_deref()) {
            Owners::Known(registry) => registry.owners.contains_key(&key),
            Owners::Unreadable => true,
        }
    }

    /// Law with the owner registry in the app data folder.
    pub fn for_app(app: &tauri::AppHandle) -> Self {
        use tauri::Manager;
        let registry_file = app
            .path()
            .app_data_dir()
            .ok()
            .map(|dir| dir.join(REGISTRY_FILE_NAME));
        Self::new(registry_file)
    }

    /// Hold `files` for `me` (in memory only).
    fn claim(
        &self,
        map: &mut HashMap<String, (String, usize)>,
        files: &[&Path],
        me: &str,
        language: Option<String>,
    ) -> Claim {
        let mut claimed: Vec<(String, PathBuf)> = Vec::new();
        let mut held = Vec::new();
        for path in files {
            let key = path_key(path);
            if claimed.iter().any(|(k, _)| *k == key) {
                continue;
            }
            let entry = map.entry(key.clone()).or_insert_with(|| (me.to_string(), 0));
            // Planning never picks a name of another source; its hold stays its own.
            if entry.0 == me {
                entry.1 += 1;
                held.push(key.clone());
            }
            claimed.push((key, path.to_path_buf()));
        }
        Claim {
            reserved: Some(self.reserved.clone()),
            registry_file: self.registry_file.clone(),
            owner: me.to_string(),
            language,
            files: claimed,
            held,
            records: self.records.clone(),
        }
    }

    /// A finished result of this source under any candidate name.
    fn find_finished(
        &self,
        req: &TranscriptRequest<'_>,
        me: &str,
        owners: &Owners,
        reserved: &HashMap<String, (String, usize)>,
    ) -> Result<Option<(u32, TranscriptNames)>, String> {
        if self.redo || req.purpose == TranscriptUse::Ocr {
            return Ok(None);
        }
        let found = existing_candidates(req);
        // Own records first, then (ASR only) old results without a record.
        for own_records in [true, false] {
            if !own_records && req.purpose != TranscriptUse::Asr {
                break;
            }
            for &k in &found {
                let names = transcript_candidate(req, k);
                let accepted = match disk_holder(&names.txt, me, owners) {
                    Holder::Mine => own_records,
                    // A running job records the owner only after it has written:
                    // its files are not an old result.
                    Holder::Unknown
                        if !own_records && !held_by_another(&names.txt, me, reserved) =>
                    {
                        let info = info_names_this_source(&names.info, req.source, req.track);
                        if k == 1 {
                            // As before the owner registry: done unless it names another source.
                            info != Some(false)
                        } else {
                            // Old versions never wrote "(k)" names: only a matching sidecar counts.
                            info == Some(true)
                        }
                    }
                    _ => false,
                };
                if !accepted || in_another_language(&names, req, owners) {
                    continue;
                }
                // Nothing is written on a skip, so only files on disk matter here.
                if checked_files(&names, req)
                    .iter()
                    .skip(1)
                    .any(|p| disk_holder(p, me, owners) == Holder::Other)
                {
                    continue;
                }
                if outputs_complete_for_resume_with_empty(
                    &names.txt,
                    req.export_webvtt,
                    own_records,
                )? {
                    return Ok(Some((k, names)));
                }
            }
        }
        Ok(None)
    }

    /// A finished result of the same source media (by hash), from any file, made with
    /// the language asked for.
    pub fn find_same_audio(
        &self,
        out_dir: &Path,
        source_hash: &str,
        export_webvtt: bool,
        language: Option<&str>,
    ) -> Result<Option<PathBuf>, String> {
        let owners = {
            let _reserved = self.reserved.lock();
            load_owners(self.registry_file.as_deref())
        };
        media_info::find_transcript_by_source_hash(
            out_dir,
            source_hash,
            export_webvtt,
            |txt, doc| match recorded_language(&owners, &[txt]) {
                Some(recorded) if !recorded.starts_with(SUBTITLES_MARK) => {
                    recorded != language_value(language)
                }
                _ => media_info::made_in_another_language(doc, language),
            },
        )
    }

    /// A finished result of this source, without planning a name.
    pub fn find_finished_transcript(
        &self,
        req: &TranscriptRequest<'_>,
    ) -> Result<Option<TranscriptNames>, String> {
        let me = source_key(req.source, req.track);
        let reserved = self.reserved.lock();
        let owners = load_owners(self.registry_file.as_deref());
        Ok(self
            .find_finished(req, &me, &owners, &reserved)?
            .map(|(_, names)| names))
    }

    /// Choose the transcript name and decide whether the track is already done.
    pub fn plan_transcript(&self, req: &TranscriptRequest<'_>) -> Result<TranscriptPlan, String> {
        let first = template_names(req);
        create_parent(&first.txt)?;
        let me = source_key(req.source, req.track);
        let mut reserved = self.reserved.lock();

        let owners = load_owners(self.registry_file.as_deref());
        if let Some((k, names)) = self.find_finished(req, &me, &owners, &reserved)? {
            return Ok(TranscriptPlan {
                names,
                skip: true,
                renamed_from: (k > 1).then(|| first.txt.clone()),
                kept_changed_text: false,
                claim: Claim::none(),
            });
        }
        let mut kept_changed_text = false;
        for k in 1..=MAX_CANDIDATES {
            let names = transcript_candidate(req, k);
            let taken = in_another_language(&names, req, &owners)
                || checked_files(&names, req).iter().any(|p| {
                    match holder(p, &me, &owners, &reserved) {
                        Holder::Other | Holder::Unknown => true,
                        // The earlier result may have been edited: keep it.
                        Holder::Mine => self.redo && p.exists(),
                        Holder::Free => false,
                    }
                });
            if taken {
                continue;
            }
            // Window only: a text of this source that was changed outside the app is
            // kept as it is, and the new result takes the next name.
            let changed = holder(&names.txt, &me, &owners, &reserved) == Holder::Mine
                && self
                    .records
                    .as_deref()
                    .is_some_and(|records| records.text_changed_outside(&names.txt));
            if changed {
                kept_changed_text = true;
                continue;
            }
            let claim = self.claim(
                &mut reserved,
                &claimed_files(&names, req),
                &me,
                language_record(req),
            );
            return Ok(TranscriptPlan {
                names,
                skip: false,
                renamed_from: (k > 1).then(|| first.txt.clone()),
                kept_changed_text,
                claim,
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

        let owners = load_owners(self.registry_file.as_deref());
        for k in 1..=MAX_CANDIDATES {
            let file_name = if k == 1 {
                req.file_name.to_string()
            } else {
                format!("{} ({k}).{}", strip_txt(req.base_name), req.ext)
            };
            let path = req.out_dir.join(&file_name);
            let write_mode = match holder(&path, &me, &owners, &reserved) {
                Holder::Free => WriteMode::NoClobber,
                Holder::Mine => WriteMode::Replace,
                Holder::Other | Holder::Unknown => continue,
            };
            let claim = self.claim(&mut reserved, &[path.as_path()], &me, None);
            return Ok(MediaPlan {
                path,
                renamed_from: (k > 1).then(|| first.clone()),
                write_mode,
                claim,
            });
        }
        Err(format!("No free output name next to {}", first.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(a: &str, b: &str) -> bool {
        source_identity(a) == source_identity(b)
    }

    /// Card 90: "make it again" writes a new file and never replaces the old one.
    #[test]
    fn redo_ignores_the_finished_result_and_takes_a_free_name() {
        let dir = tempfile::tempdir().unwrap();
        let law = OutputLaw::with_reservations(
            Some(dir.path().join("owners.json")),
            Reservations::new(),
        );
        let request = TranscriptRequest {
            out_dir: dir.path(),
            file_name: "talk.txt",
            srt_file_name: None,
            source: "https://example.com/talk",
            track: 1,
            purpose: TranscriptUse::Asr,
            export_webvtt: false,
            writes_info: false,
            language: None,
        };
        let first = law.plan_transcript(&request).unwrap();
        fs::write(&first.names.txt, "edited by the user").unwrap();
        first.claim.commit();
        assert!(law.plan_transcript(&request).unwrap().skip);

        let again = law.clone().redoing(true).plan_transcript(&request).unwrap();
        assert!(!again.skip);
        assert_eq!(again.names.txt, dir.path().join("talk (2).txt"));
        assert!(law
            .redoing(true)
            .find_finished_transcript(&request)
            .unwrap()
            .is_none());
    }

    #[test]
    fn youtube_links_of_one_video_are_one_source() {
        let id = "dQw4w9WgXcQ";
        for link in [
            format!("https://youtu.be/{id}?si=abc"),
            format!("https://www.youtube.com/watch?v={id}&feature=share"),
            format!("https://youtube.com/shorts/{id}"),
            format!("https://m.youtube.com/watch?v={id}&t=42s#frag"),
            format!("https://music.youtube.com/watch?v={id}"),
        ] {
            assert!(same(&link, &format!("https://www.youtube.com/watch?v={id}")), "{link}");
        }
        assert!(!same(
            &format!("https://youtu.be/{id}"),
            "https://youtu.be/dQw4w9WgXcq"
        ));
        assert!(!same(
            &format!("https://www.youtube.com/watch?v={id}"),
            &format!("https://www.youtube.com/watch?v={id}&list=PL1")
        ));
        assert!(!same(
            "https://www.youtube.com/playlist?list=PL1",
            "https://www.youtube.com/playlist?list=PL2"
        ));
        assert!(!same(
            "https://www.youtube.com/@channel/videos",
            "https://www.youtube.com/@other/videos"
        ));
    }

    #[test]
    fn other_links_lose_only_tracking_parameters_and_fragment() {
        assert!(same(
            "https://vimeo.com/123?utm_source=x&UTM_medium=y&fbclid=z#t=5",
            "https://vimeo.com/123"
        ));
        // `si` / `feature` are share markers only on YouTube.
        assert!(!same("https://vimeo.com/123?si=1", "https://vimeo.com/123"));
        assert!(!same(
            "https://example.com/v?id=7&feature=share",
            "https://example.com/v?id=7"
        ));
        // A route in the fragment picks the page; a start time does not.
        assert!(!same("https://example.com/#/video/1", "https://example.com/#/video/2"));
        assert!(same("https://example.com/v#t=1m2s", "https://example.com/v"));
        assert!(!same("https://example.com/v?id=7", "https://example.com/v?id=8"));
        assert!(!same("https://example.com/a", "https://example.com/b"));
        assert!(!same("https://example.com/v?t=1", "https://example.com/v"));
    }

    #[test]
    fn owner_is_a_hash_without_the_link() {
        let key = source_key("https://example.com/v?token=SECRET", 1);
        assert_eq!(key.len(), 64);
        assert!(!key.contains("SECRET") && !key.contains("example"));
        assert_ne!(key, source_key("https://example.com/v?token=SECRET", 2));
    }

    #[test]
    fn temp_name_is_short_and_keeps_the_extension() {
        let dir = Path::new("out");
        let a = temp_path_in(dir, "mp3");
        let b = temp_path_in(dir, "mp3");
        assert_ne!(a, b);
        assert_eq!(a.extension().unwrap(), "mp3");
        assert!(file_label(&a).len() < 40, "{}", file_label(&a));
    }
}
