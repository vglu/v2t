//! Card 156: the window's commands of "Separate speakers". The window names a record and, if it
//! likes, how many people spoke; programs, models and paths are chosen here.

use std::sync::Arc;
use std::time::Instant;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::cancel_registry::JobCancelRegistry;
use crate::components::BusyRegistry;
use crate::record_store::Records;
use crate::speakers::{separate_record, SeparationError};
use crate::speakers_local::{LocalSeparator, COMPONENT};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress<'a> {
    record_id: &'a str,
    percent: f32,
}

/// Holds the one place of a separation; freed on drop.
struct Slot<'a> {
    registry: &'a JobCancelRegistry,
    record_id: &'a str,
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.registry.finish_separation(self.record_id);
    }
}

/// Stores a separation of the record and returns its id; the window applies it with
/// `apply_record_op`.
#[tauri::command]
pub async fn separate_speakers(
    app: AppHandle,
    records: State<'_, Arc<Records>>,
    registry: State<'_, JobCancelRegistry>,
    busy: State<'_, BusyRegistry>,
    record_id: String,
    speakers: Option<u8>,
) -> Result<i64, String> {
    let cancel = registry
        .register_separation(&record_id)
        .ok_or("speakers-busy: speakers are being told apart already")?;
    let _slot = Slot { registry: &registry, record_id: &record_id };
    // First the hold, then the files: an update cannot switch them under the run.
    let _held = busy.hold(COMPONENT).map_err(|e| format!("speakers-busy: {e}"))?;
    let settings = crate::settings::load(&app)?;
    let ffmpeg = crate::deps::resolve_tool_path(settings.ffmpeg_path.as_deref(), "ffmpeg")
        .ok_or_else(|| SeparationError::Failed("ffmpeg not found".into()).to_string())?;
    let separator = LocalSeparator::installed(ffmpeg).ok_or_else(|| SeparationError::NotInstalled.to_string())?;
    let started = Instant::now();
    let result = separate_record(
        records.inner().clone(),
        &separator,
        || crate::consent_gate(&app),
        &record_id,
        // No number, or zero, is "do not know".
        speakers.filter(|count| *count > 0),
        &cancel,
        &|percent| {
            let _ = app.emit("speakers-progress", Progress { record_id: &record_id, percent });
        },
    )
    .await;
    // The time and the outcome only: nothing of the record goes into the journal.
    let outcome = match &result {
        Ok(_) => "done".to_string(),
        Err(e) => e.to_string(),
    };
    let line = format!("speaker separation: {outcome} after {} s", started.elapsed().as_secs());
    crate::session_log::try_append(&app, None, "speakers", &line);
    result.map_err(|e| e.to_string())
}

#[tauri::command]
pub fn cancel_speaker_separation(app: AppHandle, record_id: String) {
    app.state::<JobCancelRegistry>().cancel_separation(&record_id);
}
