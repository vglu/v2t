//! Card 119: the Lite installer carries only the program (`tauri.lite.conf.json`). On the first run
//! the data folder is empty and there may be no network: the screen of components must still name
//! what is missing and how much it weighs (from the manifest), without a fetch and without a panic.

use super::*;

fn overlay(name: &str) -> serde_json::Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn the_lite_overlay_carries_no_component_and_installs_for_the_current_user() {
    let lite = overlay("tauri.lite.conf.json");
    assert_eq!(lite["bundle"]["targets"], serde_json::json!(["nsis"]));
    assert_eq!(lite["bundle"]["windows"]["nsis"]["installMode"], "currentUser");
    // Without `resources` the overlay keeps those of tauri.conf.json (the font licence only).
    if let Some(res) = lite["bundle"].get("resources") {
        let text = res.to_string();
        assert!(!text.contains("bundle-staging"), "Lite must not carry the bundle: {text}");
        for e in &Manifest::embedded().components {
            for f in &e.files {
                let name = Path::new(f).file_name().unwrap().to_string_lossy().to_string();
                assert!(!text.contains(&name), "Lite must not carry {name}");
            }
        }
    }
    let standard = overlay("tauri.bundle.conf.json");
    assert_eq!(
        lite["bundle"]["windows"]["webviewInstallMode"],
        standard["bundle"]["windows"]["webviewInstallMode"],
        "WebView2 the same way as Standard"
    );
}

#[test]
fn standard_and_lite_share_the_identifier_and_the_version() {
    let base = overlay("tauri.conf.json");
    assert_eq!(base["identifier"], "com.v2t.app");
    assert!(base["version"].is_string());
    for name in ["tauri.bundle.conf.json", "tauri.lite.conf.json"] {
        let o = overlay(name);
        // An overlay that set its own would split the data folder or the update path (card 124).
        assert!(o.get("identifier").is_none(), "{name} sets identifier");
        assert!(o.get("version").is_none(), "{name} sets version");
        assert!(o.get("productName").is_none(), "{name} sets productName");
    }
}

#[tokio::test]
async fn with_an_empty_data_folder_and_no_network_every_component_is_named_with_its_size() {
    let tmp = tempfile::tempdir().unwrap();
    // Lite: the install folder holds only the program; the data folder is new and empty.
    let (exe_dir, root) = (tmp.path().join("app"), tmp.path().join("data"));
    std::fs::create_dir_all(&exe_dir).unwrap();
    std::fs::write(exe_dir.join("Video to Text.exe"), b"app").unwrap();
    let bin = root.join("v2t").join("bin");
    let manifest = Manifest::embedded().clone();
    let by_name = manifest.clone();
    let exe = exe_dir.clone();
    let m = ComponentManager::new(
        root.clone(),
        manifest.clone(),
        env!("CARGO_PKG_VERSION"),
        // Never called: `statuses` is offline. A fetch would fail, there is no server.
        HttpFetch::for_tests(),
        ProcessLaunch,
        BusyRegistry::default(),
    )
    .with_hints(Box::new(move |name: &str| {
        let e = by_name.get(name).unwrap();
        hints_for(e, None, Some(&exe), Some(&bin))
    }));

    let list = m.statuses().await;
    let names: Vec<&str> = list.iter().map(|s| s.name.as_str()).collect();
    let want: Vec<&str> = manifest.components.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, want, "every component of the manifest is named");
    for (s, e) in list.iter().zip(&manifest.components) {
        assert_eq!(s.source, None, "{}: nothing to run yet", s.name);
        assert_eq!(s.installed, None, "{}", s.name);
        assert_eq!(s.error, None, "{}: an empty store is not damage", s.name);
        assert!(s.compatible, "{}: offered to this app", s.name);
        assert_eq!(s.size_bytes, e.total_size(), "{}: the size is the manifest's", s.name);
        assert_eq!(s.disk_bytes, 0, "{}", s.name);
    }
    let total: u64 = list.iter().map(|s| s.size_bytes).sum();
    assert_eq!(total, manifest.components.iter().map(|e| e.total_size()).sum::<u64>());
    assert!(total > 0);
    // Looking does not write: the data folder of a first run stays as it was.
    assert!(!root.join("components").exists());
}
