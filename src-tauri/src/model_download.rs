use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use sha1::{Digest, Sha1};
use tauri::AppHandle;
use tauri::Manager;
use tokio_util::sync::CancellationToken;

use crate::components::{Fetch, HttpFetch};
use crate::model_store::{part_path, FreeSpace, ModelError, ModelStore, OsFreeSpace};
use crate::progress::{JobEvent, ModelDownloadEvent, SinkHandle};
use crate::tool_install::Staging;
use crate::whisper_catalog::{Checksum, WhisperModelCatalogEntry, SILERO_VAD_MODEL};

fn emit(sink: &SinkHandle, payload: ModelDownloadEvent) {
    sink.emit(JobEvent::ModelDownload(payload));
}

/// Resolve directory for ggml `.bin` files (override or `app_data/models`).
pub fn resolve_models_dir(app: &AppHandle, override_dir: Option<&str>) -> Result<PathBuf, String> {
    if let Some(s) = override_dir {
        let t = s.trim();
        if !t.is_empty() {
            return Ok(PathBuf::from(t));
        }
    }
    let base = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("app_data_dir: {e}"))?;
    Ok(base.join("models"))
}

/// Streamed SHA-1 check without loading the whole file into RAM.
pub fn file_matches_sha1(path: &Path, expected_hex: &str) -> Result<bool, String> {
    use std::io::Read;

    let mut f = std::fs::File::open(path).map_err(|e| format!("open model: {e}"))?;
    let mut h = Sha1::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("read model: {e}"))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    let got = hex::encode(h.finalize());
    Ok(got.eq_ignore_ascii_case(expected_hex.trim()))
}

/// Streamed SHA-256 check without loading the whole file into RAM.
pub fn file_matches_sha256(path: &Path, expected_hex: &str) -> Result<bool, String> {
    Ok(file_sha256(path)?.eq_ignore_ascii_case(expected_hex.trim()))
}

/// Lowercase hex SHA-256 of a file, read in 1 MiB pieces.
pub fn file_sha256(path: &Path) -> Result<String, String> {
    use sha2::Digest;
    use std::io::Read;

    let mut f = std::fs::File::open(path).map_err(|e| format!("open model: {e}"))?;
    let mut h = sha2::Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("read model: {e}"))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// The file matches the entry's sum: SHA-256 when the entry has one, else its 2.x SHA-1.
pub fn file_matches_entry(path: &Path, entry: &WhisperModelCatalogEntry) -> Result<bool, String> {
    match entry.checksum() {
        Checksum::Sha256(h) => file_matches_sha256(path, h),
        Checksum::Sha1(h) => file_matches_sha1(path, h),
    }
}

type Stamp = (u64, std::time::SystemTime);
/// By file and expected sum: the size and time the answer was counted at, and the answer.
type SumCache = std::collections::HashMap<(PathBuf, String), (Stamp, bool)>;

fn sum_cache() -> std::sync::MutexGuard<'static, SumCache> {
    static CACHE: OnceLock<Mutex<SumCache>> = OnceLock::new();
    CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

fn stamp_of(path: &Path) -> Option<Stamp> {
    let m = path.metadata().ok()?;
    Some((m.len(), m.modified().ok()?))
}

fn cache_key(path: &Path, entry: &WhisperModelCatalogEntry) -> (PathBuf, String) {
    let expected = match entry.checksum() {
        Checksum::Sha256(h) | Checksum::Sha1(h) => h.to_string(),
    };
    (path.to_path_buf(), expected)
}

/// The caller has just counted the sum of this file and it matched.
pub(crate) fn remember_match(path: &Path, entry: &WhisperModelCatalogEntry) {
    if let Some(stamp) = stamp_of(path) {
        sum_cache().insert(cache_key(path, entry), (stamp, true));
    }
}

/// `file_matches_entry`, remembering the answer while the file keeps its size and modification
/// time (a check of a large model takes seconds; the screens ask often). A read that failed is
/// not remembered.
pub fn file_matches_entry_cached(path: &Path, entry: &WhisperModelCatalogEntry) -> bool {
    let before = stamp_of(path);
    let key = cache_key(path, entry);
    if let Some(stamp) = before {
        if let Some((_, answer)) = sum_cache().get(&key).filter(|(s, _)| *s == stamp) {
            return *answer;
        }
    }
    let counted = file_matches_entry(path, entry);
    let after = stamp_of(path);
    let mut cache = sum_cache();
    cache.remove(&key);
    if let (Ok(answer), Some(stamp), true) = (&counted, before, before == after) {
        cache.insert(key, (stamp, *answer));
    }
    counted.unwrap_or(false) && before == after
}

/// Called by the job and by the old command `download_whisper_model`. The download itself is
/// `ModelStore::install` (size limit, free space, resume, https only, checked sum); this file only
/// adds the job events and the text of the errors.
pub async fn download_whisper_model_file_cancellable(
    sink: &SinkHandle,
    entry: &'static WhisperModelCatalogEntry,
    models_dir: &Path,
    cancel: &CancellationToken,
) -> Result<(), String> {
    let store = ModelStore::new(models_dir.to_path_buf(), HttpFetch::for_models(), OsFreeSpace);
    download_whisper_model_file_cancellable_with(sink, entry, &store, cancel).await
}

pub(crate) async fn download_whisper_model_file_cancellable_with<F: Fetch, S: FreeSpace>(
    sink: &SinkHandle,
    entry: &'static WhisperModelCatalogEntry,
    store: &ModelStore<F, S>,
    cancel: &CancellationToken,
) -> Result<(), String> {
    download_catalog_bin_with(sink, entry, store, cancel).await?;
    // Best-effort companion for WebVTT: Silero VAD (~1 MiB). Failure must not
    // block the ASR model the user asked for.
    if entry.id != SILERO_VAD_MODEL.id {
        let _ = download_catalog_bin_with(sink, &SILERO_VAD_MODEL, store, cancel).await;
    }
    if cancel.is_cancelled() {
        return Err(crate::pipeline::JOB_CANCELLED_MSG.to_string());
    }
    Ok(())
}

fn remove_model_partial(path: &Path) {
    if let Err(e) = std::fs::remove_file(path) {
        if e.kind() != std::io::ErrorKind::NotFound {
            eprintln!("[v2t] remove model partial {}: {e}", path.display());
        }
    }
}

fn prepare_models_dir(models_dir: &Path, file_name: &str) -> Result<(), String> {
    static SWEPT: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

    std::fs::create_dir_all(models_dir).map_err(|e| format!("create models dir: {e}"))?;
    let dir = models_dir
        .canonicalize()
        .map_err(|e| format!("resolve models dir: {e}"))?;
    {
        // The desktop app is single-instance. Sweep before its first download in this
        // directory; later calls must not remove another transfer's staging file.
        let mut swept = SWEPT.get_or_init(Default::default).lock().unwrap();
        if swept.insert(dir.clone()) {
            let result = (|| -> std::io::Result<()> {
                for entry in std::fs::read_dir(&dir)? {
                    let entry = entry?;
                    if Staging::matches_file_name(&entry.file_name(), "model", ".partial") {
                        remove_model_partial(&entry.path());
                    }
                }
                Ok(())
            })();
            if let Err(e) = result {
                eprintln!("[v2t] scan model partials in {}: {e}", dir.display());
            }
        }
    }
    // The old fixed filename is not used by current transfers.
    remove_model_partial(&dir.join(format!("{file_name}.partial")));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::HttpFetch;
    use crate::model_store::OsFreeSpace;
    use crate::progress::ProgressSink;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::time::Duration;

    struct NoopSink;
    impl ProgressSink for NoopSink {
        fn emit(&self, _: JobEvent) {}
    }

    fn test_store(dir: &Path) -> ModelStore<HttpFetch, OsFreeSpace> {
        ModelStore::new(dir.to_path_buf(), HttpFetch::for_tests(), OsFreeSpace)
    }

    #[tokio::test]
    async fn concurrent_downloads_of_same_model_succeed() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url =
            Box::leak(format!("http://{}/model", listener.local_addr().unwrap()).into_boxed_str());
        let entry = Box::leak(Box::new(WhisperModelCatalogEntry {
            id: SILERO_VAD_MODEL.id,
            file_name: "test.bin",
            size_bytes: 3,
            url,
            sha256_hex: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            sha1_hex: "",
            min_memory_mb: 0,
            purpose_key: "",
        }));
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            let mut workers = Vec::new();
            while std::time::Instant::now() < deadline {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // Windows: an accepted socket inherits the listener's non-blocking mode,
                        // so the read below could fail with WSAEWOULDBLOCK (10035) before the
                        // request arrived. That was the flake of this test.
                        stream.set_nonblocking(false).unwrap();
                        workers.push(std::thread::spawn(move || {
                            let mut request = [0; 1024];
                            stream.read(&mut request).unwrap();
                            stream
                                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\na")
                                .unwrap();
                            std::thread::sleep(Duration::from_millis(300));
                            stream.write_all(b"bc").unwrap();
                        }))
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    Err(e) => panic!("accept: {e}"),
                }
            }
            for worker in workers {
                worker.join().unwrap();
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let sink: SinkHandle = Arc::new(NoopSink);
        let cancel = CancellationToken::new();
        let store = test_store(dir.path());
        let (a, b) = tokio::join!(
            download_whisper_model_file_cancellable_with(&sink, entry, &store, &cancel),
            download_whisper_model_file_cancellable_with(&sink, entry, &store, &cancel)
        );
        server.join().unwrap();
        assert!(a.is_ok() && b.is_ok(), "first: {a:?}, second: {b:?}");
        assert_eq!(std::fs::read(dir.path().join("test.bin")).unwrap(), b"abc");
    }

    #[tokio::test]
    async fn retry_removes_orphaned_model_partials_even_when_model_is_cached() {
        static ENTRY: WhisperModelCatalogEntry = WhisperModelCatalogEntry {
            id: SILERO_VAD_MODEL.id,
            file_name: "test.bin",
            size_bytes: 3,
            url: "http://127.0.0.1:0/unused",
            sha256_hex: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            sha1_hex: "",
            min_memory_mb: 0,
            purpose_key: "",
        };
        let dir = tempfile::tempdir().unwrap();
        let model = dir.path().join("test.bin");
        let legacy = dir.path().join("test.bin.partial");
        let orphan = dir
            .path()
            .join(".v2t-part-model-0123456789abcdef0123456789abcdef.partial");
        let unrelated = dir.path().join("another.partial");
        std::fs::write(&model, b"abc").unwrap();
        for path in [&legacy, &orphan, &unrelated] {
            std::fs::write(path, b"incomplete").unwrap();
        }
        let sink: SinkHandle = Arc::new(NoopSink);

        download_whisper_model_file_cancellable_with(
            &sink,
            &ENTRY,
            &test_store(dir.path()),
            &CancellationToken::new(),
        )
        .await
        .unwrap();

        assert!(!orphan.exists(), "orphaned staging file was not removed");
        assert!(!legacy.exists(), "legacy partial was not removed");
        assert_eq!(std::fs::read(unrelated).unwrap(), b"incomplete");
        assert_eq!(std::fs::read(model).unwrap(), b"abc");
    }

    #[tokio::test]
    async fn cancellation_interrupts_stream_and_keeps_the_part_for_resume() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url =
            Box::leak(format!("http://{}/model", listener.local_addr().unwrap()).into_boxed_str());
        let entry = Box::leak(Box::new(WhisperModelCatalogEntry {
            id: SILERO_VAD_MODEL.id,
            file_name: "test.bin",
            size_bytes: 3,
            url,
            sha256_hex: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            sha1_hex: "",
            min_memory_mb: 0,
            purpose_key: "",
        }));
        let (release, wait) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 1024];
            stream.read(&mut request).unwrap();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\na")
                .unwrap();
            wait.recv_timeout(Duration::from_secs(10)).unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let sink: SinkHandle = Arc::new(NoopSink);
        let cancel = CancellationToken::new();
        let trigger = async {
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if std::fs::read_dir(dir.path()).unwrap().next().is_some() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            cancel.cancel();
        };
        let store = test_store(dir.path());
        let (result, ()) = tokio::join!(
            download_whisper_model_file_cancellable_with(&sink, entry, &store, &cancel),
            trigger
        );
        release.send(()).unwrap();
        server.join().unwrap();
        assert_eq!(result.unwrap_err(), crate::pipeline::JOB_CANCELLED_MSG);
        // Card 113: a cancel keeps what arrived (`<file>.v2t-part`) so the next try resumes.
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, vec!["test.bin.v2t-part".to_string()]);
    }
}

/// The one downloader the job and the old command use: `store.install` with job events. A damaged
/// pinned file is not replaced here (`Damaged`); replacing it is the explicit `redownload` of the
/// models commands.
pub(crate) async fn download_catalog_bin_with<F: Fetch, S: FreeSpace>(
    sink: &SinkHandle,
    entry: &'static WhisperModelCatalogEntry,
    store: &ModelStore<F, S>,
    cancel: &CancellationToken,
) -> Result<(), String> {
    if cancel.is_cancelled() {
        return Err(crate::pipeline::JOB_CANCELLED_MSG.to_string());
    }
    let dir = store.dir().to_path_buf();
    {
        let dir = dir.clone();
        tokio::task::spawn_blocking(move || prepare_models_dir(&dir, entry.file_name))
            .await
            .map_err(|e| format!("model directory preparation task: {e}"))??;
    }
    let event = |phase: &str, bytes: u64, message: String| {
        emit(
            sink,
            ModelDownloadEvent {
                model_id: entry.id.to_string(),
                phase: phase.to_string(),
                bytes_received: bytes,
                total_bytes: (entry.size_bytes > 0).then_some(entry.size_bytes),
                message,
            },
        );
    };
    event("downloading", 0, "Starting download…".to_string());

    let part = part_path(&dir, entry);
    let install = store.install(entry, false, cancel);
    tokio::pin!(install);
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(500));
    let result = loop {
        tokio::select! {
            r = &mut install => break r,
            _ = tick.tick() => {
                let got = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                event("downloading", got, format!("Downloaded {} MiB", got / (1024 * 1024)));
            }
        }
    };
    match result {
        Ok(()) => {
            let len = std::fs::metadata(dir.join(entry.file_name)).map(|m| m.len()).unwrap_or(0);
            event("done", len, "Model ready".to_string());
            Ok(())
        }
        Err(ModelError::Cancelled) => Err(crate::pipeline::JOB_CANCELLED_MSG.to_string()),
        Err(e) => Err(e.to_string()),
    }
}
