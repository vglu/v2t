//! Card 152, design §7: a copy of a record's media the window can play, and
//! "Locate file…" for an original that was moved. The window names a record and
//! nothing else; the files worked on are checked as the player's are.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::api_folders::{is_network, plain_path};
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

/// One copy is made at a time: a second ask waits and finds it made.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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
/// (the saved audio, when there is one, needs no work). `sound_only`: the
/// picture of an earlier copy did not play. The original is only read.
pub(crate) async fn make_copy(
    records: Arc<Records>,
    record_id: &str,
    sound_only: bool,
    ffmpeg: &Path,
    ffprobe: &Path,
) -> Result<Made, String> {
    let _one = ONE_AT_A_TIME.lock().await;
    let id = record_id.to_string();
    let (files, epoch) = blocking(records.clone(), move |store| {
        Ok((store.media_files(&id)?, store.audio_epoch()))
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
    let Some(source) = usable_original(&files).or_else(|| usable_kept_video(&files)) else {
        return if saved_audio {
            made(true).await
        } else {
            Err("record-no-media: there is no file to make a copy from".to_string())
        };
    };
    let streams = probe_streams(ffprobe, &source).await?;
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
    let mut attempts = Vec::new();
    for with_picture in [true, false] {
        if with_picture && picture.is_none() {
            continue;
        }
        // Sound alone is already there: nothing to make.
        if !with_picture && saved_audio {
            break;
        }
        if copied {
            attempts.push((with_picture, true));
        }
        attempts.push((with_picture, false));
    }
    let mut last_error = None;
    for (with_picture, copy_sound) in attempts {
        let name = if with_picture {
            "playback.mp4"
        } else {
            "playback.m4a"
        };
        let out = dir.path().join(name);
        let hevc = picture.as_deref() == Some("hevc");
        let args = copy_args(&source, &out, with_picture, copy_sound, hevc);
        match run(ffmpeg, &args, COPY_TIMEOUT).await {
            Ok(_) => {
                let id = record_id.to_string();
                blocking(records.clone(), move |store| {
                    store.attach_playback(&id, &out, name, epoch)
                })
                .await?;
                return made(!with_picture).await;
            }
            Err(e) => last_error = Some(e),
        }
    }
    match last_error {
        Some(e) if !saved_audio => Err(format!("record-copy-failed: {e}")),
        _ => made(true).await,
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

async fn run(program: &Path, args: &[String], timeout: Duration) -> Result<Vec<u8>, String> {
    let never = CancellationToken::new();
    let out = crate::pipeline::run_cmd(program, args, timeout, &never).await?;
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
async fn probe(ffprobe: &Path, source: &Path, ask: &[&str]) -> Result<Vec<u8>, String> {
    let args: Vec<String> = ["-v", "error", "-protocol_whitelist", "file"]
        .iter()
        .chain(ask)
        .map(|s| s.to_string())
        .chain([source.to_string_lossy().into_owned()])
        .collect();
    run(ffprobe, &args, PROBE_TIMEOUT).await
}

struct Streams {
    picture: Option<String>,
    sound: Option<String>,
}

async fn probe_streams(ffprobe: &Path, source: &Path) -> Result<Streams, String> {
    let entries = "stream=codec_type,codec_name:stream_disposition=attached_pic";
    let out = probe(ffprobe, source, &["-show_entries", entries, "-of", "json"])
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
    let out = probe(ffprobe, source, &ask).await.ok()?;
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
    let out = probe(ffprobe, source, &ask).await.ok()?;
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
