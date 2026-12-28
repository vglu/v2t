//! Card 219: what a run lacks is downloaded before it starts, with the component manager (pinned
//! SHA-256) and the model store; there is no other way to download here. A path the user set in
//! the settings is never replaced. The window does the same from its side
//! (`src/lib/componentsView.ts`, `runDownloads`); this is the side of REST.

use std::path::Path;

use tokio_util::sync::CancellationToken;

use crate::components::{ComponentError, ComponentManager, Fetch, Launch, WHISPER_VULKAN};
use crate::decode_plan::DecodePlan;
use crate::model_store::{FreeSpace, ModelStore};
use crate::pipeline::JOB_CANCELLED_MSG;
use crate::progress::SinkHandle;
use crate::settings::{AppSettings, TranscriptionMode, WhisperAcceleration};
use crate::whisper_catalog::{WhisperModelCatalogEntry, SILERO_VAD_MODEL};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WantedComponent {
    pub name: &'static str,
    /// Without it the job cannot run; else a failed download is only said.
    pub essential: bool,
}

#[derive(Debug, Default)]
pub struct Wanted {
    pub components: Vec<WantedComponent>,
    pub model: Option<&'static WhisperModelCatalogEntry>,
    /// The small pack that finds speech: on its own, a cancel or a failure may leave it out.
    pub vad: Option<&'static WhisperModelCatalogEntry>,
}

/// What this job lacks. `present` tells whether the pipeline would find the component.
pub fn wanted(
    source: &str,
    source_kind: &str,
    settings: &AppSettings,
    present: &(dyn Fn(&str) -> bool + Sync),
    models_dir: &Path,
) -> Wanted {
    let mut out = Wanted::default();
    // A document is read, not heard; a source the pipeline refuses is not worth a download.
    if crate::vision::is_vision_input(source)
        || crate::yt_dlp_args::check_url_source(source, source_kind).is_err()
    {
        return out;
    }
    let unset = |value: &Option<String>| value.as_deref().map(str::trim).unwrap_or("").is_empty();
    let mut want = |name: &'static str, own: bool, essential: bool| {
        if !own && !present(name) {
            out.components.push(WantedComponent { name, essential });
        }
    };

    want("ffmpeg", !unset(&settings.ffmpeg_path), true);
    if source_kind == "url" || crate::pipeline::is_http_url(source) {
        want("yt-dlp", !unset(&settings.yt_dlp_path), true);
        // Some sites work without a JavaScript runtime.
        want("deno", !unset(&settings.yt_dlp_js_runtimes), false);
    }
    if settings.transcription_mode != TranscriptionMode::LocalWhisper {
        return out;
    }
    let own_cli = !unset(&settings.whisper_cli_path);
    want("whisper-cli", own_cli, true);
    if settings.whisper_acceleration == WhisperAcceleration::Vulkan {
        want(WHISPER_VULKAN, own_cli, false);
    }
    out.vad = (!models_dir.join(SILERO_VAD_MODEL.file_name).is_file()).then_some(&SILERO_VAD_MODEL);
    // The model the job will ask for (tinydiarize has its own). An unknown one is left to the job.
    out.model = DecodePlan::from_settings(settings, None)
        .ok()
        .and_then(|plan| plan.whisper_launch(models_dir))
        .filter(|launch| !launch.model_path.is_file() && launch.model.downloadable())
        .map(|launch| launch.model);
    out
}

/// Downloads `wanted`, one after another. Jobs that want the same thing take turns, so it is
/// downloaded once. The error is the job's own: cancelled, or what could not be downloaded.
pub async fn fetch<F, L, M, S>(
    wanted: &Wanted,
    components: &ComponentManager<F, L>,
    models: &ModelStore<M, S>,
    present: &(dyn Fn(&str) -> bool + Sync),
    sink: &SinkHandle,
    job_id: &str,
    cancel: &CancellationToken,
) -> Result<(), String>
where
    F: Fetch,
    L: Launch + Clone + 'static,
    M: Fetch,
    S: FreeSpace,
{
    let say = |message: String| crate::job::emit_progress(sink, job_id, "download", &message);
    for &WantedComponent { name, essential } in &wanted.components {
        let one = async {
            // Elsewhere than on Windows only the entries built for the platform are offered.
            let Some(entry) = components.entry(name).filter(|e| cfg!(windows) || e.platform.is_some())
            else {
                return Ok(());
            };
            let _turn = components.turn(name, cancel).await?;
            // Another job or the window may have brought it while this one waited.
            if present(name) {
                return Ok(());
            }
            say(format!("Downloading {name} (~{} MiB)…", entry.total_size().div_ceil(1024 * 1024)));
            components.update(name, cancel).await.map(|_| ())
        };
        match one.await {
            Ok(()) => {}
            Err(_) if cancel.is_cancelled() => return Err(JOB_CANCELLED_MSG.to_string()),
            Err(ComponentError::Cancelled) => return Err(JOB_CANCELLED_MSG.to_string()),
            Err(e) if essential => return Err(format!("Could not download {name}: {e}")),
            Err(e) => say(format!("Could not download {name}, going on without it: {e}")),
        }
    }
    // `ModelStore::install` has a lock per file: a job that comes meanwhile waits for it there.
    let download = |entry| {
        crate::model_download::download_catalog_bin_with(sink, entry, models, cancel)
    };
    let missing = |entry: &WhisperModelCatalogEntry| !models.dir().join(entry.file_name).is_file();
    if let Some(model) = wanted.model.filter(|m| missing(m)) {
        say(format!("Downloading the speech model {} (~{} MiB)…", model.id, model.size_mib()));
        download(model).await.map_err(|e| {
            if e == JOB_CANCELLED_MSG {
                e
            } else {
                format!("Could not download the speech model {}: {e}", model.id)
            }
        })?;
    }
    if let Some(vad) = wanted.vad.filter(|v| missing(v)) {
        say(format!("Downloading {}…", vad.id));
        match download(vad).await {
            Ok(()) => {}
            Err(e) if e == JOB_CANCELLED_MSG => return Err(e),
            // Recognition works without it.
            Err(e) => say(format!("Could not download {}, going on without it: {e}", vad.id)),
        }
    }
    Ok(())
}
