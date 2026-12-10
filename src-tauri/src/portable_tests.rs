//! Card 120: the portable marker, the update switch for card 122, the startup message and
//! "nothing is written into the program folder".

use super::*;
use crate::settings::{load_from, save_to, AppSettings, SecretSlot, SecretStore};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

/// The folder of an unpacked ZIP, with spaces and Cyrillic in the path.
fn unpacked(tmp: &Path, marker: bool) -> PathBuf {
    let dir = tmp.join("Мои программы v2t").join("v2t 2.0.26");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("v2t.exe"), b"program").unwrap();
    if marker {
        fs::write(dir.join(PORTABLE_MARKER), b"portable").unwrap();
    }
    dir
}

fn listing(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

#[test]
fn the_marker_name_is_fixed() {
    assert_eq!(PORTABLE_MARKER, "portable.txt");
}

#[test]
fn a_folder_with_the_marker_is_portable() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(is_portable(&unpacked(tmp.path(), true)));
}

#[test]
fn a_folder_without_the_marker_is_not_portable() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(!is_portable(&unpacked(tmp.path(), false)));
    assert!(!is_portable(&tmp.path().join("missing folder")));
}

#[test]
fn a_folder_named_like_the_marker_is_not_the_marker() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = unpacked(tmp.path(), false);
    fs::create_dir_all(dir.join(PORTABLE_MARKER)).unwrap();
    assert!(!is_portable(&dir));
}

#[test]
fn with_the_marker_the_app_update_does_not_offer_an_install() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(!app_update_allowed_in(Some(&unpacked(tmp.path(), true))));
}

#[test]
fn an_installed_copy_may_offer_an_install() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(app_update_allowed_in(Some(&unpacked(tmp.path(), false))));
    // The program folder is unknown: nothing says portable.
    assert!(app_update_allowed_in(None));
}

#[test]
fn the_startup_message_names_webview2_and_keeps_the_error() {
    let text = startup_failure_text("CreateWebview: 0x80070002");
    assert!(text.contains("WebView2"), "{text}");
    assert!(text.contains("https://developer.microsoft.com/microsoft-edge/webview2/"), "{text}");
    assert!(text.contains("CreateWebview: 0x80070002"), "{text}");
    // Russian too: the owner's users read it.
    assert!(text.contains("не смог открыть окно"), "{text}");
}

// ── Nothing is written into the program folder ───────────────────────────────

#[derive(Default)]
struct MemoryStore(RefCell<BTreeMap<String, String>>);

impl SecretStore for MemoryStore {
    fn get(&self, slot: SecretSlot) -> Result<Option<String>, String> {
        Ok(self.0.borrow().get(&format!("{slot:?}")).cloned())
    }
    fn set(&self, slot: SecretSlot, value: &str) -> Result<(), String> {
        let mut m = self.0.borrow_mut();
        if value.trim().is_empty() {
            m.remove(&format!("{slot:?}"));
        } else {
            m.insert(format!("{slot:?}"), value.to_string());
        }
        Ok(())
    }
}

#[test]
fn saving_settings_and_keys_leaves_the_portable_folder_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let exe_dir = unpacked(tmp.path(), true);
    let before = listing(&exe_dir);
    // The data folder of an installed copy (app_config_dir); never the program folder.
    let config = tmp.path().join("AppData").join("com.v2t.app").join("settings.json");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    let store = MemoryStore::default();

    let mut s = AppSettings::default();
    s.api_key = "sk-portable-key".into();
    s.gemini_api_key = "gm-portable-key".into();
    s.hf_token = "hf-portable-token".into();
    save_to(&config, &store, &s).unwrap();
    let mut loaded = load_from(&config, &store).unwrap();
    loaded.filename_template = "other-{title}.{ext}".into();
    save_to(&config, &store, &loaded).unwrap();

    assert_eq!(listing(&exe_dir), before, "something was written beside the program");
    assert_eq!(before, vec!["portable.txt".to_string(), "v2t.exe".to_string()]);
    let text = fs::read_to_string(&config).unwrap();
    for key in ["sk-portable-key", "gm-portable-key", "hf-portable-token"] {
        assert!(!text.contains(key), "{key} is in settings.json");
    }
    assert_eq!(store.get(SecretSlot::ApiKey).unwrap().as_deref(), Some("sk-portable-key"));
}

/// The writers of settings, keys and data never ask for the program folder: they use the per-user
/// folders of Tauri (`app_config_dir`, `app_data_dir`) and the OS credential store.
#[test]
fn writers_of_settings_and_keys_do_not_use_the_program_folder() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in [
        "settings.rs",
        "settings_file.rs",
        "api_key_store.rs",
        "gemini_key_store.rs",
        "hf_token_store.rs",
        "api_token_store.rs",
        "brief_key_store.rs",
        "session_log.rs",
        "queue_persist.rs",
        "model_download.rs",
        "tool_download.rs",
    ] {
        let all = fs::read_to_string(src.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        // Production code only: tests may run the test binary itself.
        let text = all.split("#[cfg(test)]").next().unwrap();
        for needle in ["current_exe", "exe_dir", "resource_dir"] {
            assert!(!text.contains(needle), "{file} mentions {needle}");
        }
    }
    let settings = fs::read_to_string(src.join("settings.rs")).unwrap();
    assert!(settings.contains(".app_config_dir()"));
}
