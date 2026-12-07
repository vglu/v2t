//! Tauri commands of the component manager (card 111). The window sends only a component name:
//! manifest, paths and settings are read here, on the Rust side (card 63 trust boundaries).

use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tokio_util::sync::CancellationToken;

use crate::components::{
    Bundled, BusyRegistry, ComponentError, ComponentManager, ComponentStatus, HttpFetch, Manifest,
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
    pub(crate) fn at(self, _dir: &std::path::Path) -> Self {
        self
    }

    pub(crate) fn settings_unreadable(detail: String) -> Self {
        Self::from(ComponentError::Io(format!("settings unreadable: {detail}")))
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

fn manager(app: &AppHandle, busy: &BusyRegistry) -> Result<Manager_, ComponentErrorView> {
    let io = |m: String| ComponentErrorView::from(ComponentError::Io(m));
    let bin = crate::tool_download::managed_bin_dir(app).map_err(io)?;
    let root = bin.parent().map(|p| p.to_path_buf()).ok_or_else(|| io("no data folder".into()))?;
    // Unreadable settings are an error the window sees, not "no manual paths".
    let settings = crate::settings::load(app).map_err(|e| io(format!("settings unreadable: {e}")))?;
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
) -> Result<ComponentStatus, ComponentErrorView> {
    let m = manager(&app, busy.inner())?;
    let app_token = app.state::<CancellationToken>().inner().clone();
    // The token of this operation only; `components_cancel(name)` finds it by the name.
    let op = ops.begin(&app_token, &[name.as_str()])?;
    Ok(m.update(&name, op.token()).await?)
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
    Ok(m.update_all(op.token())
        .await
        .into_iter()
        .map(|(name, r)| match r {
            Ok(status) => UpdateOutcome { name, status: Some(status), error: None },
            Err(e) => UpdateOutcome { name, status: None, error: Some(e.into()) },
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
