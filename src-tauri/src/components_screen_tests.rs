//! Card 115: what the screen of components needs from the engine (error codes, free space,
//! sizes, and the downloaded file the pipeline runs). No network: nothing is fetched.

use super::*;
use sha2::{Digest, Sha256};

struct Free(u64);

impl crate::model_store::FreeSpace for Free {
    fn free_bytes(&self, _: &Path) -> Option<u64> {
        Some(self.0)
    }
}

fn entry(name: &str, files: &[&str]) -> ComponentEntry {
    ComponentEntry {
        name: name.to_string(),
        version: "1.0.0".to_string(),
        url: "https://example.invalid/t.zip".to_string(),
        size: 1000,
        sha256: hex::encode(Sha256::digest(b"x")),
        archive: ArchiveKind::Zip,
        files: files.iter().map(|f| f.to_string()).collect(),
        entry: files[0].to_string(),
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

fn manager(root: &Path, entries: Vec<ComponentEntry>) -> ComponentManager<HttpFetch, ProcessLaunch> {
    ComponentManager::new(
        root.to_path_buf(),
        Manifest { components: entries },
        "3.0.0",
        HttpFetch::new(),
        ProcessLaunch,
        BusyRegistry::default(),
    )
}

/// Put a version into the store the way a finished update leaves it.
fn install(root: &Path, name: &str, files: &[&str]) {
    let dir = root.join("components").join(name);
    for f in files {
        let path = dir.join("1.0.0").join(f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"12345").unwrap();
    }
    std::fs::write(dir.join("pointer.json"), r#"{"version":1,"current":"1.0.0","previous":null}"#).unwrap();
}

#[tokio::test]
async fn a_short_disk_refuses_before_the_download_with_both_numbers() {
    let tmp = tempfile::tempdir().unwrap();
    let m = manager(tmp.path(), vec![entry("tool", &["tool.exe"])]).with_free_space(Box::new(Free(10)));
    let err = m.update("tool", &CancellationToken::new()).await.unwrap_err();
    match err {
        ComponentError::NoSpace { needed, free } => {
            assert!(needed > 1000, "{needed}");
            assert_eq!(free, 10);
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_status_says_the_download_size_and_the_space_taken() {
    let tmp = tempfile::tempdir().unwrap();
    let m = manager(tmp.path(), vec![entry("tool", &["tool.exe", "lib.dll"])]);
    let before = &m.statuses().await[0];
    assert_eq!((before.size_bytes, before.disk_bytes), (1000, 0));
    install(tmp.path(), "tool", &["tool.exe", "lib.dll"]);
    let after = &m.statuses().await[0];
    assert!(after.disk_bytes >= 10, "{}", after.disk_bytes);
}

#[tokio::test]
async fn a_status_says_where_the_file_is_and_where_it_comes_from() {
    let tmp = tempfile::tempdir().unwrap();
    let m = manager(tmp.path(), vec![entry("tool", &["tool.exe"])]);
    let before = &m.statuses().await[0];
    assert_eq!((before.path.clone(), before.source_host.as_str()), (None, "example.invalid"));
    install(tmp.path(), "tool", &["tool.exe"]);
    let file = tmp.path().join("components").join("tool").join("1.0.0").join("tool.exe");
    assert_eq!(m.statuses().await[0].path.as_deref(), file.to_str());
}

#[test]
fn every_failure_the_screen_tells_apart_has_its_own_code() {
    let codes: Vec<&str> = [
        ComponentError::Checksum { expected: "a".into(), got: "b".into() },
        ComponentError::Network("x".into()),
        ComponentError::NoSpace { needed: 2, free: 1 },
        ComponentError::ProbeFailed("x".into()),
        ComponentError::Busy("x".into()),
        ComponentError::Cancelled,
    ]
    .iter()
    .map(ComponentError::code)
    .collect();
    assert_eq!(codes, ["checksum", "network", "no_space", "probe_failed", "busy", "cancelled"]);
}

fn exe(stem: &str) -> String {
    format!("{stem}{}", if cfg!(windows) { ".exe" } else { "" })
}

fn touch(path: &Path) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"12345").unwrap();
    path.to_path_buf()
}

/// A store with one downloaded version of ffmpeg, the way a finished update leaves it.
fn downloaded(root: &Path, version: &str) -> PathBuf {
    let dir = root.join("components").join("ffmpeg");
    let file = touch(&dir.join(version).join(exe("ffmpeg")));
    touch(&dir.join(version).join(exe("ffprobe")));
    std::fs::write(
        dir.join("pointer.json"),
        format!(r#"{{"version":1,"current":"{version}","previous":null}}"#),
    )
    .unwrap();
    file
}

fn ffmpeg_manifest(bundled: Option<&str>) -> Manifest {
    let mut e = entry("ffmpeg", &[&exe("ffmpeg")]);
    e.bundled_version = bundled.map(str::to_string);
    Manifest { components: vec![e] }
}

/// The whole chain, as the pipeline and the readiness check call it: a manual path, else what the
/// component manager downloaded, else a file in `bin` beside the program.
#[test]
fn the_chain_is_manual_then_downloaded_then_bin() {
    let tmp = tempfile::tempdir().unwrap();
    let program = tmp.path().join("program");
    let data = tmp.path().join("data");
    let in_bin = touch(&program.join("bin").join(exe("ffmpeg")));
    let _env = test_env::enter(test_env::Env {
        store: None,
        manifest: Some(ffmpeg_manifest(None)),
        exe_dir: Some(program),
    });
    let run = |manual: Option<&Path>| {
        crate::deps::resolve_tool_path(manual.and_then(Path::to_str), "ffmpeg")
    };
    let report = || crate::deps::report_tool_paths(None, None, None).ffmpeg_path;
    assert_eq!(run(None), Some(in_bin));

    let stored = downloaded(&data, "1.0.0");
    // The start of the app is what points the pipeline at the store.
    crate::components_commands::start_in(data);
    assert_eq!(run(None), Some(stored.clone()));
    assert_eq!(report().as_deref(), stored.to_str());

    let mine = touch(&tmp.path().join("mine").join(exe("ffmpeg")));
    assert_eq!(run(Some(&mine)), Some(mine.clone()));
}

/// R7: the screen and the run choose by one rule (ADR 0004).
#[tokio::test]
async fn the_screen_and_the_run_take_the_same_version() {
    let tmp = tempfile::tempdir().unwrap();
    let program = tmp.path().join("program");
    let bundled = touch(&program.join(exe("ffmpeg")));
    downloaded(tmp.path(), "7.0");
    let manifest = ffmpeg_manifest(Some("7.1"));
    let hint = bundled.clone();
    let m = ComponentManager::new(
        tmp.path().to_path_buf(),
        manifest.clone(),
        "3.0.0",
        HttpFetch::new(),
        ProcessLaunch,
        BusyRegistry::default(),
    )
    .with_hints(Box::new(move |_| SourceHints {
        bundled: Some(Bundled { version: "7.1".into(), path: hint.clone() }),
        ..Default::default()
    }));
    let seen = m.statuses().await.remove(0);
    assert_eq!((seen.source, seen.active_version.as_deref()), (Some(Source::Bundled), Some("7.1")));

    let _env = test_env::enter(test_env::Env {
        store: Some(tmp.path().join("components")),
        manifest: Some(manifest),
        exe_dir: Some(program),
    });
    assert_eq!(crate::deps::resolve_tool_path(None, "ffmpeg"), Some(bundled));
}

#[test]
fn the_pipeline_finds_a_downloaded_tool_and_its_neighbour() {
    let tmp = tempfile::tempdir().unwrap();
    let ext = if cfg!(windows) { ".exe" } else { "" };
    let files = [format!("pkg/bin/ffmpeg{ext}"), format!("pkg/bin/ffprobe{ext}")];
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let manifest = Manifest { components: vec![entry("ffmpeg", &files)] };
    let store = tmp.path().join("components");
    let find = |stem| tool_in(Some(&store), &manifest, stem, None);
    assert_eq!(find("ffmpeg"), None);
    install(tmp.path(), "ffmpeg", &files);
    let dir = store.join("ffmpeg").join("1.0.0").join("pkg").join("bin");
    assert_eq!(find("ffmpeg"), Some(dir.join(format!("ffmpeg{ext}"))));
    assert_eq!(find("ffprobe"), Some(dir.join(format!("ffprobe{ext}"))));
    assert_eq!(find("yt-dlp"), None);
}
