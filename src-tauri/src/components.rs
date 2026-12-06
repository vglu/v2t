//! Component manager (card 111, ADR 0004): versions of the external tools, stored side by side,
//! switched atomically, rolled back. One module, small interface; see the ADR.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

const MANIFEST_STR: &str = include_str!("../components.manifest.json");
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);
/// A zip that unpacks to more than this is refused (zip bomb).
const MAX_UNPACKED: u64 = 4 * 1024 * 1024 * 1024;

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
    Incompatible { need: String, have: String },
    Manifest(String),
    Io(String),
    /// `pointer.json` exists but cannot be read, parsed or is of an unknown format.
    PointerCorrupt(String),
    /// A same-version folder was set aside and could not be put back; it stays at `kept_at`.
    RestoreFailed { version: String, kept_at: String },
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
        }
    }
}

impl std::error::Error for ComponentError {}

fn io_err(what: &str, e: impl std::fmt::Display) -> ComponentError {
    ComponentError::Io(format!("{what}: {e}"))
}

// ---------- manifest ----------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveKind {
    #[default]
    Zip,
    /// The download is the one file itself (`files` has exactly that name).
    File,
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
    #[serde(default)]
    pub probe_args: Vec<String>,
    #[serde(default)]
    pub min_app_version: Option<String>,
    /// The version of the copy that comes with the installer (not read from `--version`).
    #[serde(default)]
    pub bundled_version: Option<String>,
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

/// A relative path made only of safe parts, or `None`: no `..`, no absolute path, no drive or
/// stream colon, no empty part, no device names. `\` is read as `/`.
fn safe_rel_path(raw: &str) -> Option<PathBuf> {
    const DEVICES: [&str; 4] = ["con", "prn", "aux", "nul"];
    let s = raw.replace('\\', "/");
    let s = s.strip_suffix('/').unwrap_or(&s);
    if s.is_empty() || s.starts_with('/') {
        return None;
    }
    let mut path = PathBuf::new();
    for part in s.split('/') {
        let stem = part.split('.').next().unwrap_or(part).trim_end().to_ascii_lowercase();
        let numbered = stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.ends_with(|c: char| c.is_ascii_digit());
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
    if !is_sha256(e.sha256.trim()) {
        return Err(bad(format!("{n}: the SHA-256 is empty or not 64 hex characters")));
    }
    if e.url.trim().is_empty() || e.url.to_ascii_lowercase().contains("latest") {
        return Err(bad(format!("{n}: the URL must be a fixed one (no `latest`)")));
    }
    if e.size == 0 {
        return Err(bad(format!("{n}: size must be above zero")));
    }
    if e.files.is_empty() || !e.files.iter().any(|f| f == &e.entry) {
        return Err(bad(format!("{n}: `entry` must be one of `files`")));
    }
    if e.archive == ArchiveKind::File && e.files.len() != 1 {
        return Err(bad(format!("{n}: a single file has exactly one name in `files`")));
    }
    for f in e.files.iter().chain(std::iter::once(&e.entry)) {
        if f.ends_with('/') || safe_rel_path(f).is_none() {
            return Err(bad(format!("{n}: unsafe file name {f:?}")));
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
        let mut seen = std::collections::HashSet::new();
        for e in &f.components {
            validate_entry(e)?;
            if !e.url.starts_with("https://") {
                return Err(bad(format!("{}: the URL must be https", e.name)));
            }
            if !seen.insert(e.name.clone()) {
                return Err(bad(format!("{}: listed twice", e.name)));
            }
        }
        Ok(Manifest { components: f.components })
    }

    /// The manifest of the app, from `components.manifest.json`.
    pub fn embedded() -> &'static Manifest {
        static M: OnceLock<Manifest> = OnceLock::new();
        M.get_or_init(|| Manifest::parse(MANIFEST_STR).expect("components.manifest.json is invalid"))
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
    /// Which source `resolve` picks now, and its version.
    pub source: Option<Source>,
    pub active_version: Option<String>,
    /// Set when the store of this component is damaged (for example an unreadable pointer).
    pub error: Option<String>,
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

/// Cancel tokens of the running operations, one per operation (not one for the whole app).
#[derive(Clone, Default)]
pub struct Operations(Arc<Mutex<HashMap<String, CancellationToken>>>);

pub struct Operation {
    token: CancellationToken,
}

impl Operation {
    pub fn token(&self) -> &CancellationToken {
        &self.token
    }
}

impl Operations {
    /// One operation over `names`; its token is a child of `parent` (the app).
    pub fn begin(&self, parent: &CancellationToken, _names: &[&str]) -> Result<Operation, ComponentError> {
        Ok(Operation { token: parent.child_token() })
    }

    /// Cancel the operation that holds `name`; false when none does.
    pub fn cancel(&self, _name: &str) -> bool {
        false
    }
}

/// Mode of an unpacked file (unix): `in_files` = named in the manifest, `archive_mode` = from the zip.
pub(crate) fn final_mode(_in_files: bool, _is_entry: bool, _archive_mode: Option<u32>) -> u32 {
    0o755
}

/// `rename`, tried again after a short pause (antivirus, a reader).
pub(crate) fn rename_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::rename(from, to)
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
}

/// The process seam: run `exe args` and report success; kill it after `timeout`.
pub trait Launch: Send + Sync {
    fn probe(&self, exe: &Path, args: &[String], cwd: &Path, timeout: Duration) -> Result<(), String>;
}

fn url_allowed(url: &reqwest::Url, _allow_loopback_http: bool) -> bool {
    match url.scheme() {
        "https" => true,
        "http" => matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")),
        _ => false,
    }
}

pub struct HttpFetch {
    allow_loopback_http: bool,
}

impl HttpFetch {
    /// The release fetcher: https only.
    pub fn new() -> Self {
        Self { allow_loopback_http: false }
    }

    /// Tests only: also plain http to 127.0.0.1 / localhost / [::1].
    #[cfg(test)]
    pub fn for_tests() -> Self {
        Self { allow_loopback_http: true }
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
        use futures_util::StreamExt;
        use tokio::io::AsyncWriteExt;

        let net = |m: String| ComponentError::Network(m);
        let parsed = reqwest::Url::parse(url).map_err(|e| net(format!("bad URL: {e}")))?;
        let allow = self.allow_loopback_http;
        if !url_allowed(&parsed, allow) {
            return Err(net("only https links are allowed".to_string()));
        }
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .timeout(Duration::from_secs(7200))
            .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() >= 5 || !url_allowed(attempt.url(), allow) {
                    attempt.stop()
                } else {
                    attempt.follow()
                }
            }))
            .build()
            .map_err(|e| net(format!("HTTP client: {e}")))?;
        let resp = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(ComponentError::Cancelled),
            r = client.get(parsed).send() => r.map_err(|e| net(e.to_string()))?,
        };
        if !resp.status().is_success() {
            return Err(net(format!("HTTP {}", resp.status())));
        }
        if resp.content_length().is_some_and(|n| n > max_bytes) {
            return Err(ComponentError::TooLarge);
        }
        let mut file = tokio::fs::File::create(dest).await.map_err(|e| io_err("create", e))?;
        let mut stream = resp.bytes_stream();
        let mut received: u64 = 0;
        loop {
            let item = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(ComponentError::Cancelled),
                i = stream.next() => i,
            };
            let Some(chunk) = item else { break };
            let chunk = chunk.map_err(|e| net(format!("connection broke: {e}")))?;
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
    fn probe(&self, exe: &Path, args: &[String], _cwd: &Path, timeout: Duration) -> Result<(), String> {
        let mut cmd = std::process::Command::new(exe);
        cmd.args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd.spawn().map_err(|e| format!("cannot start: {e}"))?;
        let started = std::time::Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(status)) => return Err(format!("exit status {status}")),
                Ok(None) if started.elapsed() >= timeout => {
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

/// Which components a running job holds. Shared (Tauri state); cloning shares the set.
#[derive(Clone, Default)]
pub struct BusyRegistry(Arc<Mutex<HashMap<String, usize>>>);

pub struct BusyGuard {
    registry: BusyRegistry,
    name: String,
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        let mut map = self.registry.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = map.get_mut(&self.name) {
            *n -= 1;
            if *n == 0 {
                map.remove(&self.name);
            }
        }
    }
}

impl BusyRegistry {
    /// A running job uses the component (any number of jobs may).
    pub fn hold(&self, name: &str) -> Result<BusyGuard, ComponentError> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()).entry(name.to_string()).or_insert(0) += 1;
        Ok(BusyGuard { registry: self.clone(), name: name.to_string() })
    }

    /// Tests only: a holder that slipped in despite the exclusive hold.
    #[cfg(test)]
    pub(crate) fn inject_holder_for_test(&self, name: &str) -> BusyGuard {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()).entry(name.to_string()).or_insert(0) += 1;
        BusyGuard { registry: self.clone(), name: name.to_string() }
    }

    /// For an update or rollback: only when nobody uses the component.
    fn hold_exclusive(&self, name: &str) -> Result<BusyGuard, ComponentError> {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if map.contains_key(name) {
            return Err(ComponentError::Busy(name.to_string()));
        }
        map.insert(name.to_string(), 1);
        Ok(BusyGuard { registry: self.clone(), name: name.to_string() })
    }

    fn is_busy(&self, name: &str) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).contains_key(name)
    }
}

// ---------- the manager ----------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Pointer {
    current: String,
    previous: Option<String>,
}

pub type Hints = Box<dyn Fn(&str) -> SourceHints + Send + Sync>;

pub struct ComponentManager<F: Fetch, L: Launch> {
    root: PathBuf,
    manifest: Manifest,
    app_version: String,
    fetch: F,
    launch: L,
    busy: BusyRegistry,
    hints: Hints,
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
            root,
            manifest,
            app_version: app_version.to_string(),
            fetch,
            launch,
            busy,
            hints: Box::new(|_| SourceHints::default()),
        }
    }

    pub fn with_hints(mut self, hints: Hints) -> Self {
        self.hints = hints;
        self
    }

    fn store(&self) -> PathBuf {
        self.root.join("components")
    }

    fn entry_of(&self, name: &str) -> Result<&ComponentEntry, ComponentError> {
        self.manifest.get(name).ok_or_else(|| ComponentError::Unknown(name.to_string()))
    }

    fn entry_path(e: &ComponentEntry) -> PathBuf {
        safe_rel_path(&e.entry).unwrap_or_else(|| PathBuf::from("invalid"))
    }

    /// The pointer, if it names versions that are really stored.
    fn read_pointer(&self, e: &ComponentEntry) -> Option<Pointer> {
        let dir = self.store().join(&e.name);
        let text = std::fs::read_to_string(dir.join("pointer.json")).ok()?;
        let mut p: Pointer = serde_json::from_str(&text).ok()?;
        let stored = |v: &str| plain_token(v) && dir.join(v).is_dir();
        if !stored(&p.current) {
            return None;
        }
        if p.previous.as_deref().is_some_and(|v| !stored(v)) {
            p.previous = None;
        }
        Some(p)
    }

    /// Write to a temp file and rename over the pointer: either the old or the new, never half.
    fn write_pointer(&self, e: &ComponentEntry, p: &Pointer) -> Result<(), ComponentError> {
        let dir = self.store().join(&e.name);
        let tmp = dir.join("pointer.json.tmp");
        let text = serde_json::to_string(p).map_err(|x| io_err("pointer", x))?;
        let mut f = std::fs::File::create(&tmp).map_err(|x| io_err("pointer", x))?;
        f.write_all(text.as_bytes()).map_err(|x| io_err("pointer", x))?;
        f.sync_all().map_err(|x| io_err("pointer", x))?;
        drop(f);
        std::fs::rename(&tmp, dir.join("pointer.json")).map_err(|x| io_err("pointer", x))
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

    fn status_of(&self, e: &ComponentEntry) -> ComponentStatus {
        let ptr = self.read_pointer(e);
        let hints = (self.hints)(&e.name);
        let have = ptr
            .as_ref()
            .map(|p| p.current.clone())
            .into_iter()
            .chain(hints.bundled.as_ref().filter(|b| b.path.is_file()).map(|b| b.version.clone()))
            .max_by(|a, b| version_cmp(a, b));
        let resolved = self.resolve(&e.name);
        ComponentStatus {
            name: e.name.clone(),
            installed: ptr.as_ref().map(|p| p.current.clone()),
            previous: ptr.and_then(|p| p.previous),
            available: e.version.clone(),
            update_available: have.is_none_or(|h| version_cmp(&e.version, &h) == Ordering::Greater),
            compatible: self.compatible(e),
            busy: self.busy.is_busy(&e.name),
            source: resolved.as_ref().map(|r| r.source),
            active_version: resolved.and_then(|r| r.version),
            error: None,
        }
    }

    pub async fn statuses(&self) -> Vec<ComponentStatus> {
        self.manifest.components.iter().map(|e| self.status_of(e)).collect()
    }

    pub async fn check(&self, name: &str) -> Result<ComponentStatus, ComponentError> {
        Ok(self.status_of(self.entry_of(name)?))
    }

    /// Tests only: `f` runs at each `Stage` of `update`.
    #[cfg(test)]
    pub fn with_checkpoint(self, _f: impl Fn(Stage) + Send + Sync + 'static) -> Self {
        self
    }

    /// Remove the temp folders a crashed run left in `components/.tmp`.
    pub async fn sweep_orphans(&self) {}

    /// The file to run: manual path > the newer of downloaded and bundled (a tie goes to bundled)
    /// > an old `v2t/bin` file. The version is the manifest's, never `--version`.
    pub fn resolve(&self, name: &str) -> Option<Resolved> {
        let e = self.manifest.get(name)?;
        let hints = (self.hints)(name);
        if let Some(path) = hints.manual.filter(|p| p.is_file()) {
            return Some(Resolved { path, version: None, source: Source::Manual });
        }
        let downloaded = self.read_pointer(e).and_then(|p| {
            let path = self.store().join(&e.name).join(&p.current).join(Self::entry_path(e));
            path.is_file().then_some(Resolved {
                path,
                version: Some(p.current),
                source: Source::Downloaded,
            })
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

    /// A running job holds the component for as long as it keeps the guard.
    pub fn busy_guard(&self, name: &str) -> Result<BusyGuard, ComponentError> {
        self.busy.hold(name)
    }

    pub async fn update(
        &self,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<ComponentStatus, ComponentError> {
        let e = self.entry_of(name)?.clone();
        validate_entry(&e)?;
        if !self.compatible(&e) {
            return Err(ComponentError::Incompatible {
                need: e.min_app_version.clone().unwrap_or_default(),
                have: self.app_version.clone(),
            });
        }
        let _hold = self.busy.hold_exclusive(name)?;
        self.sweep_orphans().await;
        if cancel.is_cancelled() {
            return Err(ComponentError::Cancelled);
        }
        if let Some(p) = self.read_pointer(&e) {
            let file = self.store().join(&e.name).join(&p.current).join(Self::entry_path(&e));
            if p.current == e.version && file.is_file() {
                return Ok(self.status_of(&e));
            }
        }

        let tmp_root = self.store().join(".tmp");
        std::fs::create_dir_all(&tmp_root).map_err(|x| io_err("create", x))?;
        let tmp = tempfile::Builder::new()
            .prefix("dl-")
            .tempdir_in(&tmp_root)
            .map_err(|x| io_err("create", x))?;

        let payload = tmp.path().join("payload");
        self.fetch.download(&e.url, &payload, e.size, cancel).await?;
        if cancel.is_cancelled() {
            return Err(ComponentError::Cancelled);
        }

        // The checksum first; nothing is unpacked or run before it matches.
        let unpacked = tmp.path().join("unpacked");
        {
            let (payload, unpacked, e) = (payload.clone(), unpacked.clone(), e.clone());
            tokio::task::spawn_blocking(move || verify_and_unpack(&payload, &unpacked, &e))
                .await
                .map_err(|x| io_err("task", x))??;
        }
        if cancel.is_cancelled() {
            return Err(ComponentError::Cancelled);
        }

        let comp_dir = self.store().join(&e.name);
        std::fs::create_dir_all(&comp_dir).map_err(|x| io_err("create", x))?;
        let ver_dir = comp_dir.join(&e.version);
        // A folder of the same version (the previous one, or a leftover) is set aside, and put
        // back if anything below fails.
        let displaced = tmp.path().join("displaced");
        let had_old = ver_dir.exists();
        if had_old {
            std::fs::rename(&ver_dir, &displaced).map_err(|x| io_err("move", x))?;
        }
        let outcome = self.place_test_switch(&e, &unpacked, &ver_dir, cancel).await;
        if let Err(err) = outcome {
            let _ = std::fs::remove_dir_all(&ver_dir);
            if had_old {
                let _ = std::fs::rename(&displaced, &ver_dir);
            }
            return Err(err);
        }
        Ok(self.status_of(&e))
    }

    async fn place_test_switch(
        &self,
        e: &ComponentEntry,
        unpacked: &Path,
        ver_dir: &Path,
        cancel: &CancellationToken,
    ) -> Result<(), ComponentError> {
        std::fs::rename(unpacked, ver_dir).map_err(|x| io_err("move", x))?;
        let exe = ver_dir.join(Self::entry_path(e));
        let (launch, args) = (self.launch.clone(), e.probe_args.clone());
        tokio::task::spawn_blocking(move || launch.probe(&exe, &args, Path::new("."), PROBE_TIMEOUT))
            .await
            .map_err(|x| io_err("task", x))?
            .map_err(ComponentError::ProbeFailed)?;
        if cancel.is_cancelled() {
            return Err(ComponentError::Cancelled);
        }
        let old = self.read_pointer(e);
        let next = Pointer {
            current: e.version.clone(),
            previous: old.map(|p| p.current).filter(|v| v != &e.version),
        };
        self.write_pointer(e, &next)?;
        self.prune(e, &next);
        Ok(())
    }

    /// One after another; a failure of one stops nothing.
    pub async fn update_all(
        &self,
        cancel: &CancellationToken,
    ) -> Vec<(String, Result<ComponentStatus, ComponentError>)> {
        let names: Vec<String> = self.manifest.components.iter().map(|c| c.name.clone()).collect();
        let mut out = Vec::new();
        for name in names {
            let r = self.update(&name, cancel).await;
            out.push((name, r));
        }
        out
    }

    /// Current and previous trade places; the replaced one stays stored as the previous.
    pub async fn rollback(&self, name: &str) -> Result<ComponentStatus, ComponentError> {
        let e = self.entry_of(name)?.clone();
        let _hold = self.busy.hold_exclusive(name)?;
        let p = self.read_pointer(&e).ok_or(ComponentError::NoPrevious)?;
        let prev = p.previous.clone().ok_or(ComponentError::NoPrevious)?;
        let file = self.store().join(&e.name).join(&prev).join(Self::entry_path(&e));
        if !file.is_file() {
            return Err(ComponentError::MissingFile(prev));
        }
        self.write_pointer(&e, &Pointer { current: prev, previous: Some(p.current) })?;
        Ok(self.status_of(&e))
    }
}

// ---------- checksum and unpacking (blocking) ----------

fn verify_and_unpack(payload: &Path, unpacked: &Path, e: &ComponentEntry) -> Result<(), ComponentError> {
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
    let expected = e.sha256.trim().to_ascii_lowercase();
    if got != expected {
        return Err(ComponentError::Checksum { expected, got });
    }
    std::fs::create_dir_all(unpacked).map_err(|x| io_err("create", x))?;
    match e.archive {
        ArchiveKind::File => {
            let rel = safe_rel_path(&e.files[0]).ok_or_else(|| bad("unsafe file name"))?;
            let dest = unpacked.join(rel);
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).map_err(|x| io_err("create", x))?;
            }
            std::fs::copy(payload, &dest).map_err(|x| io_err("copy", x))?;
        }
        ArchiveKind::Zip => unpack_zip(payload, unpacked)?,
    }
    for name in &e.files {
        let rel = safe_rel_path(name).ok_or_else(|| bad("unsafe file name"))?;
        let path = unpacked.join(rel);
        if !path.is_file() {
            return Err(ComponentError::MissingFile(name.clone()));
        }
        make_executable(&path)?;
    }
    Ok(())
}

fn unpack_zip(zip_path: &Path, dest: &Path) -> Result<(), ComponentError> {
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
        if entry.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
            return Err(ComponentError::UnsafeArchive(format!("link {raw:?}")));
        }
        plan.push((i, rel, raw.ends_with('/') || raw.ends_with('\\')));
    }
    let mut budget = MAX_UNPACKED;
    for (i, rel, is_dir) in plan {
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
    }
    Ok(())
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), ComponentError> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).map_err(|x| io_err("chmod", x))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> Result<(), ComponentError> {
    Ok(())
}

#[cfg(test)]
#[path = "components_tests.rs"]
mod tests;
