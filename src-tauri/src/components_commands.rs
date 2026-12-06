//! Tauri commands of the component manager (card 111). The window sends only a component name:
//! manifest, paths and settings are read here, on the Rust side (card 63 trust boundaries).

use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tokio_util::sync::CancellationToken;

use crate::components::{
    Bundled, BusyRegistry, ComponentManager, ComponentStatus, HttpFetch, Manifest, ProcessLaunch,
    SourceHints,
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
    let settings = crate::settings::load(app).ok();
    let manual = move |name: &str| -> Option<std::path::PathBuf> {
        let s = settings.as_ref()?;
        let raw = match name {
            "yt-dlp" => s.yt_dlp_path.as_deref(),
            "ffmpeg" => s.ffmpeg_path.as_deref(),
            "whisper-cli" => s.whisper_cli_path.as_deref(),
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
    name: String,
) -> Result<ComponentStatus, String> {
    let m = manager(&app, busy.inner())?;
    let cancel = app.state::<CancellationToken>();
    m.update(&name, cancel.inner()).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn components_update_all(
    app: AppHandle,
    busy: State<'_, BusyRegistry>,
) -> Result<Vec<UpdateOutcome>, String> {
    let m = manager(&app, busy.inner())?;
    let cancel = app.state::<CancellationToken>();
    Ok(m.update_all(cancel.inner())
        .await
        .into_iter()
        .map(|(name, r)| match r {
            Ok(status) => UpdateOutcome { name, status: Some(status), error: None },
            Err(e) => UpdateOutcome { name, status: None, error: Some(e.to_string()) },
        })
        .collect())
}

#[tauri::command]
pub async fn components_rollback(
    app: AppHandle,
    busy: State<'_, BusyRegistry>,
    name: String,
) -> Result<ComponentStatus, String> {
    manager(&app, busy.inner())?.rollback(&name).await.map_err(|e| e.to_string())
}
