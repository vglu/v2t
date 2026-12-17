//! Commands of card 165: the size of the saved records, their removal and the
//! start-up sweep. The window sends a record id at most; the queue it must not
//! contradict is read here, from the stored rows.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Manager};

use crate::net_pacing::{HostGate, PacingConfig};
use crate::progress::{JobEvent, ProgressSink, SinkHandle};
use crate::record_store::{Listed, Records, StoreSizes};
use crate::{deps, queue_persist, record_audio, session_log, settings, with_records};

/// Takes back the window's allowance for files that are gone.
pub(crate) fn forbid(app: &AppHandle, files: &[PathBuf]) {
    let scope = app.asset_protocol_scope();
    for file in files {
        // Best effort: a file that is gone is not read either way.
        let _ = scope.forbid_file(file);
    }
}

/// The rows of the queue as stored. A queue that cannot be read whole must not
/// decide what is "not in the list": nothing is deleted then.
fn listed(app: &AppHandle) -> Result<Listed, String> {
    let path = queue_persist::db_path(
        &app.path()
            .app_data_dir()
            .map_err(|e| format!("app_data_dir: {e}"))?,
    );
    if !path.exists() {
        return Ok(Listed::default());
    }
    let conn = queue_persist::open_db(&path)?;
    let unread = queue_persist::unread_row_count(&conn)?;
    if unread > 0 {
        return Err(format!(
            "records-queue-unreadable: {unread} stored queue rows cannot be read; nothing was deleted"
        ));
    }
    let state = queue_persist::load_queue_state(&conn)?;
    Ok(Listed::from_rows(&state.items))
}

/// "Saved recordings: 1.2 GB".
#[tauri::command]
pub(crate) async fn records_sizes(
    records: tauri::State<'_, Arc<Records>>,
) -> Result<StoreSizes, String> {
    with_records(records.inner().clone(), |store| store.sizes()).await
}

/// "Delete record" of the record's screen. The files of the result folder stay.
#[tauri::command]
pub(crate) async fn delete_record(
    app: AppHandle,
    records: tauri::State<'_, Arc<Records>>,
    record_id: String,
) -> Result<(), String> {
    let files =
        with_records(records.inner().clone(), move |store| store.delete_record(&record_id)).await?;
    forbid(&app, &files);
    Ok(())
}

/// "Delete all saved audio" of the settings: how many records lost a sound.
#[tauri::command]
pub(crate) async fn delete_all_record_audio(
    app: AppHandle,
    records: tauri::State<'_, Arc<Records>>,
) -> Result<u64, String> {
    let (files, count) =
        with_records(records.inner().clone(), |store| store.delete_all_audio()).await?;
    forbid(&app, &files);
    Ok(count)
}

/// How many records "Delete records not in the list" would remove.
#[tauri::command]
pub(crate) async fn count_unlisted_records(
    app: AppHandle,
    records: tauri::State<'_, Arc<Records>>,
) -> Result<u64, String> {
    let listed = listed(&app)?;
    with_records(records.inner().clone(), move |store| store.count_unlisted(&listed)).await
}

/// "Delete records not in the list": the records whose queue row is gone.
#[tauri::command]
pub(crate) async fn delete_unlisted_records(
    app: AppHandle,
    records: tauri::State<'_, Arc<Records>>,
) -> Result<u64, String> {
    // Read now, after the confirmation: a row added meanwhile counts.
    let listed = listed(&app)?;
    let (files, count) = with_records(records.inner().clone(), move |store| {
        store.delete_unlisted(&listed)
    })
    .await?;
    forbid(&app, &files);
    Ok(count)
}

/// What the retry of the sound heard: the lines it wrote.
#[derive(Default)]
struct Heard(Mutex<Vec<String>>);

impl ProgressSink for Heard {
    fn emit(&self, event: JobEvent) {
        if let JobEvent::PipelineLog(line) = event {
            self.0.lock().unwrap_or_else(|p| p.into_inner()).push(line.message);
        }
    }
}

/// "Download audio" of a record made from a link whose sound did not come the
/// first time. The reason of a failure goes to the window as the error.
#[tauri::command]
pub(crate) async fn save_record_audio_again(
    app: AppHandle,
    records: tauri::State<'_, Arc<Records>>,
    gate: tauri::State<'_, HostGate>,
    record_id: String,
) -> Result<(), String> {
    let settings = settings::load(&app)?;
    let asked = record_id.clone();
    let source = with_records(records.inner().clone(), move |store| store.link_without_audio(&asked))
        .await?
        .filter(|source| crate::pipeline::is_http_url(source))
        .ok_or_else(|| "record-audio-not-link: this record has no link to fetch sound from".to_string())?;
    let tool = |name: &str, own: Option<&str>| {
        deps::resolve_tool_path(own, name)
            .ok_or_else(|| format!("record-audio-failed: {name} not found"))
    };
    let yt_dlp = tool("yt-dlp", settings.yt_dlp_path.as_deref())?;
    let ffmpeg = tool("ffmpeg", settings.ffmpeg_path.as_deref())?;
    let heard = Arc::new(Heard::default());
    let sink: SinkHandle = heard.clone();
    let cookies = settings.cookies_arg();
    let pacing = PacingConfig::from_settings(&settings);
    let link = record_audio::Link {
        yt_dlp: &yt_dlp,
        url: &source,
        cookies: cookies.as_deref(),
        js: settings.yt_dlp_js_runtimes.as_deref(),
        config_files: settings.yt_dlp_config_files(),
        gate: Some(&gate),
        pacing: Some(&pacing),
    };
    record_audio::keep_from_link(
        records.inner(),
        &sink,
        &record_id,
        &record_id,
        link,
        Some(&ffmpeg),
        app.state::<tokio_util::sync::CancellationToken>().inner(),
        record_audio::DOWNLOAD_LIMIT,
    )
    .await;
    let again = record_id.clone();
    let still = with_records(records.inner().clone(), move |store| store.link_without_audio(&again))
        .await?
        .is_some();
    if still {
        let reason = heard
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .rev()
            .find(|line| line.starts_with("This record has no saved audio"))
            .cloned()
            .unwrap_or_else(|| "the sound was not saved".to_string());
        return Err(format!("record-audio-failed: {reason}"));
    }
    Ok(())
}

/// At start: folders without a record go, a record without its sound is told
/// so. A store that did not open has nothing to sweep.
pub(crate) fn sweep_on_start(app: &AppHandle, records: Arc<Records>) {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Ok(store) = records.store() else {
            return;
        };
        let line = match store.sweep() {
            Ok(report) if report.orphans_removed == 0 && report.missing_audio.is_empty() => return,
            Ok(report) => format!(
                "Saved records checked: {} folders without a record removed; {} records have lost their saved audio.",
                report.orphans_removed,
                report.missing_audio.len()
            ),
            Err(e) => format!("Saved records could not be checked: {e}"),
        };
        session_log::try_append(&handle, None, "record", &line);
    });
}
