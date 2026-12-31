//! Card 166, design §5: key frames of a record's video, shown beside its text.
//! ffmpeg finds the scene changes (the scene detection of `brief_frames`, with
//! the threshold of this card), the changes are spaced and capped, and one small
//! JPEG per change is kept in `records/<id>/frames/<ms>.jpg`. The window names
//! a record and nothing else; the video is the one the player would use.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::brief_frames::{enforce_min_gap, run_frame_command, scene_cuts, uniformly_sample};
use crate::pipeline::JOB_CANCELLED_MSG;
use crate::record_store::{KeyFrame, Records};

/// ffmpeg `scene` score above which a change counts (not the brief's value).
pub(crate) const SCENE_THRESHOLD: f64 = 0.4;
/// Two frames are at least this far apart, in seconds.
pub(crate) const MIN_GAP_SECS: f64 = 10.0;
/// A record keeps at most this many frames.
pub(crate) const MAX_FRAMES: usize = 120;
/// Width of a kept picture, in pixels.
const WIDTH: u32 = 320;

pub(crate) const NO_VIDEO: &str = "record-no-video: this record has no video to take frames from";
const CANCELLED: &str = "record-frames-failed: cancelled";

/// What the window gets: the frames a record has and whether its video is there.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KeyFrames {
    pub has_video: bool,
    pub frames: Vec<KeyFrame>,
}

/// One extraction runs at a time: ffmpeg reads a whole video.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Every extraction, waiting or working, so that it can be called off.
static ASKED: Mutex<Vec<(u64, String, CancellationToken)>> = Mutex::new(Vec::new());

fn asks() -> MutexGuard<'static, Vec<(u64, String, CancellationToken)>> {
    ASKED.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Ask(u64);

impl Ask {
    fn new(record_id: &str, stop: &CancellationToken) -> Ask {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        asks().push((number, record_id.to_string(), stop.clone()));
        Ask(number)
    }
}

impl Drop for Ask {
    fn drop(&mut self) {
        asks().retain(|(number, ..)| *number != self.0);
    }
}

/// The record was left or the work is not wanted: its extraction stops.
pub(crate) fn cancel(record_id: &str) {
    for (_, id, stop) in asks().iter() {
        if id == record_id {
            stop.cancel();
        }
    }
}

/// The times (seconds) to take frames at, from the scene changes ffmpeg found:
/// none closer than [`MIN_GAP_SECS`], at most [`MAX_FRAMES`], spread over the
/// whole video when there are more.
pub(crate) fn plan(mut cuts: Vec<f64>) -> Vec<f64> {
    cuts.retain(|t| t.is_finite() && *t >= 0.0);
    cuts.sort_by(f64::total_cmp);
    let spaced = enforce_min_gap(cuts, MIN_GAP_SECS);
    if spaced.len() > MAX_FRAMES {
        uniformly_sample(&spaced, MAX_FRAMES)
    } else {
        spaced
    }
}

/// The file name of the frame at `seconds`: its time in milliseconds.
pub(crate) fn frame_name(seconds: f64) -> String {
    format!("{:09}.jpg", (seconds * 1000.0).round() as u64)
}

/// Makes the key frames of a record's video and keeps them, in place of the
/// ones before. The video is only read. [`cancel`] or `shutdown` ends the work
/// and kills ffmpeg; nothing is kept then.
pub(crate) async fn extract(
    records: Arc<Records>,
    record_id: &str,
    results: Option<&str>,
    ffmpeg: &Path,
    shutdown: &CancellationToken,
) -> Result<Vec<KeyFrame>, String> {
    let stop = shutdown.child_token();
    let _ask = Ask::new(record_id, &stop);
    let _one = tokio::select! {
        biased;
        () = stop.cancelled() => return Err(CANCELLED.to_string()),
        one = ONE_AT_A_TIME.lock() => one,
    };
    let id = record_id.to_string();
    let results = results.map(str::to_string);
    let video = crate::with_records(records.clone(), move |store| {
        store.frames_source(&id, results.as_deref())
    })
        .await?
        .ok_or_else(|| NO_VIDEO.to_string())?;

    let run = scene_cuts(ffmpeg, &video, SCENE_THRESHOLD, &stop)
        .await
        .map_err(failed)?;
    if !run.ok {
        return Err(format!("record-frames-failed: ffmpeg stopped: {}", run.stderr_tail));
    }
    let times = plan(run.cuts);

    // Removed on drop; the start-up cleanup takes what a crash leaves.
    let dir = tempfile::Builder::new()
        .prefix("v2t-subs-")
        .tempdir()
        .map_err(|e| format!("record-frames-failed: {e}"))?;
    for seconds in &times {
        one_frame(ffmpeg, &video, *seconds, &dir.path().join(frame_name(*seconds)), &stop)
            .await
            .map_err(failed)?;
    }
    if stop.is_cancelled() {
        return Err(CANCELLED.to_string());
    }
    let id = record_id.to_string();
    let made = dir.path().to_path_buf();
    crate::with_records(records, move |store| {
        store.attach_frames(&id, &made)?;
        store.key_frames(&id)
    })
    .await
}

fn failed(error: String) -> String {
    if error == JOB_CANCELLED_MSG {
        CANCELLED.to_string()
    } else {
        format!("record-frames-failed: {error}")
    }
}

async fn one_frame(
    ffmpeg: &Path,
    video: &Path,
    seconds: f64,
    dest: &Path,
    stop: &CancellationToken,
) -> Result<(), String> {
    let at = format!("{seconds:.3}");
    let vf = format!("scale={WIDTH}:-2");
    let output = run_frame_command(
        Command::new(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-ss", &at, "-i"])
            .arg(video)
            .args(["-frames:v", "1", "-an", "-vf", &vf, "-q:v", "4"])
            .arg(dest),
        stop,
        "ffmpeg key frame",
    )
    .await?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffmpeg exited {}: {}", output.status, stderr.trim()));
    }
    // A time past the last picture leaves no file: that frame is simply not
    // made, the ones found are kept.
    Ok(())
}

#[cfg(test)]
#[path = "record_frames_tests.rs"]
mod tests;
