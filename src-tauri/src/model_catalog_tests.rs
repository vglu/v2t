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
    // Models of 2.x, pinned to the same revision (card 113, Q5; LFS oid = SHA-256).
    ("tiny", "ggml-tiny.bin", 77691713, "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21"),
    ("base", "ggml-base.bin", 147951465, "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe"),
    ("medium", "ggml-medium.bin", 1533763059, "6c14d5adee5f86394037b4e4e8b59f1673b6cee10e3cf0b11bbdbee79c156208"),
    ("large-v3", "ggml-large-v3.bin", 3095033483, "64d182b440b98d5203c4f9bd541544d84c605196c4f7b845dfa11fb23594d1e2"),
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
fn ids_are_unique_and_the_default_is_the_bundled_q8_turbo() {
    let mut seen = std::collections::HashSet::new();
    for e in WHISPER_MODEL_CATALOG {
        assert!(seen.insert(e.id.to_ascii_lowercase()), "{} twice", e.id);
    }
    // Owner decision 2026-12-19: the compressed turbo ships with the Standard build, so a new
    // installation works at once without downloading a model.
    assert_eq!(DEFAULT_MODEL_ID, "large-v3-turbo-q8_0");
    assert!(catalog_entry(DEFAULT_MODEL_ID).unwrap().downloadable());
}

#[test]
fn models_of_2x_keep_their_old_file_names_and_only_the_unpinned_one_is_not_downloaded() {
    // 2.x wrote these names into the models folder; the same names are looked up in 3.0.
    for (id, file) in [("tiny", "ggml-tiny.bin"), ("base", "ggml-base.bin"), ("medium", "ggml-medium.bin"), ("large-v3", "ggml-large-v3.bin")] {
        let e = catalog_entry(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(e.file_name, file);
        assert!(e.downloadable(), "{id} is pinned to the same revision now: the 2.x default `base` downloads again");
    }
    // The only one left without a SHA-256: picked up by its old SHA-1, never downloaded.
    let e = catalog_entry("small.en-tdrz").unwrap();
    assert_eq!(e.file_name, "ggml-small.en-tdrz.bin");
    assert!(!e.downloadable(), "small.en-tdrz has no SHA-256 pin");
    assert!(e.url.is_empty());
    assert!(is_hex(e.sha1_hex, 40));
    for (id, file) in [("small", "ggml-small.bin"), ("large-v3-turbo", "ggml-large-v3-turbo.bin")] {
        assert_eq!(catalog_entry(id).unwrap().file_name, file);
    }
}

/// Card 161: the window does not list or offer the tinydiarize model, but the REST API (which
/// keeps `labelSpeakers` until 4.0) still finds it and plans a decode with it.
#[test]
fn card161_the_tinydiarize_model_is_for_rest_not_for_the_window() {
    use crate::decode_plan::DecodePlan;
    use crate::settings::TranscriptionMode;
    use crate::whisper_catalog::{list_models_for_ui, REST_SPEAKERS_MODEL};

    assert!(list_models_for_ui().iter().all(|m| m.id != "small.en-tdrz"));
    assert!(WHISPER_MODEL_CATALOG.iter().all(|e| e.id != "small.en-tdrz"));
    assert_eq!(catalog_entry("small.en-tdrz"), Some(&REST_SPEAKERS_MODEL));
    assert_eq!(catalog_entry(" Small.EN-tdrz "), Some(&REST_SPEAKERS_MODEL));

    let settings = AppSettings {
        transcription_mode: TranscriptionMode::LocalWhisper,
        export_webvtt: true,
        label_speakers: true,
        language: Some("en".into()),
        whisper_model: "base".into(),
        ..AppSettings::default()
    };
    let plan = DecodePlan::from_settings(&settings, None).unwrap();
    assert!(plan.tdrz());
    let dir = tempfile::tempdir().unwrap();
    let launch = plan.whisper_launch(dir.path()).unwrap();
    assert_eq!(launch.model.id, "small.en-tdrz");
    assert!(launch.tdrz);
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
    // Owner decision 2026-12-19: where both turbo builds fit, the recommended (default) q8_0 wins.
    assert_eq!(id(8000), Some("large-v3-turbo-q8_0"));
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
fn the_best_pick_on_a_roomy_machine_is_the_default_model() {
    assert_eq!(pick_model_for_memory(64000).map(|e| e.id), Some(DEFAULT_MODEL_ID));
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
        if offset > 0 && offset as usize >= self.data.len() {
            // A real server: a range that starts at or after the end is not satisfiable.
            return Err(ComponentError::Network("HTTP 416 Range Not Satisfiable".into()));
        }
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

/// Card 115 (F1): the sum counted when a download ends is remembered, so a look at the statuses
/// does not read 1.6 GB again. Here the bytes change behind an unchanged size and time: only a
/// second reading of the file could notice.
#[tokio::test]
async fn the_sum_of_a_finished_download_is_not_counted_again() {
    let data = payload();
    let entry = entry_for(&data, "cached.bin");
    let tmp = tempfile::tempdir().unwrap();
    let s = store(tmp.path(), &FakeFetch::new(&data), u64::MAX);
    s.install(entry, false, &CancellationToken::new()).await.unwrap();
    let file = tmp.path().join("cached.bin");
    let stamp = std::fs::metadata(&file).unwrap().modified().unwrap();
    std::fs::write(&file, vec![0u8; data.len()]).unwrap();
    std::fs::File::options().write(true).open(&file).unwrap().set_modified(stamp).unwrap();
    assert_eq!(s.status_of(entry).await.state, ModelState::Ready);
}

#[tokio::test]
async fn a_status_says_where_the_file_is_and_where_it_comes_from() {
    let data = payload();
    let entry = entry_for(&data, "where.bin");
    let tmp = tempfile::tempdir().unwrap();
    let s = store(tmp.path(), &FakeFetch::new(&data), u64::MAX);
    let before = s.status_of(entry).await;
    assert_eq!((before.path, before.source_host.as_deref()), (None, Some("example.invalid")));
    s.install(entry, false, &CancellationToken::new()).await.unwrap();
    let after = s.status_of(entry).await;
    assert_eq!(after.path.as_deref(), tmp.path().join("where.bin").to_str());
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
    // Card 161: the window does not offer the tinydiarize model any more.
    assert!(list.iter().all(|m| m.id != "small.en-tdrz"));
    let base = list.iter().find(|m| m.id == "base").unwrap();
    assert!(!base.legacy_2x && base.downloadable);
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

// ====================================================================================
// Batch after QA / security review (card 113): one downloader, resume at the end, cancel in
// the middle, redirects, links.
// ====================================================================================

use crate::components::HttpFetch;
use crate::model_download::download_catalog_bin_with;
use crate::progress::{JobEvent, ProgressSink, SinkHandle};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

struct NoopSink;
impl ProgressSink for NoopSink {
    fn emit(&self, _: JobEvent) {}
}

fn sink() -> SinkHandle {
    Arc::new(NoopSink)
}

fn range_from(req: &str) -> Option<u64> {
    req.lines()
        .find_map(|l| l.to_ascii_lowercase().strip_prefix("range: bytes=").map(str::to_string))
        .and_then(|r| r.trim_end_matches('-').trim().parse().ok())
}

/// A server answering like a real one: 200 without Range, 206 with it, 416 for a start at or after the end.
fn full_response(s: &mut TcpStream, req: &str, data: &[u8]) {
    match range_from(req) {
        Some(from) if from as usize >= data.len() => {
            let head = format!(
                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nContent-Range: bytes */{}\r\n\r\n",
                data.len()
            );
            let _ = s.write_all(head.as_bytes());
        }
        Some(from) => {
            let rest = &data[from as usize..];
            let head = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\n\r\n",
                rest.len(),
                from,
                data.len() - 1,
                data.len()
            );
            let _ = s.write_all(head.as_bytes());
            let _ = s.write_all(rest);
        }
        None => {
            let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", data.len()).as_bytes());
            let _ = s.write_all(data);
        }
    }
}

struct TestServer {
    url: String,
    ranges: Arc<Mutex<Vec<Option<u64>>>>,
    stop: Arc<AtomicBool>,
}

impl TestServer {
    fn requests(&self) -> usize {
        self.ranges.lock().unwrap().len()
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// `handler(stream, request text, number of this request)` runs on its own thread per connection.
fn serve(handler: impl Fn(&mut TcpStream, &str, usize) + Send + Sync + 'static) -> TestServer {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/m.bin", listener.local_addr().unwrap());
    let ranges = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let (r2, s2) = (ranges.clone(), stop.clone());
    let handler = Arc::new(handler);
    std::thread::spawn(move || {
        while !s2.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    // An accepted socket may inherit the listener's non-blocking mode (Windows).
                    let _ = stream.set_nonblocking(false);
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let number = {
                        let mut r = r2.lock().unwrap();
                        r.push(range_from(&req));
                        r.len() - 1
                    };
                    let h = handler.clone();
                    std::thread::spawn(move || h(&mut stream, &req, number));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    });
    TestServer { url, ranges, stop }
}

fn serve_data(data: Vec<u8>) -> TestServer {
    serve(move |s, req, _| full_response(s, req, &data))
}

fn entry_at(data: &[u8], file: &str, url: &str) -> &'static WhisperModelCatalogEntry {
    Box::leak(Box::new(WhisperModelCatalogEntry {
        url: Box::leak(url.to_string().into_boxed_str()),
        ..*entry_for(data, file)
    }))
}

fn part_of(dir: &Path, file: &str) -> PathBuf {
    dir.join(format!("{file}.v2t-part"))
}

// ---------- Q1 + S1: the path job.rs and the old command call is the checked one ----------

async fn job_path<F: Fetch, S: FreeSpace>(
    entry: &'static WhisperModelCatalogEntry,
    store: &ModelStore<F, S>,
    cancel: &CancellationToken,
) -> Result<(), String> {
    download_catalog_bin_with(&sink(), entry, store, cancel).await
}

#[tokio::test]
async fn job_path_a_wrong_sum_is_an_error_and_the_file_is_not_used() {
    let data = payload();
    let mut bad = data.clone();
    bad[7] ^= 1;
    let entry = entry_for(&data, "jp-bad.bin");
    let tmp = tempfile::tempdir().unwrap();
    let fetch = FakeFetch::new(&bad);
    let err = job_path(entry, &store(tmp.path(), &fetch, u64::MAX), &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(err.to_ascii_lowercase().contains("checksum"), "{err}");
    assert!(dir_files(tmp.path()).is_empty(), "no model and no partial stay");
}

#[tokio::test]
async fn job_path_an_entry_without_sha256_is_never_downloaded() {
    let data = payload();
    let entry: &'static WhisperModelCatalogEntry = Box::leak(Box::new(WhisperModelCatalogEntry {
        sha256_hex: "",
        sha1_hex: "a9993e364706816aba3e25717850c26c9cd0d89d",
        ..*entry_for(&data, "jp-nosum.bin")
    }));
    let tmp = tempfile::tempdir().unwrap();
    let fetch = FakeFetch::new(&data);
    let err = job_path(entry, &store(tmp.path(), &fetch, u64::MAX), &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(!err.is_empty());
    assert_eq!(fetch.calls.load(Ordering::SeqCst), 0, "nothing was requested");
    assert!(dir_files(tmp.path()).is_empty());
}

#[tokio::test]
async fn job_path_too_little_space_refuses_before_the_request() {
    let data = payload();
    let entry = entry_for(&data, "jp-space.bin");
    let tmp = tempfile::tempdir().unwrap();
    let fetch = FakeFetch::new(&data);
    let err = job_path(entry, &store(tmp.path(), &fetch, 1000), &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(err.to_ascii_lowercase().contains("space"), "{err}");
    assert_eq!(fetch.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn job_path_resumes_after_a_cut() {
    let data = payload();
    let entry = entry_for(&data, "jp-resume.bin");
    let tmp = tempfile::tempdir().unwrap();
    let fetch = FakeFetch::new(&data);
    *fetch.break_at.lock().unwrap() = Some(1500);
    let s = store(tmp.path(), &fetch, u64::MAX);
    assert!(job_path(entry, &s, &CancellationToken::new()).await.is_err());
    assert_eq!(std::fs::metadata(part_of(tmp.path(), "jp-resume.bin")).unwrap().len(), 1500);
    job_path(entry, &s, &CancellationToken::new()).await.unwrap();
    assert_eq!(*fetch.offsets.lock().unwrap(), vec![0, 1500]);
    assert_eq!(std::fs::read(tmp.path().join("jp-resume.bin")).unwrap(), data);
}

#[tokio::test]
async fn job_path_a_stream_longer_than_the_catalog_size_is_an_error_and_the_part_is_deleted() {
    let data = payload();
    let mut long = data.clone();
    long.extend_from_slice(&[9u8; 64]);
    // No Content-Length: the limit has to hold on the bytes that arrive.
    let server = serve(move |s, _, _| {
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
        let _ = s.write_all(&long);
    });
    let entry = entry_at(&data, "jp-long.bin", &server.url);
    let tmp = tempfile::tempdir().unwrap();
    let s = ModelStore::new(tmp.path().to_path_buf(), HttpFetch::for_tests(), Free(u64::MAX));
    let err = job_path(entry, &s, &CancellationToken::new()).await.unwrap_err();
    assert!(err.to_ascii_lowercase().contains("larger"), "{err}");
    assert!(dir_files(tmp.path()).is_empty(), "no .v2t-part is left");
}

#[tokio::test]
async fn job_path_a_damaged_pinned_file_is_not_replaced_silently() {
    let data = payload();
    let entry = entry_for(&data, "jp-dmg.bin");
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("jp-dmg.bin"), b"other").unwrap();
    let fetch = FakeFetch::new(&data);
    let err = job_path(entry, &store(tmp.path(), &fetch, u64::MAX), &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(err.to_ascii_lowercase().contains("damaged"), "{err}");
    assert_eq!(std::fs::read(tmp.path().join("jp-dmg.bin")).unwrap(), b"other");
    assert_eq!(fetch.calls.load(Ordering::SeqCst), 0);
}

// ---------- Q2: a part that is already the whole file ----------

#[tokio::test]
async fn a_complete_part_with_the_right_sum_is_placed_without_asking_the_server() {
    let data = payload();
    let server = serve_data(data.clone());
    let entry = entry_at(&data, "full-ok.bin", &server.url);
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(part_of(tmp.path(), "full-ok.bin"), &data).unwrap();
    let s = ModelStore::new(tmp.path().to_path_buf(), HttpFetch::for_tests(), Free(u64::MAX));
    s.install(entry, false, &CancellationToken::new()).await.unwrap();
    assert_eq!(server.requests(), 0, "a Range past the end would answer 416");
    assert_eq!(std::fs::read(tmp.path().join("full-ok.bin")).unwrap(), data);
    assert_eq!(dir_files(tmp.path()).len(), 1);
}

#[tokio::test]
async fn a_complete_part_with_a_wrong_sum_is_deleted_and_fetched_again_from_zero() {
    let data = payload();
    let mut bad = data.clone();
    bad[100] ^= 1;
    let server = serve_data(data.clone());
    let entry = entry_at(&data, "full-bad.bin", &server.url);
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(part_of(tmp.path(), "full-bad.bin"), &bad).unwrap();
    let s = ModelStore::new(tmp.path().to_path_buf(), HttpFetch::for_tests(), Free(u64::MAX));
    s.install(entry, false, &CancellationToken::new()).await.unwrap();
    assert_eq!(*server.ranges.lock().unwrap(), vec![None], "one request, no Range");
    assert_eq!(std::fs::read(tmp.path().join("full-bad.bin")).unwrap(), data);
}

#[tokio::test]
async fn a_complete_part_is_not_requested_through_the_fake_either() {
    let data = payload();
    let entry = entry_for(&data, "fk-full.bin");
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(part_of(tmp.path(), "fk-full.bin"), &data).unwrap();
    let fetch = FakeFetch::new(&data);
    store(tmp.path(), &fetch, u64::MAX).install(entry, false, &CancellationToken::new()).await.unwrap();
    assert_eq!(fetch.calls.load(Ordering::SeqCst), 0);

    let mut bad = data.clone();
    bad[5] ^= 1;
    let entry = entry_for(&data, "fk-full2.bin");
    std::fs::write(part_of(tmp.path(), "fk-full2.bin"), &bad).unwrap();
    store(tmp.path(), &fetch, u64::MAX).install(entry, false, &CancellationToken::new()).await.unwrap();
    assert_eq!(*fetch.offsets.lock().unwrap(), vec![0]);
}

// ---------- Q3: cancel in the middle of a transfer ----------

#[tokio::test]
async fn a_cancel_in_the_middle_keeps_the_part_and_the_next_try_resumes_from_it() {
    let data = payload();
    let body = data.clone();
    let (sent_tx, sent_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let (sent_tx, release_rx) = (Mutex::new(sent_tx), Mutex::new(release_rx));
    let server = serve(move |s, req, n| {
        if n == 0 {
            let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes());
            let _ = s.write_all(&body[..1500]);
            let _ = s.flush();
            let _ = sent_tx.lock().unwrap().send(());
            let _ = release_rx.lock().unwrap().recv_timeout(Duration::from_secs(10));
        } else {
            full_response(s, req, &body);
        }
    });
    let entry = entry_at(&data, "mid.bin", &server.url);
    let tmp = tempfile::tempdir().unwrap();
    let s = ModelStore::new(tmp.path().to_path_buf(), HttpFetch::for_tests(), Free(u64::MAX));
    let cancel = CancellationToken::new();
    let trigger = async {
        tokio::task::spawn_blocking(move || sent_rx.recv_timeout(Duration::from_secs(10)))
            .await
            .unwrap()
            .unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        cancel.cancel();
    };
    let (res, ()) = tokio::join!(s.install(entry, false, &cancel), trigger);
    let _ = release_tx.send(());
    assert_eq!(res, Err(ModelError::Cancelled));
    let kept = std::fs::metadata(part_of(tmp.path(), "mid.bin")).unwrap().len();
    assert!(kept > 0 && kept < data.len() as u64, "part kept: {kept}");
    assert!(!tmp.path().join("mid.bin").exists());

    s.install(entry, false, &CancellationToken::new()).await.unwrap();
    assert_eq!(*server.ranges.lock().unwrap(), vec![None, Some(kept)], "the second try resumes at {kept}");
    assert_eq!(std::fs::read(tmp.path().join("mid.bin")).unwrap(), data);
}

// ---------- S2: redirects of model downloads ----------

#[test]
fn redirect_hosts_are_huggingface_and_hf_co_with_their_subdomains_only() {
    use crate::components::{host_allowed, MODEL_REDIRECT_HOSTS};
    for ok in ["huggingface.co", "cdn-lfs.huggingface.co", "hf.co", "us.aws.cdn.hf.co", "US.AWS.CDN.HF.CO"] {
        assert!(host_allowed(ok, MODEL_REDIRECT_HOSTS), "{ok}");
    }
    for bad in ["evilhf.co", "hf.co.evil.com", "huggingface.co.evil.com", "nothuggingface.co", "example.com", "", "127.0.0.1"] {
        assert!(!host_allowed(bad, MODEL_REDIRECT_HOSTS), "{bad}");
    }
}

fn redirect_server(to: String) -> TestServer {
    serve(move |s, _, _| {
        let _ = s.write_all(format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\n\r\n").as_bytes());
    })
}

#[tokio::test]
async fn a_redirect_to_a_foreign_host_is_refused_and_one_to_an_allowed_host_is_followed() {
    let data = payload();
    let target = serve_data(data.clone());
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("r.part");
    let max = data.len() as u64;

    // Foreign host: refused (the 302 is the final answer, no file content).
    let foreign = redirect_server("https://evil.example/m.bin".to_string());
    let fetch = HttpFetch::for_tests().with_redirect_hosts(&["hf.co", "huggingface.co"]);
    let err = fetch.download(&foreign.url, &dest, max, &CancellationToken::new()).await.unwrap_err();
    assert!(matches!(err, ComponentError::Network(_)), "{err:?}");

    // A host on the list (here the loopback one, standing in for *.hf.co): followed.
    let to_allowed = redirect_server(target.url.clone());
    let fetch = HttpFetch::for_tests().with_redirect_hosts(&["127.0.0.1"]);
    fetch.download(&to_allowed.url, &dest, max, &CancellationToken::new()).await.unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), data);

    // The same redirect with a list that lacks that host: refused.
    let fetch = HttpFetch::for_tests().with_redirect_hosts(&["hf.co"]);
    assert!(fetch.download(&to_allowed.url, &dest, max, &CancellationToken::new()).await.is_err());

    // Components (cards 111/112) keep their behaviour: no list, any allowed scheme.
    let fetch = HttpFetch::for_tests();
    fetch.download(&to_allowed.url, &dest, max, &CancellationToken::new()).await.unwrap();
}

// ---------- S3: a link where the model or its part should be ----------

#[tokio::test]
async fn a_link_in_place_of_the_part_or_the_model_is_refused() {
    let data = payload();
    let tmp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("victim.bin");
    std::fs::write(&target, b"do not touch").unwrap();
    let link = |to: &Path, at: &Path| -> bool {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(to, at).is_ok()
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_file(to, at).is_ok()
        }
    };
    for (file, at_part) in [("lnk-part.bin", true), ("lnk-model.bin", false)] {
        let entry = entry_for(&data, file);
        let at = if at_part { part_of(tmp.path(), file) } else { tmp.path().join(file) };
        if !link(&target, &at) {
            eprintln!("NOT VERIFIED: cannot create a symlink here (no privilege); case {file}");
            continue;
        }
        let fetch = FakeFetch::new(&data);
        let err = store(tmp.path(), &fetch, u64::MAX)
            .install(entry, !at_part, &CancellationToken::new())
            .await
            .unwrap_err();
        assert!(err.to_string().to_ascii_lowercase().contains("link"), "{file}: {err}");
        assert_eq!(fetch.calls.load(Ordering::SeqCst), 0, "{file}: nothing was requested");
        assert_eq!(std::fs::read(&target).unwrap(), b"do not touch", "{file}: the target was written");
    }
}
