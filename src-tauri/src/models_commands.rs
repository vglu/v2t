//! Tauri commands of the model catalog (card 113). The window sends only a model id (and plain
//! numbers/strings); the folder, the address and the sum are read here, on the Rust side (card 63
//! trust boundaries). The screen is card 115.
//!
//! Cancel and "already running" reuse `components::Operations` under the name `model:<id>`.

use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tokio_util::sync::CancellationToken;

use crate::components::{HttpFetch, Operations};
use crate::model_store::{ModelError, ModelStatus, ModelStore, OsFreeSpace};
use crate::whisper_catalog::{
    catalog_entry, language_hint_key, pick_model_for_memory, suggest_smaller, WhisperModelCatalogEntry,
};

/// What the window shows for a failure: a text key (en, ru, uk) and the English detail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelErrorView {
    pub key: String,
    pub message: String,
    /// For `no_space`: MB still needed and MB free.
    pub needed_mb: Option<u64>,
    pub free_mb: Option<u64>,
    /// For `no_space`: the disk (or folder) to free.
    pub place: Option<String>,
}

impl ModelErrorView {
    /// The failure happened while writing into `dir`.
    fn at(mut self, dir: &std::path::Path) -> Self {
        if self.needed_mb.is_some() {
            self.place = Some(crate::components_commands::disk_of(dir));
        }
        self
    }

    fn named(code: &str, message: String) -> Self {
        Self {
            key: format!("settings.models.error.{code}"),
            message,
            needed_mb: None,
            free_mb: None,
            place: None,
        }
    }
}

impl From<ModelError> for ModelErrorView {
    fn from(e: ModelError) -> Self {
        let (needed_mb, free_mb) = match &e {
            ModelError::NoSpace { needed, free } => {
                (Some(needed.div_ceil(1024 * 1024)), Some(free / (1024 * 1024)))
            }
            _ => (None, None),
        };
        Self { key: e.message_key().to_string(), message: e.to_string(), needed_mb, free_mb, place: None }
    }
}

fn unknown(id: &str) -> ModelErrorView {
    ModelErrorView::named("not_downloadable", format!("Unknown model: {id}"))
}

fn entry(id: &str) -> Result<&'static WhisperModelCatalogEntry, ModelErrorView> {
    catalog_entry(id).ok_or_else(|| unknown(id))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelChoice {
    pub id: String,
    pub min_memory_mb: u32,
    pub purpose_key: String,
}

impl From<&WhisperModelCatalogEntry> for ModelChoice {
    fn from(e: &WhisperModelCatalogEntry) -> Self {
        Self { id: e.id.to_string(), min_memory_mb: e.min_memory_mb, purpose_key: e.purpose_key.to_string() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryAdvice {
    /// The chosen model fits in the memory given.
    pub fits: bool,
    /// When it does not: the best smaller one that does (none when nothing fits).
    pub suggested: Option<ModelChoice>,
    /// The best model for this much memory, whatever was chosen.
    pub best: Option<ModelChoice>,
}

pub(crate) fn memory_advice(model_id: &str, available_mb: u64) -> Option<MemoryAdvice> {
    let chosen = catalog_entry(model_id)?;
    Some(MemoryAdvice {
        fits: u64::from(chosen.min_memory_mb) <= available_mb,
        suggested: suggest_smaller(model_id, available_mb).map(ModelChoice::from),
        best: pick_model_for_memory(available_mb).map(ModelChoice::from),
    })
}

fn store(app: &AppHandle) -> Result<ModelStore<HttpFetch, OsFreeSpace>, ModelErrorView> {
    let io = |m: String| ModelErrorView::from(ModelError::Io(m));
    // Unreadable settings are an error the window sees, not "the default folder".
    let settings = crate::settings::load(app)
        .map_err(|e| ModelErrorView::named("settings", format!("settings unreadable: {e}")))?;
    let dir = crate::model_download::resolve_models_dir(app, settings.whisper_models_dir.as_deref()).map_err(io)?;
    Ok(ModelStore::new(dir, HttpFetch::for_models(), OsFreeSpace))
}

#[tauri::command]
pub async fn models_statuses(app: AppHandle) -> Result<Vec<ModelStatus>, ModelErrorView> {
    Ok(store(&app)?.statuses().await)
}

/// Download (or resume) and check a model or Silero VAD. `redownload` replaces a damaged file.
#[tauri::command]
pub async fn models_install(
    app: AppHandle,
    ops: State<'_, Operations>,
    id: String,
    redownload: Option<bool>,
) -> Result<ModelStatus, ModelErrorView> {
    let entry = entry(&id)?;
    let store = store(&app)?;
    let app_token = app.state::<CancellationToken>().inner().clone();
    let name = format!("model:{}", entry.id);
    let op = ops
        .begin(&app_token, &[name.as_str()])
        .map_err(|e| ModelErrorView::named("busy", e.to_string()))?;
    store
        .install(entry, redownload.unwrap_or(false), op.token())
        .await
        .map_err(|e| ModelErrorView::from(e).at(store.dir()))?;
    Ok(store.status_of(entry).await)
}

#[tauri::command]
pub async fn models_cancel(ops: State<'_, Operations>, id: String) -> Result<bool, ModelErrorView> {
    Ok(ops.cancel(&format!("model:{}", entry(&id)?.id)))
}

#[tauri::command]
pub async fn models_remove(app: AppHandle, id: String) -> Result<ModelStatus, ModelErrorView> {
    let entry = entry(&id)?;
    let store = store(&app)?;
    store.remove(entry).await?;
    Ok(store.status_of(entry).await)
}

/// Which model to offer for this much available memory (MB). The window gets the number from the
/// user's machine info; reading it is not part of this card.
#[tauri::command]
pub async fn models_memory_advice(id: String, available_mb: u64) -> Result<MemoryAdvice, ModelErrorView> {
    memory_advice(&id, available_mb).ok_or_else(|| unknown(&id))
}

/// The key of the "set the language explicitly" hint for a Ukrainian user, or none.
#[tauri::command]
pub async fn models_language_hint(ui_locale: String, language: Option<String>) -> Option<String> {
    language_hint_key(&ui_locale, language.as_deref()).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advice_for_a_model_that_fits_has_no_suggestion() {
        let a = memory_advice("large-v3-turbo", 8000).unwrap();
        assert!(a.fits);
        assert_eq!(a.suggested, None);
        assert_eq!(a.best.unwrap().id, "large-v3-turbo-q8_0");
    }

    #[test]
    fn advice_for_a_model_that_does_not_fit_suggests_a_smaller_one() {
        let a = memory_advice("large-v3", 2000).unwrap();
        assert!(!a.fits);
        assert_eq!(a.suggested.unwrap().id, "large-v3-turbo-q5_0");
        assert_eq!(memory_advice("large-v3", 100).unwrap().suggested, None);
        assert!(memory_advice("nope", 2000).is_none());
    }

    #[test]
    fn an_error_reaches_the_window_as_a_key_with_megabytes() {
        let v = ModelErrorView::from(ModelError::NoSpace { needed: 3 * 1024 * 1024 + 1, free: 2 * 1024 * 1024 });
        assert_eq!(v.key, "settings.models.error.no_space");
        assert_eq!((v.needed_mb, v.free_mb), (Some(4), Some(2)));
        let v = ModelErrorView::from(ModelError::Cancelled);
        assert_eq!((v.needed_mb, v.free_mb), (None, None));
    }

    #[test]
    fn an_unknown_id_is_refused() {
        assert!(entry("nope").is_err());
        assert!(entry("silero-vad").is_ok());
        assert!(entry("base").is_ok());
    }
}
