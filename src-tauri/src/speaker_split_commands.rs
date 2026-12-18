//! Card 158: the window's command of "Try to split this speaker in two". It names a record and a
//! speaker and gets the phrases that look like another voice; nothing is stored or changed.

use std::sync::Arc;
use std::time::Instant;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::cancel_registry::JobCancelRegistry;
use crate::components::BusyRegistry;
use crate::record_store::Records;
use crate::speaker_split::{journal_line, propose_split, SplitError};
use crate::speakers::SeparationError;
use crate::speakers_local::{LocalSeparator, COMPONENT};
use crate::voice_embed::{EmbeddingFiles, OrtEmbedder};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress<'a> {
    record_id: &'a str,
    percent: f32,
}

/// Holds the one place of a separation (it is the same heavy work as card 156, so one at a
/// time, and `cancel_speaker_separation` stops it); freed on drop.
struct Slot<'a> {
    registry: &'a JobCancelRegistry,
    record_id: &'a str,
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.registry.finish_separation(self.record_id);
    }
}

/// The ids of the phrases of the speaker that look like another voice.
#[tauri::command]
pub async fn propose_speaker_split(
    app: AppHandle,
    records: State<'_, Arc<Records>>,
    registry: State<'_, JobCancelRegistry>,
    busy: State<'_, BusyRegistry>,
    record_id: String,
    speaker_id: i64,
) -> Result<Vec<i64>, String> {
    let cancel = registry
        .register_separation(&record_id)
        .ok_or("speakers-busy: speakers are being told apart already")?;
    let _slot = Slot { registry: &registry, record_id: &record_id };
    let _held = busy.hold(COMPONENT).map_err(|e| format!("speakers-busy: {e}"))?;
    let settings = crate::settings::load(&app)?;
    let ffmpeg = crate::deps::resolve_tool_path(settings.ffmpeg_path.as_deref(), "ffmpeg")
        .ok_or_else(|| SeparationError::Failed("ffmpeg not found".into()).to_string())?;
    let separator = LocalSeparator::installed(ffmpeg).ok_or_else(|| SeparationError::NotInstalled.to_string())?;
    let files = EmbeddingFiles::installed().ok_or_else(|| SeparationError::NotInstalled.to_string())?;
    let started = Instant::now();
    // Loading the model is heavy: off the async threads.
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let embedder = tokio::task::spawn_blocking(move || {
        OrtEmbedder::load(&files.runtime, &files.model, (threads / 2).clamp(1, 4))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let result = propose_split(
        records.inner().clone(),
        &separator,
        &embedder,
        &record_id,
        speaker_id,
        &cancel,
        &|percent| {
            let _ = app.emit("speaker-split-progress", Progress { record_id: &record_id, percent });
        },
    )
    .await;
    crate::session_log::try_append(&app, None, "speakers", &journal_line(&result, started.elapsed().as_secs()));
    result.map_err(|e: SplitError| e.to_string())
}
