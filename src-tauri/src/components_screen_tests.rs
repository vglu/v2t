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

#[test]
fn the_pipeline_finds_a_downloaded_tool_and_its_neighbour() {
    let tmp = tempfile::tempdir().unwrap();
    let ext = if cfg!(windows) { ".exe" } else { "" };
    let files = [format!("pkg/bin/ffmpeg{ext}"), format!("pkg/bin/ffprobe{ext}")];
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let manifest = Manifest { components: vec![entry("ffmpeg", &files)] };
    let store = tmp.path().join("components");
    assert_eq!(downloaded_in(&store, &manifest, "ffmpeg"), None);
    install(tmp.path(), "ffmpeg", &files);
    let dir = store.join("ffmpeg").join("1.0.0").join("pkg").join("bin");
    assert_eq!(downloaded_in(&store, &manifest, "ffmpeg"), Some(dir.join(format!("ffmpeg{ext}"))));
    assert_eq!(downloaded_in(&store, &manifest, "ffprobe"), Some(dir.join(format!("ffprobe{ext}"))));
    assert_eq!(downloaded_in(&store, &manifest, "yt-dlp"), None);
}
