//! Card 117: the Standard installer puts the manifest components beside the program
//! (`tauri.bundle.conf.json`, filled by `scripts/prepare-bundle.mjs`). With an empty store and no
//! network the pipeline must run those files; a newer download still wins. Nothing is fetched.

use super::*;

/// `resources` of the installer overlay: source (under `src-tauri`) -> target in the install folder.
fn overlay_resources() -> Vec<(String, String)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tauri.bundle.conf.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let map = v["bundle"]["resources"].as_object().expect("bundle.resources is a map");
    map.iter().map(|(k, t)| (k.clone(), t.as_str().unwrap().to_string())).collect()
}

/// The install folder the way NSIS leaves it: every target of the overlay, beside the program.
fn installed(exe_dir: &Path) {
    std::fs::create_dir_all(exe_dir).unwrap();
    for (_, target) in overlay_resources() {
        let dest = exe_dir.join(&target);
        // A folder of resources (card 118: `licenses/`) lands as a folder.
        if target.ends_with('/') {
            std::fs::create_dir_all(&dest).unwrap();
            continue;
        }
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(dest, b"bundled").unwrap();
    }
}

#[test]
fn every_resource_of_the_overlay_lands_beside_the_program() {
    let res = overlay_resources();
    assert!(!res.is_empty());
    assert!(res.iter().any(|(src, _)| src.starts_with("bundle-staging/")));
    // Other entries are the resources of tauri.conf.json, kept because the overlay replaces them.
    for (src, target) in res.iter().filter(|(src, _)| src.starts_with("bundle-staging/")) {
        assert!(
            Path::new(target).file_name().map(|n| n.to_string_lossy().to_string()) == Some(target.clone()),
            "{target} is not a bare file name: the app looks for bundled files beside the program"
        );
    }
}

#[test]
fn the_overlay_holds_every_file_of_the_manifest() {
    let targets: Vec<String> = overlay_resources().into_iter().map(|(_, t)| t).collect();
    // The Standard installer is the Windows x64 one; entries with `"bundle": false` (Vulkan) are
    // downloaded on request.
    let standard = Manifest::parse(include_str!("../components.manifest.json")).unwrap().for_platform(Some("windows-x64"));
    for e in standard.components.iter().filter(|e| e.in_standard()) {
        for f in &e.files {
            let name = Path::new(f).file_name().unwrap().to_string_lossy().to_string();
            assert!(targets.contains(&name), "{}: {name} is missing from the installer", e.name);
        }
    }
}

#[cfg(windows)]
#[test]
fn without_network_and_with_an_empty_store_the_bundled_files_are_run() {
    let tmp = tempfile::tempdir().unwrap();
    let (exe_dir, store) = (tmp.path().join("app"), tmp.path().join("data").join("components"));
    std::fs::create_dir_all(&store).unwrap();
    installed(&exe_dir);
    let manifest = Manifest::embedded().clone();
    for (stem, file) in [
        ("yt-dlp", "yt-dlp.exe"),
        ("deno", "deno.exe"),
        ("ffmpeg", "ffmpeg.exe"),
        ("ffprobe", "ffprobe.exe"),
        ("whisper-cli", "whisper-cli.exe"),
    ] {
        assert_eq!(tool_in(Some(&store), &manifest, stem, Some(&exe_dir)), Some(exe_dir.join(file)), "{stem}");
    }
}

#[cfg(windows)]
#[test]
fn a_downloaded_version_still_wins_over_the_bundled_file() {
    let tmp = tempfile::tempdir().unwrap();
    let (exe_dir, store) = (tmp.path().join("app"), tmp.path().join("data").join("components"));
    installed(&exe_dir);
    let manifest = Manifest::embedded().clone();
    let e = manifest.get("yt-dlp").unwrap();
    let dir = store.join("yt-dlp").join(&e.version);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("yt-dlp.exe"), b"downloaded").unwrap();
    let ptr = serde_json::json!({ "version": POINTER_FORMAT, "current": e.version, "previous": null });
    std::fs::write(store.join("yt-dlp").join("pointer.json"), ptr.to_string()).unwrap();
    assert_eq!(tool_in(Some(&store), &manifest, "yt-dlp", Some(&exe_dir)), Some(dir.join("yt-dlp.exe")));
}

/// ADR 0006: the Standard installer brings the processor build of whisper-cli, so a local
/// transcription needs no download and no path in the settings; the Vulkan build is not there.
#[test]
fn the_installer_carries_the_processor_whisper_cli_and_not_the_vulkan_build() {
    let res = overlay_resources();
    assert!(
        res.contains(&("bundle-staging/whisper-cli/whisper-cli.exe".to_string(), "whisper-cli.exe".to_string())),
        "{res:?}"
    );
    assert!(!res.iter().any(|(src, _)| src.contains("whisper-cli-vulkan")), "{res:?}");
}
