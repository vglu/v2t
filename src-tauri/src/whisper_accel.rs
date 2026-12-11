//! A failed accelerated whisper-cli run (CUDA, Vulkan) is repeated once on the processor, and the
//! rest of the job stays there (card 114). The process is behind the `launch` closure, so the rule
//! is tested without one.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::Mutex;

use tokio_util::sync::CancellationToken;

use crate::gpu_detect::GpuKind;
use crate::pipeline::{self, JOB_CANCELLED_MSG};
use crate::settings::WhisperAcceleration;

/// Start of the error of a run that exceeded its time limit.
pub(crate) const TIMED_OUT_PREFIX: &str = "whisper-cli timed out after";

/// whisper-cli: do not use the graphics card.
const NO_GPU_ARG: &str = "-ng";

/// Acceleration of one job: what the settings ask for, and the processor build it fell back to.
pub(crate) struct Acceleration {
    pub mode: WhisperAcceleration,
    fallback: Mutex<Option<PathBuf>>,
}

impl Acceleration {
    pub fn new(mode: WhisperAcceleration) -> Self {
        Self {
            mode,
            fallback: Mutex::new(None),
        }
    }

    fn fallback(&self) -> std::sync::MutexGuard<'_, Option<PathBuf>> {
        self.fallback.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Which graphics backend the failed run of `cli` used; `None` for a processor run.
/// `gpu` is (adapter vendor, a Vulkan loader is installed), asked only when nothing else tells.
pub(crate) fn run_accelerator(
    mode: WhisperAcceleration,
    cli: &Path,
    stderr: &str,
    gpu: impl FnOnce() -> (GpuKind, bool),
) -> Option<WhisperAcceleration> {
    use WhisperAcceleration::{Auto, Cpu, Cuda, Vulkan};
    let folder = cli
        .parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    // A build of the component manager: `components/<name>/<version>/` (ADR 0006).
    fn name_of(p: Option<&Path>) -> &str {
        p.and_then(Path::file_name).and_then(|n| n.to_str()).unwrap_or_default()
    }
    let component_dir = cli.parent().and_then(Path::parent);
    let in_store = name_of(component_dir.and_then(Path::parent)) == "components";
    let component = if in_store { name_of(component_dir) } else { "" };
    if component == crate::components::WHISPER_VULKAN {
        return Some(Vulkan);
    }
    // The Windows processor build; on macOS the same name is the Metal build.
    if cfg!(windows) && component == "whisper-cli" {
        return None;
    }
    // An installed variant is what its folder says.
    for variant in [Cpu, Cuda, Vulkan] {
        if folder == crate::tool_download::whisper_variant_subdir(variant) {
            return (variant != Cpu).then_some(variant);
        }
    }
    // The error text of a graphics backend (what 2.x already caught).
    if crate::whisper_local::looks_like_gpu_init_failure(stderr) {
        let s = stderr.to_ascii_lowercase();
        let vulkan = s.contains("vulkan") || s.contains("vk_");
        return Some(if vulkan { Vulkan } else { Cuda });
    }
    match mode {
        Cpu => None,
        Cuda | Vulkan => Some(mode),
        Auto => match gpu() {
            (GpuKind::Nvidia, _) => Some(Cuda),
            (GpuKind::Amd | GpuKind::Intel, true) => Some(Vulkan),
            _ => None,
        },
    }
}

/// Run `cli`; if that was an accelerated run and it failed, run once more on the processor
/// (`cpu_cli` when installed, else the same file, with `-ng`). `on_fallback` gets the backend
/// that failed and why. A cancel and a timeout are returned as they are.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn launch_with_cpu_fallback<L, LFut, A, AFut>(
    acceleration: &Acceleration,
    cli: &Path,
    args: &[String],
    cancel: &CancellationToken,
    accelerator: A,
    cpu_cli: impl FnOnce() -> Option<PathBuf>,
    on_fallback: impl FnOnce(WhisperAcceleration, &str),
    launch: L,
) -> Result<Output, String>
where
    L: Fn(PathBuf, Vec<String>) -> LFut,
    LFut: Future<Output = Result<Output, String>>,
    A: FnOnce(String) -> AFut,
    AFut: Future<Output = Option<WhisperAcceleration>>,
{
    let cancelled = || Err(JOB_CANCELLED_MSG.to_string());
    let without_gpu = || {
        let mut args = args.to_vec();
        args.push(NO_GPU_ARG.to_string());
        args
    };
    if cancel.is_cancelled() {
        return cancelled();
    }
    let fallen_back = acceleration.fallback().clone();
    if let Some(cpu) = fallen_back {
        return launch(cpu, without_gpu()).await;
    }

    let first = launch(cli.to_path_buf(), args.to_vec()).await;
    if cancel.is_cancelled() {
        return cancelled();
    }
    let (stderr, detail) = match &first {
        Ok(out) if out.status.success() => return first,
        Ok(out) => (
            String::from_utf8_lossy(&out.stderr).into_owned(),
            format!(
                "exit {}: {}",
                out.status.code().unwrap_or(-1),
                pipeline::tail_stderr(&out.stderr)
            ),
        ),
        Err(e) if e == JOB_CANCELLED_MSG || e.starts_with(TIMED_OUT_PREFIX) => return first,
        Err(e) => (String::new(), e.clone()),
    };
    // Asking about the video card can take seconds; a cancel does not wait for it.
    let from = tokio::select! {
        biased;
        _ = cancel.cancelled() => return cancelled(),
        from = accelerator(stderr) => from,
    };
    let Some(from) = from else {
        return first;
    };
    if cancel.is_cancelled() {
        return cancelled();
    }
    let cpu = cpu_cli().unwrap_or_else(|| cli.to_path_buf());
    *acceleration.fallback() = Some(cpu.clone());
    on_fallback(from, &detail);
    launch(cpu, without_gpu()).await
}
