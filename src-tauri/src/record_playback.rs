//! Card 152, design §7: a copy of a record's media the window can play, and
//! "Locate file…" for an original that was moved. The window names a record and
//! nothing else; the files worked on are checked as the player's are.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use tokio::io::AsyncReadExt;
use tokio_util::sync::CancellationToken;

use crate::api_folders::{is_network, plain_path};
use crate::process_kill::{SpawnError, StreamingProcessTree};
use crate::record_media::{checked, own_file, usable_kept_video, usable_original};
use crate::record_store::{self, RecordStore, Records, StoreError};

pub(crate) const NO_ORIGINAL: &str = "record-no-original: this record has no file to look for";
const DIFFERENT: &str = "record-different-file: This is a different file";

/// Picture codecs the window decodes inside an MP4. Others (MPEG-4 Part 2, WMV,
/// MPEG-2) would not play however they were wrapped, and the picture is never
/// encoded again: such a file is heard only.
const PICTURES: &[&str] = &["h264", "hevc", "av1", "vp9"];
/// Sound that is copied into an MP4 as it is; the rest is encoded to AAC.
const SOUNDS: &[&str] = &["aac", "mp3"];

/// A file found again may differ in length from the stored value by this much.
const LENGTH_TOLERANCE_MS: u64 = 1_000;

const PROBE_TIMEOUT: Duration = Duration::from_secs(120);
const COPY_TIMEOUT: Duration = Duration::from_secs(900);
/// The player waits for this probe before it shows.
const START_TIMEOUT: Duration = Duration::from_secs(5);

/// One copy is made at a time: a second ask waits and finds it made.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const CANCELLED: &str = "record-copy-failed: cancelled";

/// Every ask for a copy, waiting or working, so that it can be called off.
static ASKED: Mutex<Vec<(u64, String, CancellationToken)>> = Mutex::new(Vec::new());

fn asks() -> MutexGuard<'static, Vec<(u64, String, CancellationToken)>> {
    ASKED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One ask in [`ASKED`], until it is dropped.
struct Ask {
    number: u64,
    stop: CancellationToken,
}

impl Ask {
    fn new(record_id: &str, shutdown: &CancellationToken) -> Ask {
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let stop = shutdown.child_token();
        asks().push((number, record_id.to_string(), stop.clone()));
        Ask { number, stop }
    }
}

impl Drop for Ask {
    fn drop(&mut self) {
        asks().retain(|(number, ..)| *number != self.number);
    }
}

/// The record was left: its copy, waiting or working, is not wanted any more.
pub(crate) fn cancel(record_id: &str) {
    for (_, id, stop) in asks().iter() {
        if id == record_id {
            stop.cancel();
        }
    }
}

/// Blocks until no copy is waiting or working. The exit of the app calls it
/// after cancelling, so that it does not leave before ffmpeg is dead.
pub(crate) fn wait_idle(limit: Duration) {
    let from = Instant::now();
    while !asks().is_empty() && from.elapsed() < limit {
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(test)]
fn asked(record_id: &str) -> bool {
    asks().iter().any(|(_, id, _)| id == record_id)
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Made {
    /// What there is to play now has no picture.
    pub sound_only: bool,
    /// What the record keeps to be heard, in all.
    pub saved_bytes: Option<u64>,
}

/// Makes what the window can play of a record's media: the streams copied into
/// an MP4, else the picture copied and the sound encoded, else the sound alone
/// (the saved audio, when there is one, needs no work). The sound alone is
/// kept only for a picture that cannot play: a run that fails saves nothing.
/// `sound_only`: the picture of an earlier copy did not play. The original is
/// only read. `shutdown` or [`cancel`] ends the work and kills ffmpeg.
pub(crate) async fn make_copy(
    records: Arc<Records>,
    record_id: &str,
    sound_only: bool,
    results: Option<&str>,
    ffmpeg: &Path,
    ffprobe: &Path,
    shutdown: &CancellationToken,
) -> Result<Made, String> {
    // Declared first, so it is gone only after the process and its files.
    let ask = Ask::new(record_id, shutdown);
    let _one = tokio::select! {
        () = ask.stop.cancelled() => return Err(CANCELLED.to_string()),
        one = ONE_AT_A_TIME.lock() => one,
    };
    let id = record_id.to_string();
    let (files, epoch) = blocking(records.clone(), move |store| {
        Ok((store.media_files(&id)?, store.audio_epoch(&id)))
    })
    .await?;
    let made = |sound_only: bool| {
        let id = record_id.to_string();
        let records = records.clone();
        async move {
            let saved_bytes = blocking(records, move |store| store.saved_bytes(&id)).await?;
            Ok(Made {
                sound_only,
                saved_bytes,
            })
        }
    };

    if let Some(copy) = own_file(&files.playback) {
        let picture = copy.extension().is_some_and(|e| e == "mp4");
        if !(picture && sound_only) {
            return made(!picture).await;
        }
    }
    let saved_audio = own_file(&files.audio).is_some();
    let Some(source) = usable_original(&files).or_else(|| usable_kept_video(&files, results)) else {
        return if saved_audio {
            made(true).await
        } else {
            Err("record-no-media: there is no file to make a copy from".to_string())
        };
    };
    let streams = probe_streams(ffprobe, &source, &ask.stop).await?;
    let Some(sound) = streams.sound else {
        return Err("record-copy-failed: the file has no sound".to_string());
    };

    // Removed on drop; the start-up cleanup takes what a crash leaves.
    let dir = tempfile::Builder::new()
        .prefix("v2t-subs-")
        .tempdir()
        .map_err(|e| format!("record-copy-failed: {e}"))?;
    let picture = streams
        .picture
        .filter(|codec| !sound_only && PICTURES.contains(&codec.as_str()));
    let copied = SOUNDS.contains(&sound.as_str());
    // Sound alone is already there: nothing to make.
    if picture.is_none() && saved_audio {
        return made(true).await;
    }
    let with_picture = picture.is_some();
    let (name, hevc) = if with_picture {
        ("playback.mp4", picture.as_deref() == Some("hevc"))
    } else {
        ("playback.m4a", false)
    };
    let out = dir.path().join(name);
    let mut last_error = String::new();
    // The sound as it is first, when an MP4 takes it; then encoded.
    let ways: &[bool] = if copied { &[true, false] } else { &[false] };
    for &copy_sound in ways {
        let args = copy_args(&source, &out, with_picture, copy_sound, hevc);
        match encode(ffmpeg, &args, COPY_TIMEOUT, &ask.stop).await {
            Ok(()) => {
                let id = record_id.to_string();
                blocking(records.clone(), move |store| {
                    store.attach_playback(&id, &out, name, epoch)
                })
                .await?;
                return made(!with_picture).await;
            }
            Err(Run::Stopped(why)) => return Err(why),
            Err(Run::Failed(why)) => last_error = why,
        }
    }
    Err(format!("record-copy-failed: {last_error}"))
}

enum Run {
    /// Cancelled or out of time: another way would not help.
    Stopped(String),
    Failed(String),
}

/// Runs ffmpeg with all its children held, and returns only when it is dead.
async fn encode(
    ffmpeg: &Path,
    args: &[String],
    timeout: Duration,
    stop: &CancellationToken,
) -> Result<(), Run> {
    let mut command = tokio::process::Command::new(ffmpeg);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if stop.is_cancelled() {
        return Err(Run::Stopped(CANCELLED.to_string()));
    }
    let (mut child, tree) = StreamingProcessTree::spawn(&mut command).map_err(|e| {
        let (SpawnError::Start(e) | SpawnError::Contain(e)) = e;
        Run::Failed(format!("ffmpeg did not start: {e}"))
    })?;
    let mut pipe = child.stderr.take();
    let mut said = Vec::new();
    let ended = {
        let run = async {
            if let Some(pipe) = pipe.as_mut() {
                let _ = pipe.read_to_end(&mut said).await;
            }
            child.wait().await
        };
        tokio::select! {
            status = run => Ok(status),
            () = stop.cancelled() => Err(CANCELLED.to_string()),
            () = tokio::time::sleep(timeout) => {
                Err(format!("record-copy-failed: not ready after {} s", timeout.as_secs()))
            }
        }
    };
    match ended {
        Err(why) => {
            tree.kill();
            let _ = child.wait().await;
            Err(Run::Stopped(why))
        }
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(Ok(status)) => Err(Run::Failed(format!(
            "exit {}: {}",
            status.code().unwrap_or(-1),
            crate::pipeline::tail_stderr(&said)
        ))),
        Ok(Err(e)) => Err(Run::Failed(e.to_string())),
    }
}

fn copy_args(
    source: &Path,
    out: &Path,
    with_picture: bool,
    copy_sound: bool,
    hevc: bool,
) -> Vec<String> {
    let mut args: Vec<&str> = vec!["-v", "error", "-y", "-protocol_whitelist", "file", "-i"];
    let source = source.to_string_lossy();
    let out = out.to_string_lossy();
    args.push(&source);
    if with_picture {
        // `V`: a picture that moves, not the cover of a song.
        args.extend(["-map", "0:V:0", "-c:v", "copy"]);
        if hevc {
            // The tag Apple's player asks for.
            args.extend(["-tag:v", "hvc1"]);
        }
    } else {
        args.push("-vn");
    }
    args.extend(["-map", "0:a:0", "-c:a"]);
    if copy_sound {
        args.push("copy");
    } else {
        args.extend(["aac", "-b:a", "128k"]);
    }
    args.extend(["-sn", "-dn", "-threads", "4", "-movflags", "+faststart"]);
    // Named: `.m4a` alone would pick a muxer that does not take MP3.
    args.extend(["-f", "mp4", &out]);
    args.into_iter().map(str::to_string).collect()
}

async fn run(
    program: &Path,
    args: &[String],
    timeout: Duration,
    stop: &CancellationToken,
) -> Result<Vec<u8>, String> {
    let out = crate::pipeline::run_cmd(program, args, timeout, stop).await?;
    if !out.status.success() {
        return Err(format!(
            "exit {}: {}",
            out.status.code().unwrap_or(-1),
            crate::pipeline::tail_stderr(&out.stderr)
        ));
    }
    Ok(out.stdout)
}

/// What ffprobe says of a local file. A playlist named like a media file must
/// not send anything anywhere.
async fn probe(
    ffprobe: &Path,
    source: &Path,
    ask: &[&str],
    timeout: Duration,
    stop: &CancellationToken,
) -> Result<Vec<u8>, String> {
    let args: Vec<String> = ["-v", "error", "-protocol_whitelist", "file"]
        .iter()
        .chain(ask)
        .map(|s| s.to_string())
        .chain([source.to_string_lossy().into_owned()])
        .collect();
    run(ffprobe, &args, timeout, stop).await
}

struct Streams {
    picture: Option<String>,
    sound: Option<String>,
}

async fn probe_streams(
    ffprobe: &Path,
    source: &Path,
    stop: &CancellationToken,
) -> Result<Streams, String> {
    let entries = "stream=codec_type,codec_name:stream_disposition=attached_pic";
    let out = probe(
        ffprobe,
        source,
        &["-show_entries", entries, "-of", "json"],
        PROBE_TIMEOUT,
        stop,
    )
        .await
        .map_err(|e| format!("record-copy-failed: {e}"))?;
    let facts: Value =
        serde_json::from_slice(&out).map_err(|e| format!("record-copy-failed: {e}"))?;
    let first = |kind: &str| {
        facts["streams"]
            .as_array()?
            .iter()
            .filter(|s| s["codec_type"] == kind && s["disposition"]["attached_pic"] != 1)
            .find_map(|s| s["codec_name"].as_str())
            .map(str::to_string)
    };
    Ok(Streams {
        picture: first("video"),
        sound: first("audio"),
    })
}

/// The length the container states; for some files (variable bit rate MP3
/// without a header) only a guess from the size.
async fn probe_format(ffprobe: &Path, source: &Path) -> Option<u64> {
    let ask = ["-show_entries", "format=duration", "-of", "csv=p=0"];
    let out = probe(ffprobe, source, &ask, PROBE_TIMEOUT, &CancellationToken::new())
        .await
        .ok()?;
    milliseconds(String::from_utf8_lossy(&out).trim())
}

/// The length of the sound measured packet by packet: the whole file is read,
/// nothing is decoded.
async fn probe_packets(ffprobe: &Path, source: &Path) -> Option<u64> {
    let ask = [
        "-select_streams",
        "a:0",
        "-show_entries",
        "packet=pts_time,duration_time",
        "-of",
        "csv=p=0",
    ];
    let out = probe(ffprobe, source, &ask, PROBE_TIMEOUT, &CancellationToken::new())
        .await
        .ok()?;
    let mut first = None;
    let mut end = 0.0_f64;
    for line in String::from_utf8_lossy(&out).lines() {
        let mut fields = line.split(',').map(|f| f.trim().parse::<f64>());
        let Some(Ok(at)) = fields.next() else {
            continue;
        };
        let long = fields.next().and_then(Result::ok).unwrap_or(0.0);
        first.get_or_insert(at);
        end = end.max(at + long);
    }
    first.map(|first| ((end - first) * 1_000.0).round() as u64)
}

/// Where the sound starts on the file's own clock, which the window's player
/// counts by; phrase times count from the first sample. Not zero for a video
/// cut out of a stream (TS, some MKV), and probed on each opening, as a record
/// may play any of three files. 0 where it cannot be told.
pub(crate) async fn sound_start_ms(ffprobe: &Path, source: &Path) -> u64 {
    let ask = [
        "-select_streams",
        "a:0",
        "-show_entries",
        "stream=start_time",
        "-of",
        "csv=p=0",
    ];
    let Ok(out) = probe(ffprobe, source, &ask, START_TIMEOUT, &CancellationToken::new()).await else {
        return 0;
    };
    let said = String::from_utf8_lossy(&out);
    // A negative start (the lead-in of an encoder) rounds to 0.
    said.split([',', '\n', '\r'])
        .find_map(|field| milliseconds(field.trim()))
        .unwrap_or(0)
}

fn milliseconds(seconds: &str) -> Option<u64> {
    let seconds = seconds.parse::<f64>().ok()?;
    Some((seconds * 1_000.0).round() as u64)
}

/// Where the dialog opens: beside the old place, when that folder is there. A
/// network folder is not looked at.
pub(crate) fn start_folder(old: &Path) -> Option<PathBuf> {
    let old = plain_path(old.to_str()?).ok()?;
    if is_network(&old) {
        return None;
    }
    old.parent().filter(|f| f.is_dir()).map(Path::to_path_buf)
}

/// Points a record at the file picked for its moved original, after its size
/// (to the byte) and length (to a second) agree with what was recognised.
pub(crate) async fn locate_original(
    records: Arc<Records>,
    record_id: &str,
    picked: &Path,
    ffprobe: Option<&Path>,
) -> Result<(), String> {
    let id = record_id.to_string();
    let was = blocking(records.clone(), move |store| store.original_of(&id))
        .await?
        .ok_or_else(|| NO_ORIGINAL.to_string())?;
    // A network folder, a link, a second name or another kind of file: none of
    // these would be played.
    let file = checked(picked)
        .ok_or_else(|| "record-not-media: not a media file of this computer".to_string())?;
    let size = std::fs::metadata(&file)
        .map_err(|e| format!("record-not-media: {e}"))?
        .len();
    if size != was.size as u64 {
        return Err(DIFFERENT.to_string());
    }
    if let Some(expected) = was.duration_ms {
        let ffprobe = ffprobe.ok_or("record-copy-failed: ffprobe not found")?;
        let near = |found: Option<u64>| {
            found.is_some_and(|ms| ms.abs_diff(expected) <= LENGTH_TOLERANCE_MS)
        };
        if !near(probe_format(ffprobe, &file).await) && !near(probe_packets(ffprobe, &file).await) {
            return Err(DIFFERENT.to_string());
        }
    }
    let id = record_id.to_string();
    blocking(records, move |store| store.relocate(&id, &file)).await
}

async fn blocking<T: Send + 'static>(
    records: Arc<Records>,
    work: impl FnOnce(&RecordStore) -> Result<T, StoreError> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(move || {
        let store = records
            .store()
            .map_err(|_| format!("records-unavailable: {}", record_store::UNAVAILABLE))?;
        work(store).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("records task: {e}"))?
}

#[cfg(test)]
#[path = "record_playback_tests.rs"]
mod tests;
