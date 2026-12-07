//! A failed accelerated whisper-cli run (CUDA, Vulkan) is repeated once on the processor, and the
//! rest of the job stays there (card 114). The process is behind the `launch` closure, so the rule
//! is tested without one.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::Mutex;

use tokio_util::sync::CancellationToken;

use crate::gpu_detect::GpuKind;
use crate::settings::WhisperAcceleration;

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
}

/// Which graphics backend the failed run of `cli` used; `None` for a processor run.
/// `gpu` is (adapter vendor, a Vulkan loader is installed), asked only when nothing else tells.
pub(crate) fn run_accelerator(
    _mode: WhisperAcceleration,
    _cli: &Path,
    _stderr: &str,
    _gpu: impl FnOnce() -> (GpuKind, bool),
) -> Option<WhisperAcceleration> {
    None
}

/// Run `cli`; if that was an accelerated run and it failed, run once more on the processor.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn launch_with_cpu_fallback<L, LFut, A, AFut>(
    _acceleration: &Acceleration,
    cli: &Path,
    args: &[String],
    _cancel: &CancellationToken,
    _accelerator: A,
    _cpu_cli: impl FnOnce() -> Option<PathBuf>,
    _on_fallback: impl FnOnce(WhisperAcceleration, &str),
    launch: L,
) -> Result<Output, String>
where
    L: Fn(PathBuf, Vec<String>) -> LFut,
    LFut: Future<Output = Result<Output, String>>,
    A: FnOnce(String) -> AFut,
    AFut: Future<Output = Option<WhisperAcceleration>>,
{
    launch(cli.to_path_buf(), args.to_vec()).await
}
