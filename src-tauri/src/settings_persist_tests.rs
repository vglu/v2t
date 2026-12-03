//! Settings persistence tests (card 53).
//!
//! They use only the seam (`load_from`, `save_to`, `SecretStore`) and the
//! serialized wire shape, so they compile against the pre-fix seam commit too.
//! The OS keyring and the real config directory are never touched.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::settings::{load_from, save_to, AppSettings, SecretSlot, SecretStore};

const SLOTS: [SecretSlot; 3] = [
    SecretSlot::ApiKey,
    SecretSlot::GeminiApiKey,
    SecretSlot::HfToken,
];
/// Entries of the fake store: `SLOTS` plus the REST token (`rest_secrets_tests`).
const ENTRIES: [SecretSlot; 4] = [
    SecretSlot::ApiKey,
    SecretSlot::GeminiApiKey,
    SecretSlot::HfToken,
    SecretSlot::ApiBearerToken,
];

fn index(slot: SecretSlot) -> usize {
    ENTRIES.iter().position(|s| *s == slot).unwrap()
}

#[derive(Default)]
struct FakeStore {
    entries: RefCell<[Option<String>; 4]>,
    get_fails: bool,
    set_fails: bool,
    /// `set` reports success but nothing is stored.
    set_is_lost: bool,
}

impl FakeStore {
    fn holding(values: [&str; 3]) -> Self {
        let store = Self::default();
        for (slot, value) in SLOTS.into_iter().zip(values) {
            store.entries.borrow_mut()[index(slot)] = Some(value.to_string());
        }
        store
    }

    fn entry(&self, slot: SecretSlot) -> Option<String> {
        self.entries.borrow()[index(slot)].clone()
    }

    fn snapshot(&self) -> [Option<String>; 3] {
        SLOTS.map(|slot| self.entry(slot))
    }
}

impl SecretStore for FakeStore {
    fn get(&self, slot: SecretSlot) -> Result<Option<String>, String> {
        if self.get_fails {
            return Err("credential store unavailable".into());
        }
        Ok(self.entry(slot))
    }

    fn set(&self, slot: SecretSlot, value: &str) -> Result<(), String> {
        if value.trim().is_empty() {
            // Mirrors the real stores: deletion errors are swallowed.
            self.entries.borrow_mut()[index(slot)] = None;
            return Ok(());
        }
        if self.set_fails {
            return Err("credential store unavailable".into());
        }
        if !self.set_is_lost {
            self.entries.borrow_mut()[index(slot)] = Some(value.to_string());
        }
        Ok(())
    }
}

struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn path(&self) -> PathBuf {
        self.dir.path().join("settings.json")
    }

    fn backup(&self) -> PathBuf {
        self.dir.path().join("settings.json.bak")
    }

    /// Writes a settings file as an older build would leave it: keys in plaintext.
    fn write_plaintext(&self, keys: [&str; 3]) {
        let mut s = AppSettings::default();
        s.filename_template = "mine-{title}.{ext}".into();
        s.api_key = keys[0].into();
        s.gemini_api_key = keys[1].into();
        s.hf_token = keys[2].into();
        fs::write(self.path(), serde_json::to_string_pretty(&s).unwrap()).unwrap();
    }

    fn file_names_containing(&self, needle: &str) -> Vec<String> {
        let mut out = Vec::new();
        for entry in fs::read_dir(self.dir.path()).unwrap() {
            let entry = entry.unwrap();
            if !entry.file_type().unwrap().is_file() {
                continue;
            }
            let bytes = fs::read(entry.path()).unwrap();
            if String::from_utf8_lossy(&bytes).contains(needle) {
                out.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        out.sort();
        out
    }
}

fn json_at(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

/// What the webview does with a loaded value before sending it back.
fn through_webview(s: &AppSettings) -> AppSettings {
    serde_json::from_value(serde_json::to_value(s).unwrap()).unwrap()
}

// ── yt-dlp configuration files (card 70) ─────────────────────────────────────

#[test]
fn a_stored_file_without_the_ignore_config_field_loads_as_enabled() {
    let fx = Fixture::new();
    fx.write_plaintext(["", "", ""]);
    let mut doc = json_at(&fx.path());
    doc.as_object_mut().unwrap().remove("ytDlpIgnoreConfig");
    fs::write(fx.path(), serde_json::to_vec_pretty(&doc).unwrap()).unwrap();

    let loaded = load_from(&fx.path(), &FakeStore::default()).unwrap();

    assert!(loaded.yt_dlp_ignore_config);
}

#[test]
fn a_disabled_ignore_config_survives_saves_of_other_settings() {
    let fx = Fixture::new();
    let store = FakeStore::default();
    let mut s = AppSettings::default();
    s.yt_dlp_ignore_config = false;
    save_to(&fx.path(), &store, &s).unwrap();

    let mut loaded = load_from(&fx.path(), &store).unwrap();
    assert!(!loaded.yt_dlp_ignore_config);
    loaded.filename_template = "other-{title}.{ext}".into();
    save_to(&fx.path(), &store, &through_webview(&loaded)).unwrap();

    assert_eq!(json_at(&fx.path())["ytDlpIgnoreConfig"], false);
    assert!(!load_from(&fx.path(), &store).unwrap().yt_dlp_ignore_config);
}

// ── "key was not read" is not "delete the key" ───────────────────────────────

#[test]
fn failed_get_then_save_keeps_every_stored_entry() {
    let fx = Fixture::new();
    fx.write_plaintext(["", "", ""]);
    let mut store = FakeStore::holding(["sk-api", "gm-key", "hf-tok"]);
    let before = store.snapshot();

    store.get_fails = true;
    let loaded = load_from(&fx.path(), &store).unwrap();
    store.get_fails = false;
    save_to(&fx.path(), &store, &loaded).unwrap();

    assert_eq!(store.snapshot(), before);
}

#[test]
fn unread_mark_survives_the_webview_round_trip_and_stays_off_disk() {
    let fx = Fixture::new();
    fx.write_plaintext(["", "", ""]);
    let mut store = FakeStore::holding(["sk-api", "gm-key", "hf-tok"]);
    let before = store.snapshot();

    store.get_fails = true;
    let loaded = load_from(&fx.path(), &store).unwrap();
    store.get_fails = false;
    let wire = serde_json::to_value(&loaded).unwrap();
    assert_eq!(
        wire["unreadSecrets"],
        serde_json::json!(["apiKey", "geminiApiKey", "hfToken", "apiBearerToken"])
    );

    save_to(&fx.path(), &store, &through_webview(&loaded)).unwrap();

    assert_eq!(store.snapshot(), before);
    assert!(json_at(&fx.path()).get("unreadSecrets").is_none());
}

#[test]
fn readable_store_sends_no_unread_mark() {
    let fx = Fixture::new();
    let store = FakeStore::default();
    let loaded = load_from(&fx.path(), &store).unwrap();
    assert!(serde_json::to_value(&loaded)
        .unwrap()
        .get("unreadSecrets")
        .is_none());
}

#[test]
fn unread_and_empty_does_not_drop_the_key_that_is_only_in_the_file() {
    let fx = Fixture::new();
    fx.write_plaintext(["sk-file", "gm-file", "hf-file"]);
    let mut store = FakeStore::default();

    store.get_fails = true;
    let mut loaded = load_from(&fx.path(), &store).unwrap();
    store.get_fails = false;
    loaded.api_key.clear();
    loaded.gemini_api_key.clear();
    loaded.hf_token.clear();
    save_to(&fx.path(), &store, &loaded).unwrap();

    let file = json_at(&fx.path());
    assert_eq!(file["apiKey"], "sk-file");
    assert_eq!(file["geminiApiKey"], "gm-file");
    assert_eq!(file["hfToken"], "hf-file");
    assert_eq!(store.snapshot(), [None, None, None]);
}

#[test]
fn unavailable_store_still_saves_other_settings_and_keeps_file_only_keys() {
    let fx = Fixture::new();
    fx.write_plaintext(["sk-file", "gm-file", "hf-file"]);
    let store = FakeStore {
        get_fails: true,
        set_fails: true,
        ..FakeStore::default()
    };

    let mut loaded = load_from(&fx.path(), &store).unwrap();
    assert_eq!(loaded.api_key, "sk-file");
    loaded.filename_template = "changed-{title}.{ext}".into();
    save_to(&fx.path(), &store, &loaded).unwrap();

    let file = json_at(&fx.path());
    assert_eq!(file["filenameTemplate"], "changed-{title}.{ext}");
    assert_eq!(file["apiKey"], "sk-file");
    assert_eq!(file["geminiApiKey"], "gm-file");
    assert_eq!(file["hfToken"], "hf-file");
}

#[test]
fn new_key_that_cannot_be_stored_is_an_error_and_never_reaches_disk() {
    let fx = Fixture::new();
    fx.write_plaintext(["", "", ""]);
    let before = fs::read(fx.path()).unwrap();
    let store = FakeStore {
        set_fails: true,
        ..FakeStore::default()
    };

    let mut s = load_from(&fx.path(), &store).unwrap();
    s.api_key = "sk-typed".into();

    assert!(save_to(&fx.path(), &store, &s).is_err());
    assert_eq!(fs::read(fx.path()).unwrap(), before);
    assert!(fx.file_names_containing("sk-typed").is_empty());
}

#[test]
fn unread_slot_with_a_typed_key_is_stored_as_usual() {
    let fx = Fixture::new();
    fx.write_plaintext(["", "", ""]);
    let mut store = FakeStore::holding(["sk-old", "gm-old", "hf-old"]);

    store.get_fails = true;
    let mut loaded = load_from(&fx.path(), &store).unwrap();
    store.get_fails = false;
    loaded.api_key = "sk-new".into();
    save_to(&fx.path(), &store, &loaded).unwrap();

    assert_eq!(store.entry(SecretSlot::ApiKey).as_deref(), Some("sk-new"));
    assert!(fx.file_names_containing("sk-new").is_empty());
}

#[test]
fn cleared_field_without_unread_mark_still_deletes_the_entry() {
    let fx = Fixture::new();
    fx.write_plaintext(["", "", ""]);
    let store = FakeStore::holding(["sk-api", "gm-key", "hf-tok"]);

    let mut loaded = load_from(&fx.path(), &store).unwrap();
    loaded.api_key.clear();
    save_to(&fx.path(), &store, &through_webview(&loaded)).unwrap();

    assert_eq!(store.entry(SecretSlot::ApiKey), None);
    assert_eq!(
        store.entry(SecretSlot::GeminiApiKey).as_deref(),
        Some("gm-key")
    );
    assert_eq!(store.entry(SecretSlot::HfToken).as_deref(), Some("hf-tok"));
}

// ── Reading the file ─────────────────────────────────────────────────────────

#[test]
fn missing_file_gives_defaults() {
    let fx = Fixture::new();
    let loaded = load_from(&fx.path(), &FakeStore::default()).unwrap();
    assert_eq!(loaded, AppSettings::default());
}

/// Card 74: the file that said where the key belongs is gone, so the key must
/// not be paired with the default (OpenAI) address.
#[test]
fn missing_file_does_not_pair_a_stored_key_with_the_default_address() {
    let fx = Fixture::new();
    let store = FakeStore::holding(["sk-other-provider", "gm-key", "hf-tok"]);

    let loaded = load_from(&fx.path(), &store).unwrap();
    assert_eq!(loaded.api_base_url, "");
    assert_eq!(loaded.api_key, "sk-other-provider");

    // Saving something else keeps the key and still invents no address.
    save_to(&fx.path(), &store, &through_webview(&loaded)).unwrap();
    let reloaded = load_from(&fx.path(), &store).unwrap();
    assert_eq!(reloaded.api_base_url, "");
    assert_eq!(
        store.entry(SecretSlot::ApiKey).as_deref(),
        Some("sk-other-provider")
    );
}

/// Card 74: a key that could not be read may still be there after a restart.
#[test]
fn missing_file_with_an_unreadable_store_gives_no_default_address() {
    let fx = Fixture::new();
    let store = FakeStore {
        get_fails: true,
        ..FakeStore::default()
    };

    let loaded = load_from(&fx.path(), &store).unwrap();

    assert_eq!(loaded.api_base_url, "");
}

#[test]
fn unreadable_path_is_an_error_and_not_defaults() {
    let fx = Fixture::new();
    // An interior NUL fails with InvalidInput, not NotFound, on every platform,
    // while `Path::exists` reports it as simply absent.
    let path = fx.dir.path().join("settings\0.json");
    assert!(load_from(&path, &FakeStore::default()).is_err());
}

#[test]
fn broken_json_is_an_error() {
    let fx = Fixture::new();
    fs::write(fx.path(), b"{ \"apiModel\": ").unwrap();
    assert!(load_from(&fx.path(), &FakeStore::default()).is_err());
    assert_eq!(fs::read(fx.path()).unwrap(), b"{ \"apiModel\": ");
}

#[test]
fn save_over_broken_file_keeps_a_byte_copy_of_each_broken_version() {
    let fx = Fixture::new();
    let first: &[u8] = b"{ broken one \xff\xfe";
    let second: &[u8] = b"{ broken two";

    let copies_of = |wanted: &[u8]| {
        fs::read_dir(fx.dir.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p != &fx.path())
            .filter(|p| fs::read(p).unwrap() == wanted)
            .count()
    };

    fs::write(fx.path(), first).unwrap();
    save_to(&fx.path(), &FakeStore::default(), &AppSettings::default()).unwrap();
    assert_eq!(copies_of(first), 1);

    fs::write(fx.path(), second).unwrap();
    save_to(&fx.path(), &FakeStore::default(), &AppSettings::default()).unwrap();
    assert_eq!(copies_of(first), 1, "first broken copy was overwritten");
    assert_eq!(copies_of(second), 1);
    load_from(&fx.path(), &FakeStore::default()).unwrap();
}

#[test]
fn save_over_broken_file_does_not_replace_the_last_good_backup() {
    let fx = Fixture::new();
    let store = FakeStore::default();
    let mut good = AppSettings::default();
    good.filename_template = "good-{title}.{ext}".into();
    save_to(&fx.path(), &store, &good).unwrap();
    save_to(&fx.path(), &store, &good).unwrap();

    fs::write(fx.path(), b"{ broken").unwrap();
    save_to(&fx.path(), &store, &AppSettings::default()).unwrap();

    assert_eq!(
        json_at(&fx.backup())["filenameTemplate"],
        "good-{title}.{ext}"
    );
}

// ── Atomic write ─────────────────────────────────────────────────────────────

#[test]
fn save_keeps_the_previous_version_as_a_backup() {
    let fx = Fixture::new();
    let store = FakeStore::default();
    let mut s = AppSettings::default();
    s.filename_template = "v1".into();
    save_to(&fx.path(), &store, &s).unwrap();
    s.filename_template = "v2".into();
    save_to(&fx.path(), &store, &s).unwrap();

    assert_eq!(json_at(&fx.path())["filenameTemplate"], "v2");
    assert_eq!(json_at(&fx.backup())["filenameTemplate"], "v1");
}

#[test]
fn a_reader_never_sees_a_half_written_file() {
    let fx = Fixture::new();
    let path = fx.path();
    let mut s = AppSettings::default();
    s.filename_template = "x".repeat(2_000_000);
    save_to(&path, &FakeStore::default(), &s).unwrap();

    let done = AtomicBool::new(false);
    let bad_reads = std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let store = FakeStore::default();
            let mut bad = Vec::new();
            while !done.load(Ordering::SeqCst) {
                match load_from(&path, &store) {
                    Ok(read) if read.filename_template.len() == 2_000_000 => {}
                    Ok(_) => bad.push("unexpected contents".to_string()),
                    Err(e) => bad.push(e),
                }
            }
            bad
        });
        for _ in 0..40 {
            save_to(&path, &FakeStore::default(), &s).unwrap();
        }
        done.store(true, Ordering::SeqCst);
        reader.join().unwrap()
    });

    assert!(bad_reads.is_empty(), "first bad read: {}", bad_reads[0]);
}

#[test]
fn concurrent_saves_all_succeed_and_leave_no_temp_files() {
    let fx = Fixture::new();
    let path = fx.path();
    std::thread::scope(|scope| {
        for worker in 0..6 {
            let path = &path;
            scope.spawn(move || {
                let store = FakeStore::default();
                let mut s = AppSettings::default();
                s.filename_template = format!("{worker}").repeat(100_000 + worker * 7_000);
                for _ in 0..15 {
                    save_to(path, &store, &s).unwrap();
                }
            });
        }
    });

    load_from(&path, &FakeStore::default()).unwrap();
    load_from(&fx.backup(), &FakeStore::default()).unwrap();
    let mut names: Vec<String> = fs::read_dir(fx.dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["settings.json", "settings.json.bak"]);
}

#[test]
fn no_copy_keeps_plaintext_of_a_key_that_is_in_the_store() {
    let fx = Fixture::new();
    fx.write_plaintext(["sk-stale", "gm-stale", "hf-stale"]);
    let store = FakeStore::holding(["sk-stale", "gm-stale", "hf-stale"]);
    let mut s = AppSettings::default();
    s.api_key = "sk-stale".into();
    s.gemini_api_key = "gm-stale".into();
    s.hf_token = "hf-stale".into();

    save_to(&fx.path(), &store, &s).unwrap();

    assert!(fx.backup().is_file(), "previous version must be kept");
    for key in ["sk-stale", "gm-stale", "hf-stale"] {
        assert_eq!(fx.file_names_containing(key), Vec::<String>::new());
    }
}

// ── Moving keys from the file into the store ─────────────────────────────────

#[test]
fn migrated_keys_are_removed_from_the_file_and_its_copies() {
    let fx = Fixture::new();
    fx.write_plaintext(["sk-file", "gm-file", "hf-file"]);
    let store = FakeStore::default();

    let loaded = load_from(&fx.path(), &store).unwrap();

    assert_eq!(loaded.api_key, "sk-file");
    assert_eq!(store.entry(SecretSlot::ApiKey).as_deref(), Some("sk-file"));
    assert_eq!(store.entry(SecretSlot::HfToken).as_deref(), Some("hf-file"));
    for key in ["sk-file", "gm-file", "hf-file"] {
        assert_eq!(fx.file_names_containing(key), Vec::<String>::new());
    }
    assert_eq!(
        json_at(&fx.path())["filenameTemplate"],
        "mine-{title}.{ext}"
    );
}

#[test]
fn stale_plaintext_is_removed_when_the_store_already_has_a_key() {
    let fx = Fixture::new();
    fx.write_plaintext(["sk-stale", "gm-stale", "hf-stale"]);
    let store = FakeStore::holding(["sk-live", "gm-live", "hf-live"]);

    let loaded = load_from(&fx.path(), &store).unwrap();

    assert_eq!(loaded.api_key, "sk-live");
    for key in ["sk-stale", "gm-stale", "hf-stale"] {
        assert_eq!(fx.file_names_containing(key), Vec::<String>::new());
    }
}

#[test]
fn migration_leaves_unknown_fields_in_the_file() {
    let fx = Fixture::new();
    fx.write_plaintext(["sk-file", "", ""]);
    let mut raw = json_at(&fx.path());
    raw["fromANewerBuild"] = serde_json::json!({ "keep": true });
    fs::write(fx.path(), serde_json::to_vec(&raw).unwrap()).unwrap();

    load_from(&fx.path(), &FakeStore::default()).unwrap();

    let file = json_at(&fx.path());
    assert_eq!(file["apiKey"], "");
    assert_eq!(file["fromANewerBuild"]["keep"], true);
}

#[test]
fn key_stays_in_the_file_when_the_store_rejects_it() {
    let fx = Fixture::new();
    fx.write_plaintext(["sk-file", "gm-file", "hf-file"]);
    let store = FakeStore {
        set_fails: true,
        ..FakeStore::default()
    };

    let loaded = load_from(&fx.path(), &store).unwrap();

    assert_eq!(loaded.api_key, "sk-file");
    assert_eq!(json_at(&fx.path())["apiKey"], "sk-file");
}

#[test]
fn key_stays_in_the_file_when_the_store_cannot_read_it_back() {
    let fx = Fixture::new();
    fx.write_plaintext(["sk-file", "gm-file", "hf-file"]);
    let store = FakeStore {
        set_is_lost: true,
        ..FakeStore::default()
    };

    let loaded = load_from(&fx.path(), &store).unwrap();
    assert_eq!(json_at(&fx.path())["apiKey"], "sk-file");

    save_to(&fx.path(), &store, &loaded).unwrap();
    assert_eq!(json_at(&fx.path())["apiKey"], "sk-file");
}

#[test]
fn a_chosen_download_interval_survives_a_reload() {
    let fx = Fixture::new();
    let store = FakeStore::default();
    // The settings screen allows whole seconds starting from one.
    let chosen = AppSettings {
        download_min_interval_ms: 1_000,
        download_jitter_ms: 500,
        ..AppSettings::default()
    };
    save_to(&fx.path(), &store, &chosen).unwrap();

    let loaded = load_from(&fx.path(), &store).unwrap();

    assert_eq!(loaded.download_min_interval_ms, 1_000);
    assert_eq!(loaded.download_jitter_ms, 500);
}

#[test]
fn failed_file_rewrite_during_migration_does_not_fail_load() {
    let fx = Fixture::new();
    fx.write_plaintext(["sk-file", "", ""]);
    // A directory where the backup belongs makes the rewrite impossible.
    fs::create_dir(fx.backup()).unwrap();

    let loaded = load_from(&fx.path(), &FakeStore::default()).unwrap();

    assert_eq!(loaded.api_key, "sk-file");
    assert_eq!(json_at(&fx.path())["apiKey"], "sk-file");
}
