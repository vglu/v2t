//! Tauri commands of the component manager (card 111). The window sends only a component name:
//! manifest, paths and settings are read here, on the Rust side (card 63 trust boundaries).

use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tokio_util::sync::CancellationToken;

use crate::components::{
    hints_for, BusyRegistry, ComponentError, ComponentManager, ComponentStatus, HttpFetch, Manifest,
    Operations, ProcessLaunch, SourceHints,
};

type Manager_ = ComponentManager<HttpFetch, ProcessLaunch>;

/// What the window gets for a failure: a stable code it picks its words by, and the English detail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentErrorView {
    pub code: String,
    pub message: String,
    /// For `no_space`: MB needed and MB free.
    pub needed_mb: Option<u64>,
    pub free_mb: Option<u64>,
    /// For `no_space`: the disk (or folder) to free.
    pub place: Option<String>,
}

impl ComponentErrorView {
    /// The failure happened while writing under `dir`.
    pub(crate) fn at(mut self, dir: &std::path::Path) -> Self {
        if self.code == "no_space" {
            self.place = Some(disk_of(dir));
        }
        self
    }

    pub(crate) fn settings_unreadable(detail: String) -> Self {
        Self {
            code: "settings".to_string(),
            message: format!("settings unreadable: {detail}"),
            needed_mb: None,
            free_mb: None,
            place: None,
        }
    }
}

/// The drive (`D:`) on Windows, else the folder itself.
pub(crate) fn disk_of(dir: &std::path::Path) -> String {
    match dir.components().next() {
        Some(std::path::Component::Prefix(p)) => p.as_os_str().to_string_lossy().into_owned(),
        _ => dir.display().to_string(),
    }
}

impl From<ComponentError> for ComponentErrorView {
    fn from(e: ComponentError) -> Self {
        let (needed_mb, free_mb) = match &e {
            ComponentError::NoSpace { needed, free } => {
                (Some(needed.div_ceil(1024 * 1024)), Some(free / (1024 * 1024)))
            }
            _ => (None, None),
        };
        Self { code: e.code().to_string(), message: e.to_string(), needed_mb, free_mb, place: None }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateOutcome {
    pub name: String,
    pub status: Option<ComponentStatus>,
    pub error: Option<ComponentErrorView>,
}

/// The data folder: the store is `components` in it.
fn data_root(app: &AppHandle) -> Result<std::path::PathBuf, ComponentErrorView> {
    let io = |m: String| ComponentErrorView::from(ComponentError::Io(m));
    let bin = crate::tool_download::managed_bin_dir(app).map_err(io)?;
    bin.parent().map(|p| p.to_path_buf()).ok_or_else(|| io("no data folder".into()))
}

pub(crate) fn manager(app: &AppHandle, busy: &BusyRegistry) -> Result<Manager_, ComponentErrorView> {
    let root = data_root(app)?;
    let bin = root.join("bin");
    // Unreadable settings are an error the window sees, not "no manual paths".
    let settings = crate::settings::load(app)
        .map_err(|e| ComponentErrorView::settings_unreadable(e.to_string()))?;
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
    let exe_dir = crate::components::exe_dir();
    let manifest = Manifest::embedded().clone();
    let by_name = manifest.clone();
    let hints = move |name: &str| -> SourceHints {
        let Some(entry) = by_name.get(name) else { return SourceHints::default() };
        hints_for(entry, manual(name), exe_dir.as_deref(), Some(&bin))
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
    start_in(root);
}

pub(crate) fn start_in(root: std::path::PathBuf) {
    // Card 115: from now on the pipeline and the readiness check see the downloaded versions.
    crate::components::set_store(root.join("components"));
    tauri::async_runtime::spawn_blocking(move || {
        crate::components::sweep_orphans_in(&root.join("components"));
    });
}

#[tauri::command]
pub async fn components_statuses(
    app: AppHandle,
    busy: State<'_, BusyRegistry>,
) -> Result<Vec<ComponentStatus>, ComponentErrorView> {
    Ok(manager(&app, busy.inner())?.statuses().await)
}

#[tauri::command]
pub async fn components_check(
    app: AppHandle,
    busy: State<'_, BusyRegistry>,
    name: String,
) -> Result<ComponentStatus, ComponentErrorView> {
    Ok(manager(&app, busy.inner())?.check(&name).await?)
}

#[tauri::command]
pub async fn components_update(
    app: AppHandle,
    busy: State<'_, BusyRegistry>,
    ops: State<'_, Operations>,
    name: String,
    redownload: Option<bool>,
) -> Result<ComponentStatus, ComponentErrorView> {
    let m = manager(&app, busy.inner())?;
    let app_token = app.state::<CancellationToken>().inner().clone();
    // The token of this operation only; `components_cancel(name)` finds it by the name.
    let op = ops.begin(&app_token, &[name.as_str()])?;
    let root = data_root(&app)?;
    // A REST job may be bringing the same component (card 219): wait for it.
    let _turn = m.turn(&name, op.token()).await?;
    let done = if redownload.unwrap_or(false) {
        m.redownload(&name, op.token()).await
    } else {
        m.update(&name, op.token()).await
    };
    done.map_err(|e| ComponentErrorView::from(e).at(&root))
}

#[tauri::command]
pub async fn components_update_all(
    app: AppHandle,
    busy: State<'_, BusyRegistry>,
    ops: State<'_, Operations>,
) -> Result<Vec<UpdateOutcome>, ComponentErrorView> {
    let m = manager(&app, busy.inner())?;
    let app_token = app.state::<CancellationToken>().inner().clone();
    let names: Vec<&str> = Manifest::embedded().components.iter().map(|c| c.name.as_str()).collect();
    // One token for the batch, registered under every component of it: cancelling any of them
    // stops the whole update-all.
    let op = ops.begin(&app_token, &names)?;
    let root = data_root(&app)?;
    Ok(m.update_all(op.token())
        .await
        .into_iter()
        .map(|(name, r)| match r {
            Ok(status) => UpdateOutcome { name, status: Some(status), error: None },
            Err(e) => UpdateOutcome {
                name,
                status: None,
                error: Some(ComponentErrorView::from(e).at(&root)),
            },
        })
        .collect())
}

/// Deletes an optional component (card 156); what the installer brought stays.
#[tauri::command]
pub async fn components_remove(
    app: AppHandle,
    busy: State<'_, BusyRegistry>,
    name: String,
) -> Result<ComponentStatus, ComponentErrorView> {
    Ok(manager(&app, busy.inner())?.remove(&name).await?)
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
) -> Result<ComponentStatus, ComponentErrorView> {
    Ok(manager(&app, busy.inner())?.rollback(&name).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_reaches_the_window_as_a_code_with_megabytes() {
        let v = ComponentErrorView::from(ComponentError::NoSpace {
            needed: 3 * 1024 * 1024 + 1,
            free: 2 * 1024 * 1024,
        });
        assert_eq!(v.code, "no_space");
        assert_eq!((v.needed_mb, v.free_mb), (Some(4), Some(2)));
        let v = ComponentErrorView::from(ComponentError::Network("x".into()));
        assert_eq!((v.code.as_str(), v.needed_mb, v.free_mb), ("network", None, None));
    }

    #[test]
    fn a_short_disk_names_the_disk_to_free_and_nothing_else_does() {
        let full = || ComponentErrorView::from(ComponentError::NoSpace { needed: 2, free: 1 });
        let dir = std::path::Path::new(if cfg!(windows) { r"D:\data\v2t\components" } else { "/data/v2t" });
        let want = if cfg!(windows) { "D:" } else { "/data/v2t" };
        assert_eq!(full().at(dir).place.as_deref(), Some(want));
        let other = ComponentErrorView::from(ComponentError::Network("x".into()));
        assert_eq!(other.at(dir).place, None);
    }

    #[test]
    fn unreadable_settings_are_not_told_as_a_file_that_could_not_be_written() {
        assert_eq!(ComponentErrorView::settings_unreadable("bad json".into()).code, "settings");
    }
}
