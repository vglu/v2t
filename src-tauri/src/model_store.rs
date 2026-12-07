//! The model store (card 113): download, check, delete and resume of the files in the models
//! folder. The catalog (data, pure rules) is `whisper_catalog.rs`.
//!
//! The network is the `Fetch` seam of the component manager (card 111), extended with a resumable
//! `download_from`. `ModelStore::install` is the one place that downloads a model: the commands of
//! `models_commands.rs`, the old command `download_whisper_model` and the job (`model_download.rs`,
//! `download_catalog_bin_with`) all call it. Rules:
//! - Free space is checked **before** the first byte is requested (what is still missing + a margin).
//! - The bytes go to `<file>.v2t-part` next to the model. A cut or a cancel leaves that file; the next
//!   try resumes from its length. Only when the whole file is there is it checked (SHA-256 of the
//!   whole file) and renamed into place. A wrong sum deletes the part: the file is never used.
//!   A part that is already as long as the model is not requested again (the server would answer
//!   416): it is checked at once, and a wrong one is deleted and fetched from zero.
//! - The part and the model must be regular files: a link (symlink, junction) is refused.
//! - Two installs of one model in this process take turns (the second finds it ready).
//! - A file already in the folder (for example one that 2.x downloaded) is checked, not fetched.
//!   If its sum is wrong it is reported as damaged and kept; it is replaced only when the caller asks
//!   to download again (`redownload`), and a failed replacement leaves the old file as it was.
//! - A model without a pinned SHA-256 (only `small.en-tdrz` now) is picked up but never downloaded.

use std::path::{Path, PathBuf};

use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::components::{ComponentError, Fetch};
use crate::model_download::{file_matches_entry_cached, file_sha256, remember_match};
use crate::whisper_catalog::{
    WhisperModelCatalogEntry, DEFAULT_MODEL_ID, SILERO_VAD_MODEL, WHISPER_MODEL_CATALOG,
};

/// Kept free on top of what a download still needs (the system and other programs also write).
pub const SPACE_MARGIN_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    /// A model of 2.x (no pinned SHA-256): it can be picked up, not downloaded.
    NotDownloadable,
    NoSpace { needed: u64, free: u64 },
    /// A file is in the folder and its sum is wrong; it was left as it is.
    Damaged,
    Checksum { expected: String, got: String },
    TooLarge,
    Network(String),
    Cancelled,
    Io(String),
}

impl ModelError {
    /// A key of `settings.json` (en, ru, uk) with the plain-words text of this error.
    pub fn message_key(&self) -> &'static str {
        match self {
            Self::NotDownloadable => "settings.models.error.not_downloadable",
            Self::NoSpace { .. } => "settings.models.error.no_space",
            Self::Damaged => "settings.models.error.damaged",
            Self::Checksum { .. } => "settings.models.error.checksum",
            Self::TooLarge => "settings.models.error.too_large",
            Self::Network(_) => "settings.models.error.network",
            Self::Cancelled => "settings.models.error.cancelled",
            Self::Io(_) => "settings.models.error.disk",
        }
    }

    #[cfg(test)]
    pub fn samples() -> Vec<ModelError> {
        vec![
            Self::NotDownloadable,
            Self::NoSpace { needed: 2, free: 1 },
            Self::Damaged,
            Self::Checksum { expected: "a".into(), got: "b".into() },
            Self::TooLarge,
            Self::Network("x".into()),
            Self::Cancelled,
            Self::Io("x".into()),
        ]
    }
}

fn mib(bytes: u64) -> u64 {
    bytes.div_ceil(1024 * 1024)
}

impl std::fmt::Display for ModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotDownloadable => write!(f, "This model is not offered for download; choose another one"),
            Self::NoSpace { needed, free } => write!(
                f,
                "Not enough free disk space: {} MB needed, {} MB free. Nothing was downloaded",
                mib(*needed),
                free / (1024 * 1024)
            ),
            Self::Damaged => write!(
                f,
                "The model file is damaged or is another version (its checksum does not match). It was kept; download it again to replace it"
            ),
            Self::Checksum { expected, got } => write!(
                f,
                "The downloaded file does not match its checksum (expected {expected}, got {got}). It was deleted and not used"
            ),
            Self::TooLarge => write!(f, "The download is larger than expected. It was deleted"),
            Self::Network(m) => write!(f, "Download failed: {m}. The part that arrived is kept; try again to continue"),
            Self::Cancelled => write!(f, "Cancelled. The part that arrived is kept; try again to continue"),
            Self::Io(m) => write!(f, "File error: {m}"),
        }
    }
}

impl std::error::Error for ModelError {}

fn io_err(what: &str, e: impl std::fmt::Display) -> ModelError {
    ModelError::Io(format!("{what}: {e}"))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, ModelError> {
    tokio::task::spawn_blocking(f).await.map_err(|e| io_err("task", e))
}

// ---------- free space ----------

/// The disk seam: free bytes where `dir` is (or would be created). `None` = unknown (no refusal).
pub trait FreeSpace: Send + Sync {
    fn free_bytes(&self, dir: &Path) -> Option<u64>;
}

#[derive(Clone, Copy, Default)]
pub struct OsFreeSpace;

impl FreeSpace for OsFreeSpace {
    fn free_bytes(&self, dir: &Path) -> Option<u64> {
        // The folder may not exist yet: ask about the nearest one that does.
        let existing = dir.ancestors().find(|p| !p.as_os_str().is_empty() && p.exists())?;
        os_free_bytes(existing)
    }
}

#[cfg(windows)]
fn os_free_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free: u64 = 0;
    // SAFETY: `wide` is NUL-terminated and outlives the call; `free` is a valid out pointer; the
    // two other out pointers are allowed to be null.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

#[cfg(unix)]
fn os_free_bytes(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `c` is a valid C string; `st` is a zeroed struct that `statvfs` fills in.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c.as_ptr(), &mut st) };
    (rc == 0).then(|| (st.f_bavail as u64).saturating_mul(st.f_frsize as u64))
}

#[cfg(not(any(windows, unix)))]
fn os_free_bytes(_: &Path) -> Option<u64> {
    None
}

// ---------- what the window is told ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelState {
    Missing,
    /// A cut download: `bytes_on_disk` of `size_bytes` are there and the next try resumes.
    Partial,
    /// The file is there and its sum matches (also a 2.x file that was picked up).
    Ready,
    /// The file is there and its sum does not match; it is kept, not deleted.
    Damaged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStatus {
    pub id: String,
    pub file_name: String,
    pub state: ModelState,
    pub bytes_on_disk: u64,
    pub size_bytes: u64,
    pub size_mib: u32,
    pub min_memory_mb: u32,
    pub purpose_key: String,
    pub downloadable: bool,
    pub is_default: bool,
    /// A model 2.x offered: picked up by its file name, never downloaded.
    #[serde(rename = "legacy2x")]
    pub legacy_2x: bool,
    /// The model file, when it is there.
    pub path: Option<String>,
    /// The host the download comes from.
    pub source_host: Option<String>,
}

pub(crate) fn part_path(dir: &Path, entry: &WhisperModelCatalogEntry) -> PathBuf {
    dir.join(format!("{}.v2t-part", entry.file_name))
}

/// Length of a regular file; a link is not one (it is not followed).
fn file_len(path: &Path) -> Option<u64> {
    std::fs::symlink_metadata(path).ok().filter(|m| m.file_type().is_file()).map(|m| m.len())
}

/// Nothing there or a regular file; a link (symlink, junction) or a folder is refused.
fn ensure_plain_file(path: &Path) -> Result<(), ModelError> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_file() => Ok(()),
        Ok(_) => Err(ModelError::Io(format!(
            "{} is a link or not a regular file; refusing to use it. Remove it and try again",
            path.display()
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_err("check file", e)),
    }
}

/// One lock per model file in this process: two installs of one model do not write one part.
fn lock_for(path: &Path) -> std::sync::Arc<tokio::sync::Mutex<()>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    let mut map = LOCKS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    map.entry(path.to_path_buf()).or_default().clone()
}

fn status_blocking(dir: &Path, entry: &WhisperModelCatalogEntry) -> ModelStatus {
    let file = dir.join(entry.file_name);
    let (state, bytes) = if let Some(len) = file_len(&file) {
        // A pinned file of the wrong size is wrong without reading it.
        let sized = entry.size_bytes == 0 || entry.size_bytes == len;
        let ok = sized && file_matches_entry_cached(&file, entry);
        (if ok { ModelState::Ready } else { ModelState::Damaged }, len)
    } else if let Some(len) = file_len(&part_path(dir, entry)) {
        (ModelState::Partial, len)
    } else {
        (ModelState::Missing, 0)
    };
    ModelStatus {
        id: entry.id.to_string(),
        file_name: entry.file_name.to_string(),
        state,
        bytes_on_disk: bytes,
        size_bytes: entry.size_bytes,
        size_mib: entry.size_mib(),
        min_memory_mb: entry.min_memory_mb,
        purpose_key: entry.purpose_key.to_string(),
        downloadable: entry.downloadable(),
        is_default: entry.id == DEFAULT_MODEL_ID,
        legacy_2x: !entry.downloadable(),
        path: file_len(&file).is_some().then(|| file.display().to_string()),
        source_host: crate::components::url_host(entry.url),
    }
}

// ---------- the store ----------

pub struct ModelStore<F: Fetch, S: FreeSpace> {
    dir: PathBuf,
    fetch: F,
    space: S,
}

impl<F: Fetch, S: FreeSpace> ModelStore<F, S> {
    pub fn new(dir: PathBuf, fetch: F, space: S) -> Self {
        Self { dir, fetch, space }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub async fn status_of(&self, entry: &'static WhisperModelCatalogEntry) -> ModelStatus {
        let dir = self.dir.clone();
        blocking(move || status_blocking(&dir, entry))
            .await
            .unwrap_or_else(|_| status_blocking(&self.dir, entry))
    }

    /// Every speech model of the catalog, then Silero VAD.
    pub async fn statuses(&self) -> Vec<ModelStatus> {
        let dir = self.dir.clone();
        blocking(move || {
            WHISPER_MODEL_CATALOG
                .iter()
                .chain(std::iter::once(&SILERO_VAD_MODEL))
                .map(|e| status_blocking(&dir, e))
                .collect()
        })
        .await
        .unwrap_or_default()
    }

    /// Delete the model file and its unfinished download. Nothing there is not an error.
    pub async fn remove(&self, entry: &'static WhisperModelCatalogEntry) -> Result<(), ModelError> {
        let (file, part) = (self.dir.join(entry.file_name), part_path(&self.dir, entry));
        blocking(move || {
            for p in [file, part] {
                match std::fs::remove_file(&p) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(io_err("delete", e)),
                }
            }
            Ok(())
        })
        .await?
    }

    /// Make the model ready. A ready file is left alone (no network). A damaged file is left alone
    /// too (`Damaged`) unless `redownload`. See the module text for the rest of the rules.
    pub async fn install(
        &self,
        entry: &'static WhisperModelCatalogEntry,
        redownload: bool,
        cancel: &CancellationToken,
    ) -> Result<(), ModelError> {
        if cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        let lock = lock_for(&self.dir.join(entry.file_name));
        let _turn = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(ModelError::Cancelled),
            guard = lock.lock() => guard,
        };
        let (dir, part) = (self.dir.clone(), part_path(&self.dir, entry));
        {
            let (p, d) = (part.clone(), dir.join(entry.file_name));
            blocking(move || ensure_plain_file(&p).and_then(|()| ensure_plain_file(&d))).await??;
        }
        match self.status_of(entry).await.state {
            ModelState::Ready if !redownload => return Ok(()),
            ModelState::Damaged if !redownload => return Err(ModelError::Damaged),
            _ => {}
        }
        if !entry.downloadable() {
            return Err(ModelError::NotDownloadable);
        }
        let mut have = {
            let (dir, part) = (dir.clone(), part.clone());
            blocking(move || -> Result<u64, ModelError> {
                std::fs::create_dir_all(&dir).map_err(|e| io_err("create models folder", e))?;
                match file_len(&part) {
                    Some(n) if n <= entry.size_bytes => Ok(n),
                    Some(_) => {
                        // Longer than the whole file: it cannot be a start of it.
                        std::fs::remove_file(&part).map_err(|e| io_err("delete", e))?;
                        Ok(0)
                    }
                    None => Ok(0),
                }
            })
            .await??
        };

        if have > 0 && have == entry.size_bytes {
            // The whole file is already here: asking for a range past its end would answer 416.
            match self.finish(entry, &dir, &part).await {
                // The part was wrong and is deleted: fetch from zero.
                Err(ModelError::Checksum { .. }) => have = 0,
                done => return done,
            }
        }

        // Before the first byte is requested.
        let needed = (entry.size_bytes - have).saturating_add(SPACE_MARGIN_BYTES);
        if let Some(free) = self.space.free_bytes(&dir) {
            if free < needed {
                return Err(ModelError::NoSpace { needed, free });
            }
        }

        let result = if have == 0 {
            self.fetch.download(entry.url, &part, entry.size_bytes, cancel).await
        } else {
            self.fetch.download_from(entry.url, &part, have, entry.size_bytes, cancel).await
        };
        match result {
            Ok(()) => {}
            Err(ComponentError::Cancelled) => return Err(ModelError::Cancelled),
            Err(ComponentError::TooLarge) => {
                let _ = std::fs::remove_file(&part);
                return Err(ModelError::TooLarge);
            }
            Err(ComponentError::Network(m)) => {
                if have > 0 && m.starts_with("HTTP 416") {
                    // The server says the start we hold is not usable: begin again next time.
                    let _ = std::fs::remove_file(&part);
                }
                return Err(ModelError::Network(m));
            }
            Err(other) => return Err(ModelError::Io(other.to_string())),
        }
        if cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }

        self.finish(entry, &dir, &part).await
    }

    /// The whole file, never a piece: size first, then the sum, then into place.
    async fn finish(
        &self,
        entry: &'static WhisperModelCatalogEntry,
        dir: &Path,
        part: &Path,
    ) -> Result<(), ModelError> {
        let (size, expected) = (entry.size_bytes, entry.sha256_hex.to_ascii_lowercase());
        let (dest, part2) = (dir.join(entry.file_name), part.to_path_buf());
        blocking(move || -> Result<(), ModelError> {
            let len = file_len(&part2).unwrap_or(0);
            if len < size {
                return Err(ModelError::Network("the download ended early".to_string()));
            }
            if len > size {
                let _ = std::fs::remove_file(&part2);
                return Err(ModelError::TooLarge);
            }
            let got = file_sha256(&part2).map_err(ModelError::Io)?;
            if got != expected {
                let _ = std::fs::remove_file(&part2);
                return Err(ModelError::Checksum { expected, got });
            }
            ensure_plain_file(&dest)?;
            crate::components::rename_retry(&part2, &dest).map_err(|e| io_err("move into place", e))?;
            // The sum was just counted: a look at the statuses must not count it again.
            remember_match(&dest, entry);
            Ok(())
        })
        .await?
    }
}
