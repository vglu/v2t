//! Card 166: key frames of a record's video. The video is made by ffmpeg on the
//! spot; without ffmpeg on PATH the tests that need it are skipped with a line
//! saying so.

use super::*;
use crate::record_audio::tests::tool;
use crate::record_store::{MadeBy, NewRecord, SourceKindOfRecord, VoicesFrom};
use crate::transcript_cleanup::{RecordCue, RecordCues};
use std::fs;
use std::path::PathBuf;
use std::process::Command as Std;

struct Env {
    dir: tempfile::TempDir,
    records: Arc<Records>,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let records = Arc::new(Records::open(&dir.path().join("data"), &dir.path().join("local")));
        fs::create_dir(dir.path().join("Мои записи")).unwrap();
        Env { dir, records }
    }

    fn store(&self) -> &crate::record_store::RecordStore {
        self.records.store().unwrap()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join("Мои записи").join(name)
    }

    fn folder(&self, id: &str) -> PathBuf {
        self.dir.path().join("local").join("records").join(id)
    }

    /// A black/white video whose picture flips every `period` seconds: a scene
    /// change at each multiple of it.
    fn flipping(&self, ffmpeg: &Path, name: &str, period: u32, seconds: u32) -> PathBuf {
        let path = self.path(name);
        let source = format!(
            "color=c=black:s=160x120:r=5:d={seconds},geq=lum='255*mod(floor(T/{period})\\,2)':cb=128:cr=128"
        );
        let status = Std::new(ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", &source])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-threads", "2"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success(), "ffmpeg made no {name}");
        path
    }

    fn record(&self, media: Option<PathBuf>, kept_video: Option<PathBuf>) -> String {
        let txt = self.dir.path().join(format!("{}.txt", uuid::Uuid::new_v4()));
        fs::write(&txt, "Hello.").unwrap();
        self.store()
            .create_from_job(NewRecord {
                queue_item_id: "row-1".to_string(),
                track: 1,
                title: "Meeting".to_string(),
                source_kind: SourceKindOfRecord::Local,
                source: "meeting".to_string(),
                media_path: media,
                kept_video,
                txt,
                language: None,
                made_by: MadeBy::Local,
                voices_from: VoicesFrom::Source,
                duration_ms: Some(60_000),
                engine: None,
                model: None,
                provenance_json: None,
                cues: RecordCues {
                    cues: vec![RecordCue::Speech {
                        start_ms: 0,
                        end_ms: 900,
                        text: "Hello.".to_string(),
                        speaker: None,
                    }],
                },
                words: Vec::new(),
                collapsed: Vec::new(),
                sound: None,
            })
            .unwrap()
    }

    async fn extract(&self, ffmpeg: &Path, id: &str) -> Result<Vec<KeyFrame>, String> {
        let results = self.dir.path().to_str();
        extract(self.records.clone(), id, results, ffmpeg, &CancellationToken::new()).await
    }
}

/// Width of a JPEG, from its start-of-frame marker.
fn jpeg_width(bytes: &[u8]) -> u32 {
    assert_eq!(&bytes[..2], &[0xFF, 0xD8], "not a JPEG");
    let mut at = 2;
    while at + 9 < bytes.len() {
        assert_eq!(bytes[at], 0xFF);
        let marker = bytes[at + 1];
        let length = u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]) as usize;
        if (0xC0..=0xC3).contains(&marker) {
            return u16::from_be_bytes([bytes[at + 7], bytes[at + 8]]) as u32;
        }
        at += 2 + length;
    }
    panic!("no start of frame");
}

fn gaps_ok(times: &[f64]) -> bool {
    times.windows(2).all(|w| w[1] - w[0] >= MIN_GAP_SECS)
}

#[test]
fn the_card_asks_for_a_threshold_of_04_a_gap_of_10_s_and_120_frames_of_320_px() {
    assert_eq!(SCENE_THRESHOLD, 0.4);
    assert_eq!(MIN_GAP_SECS, 10.0);
    assert_eq!(MAX_FRAMES, 120);
    assert_eq!(WIDTH, 320);
    // The brief keeps its own values.
    let brief = include_str!("brief_frames.rs");
    assert!(brief.contains("const SCENE_THRESHOLD: f64 = 0.28;"));
    assert!(brief.contains("const MIN_SCENE_GAP_SECS: f64 = 4.0;"));
}

#[test]
fn frequent_changes_are_thinned_to_one_in_ten_seconds() {
    // A change every 2 s for 100 s.
    let cuts: Vec<f64> = (1..=50).map(|i| f64::from(i) * 2.0).collect();
    let times = plan(cuts);
    assert!(gaps_ok(&times), "{times:?}");
    assert_eq!(times, vec![2.0, 12.0, 22.0, 32.0, 42.0, 52.0, 62.0, 72.0, 82.0, 92.0]);
    // Unsorted, doubled and strange input does not break the rule.
    let times = plan(vec![30.0, 5.0, 5.0, f64::NAN, -1.0, 14.0, 15.0]);
    assert_eq!(times, vec![5.0, 15.0, 30.0]);
}

#[test]
fn more_than_120_changes_leave_120_spread_over_the_whole_video() {
    // One every 11 s for 3 hours: 981 changes.
    let cuts: Vec<f64> = (1..=981).map(|i| f64::from(i) * 11.0).collect();
    let times = plan(cuts);
    assert_eq!(times.len(), 120);
    assert!(gaps_ok(&times));
    assert_eq!(times[0], 11.0);
    assert_eq!(times[119], 981.0 * 11.0);
}

#[test]
fn a_frame_is_named_by_its_time_in_milliseconds() {
    assert_eq!(frame_name(12.345), "000012345.jpg");
    assert_eq!(frame_name(0.0), "000000000.jpg");
    assert_eq!(frame_name(3600.0), "003600000.jpg");
}

#[tokio::test]
async fn a_video_with_five_scene_changes_gives_five_frames_with_their_times() {
    let Some(ffmpeg) = tool("ffmpeg") else { return };
    let env = Env::new();
    // A flip every 11 s: changes at 11, 22, 33, 44 and 55 s.
    let video = env.flipping(&ffmpeg, "созвон.mp4", 11, 66);
    let id = env.record(Some(video), None);

    let frames = env.extract(&ffmpeg, &id).await.expect("frames");

    assert_eq!(frames.len(), 5, "{frames:?}");
    for (frame, at) in frames.iter().zip([11_000u64, 22_000, 33_000, 44_000, 55_000]) {
        assert!(frame.ms.abs_diff(at) <= 250, "{} against {at}", frame.ms);
        let path = PathBuf::from(&frame.path);
        // Kept in the record's own folder, named by the time.
        assert_eq!(path.parent().unwrap(), env.folder(&id).join("frames"));
        assert_eq!(path.file_name().unwrap().to_string_lossy(), format!("{:09}.jpg", frame.ms));
        let bytes = fs::read(&path).unwrap();
        assert_eq!(jpeg_width(&bytes), 320);
    }
    // They are still there for a window that opens later (a restart).
    assert_eq!(env.store().key_frames(&id).unwrap(), frames);
    // The size of the records counts them.
    let on_disk: u64 = frames.iter().map(|f| fs::metadata(&f.path).unwrap().len()).sum();
    assert!(env.store().sizes().unwrap().bytes >= on_disk);

    // A second run replaces them, it does not pile up.
    let again = env.extract(&ffmpeg, &id).await.unwrap();
    assert_eq!(again.len(), 5);
    assert_eq!(fs::read_dir(env.folder(&id).join("frames")).unwrap().count(), 5);

    // Deleting the record deletes the frames, and names them for the allowance.
    let removed = env.store().delete_record(&id).unwrap();
    assert_eq!(removed.len(), 5);
    assert!(!env.folder(&id).exists());
    assert!(frames.iter().all(|f| !Path::new(&f.path).exists()));
}

#[tokio::test]
async fn changes_every_two_seconds_give_frames_ten_seconds_apart() {
    let Some(ffmpeg) = tool("ffmpeg") else { return };
    let env = Env::new();
    let video = env.flipping(&ffmpeg, "fast.mp4", 2, 45);
    let id = env.record(Some(video), None);

    let frames = env.extract(&ffmpeg, &id).await.expect("frames");

    let times: Vec<f64> = frames.iter().map(|f| f.ms as f64 / 1000.0).collect();
    // 22 changes in the video; 2, 12, 22, 32 and 42 s are left.
    assert_eq!(frames.len(), 5, "{times:?}");
    assert!(gaps_ok(&times), "{times:?}");
    assert!(frames.len() <= MAX_FRAMES);
}

#[tokio::test]
async fn the_kept_video_of_a_link_is_used_when_there_is_no_original() {
    let Some(ffmpeg) = tool("ffmpeg") else { return };
    let env = Env::new();
    let video = env.flipping(&ffmpeg, "link.mp4", 11, 34);
    let id = env.record(None, Some(video));
    let frames = env.extract(&ffmpeg, &id).await.expect("frames");
    assert_eq!(frames.len(), 3, "{frames:?}");
}

#[tokio::test]
async fn a_record_without_a_video_is_refused_and_leaves_no_folder() {
    let env = Env::new();
    let ffmpeg = PathBuf::from("ffmpeg-is-never-run");
    // Sound only.
    let sound = env.path("a.mp3");
    fs::write(&sound, b"sound").unwrap();
    let with_sound = env.record(Some(sound), None);
    // Nothing at all.
    let bare = env.record(None, None);
    // A video that was moved.
    let moved = env.path("moved.mp4");
    fs::write(&moved, b"video").unwrap();
    let was_there = env.record(Some(moved.clone()), None);
    fs::remove_file(&moved).unwrap();

    for id in [&with_sound, &bare, &was_there] {
        assert_eq!(env.extract(&ffmpeg, id).await.unwrap_err(), NO_VIDEO);
        assert!(!env.folder(id).join("frames").exists());
    }
    assert!(env.store().frames_source(&with_sound, None).unwrap().is_none());
    // A record that does not exist is not a record without a video.
    assert!(env.extract(&ffmpeg, "no-such-record").await.is_err());
}

#[tokio::test]
async fn a_file_ffmpeg_cannot_read_gives_an_error_and_keeps_nothing() {
    let Some(ffmpeg) = tool("ffmpeg") else { return };
    let env = Env::new();
    let broken = env.path("broken.mp4");
    fs::write(&broken, vec![0x42u8; 4096]).unwrap();
    let id = env.record(Some(broken), None);

    let error = env.extract(&ffmpeg, &id).await.unwrap_err();

    assert!(error.starts_with("record-frames-failed"), "{error}");
    assert!(!env.folder(&id).join("frames").exists());

    // No ffmpeg at all: an error as well, not a panic.
    let error = env
        .extract(Path::new("ffmpeg-that-is-not-there"), &id)
        .await
        .unwrap_err();
    assert!(error.starts_with("record-frames-failed"), "{error}");
}

#[tokio::test]
async fn a_cancelled_extraction_keeps_nothing_and_leaves_the_old_frames() {
    let Some(ffmpeg) = tool("ffmpeg") else { return };
    let env = Env::new();
    let video = env.flipping(&ffmpeg, "a.mp4", 11, 34);
    let id = env.record(Some(video), None);
    let first = env.extract(&ffmpeg, &id).await.unwrap();
    assert_eq!(first.len(), 3);

    let stop = CancellationToken::new();
    stop.cancel();
    let error = extract(env.records.clone(), &id, None, &ffmpeg, &stop).await.unwrap_err();
    assert_eq!(error, CANCELLED);
    assert_eq!(env.store().key_frames(&id).unwrap(), first);

    // The record was left while ffmpeg worked: `cancel` names the record.
    let running = {
        let records = env.records.clone();
        let (id, ffmpeg) = (id.clone(), ffmpeg.clone());
        tokio::spawn(async move {
            extract(records, &id, None, &ffmpeg, &CancellationToken::new()).await
        })
    };
    for _ in 0..200 {
        cancel(&id);
        if running.is_finished() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    // Finished either way; when it was stopped, the frames are the ones before.
    let result = running.await.unwrap();
    if let Err(e) = result {
        assert_eq!(e, CANCELLED);
        assert_eq!(env.store().key_frames(&id).unwrap(), first);
    }
}

#[test]
fn deleting_a_record_deletes_its_frames_and_the_size_counts_them() {
    let env = Env::new();
    let id = env.record(None, None);
    let other = env.record(None, None);
    let made = env.dir.path().join("made");
    fs::create_dir(&made).unwrap();
    // The files are moved in, so each record gets its own set.
    let make = || {
        for ms in [3_000u64, 25_500, 12_000] {
            fs::write(made.join(format!("{ms:09}.jpg")), vec![9u8; 2_000]).unwrap();
        }
        // A stranger in the folder is not a frame.
        fs::write(made.join("notes.txt"), b"x").unwrap();
    };
    make();
    env.store().attach_frames(&id, &made).unwrap();
    make();
    env.store().attach_frames(&other, &made).unwrap();

    let frames = env.store().key_frames(&id).unwrap();
    assert_eq!(frames.iter().map(|f| f.ms).collect::<Vec<_>>(), [3_000, 12_000, 25_500]);
    assert!(env.store().sizes().unwrap().bytes >= 12_000);

    let removed = env.store().delete_record(&id).unwrap();

    assert_eq!(removed.len(), 3);
    assert!(!env.folder(&id).exists(), "the folder of the record is gone with its frames");
    assert!(frames.iter().all(|f| !Path::new(&f.path).exists()));
    assert_eq!(env.store().key_frames(&other).unwrap().len(), 3, "another record's frames stay");
    // A deleted record gets no folder back from an extraction that ended late.
    assert!(env.store().attach_frames(&id, &made).is_err());
    assert!(!env.folder(&id).exists());
}

#[test]
fn deleting_the_audio_leaves_the_frames() {
    let env = Env::new();
    let id = env.record(None, None);
    let audio = env.dir.path().join("a.m4a");
    fs::write(&audio, b"sound").unwrap();
    env.store().attach_audio(&id, &audio).unwrap();
    let made = env.dir.path().join("made");
    fs::create_dir(&made).unwrap();
    fs::write(made.join("000001000.jpg"), b"jpeg").unwrap();
    env.store().attach_frames(&id, &made).unwrap();

    env.store().delete_all_audio().unwrap();

    assert_eq!(env.store().key_frames(&id).unwrap().len(), 1);
}

/// The commands take a record, never a path.
#[test]
fn the_commands_take_no_path_from_the_window() {
    let lib = include_str!("lib.rs");
    let from = lib.find("async fn extract_record_frames(").expect("the command");
    let signature = &lib[from..from + lib[from..].find(") ->").expect("its result")];
    let asked: Vec<&str> = signature
        .lines()
        .skip(1)
        .filter_map(|line| line.trim().split_once(':').map(|(name, _)| name))
        .collect();
    assert_eq!(asked, ["app", "records", "record_id"]);
    assert!(lib.contains("fn cancel_record_frames(record_id: String)"));
}
