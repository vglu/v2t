//! Component manager (card 111, ADR 0004): versions of the external tools, stored side by side,
//! switched atomically, rolled back. One module, small interface; see the ADR.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

const MANIFEST_STR: &str = include_str!("../components.manifest.json");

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
    Unimplemented,
}

impl std::fmt::Display for ComponentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for ComponentError {}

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
    #[serde(default)]
    schema_version: u32,
    components: Vec<ComponentEntry>,
}

#[derive(Debug, Clone)]
pub struct Manifest {
    pub components: Vec<ComponentEntry>,
}

impl Manifest {
    /// Parse and check every rule of the ADR. An empty checksum is an error here.
    pub fn parse(_json: &str) -> Result<Manifest, ComponentError> {
        let _ = serde_json::from_str::<ManifestFile>("").map(|f| f.schema_version);
        Ok(Manifest { components: Vec::new() })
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
pub fn version_cmp(_a: &str, _b: &str) -> std::cmp::Ordering {
    std::cmp::Ordering::Equal
}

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
}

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
    fn probe(&self, exe: &Path, args: &[String], timeout: Duration) -> Result<(), String>;
}

pub struct HttpFetch;

#[async_trait::async_trait]
impl Fetch for HttpFetch {
    async fn download(
        &self,
        _url: &str,
        _dest: &Path,
        _max_bytes: u64,
        _cancel: &CancellationToken,
    ) -> Result<(), ComponentError> {
        Err(ComponentError::Unimplemented)
    }
}

pub struct ProcessLaunch;

impl Launch for ProcessLaunch {
    fn probe(&self, _exe: &Path, _args: &[String], _timeout: Duration) -> Result<(), String> {
        Err("unimplemented".to_string())
    }
}

/// Which components a running job holds. Shared (Tauri state); cloning shares the set.
#[derive(Clone, Default)]
pub struct BusyRegistry(Arc<Mutex<HashSet<String>>>);

pub struct BusyGuard {
    registry: BusyRegistry,
    name: String,
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        let _ = (&self.registry, &self.name);
    }
}

impl BusyRegistry {
    pub fn hold(&self, _name: &str) -> BusyGuard {
        BusyGuard { registry: self.clone(), name: String::new() }
    }
}

pub type Hints = Box<dyn Fn(&str) -> SourceHints + Send + Sync>;

pub struct ComponentManager<F: Fetch, L: Launch> {
    pub(crate) root: PathBuf,
    pub(crate) manifest: Manifest,
    pub(crate) app_version: String,
    pub(crate) fetch: F,
    pub(crate) launch: L,
    pub(crate) busy: BusyRegistry,
    pub(crate) hints: Hints,
}

impl<F: Fetch, L: Launch> ComponentManager<F, L> {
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

    pub fn statuses(&self) -> Vec<ComponentStatus> {
        Vec::new()
    }

    pub fn check(&self, name: &str) -> Result<ComponentStatus, ComponentError> {
        Err(ComponentError::Unknown(name.to_string()))
    }

    pub fn resolve(&self, _name: &str) -> Option<Resolved> {
        None
    }

    pub fn busy_guard(&self, name: &str) -> BusyGuard {
        self.busy.hold(name)
    }

    pub async fn update(
        &self,
        _name: &str,
        _cancel: &CancellationToken,
    ) -> Result<ComponentStatus, ComponentError> {
        Err(ComponentError::Unimplemented)
    }

    pub async fn update_all(
        &self,
        _cancel: &CancellationToken,
    ) -> Vec<(String, Result<ComponentStatus, ComponentError>)> {
        Vec::new()
    }

    pub fn rollback(&self, _name: &str) -> Result<ComponentStatus, ComponentError> {
        Err(ComponentError::Unimplemented)
    }
}

#[cfg(test)]
#[path = "components_tests.rs"]
mod tests;
