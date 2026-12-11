//! Card 114: one repeat on the processor after a failed accelerated run. No processes: `launch`
//! is a fake that records what it was asked to start.

use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::Mutex;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::gpu_detect::GpuKind;
use crate::pipeline::JOB_CANCELLED_MSG;
use crate::settings::WhisperAcceleration;
use crate::whisper_accel::{launch_with_cpu_fallback, run_accelerator, Acceleration};

const GPU_CLI: &str = "bin/whisper-cpp-vulkan/whisper-cli";
const CPU_CLI: &str = "bin/whisper-cpp-cpu/whisper-cli";

fn output(code: i32) -> Output {
    #[cfg(windows)]
    let status = std::os::windows::process::ExitStatusExt::from_raw(code as u32);
    #[cfg(unix)]
    let status = std::os::unix::process::ExitStatusExt::from_raw(code << 8);
    Output {
        status,
        stdout: Vec::new(),
        stderr: b"made-up failure".to_vec(),
    }
}

/// One `launch_with_cpu_fallback` over a queue of prepared results.
struct Fake {
    results: Mutex<Vec<Result<Output, String>>>,
    started: Mutex<Vec<(PathBuf, Vec<String>)>>,
    told: Mutex<Vec<(WhisperAcceleration, String)>>,
    accelerator: Option<WhisperAcceleration>,
    cpu_cli: Option<PathBuf>,
    cancel: CancellationToken,
    cancel_during_run: bool,
}

impl Fake {
    fn new(results: Vec<Result<Output, String>>) -> Self {
        Self {
            results: Mutex::new(results),
            started: Mutex::new(Vec::new()),
            told: Mutex::new(Vec::new()),
            accelerator: Some(WhisperAcceleration::Vulkan),
            cpu_cli: Some(PathBuf::from(CPU_CLI)),
            cancel: CancellationToken::new(),
            cancel_during_run: false,
        }
    }

    async fn run(&self, acceleration: &Acceleration) -> Result<Output, String> {
        launch_with_cpu_fallback(
            acceleration,
            Path::new(GPU_CLI),
            &["-m".to_string(), "model".to_string()],
            &self.cancel,
            |_stderr| async { self.accelerator },
            || self.cpu_cli.clone(),
            |from, detail| self.told.lock().unwrap().push((from, detail.to_string())),
            |cli, args| {
                self.started.lock().unwrap().push((cli, args));
                if self.cancel_during_run {
                    self.cancel.cancel();
                }
                let result = self.results.lock().unwrap().remove(0);
                async { result }
            },
        )
        .await
    }

    fn started(&self) -> Vec<(String, bool)> {
        self.started
            .lock()
            .unwrap()
            .iter()
            .map(|(cli, args)| {
                (
                    cli.to_string_lossy().into_owned(),
                    args.iter().any(|a| a == "-ng"),
                )
            })
            .collect()
    }
}

fn vulkan_job() -> Acceleration {
    Acceleration::new(WhisperAcceleration::Vulkan)
}

#[tokio::test]
async fn card114_failed_accelerated_run_is_repeated_once_on_the_processor() {
    let fake = Fake::new(vec![Ok(output(1)), Ok(output(0))]);
    let out = fake.run(&vulkan_job()).await.unwrap();
    assert!(out.status.success());
    assert_eq!(
        fake.started(),
        vec![(GPU_CLI.to_string(), false), (CPU_CLI.to_string(), true)]
    );
    let told = fake.told.lock().unwrap();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].0, WhisperAcceleration::Vulkan);
    assert!(told[0].1.contains("made-up failure"), "{}", told[0].1);
}

#[tokio::test]
async fn card114_without_a_processor_build_the_same_file_runs_without_the_gpu() {
    let mut fake = Fake::new(vec![Err("Failed to spawn whisper-cli: x".into()), Ok(output(0))]);
    fake.cpu_cli = None;
    fake.run(&vulkan_job()).await.unwrap();
    assert_eq!(
        fake.started(),
        vec![(GPU_CLI.to_string(), false), (GPU_CLI.to_string(), true)]
    );
}

#[tokio::test]
async fn card114_a_failed_processor_repeat_is_not_repeated() {
    let fake = Fake::new(vec![Ok(output(1)), Ok(output(2)), Ok(output(0))]);
    let out = fake.run(&vulkan_job()).await.unwrap();
    assert!(!out.status.success());
    assert_eq!(fake.started().len(), 2);
}

#[tokio::test]
async fn card114_the_rest_of_the_job_stays_on_the_processor() {
    let job = vulkan_job();
    let fake = Fake::new(vec![Ok(output(1)), Ok(output(0)), Ok(output(1)), Ok(output(0))]);
    fake.run(&job).await.unwrap();
    // The next chunk: one run, on the processor, and its failure stands.
    let out = fake.run(&job).await.unwrap();
    assert!(!out.status.success());
    assert_eq!(fake.started().len(), 3);
    assert_eq!(fake.started()[2], (CPU_CLI.to_string(), true));
    assert_eq!(fake.told.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn card114_cancel_is_not_repeated() {
    // The runner reports the cancel.
    let fake = Fake::new(vec![Err(JOB_CANCELLED_MSG.into()), Ok(output(0))]);
    assert_eq!(fake.run(&vulkan_job()).await.unwrap_err(), JOB_CANCELLED_MSG);
    assert_eq!(fake.started().len(), 1);

    // The process failed while the job was being cancelled.
    let mut fake = Fake::new(vec![Ok(output(1)), Ok(output(0))]);
    fake.cancel_during_run = true;
    assert_eq!(fake.run(&vulkan_job()).await.unwrap_err(), JOB_CANCELLED_MSG);
    assert_eq!(fake.started().len(), 1);
    assert!(fake.told.lock().unwrap().is_empty());

    // Cancelled before the start.
    let fake = Fake::new(vec![Ok(output(0))]);
    fake.cancel.cancel();
    assert_eq!(fake.run(&vulkan_job()).await.unwrap_err(), JOB_CANCELLED_MSG);
    assert!(fake.started().is_empty());
}

/// The check right after the first run: the run itself ended well, the job was cancelled.
#[tokio::test]
async fn card114_cancel_right_after_the_first_run_drops_its_result() {
    let mut fake = Fake::new(vec![Ok(output(0))]);
    fake.cancel_during_run = true;
    assert_eq!(fake.run(&vulkan_job()).await.unwrap_err(), JOB_CANCELLED_MSG);
    assert_eq!(fake.started().len(), 1);
}

/// The check before the second run: cancelled while the answer about the video card arrived.
#[tokio::test]
async fn card114_cancel_before_the_second_run_starts_nothing() {
    let cancel = CancellationToken::new();
    let started = Mutex::new(0);
    let result = launch_with_cpu_fallback(
        &vulkan_job(),
        Path::new(GPU_CLI),
        &[],
        &cancel,
        |_stderr| async {
            cancel.cancel();
            Some(WhisperAcceleration::Vulkan)
        },
        || None,
        |_, _| panic!("a cancelled job does not fall back"),
        |_, _| {
            *started.lock().unwrap() += 1;
            async { Ok(output(1)) }
        },
    )
    .await;
    assert_eq!(result.unwrap_err(), JOB_CANCELLED_MSG);
    assert_eq!(*started.lock().unwrap(), 1);
}

#[tokio::test(start_paused = true)]
async fn card114_cancel_does_not_wait_for_the_video_card_question() {
    let cancel = CancellationToken::new();
    let job = vulkan_job();
    let run = launch_with_cpu_fallback(
        &job,
        Path::new(GPU_CLI),
        &[],
        &cancel,
        |_stderr| std::future::pending::<Option<WhisperAcceleration>>(),
        || None,
        |_, _| panic!("a cancelled job does not fall back"),
        |_, _| async { Ok(output(1)) },
    );
    let stop = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        cancel.cancel();
    };
    let (result, ()) = tokio::join!(tokio::time::timeout(Duration::from_secs(60), run), stop);
    assert_eq!(
        result.expect("the cancel must end the wait").unwrap_err(),
        JOB_CANCELLED_MSG
    );
}

#[tokio::test]
async fn card114_a_processor_run_is_not_repeated() {
    let mut fake = Fake::new(vec![Ok(output(1)), Ok(output(0))]);
    fake.accelerator = None;
    let out = fake.run(&Acceleration::new(WhisperAcceleration::Cpu)).await.unwrap();
    assert!(!out.status.success());
    assert_eq!(fake.started().len(), 1);
    assert!(fake.told.lock().unwrap().is_empty());
}

#[tokio::test]
async fn card114_a_timeout_is_not_repeated() {
    let fake = Fake::new(vec![Err("whisper-cli timed out after 7200s".into()), Ok(output(0))]);
    assert!(fake.run(&vulkan_job()).await.is_err());
    assert_eq!(fake.started().len(), 1);
}

#[test]
fn card114_which_runs_are_accelerated() {
    use WhisperAcceleration::{Auto, Cpu, Cuda, Vulkan};
    let none = || (GpuKind::None, false);
    let own = Path::new("tools/whisper-cli");
    let at = |dir: &str| PathBuf::from("bin").join(dir).join("whisper-cli");

    // The folder of an installed variant says what it is, whatever the setting.
    assert_eq!(run_accelerator(Cuda, &at("whisper-cpp-cpu"), "cuda error", none), None);
    assert_eq!(run_accelerator(Cpu, &at("whisper-cpp-cublas"), "", none), Some(Cuda));
    assert_eq!(run_accelerator(Auto, &at("whisper-cpp-vulkan"), "", none), Some(Vulkan));
    // The user's own file: the setting.
    assert_eq!(run_accelerator(Cuda, own, "", none), Some(Cuda));
    assert_eq!(run_accelerator(Vulkan, own, "", none), Some(Vulkan));
    assert_eq!(run_accelerator(Cpu, own, "", none), None);
    // Auto: the video card.
    assert_eq!(run_accelerator(Auto, own, "", || (GpuKind::Nvidia, false)), Some(Cuda));
    assert_eq!(run_accelerator(Auto, own, "", || (GpuKind::Amd, true)), Some(Vulkan));
    assert_eq!(run_accelerator(Auto, own, "", || (GpuKind::Intel, true)), Some(Vulkan));
    assert_eq!(run_accelerator(Auto, own, "", || (GpuKind::Amd, false)), None);
    assert_eq!(run_accelerator(Auto, own, "", || (GpuKind::None, true)), None);
    // What 2.x already caught by the text of the error.
    assert_eq!(run_accelerator(Cpu, own, "CUDA error 100", none), Some(Cuda));
    assert_eq!(run_accelerator(Auto, own, "vk_error_initialization_failed", none), Some(Vulkan));
}

/// ADR 0006: the builds of the component manager lie in `components/<name>/<version>/`. The
/// Vulkan component is a Vulkan run whatever the setting; the Windows processor build is not
/// accelerated (on macOS the same name is the Metal build, so the setting decides there).
#[test]
fn a_component_build_says_what_it_is_by_its_component_folder() {
    use WhisperAcceleration::{Auto, Cpu, Cuda, Vulkan};
    let none = || (GpuKind::None, false);
    let at = |name: &str| PathBuf::from("components").join(name).join("1.9.6").join("whisper-cli.exe");
    assert_eq!(run_accelerator(Cpu, &at("whisper-cli-vulkan"), "", none), Some(Vulkan));
    assert_eq!(run_accelerator(Auto, &at("whisper-cli-vulkan"), "", none), Some(Vulkan));
    if cfg!(windows) {
        assert_eq!(run_accelerator(Cuda, &at("whisper-cli"), "", none), None);
        assert_eq!(run_accelerator(Auto, &at("whisper-cli"), "", || (GpuKind::Amd, true)), None);
    }
}
