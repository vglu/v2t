//! Speech model catalog (card 113). Data and pure rules; the disk and the network are in
//! `model_store.rs`.
//!
//! Every downloadable entry is pinned to a Hugging Face commit and checked by SHA-256 (the LFS
//! oid of the file). Facts: `https://huggingface.co/api/models/ggerganov/whisper.cpp` and its
//! `/tree/main`, copied into card 113 (`## Answer`). To take a newer file, change the commit in
//! `url`, the size and the SHA-256 together.
//!
//! Models that 2.x offered and that have no SHA-256 here (`tiny`, `base`, `medium`, `large-v3`,
//! `small.en-tdrz`) stay as "picked up from 2.x": they keep their old file names and SHA-1,
//! and have no address, so they are never downloaded.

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

/// What a new installation starts with. An existing settings file is never changed to it.
pub const DEFAULT_MODEL_ID: &str = "large-v3-turbo";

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

macro_rules! from_2x {
    ($id:expr, $file:expr, $sha1:expr, $mem:expr, $purpose:expr) => {
        WhisperModelCatalogEntry {
            id: $id,
            file_name: $file,
            size_bytes: 0,
            url: "",
            sha256_hex: "",
            sha1_hex: $sha1,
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
    // Offered by 2.x; picked up from the old folder by name, never downloaded (no SHA-256 pin).
    from_2x!("tiny", "ggml-tiny.bin", "bd577a113a864445d4c299885e0cb97d4ba92b5f", 300, "weakest"),
    from_2x!("base", "ggml-base.bin", "465707469ff3a37a2b9b8d8f89f2f99de7299dac", 450, "weak_pc"),
    from_2x!("medium", "ggml-medium.bin", "fd9727b6e1217c2f614f9b698455c4ffd82463b4", 2200, "middle"),
    from_2x!("large-v3", "ggml-large-v3.bin", "ad82bf6a9043ceed055076d0fd39f5f186ff8062", 4000, "max_accuracy"),
    // English tinydiarize model for experimental Person 1 / Person 2 labels (`-tdrz`).
    from_2x!("small.en-tdrz", "ggml-small.en-tdrz.bin", "b6c6e7e89af1a35c08e6de56b66ca6a02a2fdfa1", 1000, "english_speakers"),
];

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
    WHISPER_MODEL_CATALOG
        .iter()
        .find(|e| e.id.eq_ignore_ascii_case(key))
}

/// Best first. Only pinned (downloadable) models are offered by a choice by memory.
const PREFERENCE: &[&str] = &[
    "large-v3-turbo",
    "large-v3-turbo-q8_0",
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
