//! Card 152: a copy the window can play, and "Locate file…". The media is made
//! by ffmpeg on the spot; without ffmpeg and ffprobe on PATH the tests that
//! need them are skipped with a line saying so.

use super::*;
use crate::record_audio::tests::tool;
use crate::record_media::{self, MediaAccess};
use crate::record_store::{media_facts, MadeBy, NewRecord, SourceKindOfRecord, VoicesFrom};
use crate::transcript_cleanup::{RecordCue, RecordCues};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

struct Env {
    dir: tempfile::TempDir,
    records: Arc<Records>,
}

struct Tools {
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
}

fn tools() -> Option<Tools> {
    Some(Tools {
        ffmpeg: tool("ffmpeg")?,
        ffprobe: tool("ffprobe")?,
    })
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let records = Arc::new(Records::open(
            &dir.path().join("data"),
            &dir.path().join("local"),
        ));
        fs::create_dir(dir.path().join("Мои записи")).unwrap();
        Env { dir, records }
    }

    fn store(&self) -> &RecordStore {
        self.records.store().unwrap()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join("Мои записи").join(name)
    }

    /// A file of ffmpeg's test sources, `seconds` long.
    fn made(&self, tools: &Tools, name: &str, seconds: u32, picture: Option<&str>, sound: &str) -> PathBuf {
        let path = self.path(name);
        let mut cmd = Command::new(&tools.ffmpeg);
        cmd.args(["-v", "error", "-y"]);
        if picture.is_some() {
            cmd.args(["-f", "lavfi", "-i", &format!("testsrc=size=160x120:rate=10:duration={seconds}")]);
        }
        cmd.args(["-f", "lavfi", "-i", &format!("sine=frequency=440:duration={seconds}")]);
        if let Some(codec) = picture {
            cmd.args(["-c:v", codec, "-pix_fmt", "yuv420p"]);
        }
        cmd.args(["-c:a", sound, "-threads", "4"]).arg(&path);
        assert!(cmd.status().unwrap().success(), "ffmpeg made no {name}");
        path
    }

    fn record(&self, media: Option<PathBuf>, duration_ms: Option<u64>) -> String {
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
                kept_video: None,
                txt,
                language: None,
                made_by: MadeBy::Local,
                voices_from: VoicesFrom::Source,
                duration_ms,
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

    fn open(&self, id: &str, sound_only: bool) -> Result<MediaAccess, String> {
        record_media::open(self.store(), id, sound_only, &|_| Ok(()))
    }

    async fn copy(&self, tools: &Tools, id: &str, sound_only: bool) -> Result<Made, String> {
        let stop = CancellationToken::new();
        make_copy(self.records.clone(), id, sound_only, &tools.ffmpeg, &tools.ffprobe, &stop).await
    }

    /// A program in place of ffmpeg: `body` for `cmd` on Windows, else for `sh`.
    fn fake(&self, name: &str, windows: &str, unix: &str) -> PathBuf {
        let folder = self.dir.path().join(name);
        fs::create_dir(&folder).unwrap();
        if cfg!(windows) {
            let path = folder.join("ffmpeg.cmd");
            fs::write(&path, format!("@echo off\r\n{windows}\r\n")).unwrap();
            path
        } else {
            let path = folder.join("ffmpeg.sh");
            fs::write(&path, format!("#!/bin/sh\ncd \"$(dirname \"$0\")\"\n{unix}\n")).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            }
            path
        }
    }

    /// An "ffmpeg" that works for seven seconds and says when it starts and ends.
    fn slow(&self) -> PathBuf {
        self.fake(
            "slow",
            "echo x> \"%~dp0started\"\r\nping -n 8 127.0.0.1 >nul\r\necho x> \"%~dp0survived\"",
            ": > started\nsleep 7\n: > survived",
        )
    }

    /// Starts a copy with the slow program and waits until that one runs.
    async fn start_slow(
        &self,
        tools: &Tools,
        id: &str,
        stop: &CancellationToken,
    ) -> (tokio::task::JoinHandle<Result<Made, String>>, PathBuf) {
        let slow = self.slow();
        let started = slow.with_file_name("started");
        let (records, ffprobe, id, stop) = (
            self.records.clone(),
            tools.ffprobe.clone(),
            id.to_string(),
            stop.clone(),
        );
        let program = slow.clone();
        let copy = tokio::spawn(async move {
            make_copy(records, &id, false, &program, &ffprobe, &stop).await
        });
        for _ in 0..1_200 {
            if started.exists() {
                return (copy, slow.with_file_name("survived"));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the slow program did not start");
    }

    async fn locate(&self, tools: &Tools, id: &str, picked: &Path) -> Result<(), String> {
        locate_original(self.records.clone(), id, picked, Some(&tools.ffprobe)).await
    }
}

fn file_name(access: &MediaAccess) -> String {
    let name = Path::new(&access.path).file_name().unwrap();
    name.to_string_lossy().into_owned()
}

/// The codec of each stream.
fn codecs(tools: &Tools, file: &str) -> Vec<String> {
    let out = Command::new(&tools.ffprobe)
        .args(["-v", "error", "-show_entries", "stream=codec_name", "-of", "csv=p=0"])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|line| line.trim().to_string())
        .collect()
}

#[tokio::test]
async fn an_avi_gets_an_mp4_copy_and_stays_as_it_was() {
    let Some(tools) = tools() else { return };
    let env = Env::new();
    let avi = env.made(&tools, "созвон.avi", 3, Some("libx264"), "libmp3lame");
    let before = fs::read(&avi).unwrap();
    let id = env.record(Some(avi.clone()), Some(3_000));
    assert_eq!(env.open(&id, false).unwrap().from, "original");

    let made = env.copy(&tools, &id, false).await.expect("a copy");

    assert!(!made.sound_only);
    let access = env.open(&id, false).unwrap();
    assert_eq!((access.kind, access.from), ("video", "playback"));
    assert_eq!(file_name(&access), "playback.mp4");
    assert_eq!(codecs(&tools, &access.path), ["h264", "mp3"]);
    assert_eq!(fs::read(&avi).unwrap(), before, "the original is not touched");

    // Counted in the size of the record, and gone with its audio.
    let bytes = fs::metadata(&access.path).unwrap().len();
    assert_eq!(made.saved_bytes, Some(bytes));
    assert_eq!(env.store().read(&id).unwrap().audio_bytes, Some(bytes));
    env.store().delete_audio(&id).unwrap();
    assert!(!Path::new(&access.path).exists());
    assert_eq!(env.open(&id, false).unwrap().from, "original");
}

#[tokio::test]
async fn a_picture_the_window_cannot_decode_leaves_the_sound() {
    let Some(tools) = tools() else { return };
    let env = Env::new();
    // MPEG-4 Part 2, as old AVI files hold: copying it would not help.
    let avi = env.made(&tools, "old.avi", 3, Some("mpeg4"), "pcm_s16le");
    let id = env.record(Some(avi), None);

    let made = env.copy(&tools, &id, false).await.expect("a copy");

    assert!(made.sound_only);
    let access = env.open(&id, made.sound_only).unwrap();
    assert_eq!((access.kind, access.from), ("audio", "playback"));
    assert_eq!(codecs(&tools, &access.path), ["aac"]);
}

#[tokio::test]
async fn a_copy_whose_picture_does_not_play_gives_way_to_its_sound() {
    let Some(tools) = tools() else { return };
    let env = Env::new();
    let avi = env.made(&tools, "a.avi", 3, Some("libx264"), "pcm_s16le");
    let id = env.record(Some(avi), None);
    env.copy(&tools, &id, false).await.unwrap();
    let picture = env.open(&id, false).unwrap();
    assert_eq!(codecs(&tools, &picture.path), ["h264", "aac"]);

    let made = env.copy(&tools, &id, true).await.unwrap();

    assert!(made.sound_only);
    assert!(!Path::new(&picture.path).exists(), "one copy at a time");
    let access = env.open(&id, true).unwrap();
    assert_eq!(file_name(&access), "playback.m4a");
    assert_eq!(made.saved_bytes, Some(fs::metadata(&access.path).unwrap().len()));
}

#[tokio::test]
async fn the_saved_audio_is_the_sound_and_nothing_is_made() {
    let Some(tools) = tools() else { return };
    let env = Env::new();
    let avi = env.made(&tools, "old.avi", 3, Some("mpeg4"), "pcm_s16le");
    let id = env.record(Some(avi), None);
    let kept = env.path("made.m4a");
    fs::write(&kept, b"sound").unwrap();
    env.store().attach_audio(&id, &kept).unwrap();

    let made = env.copy(&tools, &id, false).await.unwrap();

    assert!(made.sound_only);
    assert_eq!(made.saved_bytes, Some(5));
    assert_eq!(env.open(&id, true).unwrap().from, "copy");
}

/// Card 151 QA: the window seeks in a VBR MP3 by estimate. In an MP4 container
/// the same sound has a table of its samples.
#[tokio::test]
async fn an_mp3_without_saved_audio_asks_for_a_copy_and_gets_one() {
    let Some(tools) = tools() else { return };
    for (name, codec, held) in [("голос.mp3", "libmp3lame", "mp3"), ("voice.aac", "aac", "aac")] {
        let env = Env::new();
        let original = env.made(&tools, name, 3, None, codec);
        let id = env.record(Some(original), None);
        assert!(env.open(&id, false).unwrap().wants_copy, "{name}");

        env.copy(&tools, &id, false).await.expect("a copy");

        let access = env.open(&id, false).unwrap();
        assert!(!access.wants_copy);
        assert_eq!((access.kind, access.from), ("audio", "playback"));
        assert_eq!(file_name(&access), "playback.m4a");
        // Copied, not encoded again.
        assert_eq!(codecs(&tools, &access.path), [held]);
    }
}

/// The window asks again when it is left and reopened while a copy is made.
#[tokio::test]
async fn two_asks_at_once_make_one_copy() {
    let Some(tools) = tools() else { return };
    let env = Env::new();
    let original = env.made(&tools, "voice.mp3", 3, None, "libmp3lame");
    let id = env.record(Some(original), None);

    let (first, second) = tokio::join!(env.copy(&tools, &id, false), env.copy(&tools, &id, false));

    assert_eq!(first.unwrap(), second.unwrap());
    let copy = env.open(&id, false).unwrap();
    let kept: Vec<_> = fs::read_dir(Path::new(&copy.path).parent().unwrap())
        .unwrap()
        .collect();
    assert_eq!(kept.len(), 1);
}

/// Closing the app: the token of its shutdown kills the program, and the exit
/// waits until it is dead.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_the_app_kills_the_copy() {
    let Some(tools) = tools() else { return };
    let env = Env::new();
    let avi = env.made(&tools, "a.avi", 3, Some("libx264"), "libmp3lame");
    let id = env.record(Some(avi), None);
    let shutdown = CancellationToken::new();
    let (copy, survived) = env.start_slow(&tools, &id, &shutdown).await;

    shutdown.cancel();
    tokio::task::block_in_place(|| wait_idle(Duration::from_secs(30)));

    assert!(!asked(&id), "the exit does not outrun the kill");
    let error = copy.await.unwrap().expect_err("cancelled");
    assert!(error.starts_with("record-copy-failed: cancelled"), "{error}");
    tokio::time::sleep(Duration::from_secs(9)).await;
    assert!(!survived.exists(), "the program or a child of it lived on");
    assert_eq!(env.store().read(&id).unwrap().audio_bytes, None);
}

#[tokio::test]
async fn leaving_a_record_stops_its_copy_and_lets_the_next_one_work() {
    let Some(tools) = tools() else { return };
    let env = Env::new();
    let left = env.record(Some(env.made(&tools, "a.avi", 3, Some("libx264"), "libmp3lame")), None);
    let next = env.record(Some(env.made(&tools, "b.mp3", 3, None, "libmp3lame")), None);
    let (copy, survived) = env.start_slow(&tools, &left, &CancellationToken::new()).await;

    cancel(&left);
    let began = std::time::Instant::now();
    env.copy(&tools, &next, false).await.expect("the next record");

    assert!(began.elapsed() < Duration::from_secs(6), "it did not wait behind");
    assert!(copy.await.unwrap().is_err());
    assert!(!survived.exists());
    assert_eq!(env.open(&left, false).unwrap().from, "original");
}

/// A run that fails is an error, never a sound-only copy that would hide the
/// picture for good.
#[tokio::test]
async fn a_failed_picture_copy_saves_nothing() {
    let Some(tools) = tools() else { return };
    let env = Env::new();
    let avi = env.made(&tools, "a.avi", 3, Some("libx264"), "libmp3lame");
    let id = env.record(Some(avi), None);
    // Fails whenever a picture is asked for; the sound alone would succeed.
    let failing = env.fake(
        "failing",
        concat!(
            ":next\r\nif \"%~1\"==\"\" goto done\r\nif \"%~1\"==\"-vn\" set sound=1\r\n",
            "set \"out=%~1\"\r\nshift\r\ngoto next\r\n:done\r\n",
            "if not defined sound exit /b 1\r\necho x> \"%out%\""
        ),
        "case \"$*\" in *-vn*) for a; do out=$a; done; echo x > \"$out\"; exit 0;; esac\nexit 1",
    );
    let stop = CancellationToken::new();
    let made = make_copy(env.records.clone(), &id, false, &failing, &tools.ffprobe, &stop).await;

    let error = made.expect_err("the run failed");
    assert!(error.starts_with("record-copy-failed"), "{error}");
    assert_eq!(env.store().read(&id).unwrap().audio_bytes, None);
    assert_eq!(env.open(&id, false).unwrap().from, "original");
    // Asked again with a working program, the picture is there.
    env.copy(&tools, &id, false).await.unwrap();
    assert_eq!(env.open(&id, false).unwrap().kind, "video");
}

#[tokio::test]
async fn audio_deleted_while_a_copy_is_made_stays_deleted() {
    let env = Env::new();
    let id = env.record(None, None);
    let epoch = env.store().audio_epoch(&id);
    env.store().delete_audio(&id).unwrap();

    let late = env.path("late.m4a");
    fs::write(&late, b"sound").unwrap();
    let error = env.store().attach_playback(&id, &late, "playback.m4a", epoch);

    assert!(error.is_err());
    assert_eq!(env.store().read(&id).unwrap().audio_bytes, None);
}

#[test]
fn audio_deleted_of_one_record_does_not_refuse_the_copy_of_another() {
    let env = Env::new();
    let (made_for, other) = (env.record(None, None), env.record(None, None));
    let epoch = env.store().audio_epoch(&made_for);
    env.store().delete_audio(&other).unwrap();

    let copy = env.path("copy.m4a");
    fs::write(&copy, b"sound").unwrap();
    env.store()
        .attach_playback(&made_for, &copy, "playback.m4a", epoch)
        .expect("nothing of this record was deleted");
}

#[tokio::test]
async fn a_file_of_another_size_is_refused_by_locate() {
    let Some(tools) = tools() else { return };
    let env = Env::new();
    let original = env.made(&tools, "talk.wav", 3, None, "pcm_s16le");
    let id = env.record(Some(original.clone()), Some(3_000));
    fs::remove_file(&original).unwrap();
    let longer = env.made(&tools, "other.wav", 4, None, "pcm_s16le");

    let error = env.locate(&tools, &id, &longer).await.expect_err("another file");

    assert!(error.starts_with("record-different-file: This is a different file"), "{error}");
    assert!(env.open(&id, false).is_err());
}

#[tokio::test]
async fn a_file_of_the_same_size_and_another_length_is_refused_by_locate() {
    let Some(tools) = tools() else { return };
    let env = Env::new();
    let original = env.made(&tools, "talk.wav", 3, None, "pcm_s16le");
    let size = fs::metadata(&original).unwrap().len();
    // The record says 9 s; a file of this size is 3 s long.
    let id = env.record(Some(original.clone()), Some(9_000));
    let moved = env.path("moved.wav");
    fs::rename(&original, &moved).unwrap();
    assert_eq!(fs::metadata(&moved).unwrap().len(), size);

    let error = env.locate(&tools, &id, &moved).await.expect_err("another file");

    assert!(error.starts_with("record-different-file"), "{error}");
}

#[tokio::test]
async fn a_moved_original_is_found_again_and_played() {
    let Some(tools) = tools() else { return };
    let env = Env::new();
    let original = env.made(&tools, "talk.mp4", 3, Some("libx264"), "aac");
    let id = env.record(Some(original.clone()), Some(3_000));
    let moved = env.path("перенесено.mp4");
    fs::rename(&original, &moved).unwrap();
    let error = env.open(&id, false).expect_err("moved");
    assert!(error.starts_with("record-original-missing"), "{error}");

    env.locate(&tools, &id, &moved).await.expect("the same file");

    let access = env.open(&id, false).unwrap();
    assert_eq!((access.from, access.original_missing), ("original", false));
    assert_eq!(file_name(&access), "перенесено.mp4");
}

/// The saved audio plays, and the window still learns that the video is gone.
#[test]
fn a_moved_original_is_told_beside_the_saved_audio() {
    let env = Env::new();
    let video = env.path("gone.mp4");
    fs::write(&video, b"video").unwrap();
    let id = env.record(Some(video.clone()), None);
    let kept = env.path("made.m4a");
    fs::write(&kept, b"sound").unwrap();
    env.store().attach_audio(&id, &kept).unwrap();
    assert!(!env.open(&id, false).unwrap().original_missing);

    fs::remove_file(video).unwrap();

    let access = env.open(&id, false).unwrap();
    assert_eq!((access.from, access.original_missing), ("copy", true));
}

/// A variable bit rate MP3 without a header of its length: the container only
/// guesses how long it is, and the right file must still be taken.
#[tokio::test]
async fn a_file_whose_header_guesses_its_length_is_measured() {
    let Some(tools) = tools() else { return };
    let env = Env::new();
    let original = env.path("vbr.mp3");
    let status = Command::new(&tools.ffmpeg)
        .args(["-v", "error", "-y"])
        .args(["-f", "lavfi", "-i", "anullsrc=r=44100:cl=mono:d=40"])
        .args(["-f", "lavfi", "-i", "anoisesrc=r=44100:d=20"])
        .args(["-filter_complex", "[1:a][0:a]concat=n=2:v=0:a=1"])
        .args(["-c:a", "libmp3lame", "-q:a", "2", "-write_xing", "0", "-threads", "4"])
        .arg(&original)
        .status()
        .unwrap();
    assert!(status.success());
    let guessed = probe_format(&tools.ffprobe, &original).await.unwrap();
    assert!(guessed.abs_diff(60_000) > 2_000, "no guess to correct: {guessed}");
    let id = env.record(Some(original.clone()), Some(60_000));
    let moved = env.path("moved.mp3");
    fs::rename(&original, &moved).unwrap();

    env.locate(&tools, &id, &moved).await.expect("the same file");
}

#[tokio::test]
async fn locate_takes_only_a_media_file_of_this_computer() {
    let env = Env::new();
    let video = env.path("a.mp4");
    fs::write(&video, b"video").unwrap();
    let id = env.record(Some(video.clone()), None);
    fs::remove_file(&video).unwrap();
    let text = env.path("a.txt");
    fs::write(&text, b"video").unwrap();

    let error = locate_original(env.records.clone(), &id, &text, None).await;
    assert!(error.unwrap_err().starts_with("record-not-media"));

    // A record without an original of its own has nothing to compare with.
    let bare = env.record(None, None);
    fs::write(&video, b"video").unwrap();
    let error = locate_original(env.records.clone(), &bare, &video, None).await;
    assert!(error.unwrap_err().starts_with("record-no-original"));
    assert_eq!(media_facts(&video).unwrap().1, 5);
}

/// The commands take a record and a choice, never a path.
#[test]
fn the_commands_take_no_path_from_the_window() {
    let lib = include_str!("lib.rs");
    for (command, expected) in [
        ("async fn make_playback_copy(", &["app", "records", "record_id", "sound_only"][..]),
        ("async fn locate_record_media(", &["app", "records", "record_id"][..]),
    ] {
        let from = lib.find(command).expect(command);
        let signature = &lib[from..from + lib[from..].find(") ->").expect("its result")];
        let asked: Vec<&str> = signature
            .lines()
            .skip(1)
            .filter_map(|line| line.trim().split_once(':').map(|(name, _)| name))
            .collect();
        assert_eq!(asked, expected, "{command}");
    }
    assert!(lib.contains("fn cancel_playback_copy(record_id: String)"));
    let exit = &lib[lib.find("RunEvent::ExitRequested").expect("the exit")..];
    let token = exit.find("state::<CancellationToken>().cancel()").unwrap();
    let wait = exit.find("record_playback::wait_idle(").expect("the wait");
    assert!(token < wait, "cancel first, then wait");
}

/// Card 153: a video whose clock does not start at zero (OBS, TS). The window's
/// player counts from the file's clock, the phrases from the first sample.
#[tokio::test]
async fn the_start_of_the_sound_is_read_from_the_file_that_is_played() {
    let Some(tools) = tools() else { return };
    let env = Env::new();
    let plain = env.made(&tools, "plain.mkv", 2, Some("libx264"), "aac");
    let shifted = env.path("shifted.mkv");
    let status = Command::new(&tools.ffmpeg)
        .args(["-v", "error", "-y", "-i"])
        .arg(&plain)
        .args(["-c", "copy", "-output_ts_offset", "10"])
        .arg(&shifted)
        .status()
        .unwrap();
    assert!(status.success());

    let at = sound_start_ms(&tools.ffprobe, &shifted).await;
    assert!((9_900..=10_100).contains(&at), "{at}");
    // The encoder's lead-in before zero is not a shift of the clock.
    assert!(sound_start_ms(&tools.ffprobe, &plain).await < 100);
    assert_eq!(sound_start_ms(&tools.ffprobe, &env.path("absent.mkv")).await, 0);
}

/// Card 153 review: the player waits for this one, so a probe that hangs (a
/// sleeping disk) is given up on in seconds.
#[tokio::test]
async fn a_probe_of_the_sound_start_that_hangs_is_given_up_on_soon() {
    let env = Env::new();
    let hangs = env.fake("hangs", "ping -n 40 127.0.0.1 >nul\r\necho 10.0", "sleep 39\necho 10.0");
    let asked = Instant::now();
    assert_eq!(sound_start_ms(&hangs, &env.path("any.mkv")).await, 0);
    assert!(asked.elapsed() < Duration::from_secs(15), "{:?}", asked.elapsed());
}
