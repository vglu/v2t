//! A failed tool download must never damage a working installation (card 41).
//!
//! The tests drive the same install functions the Tauri commands call. They only use temporary
//! folders and a local HTTP server on 127.0.0.1; no real tool is read, written or started.

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::windows::fs::OpenOptionsExt;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use sha2::Digest;
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::*;
use crate::progress::ProgressSink;

// ── Local HTTP server ─────────────────────────────────────────────────────────

#[derive(Clone)]
pub(super) enum Reply {
    Body(Vec<u8>),
    /// Announces twice as many bytes as it sends, then closes the connection.
    Truncated(Vec<u8>),
    Status(u16),
    StallBody,
}

pub(super) struct Server {
    pub(super) base: String,
    hits: Arc<Mutex<Vec<String>>>,
}

impl Server {
    pub(super) fn hit_count(&self) -> usize {
        self.hits.lock().unwrap().len()
    }

    /// Request paths in the order they arrived.
    pub(super) fn requested_paths(&self) -> Vec<String> {
        self.hits.lock().unwrap().clone()
    }
}

pub(super) fn serve(routes: Vec<(&'static str, Reply)>) -> Server {
    serve_holding_first(routes, None)
}

/// With a `gate`, the very first request is answered only after the gate is released.
fn serve_holding_first(routes: Vec<(&'static str, Reply)>, gate: Option<mpsc::Receiver<()>>) -> Server {
    serve_routes(move |_| routes, gate)
}

/// For routes whose bodies must contain the address of the server itself.
pub(super) fn serve_with(routes: impl FnOnce(&str) -> Vec<(&'static str, Reply)>) -> Server {
    serve_routes(routes, None)
}

fn serve_routes(
    routes: impl FnOnce(&str) -> Vec<(&'static str, Reply)>,
    gate: Option<mpsc::Receiver<()>>,
) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://127.0.0.1:{}", listener.local_addr().expect("addr").port());
    let hits = Arc::new(Mutex::new(Vec::new()));
    let routes: HashMap<&'static str, Reply> = routes(&base).into_iter().collect();
    let seen = hits.clone();
    let gate = Arc::new(Mutex::new(gate));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let routes = routes.clone();
            let seen = seen.clone();
            let gate = gate.clone();
            std::thread::spawn(move || answer(stream, &routes, &seen, &gate));
        }
    });
    Server { base, hits }
}

fn answer(
    mut stream: TcpStream,
    routes: &HashMap<&'static str, Reply>,
    seen: &Mutex<Vec<String>>,
    gate: &Mutex<Option<mpsc::Receiver<()>>>,
) {
    let mut request = Vec::new();
    let mut buf = [0u8; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => request.extend_from_slice(&buf[..n]),
        }
    }
    let text = String::from_utf8_lossy(&request);
    let path = text.split_whitespace().nth(1).unwrap_or("").to_string();
    let index = {
        let mut hits = seen.lock().unwrap();
        hits.push(path.clone());
        hits.len() - 1
    };
    if index == 0 {
        if let Some(rx) = gate.lock().unwrap().take() {
            let _ = rx.recv_timeout(Duration::from_secs(30));
        }
    }
    let (status, declared, body) = match routes.get(path.as_str()) {
        Some(Reply::Body(b)) => ("200 OK".to_string(), b.len(), b.clone()),
        Some(Reply::Truncated(b)) => ("200 OK".to_string(), b.len() * 2, b.clone()),
        Some(Reply::Status(code)) => (format!("{code} Failure"), 0, Vec::new()),
        Some(Reply::StallBody) => {
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\na");
            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
            let _ = stream.read(&mut buf);
            return;
        }
        None => ("404 Not Found".to_string(), 0, Vec::new()),
    };
    let head =
        format!("HTTP/1.1 {status}\r\nContent-Length: {declared}\r\nConnection: close\r\n\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&body);
    let _ = stream.flush();
}

// ── Fixtures ──────────────────────────────────────────────────────────────────

struct NullSink;

impl ProgressSink for NullSink {
    fn emit(&self, _event: JobEvent) {}
}

pub(super) fn sink() -> SinkHandle {
    Arc::new(NullSink)
}

pub(super) fn sha256(bytes: &[u8]) -> String {
    hex::encode(sha2::Sha256::digest(bytes))
}

/// A well-formed checksum for a route that the test never expects to be downloaded.
fn unused_sha256() -> String {
    sha256(b"never downloaded")
}

pub(super) fn payload(tag: &str) -> Vec<u8> {
    format!("{tag};").repeat(4096).into_bytes()
}

fn zip_of(entries: &[(&str, &[u8])], method: CompressionMethod) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(method);
    for (name, data) in entries {
        writer.start_file(*name, options).expect("zip entry");
        writer.write_all(data).expect("zip data");
    }
    writer.finish().expect("zip finish").into_inner()
}

pub(super) fn good_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    zip_of(entries, CompressionMethod::Deflated)
}

/// A readable archive whose `victim` bytes fail the CRC check, so extraction dies midway.
fn corrupt_zip(entries: &[(&str, &[u8])], victim: &[u8]) -> Vec<u8> {
    let mut bytes = zip_of(entries, CompressionMethod::Stored);
    let at = bytes
        .windows(victim.len())
        .position(|w| w == victim)
        .expect("stored payload");
    bytes[at + victim.len() - 1] ^= 0xff;
    bytes
}

#[derive(Clone, Copy, Debug)]
enum Failure {
    Truncated,
    WrongSha,
    HttpError,
    BadArchive,
    MissingExe,
    CorruptEntry,
}

/// What the server answers and which checksum the caller expects.
fn broken(failure: Failure, good: &[u8], exe_entry: &str) -> (Reply, String) {
    let new_exe = payload("NEW-BROKEN-EXE");
    let archive = |bytes: Vec<u8>| {
        let sum = sha256(&bytes);
        (Reply::Body(bytes), sum)
    };
    match failure {
        Failure::Truncated => (Reply::Truncated(good[..good.len() / 2].to_vec()), sha256(good)),
        Failure::WrongSha => (Reply::Body(good.to_vec()), sha256(b"something else")),
        Failure::HttpError => (Reply::Status(500), sha256(good)),
        Failure::BadArchive => archive(b"<html>this is not a zip</html>".to_vec()),
        Failure::MissingExe => archive(good_zip(&[("Release/readme.txt", b"no exe here")])),
        Failure::CorruptEntry => archive(corrupt_zip(&[(exe_entry, &new_exe)], &new_exe)),
    }
}

pub(super) type Snapshot = BTreeMap<String, Option<Vec<u8>>>;

/// Every file and folder below `root`: relative path to content (`None` for folders).
pub(super) fn snapshot(root: &Path) -> Snapshot {
    fn walk(root: &Path, dir: &Path, out: &mut Snapshot) {
        for entry in std::fs::read_dir(dir).expect("read_dir") {
            let path = entry.expect("dir entry").path();
            let rel = path
                .strip_prefix(root)
                .expect("prefix")
                .to_string_lossy()
                .replace('\\', "/");
            if path.is_dir() {
                out.insert(rel, None);
                walk(root, &path, out);
            } else {
                out.insert(rel, Some(std::fs::read(&path).expect("read file")));
            }
        }
    }
    let mut out = Snapshot::new();
    walk(root, root, &mut out);
    out
}

pub(super) fn expected(entries: &[(&str, Option<&[u8]>)]) -> Snapshot {
    entries
        .iter()
        .map(|(path, content)| (path.to_string(), content.map(<[u8]>::to_vec)))
        .collect()
}

/// Compare folders without dumping file contents into the failure message.
#[track_caller]
pub(super) fn assert_tree(actual: &Snapshot, wanted: &Snapshot, context: &str) {
    let describe = |s: &Snapshot| {
        s.iter()
            .map(|(path, content)| match content {
                Some(c) => format!(
                    "{path} [{} bytes: {}]",
                    c.len(),
                    String::from_utf8_lossy(&c[..c.len().min(16)])
                ),
                None => format!("{path}/"),
            })
            .collect::<Vec<_>>()
            .join("\n  ")
    };
    assert!(
        actual == wanted,
        "{context}\nactual:\n  {}\nexpected:\n  {}",
        describe(actual),
        describe(wanted)
    );
}

/// A managed bin folder. Staging files live next to their destination, so comparing the whole
/// folder also proves that an install leaves no temporary files behind.
pub(super) struct Sandbox {
    root: TempDir,
    pub(super) bin: PathBuf,
}

impl Sandbox {
    pub(super) fn new() -> Self {
        let root = tempfile::tempdir().expect("temp dir");
        let bin = root.path().join("bin");
        std::fs::create_dir_all(&bin).expect("bin");
        Self { root, bin }
    }

    /// The parent of `bin`: whatever escapes the managed folder shows up here.
    pub(super) fn root(&self) -> &Path {
        self.root.path()
    }

    pub(super) fn write(&self, rel: &str, content: &[u8]) {
        let path = self.bin.join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, content).expect("write");
    }
}

/// Open `path` the way a running program holds it: others may read, but not delete or replace.
fn lock_file(path: &Path) -> std::fs::File {
    const FILE_SHARE_READ: u32 = 1;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .expect("lock file")
}

pub(super) fn source(server: &Server, route: &str, sha256: String) -> ToolDownloadEntry {
    ToolDownloadEntry {
        url: format!("{}{route}", server.base),
        sha256,
    }
}

// ── The entry points the commands use ─────────────────────────────────────────

pub(super) async fn run_media(
    bin: PathBuf,
    yt: ToolDownloadEntry,
    ff: ToolDownloadEntry,
) -> Result<DownloadedMediaTools, String> {
    download_media_tools_inner(&bin, &sink(), &yt, &ff, &CancellationToken::new()).await
}

pub(super) async fn run_whisper(
    bin: PathBuf,
    entry: ToolDownloadEntry,
) -> Result<DownloadedWhisperCli, String> {
    download_whisper_cli_windows(
        &bin, &sink(), WhisperAcceleration::Cpu, &entry, &CancellationToken::new(),
    )
    .await
}

pub(super) async fn run_deno(
    bin: PathBuf,
    entry: ToolDownloadEntry,
) -> Result<InstalledDeno, String> {
    install_deno_inner(&bin, &sink(), &entry, &CancellationToken::new()).await
}

async fn cancel_stalled_deno_download(stall_body: bool) {
    let sandbox = Sandbox::new();
    sandbox.write("deno.exe", b"working deno");
    let before = snapshot(&sandbox.bin);
    let (release, gate) = mpsc::channel();
    let server = if stall_body {
        serve(vec![("/deno", Reply::StallBody)])
    } else {
        serve_holding_first(vec![("/deno", Reply::Status(500))], Some(gate))
    };
    let entry = source(&server, "/deno", unused_sha256());
    let sink = sink();
    let cancel = CancellationToken::new();
    let download = install_deno_inner(&sandbox.bin, &sink, &entry, &cancel);
    tokio::pin!(download);

    let wait_for_stall = async {
        loop {
            let ready = if stall_body {
                std::fs::read_dir(&sandbox.bin).unwrap().any(|entry| {
                    entry.unwrap().file_name().to_string_lossy().ends_with(".zip")
                })
            } else {
                server.hit_count() == 1
            };
            if ready {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::select! {
        ready = tokio::time::timeout(Duration::from_secs(10), wait_for_stall) => {
            ready.expect("download did not reach the stall");
        }
        result = &mut download => panic!("download finished before cancellation: {result:?}"),
    }

    cancel.cancel();
    let result = tokio::time::timeout(Duration::from_secs(1), &mut download).await;
    drop(release);
    assert_eq!(
        result.expect("cancellation did not interrupt the stalled download").unwrap_err(),
        crate::pipeline::JOB_CANCELLED_MSG,
    );
    assert_tree(&snapshot(&sandbox.bin), &before, "cancelled installation");
}

#[tokio::test]
async fn deno_cancel_interrupts_stalled_headers() {
    cancel_stalled_deno_download(false).await;
}

#[tokio::test]
async fn deno_cancel_interrupts_stalled_body() {
    cancel_stalled_deno_download(true).await;
}

// ── yt-dlp + ffmpeg ───────────────────────────────────────────────────────────

const FF_ENTRY: &str = "ffmpeg-build/bin/ffmpeg.exe";

pub(super) fn old_media(sandbox: &Sandbox) {
    sandbox.write("yt-dlp.exe", &payload("OLD-YT"));
    sandbox.write("ffmpeg.exe", &payload("OLD-FFMPEG"));
}

fn media_tree(yt: &[u8], ff: &[u8]) -> Snapshot {
    expected(&[("yt-dlp.exe", Some(yt)), ("ffmpeg.exe", Some(ff))])
}

async fn yt_dlp_failure_keeps_old_tools(failure: Failure) {
    let sandbox = Sandbox::new();
    old_media(&sandbox);
    let before = snapshot(&sandbox.bin);
    let good = payload("NEW-YT");
    let (reply, sum) = broken(failure, &good, "unused");
    let server = serve(vec![("/yt", reply)]);

    let result = run_media(
        sandbox.bin.clone(),
        source(&server, "/yt", sum),
        source(&server, "/ff", unused_sha256()),
    )
    .await;

    assert!(result.is_err(), "{failure:?} must fail");
    assert_tree(&snapshot(&sandbox.bin), &before, "the old tools changed");
}

#[tokio::test]
async fn yt_dlp_survives_a_dropped_connection() {
    yt_dlp_failure_keeps_old_tools(Failure::Truncated).await;
}

#[tokio::test]
async fn yt_dlp_survives_a_wrong_checksum() {
    yt_dlp_failure_keeps_old_tools(Failure::WrongSha).await;
}

#[tokio::test]
async fn yt_dlp_survives_an_http_error() {
    yt_dlp_failure_keeps_old_tools(Failure::HttpError).await;
}

/// yt-dlp is installed first, so it is updated; ffmpeg must stay as it was.
async fn ffmpeg_failure_keeps_old_ffmpeg(failure: Failure) {
    let sandbox = Sandbox::new();
    old_media(&sandbox);
    let yt = payload("NEW-YT");
    let good = good_zip(&[(FF_ENTRY, &payload("NEW-FFMPEG"))]);
    let (reply, sum) = broken(failure, &good, FF_ENTRY);
    let server = serve(vec![("/yt", Reply::Body(yt.clone())), ("/ff", reply)]);

    let result = run_media(
        sandbox.bin.clone(),
        source(&server, "/yt", sha256(&yt)),
        source(&server, "/ff", sum),
    )
    .await;

    assert!(result.is_err(), "{failure:?} must fail");
    assert_tree(
        &snapshot(&sandbox.bin),
        &media_tree(&yt, &payload("OLD-FFMPEG")),
        "ffmpeg changed or garbage was left",
    );
}

#[tokio::test]
async fn ffmpeg_survives_a_dropped_connection() {
    ffmpeg_failure_keeps_old_ffmpeg(Failure::Truncated).await;
}

#[tokio::test]
async fn ffmpeg_survives_a_wrong_checksum() {
    ffmpeg_failure_keeps_old_ffmpeg(Failure::WrongSha).await;
}

#[tokio::test]
async fn ffmpeg_survives_an_http_error() {
    ffmpeg_failure_keeps_old_ffmpeg(Failure::HttpError).await;
}

#[tokio::test]
async fn ffmpeg_survives_a_broken_archive() {
    ffmpeg_failure_keeps_old_ffmpeg(Failure::BadArchive).await;
}

#[tokio::test]
async fn ffmpeg_survives_an_archive_without_the_exe() {
    ffmpeg_failure_keeps_old_ffmpeg(Failure::MissingExe).await;
}

#[tokio::test]
async fn ffmpeg_survives_an_extraction_that_dies_midway() {
    ffmpeg_failure_keeps_old_ffmpeg(Failure::CorruptEntry).await;
}

#[tokio::test]
async fn media_tools_success_replaces_both() {
    let sandbox = Sandbox::new();
    old_media(&sandbox);
    let yt = payload("NEW-YT");
    let ff = payload("NEW-FFMPEG");
    let zip = good_zip(&[(FF_ENTRY, &ff)]);
    let server = serve(vec![
        ("/yt", Reply::Body(yt.clone())),
        ("/ff", Reply::Body(zip.clone())),
    ]);

    let result = run_media(
        sandbox.bin.clone(),
        source(&server, "/yt", sha256(&yt)),
        source(&server, "/ff", sha256(&zip)),
    )
    .await
    .expect("install");

    assert_eq!(PathBuf::from(result.yt_dlp_path), sandbox.bin.join("yt-dlp.exe"));
    assert_eq!(PathBuf::from(result.ffmpeg_path), sandbox.bin.join("ffmpeg.exe"));
    assert_tree(&snapshot(&sandbox.bin), &media_tree(&yt, &ff), "wrong result");
}

#[tokio::test]
async fn busy_ffmpeg_is_left_intact_with_a_clear_error() {
    let sandbox = Sandbox::new();
    old_media(&sandbox);
    let yt = payload("NEW-YT");
    let zip = good_zip(&[(FF_ENTRY, &payload("NEW-FFMPEG"))]);
    let server = serve(vec![
        ("/yt", Reply::Body(yt.clone())),
        ("/ff", Reply::Body(zip.clone())),
    ]);
    let running = lock_file(&sandbox.bin.join("ffmpeg.exe"));

    let error = run_media(
        sandbox.bin.clone(),
        source(&server, "/yt", sha256(&yt)),
        source(&server, "/ff", sha256(&zip)),
    )
    .await
    .expect_err("a busy ffmpeg cannot be replaced");
    drop(running);

    assert!(error.contains("in use"), "unclear error: {error}");
    assert_tree(
        &snapshot(&sandbox.bin),
        &media_tree(&yt, &payload("OLD-FFMPEG")),
        "ffmpeg changed or garbage was left",
    );
}

// ── whisper-cli ───────────────────────────────────────────────────────────────

pub(super) const WHISPER_EXE: &str = "Release/whisper-cli.exe";

pub(super) fn old_whisper(sandbox: &Sandbox) {
    sandbox.write("whisper-cpp-cpu/whisper-cli.exe", &payload("OLD-WHISPER"));
    sandbox.write("whisper-cpp-cpu/ggml.dll", &payload("OLD-GGML"));
    sandbox.write("whisper-cpp-cpu/old-only.dll", &payload("OLD-ONLY"));
    sandbox.write("yt-dlp.exe", &payload("OLD-YT"));
}

fn new_whisper_zip() -> Vec<u8> {
    good_zip(&[
        ("Release/ggml.dll", &payload("NEW-GGML")),
        (WHISPER_EXE, &payload("NEW-WHISPER")),
    ])
}

fn new_whisper_tree() -> Snapshot {
    expected(&[
        ("whisper-cpp-cpu", None),
        ("whisper-cpp-cpu/ggml.dll", Some(&payload("NEW-GGML"))),
        ("whisper-cpp-cpu/whisper-cli.exe", Some(&payload("NEW-WHISPER"))),
        ("yt-dlp.exe", Some(&payload("OLD-YT"))),
    ])
}

async fn whisper_failure_keeps_old_folder(failure: Failure) {
    let sandbox = Sandbox::new();
    old_whisper(&sandbox);
    let before = snapshot(&sandbox.bin);
    let (reply, sum) = broken(failure, &new_whisper_zip(), WHISPER_EXE);
    let server = serve(vec![("/whisper", reply)]);

    let result = run_whisper(
        sandbox.bin.clone(),
        source(&server, "/whisper", sum),
    )
    .await;

    assert!(result.is_err(), "{failure:?} must fail");
    assert_tree(&snapshot(&sandbox.bin), &before, "the old whisper folder changed");
}

#[tokio::test]
async fn whisper_survives_a_dropped_connection() {
    whisper_failure_keeps_old_folder(Failure::Truncated).await;
}

#[tokio::test]
async fn whisper_survives_a_wrong_checksum() {
    whisper_failure_keeps_old_folder(Failure::WrongSha).await;
}

#[tokio::test]
async fn whisper_survives_an_http_error() {
    whisper_failure_keeps_old_folder(Failure::HttpError).await;
}

#[tokio::test]
async fn whisper_survives_a_broken_archive() {
    whisper_failure_keeps_old_folder(Failure::BadArchive).await;
}

#[tokio::test]
async fn whisper_survives_an_archive_without_the_exe() {
    whisper_failure_keeps_old_folder(Failure::MissingExe).await;
}

#[tokio::test]
async fn whisper_survives_an_extraction_that_dies_midway() {
    whisper_failure_keeps_old_folder(Failure::CorruptEntry).await;
}

#[tokio::test]
async fn failed_first_whisper_install_leaves_nothing() {
    let sandbox = Sandbox::new();
    let (reply, sum) = broken(Failure::MissingExe, &new_whisper_zip(), WHISPER_EXE);
    let server = serve(vec![("/whisper", reply)]);

    let result = run_whisper(
        sandbox.bin.clone(),
        source(&server, "/whisper", sum),
    )
    .await;

    assert!(result.is_err());
    assert_tree(&snapshot(&sandbox.bin), &Snapshot::new(), "garbage was left");
}

#[tokio::test]
async fn whisper_success_replaces_the_whole_folder() {
    let sandbox = Sandbox::new();
    old_whisper(&sandbox);
    let zip = new_whisper_zip();
    let server = serve(vec![("/whisper", Reply::Body(zip.clone()))]);

    let result = run_whisper(
        sandbox.bin.clone(),
        source(&server, "/whisper", sha256(&zip)),
    )
    .await
    .expect("install");

    assert_eq!(
        PathBuf::from(result.whisper_cli_path),
        sandbox.bin.join("whisper-cpp-cpu").join("whisper-cli.exe")
    );
    assert_tree(&snapshot(&sandbox.bin), &new_whisper_tree(), "wrong result");
}

#[tokio::test]
async fn busy_whisper_folder_is_left_intact_with_a_clear_error() {
    let sandbox = Sandbox::new();
    old_whisper(&sandbox);
    let before = snapshot(&sandbox.bin);
    let zip = new_whisper_zip();
    let server = serve(vec![("/whisper", Reply::Body(zip.clone()))]);
    let running = lock_file(&sandbox.bin.join("whisper-cpp-cpu").join("ggml.dll"));

    let result = run_whisper(
        sandbox.bin.clone(),
        source(&server, "/whisper", sha256(&zip)),
    )
    .await;
    drop(running);

    assert_tree(&snapshot(&sandbox.bin), &before, "the old whisper folder changed");
    let error = result.expect_err("a busy folder cannot be replaced");
    assert!(error.contains("in use"), "unclear error: {error}");
}

/// The process died between "move the old folder aside" and "move the new one in": the backup is
/// the only working copy. The next install must bring it back even if its own download fails.
#[tokio::test]
async fn interrupted_swap_restores_the_only_working_copy() {
    let sandbox = Sandbox::new();
    let backup = ".v2t-backup-whisper-cpp-cpu-00000000000000000001-test";
    sandbox.write(&format!("{backup}/whisper-cli.exe"), &payload("OLD-WHISPER"));
    sandbox.write(&format!("{backup}/ggml.dll"), &payload("OLD-GGML"));
    sandbox.write(".v2t-part-whisper-cli-killed/half.dll", &payload("HALF"));
    let server = serve(vec![("/whisper", Reply::Status(500))]);

    let result = run_whisper(
        sandbox.bin.clone(),
        source(&server, "/whisper", unused_sha256()),
    )
    .await;

    assert!(result.is_err());
    assert_tree(
        &snapshot(&sandbox.bin),
        &expected(&[
            ("whisper-cpp-cpu", None),
            ("whisper-cpp-cpu/ggml.dll", Some(&payload("OLD-GGML"))),
            ("whisper-cpp-cpu/whisper-cli.exe", Some(&payload("OLD-WHISPER"))),
        ]),
        "the previous installation was not restored",
    );
}

/// The same state at application start: the configured path must work again without an install.
#[test]
fn startup_recovery_restores_an_interrupted_whisper_swap() {
    let sandbox = Sandbox::new();
    let backup = ".v2t-backup-whisper-cpp-cpu-00000000000000000001-test";
    sandbox.write(&format!("{backup}/whisper-cli.exe"), &payload("OLD-WHISPER"));

    recover_interrupted_installs(&sandbox.bin);

    assert_tree(
        &snapshot(&sandbox.bin),
        &expected(&[
            ("whisper-cpp-cpu", None),
            ("whisper-cpp-cpu/whisper-cli.exe", Some(&payload("OLD-WHISPER"))),
        ]),
        "the previous installation was not restored",
    );
}

// ── Deno ──────────────────────────────────────────────────────────────────────

const DENO_ENTRY: &str = "deno.exe";

async fn deno_failure_keeps_old_deno(failure: Failure) {
    let sandbox = Sandbox::new();
    sandbox.write("deno.exe", &payload("OLD-DENO"));
    let before = snapshot(&sandbox.bin);
    let good = good_zip(&[(DENO_ENTRY, &payload("NEW-DENO"))]);
    let (reply, sum) = broken(failure, &good, DENO_ENTRY);
    let server = serve(vec![("/deno", reply)]);

    let result = run_deno(
        sandbox.bin.clone(),
        source(&server, "/deno", sum),
    )
    .await;

    assert!(result.is_err(), "{failure:?} must fail");
    assert_tree(&snapshot(&sandbox.bin), &before, "the old Deno changed");
}

#[tokio::test]
async fn deno_survives_a_dropped_connection() {
    deno_failure_keeps_old_deno(Failure::Truncated).await;
}

#[tokio::test]
async fn deno_survives_a_wrong_checksum() {
    deno_failure_keeps_old_deno(Failure::WrongSha).await;
}

#[tokio::test]
async fn deno_survives_an_http_error() {
    deno_failure_keeps_old_deno(Failure::HttpError).await;
}

#[tokio::test]
async fn deno_survives_a_broken_archive() {
    deno_failure_keeps_old_deno(Failure::BadArchive).await;
}

#[tokio::test]
async fn deno_survives_an_archive_without_the_exe() {
    deno_failure_keeps_old_deno(Failure::MissingExe).await;
}

#[tokio::test]
async fn deno_survives_an_extraction_that_dies_midway() {
    deno_failure_keeps_old_deno(Failure::CorruptEntry).await;
}

#[tokio::test]
async fn deno_success_replaces_the_exe() {
    let sandbox = Sandbox::new();
    sandbox.write("deno.exe", &payload("OLD-DENO"));
    let new = payload("NEW-DENO");
    let zip = good_zip(&[(DENO_ENTRY, &new)]);
    let server = serve(vec![("/deno", Reply::Body(zip.clone()))]);

    run_deno(
        sandbox.bin.clone(),
        source(&server, "/deno", sha256(&zip)),
    )
    .await
    .expect("install");

    assert_tree(
        &snapshot(&sandbox.bin),
        &expected(&[("deno.exe", Some(&new))]),
        "wrong result",
    );
}

// ── Parallel installs of the same tool ────────────────────────────────────────

async fn wait_for_first_request(server: &Server) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while server.hit_count() == 0 {
        assert!(Instant::now() < deadline, "the local server got no request");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Start one install, hold its download, start a second one: the second must not begin
/// downloading until the first is finished. Both must then succeed.
async fn assert_second_install_waits<T, F, Fut>(
    routes: Vec<(&'static str, Reply)>,
    requests_per_install: usize,
    install: F,
) where
    T: Send + 'static,
    F: Fn(&Server) -> Fut,
    Fut: std::future::Future<Output = Result<T, String>> + Send + 'static,
{
    let (release, gate) = mpsc::channel();
    let server = serve_holding_first(routes, Some(gate));

    let first = tokio::spawn(install(&server));
    wait_for_first_request(&server).await;
    let second = tokio::spawn(install(&server));
    tokio::time::sleep(Duration::from_millis(700)).await;
    let while_first_runs = server.hit_count();
    release.send(()).expect("release");

    let first = first.await.expect("join first");
    let second = second.await.expect("join second");
    assert_eq!(while_first_runs, 1, "the second install ran in parallel");
    first.map(drop).expect("first install");
    second.map(drop).expect("second install");
    assert_eq!(server.hit_count(), requests_per_install * 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn parallel_media_tool_installs_run_one_at_a_time() {
    let sandbox = Sandbox::new();
    let yt = payload("NEW-YT");
    let ff = payload("NEW-FFMPEG");
    let zip = good_zip(&[(FF_ENTRY, &ff)]);
    let routes = vec![
        ("/yt", Reply::Body(yt.clone())),
        ("/ff", Reply::Body(zip.clone())),
    ];

    assert_second_install_waits(routes, 2, |server| {
        run_media(
            sandbox.bin.clone(),
                source(server, "/yt", sha256(&yt)),
            source(server, "/ff", sha256(&zip)),
        )
    })
    .await;

    assert_tree(&snapshot(&sandbox.bin), &media_tree(&yt, &ff), "wrong result");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn parallel_whisper_installs_run_one_at_a_time() {
    let sandbox = Sandbox::new();
    old_whisper(&sandbox);
    let zip = new_whisper_zip();
    let routes = vec![("/whisper", Reply::Body(zip.clone()))];

    assert_second_install_waits(routes, 1, |server| {
        run_whisper(
            sandbox.bin.clone(),
                source(server, "/whisper", sha256(&zip)),
        )
    })
    .await;

    assert_tree(&snapshot(&sandbox.bin), &new_whisper_tree(), "wrong result");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn parallel_deno_installs_run_one_at_a_time() {
    let sandbox = Sandbox::new();
    let new = payload("NEW-DENO");
    let zip = good_zip(&[(DENO_ENTRY, &new)]);
    let routes = vec![("/deno", Reply::Body(zip.clone()))];

    assert_second_install_waits(routes, 1, |server| {
        run_deno(
            sandbox.bin.clone(),
                source(server, "/deno", sha256(&zip)),
        )
    })
    .await;

    assert_tree(
        &snapshot(&sandbox.bin),
        &expected(&[("deno.exe", Some(&new))]),
        "wrong result",
    );
}
