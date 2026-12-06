//! Tauri commands of the component manager (card 111). The window sends only a component name:
//! manifest, paths and settings are read here, on the Rust side (card 63 trust boundaries).

use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tokio_util::sync::CancellationToken;

use crate::components::{
    Bundled, BusyRegistry, ComponentManager, ComponentStatus, HttpFetch, Manifest, Operations,
    ProcessLaunch, SourceHints,
};

type Manager_ = ComponentManager<HttpFetch, ProcessLaunch>;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateOutcome {
    pub name: String,
    pub status: Option<ComponentStatus>,
    pub error: Option<String>,
}

fn manager(app: &AppHandle, busy: &BusyRegistry) -> Result<Manager_, String> {
    let bin = crate::tool_download::managed_bin_dir(app)?;
    let root = bin.parent().map(|p| p.to_path_buf()).ok_or("no data folder")?;
    // Unreadable settings are an error the window sees, not "no manual paths".
    let settings = crate::settings::load(app).map_err(|e| format!("settings unreadable: {e}"))?;
    let manual = move |name: &str| -> Option<std::path::PathBuf> {
        let raw = match name {
            "yt-dlp" => settings.yt_dlp_path.as_deref(),
            "ffmpeg" => settings.ffmpeg_path.as_deref(),
            "whisper-cli" => settings.whisper_cli_path.as_deref(),
            _ => None,
        }?;
        let raw = raw.trim();
        (!raw.is_empty()).then(|| raw.into())
    };
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let manifest = Manifest::embedded().clone();
    let by_name = manifest.clone();
    let hints = move |name: &str| -> SourceHints {
        let Some(entry) = by_name.get(name) else { return SourceHints::default() };
        let file = std::path::Path::new(&entry.entry).file_name().map(|f| f.to_owned());
        let bundled = exe_dir.as_ref().zip(file.as_ref()).zip(entry.bundled_version.as_ref()).map(
            |((dir, f), version)| Bundled { version: version.clone(), path: dir.join(f) },
        );
        SourceHints {
            manual: manual(name),
            bundled,
            legacy: file.map(|f| bin.join(f)),
        }
    };
    Ok(ComponentManager::new(
        root,
        manifest,
        env!("CARGO_PKG_VERSION"),
        HttpFetch::new(),
        ProcessLaunch,
        busy.clone(),
    )
    .with_hints(Box::new(hints)))
}

/// At app start: remove the temp folders a crashed run left in `components/.tmp`. Needs no
/// settings, so damaged settings do not keep the leftovers.
pub fn sweep_on_start(app: &AppHandle) {
    let Ok(bin) = crate::tool_download::managed_bin_dir(app) else { return };
    let Some(root) = bin.parent().map(|p| p.to_path_buf()) else { return };
    tauri::async_runtime::spawn_blocking(move || {
        crate::components::sweep_orphans_in(&root.join("components"));
    });
}

#[tauri::command]
pub async fn components_statuses(
    app: AppHandle,
    busy: State<'_, BusyRegistry>,
) -> Result<Vec<ComponentStatus>, String> {
    Ok(manager(&app, busy.inner())?.statuses().await)
}

#[tauri::command]
pub async fn components_check(
    app: AppHandle,
    busy: State<'_, BusyRegistry>,
    name: String,
) -> Result<ComponentStatus, String> {
    manager(&app, busy.inner())?.check(&name).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn components_update(
    app: AppHandle,
    busy: State<'_, BusyRegistry>,
    ops: State<'_, Operations>,
    name: String,
) -> Result<ComponentStatus, String> {
    let m = manager(&app, busy.inner())?;
    let app_token = app.state::<CancellationToken>().inner().clone();
    // The token of this operation only; `components_cancel(name)` finds it by the name.
    let op = ops.begin(&app_token, &[name.as_str()]).map_err(|e| e.to_string())?;
    m.update(&name, op.token()).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn components_update_all(
    app: AppHandle,
    busy: State<'_, BusyRegistry>,
    ops: State<'_, Operations>,
) -> Result<Vec<UpdateOutcome>, String> {
    let m = manager(&app, busy.inner())?;
    let app_token = app.state::<CancellationToken>().inner().clone();
    let names: Vec<&str> = Manifest::embedded().components.iter().map(|c| c.name.as_str()).collect();
    // One token for the batch, registered under every component of it: cancelling any of them
    // stops the whole update-all.
    let op = ops.begin(&app_token, &names).map_err(|e| e.to_string())?;
    Ok(m.update_all(op.token())
        .await
        .into_iter()
        .map(|(name, r)| match r {
            Ok(status) => UpdateOutcome { name, status: Some(status), error: None },
            Err(e) => UpdateOutcome { name, status: None, error: Some(e.to_string()) },
        })
        .collect())
}

/// Cancel the running update (or update-all) of a component; false when none is running.
#[tauri::command]
pub async fn components_cancel(ops: State<'_, Operations>, name: String) -> Result<bool, String> {
    Ok(ops.cancel(&name))
}

#[tauri::command]
pub async fn components_rollback(
    app: AppHandle,
    busy: State<'_, BusyRegistry>,
    name: String,
) -> Result<ComponentStatus, String> {
    manager(&app, busy.inner())?.rollback(&name).await.map_err(|e| e.to_string())
}
