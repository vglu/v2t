//! Tests of the component manager (card 111). Local server on 127.0.0.1:0, no external network.

use super::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Write;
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
}

async fn serve(routes: Vec<(&'static str, Route)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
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
                let (body, claimed) = match route {
                    Route::Full(b) => (b.clone(), b.len()),
                    Route::Cut { body, claimed } => (body.clone(), *claimed),
                    Route::Hang => (vec![7u8; 10], 100_000),
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {claimed}\r\nConnection: close\r\n\r\n"
                );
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
    }
}

/// Fails on a file containing BROKEN, records what the pointer held at the test run.
#[derive(Clone)]
struct FakeLaunch {
    pointer: PathBuf,
    seen: Arc<Mutex<Vec<(PathBuf, Option<String>)>>>,
}

impl Launch for FakeLaunch {
    fn probe(&self, exe: &Path, _args: &[String], _timeout: Duration) -> Result<(), String> {
        let content = std::fs::read_to_string(exe).map_err(|e| format!("no file: {e}"))?;
        self.seen
            .lock()
            .unwrap()
            .push((exe.to_path_buf(), std::fs::read_to_string(&self.pointer).ok()));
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
    }
}

impl Env {
    fn manager(&self, entries: Vec<ComponentEntry>) -> ComponentManager<HttpFetch, FakeLaunch> {
        ComponentManager::new(
            self.root.clone(),
            Manifest { components: entries },
            "3.0.0",
            HttpFetch,
            FakeLaunch {
                pointer: self.root.join("components").join("tool").join("pointer.json"),
                seen: self.seen.clone(),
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
    let pointer_v1 = std::fs::read_to_string(e.root.join("components/tool/pointer.json")).unwrap();
    e.install("2.0.0").await;
    let seen = e.seen.lock().unwrap().clone();
    let (exe, pointer_then) = seen.last().unwrap();
    assert_eq!(exe, &e.version_dir("2.0.0").join("tool.exe"));
    assert_eq!(pointer_then.as_deref(), Some(pointer_v1.as_str()), "pointer still old at test run");
    assert_eq!(seen[0].1, None, "first install: no pointer at test run");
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
}

#[tokio::test]
async fn incompatible_component_is_not_installed() {
    let e = env();
    let z = good_zip("1.0.0");
    let mut ent = entry("1.0.0", "http://127.0.0.1:1/x.zip".into(), &z);
    ent.min_app_version = Some("99.0.0".to_string());
    let m = e.manager(vec![ent]);
    assert!(!m.check("tool").unwrap().compatible);
    let err = m.update("tool", &CancellationToken::new()).await.unwrap_err();
    assert!(matches!(err, ComponentError::Incompatible { .. }), "{err:?}");
}

#[tokio::test]
async fn unknown_component_name_is_refused() {
    let e = env();
    let m = e.manager(vec![]);
    let err = m.update("../etc", &CancellationToken::new()).await.unwrap_err();
    assert!(matches!(err, ComponentError::Unknown(_)), "{err:?}");
    assert!(matches!(m.rollback("nope").unwrap_err(), ComponentError::Unknown(_)));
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

// ---------- rollback ----------

#[tokio::test]
async fn rollback_returns_the_prior_version_and_keeps_one() {
    let e = env();
    e.install("1.0.0").await;
    e.install("2.0.0").await;
    let m = e.manager(vec![entry("2.0.0", "https://x/y".into(), b"")]);
    let st = m.rollback("tool").unwrap();
    assert_eq!(st.installed.as_deref(), Some("1.0.0"));
    assert_eq!(st.previous.as_deref(), Some("2.0.0"));
    assert_eq!(m.resolve("tool").unwrap().path, e.version_dir("1.0.0").join("tool.exe"));
    assert!(e.version_dir("2.0.0").join("tool.exe").is_file(), "the replaced one is kept");
    let st = m.rollback("tool").unwrap();
    assert_eq!(st.installed.as_deref(), Some("2.0.0"));
}

#[tokio::test]
async fn rollback_without_a_prior_version_is_an_error() {
    let e = env();
    e.install("1.0.0").await;
    let m = e.manager(vec![entry("1.0.0", "https://x/y".into(), b"")]);
    let before = e.snapshot();
    assert_eq!(m.rollback("tool").unwrap_err(), ComponentError::NoPrevious);
    assert_eq!(e.snapshot(), before);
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
    let guard = m.busy_guard("tool");
    assert!(m.check("tool").unwrap().busy);
    assert!(matches!(
        m.update("tool", &CancellationToken::new()).await.unwrap_err(),
        ComponentError::Busy(_)
    ));
    assert!(matches!(m.rollback("tool").unwrap_err(), ComponentError::Busy(_)));
    assert_eq!(e.snapshot(), before);
    drop(guard);
    assert!(!m.check("tool").unwrap().busy);
    assert_eq!(
        m.update("tool", &CancellationToken::new()).await.unwrap().installed.as_deref(),
        Some("3.0.0")
    );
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
        r#"{{"schema_version":1,"components":[{{"name":"yt-dlp","version":"2026.03.17","url":"{url}","size":{size},"sha256":"{sha}","files":{files},"entry":"{entry}"}}]}}"#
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
/// added later with an empty sum breaks `cargo test` (and CI), not a user's download.
#[test]
fn manifest_in_the_sources_has_no_empty_sums() {
    let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/components.manifest.json"))
        .unwrap();
    Manifest::parse(&raw).expect("components.manifest.json breaks the manifest rules");
    let _ = Manifest::embedded();
}

// ---------- adapters ----------

#[tokio::test]
async fn http_fetch_refuses_foreign_schemes_and_plain_http_off_loopback() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("f");
    for url in ["ftp://example.com/a", "file:///C:/Windows/notepad.exe", "http://example.com/a"] {
        let r = HttpFetch.download(url, &dest, 100, &CancellationToken::new()).await;
        assert!(matches!(r, Err(ComponentError::Network(_))), "{url}: {r:?}");
    }
}

#[test]
fn process_launch_runs_a_program_and_reports_failure() {
    let me = std::env::current_exe().unwrap();
    ProcessLaunch.probe(&me, &["--list".to_string()], Duration::from_secs(30)).unwrap();
    assert!(ProcessLaunch
        .probe(&me.with_file_name("no-such-program.exe"), &[], Duration::from_secs(5))
        .is_err());
}
