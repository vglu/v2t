//! Card 120: the Portable ZIP holds the same files as the Standard installer, beside the program.
//! Unpacked into a folder with spaces and Cyrillic in its path, every component is still found
//! there (empty store, no network). Nothing is fetched.

use super::*;

/// `resources` of the Standard overlay: the Portable ZIP uses the same targets
/// (`scripts/make-portable.mjs`).
fn overlay_targets() -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tauri.bundle.conf.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["bundle"]["resources"].as_object().unwrap().values().map(|t| t.as_str().unwrap().to_string()).collect()
}

/// The folder as the ZIP unpacks: `v2t.exe`, the marker, and every overlay target.
fn unpacked(exe_dir: &Path) {
    std::fs::create_dir_all(exe_dir).unwrap();
    std::fs::write(exe_dir.join("v2t.exe"), b"program").unwrap();
    std::fs::write(exe_dir.join(crate::portable::PORTABLE_MARKER), b"portable").unwrap();
    for target in overlay_targets() {
        let dest = exe_dir.join(&target);
        if target.ends_with('/') {
            std::fs::create_dir_all(&dest).unwrap();
            continue;
        }
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(dest, b"bundled").unwrap();
    }
}

#[cfg(windows)]
#[test]
fn from_a_folder_with_spaces_and_cyrillic_every_component_is_found() {
    let tmp = tempfile::tempdir().unwrap();
    let exe_dir = tmp.path().join("Мои программы v2t").join("v2t 2.0.26");
    let store = tmp.path().join("Данные пользователя").join("com.v2t.app").join("v2t").join("components");
    std::fs::create_dir_all(&store).unwrap();
    unpacked(&exe_dir);
    assert!(crate::portable::is_portable(&exe_dir));
    let manifest = Manifest::embedded().clone();
    for e in manifest.components.iter().filter(|e| e.in_standard()) {
        for f in &e.files {
            let name = Path::new(f).file_name().unwrap().to_string_lossy().to_string();
            let stem = name.strip_suffix(".exe").unwrap_or(&name).to_string();
            assert_eq!(
                tool_in(Some(&store), &manifest, &stem, Some(&exe_dir)),
                Some(exe_dir.join(&name)),
                "{}: {name}",
                e.name
            );
        }
    }
    // The store stays empty: finding files writes nothing.
    assert_eq!(std::fs::read_dir(&store).unwrap().count(), 0);
}
