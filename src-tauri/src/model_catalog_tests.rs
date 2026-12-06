//! Card 113: model catalog (pinned revision, SHA-256), the store (download, verify, delete, resume,
//! free space), pick-by-memory, 2.x pickup, settings migration and the uk language hint.
//! Written first (red); the implementation is in `whisper_catalog.rs` and `model_store.rs`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::components::{ComponentError, Fetch};
use crate::model_store::{
    FreeSpace, ModelError, ModelState, ModelStore, OsFreeSpace, SPACE_MARGIN_BYTES,
};
use crate::settings::AppSettings;
use crate::whisper_catalog::{
    catalog_entry, language_hint_key, pick_model_for_memory, suggest_smaller, WhisperModelCatalogEntry,
    DEFAULT_MODEL_ID, SILERO_VAD_MODEL, WHISPER_MODEL_CATALOG,
};

const REVISION: &str = "5359861c739e955e79d9a303bcbc70fb988958b1";

fn is_hex(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

// ---------- catalog content (facts from the HuggingFace API, written down in card 113) ----------

/// id, file, size in bytes, SHA-256 (LFS oid) — `https://huggingface.co/api/models/ggerganov/whisper.cpp`.
const PINNED: &[(&str, &str, u64, &str)] = &[
    ("large-v3-turbo", "ggml-large-v3-turbo.bin", 1624555275, "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69"),
    ("large-v3-turbo-q8_0", "ggml-large-v3-turbo-q8_0.bin", 874188075, "317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1"),
    ("large-v3-turbo-q5_0", "ggml-large-v3-turbo-q5_0.bin", 574041195, "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2"),
    ("large-v3-q5_0", "ggml-large-v3-q5_0.bin", 1081140203, "d75795ecff3f83b5faa89d1900604ad8c780abd5739fae406de19f23ecd98ad1"),
    ("medium-q5_0", "ggml-medium-q5_0.bin", 539212467, "19fea4b380c3a618ec4723c3eef2eb785ffba0d0538cf43f8f235e7b3b34220f"),
    ("small-q5_1", "ggml-small-q5_1.bin", 190085487, "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb"),
    ("small", "ggml-small.bin", 487601967, "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b"),
    ("base-q5_1", "ggml-base-q5_1.bin", 59707625, "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898"),
    ("tiny-q5_1", "ggml-tiny-q5_1.bin", 32152673, "818710568da3ca15689e31a743197b520007872ff9576237bda97bd1b469c3d7"),
];

#[test]
fn the_pinned_models_have_exactly_the_recorded_facts() {
    for (id, file, size, sha) in PINNED {
        let e = catalog_entry(id).unwrap_or_else(|| panic!("{id} is not in the catalog"));
        assert_eq!(e.file_name, *file, "{id}");
        assert_eq!(e.size_bytes, *size, "{id}");
        assert_eq!(e.sha256_hex, *sha, "{id}");
        assert_eq!(
            e.url,
            format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/{REVISION}/{file}"),
            "{id}"
        );
        assert!(e.downloadable(), "{id}");
    }
}

#[test]
fn silero_vad_is_a_catalog_component_with_a_pinned_sha256() {
    let e = catalog_entry("silero-vad").expect("silero-vad");
    assert_eq!(e.file_name, "ggml-silero-v6.2.0.bin");
    assert_eq!(e.size_bytes, 885098);
    assert_eq!(e.sha256_hex, "2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987");
    assert_eq!(
        e.url,
        "https://huggingface.co/ggml-org/whisper-vad/resolve/9ffd54a1e1ee413ddf265af9913beaf518d1639b/ggml-silero-v6.2.0.bin"
    );
    assert!(e.downloadable());
    assert_eq!(SILERO_VAD_MODEL.id, "silero-vad");
}

#[test]
fn every_downloadable_entry_is_pinned_and_checked_by_sha256() {
    let mut problems = Vec::new();
    for e in WHISPER_MODEL_CATALOG.iter().chain(std::iter::once(&SILERO_VAD_MODEL)) {
        if !e.downloadable() {
            continue;
        }
        if e.url.contains("/resolve/main/") || e.url.contains("latest") {
            problems.push(format!("{}: not pinned", e.id));
        }
        if !is_hex(e.sha256_hex, 64) {
            problems.push(format!("{}: no SHA-256", e.id));
        }
        if e.size_bytes == 0 || e.min_memory_mb == 0 {
            problems.push(format!("{}: size or memory missing", e.id));
        }
        if !e.url.ends_with(e.file_name) {
            problems.push(format!("{}: url does not end with the file name", e.id));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn ids_are_unique_and_the_default_is_turbo() {
    let mut seen = std::collections::HashSet::new();
    for e in WHISPER_MODEL_CATALOG {
        assert!(seen.insert(e.id.to_ascii_lowercase()), "{} twice", e.id);
    }
    assert_eq!(DEFAULT_MODEL_ID, "large-v3-turbo");
    assert!(catalog_entry(DEFAULT_MODEL_ID).unwrap().downloadable());
}

#[test]
fn models_of_2x_stay_in_the_catalog_under_their_old_file_names_and_are_not_downloaded() {
    // 2.x wrote these names into the models folder; the same names are looked up in 3.0.
    for (id, file) in [
        ("tiny", "ggml-tiny.bin"),
        ("base", "ggml-base.bin"),
        ("medium", "ggml-medium.bin"),
        ("large-v3", "ggml-large-v3.bin"),
        ("small.en-tdrz", "ggml-small.en-tdrz.bin"),
    ] {
        let e = catalog_entry(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(e.file_name, file);
        assert!(!e.downloadable(), "{id} has no SHA-256 pin: it is picked up, never downloaded");
        assert!(e.url.is_empty(), "{id} must have no download address");
        assert!(is_hex(e.sha1_hex, 40), "{id} is still checked by its 2.x SHA-1");
    }
    for (id, file) in [("small", "ggml-small.bin"), ("large-v3-turbo", "ggml-large-v3-turbo.bin")] {
        assert_eq!(catalog_entry(id).unwrap().file_name, file);
    }
}

#[test]
fn every_entry_has_memory_and_a_purpose_text_in_en_ru_uk() {
    let langs = [
        ("en", include_str!("../../src/locales/en/settings.json")),
        ("ru", include_str!("../../src/locales/ru/settings.json")),
        ("uk", include_str!("../../src/locales/uk/settings.json")),
    ];
    let lookup = |json: &serde_json::Value, key: &str| -> Option<String> {
        let mut cur = json;
        for part in key.strip_prefix("settings.")?.split('.') {
            cur = cur.get(part)?;
        }
        cur.as_str().map(str::to_string)
    };
    let mut keys: Vec<&str> = WHISPER_MODEL_CATALOG.iter().map(|e| e.purpose_key).collect();
    keys.push(SILERO_VAD_MODEL.purpose_key);
    keys.push(language_hint_key("uk", None).expect("uk hint"));
    for e in ModelError::samples() {
        keys.push(e.message_key());
    }
    for (lang, text) in langs {
        let json: serde_json::Value = serde_json::from_str(text).unwrap();
        for key in &keys {
            let v = lookup(&json, key).unwrap_or_default();
            assert!(!v.trim().is_empty(), "{lang}: missing text for {key}");
        }
    }
    for e in WHISPER_MODEL_CATALOG {
        assert!(e.min_memory_mb > 0, "{}", e.id);
    }
}

// ---------- the choice by memory ----------

#[test]
fn pick_by_memory_takes_the_best_model_that_fits() {
    let id = |mb| pick_model_for_memory(mb).map(|e| e.id);
    assert_eq!(id(8000), Some("large-v3-turbo"));
    assert_eq!(id(2500), Some("large-v3-turbo-q8_0"));
    assert_eq!(id(1800), Some("large-v3-turbo-q5_0"));
    assert_eq!(id(1600), Some("medium-q5_0"));
    assert_eq!(id(1100), Some("small"));
    assert_eq!(id(800), Some("small-q5_1"));
    assert_eq!(id(400), Some("base-q5_1"));
    assert_eq!(id(250), Some("tiny-q5_1"));
    assert_eq!(id(100), None);
}

#[test]
fn pick_by_memory_never_offers_a_model_it_cannot_download() {
    for mb in [100, 300, 700, 1000, 1500, 2000, 4000, 64000] {
        if let Some(e) = pick_model_for_memory(mb) {
            assert!(e.downloadable(), "{}", e.id);
            assert!(u64::from(e.min_memory_mb) <= mb);
        }
    }
}

#[test]
fn a_model_that_does_not_fit_gets_a_smaller_suggestion() {
    let big = catalog_entry("large-v3").unwrap();
    let s = suggest_smaller(big.id, 2000).expect("a smaller one fits");
    assert_eq!(s.id, "large-v3-turbo-q5_0");
    assert!(s.min_memory_mb < big.min_memory_mb);
    // It fits: nothing to suggest.
    assert!(suggest_smaller("large-v3-turbo", 8000).is_none());
    // Nothing fits at all.
    assert!(suggest_smaller("large-v3-turbo", 100).is_none());
    assert!(suggest_smaller("no-such-model", 2000).is_none());
}

// ---------- settings: the user's choice is not replaced ----------

#[test]
fn an_explicit_choice_in_old_settings_is_kept_and_only_a_new_install_gets_turbo() {
    // A stored file as a whole (every required field), with the model field set or absent.
    let load = |model: Option<&str>| -> AppSettings {
        let mut v = serde_json::to_value(AppSettings::default()).unwrap();
        let obj = v.as_object_mut().unwrap();
        match model {
            Some(m) => obj.insert("whisperModel".into(), m.into()),
            None => obj.remove("whisperModel"),
        };
        serde_json::from_value(v).unwrap()
    };
    let chosen = load(Some("medium"));
    assert_eq!(chosen.whisper_model, "medium");
    let chosen_base = load(Some("base"));
    assert_eq!(chosen_base.whisper_model, "base", "an explicit base is not turned into the default");
    let silent = load(None);
    assert_eq!(silent.whisper_model, "base", "2.x file without the field keeps meaning what it meant");
    assert_eq!(AppSettings::new_install(None).whisper_model, DEFAULT_MODEL_ID);
    // Every id 2.x could store still resolves.
    for id in ["tiny", "base", "small", "medium", "large-v3", "large-v3-turbo", "small.en-tdrz"] {
        assert!(catalog_entry(id).is_some(), "{id}");
    }
}

// ---------- the uk hint ----------

#[test]
fn ukrainian_gets_the_set_the_language_hint_unless_the_language_is_already_set() {
    let key = language_hint_key("uk", None).expect("hint");
    assert_eq!(language_hint_key("uk-UA", Some("auto")), Some(key));
    assert_eq!(language_hint_key("uk", Some("")), Some(key));
    assert_eq!(language_hint_key("uk", Some("uk")), None);
    assert_eq!(language_hint_key("uk", Some("ru")), None);
    assert_eq!(language_hint_key("en", None), None);
    assert_eq!(language_hint_key("ru", Some("auto")), None);
}

// ---------- the store ----------

struct FakeFetch {
    data: Vec<u8>,
    /// Stop with a network error after this many bytes of the first call that reaches it.
    break_at: Mutex<Option<usize>>,
    offsets: Mutex<Vec<u64>>,
    calls: AtomicUsize,
}

impl FakeFetch {
    fn new(data: &[u8]) -> Arc<Self> {
        Arc::new(Self {
            data: data.to_vec(),
            break_at: Mutex::new(None),
            offsets: Mutex::new(Vec::new()),
            calls: AtomicUsize::new(0),
        })
    }
    fn write(&self, dest: &Path, offset: u64) -> Result<(), ComponentError> {
        use std::io::Write;
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.offsets.lock().unwrap().push(offset);
        let cut = self.break_at.lock().unwrap().take();
        let end = cut.unwrap_or(self.data.len()).min(self.data.len());
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(offset == 0)
            .append(offset > 0)
            .open(dest)
            .map_err(|e| ComponentError::Io(e.to_string()))?;
        f.write_all(&self.data[offset as usize..end]).map_err(|e| ComponentError::Io(e.to_string()))?;
        if cut.is_some() {
            return Err(ComponentError::Network("connection broke".into()));
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl Fetch for Arc<FakeFetch> {
    async fn download(&self, _: &str, dest: &Path, _: u64, _: &CancellationToken) -> Result<(), ComponentError> {
        self.write(dest, 0)
    }
    async fn download_from(
        &self,
        _: &str,
        dest: &Path,
        offset: u64,
        _: u64,
        _: &CancellationToken,
    ) -> Result<(), ComponentError> {
        self.write(dest, offset)
    }
}

struct Free(u64);
impl FreeSpace for Free {
    fn free_bytes(&self, _: &Path) -> Option<u64> {
        Some(self.0)
    }
}

fn entry_for(data: &[u8], file: &str) -> &'static WhisperModelCatalogEntry {
    Box::leak(Box::new(WhisperModelCatalogEntry {
        id: Box::leak(file.trim_end_matches(".bin").to_string().into_boxed_str()),
        file_name: Box::leak(file.to_string().into_boxed_str()),
        url: "https://example.invalid/model.bin",
        size_bytes: data.len() as u64,
        sha256_hex: Box::leak(sha256_hex(data).into_boxed_str()),
        min_memory_mb: 1,
        ..WhisperModelCatalogEntry::EMPTY
    }))
}

fn payload() -> Vec<u8> {
    (0..4000u32).map(|i| (i % 251) as u8).collect()
}

fn store(dir: &Path, fetch: &Arc<FakeFetch>, free: u64) -> ModelStore<Arc<FakeFetch>, Free> {
    ModelStore::new(dir.to_path_buf(), fetch.clone(), Free(free))
}

fn dir_files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect()
}

#[tokio::test]
async fn a_download_with_the_right_sum_is_kept() {
    let data = payload();
    let entry = entry_for(&data, "ok.bin");
    let tmp = tempfile::tempdir().unwrap();
    let fetch = FakeFetch::new(&data);
    let s = store(tmp.path(), &fetch, u64::MAX);
    s.install(entry, false, &CancellationToken::new()).await.unwrap();
    assert_eq!(std::fs::read(tmp.path().join("ok.bin")).unwrap(), data);
    assert_eq!(s.status_of(entry).await.state, ModelState::Ready);
    assert_eq!(dir_files(tmp.path()).len(), 1, "no partial file is left");
}

#[tokio::test]
async fn a_wrong_sum_means_the_file_is_not_used_and_is_deleted() {
    let data = payload();
    let mut bad = data.clone();
    bad[10] ^= 0xff;
    let entry = entry_for(&data, "bad.bin");
    let tmp = tempfile::tempdir().unwrap();
    let fetch = FakeFetch::new(&bad);
    let s = store(tmp.path(), &fetch, u64::MAX);
    let err = s.install(entry, false, &CancellationToken::new()).await.unwrap_err();
    assert!(matches!(err, ModelError::Checksum { .. }), "{err:?}");
    assert!(dir_files(tmp.path()).is_empty(), "neither the model nor a partial stays");
    assert_eq!(s.status_of(entry).await.state, ModelState::Missing);
}

#[tokio::test]
async fn after_a_cut_the_download_goes_on_from_the_same_place_and_the_whole_file_is_checked() {
    let data = payload();
    let entry = entry_for(&data, "resume.bin");
    let tmp = tempfile::tempdir().unwrap();
    let fetch = FakeFetch::new(&data);
    *fetch.break_at.lock().unwrap() = Some(1500);
    let s = store(tmp.path(), &fetch, u64::MAX);
    let err = s.install(entry, false, &CancellationToken::new()).await.unwrap_err();
    assert!(matches!(err, ModelError::Network(_)), "{err:?}");
    let st = s.status_of(entry).await;
    assert_eq!(st.state, ModelState::Partial);
    assert_eq!(st.bytes_on_disk, 1500);

    s.install(entry, false, &CancellationToken::new()).await.unwrap();
    assert_eq!(*fetch.offsets.lock().unwrap(), vec![0, 1500], "the second call resumes at 1500");
    assert_eq!(std::fs::read(tmp.path().join("resume.bin")).unwrap(), data);
    assert_eq!(dir_files(tmp.path()).len(), 1);
}

#[tokio::test]
async fn a_resumed_file_that_does_not_add_up_is_deleted() {
    let data = payload();
    let mut bad = data.clone();
    bad[3000] ^= 1; // the damage lies in the part fetched after the cut
    let entry = entry_for(&data, "r2.bin");
    let tmp = tempfile::tempdir().unwrap();
    let first = FakeFetch::new(&data);
    *first.break_at.lock().unwrap() = Some(1000);
    let _ = store(tmp.path(), &first, u64::MAX).install(entry, false, &CancellationToken::new()).await;
    let second = FakeFetch::new(&bad);
    let err = store(tmp.path(), &second, u64::MAX)
        .install(entry, false, &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(matches!(err, ModelError::Checksum { .. }), "{err:?}");
    assert!(dir_files(tmp.path()).is_empty());
}

#[tokio::test]
async fn too_little_space_refuses_before_any_download() {
    let data = payload();
    let entry = entry_for(&data, "space.bin");
    let tmp = tempfile::tempdir().unwrap();
    let fetch = FakeFetch::new(&data);
    let need = data.len() as u64 + SPACE_MARGIN_BYTES;
    let s = store(tmp.path(), &fetch, need - 1);
    let err = s.install(entry, false, &CancellationToken::new()).await.unwrap_err();
    assert_eq!(err, ModelError::NoSpace { needed: need, free: need - 1 });
    assert_eq!(fetch.calls.load(Ordering::SeqCst), 0, "nothing was requested");
    assert!(dir_files(tmp.path()).is_empty());
    // Exactly enough is enough.
    store(tmp.path(), &fetch, need).install(entry, false, &CancellationToken::new()).await.unwrap();
}

#[tokio::test]
async fn the_space_check_counts_only_what_is_still_missing() {
    let data = payload();
    let entry = entry_for(&data, "space2.bin");
    let tmp = tempfile::tempdir().unwrap();
    let fetch = FakeFetch::new(&data);
    *fetch.break_at.lock().unwrap() = Some(3000);
    let _ = store(tmp.path(), &fetch, u64::MAX).install(entry, false, &CancellationToken::new()).await;
    let need = 1000 + SPACE_MARGIN_BYTES;
    let err = store(tmp.path(), &fetch, need - 1)
        .install(entry, false, &CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(err, ModelError::NoSpace { needed: need, free: need - 1 });
    store(tmp.path(), &fetch, need).install(entry, false, &CancellationToken::new()).await.unwrap();
}

#[tokio::test]
async fn a_model_of_2x_that_matches_its_sum_is_picked_up_without_any_download() {
    // A 2.x file: only a SHA-1 is known for it, no address.
    let data = b"abc".to_vec();
    let entry: &'static WhisperModelCatalogEntry = Box::leak(Box::new(WhisperModelCatalogEntry {
        id: "old",
        file_name: "ggml-old.bin",
        sha1_hex: "a9993e364706816aba3e25717850c26c9cd0d89d",
        min_memory_mb: 1,
        ..WhisperModelCatalogEntry::EMPTY
    }));
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("ggml-old.bin"), &data).unwrap();
    let fetch = FakeFetch::new(b"never used");
    let s = store(tmp.path(), &fetch, 0);
    assert_eq!(s.status_of(entry).await.state, ModelState::Ready);
    s.install(entry, false, &CancellationToken::new()).await.unwrap();
    assert_eq!(fetch.calls.load(Ordering::SeqCst), 0);
    assert_eq!(std::fs::read(tmp.path().join("ggml-old.bin")).unwrap(), data);
}

#[tokio::test]
async fn a_model_of_2x_that_is_absent_is_never_downloaded() {
    let entry: &'static WhisperModelCatalogEntry = Box::leak(Box::new(WhisperModelCatalogEntry {
        id: "old2",
        file_name: "ggml-old2.bin",
        sha1_hex: "a9993e364706816aba3e25717850c26c9cd0d89d",
        min_memory_mb: 1,
        ..WhisperModelCatalogEntry::EMPTY
    }));
    let tmp = tempfile::tempdir().unwrap();
    let fetch = FakeFetch::new(b"x");
    let err = store(tmp.path(), &fetch, u64::MAX)
        .install(entry, false, &CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(err, ModelError::NotDownloadable);
    assert_eq!(fetch.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_present_file_with_a_wrong_sum_is_reported_not_deleted_and_is_replaced_only_on_request() {
    let data = payload();
    let entry = entry_for(&data, "dmg.bin");
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("dmg.bin"), b"something else").unwrap();
    let fetch = FakeFetch::new(&data);
    let s = store(tmp.path(), &fetch, u64::MAX);
    assert_eq!(s.status_of(entry).await.state, ModelState::Damaged);
    let err = s.install(entry, false, &CancellationToken::new()).await.unwrap_err();
    assert_eq!(err, ModelError::Damaged);
    assert_eq!(std::fs::read(tmp.path().join("dmg.bin")).unwrap(), b"something else", "kept");
    assert_eq!(fetch.calls.load(Ordering::SeqCst), 0);
    // Asked to download again: replaced by the right file.
    s.install(entry, true, &CancellationToken::new()).await.unwrap();
    assert_eq!(std::fs::read(tmp.path().join("dmg.bin")).unwrap(), data);
}

#[tokio::test]
async fn a_failed_redownload_leaves_the_old_file_alone() {
    let data = payload();
    let mut bad = data.clone();
    bad[0] ^= 1;
    let entry = entry_for(&data, "keep.bin");
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("keep.bin"), b"old bytes").unwrap();
    let fetch = FakeFetch::new(&bad);
    let err = store(tmp.path(), &fetch, u64::MAX)
        .install(entry, true, &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(matches!(err, ModelError::Checksum { .. }));
    assert_eq!(std::fs::read(tmp.path().join("keep.bin")).unwrap(), b"old bytes");
}

#[tokio::test]
async fn remove_deletes_the_model_and_its_partial_file() {
    let data = payload();
    let entry = entry_for(&data, "rm.bin");
    let tmp = tempfile::tempdir().unwrap();
    let fetch = FakeFetch::new(&data);
    *fetch.break_at.lock().unwrap() = Some(100);
    let s = store(tmp.path(), &fetch, u64::MAX);
    let _ = s.install(entry, false, &CancellationToken::new()).await;
    assert_eq!(s.status_of(entry).await.state, ModelState::Partial);
    s.remove(entry).await.unwrap();
    assert!(dir_files(tmp.path()).is_empty());
    s.install(entry, false, &CancellationToken::new()).await.unwrap();
    s.remove(entry).await.unwrap();
    assert!(dir_files(tmp.path()).is_empty());
    s.remove(entry).await.unwrap(); // nothing there: not an error
}

#[tokio::test]
async fn silero_vad_goes_through_the_same_path() {
    let data = payload();
    let silero: &'static WhisperModelCatalogEntry = Box::leak(Box::new(WhisperModelCatalogEntry {
        id: SILERO_VAD_MODEL.id,
        file_name: "ggml-silero-test.bin",
        ..*entry_for(&data, "x.bin")
    }));
    let tmp = tempfile::tempdir().unwrap();
    let fetch = FakeFetch::new(&data);
    store(tmp.path(), &fetch, u64::MAX).install(silero, false, &CancellationToken::new()).await.unwrap();
    assert!(tmp.path().join("ggml-silero-test.bin").is_file());
}

#[tokio::test]
async fn a_cancel_keeps_the_partial_file_for_the_next_try() {
    let data = payload();
    let entry = entry_for(&data, "cancel.bin");
    let tmp = tempfile::tempdir().unwrap();
    let fetch = FakeFetch::new(&data);
    let cancel = CancellationToken::new();
    cancel.cancel();
    let err = store(tmp.path(), &fetch, u64::MAX).install(entry, false, &cancel).await.unwrap_err();
    assert_eq!(err, ModelError::Cancelled);
    assert_eq!(fetch.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn statuses_list_the_whole_catalog_with_the_default_marked() {
    let tmp = tempfile::tempdir().unwrap();
    let fetch = FakeFetch::new(b"");
    let list = store(tmp.path(), &fetch, 0).statuses().await;
    assert_eq!(list.len(), WHISPER_MODEL_CATALOG.len() + 1, "all models and Silero VAD");
    assert!(list.iter().all(|m| m.state == ModelState::Missing));
    let default: Vec<_> = list.iter().filter(|m| m.is_default).collect();
    assert_eq!(default.len(), 1);
    assert_eq!(default[0].id, DEFAULT_MODEL_ID);
    let old = list.iter().find(|m| m.id == "base").unwrap();
    assert!(old.legacy_2x && !old.downloadable);
}

#[test]
fn the_free_space_of_a_real_folder_can_be_read() {
    let tmp = tempfile::tempdir().unwrap();
    let free = OsFreeSpace.free_bytes(tmp.path());
    assert!(free.is_some_and(|n| n > 0), "{free:?}");
}

#[test]
fn every_error_has_a_text_key_and_a_plain_message() {
    for e in ModelError::samples() {
        assert!(e.message_key().starts_with("settings.models.error."), "{e:?}");
        assert!(!e.to_string().is_empty());
    }
}

// ---------- the real fetcher: Range ----------

#[tokio::test]
async fn the_http_fetcher_asks_for_a_range_and_appends_the_206_body() {
    use std::io::{Read, Write};
    let data = payload();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/m.bin", listener.local_addr().unwrap());
    let body = data.clone();
    let seen = Arc::new(Mutex::new(String::new()));
    let seen2 = seen.clone();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let n = stream.read(&mut buf).unwrap();
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        *seen2.lock().unwrap() = req.clone();
        let from: usize = req
            .lines()
            .find_map(|l| l.to_ascii_lowercase().strip_prefix("range: bytes=").map(str::to_string))
            .and_then(|r| r.trim_end_matches('-').trim().parse().ok())
            .expect("a Range header");
        let rest = &body[from..];
        let head = format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\n\r\n",
            rest.len(),
            from,
            body.len() - 1,
            body.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(rest).unwrap();
    });
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("m.part");
    std::fs::write(&dest, &data[..1234]).unwrap();
    crate::components::HttpFetch::for_tests()
        .download_from(&url, &dest, 1234, data.len() as u64, &CancellationToken::new())
        .await
        .unwrap();
    server.join().unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), data);
    assert!(seen.lock().unwrap().to_ascii_lowercase().contains("range: bytes=1234-"));
}

#[tokio::test]
async fn the_http_fetcher_starts_again_when_the_server_ignores_the_range() {
    use std::io::{Read, Write};
    let data = payload();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/m.bin", listener.local_addr().unwrap());
    let body = data.clone();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf).unwrap();
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(&body).unwrap();
    });
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("m.part");
    std::fs::write(&dest, &data[..500]).unwrap();
    crate::components::HttpFetch::for_tests()
        .download_from(&url, &dest, 500, data.len() as u64, &CancellationToken::new())
        .await
        .unwrap();
    server.join().unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), data, "not 500 bytes of the start twice");
}
