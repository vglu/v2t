//! Speech model catalog (card 113). Data and pure rules; the disk and the network are in
//! `model_store.rs`.
//!
//! Every downloadable entry is pinned to a Hugging Face commit and checked by SHA-256 (the LFS
//! oid of the file). Facts: `https://huggingface.co/api/models/ggerganov/whisper.cpp` and its
//! `/tree/main`, copied into card 113 (`## Answer`). To take a newer file, change the commit in
//! `url`, the size and the SHA-256 together.
//!
//! Models that 2.x offered (`tiny`, `base`, `medium`, `large-v3`) are pinned too, under their old
//! file names. Only `small.en-tdrz` has no SHA-256 (old file name, SHA-1, no address, never
//! downloaded); since card 161 it is kept apart from the list, for the REST API only.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WhisperModelListItem {
    pub id: String,
    pub file_name: String,
    pub size_mib: u32,
}

pub fn list_models_for_ui() -> Vec<WhisperModelListItem> {
    WHISPER_MODEL_CATALOG
        .iter()
        .map(|e| WhisperModelListItem {
            id: e.id.to_string(),
            file_name: e.file_name.to_string(),
            size_mib: e.size_mib(),
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WhisperModelCatalogEntry {
    /// Value stored in settings, e.g. `base`.
    pub id: &'static str,
    /// File name on disk, e.g. `ggml-base.bin`.
    pub file_name: &'static str,
    /// Exact size in bytes (pinned entries; 0 when unknown).
    pub size_bytes: u64,
    /// Pinned address; empty for a model that is only picked up from 2.x.
    pub url: &'static str,
    /// Lowercase hex SHA-256; empty for a model that is only picked up from 2.x.
    pub sha256_hex: &'static str,
    /// Lowercase hex SHA-1 of a 2.x model (used only when there is no SHA-256).
    pub sha1_hex: &'static str,
    /// Estimate of the memory the model needs while it runs, MB (not a measurement).
    pub min_memory_mb: u32,
    /// Plain-words purpose, a key of `settings.json` (en, ru, uk).
    pub purpose_key: &'static str,
}

/// How an entry's file is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checksum {
    Sha256(&'static str),
    Sha1(&'static str),
}

impl WhisperModelCatalogEntry {
    /// A blank entry to build test entries from (`..EMPTY`).
    #[cfg_attr(not(test), allow(dead_code))]
    pub const EMPTY: Self = Self {
        id: "",
        file_name: "",
        size_bytes: 0,
        url: "",
        sha256_hex: "",
        sha1_hex: "",
        min_memory_mb: 0,
        purpose_key: "",
    };

    /// Only a pinned entry (address and SHA-256) may be downloaded.
    pub fn downloadable(&self) -> bool {
        !self.url.is_empty() && !self.sha256_hex.is_empty()
    }

    pub fn size_mib(&self) -> u32 {
        (self.size_bytes / (1024 * 1024)) as u32
    }

    pub fn checksum(&self) -> Checksum {
        if self.sha256_hex.is_empty() {
            Checksum::Sha1(self.sha1_hex)
        } else {
            Checksum::Sha256(self.sha256_hex)
        }
    }
}

/// What a new installation starts with: the compressed turbo, which the Standard build ships, so the
/// app works at once without a model download. An existing settings file is never changed to it.
pub const DEFAULT_MODEL_ID: &str = "large-v3-turbo-q8_0";

// The commit is a literal here because `concat!` needs one.
macro_rules! pinned {
    ($id:expr, $file:expr, $size:expr, $sha:expr, $mem:expr, $purpose:expr) => {
        WhisperModelCatalogEntry {
            id: $id,
            file_name: $file,
            size_bytes: $size,
            url: concat!(
                "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/",
                $file
            ),
            sha256_hex: $sha,
            sha1_hex: "",
            min_memory_mb: $mem,
            purpose_key: concat!("settings.models.purpose.", $purpose),
        }
    };
}

pub const WHISPER_MODEL_CATALOG: &[WhisperModelCatalogEntry] = &[
    pinned!("large-v3-turbo", "ggml-large-v3-turbo.bin", 1624555275, "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69", 3000, "fast_accurate"),
    pinned!("large-v3-turbo-q8_0", "ggml-large-v3-turbo-q8_0.bin", 874188075, "317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1", 2200, "balanced_light"),
    pinned!("large-v3-turbo-q5_0", "ggml-large-v3-turbo-q5_0.bin", 574041195, "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2", 1700, "saving"),
    pinned!("large-v3-q5_0", "ggml-large-v3-q5_0.bin", 1081140203, "d75795ecff3f83b5faa89d1900604ad8c780abd5739fae406de19f23ecd98ad1", 2600, "max_accuracy"),
    pinned!("medium-q5_0", "ggml-medium-q5_0.bin", 539212467, "19fea4b380c3a618ec4723c3eef2eb785ffba0d0538cf43f8f235e7b3b34220f", 1500, "middle"),
    pinned!("small", "ggml-small.bin", 487601967, "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b", 1000, "light"),
    pinned!("small-q5_1", "ggml-small-q5_1.bin", 190085487, "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb", 700, "light_saving"),
    pinned!("base-q5_1", "ggml-base-q5_1.bin", 59707625, "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898", 300, "weak_pc"),
    pinned!("tiny-q5_1", "ggml-tiny-q5_1.bin", 32152673, "818710568da3ca15689e31a743197b520007872ff9576237bda97bd1b469c3d7", 200, "weakest"),
    // Offered by 2.x, now pinned to the same revision (LFS oid = SHA-256, checked against the
    // source): the same file names, so files 2.x downloaded are picked up, and they download again.
    pinned!("tiny", "ggml-tiny.bin", 77691713, "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21", 300, "weakest"),
    pinned!("base", "ggml-base.bin", 147951465, "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe", 450, "weak_pc"),
    pinned!("medium", "ggml-medium.bin", 1533763059, "6c14d5adee5f86394037b4e4e8b59f1673b6cee10e3cf0b11bbdbee79c156208", 2200, "middle"),
    pinned!("large-v3", "ggml-large-v3.bin", 3095033483, "64d182b440b98d5203c4f9bd541544d84c605196c4f7b845dfa11fb23594d1e2", 4000, "max_accuracy"),
];

/// English tinydiarize model for the Person 1 / Person 2 labels (`-tdrz`) that the REST API can still
/// ask for (until 4.0). It is not in [`WHISPER_MODEL_CATALOG`], so the window neither lists nor offers
/// it, but [`catalog_entry`] still finds it: a file already in the models folder is used by REST.
/// No SHA-256 is known for it: it is picked up from the old folder by its SHA-1, never downloaded.
pub const REST_SPEAKERS_MODEL: WhisperModelCatalogEntry = WhisperModelCatalogEntry {
    id: "small.en-tdrz",
    file_name: "ggml-small.en-tdrz.bin",
    size_bytes: 0,
    url: "",
    sha256_hex: "",
    sha1_hex: "b6c6e7e89af1a35c08e6de56b66ca6a02a2fdfa1",
    min_memory_mb: 1000,
    purpose_key: "",
};

/// Silero VAD ggml used by whisper.cpp `--vad` for cleaner timed cues. A separate component of the
/// catalog: it is not a speech model and is not offered as one.
pub const SILERO_VAD_MODEL: WhisperModelCatalogEntry = WhisperModelCatalogEntry {
    id: "silero-vad",
    file_name: "ggml-silero-v6.2.0.bin",
    size_bytes: 885098,
    url: "https://huggingface.co/ggml-org/whisper-vad/resolve/9ffd54a1e1ee413ddf265af9913beaf518d1639b/ggml-silero-v6.2.0.bin",
    sha256_hex: "2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987",
    sha1_hex: "",
    min_memory_mb: 50,
    purpose_key: "settings.models.purpose.vad",
};

pub fn catalog_entry(model_id: &str) -> Option<&'static WhisperModelCatalogEntry> {
    let key = model_id.trim();
    if key.eq_ignore_ascii_case(SILERO_VAD_MODEL.id) {
        return Some(&SILERO_VAD_MODEL);
    }
    if key.eq_ignore_ascii_case(REST_SPEAKERS_MODEL.id) {
        return Some(&REST_SPEAKERS_MODEL);
    }
    WHISPER_MODEL_CATALOG
        .iter()
        .find(|e| e.id.eq_ignore_ascii_case(key))
}

/// Best first (the recommended default q8_0 ranks above the full turbo). Only pinned (downloadable) models are offered by a choice by memory.
const PREFERENCE: &[&str] = &[
    "large-v3-turbo-q8_0",
    "large-v3-turbo",
    "large-v3-turbo-q5_0",
    "medium-q5_0",
    "small",
    "small-q5_1",
    "base-q5_1",
    "tiny-q5_1",
];

/// The best model that fits in `available_mb` of memory; `None` when not even the smallest does.
pub fn pick_model_for_memory(available_mb: u64) -> Option<&'static WhisperModelCatalogEntry> {
    PREFERENCE
        .iter()
        .filter_map(|id| catalog_entry(id))
        .find(|e| e.downloadable() && u64::from(e.min_memory_mb) <= available_mb)
}

/// When `model_id` needs more memory than there is: a smaller one that fits. `None` when it fits,
/// when nothing smaller fits, or when the id is unknown.
pub fn suggest_smaller(
    model_id: &str,
    available_mb: u64,
) -> Option<&'static WhisperModelCatalogEntry> {
    let current = catalog_entry(model_id)?;
    if u64::from(current.min_memory_mb) <= available_mb {
        return None;
    }
    pick_model_for_memory(available_mb).filter(|e| e.min_memory_mb < current.min_memory_mb)
}

/// Research 29: for Ukrainian, `auto` can write Russian (`small`) or garbage; the language is
/// better set explicitly. The hint is for a Ukrainian user whose recognition language is `auto`.
pub fn language_hint_key(ui_locale: &str, language: Option<&str>) -> Option<&'static str> {
    let ukrainian = ui_locale
        .trim()
        .to_ascii_lowercase()
        .split(['-', '_'])
        .next()
        == Some("uk");
    let auto = language.map(str::trim).is_none_or(|l| l.is_empty() || l.eq_ignore_ascii_case("auto"));
    (ukrainian && auto).then_some("settings.models.warn.uk_set_language")
}
