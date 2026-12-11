//! One-click download of ffmpeg + yt-dlp into `app_data_dir/v2t/bin` (Windows + macOS).
//! URLs and SHA-256 expectations live in `tools.manifest.json` (see `tool_manifest.rs`, `include_str!`).
//! Also: `whisper-cli` on Windows from [ggml-org/whisper.cpp](https://github.com/ggml-org/whisper.cpp) zip (MIT).
//! On macOS, no darwin CLI zip in upstream releases — we search PATH / Homebrew via `locate_whisper_cli_macos`.

use std::path::{Path, PathBuf};

#[cfg(any(windows, target_os = "macos"))]
use futures_util::StreamExt;
use serde::Serialize;
#[cfg(any(windows, target_os = "macos"))]
use sha2::Digest;
use tauri::path::BaseDirectory;
use tauri::AppHandle;
use tauri::Manager;
use tokio_util::sync::CancellationToken;
use crate::deps;
#[cfg(any(windows, target_os = "macos"))]
use crate::pipeline::JOB_CANCELLED_MSG;

#[cfg(any(windows, target_os = "macos"))]
use crate::tool_install::{self, Staging};
#[cfg(any(windows, target_os = "macos"))]
use crate::tool_manifest::{require_sha256, tools_manifest, ToolDownloadEntry};

#[cfg(all(test, windows))]
#[path = "tool_download_tests.rs"]
mod tests;

#[cfg(all(test, windows))]
#[path = "tool_download_supply_tests.rs"]
mod supply_tests;

pub(crate) use crate::progress::ToolDownloadEvent as ToolDownloadProgress;
use crate::progress::{JobEvent, SinkHandle};
use crate::settings::WhisperAcceleration;

pub(crate) fn emit(sink: &SinkHandle, payload: ToolDownloadProgress) {
    sink.emit(JobEvent::ToolDownload(payload));
}

pub fn managed_bin_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let base = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("app_data_dir: {e}"))?;
    Ok(base.join("v2t").join("bin"))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadedMediaTools {
    pub ffmpeg_path: String,
    pub yt_dlp_path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadedWhisperCli {
    pub whisper_cli_path: String,
}

/// Result returned to the frontend after Deno installation.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledDeno {
    /// Value to set as `ytDlpJsRuntimes` in settings.
    pub js_runtimes: String,
}

/// User-visible Documents folder (OS standard).
pub fn default_documents_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .resolve("", BaseDirectory::Document)
        .map_err(|e| format!("resolve Document: {e}"))
}

/// Get `yt-dlp --version` for the configured / overridden binary.
///
/// Used in Preferences → Tools to warn if the binary is older than 60 days.
#[tauri::command]
pub async fn yt_dlp_version(yt_dlp_path_override: Option<String>) -> Result<String, String> {
    // The webview sends this path: it runs only if it looks like yt-dlp itself,
    // otherwise the app's own copy is used (card 63).
    let override_ok = yt_dlp_path_override
        .as_deref()
        .map(str::trim)
        .filter(|p| crate::hardening::is_yt_dlp_candidate(Path::new(p)));
    let yt_dlp = deps::resolve_tool_path(override_ok, "yt-dlp")
        .ok_or_else(|| {
            "yt-dlp not found (set yt-dlp path in Preferences → Tools)".to_string()
        })?;

    let mut cmd = tokio::process::Command::new(&yt_dlp);
    cmd.arg("--version");

    let out = yt_dlp_version_output(&mut cmd, std::time::Duration::from_secs(30)).await?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let msg = if !stderr.is_empty() { stderr } else { stdout };
        return Err(format!("yt-dlp --version failed: {msg}"));
    }

    let s = if !out.stdout.is_empty() {
        String::from_utf8_lossy(&out.stdout).to_string()
    } else {
        String::from_utf8_lossy(&out.stderr).to_string()
    };
    Ok(s.trim().to_string())
}

async fn yt_dlp_version_output(
    cmd: &mut tokio::process::Command,
    timeout: std::time::Duration,
) -> Result<std::process::Output, String> {
    cmd.kill_on_drop(true);
    let fut = cmd.output();
    let out = tokio::time::timeout(timeout, fut)
        .await
        .map_err(|_| "yt-dlp --version timed out".to_string())?;
    out.map_err(|e| format!("yt-dlp --version failed: {e}"))
}

#[cfg(test)]
mod version_process_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    #[ignore]
    fn version_child() {
        let dir = std::path::PathBuf::from(std::env::var_os("V2T_VERSION_TEST_DIR").unwrap());
        std::fs::write(dir.join("started"), b"started").unwrap();
        std::thread::sleep(Duration::from_secs(3));
        std::fs::write(dir.join("survived"), b"survived").unwrap();
    }

    #[tokio::test]
    async fn version_timeout_kills_child() {
        let dir = tempfile::tempdir().unwrap();
        let mut cmd = tokio::process::Command::new(std::env::current_exe().unwrap());
        cmd.args(["--ignored", "--exact", "--nocapture", "tool_download::version_process_tests::version_child"])
            .env("V2T_VERSION_TEST_DIR", dir.path());
        assert_eq!(
            yt_dlp_version_output(&mut cmd, Duration::from_secs(2)).await.unwrap_err(),
            "yt-dlp --version timed out"
        );
        assert!(dir.path().join("started").exists(), "child did not start");
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(!dir.path().join("survived").exists(), "child survived timeout");
    }
}

pub async fn download_managed_media_tools(
    _app: &AppHandle,
    _sink: &SinkHandle,
    _cancel: &CancellationToken,
) -> Result<DownloadedMediaTools, String> {
    #[cfg(windows)]
    {
        let m = tools_manifest();
        return download_media_tools_inner(
            &managed_bin_dir(_app)?,
            _sink,
            &m.windows_yt_dlp_exe,
            &m.windows_ffmpeg_zip,
            _cancel,
        )
        .await;
    }
    #[cfg(target_os = "macos")]
    {
        let m = tools_manifest();
        let ff_entry = match std::env::consts::ARCH {
            "aarch64" => &m.macos_ffmpeg_darwin_arm64,
            "x86_64" => &m.macos_ffmpeg_darwin_x64,
            other => {
                return Err(format!(
                    "Unsupported macOS CPU architecture for bundled FFmpeg: {other}"
                ));
            }
        };
        return download_media_tools_inner(
            &managed_bin_dir(_app)?,
            _sink,
            &m.macos_yt_dlp,
            ff_entry,
            _cancel,
        )
        .await;
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err(
            "Automatic download of ffmpeg / yt-dlp is available on Windows and macOS only. Install via your package manager and set paths in Settings."
                .to_string(),
        )
    }
}

/// Variant-aware install of `whisper-cli`.
///
/// **Windows:** downloads and extracts the official whisper.cpp zip for the requested
/// `acceleration` into `app_data_dir/v2t/bin/<variant>/`. Variants:
/// - `Auto` → resolves to `Cuda` if NVIDIA is detected, else `Cpu`.
/// - `Cpu` → `whisper-bin-x64.zip` (CPU baseline).
/// - `Cuda` → `whisper-cublas-12.4.0-bin-x64.zip` (NVIDIA, ships cuBLAS DLLs).
/// - `Vulkan` → upstream publishes no build: a clear error, nothing is downloaded or changed.
///   A Vulkan build of your own still works through the whisper-cli path in Settings.
///
/// **macOS:** no official CLI zip in upstream releases; we install the Homebrew bottle
/// (or fall back to PATH search). `acceleration` is ignored — Apple Silicon already uses
/// Metal automatically through the bottled binary.
///
/// **Linux:** not supported here — use distro packages or build from source.
pub async fn download_whisper_cli_managed(
    _app: &AppHandle,
    _sink: &SinkHandle,
    _acceleration: WhisperAcceleration,
    _cancel: &CancellationToken,
) -> Result<DownloadedWhisperCli, String> {
    #[cfg(windows)]
    {
        let resolved =
            tokio::task::spawn_blocking(move || resolve_whisper_acceleration(_acceleration))
                .await
                .map_err(|e| format!("GPU detection task: {e}"))?;
        let m = tools_manifest();
        let entry = match resolved {
            WhisperAcceleration::Cuda | WhisperAcceleration::Auto => &m.windows_whisper_zip_cublas,
            WhisperAcceleration::Vulkan => &m.windows_whisper_zip_vulkan,
            WhisperAcceleration::Cpu => &m.windows_whisper_zip_cpu,
        };
        return download_whisper_cli_windows(
            &managed_bin_dir(_app)?,
            _sink,
            resolved,
            entry,
            _cancel,
        )
        .await;
    }
    #[cfg(target_os = "macos")]
    {
        return download_whisper_cli_macos_bottle_then_fallback(_app, _sink, _cancel).await;
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err(
            "Automatic whisper-cli setup is available on Windows (download) and macOS (Homebrew detection). On Linux install whisper.cpp from your package manager."
                .to_string(),
        )
    }
}

/// Resolve `Auto` against the current host: NVIDIA → CUDA, otherwise CPU. CUDA/Vulkan/CPU
/// pass through unchanged. Vulkan is never auto-selected — the user opts in explicitly.
pub fn resolve_whisper_acceleration(req: WhisperAcceleration) -> WhisperAcceleration {
    match req {
        WhisperAcceleration::Auto => match crate::gpu_detect::detect_gpu().kind {
            crate::gpu_detect::GpuKind::Nvidia => WhisperAcceleration::Cuda,
            _ => WhisperAcceleration::Cpu,
        },
        other => other,
    }
}

/// Subdirectory under `app_data_dir/v2t/bin/` for each variant. Multiple variants can
/// coexist so L3 fallback can find the CPU build even when the active one is CUDA.
pub fn whisper_variant_subdir(acc: WhisperAcceleration) -> &'static str {
    match acc {
        WhisperAcceleration::Auto | WhisperAcceleration::Cuda => "whisper-cpp-cublas",
        WhisperAcceleration::Vulkan => "whisper-cpp-vulkan",
        WhisperAcceleration::Cpu => "whisper-cpp-cpu",
    }
}

/// Bring back a whisper folder whose replacement was interrupted (the app was killed between the
/// two renames), so the configured path works again without a new install.
#[cfg(any(windows, target_os = "macos"))]
pub fn recover_interrupted_installs(base: &Path) {
    let exe_name = if cfg!(windows) { "whisper-cli.exe" } else { "whisper-cli" };
    let _lock = tool_install::WHISPER_CLI_LOCK.blocking_lock();
    for dir in [
        whisper_variant_subdir(WhisperAcceleration::Cpu),
        whisper_variant_subdir(WhisperAcceleration::Cuda),
        whisper_variant_subdir(WhisperAcceleration::Vulkan),
        // macOS and legacy Windows installs.
        "whisper-cpp",
    ] {
        if let Err(e) = tool_install::recover_dir(&base.join(dir), exe_name) {
            eprintln!("[v2t] whisper install recovery: {e}");
        }
    }
}

/// `Some(path)` if a previously-installed CPU variant is present (for L3 fallback). On Windows the
/// processor build of the component manager comes first (ADR 0006).
pub fn locate_installed_cpu_whisper_cli(app: &AppHandle) -> Option<PathBuf> {
    if cfg!(windows) {
        if let Some(p) = crate::components::pipeline_tool("whisper-cli") {
            return Some(p);
        }
    }
    let base = managed_bin_dir(app).ok()?;
    let exe_name = if cfg!(windows) { "whisper-cli.exe" } else { "whisper-cli" };
    let candidates = [
        base.join(whisper_variant_subdir(WhisperAcceleration::Cpu)).join(exe_name),
        // Legacy installs (pre-1.5.0-rc2) extracted to "whisper-cpp/" without a variant suffix.
        base.join("whisper-cpp").join(exe_name),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

/// Download Deno into the managed bin dir so yt-dlp can use it as JS runtime.
/// Windows: `deno.exe` from GitHub release zip. macOS: `deno` from release zip.
pub async fn install_deno_managed(
    _app: &AppHandle,
    _sink: &SinkHandle,
    _cancel: &CancellationToken,
) -> Result<InstalledDeno, String> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let m = tools_manifest();
        let source = if cfg!(windows) {
            &m.windows_deno_zip
        } else if cfg!(target_arch = "aarch64") {
            &m.macos_deno_darwin_arm64
        } else {
            &m.macos_deno_darwin_x64
        };
        return install_deno_inner(&managed_bin_dir(_app)?, _sink, source, _cancel).await;
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err(
            "Automatic Deno download is available on Windows and macOS only. Install via your package manager (e.g. `curl -fsSL https://deno.land/install.sh | sh`) and set JS runtimes to 'deno'."
                .to_string(),
        )
    }
}

#[cfg(any(windows, target_os = "macos"))]
async fn install_deno_inner(
    base: &Path,
    sink: &SinkHandle,
    source: &ToolDownloadEntry,
    cancel: &CancellationToken,
) -> Result<InstalledDeno, String> {
    let _lock = await_download(cancel, tool_install::DENO_LOCK.lock()).await?;
    std::fs::create_dir_all(base).map_err(|e| format!("create bin dir: {e}"))?;
    tool_install::remove_stale_parts(base, "deno");

    let deno_exe_name = if cfg!(windows) { "deno.exe" } else { "deno" };
    let deno_dest = base.join(deno_exe_name);

    let tmp_zip = Staging::new(base, "deno", ".zip");
    let staged_exe = Staging::new(base, "deno", "");

    emit(
        sink,
        ToolDownloadProgress {
            tool: "deno".to_string(),
            phase: "downloading".to_string(),
            bytes_received: 0,
            total_bytes: None,
            message: "Downloading Deno runtime from GitHub…".to_string(),
        },
    );

    download_file_streaming(sink, &source.url, tmp_zip.path(), "deno", &source.sha256, cancel)
        .await?;

    emit(
        sink,
        ToolDownloadProgress {
            tool: "deno".to_string(),
            phase: "extracting".to_string(),
            bytes_received: tmp_zip.path().metadata().map(|m| m.len()).unwrap_or(0),
            total_bytes: None,
            message: format!("Extracting {deno_exe_name}…"),
        },
    );

    let dest = deno_dest.clone();
    let zip_path = tmp_zip.path().to_path_buf();
    let staged = staged_exe.path().to_path_buf();
    let exe_name = deno_exe_name.to_string();
    run_blocking(move || {
        use std::fs::File;
        use zip::ZipArchive;

        let f = File::open(&zip_path).map_err(|e| format!("open zip: {e}"))?;
        let mut archive = ZipArchive::new(f).map_err(|e| format!("read zip: {e}"))?;

        for i in 0..archive.len() {
            let mut file = archive.by_index(i).map_err(|e| format!("zip entry: {e}"))?;
            let name = file.name().replace('\\', "/");
            // The zip contains just "deno.exe" (Windows) or "deno" (macOS) at the root.
            let basename = name.rsplit('/').next().unwrap_or(&name);
            if basename.eq_ignore_ascii_case(&exe_name) {
                write_executable(&mut file, &staged, &exe_name)?;
                return tool_install::replace_file(&staged, &dest);
            }
        }
        Err(format!("{exe_name} not found inside the Deno release zip"))
    })
    .await?;

    emit(
        sink,
        ToolDownloadProgress {
            tool: "deno".to_string(),
            phase: "done".to_string(),
            bytes_received: deno_dest.metadata().map(|m| m.len()).unwrap_or(0),
            total_bytes: None,
            message: format!("Deno installed to {}", deno_dest.display()),
        },
    );

    Ok(InstalledDeno {
        js_runtimes: "deno".to_string(),
    })
}

#[cfg(windows)]
async fn download_whisper_cli_windows(
    base: &Path,
    sink: &SinkHandle,
    acceleration: WhisperAcceleration,
    entry: &ToolDownloadEntry,
    cancel: &CancellationToken,
) -> Result<DownloadedWhisperCli, String> {
    // Checked before the folder is touched. The Vulkan choice stays: a build of your own works.
    if acceleration == WhisperAcceleration::Vulkan && entry.url.is_empty() {
        return Err(
            "There is no official Vulkan build of whisper-cli for Windows (whisper.cpp does not publish one), so v2t cannot download it. Choose CPU or CUDA as the whisper acceleration and install again, or set the path to your own Vulkan build of whisper-cli in Settings. Nothing was changed."
                .to_string(),
        );
    }
    let _lock = await_download(cancel, tool_install::WHISPER_CLI_LOCK.lock()).await?;
    std::fs::create_dir_all(base).map_err(|e| format!("create bin dir: {e}"))?;
    let subdir = whisper_variant_subdir(acceleration);
    let dest_dir = base.join(subdir);
    tool_install::remove_stale_parts(base, "whisper-cli");
    tool_install::recover_dir(&dest_dir, "whisper-cli.exe")?;

    let tmp_zip = Staging::new(base, "whisper-cli", ".zip");
    let staged_dir = Staging::new(base, "whisper-cli", "");
    std::fs::create_dir_all(staged_dir.path())
        .map_err(|e| format!("create {subdir} staging dir: {e}"))?;

    let label = match acceleration {
        WhisperAcceleration::Cuda | WhisperAcceleration::Auto => "CUDA / cuBLAS",
        WhisperAcceleration::Vulkan => "Vulkan",
        WhisperAcceleration::Cpu => "CPU",
    };

    emit(
        sink,
        ToolDownloadProgress {
            tool: "whisper-cli".to_string(),
            phase: "downloading".to_string(),
            bytes_received: 0,
            total_bytes: None,
            message: format!(
                "Downloading whisper.cpp Windows bundle ({label}, ggml-org/whisper.cpp, MIT)…"
            ),
        },
    );

    download_file_streaming(
        sink,
        &entry.url,
        tmp_zip.path(),
        "whisper-cli",
        &entry.sha256,
        cancel,
    )
    .await?;

    emit(
        sink,
        ToolDownloadProgress {
            tool: "whisper-cli".to_string(),
            phase: "extracting".to_string(),
            bytes_received: tmp_zip.path().metadata().map(|m| m.len()).unwrap_or(0),
            total_bytes: None,
            message: "Extracting whisper-cli.exe and DLLs…".to_string(),
        },
    );

    let zip_path = tmp_zip.path().to_path_buf();
    let staged = staged_dir.path().to_path_buf();
    let dest = dest_dir.clone();
    run_blocking(move || {
        extract_whisper_cpp_windows_zip(&zip_path, &staged)?;
        if !staged.join("whisper-cli.exe").is_file() {
            return Err(
                "whisper-cli.exe missing after extract (upstream zip layout may have changed)"
                    .to_string(),
            );
        }
        tool_install::swap_dir(&staged, &dest, "whisper-cli.exe")
    })
    .await?;

    let exe = dest_dir.join("whisper-cli.exe");

    emit(
        sink,
        ToolDownloadProgress {
            tool: "whisper-cli".to_string(),
            phase: "done".to_string(),
            bytes_received: exe.metadata().map(|m| m.len()).unwrap_or(0),
            total_bytes: None,
            message: "whisper-cli ready (keep DLLs in the same folder)".to_string(),
        },
    );

    Ok(DownloadedWhisperCli {
        whisper_cli_path: exe.to_string_lossy().into_owned(),
    })
}

/// `rel` as a path that can only name something inside the destination folder, or `None`.
/// Refused: empty parts (a rooted or UNC path), `..` and anything Windows shortens to it (parts
/// ending in a dot or a space), `:` (a drive or an alternate data stream) and device names.
/// `rel` uses `/` as the separator.
#[cfg(windows)]
fn safe_relative_path(rel: &str) -> Option<PathBuf> {
    const DEVICES: [&str; 4] = ["con", "prn", "aux", "nul"];
    let mut path = PathBuf::new();
    for part in rel.split('/') {
        let stem = part.split('.').next().unwrap_or(part).trim_end().to_ascii_lowercase();
        let numbered_device = stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.ends_with(|c: char| c.is_ascii_digit());
        if part.is_empty()
            || part.ends_with(['.', ' '])
            || part.contains([':', '\0'])
            || DEVICES.contains(&stem.as_str())
            || numbered_device
        {
            return None;
        }
        path.push(part);
    }
    Some(path)
}

#[cfg(windows)]
fn extract_whisper_cpp_windows_zip(zip_path: &Path, dest_dir: &Path) -> Result<(), String> {
    use std::fs::File;
    use zip::ZipArchive;

    let f = File::open(zip_path).map_err(|e| format!("open zip: {e}"))?;
    let mut archive = ZipArchive::new(f).map_err(|e| format!("read zip: {e}"))?;

    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| format!("zip entry: {e}"))?;
        let raw = file.name().replace('\\', "/");
        let Some(rel) = raw
            .strip_prefix("Release/")
            .or_else(|| raw.strip_prefix("release/"))
        else {
            continue;
        };
        if rel.is_empty() {
            continue;
        }
        let is_folder = rel.ends_with('/');
        // One bad name rejects the whole archive: the caller discards the staging folder.
        let safe = safe_relative_path(rel.strip_suffix('/').unwrap_or(rel)).ok_or_else(|| {
            format!(
                "The downloaded whisper.cpp archive has an unsafe path ({:?}), so nothing was installed. The previous installation was left unchanged.",
                file.name()
            )
        })?;
        if is_folder {
            continue;
        }

        let out_path = dest_dir.join(safe);
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("mkdir: {e}"))?;
        }
        let mut out = std::fs::File::create(&out_path)
            .map_err(|e| format!("create {}: {e}", out_path.display()))?;
        std::io::copy(&mut file, &mut out).map_err(|e| format!("write {}: {e}", rel))?;
        out.sync_all().map_err(|e| format!("sync {}: {e}", rel))?;
    }

    Ok(())
}

#[cfg(target_os = "macos")]
async fn download_whisper_cli_macos_bottle_then_fallback(
    app: &AppHandle,
    sink: &SinkHandle,
    cancel: &CancellationToken,
) -> Result<DownloadedWhisperCli, String> {
    let _lock = await_download(cancel, tool_install::WHISPER_CLI_LOCK.lock()).await?;
    let base = managed_bin_dir(app)?;

    match install_whisper_cli_from_bottle(&base, sink, cancel).await {
        Ok(p) => Ok(DownloadedWhisperCli {
            whisper_cli_path: p.to_string_lossy().into_owned(),
        }),
        Err(_) if cancel.is_cancelled() => Err(JOB_CANCELLED_MSG.to_string()),
        Err(bottle_err) => match locate_whisper_cli_macos(sink) {
            Ok(p) => Ok(p),
            Err(find_err) => Err(format!(
                "Could not install whisper-cli from Homebrew bottle:\n{bottle_err}\n\nTried PATH/Homebrew search:\n{find_err}"
            )),
        },
    }
}

/// Build the new `whisper-cpp` folder aside and swap it in. The caller holds the whisper lock.
#[cfg(target_os = "macos")]
async fn install_whisper_cli_from_bottle(
    base: &Path,
    sink: &SinkHandle,
    cancel: &CancellationToken,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(base).map_err(|e| format!("create bin dir: {e}"))?;
    let dest_dir = base.join("whisper-cpp");
    tool_install::remove_stale_parts(base, "whisper-cli");
    tool_install::recover_dir(&dest_dir, "whisper-cli")?;

    let staged_dir = Staging::new(base, "whisper-cli", "");
    crate::whisper_bottle_macos::download_whisper_cli_from_homebrew_bottle(
        sink, staged_dir.path(), cancel,
    )
    .await?;

    let staged = staged_dir.path().to_path_buf();
    let dest = dest_dir.clone();
    run_blocking(move || tool_install::swap_dir(&staged, &dest, "whisper-cli")).await?;

    let exe = dest_dir.join("whisper-cli");
    emit(
        sink,
        ToolDownloadProgress::new(
            "whisper-cli",
            "done",
            exe.metadata().map(|m| m.len()).unwrap_or(0),
            None,
            "whisper-cli ready. If macOS blocks it: xattr -dr com.apple.quarantine \"path\" (see Privacy & Security).",
        ),
    );
    Ok(exe)
}

#[cfg(target_os = "macos")]
fn locate_whisper_cli_macos(sink: &SinkHandle) -> Result<DownloadedWhisperCli, String> {
    emit(
        sink,
        ToolDownloadProgress {
            tool: "whisper-cli".to_string(),
            phase: "searching".to_string(),
            bytes_received: 0,
            total_bytes: None,
            message: "Searching PATH (which whisper-cli, whisper, main) and Homebrew layouts…".to_string(),
        },
    );

    let Some(found) = crate::deps::macos_search_whisper_cli_in_path() else {
        return Err(
            "whisper-cli not found. Checked: /usr/bin/which whisper-cli, whisper, main; \
             /opt/homebrew and /usr/local bin + whisper-cpp keg paths; Linuxbrew ~/.linuxbrew. \
             Install: brew install whisper-cpp — then use this button again or Pick file…"
                .to_string(),
        );
    };

    let path_str = found.to_string_lossy().into_owned();
    emit(
        sink,
        ToolDownloadProgress {
            tool: "whisper-cli".to_string(),
            phase: "done".to_string(),
            bytes_received: found.metadata().map(|m| m.len()).unwrap_or(0),
            total_bytes: None,
            message: format!("Found {}", path_str),
        },
    );

    Ok(DownloadedWhisperCli {
        whisper_cli_path: path_str,
    })
}

#[cfg(windows)]
async fn download_media_tools_inner(
    dir: &Path,
    sink: &SinkHandle,
    yt_source: &ToolDownloadEntry,
    ff_source: &ToolDownloadEntry,
    cancel: &CancellationToken,
) -> Result<DownloadedMediaTools, String> {
    // Both checksums first, so a bad second entry does not leave the pair half-updated.
    require_sha256("yt-dlp", &yt_source.sha256)?;
    require_sha256("ffmpeg", &ff_source.sha256)?;
    let _lock = await_download(cancel, tool_install::MEDIA_TOOLS_LOCK.lock()).await?;
    std::fs::create_dir_all(dir).map_err(|e| format!("create bin dir: {e}"))?;
    tool_install::remove_stale_parts(dir, "yt-dlp");
    tool_install::remove_stale_parts(dir, "ffmpeg");

    let yt_dest = dir.join("yt-dlp.exe");
    let ff_dest = dir.join("ffmpeg.exe");

    emit(
        sink,
        ToolDownloadProgress {
            tool: "yt-dlp".to_string(),
            phase: "downloading".to_string(),
            bytes_received: 0,
            total_bytes: None,
            message: "Downloading yt-dlp.exe…".to_string(),
        },
    );

    install_downloaded_executable(sink, yt_source, &yt_dest, "yt-dlp", cancel).await?;

    emit(
        sink,
        ToolDownloadProgress {
            tool: "yt-dlp".to_string(),
            phase: "done".to_string(),
            bytes_received: yt_dest
                .metadata()
                .map(|m| m.len())
                .unwrap_or(0),
            total_bytes: None,
            message: "yt-dlp ready".to_string(),
        },
    );

    let tmp_zip = Staging::new(dir, "ffmpeg", ".zip");
    let staged_ff = Staging::new(dir, "ffmpeg", "");

    emit(
        sink,
        ToolDownloadProgress {
            tool: "ffmpeg".to_string(),
            phase: "downloading".to_string(),
            bytes_received: 0,
            total_bytes: None,
            message: "Downloading FFmpeg zip (this may take a while)…".to_string(),
        },
    );

    download_file_streaming(
        sink, &ff_source.url, tmp_zip.path(), "ffmpeg", &ff_source.sha256, cancel,
    )
    .await?;

    emit(
        sink,
        ToolDownloadProgress {
            tool: "ffmpeg".to_string(),
            phase: "extracting".to_string(),
            bytes_received: tmp_zip.path().metadata().map(|m| m.len()).unwrap_or(0),
            total_bytes: None,
            message: "Extracting ffmpeg.exe…".to_string(),
        },
    );

    let zip_path = tmp_zip.path().to_path_buf();
    let staged = staged_ff.path().to_path_buf();
    let dest = ff_dest.clone();
    run_blocking(move || {
        extract_ffmpeg_exe_from_zip(&zip_path, &staged)?;
        tool_install::replace_file(&staged, &dest)
    })
    .await?;

    emit(
        sink,
        ToolDownloadProgress {
            tool: "ffmpeg".to_string(),
            phase: "done".to_string(),
            bytes_received: ff_dest
                .metadata()
                .map(|m| m.len())
                .unwrap_or(0),
            total_bytes: None,
            message: "ffmpeg ready".to_string(),
        },
    );

    Ok(DownloadedMediaTools {
        ffmpeg_path: ff_dest.to_string_lossy().into_owned(),
        yt_dlp_path: yt_dest.to_string_lossy().into_owned(),
    })
}

#[cfg(target_os = "macos")]
async fn download_media_tools_inner(
    dir: &Path,
    sink: &SinkHandle,
    yt_source: &ToolDownloadEntry,
    ff_source: &ToolDownloadEntry,
    cancel: &CancellationToken,
) -> Result<DownloadedMediaTools, String> {
    // Both checksums first, so a bad second entry does not leave the pair half-updated.
    require_sha256("yt-dlp", &yt_source.sha256)?;
    require_sha256("ffmpeg", &ff_source.sha256)?;
    let _lock = await_download(cancel, tool_install::MEDIA_TOOLS_LOCK.lock()).await?;
    std::fs::create_dir_all(dir).map_err(|e| format!("create bin dir: {e}"))?;
    tool_install::remove_stale_parts(dir, "yt-dlp");
    tool_install::remove_stale_parts(dir, "ffmpeg");

    let yt_dest = dir.join("yt-dlp");
    let ff_dest = dir.join("ffmpeg");

    emit(
        sink,
        ToolDownloadProgress {
            tool: "yt-dlp".to_string(),
            phase: "downloading".to_string(),
            bytes_received: 0,
            total_bytes: None,
            message: "Downloading yt-dlp (macOS)…".to_string(),
        },
    );

    install_downloaded_executable(sink, yt_source, &yt_dest, "yt-dlp", cancel).await?;

    emit(
        sink,
        ToolDownloadProgress {
            tool: "yt-dlp".to_string(),
            phase: "done".to_string(),
            bytes_received: yt_dest
                .metadata()
                .map(|m| m.len())
                .unwrap_or(0),
            total_bytes: None,
            message: "yt-dlp ready".to_string(),
        },
    );

    emit(
        sink,
        ToolDownloadProgress {
            tool: "ffmpeg".to_string(),
            phase: "downloading".to_string(),
            bytes_received: 0,
            total_bytes: None,
            message: "Downloading FFmpeg (static build, may take a while)…".to_string(),
        },
    );

    install_downloaded_executable(sink, ff_source, &ff_dest, "ffmpeg", cancel).await?;

    emit(
        sink,
        ToolDownloadProgress {
            tool: "ffmpeg".to_string(),
            phase: "done".to_string(),
            bytes_received: ff_dest
                .metadata()
                .map(|m| m.len())
                .unwrap_or(0),
            total_bytes: None,
            message: "ffmpeg ready".to_string(),
        },
    );

    Ok(DownloadedMediaTools {
        ffmpeg_path: ff_dest.to_string_lossy().into_owned(),
        yt_dlp_path: yt_dest.to_string_lossy().into_owned(),
    })
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), String> {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    let mut perms = fs::metadata(path)
        .map_err(|e| format!("stat {}: {e}", path.display()))?
        .permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).map_err(|e| format!("chmod {}: {e}", path.display()))
}

#[cfg(any(windows, target_os = "macos"))]
async fn run_blocking(
    job: impl FnOnce() -> Result<(), String> + Send + 'static,
) -> Result<(), String> {
    tokio::task::spawn_blocking(job)
        .await
        .map_err(|e| format!("install task: {e}"))?
}

/// Download an executable that is published as a plain file and replace `dest` with it only after
/// the download is complete and verified.
#[cfg(any(windows, target_os = "macos"))]
async fn install_downloaded_executable(
    sink: &SinkHandle,
    source: &ToolDownloadEntry,
    dest: &Path,
    tool_label: &str,
    cancel: &CancellationToken,
) -> Result<(), String> {
    let parent = dest
        .parent()
        .ok_or_else(|| format!("invalid destination: {}", dest.display()))?;
    let staging = Staging::new(parent, tool_label, "");
    download_file_streaming(sink, &source.url, staging.path(), tool_label, &source.sha256, cancel)
        .await?;
    #[cfg(unix)]
    make_executable(staging.path())?;
    let staged = staging.path().to_path_buf();
    let dest = dest.to_path_buf();
    run_blocking(move || tool_install::replace_file(&staged, &dest)).await
}

/// Write one archive entry to a staging file; it is closed and on disk when this returns.
#[cfg(any(windows, target_os = "macos"))]
fn write_executable(
    entry: &mut impl std::io::Read,
    staged: &Path,
    exe_name: &str,
) -> Result<(), String> {
    let mut out =
        std::fs::File::create(staged).map_err(|e| format!("create {exe_name}: {e}"))?;
    let written = std::io::copy(entry, &mut out).map_err(|e| format!("write {exe_name}: {e}"))?;
    out.sync_all()
        .map_err(|e| format!("sync {exe_name}: {e}"))?;
    drop(out);
    if written == 0 {
        return Err(format!("{exe_name} in the downloaded zip is empty"));
    }
    #[cfg(unix)]
    make_executable(staged)?;
    Ok(())
}

#[cfg(windows)]
fn extract_ffmpeg_exe_from_zip(zip_path: &Path, staged_ffmpeg: &Path) -> Result<(), String> {
    use std::fs::File;
    use zip::ZipArchive;

    let f = File::open(zip_path).map_err(|e| format!("open zip: {e}"))?;
    let mut archive = ZipArchive::new(f).map_err(|e| format!("read zip: {e}"))?;

    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| format!("zip entry: {e}"))?;
        let name = file.name().replace('\\', "/");
        if name.ends_with("/bin/ffmpeg.exe") {
            return write_executable(&mut file, staged_ffmpeg, "ffmpeg.exe");
        }
    }

    Err("ffmpeg.exe not found inside the downloaded zip (upstream layout changed)".to_string())
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) async fn await_download<F: std::future::Future>(
    cancel: &CancellationToken,
    future: F,
) -> Result<F::Output, String> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(JOB_CANCELLED_MSG.to_string()),
        result = future => Ok(result),
    }
}

/// Whether a tool download may follow a redirect to `url` after `hops` earlier ones
/// (card 131, B): the same rule as the components (https only, at most 5 hops).
#[cfg(any(windows, target_os = "macos"))]
fn tool_redirect_allowed(url: &reqwest::Url, hops: usize) -> bool {
    hops < 5 && crate::components::url_allowed(url, false)
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod redirect_tests {
    /// Card 131, B: a tool download follows a redirect only to https, at most 5 times.
    #[test]
    fn a_tool_download_does_not_follow_a_redirect_to_http() {
        let url = |u: &str| reqwest::Url::parse(u).unwrap();
        let ok = super::tool_redirect_allowed;
        assert!(ok(&url("https://objects.githubusercontent.com/x.zip"), 0));
        assert!(!ok(&url("http://objects.githubusercontent.com/x.zip"), 0));
        assert!(!ok(&url("http://127.0.0.1:8080/x.zip"), 0));
        assert!(!ok(&url("ftp://example.com/x.zip"), 0));
        assert!(ok(&url("https://example.com/x.zip"), 4));
        assert!(!ok(&url("https://example.com/x.zip"), 5));
    }
}

/// `dest` must be a staging path: on any error it holds an incomplete or unverified file.
#[cfg(any(windows, target_os = "macos"))]
async fn download_file_streaming(
    sink: &SinkHandle,
    url: &str,
    dest: &Path,
    tool_label: &str,
    sha256_hex: &str,
    cancel: &CancellationToken,
) -> Result<(), String> {
    use tokio::fs::File;
    use tokio::io::AsyncWriteExt;

    // Every tool download passes here: without a checksum no request is made.
    let expect = require_sha256(tool_label, sha256_hex)?;
    let mut hasher = sha2::Sha256::new();

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(7200))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if tool_redirect_allowed(attempt.url(), attempt.previous().len()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|e| format!("HTTP client: {e}"))?;

    let resp = await_download(cancel, client.get(url).send())
        .await?
        .map_err(|e| format!("GET {tool_label}: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("GET {} HTTP {}", tool_label, resp.status()));
    }

    let total = resp
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());

    let mut stream = resp.bytes_stream();
    let mut file = File::create(dest)
        .await
        .map_err(|e| format!("create {}: {e}", dest.display()))?;

    let mut received: u64 = 0;
    let mut last_emit = 0u64;

    let written: Result<(), String> = async {
        while let Some(item) = await_download(cancel, stream.next()).await? {
            let chunk = item.map_err(|e| format!("{tool_label} stream: {e}"))?;
            hasher.update(&chunk);
            file.write_all(&chunk)
                .await
                .map_err(|e| format!("write {}: {e}", dest.display()))?;
            received += chunk.len() as u64;

            if received.saturating_sub(last_emit) > 1024 * 1024 || total == Some(received) {
                last_emit = received;
                emit(
                    sink,
                    ToolDownloadProgress {
                        tool: tool_label.to_string(),
                        phase: "downloading".to_string(),
                        bytes_received: received,
                        total_bytes: total,
                        message: format!(
                            "Downloaded {} MiB{}",
                            received / (1024 * 1024),
                            total
                                .map(|t| format!(" / {} MiB", t / (1024 * 1024)))
                                .unwrap_or_default()
                        ),
                    },
                );
            }
        }
        // tokio writes in the background: only `flush` reports the error of the last write.
        file.flush()
            .await
            .map_err(|e| format!("write {}: {e}", dest.display()))?;
        file.sync_all().await.map_err(|e| format!("sync: {e}"))
    }
    .await;
    // Close the file before it is renamed, extracted or removed.
    drop(file.into_std().await);
    written?;
    if cancel.is_cancelled() {
        return Err(JOB_CANCELLED_MSG.to_string());
    }

    let got = hex::encode(hasher.finalize());
    if got != expect {
        return Err(format!(
            "{tool_label}: SHA-256 mismatch (expected {expect}, got {got}). Retry, or update tools.manifest.json if upstream changed."
        ));
    }

    Ok(())
}
