//! Card 150: the audio copy of a record, on the real ffmpeg and ffprobe.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use super::*;
use crate::audio_save::SystemFfmpeg;
use crate::net_pacing::{HostGate, PacingConfig, PacingOutcome};
use crate::progress::{JobEvent, ProgressSink};
use crate::record_store::{db_path, MadeBy, NewRecord, SourceKindOfRecord, VoicesFrom};
use crate::transcript_cleanup::{RecordCue, RecordCues};
use crate::yt_dlp_args::YtDlpConfigFiles;

#[derive(Default)]
struct Journal(Mutex<Vec<String>>);

impl ProgressSink for Journal {
    fn emit(&self, event: JobEvent) {
        if let JobEvent::PipelineLog(line) = event {
            self.0.lock().unwrap().push(line.message);
        }
    }
}

struct Env {
    dir: tempfile::TempDir,
    journal: Arc<Journal>,
    records: Records,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let records = Records::open(&dir.path().join("data"), &dir.path().join("local"));
        Env {
            dir,
            journal: Arc::default(),
            records,
        }
    }
    fn sink(&self) -> SinkHandle {
        self.journal.clone()
    }
    fn lines(&self) -> String {
        self.journal.0.lock().unwrap().join("\n")
    }

    fn record(&self) -> String {
        let txt = self.dir.path().join("meeting.txt");
        fs::write(&txt, "Hello").unwrap();
        self.records
            .save_from_job(
                &self.sink(),
                "row-1",
                NewRecord {
                    queue_item_id: "row-1".into(),
                    track: 1,
                    title: "meeting".into(),
                    source_kind: SourceKindOfRecord::Local,
                    source: "meeting.mp3".into(),
                    media_path: None,
                    kept_video: None,
                    txt,
                    language: Some("en".into()),
                    made_by: MadeBy::Local,
                    voices_from: VoicesFrom::Source,
                    duration_ms: Some(2_500),
                    engine: None,
                    model: None,
                    provenance_json: None,
                    cues: RecordCues {
                        cues: vec![RecordCue::Speech {
                            start_ms: 0,
                            end_ms: 1_000,
                            text: "Hello".into(),
                            speaker: None,
                        }],
                    },
                    words: Vec::new(),
                    collapsed: Vec::new(),
                    sound: None,
                },
            )
            .expect("a record")
    }

    fn audio_file(&self, id: &str) -> PathBuf {
        self.dir
            .path()
            .join("local")
            .join("records")
            .join(id)
            .join("audio.m4a")
    }
    fn media_rows(&self) -> i64 {
        rusqlite::Connection::open(db_path(&self.dir.path().join("data")))
            .unwrap()
            .query_row("SELECT COUNT(*) FROM media", [], |row| row.get(0))
            .unwrap()
    }
}

pub(crate) fn tool(name: &str) -> Option<PathBuf> {
    let found = which::which(name).ok();
    if found.is_none() {
        // Written past the capture of the test runner: a skip must be seen.
        use std::io::Write;
        let test = std::thread::current();
        let _ = writeln!(
            std::io::stderr(),
            "SKIPPED, not run: {} (no {name} on PATH)",
            test.name().unwrap_or("a test")
        );
    }
    found
}

/// 16 kHz mono 16-bit PCM WAV of a tone, `ms` long.
pub(crate) fn write_wav(path: &Path, ms: u32) {
    let samples = 16 * ms;
    let data = samples * 2;
    let mut bytes = Vec::with_capacity(44 + data as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    for field in [16u32, 0x0001_0001, 16_000, 32_000, 0x0010_0002] {
        bytes.extend_from_slice(&field.to_le_bytes());
    }
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    for i in 0..samples {
        let value = ((i as f32 * 0.17).sin() * 9_000.0) as i16;
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    fs::write(path, bytes).unwrap();
}

/// `codec,sample rate,channels` and the duration in seconds.
pub(crate) fn probe(ffprobe: &Path, file: &Path) -> (String, f64) {
    let ask = |entries: &str| {
        let out = Command::new(ffprobe)
            .args(["-v", "error", "-show_entries", entries, "-of", "csv=p=0"])
            .arg(file)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    (
        ask("stream=codec_name,sample_rate,channels"),
        ask("format=duration").parse().unwrap(),
    )
}

#[tokio::test]
async fn the_copy_is_small_aac_as_long_as_the_wav() {
    let (Some(ffmpeg), Some(ffprobe)) = (tool("ffmpeg"), tool("ffprobe")) else {
        return;
    };
    let env = Env::new();
    let id = env.record();
    let wav = env.dir.path().join("track.wav");
    write_wav(&wav, 2_500);

    keep(
        &env.records,
        &env.sink(),
        "row-1",
        &id,
        AudioSource {
            input: &wav,
            ffmpeg: &ffmpeg,
            run: &SystemFfmpeg,
            cancel: &CancellationToken::new(),
        },
    )
    .await;

    let audio = env.audio_file(&id);
    assert!(audio.is_file(), "{}", env.lines());
    let (stream, seconds) = probe(&ffprobe, &audio);
    assert_eq!(stream, "aac,16000,1");
    assert!((seconds - 2.5).abs() <= 0.1, "{seconds}");
    // `+faststart`: the index is ahead of the sound.
    let bytes = fs::read(&audio).unwrap();
    let at = |tag: &[u8]| bytes.windows(4).position(|w| w == tag).expect("box");
    assert!(at(b"moov") < at(b"mdat"));
    let doc = env.records.store().unwrap().read(&id).unwrap();
    assert_eq!(doc.audio_bytes, Some(bytes.len() as u64));
    assert_eq!(env.media_rows(), 1);
    // Nothing is left beside the input.
    let left: Vec<_> = fs::read_dir(env.dir.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".m4a"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[tokio::test]
async fn deleting_the_audio_removes_the_file_and_the_row_and_keeps_the_text() {
    let (Some(ffmpeg), env) = (tool("ffmpeg"), Env::new()) else {
        return;
    };
    let id = env.record();
    let wav = env.dir.path().join("track.wav");
    write_wav(&wav, 1_000);
    let cancel = CancellationToken::new();
    let copy = AudioSource {
        input: &wav,
        ffmpeg: &ffmpeg,
        run: &SystemFfmpeg,
        cancel: &cancel,
    };
    keep(&env.records, &env.sink(), "row-1", &id, copy).await;
    assert!(env.audio_file(&id).is_file(), "{}", env.lines());
    let store = env.records.store().unwrap();
    let before = store.read(&id).unwrap();

    store.delete_audio(&id).unwrap();

    assert!(!env.audio_file(&id).exists());
    assert_eq!(env.media_rows(), 0);
    let after = store.read(&id).unwrap();
    assert_eq!(after.audio_bytes, None);
    assert_eq!(after.phrases, before.phrases);
    assert_eq!(after.revision, before.revision);
    // A second press finds nothing to do.
    store.delete_audio(&id).unwrap();
    assert!(store.delete_audio("no-such-record").is_err());
}

#[tokio::test]
async fn a_copy_that_cannot_be_made_is_a_journal_line_and_no_row() {
    let env = Env::new();
    let id = env.record();
    let wav = env.dir.path().join("track.wav");
    write_wav(&wav, 500);

    for (ffmpeg, cancelled) in [(Path::new("no-such-ffmpeg"), false), (Path::new("x"), true)] {
        let cancel = CancellationToken::new();
        if cancelled {
            cancel.cancel();
        }
        let copy = AudioSource {
            input: &wav,
            ffmpeg,
            run: &SystemFfmpeg,
            cancel: &cancel,
        };
        keep(&env.records, &env.sink(), "row-1", &id, copy).await;
    }

    assert!(!env.audio_file(&id).exists());
    assert_eq!(env.media_rows(), 0);
    assert_eq!(
        env.records.store().unwrap().read(&id).unwrap().audio_bytes,
        None
    );
    assert!(env.lines().contains("no saved audio"), "{}", env.lines());
}

#[test]
fn a_record_keeps_the_path_of_the_kept_video() {
    let source = include_str!("job.rs").replace("\r\n", "\n");
    assert!(
        source.contains("kept_video: facts.kept_video.map(PathBuf::from).filter(|p| p.is_file()),")
    );
}

/// A yt-dlp that never ends on its own.
fn slow_yt_dlp(dir: &Path) -> PathBuf {
    #[cfg(windows)]
    let (name, script) = ("slow.cmd", "@echo off\r\nping -n 60 127.0.0.1 >nul\r\n");
    #[cfg(unix)]
    let (name, script) = ("slow", "#!/bin/sh\nsleep 60\n");
    let path = dir.join(name);
    fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

/// A download that takes too long, or that the user stops, is given up.
#[tokio::test]
async fn a_slow_or_stopped_download_is_given_up() {
    let env = Env::new();
    let id = env.record();
    let yt = slow_yt_dlp(env.dir.path());

    for (limit, stop_after, said) in [
        (Duration::from_millis(500), None, "took longer"),
        (DOWNLOAD_LIMIT, Some(Duration::from_millis(500)), "cancel"),
    ] {
        let cancel = CancellationToken::new();
        if let Some(after) = stop_after {
            let cancel = cancel.clone();
            tokio::spawn(async move {
                tokio::time::sleep(after).await;
                cancel.cancel();
            });
        }
        let started = std::time::Instant::now();
        let link = Link {
            yt_dlp: &yt,
            url: "https://example.com/v",
            cookies: None,
            js: None,
            config_files: YtDlpConfigFiles::Ignore,
            gate: None,
            pacing: None,
        };
        keep_from_link(
            &env.records,
            &env.sink(),
            "row-1",
            &id,
            link,
            Some(Path::new("ffmpeg-not-reached")),
            &cancel,
            limit,
        )
        .await;
        assert!(started.elapsed() < Duration::from_secs(20), "{said}");
        let lines = env.lines().to_lowercase();
        assert!(lines.contains(said), "{lines}");
    }
    assert_eq!(env.media_rows(), 0);
}

/// A yt-dlp that is told to go away by the site, and counts how often it was asked.
fn refusing_yt_dlp(dir: &Path, said: &str) -> PathBuf {
    #[cfg(windows)]
    let (name, script) = (
        "refused.cmd",
        format!("@echo off\r\n>>\"%~dp0asked.txt\" echo asked\r\n>&2 echo {said}\r\nexit /b 1\r\n"),
    );
    #[cfg(unix)]
    let (name, script) = (
        "refused",
        format!("#!/bin/sh\necho asked >> \"$(dirname \"$0\")/asked.txt\"\necho \"{said}\" >&2\nexit 1\n"),
    );
    let path = dir.join(name);
    fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

fn asked(env: &Env) -> usize {
    fs::read_to_string(env.dir.path().join("asked.txt")).map_or(0, |t| t.lines().count())
}

fn pacing() -> PacingConfig {
    PacingConfig {
        min_interval: Duration::ZERO,
        jitter: Duration::ZERO,
        cooldown_on_429: Duration::from_secs(600),
        backoff_base: Duration::from_secs(1),
        backoff_max: Duration::from_secs(600),
        max_attempts: 3,
    }
}

async fn ask(env: &Env, id: &str, yt: &Path, url: &str, gate: &HostGate, limit: Duration) {
    let pacing = pacing();
    let link = Link {
        yt_dlp: yt,
        url,
        cookies: None,
        js: None,
        config_files: YtDlpConfigFiles::Ignore,
        gate: Some(gate),
        pacing: Some(&pacing),
    };
    keep_from_link(
        &env.records,
        &env.sink(),
        "row-1",
        id,
        link,
        Some(Path::new("ffmpeg-not-reached")),
        &CancellationToken::new(),
        limit,
    )
    .await;
}

/// The optional download makes nothing worse for later jobs: no cooldown of the
/// host, and after a refusal it does not ask that host again.
#[tokio::test]
async fn a_refused_audio_download_is_not_repeated_and_costs_the_host_nothing() {
    for said in [
        "ERROR: HTTP Error 429: Too Many Requests",
        "ERROR: Sign in to confirm you are not a bot",
    ] {
        let env = Env::new();
        let id = env.record();
        let yt = refusing_yt_dlp(env.dir.path(), said);
        let gate = HostGate::new();

        ask(
            &env,
            &id,
            &yt,
            "https://www.youtube.com/watch?v=a",
            &gate,
            DOWNLOAD_LIMIT,
        )
        .await;
        assert_eq!(asked(&env), 1, "{}", env.lines());
        // A later job of this host is not held back.
        let cancel = CancellationToken::new();
        let cfg = pacing();
        let next = gate.acquire("youtube.com", &cfg, &cancel);
        assert!(
            tokio::time::timeout(Duration::from_secs(1), next)
                .await
                .is_ok(),
            "{said}"
        );

        ask(&env, &id, &yt, "https://youtu.be/b", &gate, DOWNLOAD_LIMIT).await;
        assert_eq!(asked(&env), 1, "{}", env.lines());
        let lines = env.lines();
        assert!(lines.contains("not asked: youtube.com refused"), "{lines}");

        ask(&env, &id, &yt, "https://vimeo.com/1", &gate, DOWNLOAD_LIMIT).await;
        assert_eq!(asked(&env), 2, "another host is still asked");
    }
}

/// A cooldown another request earned is still waited out.
#[tokio::test]
async fn the_audio_download_waits_for_the_gate() {
    let env = Env::new();
    let id = env.record();
    let yt = refusing_yt_dlp(env.dir.path(), "ERROR: nothing");
    let gate = HostGate::new();
    gate.report("youtube.com", PacingOutcome::RateLimited, &pacing());

    let url = "https://www.youtube.com/watch?v=a";
    ask(&env, &id, &yt, url, &gate, Duration::from_millis(300)).await;

    assert_eq!(asked(&env), 0, "{}", env.lines());
}

/// Without an audio-only stream the smallest one with sound is taken, not the
/// biggest video.
#[test]
fn the_audio_request_never_asks_for_the_best_video() {
    let args = crate::pipeline::build_yt_dlp_record_audio_args(
        "https://example.com/v",
        "audio.%(ext)s",
        None,
        None,
        YtDlpConfigFiles::Ignore,
    );
    let at = args.iter().position(|a| a == "-f").unwrap();
    assert_eq!(args[at + 1], "ba/wa*/w");
}
