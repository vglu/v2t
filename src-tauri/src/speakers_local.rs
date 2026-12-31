//! The adapter of this computer (design §9.2): the sherpa-onnx diarization program with the
//! pyannote segmentation and WeSpeaker models, run as a separate process. Nothing leaves the
//! computer. Cancel ends the process.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use async_trait::async_trait;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::process_kill::{SpawnError, StreamingProcessTree};
use crate::send_consent::Outgoing;
use crate::speakers::{SeparationError, SeparationInput, SeparationMethod, SpeakerSeparator, Turn};

pub(crate) struct LocalSeparator {
    pub program: PathBuf,
    pub segmentation: PathBuf,
    pub embedding: PathBuf,
    pub ffmpeg: PathBuf,
    /// Of the installed component.
    pub version: String,
}

/// The component of the manager (ADR 0004): the program and its two models.
pub(crate) const COMPONENT: &str = "speakers";

impl LocalSeparator {
    /// The installed component; `None` until all of it is there.
    pub(crate) fn installed(ffmpeg: PathBuf) -> Option<Self> {
        let (dir, entry) = crate::components::installed_dir(COMPONENT)?;
        // The order of the parts in the manifest: segmentation, then voices.
        let model = |part: usize| {
            let file = entry.parts.get(part)?.files.iter().find(|f| f.ends_with(".onnx"))?;
            Some(dir.join(file))
        };
        Some(LocalSeparator {
            program: dir.join(&entry.entry),
            segmentation: model(0)?,
            embedding: model(1)?,
            ffmpeg,
            version: entry.version.clone(),
        })
    }
}

#[async_trait]
impl SpeakerSeparator for LocalSeparator {
    fn method(&self) -> SeparationMethod {
        SeparationMethod::Local
    }

    fn version(&self) -> String {
        self.version.clone()
    }

    fn outgoing(&self) -> Option<Outgoing> {
        None
    }

    async fn separate(
        &self,
        input: SeparationInput<'_>,
        cancel: &CancellationToken,
        progress: &(dyn Fn(f32) + Send + Sync),
    ) -> Result<Vec<Turn>, SeparationError> {
        let failed = |m: String| SeparationError::Failed(m);
        // Removed on drop; the start-up cleanup takes what a crash leaves.
        let work = tempfile::Builder::new()
            .prefix("v2t-subs-speakers-")
            .tempdir()
            .map_err(|e| failed(format!("temporary folder: {e}")))?;
        // The program reads its arguments in the ANSI code page: it is given plain names in its
        // working folder, whatever the folders of this computer are called.
        for (model, name) in [(&self.segmentation, SEGMENTATION), (&self.embedding, EMBEDDING)] {
            let (model, dest) = (model.clone(), work.path().join(name));
            tokio::task::spawn_blocking(move || {
                std::fs::hard_link(&model, &dest).or_else(|_| std::fs::copy(&model, &dest).map(drop))
            })
            .await
            .map_err(|e| failed(e.to_string()))?
            .map_err(|e| failed(format!("model: {e}")))?;
        }
        let count = threads(std::thread::available_parallelism().map_or(1, usize::from));
        let mut convert = Command::new(&self.ffmpeg);
        convert
            .args(["-nostdin", "-y", "-i"])
            .arg(input.audio)
            .args(["-vn", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le", "-threads"])
            .arg(count.to_string())
            .arg(SOUND);
        run_background(convert, work.path(), cancel, &|_| {}).await?;
        let mut separate = Command::new(&self.program);
        separate.args(arguments(input.speakers, count));
        let output = run_background(separate, work.path(), cancel, &|line| {
            if let Some(percent) = percent_of(line) {
                progress(percent);
            }
        })
        .await?;
        Ok(parse_turns(&output))
    }
}

#[async_trait]
impl crate::speaker_split::Decoder for LocalSeparator {
    async fn to_wav(&self, audio: &Path, dest: &Path, cancel: &CancellationToken) -> Result<(), SeparationError> {
        let mut convert = Command::new(&self.ffmpeg);
        convert
            .args(["-nostdin", "-y", "-i"])
            .arg(audio)
            .args(["-vn", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le", "-threads"])
            .arg(threads(std::thread::available_parallelism().map_or(1, usize::from)).to_string())
            .arg(dest);
        let folder = dest.parent().unwrap_or_else(|| Path::new("."));
        run_background(convert, folder, cancel, &|_| {}).await.map(drop)
    }
}

const SOUND: &str = "audio.wav";
const SEGMENTATION: &str = "segmentation.onnx";
const EMBEDDING: &str = "embedding.onnx";
/// Calibrated on the trial of card 144 for WeSpeaker ResNet34-LM: it does not transfer to
/// another model.
const THRESHOLD: &str = "1.0";

/// At most four, and half of the computer: it stays usable while this runs.
fn threads(available: usize) -> usize {
    (available / 2).clamp(1, 4)
}

fn arguments(speakers: Option<u8>, threads: usize) -> Vec<String> {
    let clustering = match speakers {
        Some(count) => format!("--clustering.num-clusters={count}"),
        None => format!("--clustering.cluster-threshold={THRESHOLD}"),
    };
    vec![
        clustering,
        format!("--segmentation.pyannote-model={SEGMENTATION}"),
        format!("--embedding.model={EMBEDDING}"),
        format!("--segmentation.num-threads={threads}"),
        format!("--embedding.num-threads={threads}"),
        SOUND.to_string(),
    ]
}

/// `progress 62.34%`, on the error stream.
fn percent_of(line: &str) -> Option<f32> {
    line.strip_prefix("progress ")?.strip_suffix('%')?.trim().parse().ok()
}

/// `0.318 -- 6.865 speaker_00`, one line for each turn.
fn parse_turns(output: &str) -> Vec<Turn> {
    let ms = |seconds: &str| {
        let seconds: f64 = seconds.parse().ok()?;
        (seconds.is_finite() && seconds >= 0.0).then(|| (seconds * 1_000.0).round() as u64)
    };
    output
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let (start, dash, end, label) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
            (dash == "--" && label.starts_with("speaker_") && parts.next().is_none()).then_some(())?;
            Some(Turn { start_ms: ms(start)?, end_ms: ms(end)?, label: label.to_string() })
        })
        .collect()
}

/// The last lines of the error stream that a failure is told by.
const TOLD_LINES: usize = 3;

/// Runs one program below the priority of everything else, with what it starts. Cancel and the
/// end of the app end it. `on_line` gets each line of the error stream as it comes.
pub(crate) async fn run_background(
    mut command: Command,
    folder: &Path,
    cancel: &CancellationToken,
    on_line: &(dyn Fn(&str) + Send + Sync),
) -> Result<String, SeparationError> {
    let failed = |m: String| SeparationError::Failed(m);
    if cancel.is_cancelled() {
        return Err(SeparationError::Cancelled);
    }
    command
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let (mut child, tree) = StreamingProcessTree::spawn(&mut command).map_err(|e| {
        let (SpawnError::Start(e) | SpawnError::Contain(e)) = e;
        failed(format!("cannot start: {e}"))
    })?;
    tree.in_background(&child);
    let mut out = child.stdout.take().ok_or_else(|| failed("no output".into()))?;
    let errors = child.stderr.take().ok_or_else(|| failed("no error stream".into()))?;
    let read_out = async {
        let mut bytes = Vec::new();
        let _ = out.read_to_end(&mut bytes).await;
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let read_errors = async {
        let mut told: VecDeque<String> = VecDeque::new();
        let mut lines = BufReader::new(errors);
        let mut bytes = Vec::new();
        while matches!(lines.read_until(b'\n', &mut bytes).await, Ok(n) if n > 0) {
            let line = String::from_utf8_lossy(&bytes).trim().to_string();
            bytes.clear();
            on_line(&line);
            if !line.is_empty() && !line.starts_with("progress ") {
                told.push_back(line.chars().take(300).collect());
                if told.len() > TOLD_LINES {
                    told.pop_front();
                }
            }
        }
        Vec::from(told).join(" | ")
    };
    // Waited for after the pipes: a reaped program's number is no longer the group's to kill.
    let finished = async {
        let (output, told) = tokio::join!(read_out, read_errors);
        (output, told, child.wait().await)
    };
    let done = tokio::select! {
        biased;
        () = cancel.cancelled() => None,
        done = finished => Some(done),
    };
    let Some((output, told, status)) = done else {
        tree.kill();
        let _ = child.wait().await;
        return Err(SeparationError::Cancelled);
    };
    let status = status.map_err(|e| failed(e.to_string()))?;
    if !status.success() {
        return Err(failed(format!("{status}: {told}")));
    }
    Ok(output)
}

#[cfg(test)]
#[path = "speakers_local_tests.rs"]
mod tests;
