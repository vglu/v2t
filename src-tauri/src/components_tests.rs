//! Tests of the component manager (card 111). Local server on 127.0.0.1:0, no external network.

use super::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

// ---------- local server ----------

#[derive(Clone)]
enum Route {
    Full(Vec<u8>),
    /// Promises `claimed` bytes, sends `body`, closes.
    Cut { body: Vec<u8>, claimed: usize },
    /// Sends some bytes, then waits.
    Hang,
    /// No Content-Length: the body comes in chunks (the size is only known by counting).
    Chunked(Vec<u8>),
    /// 302 to the given address.
    Redirect(String),
}

async fn serve(routes: Vec<(&'static str, Route)>) -> String {
    serve_at("127.0.0.1", routes).await
}

async fn serve_at(ip: &str, routes: Vec<(&'static str, Route)>) -> String {
    let listener = TcpListener::bind((ip, 0)).await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let routes = Arc::new(routes);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { return };
            let routes = routes.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&buf).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                let Some((_, route)) = routes.iter().find(|(p, _)| *p == path) else {
                    let _ = sock
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                    return;
                };
                let (header, body) = match route {
                    Route::Full(b) => (
                        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len()),
                        b.clone(),
                    ),
                    Route::Cut { body, claimed } => (
                        format!("HTTP/1.1 200 OK\r\nContent-Length: {claimed}\r\nConnection: close\r\n\r\n"),
                        body.clone(),
                    ),
                    Route::Hang => (
                        "HTTP/1.1 200 OK\r\nContent-Length: 100000\r\nConnection: close\r\n\r\n".to_string(),
                        vec![7u8; 10],
                    ),
                    Route::Chunked(b) => {
                        let mut framed = Vec::new();
                        for c in b.chunks(1000) {
                            framed.extend_from_slice(format!("{:x}\r\n", c.len()).as_bytes());
                            framed.extend_from_slice(c);
                            framed.extend_from_slice(b"\r\n");
                        }
                        framed.extend_from_slice(b"0\r\n\r\n");
                        (
                            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_string(),
                            framed,
                        )
                    }
                    Route::Redirect(to) => (
                        format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
                        Vec::new(),
                    ),
                };
                let _ = sock.write_all(header.as_bytes()).await;
                let _ = sock.write_all(&body).await;
                let _ = sock.flush().await;
                if matches!(route, Route::Hang) {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                }
            });
        }
    });
    base
}

// ---------- fixtures ----------

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    for (name, data) in entries {
        w.start_file(*name, opts).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap().into_inner()
}

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn good_zip(tag: &str) -> Vec<u8> {
    zip_of(&[("tool.exe", format!("exe {tag}").as_bytes()), ("lib.dll", b"dll")])
}

fn entry(version: &str, url: String, bytes: &[u8]) -> ComponentEntry {
    ComponentEntry {
        name: "tool".to_string(),
        version: version.to_string(),
        url,
        size: bytes.len() as u64,
        sha256: sha(bytes),
        archive: ArchiveKind::Zip,
        files: vec!["tool.exe".to_string(), "lib.dll".to_string()],
        entry: "tool.exe".to_string(),
        probe_args: vec!["--version".to_string()],
        min_app_version: None,
        bundled_version: None,
        license: None,
        license_file: None,
        source_url: None,
        platform: None,
        bundle: None,
        parts: Vec::new(),
    }
}

type OnProbe = Arc<dyn Fn() + Send + Sync>;

/// Fails on a file containing BROKEN, records what the pointer held at the test run.
#[derive(Clone)]
struct FakeLaunch {
    pointer: PathBuf,
    seen: Arc<Mutex<Vec<(PathBuf, Option<String>)>>>,
    cwds: Arc<Mutex<Vec<PathBuf>>>,
    on_probe: Option<OnProbe>,
}

impl Launch for FakeLaunch {
    fn probe(&self, exe: &Path, _args: &[String], cwd: &Path, _timeout: Duration) -> Result<(), String> {
        let content = std::fs::read_to_string(exe).map_err(|e| format!("no file: {e}"))?;
        self.seen
            .lock()
            .unwrap()
            .push((exe.to_path_buf(), std::fs::read_to_string(&self.pointer).ok()));
        self.cwds.lock().unwrap().push(cwd.to_path_buf());
        if let Some(f) = &self.on_probe {
            f();
        }
        if content.contains("BROKEN") {
            return Err("does not start".to_string());
        }
        Ok(())
    }
}

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    busy: BusyRegistry,
    seen: Arc<Mutex<Vec<(PathBuf, Option<String>)>>>,
    cwds: Arc<Mutex<Vec<PathBuf>>>,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    std::fs::create_dir_all(&root).unwrap();
    Env {
        _tmp: tmp,
        root,
        busy: BusyRegistry::default(),
        seen: Arc::new(Mutex::new(Vec::new())),
        cwds: Arc::new(Mutex::new(Vec::new())),
    }
}

impl Env {
    fn manager(&self, entries: Vec<ComponentEntry>) -> ComponentManager<HttpFetch, FakeLaunch> {
        self.manager_with(entries, None)
    }

    fn manager_with(
        &self,
        entries: Vec<ComponentEntry>,
        on_probe: Option<OnProbe>,
    ) -> ComponentManager<HttpFetch, FakeLaunch> {
        ComponentManager::new(
            self.root.clone(),
            Manifest { components: entries },
            "3.0.0",
            HttpFetch::for_tests(),
            FakeLaunch {
                pointer: self.root.join("components").join("tool").join("pointer.json"),
                seen: self.seen.clone(),
                cwds: self.cwds.clone(),
                on_probe,
            },
            self.busy.clone(),
        )
    }

    /// Install `version` from a fresh local server.
    async fn install(&self, version: &str) -> ComponentStatus {
        let bytes = good_zip(version);
        let base = serve(vec![("/t.zip", Route::Full(bytes.clone()))]).await;
        self.manager(vec![entry(version, format!("{base}/t.zip"), &bytes)])
            .update("tool", &CancellationToken::new())
            .await
            .unwrap()
    }

    fn snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        fn walk(dir: &Path, base: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            let Ok(rd) = std::fs::read_dir(dir) else { return };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, base, out);
                } else {
                    let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
                    out.insert(rel, std::fs::read(&p).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.root, &self.root, &mut out);
        out
    }

    fn version_dir(&self, v: &str) -> PathBuf {
        self.root.join("components").join("tool").join(v)
    }

    fn pointer_path(&self) -> PathBuf {
        self.root.join("components/tool/pointer.json")
    }

    fn tmp_entries(&self) -> usize {
        std::fs::read_dir(self.root.join("components/.tmp")).map(|r| r.count()).unwrap_or(0)
    }
}

// ---------- install, version from the manifest ----------

#[tokio::test]
async fn first_install_stores_files_and_takes_the_version_from_the_manifest() {
    let e = env();
    let st = e.install("1.0.0").await;
    assert_eq!(st.installed.as_deref(), Some("1.0.0"));
    assert_eq!(st.previous, None);
    assert_eq!(std::fs::read(e.version_dir("1.0.0").join("tool.exe")).unwrap(), b"exe 1.0.0");
    assert_eq!(std::fs::read(e.version_dir("1.0.0").join("lib.dll")).unwrap(), b"dll");
    // The exe's own content says nothing about versions; the manifest's wins.
    let m = e.manager(vec![entry("1.0.0", "https://x/y".into(), b"")]);
    let r = m.resolve("tool").unwrap();
    assert_eq!(r.source, Source::Downloaded);
    assert_eq!(r.version.as_deref(), Some("1.0.0"));
    assert_eq!(r.path, e.version_dir("1.0.0").join("tool.exe"));
}

#[tokio::test]
async fn update_keeps_the_prior_version_and_prunes_older_ones() {
    let e = env();
    e.install("1.0.0").await;
    e.install("2.0.0").await;
    let st = e.install("3.0.0").await;
    assert_eq!(st.installed.as_deref(), Some("3.0.0"));
    assert_eq!(st.previous.as_deref(), Some("2.0.0"));
    assert!(e.version_dir("3.0.0").join("tool.exe").is_file());
    assert!(e.version_dir("2.0.0").join("tool.exe").is_file());
    assert!(!e.version_dir("1.0.0").exists(), "only one prior version is kept");
}

#[tokio::test]
async fn test_run_happens_before_the_switch_in_the_new_folder() {
    let e = env();
    e.install("1.0.0").await;
    let pointer_v1 = std::fs::read_to_string(e.pointer_path()).unwrap();
    e.install("2.0.0").await;
    let seen = e.seen.lock().unwrap().clone();
    let (exe, pointer_then) = seen.last().unwrap();
    assert_eq!(exe, &e.version_dir("2.0.0").join("tool.exe"));
    assert_eq!(pointer_then.as_deref(), Some(pointer_v1.as_str()), "pointer still old at test run");
    assert_eq!(seen[0].1, None, "first install: no pointer at test run");
}

/// F4: the test run starts in the folder of the new version.
#[tokio::test]
async fn test_run_starts_in_the_version_folder() {
    let e = env();
    e.install("1.0.0").await;
    assert_eq!(e.cwds.lock().unwrap().last().unwrap(), &e.version_dir("1.0.0"));
}

// ---------- failures leave the previous version intact ----------

async fn expect_failure_leaves_store_intact(
    route: Route,
    tweak: impl FnOnce(&mut ComponentEntry),
    bytes_for_entry: Vec<u8>,
) -> ComponentError {
    let e = env();
    e.install("1.0.0").await;
    let before = e.snapshot();
    let base = serve(vec![("/n.zip", route)]).await;
    let mut ent = entry("2.0.0", format!("{base}/n.zip"), &bytes_for_entry);
    tweak(&mut ent);
    let err = e
        .manager(vec![ent])
        .update("tool", &CancellationToken::new())
        .await
        .expect_err("must fail");
    assert_eq!(e.snapshot(), before, "files and pointer unchanged, no leftovers");
    assert!(!e.version_dir("2.0.0").exists());
    assert_eq!(e.tmp_entries(), 0, "the temp folder is removed");
    err
}

#[tokio::test]
async fn wrong_checksum_is_refused_before_unpacking() {
    let z = good_zip("2.0.0");
    let err = expect_failure_leaves_store_intact(
        Route::Full(z.clone()),
        |ent| ent.sha256 = "ab".repeat(32),
        z,
    )
    .await;
    assert!(matches!(err, ComponentError::Checksum { .. }), "{err:?}");
}

/// T4: the sum is judged before the archive is looked at: a wrong sum AND a zip-slip name is a
/// checksum error, not an archive error.
#[tokio::test]
async fn wrong_checksum_wins_over_a_hostile_archive() {
    let z = zip_of(&[("tool.exe", b"exe"), ("lib.dll", b"dll"), ("../evil.txt", b"x")]);
    let err = expect_failure_leaves_store_intact(
        Route::Full(z.clone()),
        |ent| ent.sha256 = "ab".repeat(32),
        z,
    )
    .await;
    assert!(matches!(err, ComponentError::Checksum { .. }), "{err:?}");
}

#[tokio::test]
async fn broken_download_is_an_error() {
    let z = good_zip("2.0.0");
    let cut = z[..z.len() / 2].to_vec();
    let err = expect_failure_leaves_store_intact(
        Route::Cut { body: cut, claimed: z.len() },
        |_| {},
        z,
    )
    .await;
    assert!(matches!(err, ComponentError::Network(_)), "{err:?}");
}

#[tokio::test]
async fn body_longer_than_the_manifest_size_is_refused() {
    let z = good_zip("2.0.0");
    let mut long = z.clone();
    long.extend_from_slice(&[0u8; 5000]);
    let err = expect_failure_leaves_store_intact(Route::Full(long), |_| {}, z).await;
    assert_eq!(err, ComponentError::TooLarge);
}

/// T1: no Content-Length, so only the count of received bytes can stop an endless body.
#[tokio::test]
async fn chunked_body_without_length_is_stopped_at_the_size_limit() {
    let z = good_zip("2.0.0");
    let mut long = z.clone();
    long.extend_from_slice(&[0u8; 5000]);
    let err = expect_failure_leaves_store_intact(Route::Chunked(long), |_| {}, z).await;
    assert_eq!(err, ComponentError::TooLarge);
}

#[tokio::test]
async fn missing_server_file_is_an_error() {
    let z = good_zip("2.0.0");
    let err = expect_failure_leaves_store_intact(
        Route::Full(z.clone()),
        |ent| ent.url = ent.url.replace("/n.zip", "/nope.zip"),
        z,
    )
    .await;
    assert!(matches!(err, ComponentError::Network(_)), "{err:?}");
}

#[tokio::test]
async fn zip_slip_entries_are_refused() {
    for evil in ["../evil.txt", "/abs_evil.txt", "..\\evil.txt", "sub/../../evil.txt", "C:/evil.txt"] {
        let z = zip_of(&[("tool.exe", b"exe"), ("lib.dll", b"dll"), (evil, b"x")]);
        let err = expect_failure_leaves_store_intact(Route::Full(z.clone()), |_| {}, z).await;
        assert!(matches!(err, ComponentError::UnsafeArchive(_)), "{evil}: {err:?}");
    }
}

/// T7: Windows names in an archive: device names with superscript digits, console handles, UNC,
/// data streams.
#[tokio::test]
async fn windows_special_names_in_an_archive_are_refused() {
    for evil in [
        "COM\u{b9}.txt",
        "lpt\u{b2}",
        "CONIN$",
        "sub/CONOUT$",
        "tool.exe::$DATA",
        "x.txt:stream",
        "\\\\server\\share\\x.txt",
        "//server/share/x.txt",
    ] {
        let z = zip_of(&[("tool.exe", b"exe"), ("lib.dll", b"dll"), (evil, b"x")]);
        let err = expect_failure_leaves_store_intact(Route::Full(z.clone()), |_| {}, z).await;
        assert!(matches!(err, ComponentError::UnsafeArchive(_)), "{evil}: {err:?}");
    }
}

#[test]
fn safe_rel_path_refuses_every_windows_device_and_stream_form() {
    for bad in [
        "COM\u{b9}", "COM\u{b2}", "COM\u{b3}", "LPT\u{b9}", "LPT\u{b2}", "LPT\u{b3}", "com\u{b9}.txt",
        "CONIN$", "CONOUT$", "conout$.log", "a/CONIN$", "COM1", "lpt9.log", "NUL", "a/aux.x", "con",
        "\\\\server\\share\\x", "//server/share/x", "\\\\?\\C:\\x", "a.txt::$DATA", "a.txt:stream",
        "C:x.txt", "x.", "x ", "../x", "a/../b", "",
    ] {
        assert!(safe_rel_path(bad).is_none(), "{bad:?} must be refused");
    }
    for good in ["tool.exe", "bin/tool.exe", "dir\\x.dll", "com.txt", "comet.dll", "lpt.dll", "my.COM"] {
        assert!(safe_rel_path(good).is_some(), "{good:?} must be allowed");
    }
}

/// T7: a link entry (unix mode S_IFLNK) is refused.
#[tokio::test]
async fn symlink_entry_in_an_archive_is_refused() {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    w.start_file("tool.exe", opts).unwrap();
    w.write_all(b"exe").unwrap();
    w.start_file("lib.dll", opts).unwrap();
    w.write_all(b"dll").unwrap();
    w.add_symlink("link.txt", "tool.exe", opts).unwrap();
    let z = w.finish().unwrap().into_inner();
    let err = expect_failure_leaves_store_intact(Route::Full(z.clone()), |_| {}, z).await;
    match err {
        ComponentError::UnsafeArchive(m) => assert!(m.contains("link"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn zip_slip_writes_nothing_outside_the_store() {
    let e = env();
    let z = zip_of(&[("tool.exe", b"exe"), ("lib.dll", b"dll"), ("../../evil.txt", b"x")]);
    let base = serve(vec![("/n.zip", Route::Full(z.clone()))]).await;
    let m = e.manager(vec![entry("1.0.0", format!("{base}/n.zip"), &z)]);
    let err = m.update("tool", &CancellationToken::new()).await.unwrap_err();
    assert!(matches!(err, ComponentError::UnsafeArchive(_)), "{err:?}");
    for p in [
        e.root.join("evil.txt"),
        e.root.join("components").join("evil.txt"),
        e.root.parent().unwrap().join("evil.txt"),
    ] {
        assert!(!p.exists(), "{}", p.display());
    }
    assert!(e.snapshot().is_empty());
}

#[tokio::test]
async fn archive_without_a_declared_file_is_refused() {
    let z = zip_of(&[("tool.exe", b"exe")]);
    let err = expect_failure_leaves_store_intact(Route::Full(z.clone()), |_| {}, z).await;
    assert!(matches!(err, ComponentError::MissingFile(_)), "{err:?}");
}

#[tokio::test]
async fn failed_test_run_does_not_switch() {
    let z = zip_of(&[("tool.exe", b"BROKEN"), ("lib.dll", b"dll")]);
    let err = expect_failure_leaves_store_intact(Route::Full(z.clone()), |_| {}, z).await;
    assert!(matches!(err, ComponentError::ProbeFailed(_)), "{err:?}");
}

// ---------- cancel ----------

#[tokio::test]
async fn cancel_during_download_leaves_the_previous_version() {
    let e = env();
    e.install("1.0.0").await;
    let before = e.snapshot();
    let base = serve(vec![("/n.zip", Route::Hang)]).await;
    let z = good_zip("2.0.0");
    let mut ent = entry("2.0.0", format!("{base}/n.zip"), &z);
    ent.size = 1_000_000; // the server promises 100 000 bytes and stalls after 10
    let m = e.manager(vec![ent]);
    let token = CancellationToken::new();
    let t = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        t.cancel();
    });
    let r = tokio::time::timeout(Duration::from_secs(20), m.update("tool", &token))
        .await
        .expect("cancel must stop the download");
    assert_eq!(r.unwrap_err(), ComponentError::Cancelled);
    assert_eq!(e.snapshot(), before);
    assert_eq!(e.tmp_entries(), 0);
}

/// T3: the token is cancelled right at `stage`; the previous version, the pointer and the folders
/// stay as they were and the temp folder is gone.
async fn cancel_at(stage: Stage) {
    let e = env();
    e.install("1.0.0").await;
    let before = e.snapshot();
    let z = good_zip("2.0.0");
    let base = serve(vec![("/n.zip", Route::Full(z.clone()))]).await;
    let token = CancellationToken::new();
    let t = token.clone();
    let m = e
        .manager(vec![entry("2.0.0", format!("{base}/n.zip"), &z)])
        .with_checkpoint(move |s| {
            if s == stage {
                t.cancel();
            }
        });
    let err = m.update("tool", &token).await.unwrap_err();
    assert_eq!(err, ComponentError::Cancelled, "cancel at {stage:?}");
    assert_eq!(e.snapshot(), before, "cancel at {stage:?}");
    assert!(!e.version_dir("2.0.0").exists(), "cancel at {stage:?}");
    assert_eq!(e.tmp_entries(), 0, "cancel at {stage:?}");
    assert!(!e.busy.is_busy("tool"), "the hold is released");
}

#[tokio::test]
async fn cancel_between_download_and_unpacking_changes_nothing() {
    cancel_at(Stage::Downloaded).await;
}

#[tokio::test]
async fn cancel_after_unpacking_before_the_test_run_changes_nothing() {
    cancel_at(Stage::Unpacked).await;
    cancel_at(Stage::Placed).await;
}

#[tokio::test]
async fn cancel_after_the_test_run_before_the_switch_changes_nothing() {
    cancel_at(Stage::Probed).await;
}

// ---------- same-version folder set aside ----------

/// 1.0.0 and 2.0.0 stored; 2.0.0 lost its exe (so an update is not skipped) and has a marker file.
async fn store_with_a_damaged_current(e: &Env) {
    e.install("1.0.0").await;
    e.install("2.0.0").await;
    std::fs::write(e.version_dir("2.0.0").join("marker.txt"), b"mine").unwrap();
    std::fs::remove_file(e.version_dir("2.0.0").join("tool.exe")).unwrap();
}

/// T5: a failure puts the set-aside folder of the same version back.
#[tokio::test]
async fn failed_update_of_the_same_version_puts_the_old_folder_back() {
    let e = env();
    store_with_a_damaged_current(&e).await;
    let pointer = std::fs::read_to_string(e.pointer_path()).unwrap();
    let z = zip_of(&[("tool.exe", b"BROKEN"), ("lib.dll", b"dll")]);
    let base = serve(vec![("/n.zip", Route::Full(z.clone()))]).await;
    let err = e
        .manager(vec![entry("2.0.0", format!("{base}/n.zip"), &z)])
        .update("tool", &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(matches!(err, ComponentError::ProbeFailed(_)), "{err:?}");
    assert_eq!(std::fs::read(e.version_dir("2.0.0").join("marker.txt")).unwrap(), b"mine");
    assert!(!e.version_dir("2.0.0").join("tool.exe").exists());
    assert_eq!(std::fs::read_to_string(e.pointer_path()).unwrap(), pointer);
    assert_eq!(e.tmp_entries(), 0);
}

/// T5: when putting back is impossible the error says so, and the set-aside folder is not deleted
/// (it is not in the temp folder, so nothing drops it).
#[tokio::test]
async fn when_the_old_folder_cannot_be_put_back_it_is_kept_and_reported() {
    let e = env();
    store_with_a_damaged_current(&e).await;
    let z = good_zip("2.0.0");
    let base = serve(vec![("/n.zip", Route::Full(z.clone()))]).await;
    let token = CancellationToken::new();
    let t = token.clone();
    let blocked = e.version_dir("2.0.0");
    let m = e
        .manager(vec![entry("2.0.0", format!("{base}/n.zip"), &z)])
        .with_checkpoint(move |s| match s {
            Stage::Probed => t.cancel(),
            // Something fills the place of the version just before it is put back.
            Stage::Restoring => {
                std::fs::create_dir_all(&blocked).unwrap();
                std::fs::write(blocked.join("blocker.txt"), b"x").unwrap();
            }
            _ => {}
        });
    let err = m.update("tool", &token).await.unwrap_err();
    match err {
        ComponentError::RestoreFailed { version, kept_at } => {
            assert_eq!(version, "2.0.0");
            assert_eq!(std::fs::read(Path::new(&kept_at).join("marker.txt")).unwrap(), b"mine");
        }
        other => panic!("{other:?}"),
    }
}

// ---------- two operations on one component ----------

#[tokio::test]
async fn second_operation_on_a_component_being_updated_is_busy() {
    let e = env();
    e.install("1.0.0").await;
    let base = serve(vec![("/n.zip", Route::Hang)]).await;
    let z = good_zip("2.0.0");
    let mut ent = entry("2.0.0", format!("{base}/n.zip"), &z);
    ent.size = 1_000_000;
    let m = e.manager(vec![ent]);
    let token = CancellationToken::new();
    let first = m.update("tool", &token);
    tokio::pin!(first);
    tokio::select! {
        _ = &mut first => panic!("the first update must still be downloading"),
        _ = tokio::time::sleep(Duration::from_millis(300)) => {}
    }
    assert!(matches!(
        m.update("tool", &CancellationToken::new()).await.unwrap_err(),
        ComponentError::Busy(_)
    ));
    assert!(matches!(m.rollback("tool").await.unwrap_err(), ComponentError::Busy(_)));
    assert!(matches!(m.busy_guard("tool"), Err(ComponentError::Busy(_))));
    token.cancel();
    assert_eq!(first.await.unwrap_err(), ComponentError::Cancelled);
    assert!(!e.busy.is_busy("tool"));
}

/// ADR rule: once an update has started nobody can take the component (hold is refused), so the
/// switch never happens under a running job.
#[tokio::test]
async fn a_job_cannot_take_a_component_that_is_being_updated() {
    let e = env();
    e.install("1.0.0").await;
    let z = good_zip("2.0.0");
    let base = serve(vec![("/n.zip", Route::Full(z.clone()))]).await;
    let busy = e.busy.clone();
    let refused = Arc::new(AtomicBool::new(false));
    let flag = refused.clone();
    let on_probe: OnProbe = Arc::new(move || {
        flag.store(matches!(busy.hold("tool"), Err(ComponentError::Busy(_))), AtomicOrdering::SeqCst);
    });
    let m = e.manager_with(vec![entry("2.0.0", format!("{base}/n.zip"), &z)], Some(on_probe));
    m.update("tool", &CancellationToken::new()).await.unwrap();
    assert!(refused.load(AtomicOrdering::SeqCst), "hold during an update must be refused");
    assert!(!e.busy.is_busy("tool"));
}

/// If a holder got in anyway, the switch (and the prune) are refused: the check is made again right
/// before the pointer is written.
#[tokio::test]
async fn switch_is_refused_when_a_holder_is_found_before_the_pointer_is_written() {
    let e = env();
    e.install("1.0.0").await;
    let before = e.snapshot();
    let z = good_zip("2.0.0");
    let base = serve(vec![("/n.zip", Route::Full(z.clone()))]).await;
    let busy = e.busy.clone();
    let slot: Arc<Mutex<Option<BusyGuard>>> = Arc::new(Mutex::new(None));
    let slot2 = slot.clone();
    let on_probe: OnProbe = Arc::new(move || {
        *slot2.lock().unwrap() = Some(busy.inject_holder_for_test("tool"));
    });
    let m = e.manager_with(vec![entry("2.0.0", format!("{base}/n.zip"), &z)], Some(on_probe));
    let err = m.update("tool", &CancellationToken::new()).await.unwrap_err();
    assert!(matches!(err, ComponentError::Busy(_)), "{err:?}");
    assert_eq!(e.snapshot(), before);
    slot.lock().unwrap().take();
    assert!(!e.busy.is_busy("tool"));
}

/// F1: cancelling update_all stops every component of it.
#[tokio::test]
async fn cancelling_update_all_cancels_all_its_components() {
    let e = env();
    let base = serve(vec![("/n.zip", Route::Hang)]).await;
    let z = good_zip("1.0.0");
    let mut a = entry("1.0.0", format!("{base}/n.zip"), &z);
    a.size = 1_000_000;
    a.name = "alpha".to_string();
    let mut b = a.clone();
    b.name = "tool".to_string();
    let m = e.manager(vec![a, b]);
    let token = CancellationToken::new();
    let t = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        t.cancel();
    });
    let results = tokio::time::timeout(Duration::from_secs(20), m.update_all(&token)).await.unwrap();
    assert_eq!(results.len(), 2);
    for (name, r) in results {
        assert_eq!(r.unwrap_err(), ComponentError::Cancelled, "{name}");
    }
}

// ---------- one cancel token per operation ----------

#[test]
fn cancel_by_name_stops_only_that_operation() {
    let ops = Operations::default();
    let app = CancellationToken::new();
    let a = ops.begin(&app, &["a"]).unwrap();
    let b = ops.begin(&app, &["b"]).unwrap();
    assert!(!ops.cancel("zzz"), "nothing runs under that name");
    assert!(ops.cancel("a"));
    assert!(a.token().is_cancelled());
    assert!(!b.token().is_cancelled(), "another component's operation goes on");
    assert!(!app.is_cancelled(), "the app-wide token is not touched");
}

#[test]
fn an_operation_that_ended_cannot_be_cancelled_and_its_name_is_free() {
    let ops = Operations::default();
    let app = CancellationToken::new();
    let a = ops.begin(&app, &["a"]).unwrap();
    assert!(matches!(ops.begin(&app, &["a"]), Err(ComponentError::Busy(_))), "one operation per name");
    drop(a);
    assert!(!ops.cancel("a"));
    assert!(ops.begin(&app, &["a"]).is_ok());
}

#[test]
fn cancelling_a_batch_cancels_every_component_of_it_and_the_app_cancels_all() {
    let ops = Operations::default();
    let app = CancellationToken::new();
    let batch = ops.begin(&app, &["x", "y"]).unwrap();
    let other = ops.begin(&app, &["z"]).unwrap();
    assert!(ops.cancel("y"));
    assert!(batch.token().is_cancelled());
    assert!(!other.token().is_cancelled());
    app.cancel();
    assert!(other.token().is_cancelled(), "leaving the app cancels every operation");
}

// ---------- temp folders of crashed runs ----------

fn make_orphans(e: &Env) -> (PathBuf, PathBuf, PathBuf) {
    let tmp = e.root.join("components/.tmp");
    let orphan = tmp.join("dl-1-orphan");
    let mine = tmp.join(format!("dl-{}-running", std::process::id()));
    let foreign = tmp.join("something-else");
    for d in [&orphan, &mine, &foreign] {
        std::fs::create_dir_all(d.join("unpacked")).unwrap();
        std::fs::write(d.join("payload"), b"x").unwrap();
    }
    (orphan, mine, foreign)
}

/// F2: an update removes what a crashed run left, but not the folder of a run of this process
/// (another component may be updating right now) and not things that are not ours.
#[tokio::test]
async fn update_sweeps_orphaned_temp_folders() {
    let e = env();
    let (orphan, mine, foreign) = make_orphans(&e);
    e.install("1.0.0").await;
    assert!(!orphan.exists(), "an orphan of a dead run is removed");
    assert!(mine.exists(), "a folder of this process may belong to a running update");
    assert!(foreign.exists(), "only dl-* folders are touched");
}

#[tokio::test]
async fn sweep_orphans_at_start_removes_the_same() {
    let e = env();
    let (orphan, mine, foreign) = make_orphans(&e);
    e.manager(vec![]).sweep_orphans().await;
    assert!(!orphan.exists());
    assert!(mine.exists());
    assert!(foreign.exists());
}

// ---------- reinstall, pointer ----------

/// F6: installing the same version again (its file was gone) does not forget the previous one.
#[tokio::test]
async fn reinstalling_the_current_version_keeps_the_previous() {
    let e = env();
    e.install("1.0.0").await;
    e.install("2.0.0").await;
    std::fs::remove_file(e.version_dir("2.0.0").join("tool.exe")).unwrap();
    let st = e.install("2.0.0").await;
    assert_eq!(st.installed.as_deref(), Some("2.0.0"));
    assert_eq!(st.previous.as_deref(), Some("1.0.0"));
    assert!(e.version_dir("1.0.0").join("tool.exe").is_file(), "the previous version is not pruned");
}

/// Card 116: a program that is there but does not start is downloaded anew when asked to; a plain
/// update of the same version downloads nothing.
#[tokio::test]
async fn redownload_replaces_a_damaged_file_of_the_current_version() {
    let e = env();
    e.install("1.0.0").await;
    let exe = e.version_dir("1.0.0").join("tool.exe");
    let good = std::fs::read(&exe).unwrap();
    std::fs::write(&exe, b"damaged").unwrap();

    e.install("1.0.0").await;
    assert_eq!(std::fs::read(&exe).unwrap(), b"damaged");

    let bytes = good_zip("1.0.0");
    let base = serve(vec![("/t.zip", Route::Full(bytes.clone()))]).await;
    let st = e
        .manager(vec![entry("1.0.0", format!("{base}/t.zip"), &bytes)])
        .redownload("tool", &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(st.installed.as_deref(), Some("1.0.0"));
    assert_eq!(std::fs::read(&exe).unwrap(), good);
}

/// F7: a damaged pointer is an error (not "nothing installed"), and nothing is pruned.
#[tokio::test]
async fn damaged_pointer_is_an_error_and_prunes_nothing() {
    let e = env();
    e.install("1.0.0").await;
    e.install("2.0.0").await;
    std::fs::write(e.pointer_path(), b"{ this is not json").unwrap();
    let z = good_zip("3.0.0");
    let base = serve(vec![("/n.zip", Route::Full(z.clone()))]).await;
    let m = e.manager(vec![entry("3.0.0", format!("{base}/n.zip"), &z)]);
    assert!(matches!(m.check("tool").await, Err(ComponentError::PointerCorrupt(_))));
    assert!(m.statuses().await[0].error.is_some());
    assert!(matches!(m.rollback("tool").await, Err(ComponentError::PointerCorrupt(_))));
    assert!(e.version_dir("1.0.0").is_dir() && e.version_dir("2.0.0").is_dir());
    // An update repairs the pointer, but removes no folder it cannot account for.
    let st = m.update("tool", &CancellationToken::new()).await.unwrap();
    assert_eq!(st.installed.as_deref(), Some("3.0.0"));
    assert!(e.version_dir("1.0.0").is_dir(), "no prune after a damaged pointer");
    assert!(e.version_dir("2.0.0").is_dir(), "no prune after a damaged pointer");
}

#[tokio::test]
async fn pointer_has_a_format_version_and_an_unknown_one_is_refused() {
    let e = env();
    e.install("1.0.0").await;
    let text = std::fs::read_to_string(e.pointer_path()).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["version"], 1, "{text}");
    let m = e.manager(vec![entry("1.0.0", "https://x/y".into(), b"")]);
    assert!(m.check("tool").await.is_ok());
    for changed in [
        r#"{"version":2,"current":"1.0.0","previous":null}"#,
        r#"{"current":"1.0.0","previous":null}"#,
    ] {
        std::fs::write(e.pointer_path(), changed).unwrap();
        assert!(matches!(m.check("tool").await, Err(ComponentError::PointerCorrupt(_))), "{changed}");
    }
}

// ---------- rollback ----------

#[tokio::test]
async fn rollback_returns_the_prior_version_and_keeps_one() {
    let e = env();
    e.install("1.0.0").await;
    e.install("2.0.0").await;
    let m = e.manager(vec![entry("2.0.0", "https://x/y".into(), b"")]);
    let st = m.rollback("tool").await.unwrap();
    assert_eq!(st.installed.as_deref(), Some("1.0.0"));
    assert_eq!(st.previous.as_deref(), Some("2.0.0"));
    assert_eq!(m.resolve("tool").unwrap().path, e.version_dir("1.0.0").join("tool.exe"));
    assert!(e.version_dir("2.0.0").join("tool.exe").is_file(), "the replaced one is kept");
    let st = m.rollback("tool").await.unwrap();
    assert_eq!(st.installed.as_deref(), Some("2.0.0"));
}

#[tokio::test]
async fn rollback_without_a_prior_version_is_an_error() {
    let e = env();
    e.install("1.0.0").await;
    let m = e.manager(vec![entry("1.0.0", "https://x/y".into(), b"")]);
    let before = e.snapshot();
    assert_eq!(m.rollback("tool").await.unwrap_err(), ComponentError::NoPrevious);
    assert_eq!(e.snapshot(), before);
}

#[tokio::test]
async fn incompatible_component_is_not_installed() {
    let e = env();
    let z = good_zip("1.0.0");
    let mut ent = entry("1.0.0", "http://127.0.0.1:1/x.zip".into(), &z);
    ent.min_app_version = Some("99.0.0".to_string());
    let m = e.manager(vec![ent]);
    assert!(!m.check("tool").await.unwrap().compatible);
    let err = m.update("tool", &CancellationToken::new()).await.unwrap_err();
    assert!(matches!(err, ComponentError::Incompatible { .. }), "{err:?}");
}

#[tokio::test]
async fn unknown_component_name_is_refused() {
    let e = env();
    let m = e.manager(vec![]);
    let err = m.update("../etc", &CancellationToken::new()).await.unwrap_err();
    assert!(matches!(err, ComponentError::Unknown(_)), "{err:?}");
    assert!(matches!(m.rollback("nope").await.unwrap_err(), ComponentError::Unknown(_)));
}

#[tokio::test]
async fn update_all_goes_on_after_one_failure() {
    let e = env();
    let good = good_zip("1.0.0");
    let base = serve(vec![("/good.zip", Route::Full(good.clone()))]).await;
    let mut a = entry("1.0.0", format!("{base}/good.zip"), &good);
    a.name = "alpha".to_string();
    let b = entry("1.0.0", format!("{base}/missing.zip"), &good);
    let m = e.manager(vec![b, a]);
    let results = m.update_all(&CancellationToken::new()).await;
    assert_eq!(results.len(), 2);
    let get = |n: &str| results.iter().find(|(k, _)| k == n).unwrap().1.clone();
    assert!(get("alpha").is_ok());
    assert!(get("tool").is_err());
}

// ---------- busy ----------

#[tokio::test]
async fn busy_component_is_not_switched_or_rolled_back() {
    let e = env();
    e.install("1.0.0").await;
    e.install("2.0.0").await;
    let before = e.snapshot();
    let z = good_zip("3.0.0");
    let base = serve(vec![("/n.zip", Route::Full(z.clone()))]).await;
    let m = e.manager(vec![entry("3.0.0", format!("{base}/n.zip"), &z)]);
    let guard = m.busy_guard("tool").unwrap();
    assert!(m.check("tool").await.unwrap().busy);
    assert!(matches!(
        m.update("tool", &CancellationToken::new()).await.unwrap_err(),
        ComponentError::Busy(_)
    ));
    assert!(matches!(m.rollback("tool").await.unwrap_err(), ComponentError::Busy(_)));
    assert_eq!(e.snapshot(), before);
    drop(guard);
    assert!(!m.check("tool").await.unwrap().busy);
    assert_eq!(
        m.update("tool", &CancellationToken::new()).await.unwrap().installed.as_deref(),
        Some("3.0.0")
    );
}

/// F8: the order for a job is `busy_guard` first, then `resolve`; while the guard is held the file
/// that `resolve` returned cannot be switched away.
#[tokio::test]
async fn guard_first_then_resolve_keeps_the_resolved_file_in_place() {
    let e = env();
    e.install("1.0.0").await;
    let z = good_zip("2.0.0");
    let base = serve(vec![("/n.zip", Route::Full(z.clone()))]).await;
    let m = e.manager(vec![entry("2.0.0", format!("{base}/n.zip"), &z)]);
    let guard = m.busy_guard("tool").unwrap();
    let path = m.resolve("tool").unwrap().path;
    assert!(matches!(
        m.update("tool", &CancellationToken::new()).await.unwrap_err(),
        ComponentError::Busy(_)
    ));
    assert!(matches!(m.rollback("tool").await.unwrap_err(), ComponentError::Busy(_)));
    assert!(path.is_file(), "still there while the job runs");
    assert_eq!(std::fs::read(&path).unwrap(), b"exe 1.0.0");
    drop(guard);
    m.update("tool", &CancellationToken::new()).await.unwrap();
}

// ---------- choosing the source ----------

fn file_in(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, b"x").unwrap();
    p
}

fn with_hints(e: &Env, hints: SourceHints) -> ComponentManager<HttpFetch, FakeLaunch> {
    e.manager(vec![entry("1.0.0", "https://x/y".into(), b"")])
        .with_hints(Box::new(move |_| hints.clone()))
}

#[tokio::test]
async fn bundled_newer_than_downloaded_wins() {
    let e = env();
    e.install("2026.03.17").await;
    let bundled = file_in(&e.root, "bundled.exe");
    let m = with_hints(&e, SourceHints {
        bundled: Some(Bundled { version: "2026.10.2".into(), path: bundled.clone() }),
        ..Default::default()
    });
    let r = m.resolve("tool").unwrap();
    assert_eq!((r.source, r.path, r.version.as_deref()), (Source::Bundled, bundled, Some("2026.10.2")));
}

#[tokio::test]
async fn downloaded_newer_than_bundled_wins_and_a_tie_goes_to_bundled() {
    let e = env();
    e.install("1.10.0").await;
    let bundled = file_in(&e.root, "bundled.exe");
    let older = with_hints(&e, SourceHints {
        bundled: Some(Bundled { version: "1.9.0".into(), path: bundled.clone() }),
        ..Default::default()
    });
    assert_eq!(older.resolve("tool").unwrap().source, Source::Downloaded);
    let tie = with_hints(&e, SourceHints {
        bundled: Some(Bundled { version: "1.10.0".into(), path: bundled }),
        ..Default::default()
    });
    assert_eq!(tie.resolve("tool").unwrap().source, Source::Bundled);
}

#[tokio::test]
async fn manual_path_always_wins() {
    let e = env();
    e.install("9.0.0").await;
    let manual = file_in(&e.root, "mine.exe");
    let bundled = file_in(&e.root, "bundled.exe");
    let m = with_hints(&e, SourceHints {
        manual: Some(manual.clone()),
        bundled: Some(Bundled { version: "99.0.0".into(), path: bundled }),
        ..Default::default()
    });
    let r = m.resolve("tool").unwrap();
    assert_eq!((r.source, r.path), (Source::Manual, manual));
    // A manual path that is not a file is not used.
    let gone = with_hints(&e, SourceHints { manual: Some(e.root.join("gone.exe")), ..Default::default() });
    assert_eq!(gone.resolve("tool").unwrap().source, Source::Downloaded);
}

/// F9: what the window gets does not tell whether a file exists at the path from the settings.
#[tokio::test]
async fn status_does_not_reveal_whether_the_manual_file_exists() {
    let e = env();
    e.install("1.0.0").await;
    let gone = with_hints(&e, SourceHints { manual: Some(e.root.join("gone.exe")), ..Default::default() });
    let there = with_hints(&e, SourceHints {
        manual: Some(file_in(&e.root, "mine.exe")),
        ..Default::default()
    });
    let (a, b) = (gone.check("tool").await.unwrap(), there.check("tool").await.unwrap());
    assert_eq!(a.source, Some(Source::Manual));
    assert_eq!(a, b, "the same answer whether the file is there or not");
    assert_eq!(a.active_version, None);
}

#[tokio::test]
async fn old_bin_file_is_used_only_when_nothing_else_exists() {
    let e = env();
    let legacy = file_in(&e.root, "yt.exe");
    let hints = SourceHints { legacy: Some(legacy.clone()), ..Default::default() };
    let r = with_hints(&e, hints.clone()).resolve("tool").unwrap();
    assert_eq!((r.source, r.path, r.version), (Source::Legacy, legacy, None));
    e.install("1.0.0").await;
    assert_eq!(with_hints(&e, hints).resolve("tool").unwrap().source, Source::Downloaded);
    let nothing = env();
    assert_eq!(with_hints(&nothing, SourceHints::default()).resolve("tool"), None);
}

#[test]
fn versions_compare_as_dotted_numbers() {
    use std::cmp::Ordering::*;
    assert_eq!(version_cmp("1.10", "1.9"), Greater);
    assert_eq!(version_cmp("2026.03.17", "2026.10.2"), Less);
    assert_eq!(version_cmp("1.0", "1.0.0"), Equal);
    assert_eq!(version_cmp("3.0.1", "3.0.0"), Greater);
}

// ---------- the manifest ----------

fn manifest_json(sha: &str, url: &str, files: &str, entry: &str, size: u64) -> String {
    format!(
        r#"{{"schema_version":1,"components":[{{"name":"yt-dlp","version":"2026.03.17","url":"{url}","size":{size},"sha256":"{sha}","files":{files},"entry":"{entry}","probe_args":["--version"]}}]}}"#
    )
}

const GOOD_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/download/2026.03.17/yt-dlp.exe";

#[test]
fn manifest_accepts_a_complete_entry() {
    let ok = manifest_json(&"ab".repeat(32), GOOD_URL, r#"["yt-dlp.exe"]"#, "yt-dlp.exe", 10);
    let m = Manifest::parse(&ok).unwrap();
    assert_eq!(m.get("yt-dlp").unwrap().version, "2026.03.17");
}

#[test]
fn empty_or_malformed_checksum_is_a_manifest_error() {
    for bad in ["", "   ", "abc", &"zz".repeat(32), &"ab".repeat(31)] {
        let j = manifest_json(bad, GOOD_URL, r#"["yt-dlp.exe"]"#, "yt-dlp.exe", 10);
        assert!(matches!(Manifest::parse(&j), Err(ComponentError::Manifest(_))), "sum {bad:?}");
    }
}

/// F4: the test run needs arguments that make the tool exit by itself.
#[test]
fn missing_or_empty_probe_args_is_a_manifest_error() {
    let sum = "ab".repeat(32);
    let without = format!(
        r#"{{"schema_version":1,"components":[{{"name":"t","version":"1","url":"{GOOD_URL}","size":10,"sha256":"{sum}","files":["a.exe"],"entry":"a.exe"}}]}}"#
    );
    let empty = without.replace(r#""entry":"a.exe""#, r#""entry":"a.exe","probe_args":[]"#);
    for j in [without, empty] {
        match Manifest::parse(&j) {
            Err(ComponentError::Manifest(m)) => assert!(m.contains("probe_args"), "{m}"),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn manifest_refuses_moving_urls_plain_http_zero_size_and_unsafe_files() {
    let s = "ab".repeat(32);
    let cases = [
        manifest_json(&s, "https://x.org/releases/latest/download/a.exe", r#"["a.exe"]"#, "a.exe", 10),
        manifest_json(&s, "http://x.org/a.exe", r#"["a.exe"]"#, "a.exe", 10),
        manifest_json(&s, GOOD_URL, r#"["a.exe"]"#, "a.exe", 0),
        manifest_json(&s, GOOD_URL, r#"["../a.exe"]"#, "../a.exe", 10),
        manifest_json(&s, GOOD_URL, r#"["/a.exe"]"#, "/a.exe", 10),
        manifest_json(&s, GOOD_URL, r#"["a.exe"]"#, "b.exe", 10),
        manifest_json(&s, GOOD_URL, r#"[]"#, "a.exe", 10),
    ];
    for j in cases {
        assert!(matches!(Manifest::parse(&j), Err(ComponentError::Manifest(_))), "{j}");
    }
}

/// Build rule: the manifest file in the sources, read as it is, must pass every rule — so an entry
/// added later with an empty sum breaks `cargo test` (and CI), not a user's download. The file has
/// entries since card 112; the test checks every one of them.
#[test]
fn manifest_in_the_sources_has_no_empty_sums() {
    let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/components.manifest.json"))
        .unwrap();
    Manifest::parse(&raw).expect("components.manifest.json breaks the manifest rules");
    let _ = Manifest::embedded();
}

/// Card 118: the license fields are part of an entry; the real manifest fills them for every entry.
#[test]
fn manifest_entries_carry_license_fields() {
    for c in &Manifest::embedded().components {
        let name = &c.name;
        assert!(c.license.as_deref().is_some_and(|s| !s.is_empty()), "{name}: license");
        assert!(c.license_file.as_deref().is_some_and(|s| !s.is_empty()), "{name}: license_file");
        assert!(c.source_url.as_deref().is_some_and(|s| s.starts_with("https://")), "{name}: source_url");
    }
}

// ---------- card 112: the real entries ----------

fn real_entry(name: &str) -> ComponentEntry {
    Manifest::embedded()
        .get(name)
        .unwrap_or_else(|| panic!("components.manifest.json has no entry {name:?}"))
        .clone()
}

/// Card 112: the three components are pinned: a fixed https URL that carries the version, no
/// `latest`, a size, a 64-hex SHA-256, files and a test run.
#[test]
fn real_manifest_pins_ytdlp_deno_and_ffmpeg() {
    for name in ["yt-dlp", "deno", "ffmpeg"] {
        let e = real_entry(name);
        assert!(e.url.starts_with("https://"), "{name}: https");
        assert!(!e.url.to_ascii_lowercase().contains("latest"), "{name}: no latest");
        assert!(e.url.contains(&e.version), "{name}: the URL must carry the version {}", e.version);
        assert!(e.size > 0, "{name}: size");
        assert!(is_sha256(&e.sha256), "{name}: sha256");
        assert!(!e.files.is_empty() && !e.probe_args.is_empty(), "{name}: files and probe_args");
    }
}

/// Card 111 requirement for 112: yt-dlp is tested with its config ignored.
#[test]
fn ytdlp_probe_ignores_user_config() {
    assert_eq!(real_entry("yt-dlp").probe_args, ["--ignore-config", "--version"]);
}

/// The LGPL build brings ffmpeg AND ffprobe (several exe, maybe DLLs); the entry is ffmpeg.
#[test]
fn ffmpeg_entry_ships_ffprobe_too() {
    let e = real_entry("ffmpeg");
    let has = |stem: &str| {
        e.files.iter().any(|f| {
            let base = f.rsplit(['/', '\\']).next().unwrap_or(f).to_ascii_lowercase();
            base == stem || base == format!("{stem}.exe")
        })
    };
    assert!(has("ffmpeg"), "ffmpeg is in files");
    assert!(has("ffprobe"), "ffprobe is in files");
}

/// yt-dlp needs Deno 2.3.0 or newer (wiki EJS); the pinned Deno must not be older.
#[test]
fn pinned_deno_meets_the_ytdlp_engine_minimum() {
    assert_ne!(version_cmp(&real_entry("deno").version, "2.3.0"), Ordering::Less);
}

/// Without a pinned sum an entry is refused: a missing field, `null` and an empty string alike.
/// (Stands in for the signature test of card 112: no OpenPGP crate, see ADR 0005.)
#[test]
fn entry_without_a_pinned_sum_is_refused() {
    let with = |sum_field: &str| {
        format!(
            r#"{{"schema_version":1,"components":[{{"name":"t","version":"1","url":"{GOOD_URL}","size":10,{sum_field}"files":["a.exe"],"entry":"a.exe","probe_args":["-v"]}}]}}"#
        )
    };
    for j in [with(""), with(r#""sha256":null,"#), with(r#""sha256":"","#)] {
        assert!(matches!(Manifest::parse(&j), Err(ComponentError::Manifest(_))), "{j}");
    }
}

/// Every real entry has a pinned sum and a fixed size.
#[test]
fn every_real_entry_has_a_pinned_sum() {
    for e in &Manifest::embedded().components {
        assert!(is_sha256(&e.sha256), "{}: sha256", e.name);
        assert!(e.size > 0, "{}: size", e.name);
    }
}

/// Files in a folder inside the archive (as in the BtbN ffmpeg zip): kept at their path, extra
/// files of the archive (ffplay, LICENSE) are unpacked as plain files and do no harm.
#[tokio::test]
async fn files_inside_a_folder_of_the_archive_are_installed_and_the_entry_is_nested() {
    let e = env();
    let root = "pkg-1/bin";
    let bytes = zip_of(&[
        ("pkg-1/LICENSE.txt", b"lgpl"),
        ("pkg-1/bin/tool.exe", b"exe nested"),
        ("pkg-1/bin/probe.exe", b"probe"),
        ("pkg-1/bin/play.exe", b"play"),
    ]);
    let base = serve(vec![("/t.zip", Route::Full(bytes.clone()))]).await;
    let mut en = entry("1.0.0", format!("{base}/t.zip"), &bytes);
    en.files = vec![format!("{root}/tool.exe"), format!("{root}/probe.exe")];
    en.entry = format!("{root}/tool.exe");
    let st = e.manager(vec![en]).update("tool", &CancellationToken::new()).await.unwrap();
    assert_eq!(st.installed.as_deref(), Some("1.0.0"));
    let dir = e.version_dir("1.0.0");
    assert_eq!(std::fs::read(dir.join("pkg-1/bin/tool.exe")).unwrap(), b"exe nested");
    assert_eq!(std::fs::read(dir.join("pkg-1/bin/probe.exe")).unwrap(), b"probe");
    let mut en2 = entry("1.0.0", "https://x/y".into(), b"");
    en2.entry = format!("{root}/tool.exe");
    en2.files = vec![en2.entry.clone()];
    let resolved = e.manager(vec![en2]).resolve("tool").unwrap();
    assert_eq!(resolved.path, dir.join("pkg-1").join("bin").join("tool.exe"));
}

/// A named file that is not in the folder of the archive is a missing file, not a silent pass.
#[tokio::test]
async fn nested_file_missing_from_the_archive_is_refused() {
    let e = env();
    let bytes = zip_of(&[("pkg-1/bin/tool.exe", b"exe")]);
    let base = serve(vec![("/t.zip", Route::Full(bytes.clone()))]).await;
    let mut en = entry("1.0.0", format!("{base}/t.zip"), &bytes);
    en.files = vec!["pkg-1/bin/tool.exe".into(), "pkg-1/bin/probe.exe".into()];
    en.entry = "pkg-1/bin/tool.exe".into();
    let r = e.manager(vec![en]).update("tool", &CancellationToken::new()).await;
    assert!(matches!(r, Err(ComponentError::MissingFile(_))), "{r:?}");
}

// ---------- adapters ----------

/// T2: plain http is allowed only to loopback and only when the fetcher was built for tests.
#[test]
fn url_allowed_is_https_only_and_loopback_http_only_for_tests() {
    let u = |s: &str| reqwest::Url::parse(s).unwrap();
    assert!(url_allowed(&u("https://example.com/a"), false));
    assert!(url_allowed(&u("https://example.com/a"), true));
    for off_loopback in [
        "http://example.com/a",
        "http://127.0.0.1.evil.com/a",
        "http://localhost.evil.com/a",
        "http://10.0.0.1/a",
        "ftp://127.0.0.1/a",
        "file:///C:/Windows/notepad.exe",
    ] {
        assert!(!url_allowed(&u(off_loopback), true), "{off_loopback}");
        assert!(!url_allowed(&u(off_loopback), false), "{off_loopback}");
    }
    for loopback in ["http://127.0.0.1:8080/a", "http://localhost/a", "http://[::1]:9/a"] {
        assert!(url_allowed(&u(loopback), true), "{loopback}");
        assert!(!url_allowed(&u(loopback), false), "release build: {loopback}");
    }
}

#[tokio::test]
async fn http_fetch_refuses_foreign_schemes_and_plain_http_off_loopback_before_the_network() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("f");
    for url in ["ftp://example.com/a", "file:///C:/Windows/notepad.exe", "http://example.com/a"] {
        for fetch in [HttpFetch::new(), HttpFetch::for_tests()] {
            let r = fetch.download(url, &dest, 100, &CancellationToken::new()).await;
            match r {
                Err(ComponentError::Network(m)) => assert!(m.contains("https"), "{url}: {m}"),
                other => panic!("{url}: {other:?}"),
            }
        }
    }
    assert!(!dest.exists());
}

#[tokio::test]
async fn release_fetch_refuses_even_loopback_http() {
    let z = good_zip("1.0.0");
    let base = serve(vec![("/t.zip", Route::Full(z.clone()))]).await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("f");
    let r = HttpFetch::new().download(&format!("{base}/t.zip"), &dest, 1_000_000, &CancellationToken::new()).await;
    match r {
        Err(ComponentError::Network(m)) => assert!(m.contains("https"), "{m}"),
        other => panic!("{other:?}"),
    }
    assert!(!dest.exists());
    // The same server is fine for the test fetcher.
    HttpFetch::for_tests()
        .download(&format!("{base}/t.zip"), &dest, 1_000_000, &CancellationToken::new())
        .await
        .unwrap();
}

/// T2/T7: a redirect to plain http that is not on the allowed list is a refusal. 127.0.0.2 is
/// loopback for the machine but not on the list, so a followed redirect would be a success.
#[tokio::test]
async fn redirect_to_plain_http_is_refused() {
    let z = good_zip("1.0.0");
    let allowed = serve(vec![("/t.zip", Route::Full(z.clone()))]).await;
    let off_list = serve_at("127.0.0.2", vec![("/t.zip", Route::Full(z.clone()))]).await;
    let redirecting = serve(vec![
        ("/to-off-list", Route::Redirect(format!("{off_list}/t.zip"))),
        ("/to-allowed", Route::Redirect(format!("{allowed}/t.zip"))),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("f");
    let fetch = HttpFetch::for_tests();
    let token = CancellationToken::new();
    // Control: a redirect to an allowed address is followed (the test is not vacuous).
    fetch.download(&format!("{redirecting}/to-allowed"), &dest, 1_000_000, &token).await.unwrap();
    std::fs::remove_file(&dest).unwrap();
    let r = fetch.download(&format!("{redirecting}/to-off-list"), &dest, 1_000_000, &token).await;
    assert!(matches!(r, Err(ComponentError::Network(_))), "{r:?}");
    assert!(!dest.exists());
}

#[test]
fn process_launch_runs_a_program_and_reports_failure() {
    let me = std::env::current_exe().unwrap();
    let here = std::env::current_dir().unwrap();
    ProcessLaunch.probe(&me, &["--list".to_string()], &here, Duration::from_secs(30)).unwrap();
    assert!(ProcessLaunch
        .probe(&me.with_file_name("no-such-program.exe"), &[], &here, Duration::from_secs(5))
        .is_err());
}

fn ignored_test_args(name: &str) -> Vec<String> {
    ["--ignored", "--exact", name].iter().map(|s| s.to_string()).collect()
}

#[test]
#[ignore]
fn probe_child_cwd() {
    let Some(dir) = std::env::var_os("V2T_PROBE_CWD_DIR") else { return };
    let cwd = std::env::current_dir().unwrap();
    std::fs::write(PathBuf::from(dir).join("cwd.txt"), cwd.to_string_lossy().as_bytes()).unwrap();
}

#[test]
#[ignore]
fn probe_tree_descendant() {
    let Some(dir) = std::env::var_os("V2T_PROBE_TREE_DIR") else { return };
    let dir = PathBuf::from(dir);
    // A heartbeat: it keeps changing for as long as this process lives (at most 60 s).
    for n in 0..600u32 {
        let _ = std::fs::write(dir.join("heartbeat"), n.to_string());
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
#[ignore]
fn probe_tree_parent() {
    if std::env::var_os("V2T_PROBE_TREE_DIR").is_none() {
        return;
    }
    std::process::Command::new(std::env::current_exe().unwrap())
        .args(ignored_test_args("components::tests::probe_tree_descendant"))
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_secs(30));
}

/// F4: the test run starts in the folder given to it.
#[test]
fn process_launch_starts_in_the_given_folder() {
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("V2T_PROBE_CWD_DIR", dir.path());
    let me = std::env::current_exe().unwrap();
    ProcessLaunch
        .probe(&me, &ignored_test_args("components::tests::probe_child_cwd"), dir.path(), Duration::from_secs(60))
        .unwrap();
    let got = std::fs::read_to_string(dir.path().join("cwd.txt")).unwrap();
    assert_eq!(
        std::fs::canonicalize(got.trim()).unwrap(),
        std::fs::canonicalize(dir.path()).unwrap()
    );
}

/// F4: a test run that hangs is killed with everything it started, not only the first process.
#[test]
fn probe_timeout_kills_the_whole_process_tree() {
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("V2T_PROBE_TREE_DIR", dir.path());
    let me = std::env::current_exe().unwrap();
    let r = ProcessLaunch.probe(
        &me,
        &ignored_test_args("components::tests::probe_tree_parent"),
        dir.path(),
        Duration::from_secs(8),
    );
    assert!(r.is_err(), "it must time out");
    let beat = dir.path().join("heartbeat");
    assert!(beat.exists(), "the descendant did start");
    std::thread::sleep(Duration::from_millis(500));
    let first = std::fs::read_to_string(&beat).unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(
        std::fs::read_to_string(&beat).unwrap(),
        first,
        "the descendant outlived the timeout (its heartbeat goes on)"
    );
}

// ---------- rename with retries, file modes ----------

/// F5: a rename that fails at first (something holds the target) is tried again.
#[test]
fn rename_is_tried_again_after_a_pause() {
    let dir = tempfile::tempdir().unwrap();
    let (src, dst) = (dir.path().join("src"), dir.path().join("dst"));
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("f"), b"new").unwrap();
    std::fs::create_dir_all(&dst).unwrap();
    std::fs::write(dst.join("old"), b"old").unwrap(); // a non-empty target: rename fails
    let d2 = dst.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        std::fs::remove_dir_all(d2).unwrap();
    });
    rename_retry(&src, &dst).expect("the third try should find the way free");
    t.join().unwrap();
    assert_eq!(std::fs::read(dst.join("f")).unwrap(), b"new");
}

#[test]
fn rename_gives_up_after_three_tries_with_pauses() {
    let dir = tempfile::tempdir().unwrap();
    let started = std::time::Instant::now();
    let r = rename_retry(&dir.path().join("missing"), &dir.path().join("dst"));
    assert!(r.is_err());
    assert!(started.elapsed() >= Duration::from_millis(250), "pauses between tries: {:?}", started.elapsed());
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// F10: the mode from the archive only counts for files the manifest names; the rest is 0o644.
#[test]
fn unpacked_file_modes() {
    // not named in the manifest: never executable, whatever the archive says
    assert_eq!(final_mode(false, false, Some(0o100777)), 0o644);
    assert_eq!(final_mode(false, false, None), 0o644);
    // the entry is always executable
    assert_eq!(final_mode(true, true, Some(0o100644)), 0o755);
    assert_eq!(final_mode(true, true, None), 0o755);
    // another named file: executable only if the archive made it so
    assert_eq!(final_mode(true, false, Some(0o100755)), 0o755);
    assert_eq!(final_mode(true, false, Some(0o100644)), 0o644);
    assert_eq!(final_mode(true, false, None), 0o644);
}

// ---------- card 156: a component of several downloads, tar.bz2, removal ----------

fn tar_bz2_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let enc = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
    let mut tar = tar::Builder::new(enc);
    for (name, data) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, name, *data).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

/// An archive of a program, an archive of a model and a bare model file.
async fn speakers_like(model: &[u8], claimed_sha: Option<String>) -> ComponentEntry {
    let program = tar_bz2_of(&[
        ("top/bin/tool.exe", b"exe"),
        ("top/bin/lib.dll", b"dll"),
        ("top/bin/not-wanted.exe", b"other"),
    ]);
    let base = serve(vec![
        ("/p.tar.bz2", Route::Full(program.clone())),
        ("/m.onnx", Route::Full(model.to_vec())),
    ])
    .await;
    let mut e = entry("2.0.0", format!("{base}/p.tar.bz2"), &program);
    e.archive = ArchiveKind::TarBz2;
    // Release archives sit in one long folder, which is not kept: the path stays short.
    e.files = vec!["bin/tool.exe".into(), "bin/lib.dll".into()];
    e.entry = "bin/tool.exe".into();
    e.bundle = Some(false);
    e.parts = vec![Part {
        url: format!("{base}/m.onnx"),
        size: model.len() as u64,
        sha256: claimed_sha.unwrap_or_else(|| sha(model)),
        archive: ArchiveKind::File,
        files: vec!["model.onnx".into()],
    }];
    e
}

#[tokio::test]
async fn every_part_is_installed_into_one_version_and_only_the_named_files_leave_the_tar() {
    let e = env();
    let part = speakers_like(b"weights", None).await;
    let total = part.size + part.parts[0].size;
    let status = e.manager(vec![part]).update("tool", &CancellationToken::new()).await.unwrap();

    assert_eq!(status.installed.as_deref(), Some("2.0.0"));
    assert_eq!(status.size_bytes, total);
    assert!(status.optional);
    let dir = e.version_dir("2.0.0");
    assert_eq!(std::fs::read(dir.join("bin/tool.exe")).unwrap(), b"exe");
    assert_eq!(std::fs::read(dir.join("model.onnx")).unwrap(), b"weights");
    assert!(!dir.join("bin/not-wanted.exe").exists());
    assert!(!dir.join("top").exists());
}

#[tokio::test]
async fn a_wrong_checksum_of_a_later_part_installs_nothing() {
    let e = env();
    let part = speakers_like(b"weights", Some("0".repeat(64))).await;
    let error = e.manager(vec![part]).update("tool", &CancellationToken::new()).await.unwrap_err();

    assert!(matches!(error, ComponentError::Checksum { .. }), "{error}");
    assert!(!e.version_dir("2.0.0").exists());
    assert!(!e.pointer_path().exists());
    assert_eq!(e.tmp_entries(), 0);
}

#[tokio::test]
async fn a_named_file_that_is_a_link_in_the_tar_is_refused() {
    let enc = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
    let mut tar = tar::Builder::new(enc);
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Symlink);
    header.set_size(0);
    header.set_mode(0o777);
    tar.append_link(&mut header, "tool.exe", "/etc/passwd").unwrap();
    let bytes = tar.into_inner().unwrap().finish().unwrap();
    let e = env();
    let base = serve(vec![("/p.tar.bz2", Route::Full(bytes.clone()))]).await;
    let mut item = entry("1.0.0", format!("{base}/p.tar.bz2"), &bytes);
    item.archive = ArchiveKind::TarBz2;
    item.files = vec!["tool.exe".into()];
    let error = e.manager(vec![item]).update("tool", &CancellationToken::new()).await.unwrap_err();

    assert!(matches!(error, ComponentError::UnsafeArchive(_)), "{error}");
    assert!(!e.pointer_path().exists());
}

#[tokio::test]
async fn remove_deletes_the_stored_versions_unless_the_component_is_in_use() {
    let e = env();
    e.install("1.0.0").await;
    e.install("1.1.0").await;
    let mut added = entry("1.1.0", "https://x/t.zip".into(), b"x");
    added.bundle = Some(false);
    let manager = e.manager(vec![added]);
    let holder = e.busy.hold("tool").unwrap();
    assert!(matches!(manager.remove("tool").await, Err(ComponentError::Busy(_))));
    drop(holder);

    let status = manager.remove("tool").await.unwrap();

    assert_eq!(status.installed, None);
    assert_eq!(status.disk_bytes, 0);
    assert!(!e.root.join("components/tool").exists());
}

#[tokio::test]
async fn a_component_that_came_with_the_installer_is_not_removed() {
    let e = env();
    e.install("1.0.0").await;
    let manager = e.manager(vec![entry("1.0.0", "https://x/t.zip".into(), b"x")]);

    let error = manager.remove("tool").await.unwrap_err();

    assert!(matches!(error, ComponentError::NotRemovable(_)), "{error}");
    assert!(e.pointer_path().exists());
    assert!(e.version_dir("1.0.0").exists());
}

/// The top folder is dropped from the names: two of them would be mixed into one.
#[tokio::test]
async fn files_taken_from_two_top_folders_of_a_tar_are_refused() {
    let bytes = tar_bz2_of(&[("one/bin/tool.exe", b"exe"), ("two/bin/lib.dll", b"dll")]);
    let e = env();
    let base = serve(vec![("/p.tar.bz2", Route::Full(bytes.clone()))]).await;
    let mut item = entry("1.0.0", format!("{base}/p.tar.bz2"), &bytes);
    item.archive = ArchiveKind::TarBz2;
    item.files = vec!["bin/tool.exe".into(), "bin/lib.dll".into()];
    item.entry = "bin/tool.exe".into();

    let error = e.manager(vec![item]).update("tool", &CancellationToken::new()).await.unwrap_err();

    assert!(matches!(error, ComponentError::UnsafeArchive(_)), "{error}");
    assert!(!e.pointer_path().exists());
}

#[test]
fn the_manifest_offers_the_speakers_component_with_pinned_parts_on_every_platform() {
    let all = Manifest::parse(MANIFEST_STR).unwrap();
    for platform in PLATFORMS {
        let here = all.for_platform(Some(platform));
        let speakers = here.get("speakers").unwrap_or_else(|| panic!("{platform}: no speakers"));
        assert!(!speakers.in_standard(), "downloaded by button, not in the installer");
        assert_eq!(speakers.parts.len(), 2);
        assert!(speakers.parts.iter().all(|p| is_sha256(&p.sha256) && p.size > 0));
        assert!(speakers.all_files().any(|f| f == "model.onnx"));
        assert!(speakers.all_files().all(|f| f.len() < 80), "{platform}: a short path on the disk");
        assert!(speakers.all_files().any(|f| f.ends_with("_resnet34_LM.onnx")));
    }
}
