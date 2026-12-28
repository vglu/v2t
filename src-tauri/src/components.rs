//! Component manager (card 111, ADR 0004): versions of the external tools, stored side by side,
//! switched atomically, rolled back. One module, small interface; see the ADR.
//!
//! Everything that touches the disk heavily (unpacking, rename, remove, pointer write, prune)
//! runs in `spawn_blocking`; the async methods only wait for it.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

const MANIFEST_STR: &str = include_str!("../components.manifest.json");
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);
/// A zip that unpacks to more than this is refused (zip bomb).
const MAX_UNPACKED: u64 = 4 * 1024 * 1024 * 1024;
/// Format of `pointer.json`; any other value reads as a damaged pointer.
const POINTER_FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComponentError {
    Unknown(String),
    Busy(String),
    Cancelled,
    Checksum { expected: String, got: String },
    TooLarge,
    Network(String),
    UnsafeArchive(String),
    MissingFile(String),
    ProbeFailed(String),
    NoPrevious,
    /// It came with the installer: there is nothing of the person's to delete (card 156).
    NotRemovable(String),
    Incompatible { need: String, have: String },
    Manifest(String),
    Io(String),
    /// `pointer.json` of this component exists but cannot be read, parsed or is of an unknown format.
    PointerCorrupt(String),
    /// A same-version folder was set aside and could not be put back; it stays at `kept_at`.
    RestoreFailed { version: String, kept_at: String },
    /// Not enough room for the download and what it unpacks to (bytes, an estimate).
    NoSpace { needed: u64, free: u64 },
}

impl ComponentError {
    /// The stable name of the failure for the window (card 115): it never reads the English text.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unknown(_) | Self::Manifest(_) | Self::NotRemovable(_) => "unknown",
            Self::Busy(_) => "busy",
            Self::Cancelled => "cancelled",
            Self::Checksum { .. } | Self::TooLarge => "checksum",
            Self::Network(_) => "network",
            Self::UnsafeArchive(_) | Self::MissingFile(_) => "checksum",
            Self::ProbeFailed(_) => "probe_failed",
            Self::NoPrevious => "no_previous",
            Self::Incompatible { .. } => "incompatible",
            Self::Io(_) => "disk",
            Self::PointerCorrupt(_) | Self::RestoreFailed { .. } => "damaged",
            Self::NoSpace { .. } => "no_space",
        }
    }
}

impl std::fmt::Display for ComponentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unknown(n) => write!(f, "Unknown component: {n}"),
            Self::Busy(n) => write!(f, "{n} is in use by a running job; try again when it finishes"),
            Self::Cancelled => write!(f, "Cancelled; the previous version was left unchanged"),
            Self::Checksum { expected, got } => {
                write!(f, "SHA-256 mismatch (expected {expected}, got {got}); nothing was installed")
            }
            Self::TooLarge => write!(f, "The download is larger than the manifest allows; nothing was installed"),
            Self::Network(m) => write!(f, "Download failed: {m}"),
            Self::UnsafeArchive(m) => write!(f, "Unsafe archive ({m}); nothing was installed"),
            Self::MissingFile(m) => write!(f, "The archive lacks a file: {m}; nothing was installed"),
            Self::ProbeFailed(m) => write!(f, "The new version does not start ({m}); the previous one is kept"),
            Self::NoPrevious => write!(f, "There is no previous version to return to"),
            Self::NotRemovable(n) => write!(f, "{n} came with the program and cannot be deleted"),
            Self::Incompatible { need, have } => {
                write!(f, "Needs v2t {need} or newer (this is {have})")
            }
            Self::Manifest(m) => write!(f, "Bad components manifest: {m}"),
            Self::Io(m) => write!(f, "File error: {m}"),
            Self::PointerCorrupt(n) => {
                write!(f, "The version pointer of {n} is damaged; no version was removed")
            }
            Self::RestoreFailed { version, kept_at } => write!(
                f,
                "Version {version} could not be put back; its files are kept in {kept_at}"
            ),
            Self::NoSpace { needed, free } => {
                write!(f, "Not enough free space: {needed} bytes needed, {free} free")
            }
        }
    }
}

impl std::error::Error for ComponentError {}

fn io_err(what: &str, e: impl std::fmt::Display) -> ComponentError {
    ComponentError::Io(format!("{what}: {e}"))
}

fn not_cancelled(cancel: &CancellationToken) -> Result<(), ComponentError> {
    if cancel.is_cancelled() {
        Err(ComponentError::Cancelled)
    } else {
        Ok(())
    }
}

/// Run a blocking piece of work off the async threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, ComponentError> {
    tokio::task::spawn_blocking(f).await.map_err(|x| io_err("task", x))
}

// ---------- manifest ----------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveKind {
    #[default]
    Zip,
    /// The download is the one file itself (`files` has exactly that name).
    File,
    /// Only the files named in the manifest are taken out of it (card 156). The one folder a
    /// release archive sits in is not kept (`files` name what is below it): with it the path of
    /// the program passed the 260 characters Windows starts a process from.
    TarBz2,
}

/// A further download of a component, unpacked into the same version folder (card 156: a program
/// and its models come from separate releases).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub url: String,
    pub size: u64,
    pub sha256: String,
    #[serde(default)]
    pub archive: ArchiveKind,
    pub files: Vec<String>,
}

/// One download of an entry: its own, or one of its parts.
struct Download<'a> {
    url: &'a str,
    size: u64,
    sha256: &'a str,
    archive: ArchiveKind,
    files: &'a [String],
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentEntry {
    pub name: String,
    pub version: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
    #[serde(default)]
    pub archive: ArchiveKind,
    pub files: Vec<String>,
    pub entry: String,
    /// Arguments of the test run; they must make the tool exit by itself (never empty).
    #[serde(default)]
    pub probe_args: Vec<String>,
    #[serde(default)]
    pub min_app_version: Option<String>,
    /// The version of the copy that comes with the installer (not read from `--version`).
    #[serde(default)]
    pub bundled_version: Option<String>,
    /// Card 118: SPDX id (or short name) of the license, the license text in the repository
    /// (`licenses/…`), and where the sources of this version are. Shown on the "Licenses" screen.
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub license_file: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
    /// ADR 0006: the one platform this build is for (one of `PLATFORMS`); none = every platform.
    /// A name may appear once per platform.
    #[serde(default)]
    pub platform: Option<String>,
    /// `false`: not put into the Standard installer, downloaded on request (the Vulkan build).
    #[serde(default)]
    pub bundle: Option<bool>,
    #[serde(default)]
    pub parts: Vec<Part>,
}

impl ComponentEntry {
    /// The Standard installer carries it (`scripts/prepare-bundle.mjs` reads the same field).
    pub fn in_standard(&self) -> bool {
        self.bundle != Some(false)
    }

    fn downloads(&self) -> impl Iterator<Item = Download<'_>> {
        std::iter::once(Download {
            url: &self.url,
            size: self.size,
            sha256: &self.sha256,
            archive: self.archive,
            files: &self.files,
        })
        .chain(self.parts.iter().map(|p| Download {
            url: &p.url,
            size: p.size,
            sha256: &p.sha256,
            archive: p.archive,
            files: &p.files,
        }))
    }

    /// The files of the installed version, of every download.
    pub fn all_files(&self) -> impl Iterator<Item = &String> {
        self.files.iter().chain(self.parts.iter().flat_map(|p| p.files.iter()))
    }

    /// The bytes all downloads bring.
    pub fn total_size(&self) -> u64 {
        self.downloads().fold(0, |sum, d| sum.saturating_add(d.size))
    }

    fn runs_on(&self, platform: Option<&str>) -> bool {
        self.platform.is_none() || self.platform.as_deref() == platform
    }
}

/// The platforms an entry of the manifest may name.
pub const PLATFORMS: [&str; 3] = ["windows-x64", "macos-arm64", "macos-x64"];

/// The platform of this build of the app; `None` where the manifest has no builds of its own.
pub fn current_platform() -> Option<&'static str> {
    if cfg!(all(windows, target_arch = "x86_64")) {
        Some("windows-x64")
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("macos-arm64")
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        Some("macos-x64")
    } else {
        None
    }
}

#[derive(Debug, Clone, Deserialize)]
struct ManifestFile {
    schema_version: u32,
    components: Vec<ComponentEntry>,
}

#[derive(Debug, Clone)]
pub struct Manifest {
    pub components: Vec<ComponentEntry>,
}

fn bad(m: impl Into<String>) -> ComponentError {
    ComponentError::Manifest(m.into())
}

fn plain_token(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('.')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'))
}

/// A relative path made only of safe parts, or `None`: no `..`, no absolute or UNC path, no drive
/// or stream colon, no empty part, no Windows device names (`CON`, `COM1`, `COM¹`, `CONIN$` ...).
/// `\` is read as `/`.
fn safe_rel_path(raw: &str) -> Option<PathBuf> {
    const DEVICES: [&str; 6] = ["con", "prn", "aux", "nul", "conin$", "conout$"];
    let s = raw.replace('\\', "/");
    let s = s.strip_suffix('/').unwrap_or(&s);
    if s.is_empty() || s.starts_with('/') {
        return None;
    }
    let mut path = PathBuf::new();
    for part in s.split('/') {
        let stem = part.split('.').next().unwrap_or(part).trim_end().to_ascii_lowercase();
        // COM1..COM9, LPT1..LPT9 and the superscript forms COM¹ COM² COM³ LPT¹ LPT² LPT³.
        let numbered = {
            let mut cs = stem.chars();
            let prefix: String = cs.by_ref().take(3).collect();
            let last = cs.next();
            (prefix == "com" || prefix == "lpt")
                && cs.next().is_none()
                && last.is_some_and(|c| c.is_ascii_digit() || matches!(c, '\u{b9}' | '\u{b2}' | '\u{b3}'))
        };
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.ends_with(['.', ' '])
            || part.contains([':', '\0'])
            || DEVICES.contains(&stem.as_str())
            || numbered
        {
            return None;
        }
        path.push(part);
    }
    Some(path)
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Every rule except the URL scheme (the fetcher enforces that too).
fn validate_entry(e: &ComponentEntry) -> Result<(), ComponentError> {
    let n = &e.name;
    if !plain_token(n) {
        return Err(bad(format!("{n:?}: bad name")));
    }
    if !plain_token(&e.version) {
        return Err(bad(format!("{n}: bad version {:?}", e.version)));
    }
    if e.probe_args.is_empty() {
        return Err(bad(format!(
            "{n}: probe_args must not be empty (the test run needs arguments that make the tool exit)"
        )));
    }
    if e.files.is_empty() || !e.files.iter().any(|f| f == &e.entry) {
        return Err(bad(format!("{n}: `entry` must be one of `files`")));
    }
    if e.platform.as_deref().is_some_and(|p| !PLATFORMS.contains(&p)) {
        return Err(bad(format!("{n}: unknown platform {:?}", e.platform)));
    }
    for d in e.downloads() {
        if !is_sha256(d.sha256.trim()) {
            return Err(bad(format!("{n}: the SHA-256 is empty or not 64 hex characters")));
        }
        if d.url.trim().is_empty() || d.url.to_ascii_lowercase().contains("latest") {
            return Err(bad(format!("{n}: the URL must be a fixed one (no `latest`)")));
        }
        if d.size == 0 {
            return Err(bad(format!("{n}: size must be above zero")));
        }
        if d.files.is_empty() {
            return Err(bad(format!("{n}: a download without files")));
        }
        if d.archive == ArchiveKind::File && d.files.len() != 1 {
            return Err(bad(format!("{n}: a single file has exactly one name in `files`")));
        }
    }
    let mut seen = HashSet::new();
    for f in e.all_files() {
        if f.ends_with('/') || safe_rel_path(f).is_none() {
            return Err(bad(format!("{n}: unsafe file name {f:?}")));
        }
        if !seen.insert(f.to_ascii_lowercase()) {
            return Err(bad(format!("{n}: {f:?} is named twice")));
        }
    }
    Ok(())
}

impl Manifest {
    /// Parse and check every rule of the ADR. An empty checksum is an error here.
    pub fn parse(json: &str) -> Result<Manifest, ComponentError> {
        let f: ManifestFile = serde_json::from_str(json).map_err(|e| bad(e.to_string()))?;
        if f.schema_version != 1 {
            return Err(bad(format!("unsupported schema_version {}", f.schema_version)));
        }
        for e in &f.components {
            validate_entry(e)?;
            if e.downloads().any(|d| !d.url.starts_with("https://")) {
                return Err(bad(format!("{}: the URL must be https", e.name)));
            }
        }
        // A name once per platform (an entry for every platform counts on each of them).
        for p in PLATFORMS.iter().map(|p| Some(*p)).chain([None]) {
            let mut seen = HashSet::new();
            for e in f.components.iter().filter(|e| e.runs_on(p)) {
                if !seen.insert(e.name.clone()) {
                    return Err(bad(format!("{}: listed twice for {}", e.name, p.unwrap_or("every platform"))));
                }
            }
        }
        Ok(Manifest { components: f.components })
    }

    /// Only the entries `platform` runs: those for it and those for every platform.
    pub fn for_platform(&self, platform: Option<&str>) -> Manifest {
        Manifest { components: self.components.iter().filter(|e| e.runs_on(platform)).cloned().collect() }
    }

    /// The manifest of the app, from `components.manifest.json`, for the platform of this build.
    pub fn embedded() -> &'static Manifest {
        static M: OnceLock<Manifest> = OnceLock::new();
        M.get_or_init(|| {
            Manifest::parse(MANIFEST_STR)
                .expect("components.manifest.json is invalid")
                .for_platform(current_platform())
        })
    }

    pub fn get(&self, name: &str) -> Option<&ComponentEntry> {
        self.components.iter().find(|c| c.name == name)
    }
}

/// `a` against `b` as dotted numbers (`1.10` > `1.9`, `2026.03.17` < `2026.10.2`).
pub fn version_cmp(a: &str, b: &str) -> Ordering {
    let parts = |s: &str| -> Vec<u64> {
        s.split('.')
            .map(|p| {
                let digits: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
                digits.parse().unwrap_or(0)
            })
            .collect()
    };
    let (x, y) = (parts(a), parts(b));
    for i in 0..x.len().max(y.len()) {
        let o = x.get(i).unwrap_or(&0).cmp(y.get(i).unwrap_or(&0));
        if o != Ordering::Equal {
            return o;
        }
    }
    Ordering::Equal
}

// ---------- what the caller reports ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Manual,
    Downloaded,
    Bundled,
    Legacy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundled {
    pub version: String,
    pub path: PathBuf,
}

/// What the caller knows about a component outside the store (read from settings on the Rust side).
#[derive(Debug, Clone, Default)]
pub struct SourceHints {
    pub manual: Option<PathBuf>,
    pub bundled: Option<Bundled>,
    /// A file of the old `v2t/bin` loader (version unknown).
    pub legacy: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub path: PathBuf,
    pub version: Option<String>,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentStatus {
    pub name: String,
    /// Version in the store (from the manifest at install time).
    pub installed: Option<String>,
    pub previous: Option<String>,
    /// Version the manifest of this app offers.
    pub available: String,
    pub update_available: bool,
    pub compatible: bool,
    pub busy: bool,
    /// Which source `resolve` picks now, and its version. For a manual path only "manual" is said:
    /// the window is not told whether a file exists at the path from the settings.
    pub source: Option<Source>,
    pub active_version: Option<String>,
    /// Set when the store of this component is damaged (for example an unreadable pointer).
    pub error: Option<String>,
    /// Size of the download the manifest offers.
    pub size_bytes: u64,
    /// What the folder of this component takes on the disk (current and previous).
    pub disk_bytes: u64,
    /// The file `source` names; never for a manual path.
    pub path: Option<String>,
    /// The host the download comes from.
    pub source_host: String,
    /// The entry is a build for this platform (ADR 0006), not a Windows program offered everywhere.
    pub platform_build: bool,
    /// Not in the installer: added by the person, and may be removed again.
    pub optional: bool,
}

/// Bytes of the regular files under `dir`; links are not followed.
fn folder_bytes(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    rd.flatten()
        .map(|item| match item.metadata() {
            Ok(m) if m.is_dir() => folder_bytes(&item.path()),
            Ok(m) if m.is_file() => m.len(),
            _ => 0,
        })
        .sum()
}

// ---------- the file the pipeline runs (card 115) ----------

static STORE: OnceLock<PathBuf> = OnceLock::new();

/// Called once at app start with `<data folder>/components`.
pub fn set_store(store: PathBuf) {
    #[cfg(test)]
    if test_env::take_store(&store) {
        return;
    }
    let _ = STORE.set(store);
}

fn store_dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(env) = test_env::get() {
        return env.store;
    }
    STORE.get().cloned()
}

/// The manifest the pipeline resolves by.
fn manifest_in_use() -> Manifest {
    #[cfg(test)]
    if let Some(m) = test_env::get().and_then(|env| env.manifest) {
        return m;
    }
    Manifest::embedded().clone()
}

/// The folder of the program: where bundled files lie.
pub(crate) fn exe_dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(d) = test_env::get().and_then(|env| env.exe_dir) {
        return Some(d);
    }
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf))
}

/// Tests only: another store, manifest and program folder for the thread of the test. Without it
/// a test sees what the app sees.
#[cfg(test)]
pub(crate) mod test_env {
    use super::Manifest;
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    #[derive(Clone, Default)]
    pub struct Env {
        pub store: Option<PathBuf>,
        pub manifest: Option<Manifest>,
        pub exe_dir: Option<PathBuf>,
    }

    thread_local!(static ENV: RefCell<Option<Env>> = const { RefCell::new(None) });

    pub struct Guard;

    impl Drop for Guard {
        fn drop(&mut self) {
            ENV.with(|e| *e.borrow_mut() = None);
        }
    }

    pub fn enter(env: Env) -> Guard {
        ENV.with(|e| *e.borrow_mut() = Some(env));
        Guard
    }

    pub fn get() -> Option<Env> {
        ENV.with(|e| e.borrow().clone())
    }

    /// `set_store` inside a test goes here, not into the store of the process.
    pub fn take_store(store: &Path) -> bool {
        ENV.with(|e| match e.borrow_mut().as_mut() {
            Some(env) => {
                env.store = Some(store.to_path_buf());
                true
            }
            None => false,
        })
    }
}

/// Where a component may lie outside the store. The screen and the pipeline both ask here: the
/// file beside the program is `bundled` when the manifest names its version, else an old file of
/// unknown version, like those in `bin` beside the program or in the data folder.
pub(crate) fn hints_for(
    e: &ComponentEntry,
    manual: Option<PathBuf>,
    exe_dir: Option<&Path>,
    old_bin: Option<&Path>,
) -> SourceHints {
    let Some(file) = Path::new(&e.entry).file_name() else {
        return SourceHints { manual, ..Default::default() };
    };
    // Not in the installer: a file of that name beside the program belongs to another component
    // (whisper-cli.exe there is the processor build, never the Vulkan one).
    if !e.in_standard() {
        return SourceHints { manual, ..Default::default() };
    }
    let beside = exe_dir.map(|d| d.join(file));
    let bundled = beside
        .clone()
        .zip(e.bundled_version.clone())
        .map(|(path, version)| Bundled { version, path });
    let legacy = [beside, exe_dir.map(|d| d.join("bin").join(file)), old_bin.map(|d| d.join(file))]
        .into_iter()
        .flatten()
        .find(|p| p.is_file());
    SourceHints { manual, bundled, legacy }
}

/// Manual path > the newer of downloaded and bundled (a tie goes to bundled) > an old file.
fn choose(
    store: Option<&Path>,
    e: &ComponentEntry,
    hints: SourceHints,
    ptr: Option<Pointer>,
) -> Option<Resolved> {
    if let Some(path) = hints.manual.filter(|p| p.is_file()) {
        return Some(Resolved { path, version: None, source: Source::Manual });
    }
    let downloaded = store.zip(ptr).and_then(|(store, p)| {
        let path = store.join(&e.name).join(&p.current).join(safe_rel_path(&e.entry)?);
        path.is_file().then_some(Resolved { path, version: Some(p.current), source: Source::Downloaded })
    });
    let bundled = hints.bundled.filter(|b| b.path.is_file()).map(|b| Resolved {
        path: b.path,
        version: Some(b.version),
        source: Source::Bundled,
    });
    match (downloaded, bundled) {
        (Some(d), Some(b)) => {
            let newer = version_cmp(d.version.as_deref().unwrap_or(""), b.version.as_deref().unwrap_or(""));
            Some(if newer == Ordering::Greater { d } else { b })
        }
        (Some(one), None) | (None, Some(one)) => Some(one),
        (None, None) => hints.legacy.filter(|p| p.is_file()).map(|path| Resolved {
            path,
            version: None,
            source: Source::Legacy,
        }),
    }
}

/// The file of `stem` (`yt-dlp`, `ffmpeg`, `ffprobe`, `deno`) when no manual path decides.
pub(crate) fn tool_in(
    store: Option<&Path>,
    manifest: &Manifest,
    stem: &str,
    exe_dir: Option<&Path>,
) -> Option<PathBuf> {
    let e = manifest.get(if stem == "ffprobe" { "ffmpeg" } else { stem })?;
    let ptr = store.and_then(|s| {
        let text = std::fs::read_to_string(s.join(&e.name).join("pointer.json")).ok()?;
        let p: Pointer = serde_json::from_str(&text).ok()?;
        (p.version == POINTER_FORMAT && plain_token(&p.current)).then_some(p)
    });
    // The old loader of 2.x wrote beside the store, into `bin`.
    let old_bin = store.and_then(Path::parent).map(|root| root.join("bin"));
    let hints = hints_for(e, None, exe_dir, old_bin.as_deref());
    let mut path = choose(store, e, hints, ptr)?.path;
    if stem == "ffprobe" {
        path.set_file_name(if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" });
    }
    path.is_file().then_some(path)
}

/// The folder of the stored version of a component that has no copy elsewhere, with its entry:
/// `None` until every file of the manifest is there (card 156).
pub(crate) fn installed_dir(name: &str) -> Option<(PathBuf, ComponentEntry)> {
    let manifest = manifest_in_use();
    let e = manifest.get(name)?;
    let pointer = store_dir()?.join(&e.name);
    let text = std::fs::read_to_string(pointer.join("pointer.json")).ok()?;
    let p: Pointer = serde_json::from_str(&text).ok()?;
    if p.version != POINTER_FORMAT || !plain_token(&p.current) {
        return None;
    }
    let dir = pointer.join(&p.current);
    let whole = e.all_files().all(|f| safe_rel_path(f).is_some_and(|rel| dir.join(rel).is_file()));
    whole.then(|| (dir, e.clone()))
}

pub fn pipeline_tool(stem: &str) -> Option<PathBuf> {
    tool_in(store_dir().as_deref(), &manifest_in_use(), stem, exe_dir().as_deref())
}

/// The component of the Vulkan build of whisper-cli (Windows, ADR 0006).
pub const WHISPER_VULKAN: &str = "whisper-cli-vulkan";

/// Which whisper-cli build of the component manager runs for this acceleration setting, when no
/// manual path decides. Vulkan and auto take the Vulkan build when it is installed (a failed run
/// is repeated on the processor, `whisper_accel.rs`); every setting falls back to the processor
/// build. CUDA builds are not in the manifest: they come with a path of one's own.
pub(crate) fn whisper_cli_in(
    store: Option<&Path>,
    manifest: &Manifest,
    acceleration: crate::settings::WhisperAcceleration,
    exe_dir: Option<&Path>,
) -> Option<PathBuf> {
    use crate::settings::WhisperAcceleration::{Auto, Vulkan};
    let gpu_first = matches!(acceleration, Auto | Vulkan);
    let order: &[&str] = if gpu_first { &[WHISPER_VULKAN, "whisper-cli"] } else { &["whisper-cli"] };
    order.iter().find_map(|name| tool_in(store, manifest, name, exe_dir))
}

pub fn pipeline_whisper_cli(acceleration: crate::settings::WhisperAcceleration) -> Option<PathBuf> {
    whisper_cli_in(store_dir().as_deref(), &manifest_in_use(), acceleration, exe_dir().as_deref())
}

/// The copy a job ran, seen from "would a download replace it?" (card 116).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UsedCopy {
    /// A download of the offered version takes its place.
    Replaceable,
    /// The file beside the program stays in use whatever is downloaded.
    Bundled,
    /// A path from the settings.
    Own,
}

/// `program` is the file that was run for `component`. Without a store or an entry of the
/// manifest there is nothing to tell apart.
pub(crate) fn copy_of(component: &str, program: &Path) -> UsedCopy {
    let (manifest, store) = (manifest_in_use(), store_dir());
    let (Some(e), Some(store)) = (manifest.get(component), store) else {
        return UsedCopy::Replaceable;
    };
    if program.starts_with(&store) {
        return UsedCopy::Replaceable;
    }
    let exe_dir = exe_dir();
    let stem = program.file_stem().and_then(|s| s.to_str()).unwrap_or(component);
    let stem = if stem.eq_ignore_ascii_case("ffprobe") { "ffprobe" } else { component };
    let beside_app = exe_dir.as_deref().is_some_and(|d| program.starts_with(d));
    // What the app picks without a path from the settings.
    if pipeline_tool(stem).as_deref() != Some(program) {
        return if beside_app { UsedCopy::Bundled } else { UsedCopy::Own };
    }
    // A downloaded version wins over the bundled one only when it is newer, and over an old file
    // of unknown version always.
    let beside = exe_dir.as_deref().is_some_and(|d| program.parent() == Some(d));
    match &e.bundled_version {
        Some(v) if beside && version_cmp(&e.version, v) != Ordering::Greater => UsedCopy::Bundled,
        _ => UsedCopy::Replaceable,
    }
}

/// What yt-dlp is told about JavaScript runtimes: the setting, or else the Deno the app has.
pub fn js_runtimes_arg(setting: Option<&str>) -> Option<String> {
    setting
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| pipeline_tool("deno").map(|p| format!("deno:{}", p.display())))
}

/// Points of `update` where a test may step in (a test-only seam, see `with_checkpoint`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Downloaded,
    Unpacked,
    Placed,
    Probed,
    /// Right before a set-aside folder is put back after a failure.
    Restoring,
}

type Hook = Option<Arc<dyn Fn(Stage) + Send + Sync>>;

// ---------- one cancel token per operation ----------

#[derive(Default)]
struct OpsState {
    next_id: u64,
    running: HashMap<String, (u64, CancellationToken)>,
}

/// Cancel tokens of the running operations, one per operation (not one for the whole app). The
/// window only names a component; the token is found here.
#[derive(Clone, Default)]
pub struct Operations(Arc<Mutex<OpsState>>);

/// A running operation over one or more components; it is removed when dropped.
pub struct Operation {
    ops: Operations,
    id: u64,
    names: Vec<String>,
    token: CancellationToken,
}

impl Operation {
    pub fn token(&self) -> &CancellationToken {
        &self.token
    }
}

impl Drop for Operation {
    fn drop(&mut self) {
        let mut st = self.ops.0.lock().unwrap_or_else(|e| e.into_inner());
        for n in &self.names {
            if st.running.get(n).is_some_and(|(id, _)| *id == self.id) {
                st.running.remove(n);
            }
        }
    }
}

impl Operations {
    /// One operation over `names` (a batch such as update-all names all its components); its token
    /// is a child of `parent` (the app), so leaving the app cancels it. A name that is already
    /// being operated on is `Busy`.
    pub fn begin(&self, parent: &CancellationToken, names: &[&str]) -> Result<Operation, ComponentError> {
        let mut st = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = names.iter().find(|n| st.running.contains_key(**n)) {
            return Err(ComponentError::Busy((*n).to_string()));
        }
        st.next_id += 1;
        let id = st.next_id;
        let token = parent.child_token();
        for n in names {
            st.running.insert((*n).to_string(), (id, token.clone()));
        }
        Ok(Operation {
            ops: self.clone(),
            id,
            names: names.iter().map(|n| (*n).to_string()).collect(),
            token,
        })
    }

    /// Cancel the operation that holds `name` (all of a batch); false when none does.
    pub fn cancel(&self, name: &str) -> bool {
        let st = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match st.running.get(name) {
            Some((_, token)) => {
                token.cancel();
                true
            }
            None => false,
        }
    }
}

// ---------- small file helpers (blocking) ----------

/// `rename`, tried up to three times with pauses of 100 and 200 ms (an antivirus or a reader may
/// hold the file for a moment).
pub(crate) fn rename_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut last = None;
    for attempt in 0..3u64 {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
        if attempt < 2 {
            std::thread::sleep(Duration::from_millis(100 * (attempt + 1)));
        }
    }
    Err(last.expect("three attempts were made"))
}

/// Mode of an unpacked file (unix): `in_files` = named in the manifest, `archive_mode` = from the
/// zip. The mode of the archive only counts for named files; everything else is plain 0o644.
// Applied on unix only (`apply_modes`); the test of it runs everywhere.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn final_mode(in_files: bool, is_entry: bool, archive_mode: Option<u32>) -> u32 {
    if is_entry {
        return 0o755;
    }
    if in_files && archive_mode.is_some_and(|m| m & 0o111 != 0) {
        0o755
    } else {
        0o644
    }
}

/// Remove the temp folders a crashed run left in `<store>/.tmp`. Folders are named
/// `dl-<pid>-<n>`; those of this process may belong to an update that runs right now and stay.
pub(crate) fn sweep_orphans_in(store: &Path) {
    let Ok(rd) = std::fs::read_dir(store.join(".tmp")) else { return };
    let mine = format!("dl-{}-", std::process::id());
    for item in rd.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        if name.starts_with("dl-") && !name.starts_with(&mine) && item.path().is_dir() {
            let _ = std::fs::remove_dir_all(item.path());
        }
    }
}

// ---------- seams ----------

/// The network seam.
#[async_trait::async_trait]
pub trait Fetch: Send + Sync {
    /// Write the body of `url` to `dest`; fail when it is longer than `max_bytes` or cut short.
    async fn download(
        &self,
        url: &str,
        dest: &Path,
        max_bytes: u64,
        cancel: &CancellationToken,
    ) -> Result<(), ComponentError>;

    /// Card 113: go on writing `url` into `dest` from byte `offset` (the bytes before it are
    /// already in `dest`). `max_bytes` limits the whole file, not the rest. A fetcher that cannot
    /// resume refuses; one whose server ignores the range starts again from the first byte.
    async fn download_from(
        &self,
        url: &str,
        dest: &Path,
        offset: u64,
        max_bytes: u64,
        cancel: &CancellationToken,
    ) -> Result<(), ComponentError> {
        if offset == 0 {
            self.download(url, dest, max_bytes, cancel).await
        } else {
            Err(ComponentError::Network("this fetcher cannot resume".to_string()))
        }
    }
}

/// The process seam: run `exe args` in `cwd` and report success; kill it (and what it started)
/// after `timeout`.
pub trait Launch: Send + Sync {
    fn probe(&self, exe: &Path, args: &[String], cwd: &Path, timeout: Duration) -> Result<(), String>;
}

/// https always; plain http only to loopback and only when `allow_loopback_http` (tests).
pub(crate) fn url_allowed(url: &reqwest::Url, allow_loopback_http: bool) -> bool {
    match url.scheme() {
        "https" => true,
        "http" => {
            allow_loopback_http && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
        }
        _ => false,
    }
}

/// The host of a download address, for the window to name.
pub(crate) fn url_host(url: &str) -> Option<String> {
    reqwest::Url::parse(url).ok()?.host_str().map(str::to_string)
}

/// Hosts a model download may be redirected to: Hugging Face and its CDN (`us.aws.cdn.hf.co`).
pub const MODEL_REDIRECT_HOSTS: &[&str] = &["huggingface.co", "hf.co"];

/// `host` is one of `hosts` or a subdomain of one (`a.hf.co` for `hf.co`; not `evilhf.co`).
pub fn host_allowed(host: &str, hosts: &[&str]) -> bool {
    let host = host.to_ascii_lowercase();
    hosts.iter().any(|h| host == *h || host.strip_suffix(h).is_some_and(|rest| rest.ends_with('.')))
}

pub struct HttpFetch {
    allow_loopback_http: bool,
    /// When set, a redirect may only go to these hosts (and their subdomains). `None` = any host
    /// the scheme rule allows (components, cards 111/112).
    redirect_hosts: Option<&'static [&'static str]>,
}

impl HttpFetch {
    /// The release fetcher: https only (a redirect to http is refused too).
    pub fn new() -> Self {
        Self { allow_loopback_http: false, redirect_hosts: None }
    }

    /// The model fetcher (card 113): https only, and redirects only to Hugging Face hosts.
    pub fn for_models() -> Self {
        Self::new().with_redirect_hosts(MODEL_REDIRECT_HOSTS)
    }

    pub fn with_redirect_hosts(mut self, hosts: &'static [&'static str]) -> Self {
        self.redirect_hosts = Some(hosts);
        self
    }

    /// Tests only: also plain http to 127.0.0.1 / localhost / [::1].
    #[cfg(test)]
    pub fn for_tests() -> Self {
        Self { allow_loopback_http: true, redirect_hosts: None }
    }
}

impl Default for HttpFetch {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl Fetch for HttpFetch {
    async fn download(
        &self,
        url: &str,
        dest: &Path,
        max_bytes: u64,
        cancel: &CancellationToken,
    ) -> Result<(), ComponentError> {
        self.get(url, dest, 0, max_bytes, cancel).await
    }

    async fn download_from(
        &self,
        url: &str,
        dest: &Path,
        offset: u64,
        max_bytes: u64,
        cancel: &CancellationToken,
    ) -> Result<(), ComponentError> {
        self.get(url, dest, offset, max_bytes, cancel).await
    }
}

impl HttpFetch {
    /// `offset > 0` asks for `Range: bytes=offset-` and appends a 206 body; a 200 body (server
    /// ignores the range) replaces the file. Bytes already received stay when the connection breaks.
    async fn get(
        &self,
        url: &str,
        dest: &Path,
        offset: u64,
        max_bytes: u64,
        cancel: &CancellationToken,
    ) -> Result<(), ComponentError> {
        use futures_util::StreamExt;
        use tokio::io::AsyncWriteExt;

        let net = |m: String| ComponentError::Network(m);
        let parsed = reqwest::Url::parse(url).map_err(|e| net(format!("bad URL: {e}")))?;
        let allow = self.allow_loopback_http;
        let hosts = self.redirect_hosts;
        if !url_allowed(&parsed, allow) {
            return Err(net("only https links are allowed".to_string()));
        }
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .timeout(Duration::from_secs(7200))
            .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                let host_ok = hosts.is_none_or(|h| attempt.url().host_str().is_some_and(|x| host_allowed(x, h)));
                if attempt.previous().len() >= 5 || !url_allowed(attempt.url(), allow) || !host_ok {
                    attempt.stop()
                } else {
                    attempt.follow()
                }
            }))
            .build()
            .map_err(|e| net(format!("HTTP client: {e}")))?;
        let mut request = client.get(parsed);
        if offset > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={offset}-"));
        }
        let resp = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(ComponentError::Cancelled),
            r = request.send() => r.map_err(|e| net(e.to_string()))?,
        };
        if !resp.status().is_success() {
            return Err(net(format!("HTTP {}", resp.status())));
        }
        // Bytes of the file that are already in `dest` and stay.
        let mut received: u64 = 0;
        let mut file = if offset > 0 && resp.status() == reqwest::StatusCode::PARTIAL_CONTENT {
            let starts_here = resp
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.starts_with(&format!("bytes {offset}-")));
            if !starts_here {
                return Err(net("the server answered another range".to_string()));
            }
            received = offset;
            tokio::fs::OpenOptions::new()
                .append(true)
                .open(dest)
                .await
                .map_err(|e| io_err("open", e))?
        } else {
            tokio::fs::File::create(dest).await.map_err(|e| io_err("create", e))?
        };
        if resp.content_length().is_some_and(|n| n.saturating_add(received) > max_bytes) {
            return Err(ComponentError::TooLarge);
        }
        let mut stream = resp.bytes_stream();
        loop {
            let item = tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    let _ = file.flush().await;
                    return Err(ComponentError::Cancelled);
                }
                i = stream.next() => i,
            };
            let Some(chunk) = item else { break };
            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    // What arrived stays on disk: a resume starts from its length.
                    let _ = file.flush().await;
                    return Err(net(format!("connection broke: {e}")));
                }
            };
            received += chunk.len() as u64;
            if received > max_bytes {
                return Err(ComponentError::TooLarge);
            }
            file.write_all(&chunk).await.map_err(|e| io_err("write", e))?;
        }
        file.flush().await.map_err(|e| io_err("write", e))?;
        file.sync_all().await.map_err(|e| io_err("sync", e))?;
        Ok(())
    }
}

#[derive(Clone)]
pub struct ProcessLaunch;

impl Launch for ProcessLaunch {
    fn probe(&self, exe: &Path, args: &[String], cwd: &Path, timeout: Duration) -> Result<(), String> {
        let mut cmd = std::process::Command::new(exe);
        cmd.args(args)
            .current_dir(cwd)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0); // so the whole group can be killed
        }
        let mut child = cmd.spawn().map_err(|e| format!("cannot start: {e}"))?;
        let pid = child.id();
        let started = std::time::Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(status)) => return Err(format!("exit status {status}")),
                Ok(None) if started.elapsed() >= timeout => {
                    // The whole tree, not only the first process: a tool may start helpers.
                    crate::process_kill::kill_process_tree(pid);
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("no answer in {} s", timeout.as_secs()));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

// ---------- busy ----------

#[derive(Default)]
struct BusyState {
    /// Running jobs that use the component.
    holders: HashMap<String, usize>,
    /// Components under update or rollback: nobody may take them meanwhile.
    exclusive: HashSet<String>,
}

/// Which components a running job holds, and which are being changed. Shared (Tauri state);
/// cloning shares the state.
///
/// Rule (ADR 0004): while an update or rollback runs, `hold` is refused; and an update or rollback
/// starts only when nobody holds. So a switch never happens under a running job.
#[derive(Clone, Default)]
pub struct BusyRegistry(Arc<Mutex<BusyState>>);

pub struct BusyGuard {
    registry: BusyRegistry,
    name: String,
    exclusive: bool,
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        let mut st = self.registry.0.lock().unwrap_or_else(|e| e.into_inner());
        if self.exclusive {
            st.exclusive.remove(&self.name);
        } else if let Some(n) = st.holders.get_mut(&self.name) {
            *n -= 1;
            if *n == 0 {
                st.holders.remove(&self.name);
            }
        }
    }
}

/// A re-check, made right before the pointer is written, that the exclusive hold is still alone.
#[derive(Clone)]
struct AloneCheck {
    registry: BusyRegistry,
    name: String,
}

impl AloneCheck {
    fn verify(&self) -> Result<(), ComponentError> {
        let st = self.registry.0.lock().unwrap_or_else(|e| e.into_inner());
        if st.exclusive.contains(&self.name) && !st.holders.contains_key(&self.name) {
            Ok(())
        } else {
            Err(ComponentError::Busy(self.name.clone()))
        }
    }
}

impl BusyGuard {
    fn alone_check(&self) -> AloneCheck {
        AloneCheck { registry: self.registry.clone(), name: self.name.clone() }
    }
}

impl BusyRegistry {
    /// A running job uses the component (any number of jobs may), unless it is being changed.
    pub fn hold(&self, name: &str) -> Result<BusyGuard, ComponentError> {
        let mut st = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if st.exclusive.contains(name) {
            return Err(ComponentError::Busy(name.to_string()));
        }
        *st.holders.entry(name.to_string()).or_insert(0) += 1;
        Ok(BusyGuard { registry: self.clone(), name: name.to_string(), exclusive: false })
    }

    /// Tests only: a holder that slipped in despite the exclusive hold.
    #[cfg(test)]
    pub(crate) fn inject_holder_for_test(&self, name: &str) -> BusyGuard {
        let mut st = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *st.holders.entry(name.to_string()).or_insert(0) += 1;
        BusyGuard { registry: self.clone(), name: name.to_string(), exclusive: false }
    }

    /// For an update or rollback: only when nobody uses or changes the component.
    fn hold_exclusive(&self, name: &str) -> Result<BusyGuard, ComponentError> {
        let mut st = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if st.exclusive.contains(name) || st.holders.contains_key(name) {
            return Err(ComponentError::Busy(name.to_string()));
        }
        st.exclusive.insert(name.to_string());
        Ok(BusyGuard { registry: self.clone(), name: name.to_string(), exclusive: true })
    }

    fn is_busy(&self, name: &str) -> bool {
        let st = self.0.lock().unwrap_or_else(|e| e.into_inner());
        st.exclusive.contains(name) || st.holders.contains_key(name)
    }
}

// ---------- the store (blocking, shared) ----------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Pointer {
    /// Format of this file (`POINTER_FORMAT`).
    version: u32,
    current: String,
    previous: Option<String>,
}

pub type Hints = Box<dyn Fn(&str) -> SourceHints + Send + Sync>;

/// Everything that does not need the network or a process; cloned (as an `Arc`) into blocking tasks.
struct Core {
    root: PathBuf,
    manifest: Manifest,
    app_version: String,
    busy: BusyRegistry,
    hints: Hints,
}

impl Core {
    fn store(&self) -> PathBuf {
        self.root.join("components")
    }

    fn entry_of(&self, name: &str) -> Result<&ComponentEntry, ComponentError> {
        self.manifest.get(name).ok_or_else(|| ComponentError::Unknown(name.to_string()))
    }

    fn entry_path(e: &ComponentEntry) -> PathBuf {
        safe_rel_path(&e.entry).unwrap_or_else(|| PathBuf::from("invalid"))
    }

    fn ver_dir(&self, e: &ComponentEntry) -> PathBuf {
        self.store().join(&e.name).join(&e.version)
    }

    /// The pointer if it names versions that are really stored; `Ok(None)` when there is no pointer
    /// (nothing installed); an unreadable or unknown pointer is an error, never "nothing installed".
    fn read_pointer(&self, e: &ComponentEntry) -> Result<Option<Pointer>, ComponentError> {
        let dir = self.store().join(&e.name);
        let corrupt = || ComponentError::PointerCorrupt(e.name.clone());
        let text = match std::fs::read_to_string(dir.join("pointer.json")) {
            Ok(t) => t,
            Err(x) if x.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(corrupt()),
        };
        let mut p: Pointer = serde_json::from_str(&text).map_err(|_| corrupt())?;
        if p.version != POINTER_FORMAT || !plain_token(&p.current) {
            return Err(corrupt());
        }
        let stored = |v: &str| plain_token(v) && dir.join(v).is_dir();
        if !stored(&p.current) {
            return Ok(None);
        }
        if p.previous.as_deref().is_some_and(|v| !stored(v)) {
            p.previous = None;
        }
        Ok(Some(p))
    }

    /// Write to a temp file and rename over the pointer: either the old or the new, never half.
    fn write_pointer(&self, e: &ComponentEntry, current: &str, previous: Option<&str>) -> Result<(), ComponentError> {
        let dir = self.store().join(&e.name);
        let tmp = dir.join("pointer.json.tmp");
        let p = Pointer {
            version: POINTER_FORMAT,
            current: current.to_string(),
            previous: previous.map(str::to_string),
        };
        let text = serde_json::to_string(&p).map_err(|x| io_err("pointer", x))?;
        let mut f = std::fs::File::create(&tmp).map_err(|x| io_err("pointer", x))?;
        f.write_all(text.as_bytes()).map_err(|x| io_err("pointer", x))?;
        f.sync_all().map_err(|x| io_err("pointer", x))?;
        drop(f);
        rename_retry(&tmp, &dir.join("pointer.json")).map_err(|x| io_err("pointer", x))
    }

    fn prune(&self, e: &ComponentEntry, keep: &Pointer) {
        let dir = self.store().join(&e.name);
        let Ok(rd) = std::fs::read_dir(&dir) else { return };
        for item in rd.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            let kept = name == keep.current || Some(&name) == keep.previous.as_ref();
            if item.path().is_dir() && !kept {
                let _ = std::fs::remove_dir_all(item.path());
            }
        }
    }

    fn compatible(&self, e: &ComponentEntry) -> bool {
        e.min_app_version
            .as_deref()
            .is_none_or(|min| version_cmp(&self.app_version, min) != Ordering::Less)
    }

    fn is_current(&self, e: &ComponentEntry) -> bool {
        match self.read_pointer(e) {
            Ok(Some(p)) => {
                p.current == e.version
                    && self.store().join(&e.name).join(&p.current).join(Self::entry_path(e)).is_file()
            }
            _ => false,
        }
    }

    fn status_of(&self, e: &ComponentEntry) -> ComponentStatus {
        let (ptr, error) = match self.read_pointer(e) {
            Ok(p) => (p, None),
            Err(x) => (None, Some(x.to_string())),
        };
        let mut hints = (self.hints)(&e.name);
        let have = ptr
            .as_ref()
            .map(|p| p.current.clone())
            .into_iter()
            .chain(hints.bundled.as_ref().filter(|b| b.path.is_file()).map(|b| b.version.clone()))
            .max_by(|a, b| version_cmp(a, b));
        // A manual path is only reported as "set": whether a file is there is not told to the window.
        let manual_set = hints.manual.take().is_some();
        let resolved = self.resolve_from(e, hints, ptr.clone());
        ComponentStatus {
            name: e.name.clone(),
            installed: ptr.as_ref().map(|p| p.current.clone()),
            previous: ptr.and_then(|p| p.previous),
            available: e.version.clone(),
            update_available: have.is_none_or(|h| version_cmp(&e.version, &h) == Ordering::Greater),
            compatible: self.compatible(e),
            busy: self.busy.is_busy(&e.name),
            source: if manual_set { Some(Source::Manual) } else { resolved.as_ref().map(|r| r.source) },
            active_version: if manual_set { None } else { resolved.as_ref().and_then(|r| r.version.clone()) },
            error,
            size_bytes: e.total_size(),
            disk_bytes: folder_bytes(&self.store().join(&e.name)),
            path: resolved.filter(|_| !manual_set).map(|r| r.path.display().to_string()),
            source_host: url_host(&e.url).unwrap_or_default(),
            platform_build: e.platform.is_some(),
            optional: !e.in_standard(),
        }
    }

    fn resolve_from(&self, e: &ComponentEntry, hints: SourceHints, ptr: Option<Pointer>) -> Option<Resolved> {
        choose(Some(&self.store()), e, hints, ptr)
    }

    /// Sweep the temp folders of dead runs, then make a fresh one for this update. `None` when the
    /// version is already installed and intact, unless `again` asks for it anew.
    fn start_update(&self, e: &ComponentEntry, again: bool) -> Result<Option<PathBuf>, ComponentError> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        sweep_orphans_in(&self.store());
        if !again && self.is_current(e) {
            return Ok(None);
        }
        let tmp_root = self.store().join(".tmp");
        std::fs::create_dir_all(&tmp_root).map_err(|x| io_err("create", x))?;
        let n = COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
        let tmp = tmp_root.join(format!("dl-{}-{n}", std::process::id()));
        std::fs::create_dir(&tmp).map_err(|x| io_err("create", x))?;
        Ok(Some(tmp))
    }

    /// Move the unpacked folder to `components/<name>/<version>/`. A folder of the same version is
    /// first set aside as `.displaced-<version>` (inside the component folder, so no temp cleanup
    /// can drop it); its path is returned and `undo_place` puts it back.
    fn place(&self, e: &ComponentEntry, unpacked: &Path, hook: &Hook) -> Result<Option<PathBuf>, ComponentError> {
        let comp_dir = self.store().join(&e.name);
        std::fs::create_dir_all(&comp_dir).map_err(|x| io_err("create", x))?;
        let ver_dir = self.ver_dir(e);
        let displaced = comp_dir.join(format!(".displaced-{}", e.version));
        if displaced.exists() {
            // A crash once left it. Without the live folder it is the only copy: put it back.
            if ver_dir.exists() {
                return Err(ComponentError::Io(format!(
                    "a set-aside folder is left at {}; check it and remove it by hand",
                    displaced.display()
                )));
            }
            rename_retry(&displaced, &ver_dir).map_err(|x| io_err("move", x))?;
        }
        let had_old = ver_dir.exists();
        if had_old {
            rename_retry(&ver_dir, &displaced).map_err(|x| io_err("move", x))?;
        }
        let kept = had_old.then_some(displaced);
        if let Err(x) = rename_retry(unpacked, &ver_dir) {
            self.undo_place(e, kept, hook)?;
            return Err(io_err("move", x));
        }
        Ok(kept)
    }

    /// Remove the new version folder and put the set-aside one back. When that is impossible the
    /// set-aside folder stays where it is and the error says where.
    fn undo_place(&self, e: &ComponentEntry, displaced: Option<PathBuf>, hook: &Hook) -> Result<(), ComponentError> {
        let ver_dir = self.ver_dir(e);
        let _ = std::fs::remove_dir_all(&ver_dir);
        let Some(kept) = displaced else { return Ok(()) };
        if let Some(h) = hook {
            h(Stage::Restoring);
        }
        rename_retry(&kept, &ver_dir).map_err(|_| ComponentError::RestoreFailed {
            version: e.version.clone(),
            kept_at: kept.display().to_string(),
        })
    }

    /// Write the new pointer, then prune. A damaged old pointer is replaced, but nothing is pruned
    /// then: the folders cannot be accounted for.
    fn switch(&self, e: &ComponentEntry, alone: &AloneCheck) -> Result<(), ComponentError> {
        alone.verify()?;
        let old = self.read_pointer(e);
        let previous = match &old {
            Ok(Some(p)) if p.current == e.version => p.previous.clone(),
            Ok(Some(p)) => Some(p.current.clone()),
            _ => None,
        }
        .filter(|v| v != &e.version);
        self.write_pointer(e, &e.version, previous.as_deref())?;
        if old.is_ok() && alone.verify().is_ok() {
            let next = Pointer { version: POINTER_FORMAT, current: e.version.clone(), previous };
            self.prune(e, &next);
        }
        Ok(())
    }

    fn remove(&self, e: &ComponentEntry) -> Result<ComponentStatus, ComponentError> {
        let dir = self.store().join(&e.name);
        let gone = |x: std::io::Error| (x.kind() != std::io::ErrorKind::NotFound).then_some(x);
        if let Some(x) = std::fs::remove_file(dir.join("pointer.json")).err().and_then(gone) {
            return Err(io_err("remove", x));
        }
        if let Some(x) = std::fs::remove_dir_all(&dir).err().and_then(gone) {
            return Err(io_err("remove", x));
        }
        Ok(self.status_of(e))
    }

    fn rollback(&self, e: &ComponentEntry, alone: &AloneCheck) -> Result<ComponentStatus, ComponentError> {
        alone.verify()?;
        let p = self.read_pointer(e)?.ok_or(ComponentError::NoPrevious)?;
        let prev = p.previous.clone().ok_or(ComponentError::NoPrevious)?;
        let file = self.store().join(&e.name).join(&prev).join(Self::entry_path(e));
        if !file.is_file() {
            return Err(ComponentError::MissingFile(prev));
        }
        self.write_pointer(e, &prev, Some(&p.current))?;
        Ok(self.status_of(e))
    }
}

// ---------- the manager ----------

pub struct ComponentManager<F: Fetch, L: Launch> {
    core: Arc<Core>,
    fetch: F,
    launch: L,
    hook: Hook,
    space: Box<dyn crate::model_store::FreeSpace>,
}

impl<F: Fetch, L: Launch + Clone + 'static> ComponentManager<F, L> {
    /// `root` is the data folder; the store lives in `root/components`.
    pub fn new(
        root: PathBuf,
        manifest: Manifest,
        app_version: &str,
        fetch: F,
        launch: L,
        busy: BusyRegistry,
    ) -> Self {
        Self {
            core: Arc::new(Core {
                root,
                manifest,
                app_version: app_version.to_string(),
                busy,
                hints: Box::new(|_| SourceHints::default()),
            }),
            fetch,
            launch,
            hook: None,
            space: Box::new(crate::model_store::OsFreeSpace),
        }
    }

    /// Tests only: another answer about the free space.
    #[cfg(test)]
    pub fn with_free_space(mut self, space: Box<dyn crate::model_store::FreeSpace>) -> Self {
        self.space = space;
        self
    }

    pub fn with_hints(mut self, hints: Hints) -> Self {
        Arc::get_mut(&mut self.core).expect("hints are set before the manager is shared").hints = hints;
        self
    }

    /// Tests only: `f` runs at each `Stage` of `update`.
    #[cfg(test)]
    pub fn with_checkpoint(mut self, f: impl Fn(Stage) + Send + Sync + 'static) -> Self {
        self.hook = Some(Arc::new(f));
        self
    }

    fn checkpoint(&self, stage: Stage) {
        if let Some(h) = &self.hook {
            h(stage);
        }
    }

    pub async fn statuses(&self) -> Vec<ComponentStatus> {
        let core = self.core.clone();
        blocking(move || core.manifest.components.iter().map(|e| core.status_of(e)).collect())
            .await
            .unwrap_or_default()
    }

    /// The state of one component; a damaged pointer is an error.
    pub async fn check(&self, name: &str) -> Result<ComponentStatus, ComponentError> {
        let e = self.core.entry_of(name)?.clone();
        let core = self.core.clone();
        let status = blocking(move || core.status_of(&e)).await?;
        if status.error.is_some() {
            return Err(ComponentError::PointerCorrupt(name.to_string()));
        }
        Ok(status)
    }

    /// Remove the temp folders a crashed run left in `components/.tmp` (none of this process's).
    // The app start uses `sweep_orphans_in` (no settings needed); this is the same for a manager.
    #[allow(dead_code)]
    pub async fn sweep_orphans(&self) {
        let store = self.core.store();
        let _ = blocking(move || sweep_orphans_in(&store)).await;
    }

    /// The file to run: manual path > the newer of downloaded and bundled (a tie goes to bundled)
    /// > an old `v2t/bin` file. The version is the manifest's, never `--version`.
    ///
    /// Order for a job: **first `busy_guard`, then `resolve`**, and keep the guard until the job
    /// ends. Resolving first leaves a gap in which an update may switch the file away. This does
    /// a few `is_file` checks: call it from a blocking context.
    // Not used yet: the pipeline (cards 112/114) takes the file through it.
    #[allow(dead_code)]
    pub fn resolve(&self, name: &str) -> Option<Resolved> {
        let e = self.core.manifest.get(name)?;
        let hints = (self.core.hints)(name);
        let ptr = self.core.read_pointer(e).ok().flatten();
        self.core.resolve_from(e, hints, ptr)
    }

    /// A running job holds the component for as long as it keeps the guard; refused (`Busy`) while
    /// the component is being updated or rolled back. Take it before `resolve`.
    // Not used yet: the pipeline (cards 112/114) and the screen (115) take it.
    #[allow(dead_code)]
    pub fn busy_guard(&self, name: &str) -> Result<BusyGuard, ComponentError> {
        self.core.busy.hold(name)
    }

    /// Card 219: whoever downloads one component takes turns (REST jobs and the window), so the
    /// same thing is not downloaded twice and nobody is told "busy". Hold the guard over `update`.
    pub async fn turn(
        &self,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<tokio::sync::OwnedMutexGuard<()>, ComponentError> {
        type Locks = Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>;
        static LOCKS: std::sync::OnceLock<Locks> = std::sync::OnceLock::new();
        let lock = LOCKS
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(self.core.store().join(name))
            .or_default()
            .clone();
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(ComponentError::Cancelled),
            guard = lock.lock_owned() => Ok(guard),
        }
    }

    /// The entry of the manifest for this platform.
    pub fn entry(&self, name: &str) -> Option<&ComponentEntry> {
        self.core.manifest.get(name)
    }

    pub async fn update(
        &self,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<ComponentStatus, ComponentError> {
        self.install(name, cancel, false).await
    }

    /// Like `update`, but the offered version is downloaded even when its file is there: it does
    /// not start (card 116). The same checks and the same way back on a failure.
    pub async fn redownload(
        &self,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<ComponentStatus, ComponentError> {
        self.install(name, cancel, true).await
    }

    async fn install(
        &self,
        name: &str,
        cancel: &CancellationToken,
        again: bool,
    ) -> Result<ComponentStatus, ComponentError> {
        let e = self.core.entry_of(name)?.clone();
        validate_entry(&e)?;
        if !self.core.compatible(&e) {
            return Err(ComponentError::Incompatible {
                need: e.min_app_version.clone().unwrap_or_default(),
                have: self.core.app_version.clone(),
            });
        }
        let hold = self.core.busy.hold_exclusive(name)?;
        not_cancelled(cancel)?;

        let core = self.core.clone();
        let e2 = e.clone();
        let started = blocking(move || core.start_update(&e2, again)).await??;
        if let Some(tmp) = started {
            // Refused before a byte is asked for. An archive needs room for itself and for what
            // it unpacks to: three times its size is an estimate, not a measurement.
            let needed = e
                .downloads()
                .map(|d| d.size.saturating_mul(if d.archive == ArchiveKind::File { 1 } else { 3 }))
                .fold(crate::model_store::SPACE_MARGIN_BYTES, u64::saturating_add);
            if let Some(free) = self.space.free_bytes(&tmp).filter(|free| *free < needed) {
                let _ = blocking(move || std::fs::remove_dir_all(tmp)).await;
                return Err(ComponentError::NoSpace { needed, free });
            }
            let result = self.run_update(&e, &tmp, cancel, &hold).await;
            // Removed on every exit; a run that dies before this leaves `dl-*` for the next sweep.
            let _ = blocking(move || std::fs::remove_dir_all(tmp)).await;
            result?;
        }
        let core = self.core.clone();
        blocking(move || core.status_of(&e)).await
    }

    async fn run_update(
        &self,
        e: &ComponentEntry,
        tmp: &Path,
        cancel: &CancellationToken,
        hold: &BusyGuard,
    ) -> Result<(), ComponentError> {
        let mut payloads = Vec::new();
        for (index, download) in e.downloads().enumerate() {
            let payload = tmp.join(format!("payload-{index}"));
            self.fetch.download(download.url, &payload, download.size, cancel).await?;
            payloads.push(payload);
        }
        self.checkpoint(Stage::Downloaded);
        not_cancelled(cancel)?;

        // The checksums first; nothing is unpacked or run before all of them match.
        let unpacked = tmp.join("unpacked");
        {
            let (unpacked, e) = (unpacked.clone(), e.clone());
            blocking(move || verify_and_unpack(&payloads, &unpacked, &e)).await??;
        }
        self.checkpoint(Stage::Unpacked);
        not_cancelled(cancel)?;

        let (core, e2, hook) = (self.core.clone(), e.clone(), self.hook.clone());
        let displaced = blocking(move || core.place(&e2, &unpacked, &hook)).await??;

        match self.test_and_switch(e, hold, cancel).await {
            Ok(()) => Ok(()),
            Err(err) => {
                let (core, e2, hook) = (self.core.clone(), e.clone(), self.hook.clone());
                blocking(move || core.undo_place(&e2, displaced, &hook)).await??;
                Err(err)
            }
        }
    }

    async fn test_and_switch(
        &self,
        e: &ComponentEntry,
        hold: &BusyGuard,
        cancel: &CancellationToken,
    ) -> Result<(), ComponentError> {
        self.checkpoint(Stage::Placed);
        not_cancelled(cancel)?;
        let ver_dir = self.core.ver_dir(e);
        let exe = ver_dir.join(Core::entry_path(e));
        let (launch, args) = (self.launch.clone(), e.probe_args.clone());
        blocking(move || launch.probe(&exe, &args, &ver_dir, PROBE_TIMEOUT))
            .await?
            .map_err(ComponentError::ProbeFailed)?;
        self.checkpoint(Stage::Probed);
        not_cancelled(cancel)?;
        let (core, e2, alone) = (self.core.clone(), e.clone(), hold.alone_check());
        blocking(move || core.switch(&e2, &alone)).await?
    }

    /// One after another; a failure of one stops nothing. One token for the whole batch: cancelling
    /// it stops the running component and every one after it.
    pub async fn update_all(
        &self,
        cancel: &CancellationToken,
    ) -> Vec<(String, Result<ComponentStatus, ComponentError>)> {
        let names: Vec<String> = self.core.manifest.components.iter().map(|c| c.name.clone()).collect();
        let mut out = Vec::new();
        for name in names {
            let r = self.update(&name, cancel).await;
            out.push((name, r));
        }
        out
    }

    /// Deletes the stored versions (card 156). The pointer goes first: from then on nothing is
    /// installed, whatever of the files could not be deleted.
    pub async fn remove(&self, name: &str) -> Result<ComponentStatus, ComponentError> {
        let e = self.core.entry_of(name)?.clone();
        if e.in_standard() {
            return Err(ComponentError::NotRemovable(e.name));
        }
        let _hold = self.core.busy.hold_exclusive(name)?;
        let core = self.core.clone();
        blocking(move || core.remove(&e)).await?
    }

    /// Current and previous trade places; the replaced one stays stored as the previous.
    pub async fn rollback(&self, name: &str) -> Result<ComponentStatus, ComponentError> {
        let e = self.core.entry_of(name)?.clone();
        let hold = self.core.busy.hold_exclusive(name)?;
        let (core, alone) = (self.core.clone(), hold.alone_check());
        blocking(move || core.rollback(&e, &alone)).await?
    }
}

// ---------- checksum and unpacking (blocking) ----------

fn verify(payload: &Path, sha256: &str) -> Result<(), ComponentError> {
    let mut hasher = Sha256::new();
    let mut f = std::fs::File::open(payload).map_err(|x| io_err("open", x))?;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|x| io_err("read", x))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let got = hex::encode(hasher.finalize());
    let expected = sha256.trim().to_ascii_lowercase();
    if got != expected {
        return Err(ComponentError::Checksum { expected, got });
    }
    Ok(())
}

/// `payloads` are the downloads of `e`, in the order of `e.downloads()`.
fn verify_and_unpack(payloads: &[PathBuf], unpacked: &Path, e: &ComponentEntry) -> Result<(), ComponentError> {
    for (payload, download) in payloads.iter().zip(e.downloads()) {
        verify(payload, download.sha256)?;
    }
    std::fs::create_dir_all(unpacked).map_err(|x| io_err("create", x))?;
    let mut modes = HashMap::new();
    for (payload, download) in payloads.iter().zip(e.downloads()) {
        match download.archive {
            ArchiveKind::File => {
                let rel = safe_rel_path(&download.files[0]).ok_or_else(|| bad("unsafe file name"))?;
                let dest = unpacked.join(rel);
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent).map_err(|x| io_err("create", x))?;
                }
                std::fs::copy(payload, &dest).map_err(|x| io_err("copy", x))?;
            }
            ArchiveKind::Zip => modes.extend(unpack_zip(payload, unpacked)?),
            ArchiveKind::TarBz2 => modes.extend(unpack_tar_bz2(payload, unpacked, download.files)?),
        }
    }
    for name in e.all_files() {
        let rel = safe_rel_path(name).ok_or_else(|| bad("unsafe file name"))?;
        if !unpacked.join(rel).is_file() {
            return Err(ComponentError::MissingFile(name.clone()));
        }
    }
    apply_modes(unpacked, e, &modes)
}

/// Takes only the `wanted` files out of the archive: nothing else of it reaches the disk. A wanted
/// name that is not a plain file (a link) refuses the archive.
fn unpack_tar_bz2(
    archive: &Path,
    dest: &Path,
    wanted: &[String],
) -> Result<HashMap<PathBuf, Option<u32>>, ComponentError> {
    let broken = |x: std::io::Error| ComponentError::UnsafeArchive(format!("not a readable tar.bz2: {x}"));
    let mut left: HashSet<PathBuf> = wanted.iter().filter_map(|f| safe_rel_path(f)).collect();
    let file = std::fs::File::open(archive).map_err(|x| io_err("open", x))?;
    // The limit is on what the decompressor gives out, wanted or not.
    let mut tar = tar::Archive::new(bzip2::read::BzDecoder::new(file).take(MAX_UNPACKED));
    let mut modes = HashMap::new();
    // The one folder that is not kept; `None` inside: the files lie in no folder.
    let mut top: Option<Option<PathBuf>> = None;
    for entry in tar.entries().map_err(broken)? {
        let mut entry = entry.map_err(broken)?;
        let raw = entry.path().map_err(broken)?.to_string_lossy().into_owned();
        let Some(path) = safe_rel_path(&raw) else { continue };
        let below: PathBuf = path.components().skip(1).collect();
        let (folder, rel) = if below.as_os_str().is_empty() {
            (None, path)
        } else {
            (path.components().next().map(|c| PathBuf::from(c.as_os_str())), below)
        };
        if !left.contains(&rel) {
            continue;
        }
        if top.get_or_insert_with(|| folder.clone()) != &folder {
            return Err(ComponentError::UnsafeArchive(format!("files of two folders: {raw:?}")));
        }
        if !entry.header().entry_type().is_file() {
            return Err(ComponentError::UnsafeArchive(format!("not a plain file: {raw:?}")));
        }
        let target = dest.join(&rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|x| io_err("create", x))?;
        }
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|x| io_err("create", x))?;
        std::io::copy(&mut entry, &mut out).map_err(|x| io_err("unpack", x))?;
        modes.insert(rel.clone(), entry.header().mode().ok());
        left.remove(&rel);
        if left.is_empty() {
            break;
        }
    }
    Ok(modes)
}

/// Unpack and report the unix mode of each file (by relative path).
fn unpack_zip(zip_path: &Path, dest: &Path) -> Result<HashMap<PathBuf, Option<u32>>, ComponentError> {
    let unsafe_entry = |n: &str| ComponentError::UnsafeArchive(format!("path {n:?}"));
    let file = std::fs::File::open(zip_path).map_err(|x| io_err("open", x))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|x| ComponentError::UnsafeArchive(format!("not a readable zip: {x}")))?;
    // All names are judged before the first byte is written.
    let mut plan = Vec::new();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|x| ComponentError::UnsafeArchive(format!("entry {i}: {x}")))?;
        let raw = entry.name().to_string();
        let rel = safe_rel_path(&raw).ok_or_else(|| unsafe_entry(&raw))?;
        let mode = entry.unix_mode();
        if mode.is_some_and(|m| m & 0o170000 == 0o120000) {
            return Err(ComponentError::UnsafeArchive(format!("link {raw:?}")));
        }
        plan.push((i, rel, raw.ends_with('/') || raw.ends_with('\\'), mode));
    }
    let mut modes = HashMap::new();
    let mut budget = MAX_UNPACKED;
    for (i, rel, is_dir, mode) in plan {
        let target = dest.join(&rel);
        if is_dir {
            std::fs::create_dir_all(&target).map_err(|x| io_err("create", x))?;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|x| io_err("create", x))?;
        }
        let mut entry = archive.by_index(i).map_err(|x| io_err("zip", x))?;
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|x| io_err("create", x))?;
        let copied = std::io::copy(&mut (&mut entry).take(budget + 1), &mut out)
            .map_err(|x| io_err("unpack", x))?;
        if copied > budget {
            return Err(ComponentError::TooLarge);
        }
        budget -= copied;
        modes.insert(rel, mode);
    }
    Ok(modes)
}

/// Unix: files named in the manifest may be executable (the entry always is); all others 0o644.
#[cfg(unix)]
fn apply_modes(unpacked: &Path, e: &ComponentEntry, modes: &HashMap<PathBuf, Option<u32>>) -> Result<(), ComponentError> {
    use std::os::unix::fs::PermissionsExt;
    fn walk(dir: &Path, base: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for item in std::fs::read_dir(dir)? {
            let p = item?.path();
            if p.is_dir() {
                walk(&p, base, out)?;
            } else if let Ok(rel) = p.strip_prefix(base) {
                out.push(rel.to_path_buf());
            }
        }
        Ok(())
    }
    let named: HashSet<PathBuf> = e.all_files().filter_map(|f| safe_rel_path(f)).collect();
    let entry = safe_rel_path(&e.entry);
    let mut all = Vec::new();
    walk(unpacked, unpacked, &mut all).map_err(|x| io_err("walk", x))?;
    for rel in all {
        let mode = final_mode(
            named.contains(&rel),
            entry.as_ref() == Some(&rel),
            modes.get(&rel).copied().flatten(),
        );
        std::fs::set_permissions(unpacked.join(&rel), std::fs::Permissions::from_mode(mode))
            .map_err(|x| io_err("chmod", x))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn apply_modes(_: &Path, _: &ComponentEntry, _: &HashMap<PathBuf, Option<u32>>) -> Result<(), ComponentError> {
    Ok(())
}

#[cfg(test)]
#[path = "components_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "components_screen_tests.rs"]
mod screen_tests;

#[cfg(test)]
#[path = "components_bundle_tests.rs"]
mod bundle_tests;

#[cfg(test)]
#[path = "components_lite_tests.rs"]
mod lite_tests;

#[cfg(test)]
#[path = "components_portable_tests.rs"]
mod portable_tests;

#[cfg(test)]
#[path = "components_whisper_tests.rs"]
mod whisper_tests;
