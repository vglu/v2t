//! Card 55: results must not overwrite files of another source.
//!
//! Every test drives the functions the app calls (`plan_transcript_track`,
//! `prepare_browser_tracks`, `finish_browser_tracks`, `publish_subs_result`,
//! `vision::publish_ocr_text`, `save_downloaded_audio`,
//! `video_output_template_for_job`). Nothing starts yt-dlp, ffmpeg, whisper or the
//! network: ffmpeg is replaced through `audio_save::FfmpegRun`. Files live in a
//! fresh temp folder; the owner registry is a temp file, never the app data folder.
//!
//! "Window" is `NamePolicy::Protect` (lib.rs commands); "REST" is
//! `NamePolicy::Legacy` (api_server.rs).

use super::*;
use crate::audio_save::FfmpegRun;
use crate::output_names::REGISTRY_FILE_NAME;
use crate::progress::ProgressSink;
use crate::settings::DownloadedAudioFormat;
use crate::timed_transcript::{outputs_complete_for_resume, TimedSegment};
use std::collections::HashMap;
use std::sync::{Arc, Barrier, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const DATE: &str = "2026-11-26";

struct Recorder(Mutex<Vec<String>>);

impl ProgressSink for Recorder {
    fn emit(&self, event: JobEvent) {
        self.0.lock().unwrap().push(format!("{event:?}"));
    }
}

fn recorder() -> (Arc<Recorder>, SinkHandle) {
    let rec = Arc::new(Recorder(Mutex::new(Vec::new())));
    let sink: SinkHandle = rec.clone();
    (rec, sink)
}

fn quiet() -> SinkHandle {
    recorder().1
}

struct Env {
    root: PathBuf,
    out: PathBuf,
    registry: PathBuf,
}

impl Env {
    fn new(name: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("v2t-names-{}-{nonce}-{name}", std::process::id()));
        let out = root.join("out");
        fs::create_dir_all(&out).unwrap();
        let registry = root.join("appdata").join(REGISTRY_FILE_NAME);
        Self {
            root,
            out,
            registry,
        }
    }

    fn window(&self) -> OutputLaw {
        OutputLaw::new(NamePolicy::Protect, Some(self.registry.clone()))
    }

    fn rest(&self) -> OutputLaw {
        OutputLaw::new(NamePolicy::Legacy, Some(self.registry.clone()))
    }

    fn settings(&self, template: &str) -> AppSettings {
        AppSettings {
            output_dir: Some(self.out.to_string_lossy().into_owned()),
            filename_template: template.to_string(),
            ..AppSettings::default()
        }
    }

    /// A local media file that stands for a queue source.
    fn local_source(&self, name: &str) -> String {
        let dir = self.root.join("media");
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        fs::write(&p, b"media").unwrap();
        p.to_string_lossy().into_owned()
    }

    fn out_file(&self, name: &str) -> PathBuf {
        self.out.join(name)
    }

    fn out_names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.out)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn timed(text: &str) -> TimedTranscript {
    TimedTranscript {
        text: text.to_string(),
        segments: vec![TimedSegment {
            start_ms: 0,
            end_ms: 1_000,
            text: text.to_string(),
            speaker: None,
        }],
    }
}

fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

/// Name and text of every file in the output folder.
fn snapshot(env: &Env) -> Vec<(String, String)> {
    env.out_names()
        .into_iter()
        .map(|n| {
            let text = read(&env.out_file(&n));
            (n, text)
        })
        .collect()
}

/// One ASR track the way `run_transcribe_stage` handles it: plan the name, then
/// write the pair (and the info sidecar) unless the plan says "already done".
#[allow(clippy::too_many_arguments)]
fn asr_track(
    env: &Env,
    law: &OutputLaw,
    settings: &AppSettings,
    label: &str,
    source: &str,
    track: u32,
    n_tracks: u32,
    text: &str,
) -> TranscriptPlan {
    let plan = plan_transcript_track(
        law,
        &quiet(),
        "job",
        settings,
        &env.out,
        label,
        DATE,
        1,
        track,
        n_tracks,
        source,
        settings.keep_media_info,
    )
    .unwrap();
    if !plan.skip {
        write_transcript_pair(&plan.names.txt, &timed(text), settings.export_webvtt).unwrap();
        if settings.keep_media_info {
            write_info(&plan.names.txt, source, track, n_tracks, settings.export_webvtt);
        }
    }
    plan
}

fn write_info(txt: &Path, source: &str, track: u32, n_tracks: u32, export_webvtt: bool) {
    let doc = media_info::build_document(
        "title", source, "url", DATE, None, "job", track, n_tracks, txt, export_webvtt, None, None,
    );
    media_info::write_media_info(txt, &doc).unwrap();
}

fn ocr(env: &Env, law: &OutputLaw, settings: &AppSettings, label: &str, source: &str, text: &str) -> PathBuf {
    let outcome = crate::vision::publish_ocr_text(
        law,
        &quiet(),
        "job",
        1,
        source,
        label,
        settings,
        &env.out,
        DATE,
        text,
    )
    .unwrap();
    match outcome {
        ProcessQueueItemOutcome::Done {
            transcript_path, ..
        } => PathBuf::from(transcript_path),
        other => panic!("unexpected {other:?}"),
    }
}

fn subs_probe(label: &str) -> subs::SubsProbe {
    subs::SubsProbe {
        id: Some("abc".to_string()),
        title: Some(label.to_string()),
        subtitles: HashMap::new(),
        automatic_captions: HashMap::new(),
    }
}

fn subtitles(
    env: &Env,
    law: &OutputLaw,
    sink: &SinkHandle,
    settings: &AppSettings,
    label: &str,
    source: &str,
    text: &str,
) -> PathBuf {
    let work = env.root.join("subs-work");
    fs::create_dir_all(&work).unwrap();
    let srt = work.join("x.en.srt");
    fs::write(&srt, format!("1\n00:00:00,000 --> 00:00:01,000\n{text}\n")).unwrap();
    let outcome = publish_subs_result(
        law,
        sink,
        "job",
        1,
        source,
        label,
        DATE,
        settings,
        &env.out,
        &timed(text),
        &srt,
        "en",
        &subs_probe(label),
    )
    .unwrap();
    match outcome {
        ProcessQueueItemOutcome::Done {
            transcript_path, ..
        } => PathBuf::from(transcript_path),
        other => panic!("unexpected {other:?}"),
    }
}

/// Never called: the URL copy path does not run ffmpeg.
struct NoFfmpeg;

#[async_trait::async_trait]
impl FfmpegRun for NoFfmpeg {
    async fn run(&self, _: &Path, _: &[String], _: &CancellationToken) -> Result<(), String> {
        panic!("ffmpeg must not run on this path");
    }
}

/// Writes `body` to the output argument (as ffmpeg does), then reports `outcome`.
struct FakeFfmpeg {
    body: &'static [u8],
    outcome: Result<(), String>,
}

#[async_trait::async_trait]
impl FfmpegRun for FakeFfmpeg {
    async fn run(&self, _: &Path, args: &[String], _: &CancellationToken) -> Result<(), String> {
        let output = Path::new(args.last().expect("output argument"));
        fs::write(output, self.body).unwrap();
        self.outcome.clone()
    }
}

/// URL job whose yt-dlp pass produced `audio_bytes` as `.m4a`.
async fn save_url_audio(
    env: &Env,
    law: &OutputLaw,
    settings: &AppSettings,
    label: &str,
    source: &str,
    audio_bytes: &[u8],
) {
    let work = env.root.join(format!("work-{}", label.replace(' ', "_")));
    fs::create_dir_all(&work).unwrap();
    let media = work.join("audio.m4a");
    fs::write(&media, audio_bytes).unwrap();
    save_downloaded_audio(
        &quiet(),
        "job",
        &[media],
        true,
        source,
        "url",
        label,
        DATE,
        1,
        1,
        settings,
        &env.out,
        None,
        &CancellationToken::new(),
        law,
        &NoFfmpeg,
    )
    .await;
}

/// Local video job: audio is extracted by (fake) ffmpeg as mp3.
async fn save_local_video_audio(env: &Env, law: &OutputLaw, ffmpeg: &FakeFfmpeg) {
    let tools = env.root.join("tools");
    fs::create_dir_all(&tools).unwrap();
    let ffmpeg_path = tools.join("ffmpeg-stand-in.bin");
    fs::write(&ffmpeg_path, b"never executed").unwrap();
    let video = PathBuf::from(env.local_source("talk.mp4"));
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.keep_downloaded_audio = true;
    settings.downloaded_audio_format = DownloadedAudioFormat::Mp3;
    save_downloaded_audio(
        &quiet(),
        "job",
        &[video.clone()],
        false,
        &video.to_string_lossy(),
        "file",
        "talk",
        DATE,
        1,
        1,
        &settings,
        &env.out,
        Some(&ffmpeg_path.to_string_lossy()),
        &CancellationToken::new(),
        law,
        ffmpeg,
    )
    .await;
}

// ── Problem 1: OCR writes without a check ───────────────────────────────────

#[test]
fn ocr_does_not_overwrite_the_transcript_of_another_source() {
    let env = Env::new("ocr-over-asr");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.export_webvtt = true;
    let recording = env.local_source("meeting.mp4");
    let pdf = env.local_source("meeting.pdf");
    let asr = asr_track(&env, &env.window(), &settings, "meeting", &recording, 1, 1, "spoken words");
    let txt_before = read(&asr.names.txt);
    let vtt_before = read(&asr.names.vtt);

    let written = ocr(&env, &env.window(), &settings, "meeting", &pdf, "pdf text");

    assert_eq!(read(&asr.names.txt), txt_before, "OCR replaced the recording transcript");
    assert_eq!(read(&asr.names.vtt), vtt_before);
    assert_eq!(read(&written), "pdf text");
    assert_eq!(
        written.file_name().unwrap().to_string_lossy(),
        "meeting_2026-11-26 (2).txt"
    );
}

#[test]
fn ocr_does_not_overwrite_a_file_of_unknown_origin() {
    let env = Env::new("ocr-over-unknown");
    let settings = env.settings("{title}_{date}.{ext}");
    let mine = env.out_file("scan_2026-11-26.txt");
    fs::write(&mine, "typed by the user").unwrap();

    let written = ocr(&env, &env.window(), &settings, "scan", &env.local_source("scan.png"), "ocr");

    assert_eq!(read(&mine), "typed by the user");
    assert_ne!(written, mine.canonicalize().unwrap());
}

#[test]
fn asr_does_not_take_ocr_text_of_another_source_as_done() {
    let env = Env::new("asr-after-ocr");
    let settings = env.settings("{title}_{date}.{ext}");
    let pdf_text = ocr(&env, &env.window(), &settings, "meeting", &env.local_source("meeting.pdf"), "pdf text");

    let plan = asr_track(
        &env,
        &env.window(),
        &settings,
        "meeting",
        &env.local_source("meeting.mp4"),
        1,
        1,
        "spoken words",
    );

    assert!(!plan.skip, "recording reported as already done with the PDF text");
    assert_eq!(read(&pdf_text), "pdf text");
    assert_eq!(read(&plan.names.txt), "spoken words");
}

#[test]
fn ocr_rerun_of_the_same_source_keeps_its_name() {
    let env = Env::new("ocr-rerun");
    let settings = env.settings("{title}_{date}.{ext}");
    let png = env.local_source("scan.png");
    let first = ocr(&env, &env.window(), &settings, "scan", &png, "first");
    let second = ocr(&env, &env.window(), &settings, "scan", &png, "second");
    assert_eq!(first, second);
    assert_eq!(read(&second), "second");
    assert_eq!(env.out_names(), ["scan_2026-11-26.txt"]);
}

// ── Problem 2: saved audio over a file; Stop leaves a fragment ──────────────

#[tokio::test]
async fn saved_audio_does_not_overwrite_audio_of_another_source() {
    let env = Env::new("audio-foreign");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.keep_downloaded_audio = true;
    let foreign = env.out_file("Clip_2026-11-26.m4a");
    fs::write(&foreign, b"someone else's audio").unwrap();

    save_url_audio(&env, &env.window(), &settings, "Clip", "https://example.com/v/2", b"new audio").await;

    assert_eq!(read(&foreign), "someone else's audio");
    assert_eq!(read(&env.out_file("Clip_2026-11-26 (2).m4a")), "new audio");
}

#[tokio::test]
async fn stop_while_saving_audio_keeps_the_previous_file() {
    let env = Env::new("audio-stop");
    let ok = FakeFfmpeg {
        body: b"complete audio",
        outcome: Ok(()),
    };
    save_local_video_audio(&env, &env.window(), &ok).await;
    let saved = env.out_file("talk_2026-11-26.mp3");
    assert_eq!(read(&saved), "complete audio");

    let stopped = FakeFfmpeg {
        body: b"frag",
        outcome: Err(pipeline::JOB_CANCELLED_MSG.to_string()),
    };
    save_local_video_audio(&env, &env.window(), &stopped).await;

    assert_eq!(read(&saved), "complete audio", "Stop left a fragment");
    assert_eq!(env.out_names(), ["talk_2026-11-26.mp3"], "temp file left behind");
}

#[tokio::test]
async fn ffmpeg_error_while_saving_audio_keeps_the_previous_file() {
    let env = Env::new("audio-error");
    let ok = FakeFfmpeg {
        body: b"complete audio",
        outcome: Ok(()),
    };
    save_local_video_audio(&env, &env.window(), &ok).await;
    let failed = FakeFfmpeg {
        body: b"frag",
        outcome: Err("ffmpeg audio extract failed (exit 1): disk full".to_string()),
    };
    save_local_video_audio(&env, &env.window(), &failed).await;

    let saved = env.out_file("talk_2026-11-26.mp3");
    assert_eq!(read(&saved), "complete audio", "ffmpeg error left a fragment");
    assert_eq!(env.out_names(), ["talk_2026-11-26.mp3"]);
}

#[tokio::test]
async fn rest_stop_while_saving_audio_also_keeps_the_previous_file() {
    let env = Env::new("audio-stop-rest");
    let ok = FakeFfmpeg {
        body: b"complete audio",
        outcome: Ok(()),
    };
    save_local_video_audio(&env, &env.rest(), &ok).await;
    let stopped = FakeFfmpeg {
        body: b"frag",
        outcome: Err(pipeline::JOB_CANCELLED_MSG.to_string()),
    };
    save_local_video_audio(&env, &env.rest(), &stopped).await;

    let saved = env.out_file("talk_2026-11-26.mp3");
    assert_eq!(read(&saved), "complete audio", "Stop left a fragment (REST)");
    assert_eq!(env.out_names(), ["talk_2026-11-26.mp3"]);
}

// ── Problem 3: subtitle fast-path overwrites and deletes ────────────────────

#[test]
fn subtitles_do_not_overwrite_or_delete_files_of_another_source() {
    let env = Env::new("subs-foreign");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.export_webvtt = true;
    settings.keep_srt = true;
    settings.keep_media_info = true;
    let txt = env.out_file("Clip_2026-11-26.txt");
    write_transcript_pair(&txt, &timed("their words"), true).unwrap();
    write_info(&txt, "https://example.com/other", 1, 1, true);
    fs::write(env.out_file("Clip_2026-11-26.srt"), "their srt").unwrap();
    let before = snapshot(&env);

    let written = subtitles(
        &env,
        &env.window(),
        &quiet(),
        &settings,
        "Clip",
        "https://www.youtube.com/watch?v=mine",
        "my subs",
    );

    for (name, text) in before {
        assert_eq!(read(&env.out_file(&name)), text, "{name} changed");
    }
    assert_eq!(
        written.file_name().unwrap().to_string_lossy(),
        "Clip_2026-11-26 (2).txt"
    );
}

#[test]
fn subtitles_without_vtt_do_not_delete_a_foreign_vtt() {
    let env = Env::new("subs-vtt");
    let settings = env.settings("{title}_{date}.{ext}");
    let vtt = env.out_file("Clip_2026-11-26.vtt");
    fs::write(&vtt, "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\ntheirs\n").unwrap();

    subtitles(&env, &env.window(), &quiet(), &settings, "Clip", "https://www.youtube.com/watch?v=mine", "my subs");

    assert!(vtt.is_file(), "the subtitle pair deleted a foreign .vtt");
    assert!(read(&vtt).contains("theirs"));
}

#[test]
fn subtitle_rerun_keeps_the_edited_transcript() {
    let env = Env::new("subs-rerun");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.export_webvtt = true;
    settings.keep_srt = true;
    settings.keep_media_info = true;
    let url = "https://www.youtube.com/watch?v=mine";
    let first = subtitles(&env, &env.window(), &quiet(), &settings, "Clip", url, "subs text");
    fs::write(&first, "subs text, corrected by hand").unwrap();
    let before = snapshot(&env);

    let (rec, sink) = recorder();
    let second = subtitles(&env, &env.window(), &sink, &settings, "Clip", url, "subs text");

    assert_eq!(second, first);
    assert_eq!(read(&first), "subs text, corrected by hand");
    for (name, text) in before {
        assert_eq!(read(&env.out_file(&name)), text, "{name} rewritten");
    }
    let events = rec.0.lock().unwrap().join("\n");
    assert!(events.contains("already done"), "{events}");
}

// ── Problem 4: one name, different sources → "already done" ─────────────────

#[test]
fn transcript_of_another_source_is_not_reported_as_done() {
    let env = Env::new("asr-foreign");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.export_webvtt = true;
    let a = asr_track(&env, &env.window(), &settings, "Talk", "https://example.com/a", 1, 1, "text A");

    let b = asr_track(&env, &env.window(), &settings, "Talk", "https://example.com/b", 1, 1, "text B");

    assert!(!b.skip, "source B reported as done with the text of source A");
    assert_ne!(b.names.txt, a.names.txt);
    assert_eq!(read(&a.names.txt), "[00:00:00] text A");
    assert_eq!(read(&b.names.txt), "[00:00:00] text B");
}

#[test]
fn old_result_with_info_of_another_source_is_not_done() {
    let env = Env::new("asr-old-info");
    let settings = env.settings("{title}_{date}.{ext}");
    let txt = env.out_file("Talk_2026-11-26.txt");
    write_transcript_pair(&txt, &timed("old text A"), false).unwrap();
    write_info(&txt, "https://example.com/a", 1, 1, false);

    let b = asr_track(&env, &env.window(), &settings, "Talk", "https://example.com/b", 1, 1, "text B");

    assert!(!b.skip, "its .info.json names source A, yet B is reported as done");
    assert_eq!(read(&txt), "old text A");
    assert_eq!(
        b.names.txt.file_name().unwrap().to_string_lossy(),
        "Talk_2026-11-26 (2).txt"
    );
}

/// Design decision (55-design.md): an old complete result without an owner record
/// and without an `.info.json` still counts as done, so an update does not
/// transcribe (and pay for) everything again. Residual risk: it may be foreign.
#[test]
fn old_result_without_owner_still_counts_as_done() {
    let env = Env::new("asr-old-unknown");
    let settings = env.settings("{title}_{date}.{ext}");
    let txt = env.out_file("Talk_2026-11-26.txt");
    write_transcript_pair(&txt, &timed("old text"), false).unwrap();

    let plan = asr_track(&env, &env.window(), &settings, "Talk", "https://example.com/a", 1, 1, "new");

    assert!(plan.skip);
    assert_eq!(plan.names.txt, txt);
    assert_eq!(read(&txt), "old text");
}

// ── Problem 5: template without {ext}, title with a dot ─────────────────────

#[test]
fn dotted_titles_without_ext_do_not_share_vtt_or_info() {
    let env = Env::new("dotted");
    let mut settings = env.settings("{title}");
    settings.export_webvtt = true;
    settings.keep_media_info = true;
    let a = asr_track(&env, &env.window(), &settings, "Ep. 6", "https://example.com/6", 1, 1, "six");
    let a_vtt = read(&a.names.vtt);
    let a_info = read(&a.names.info);

    let b = asr_track(&env, &env.window(), &settings, "Ep. 5", "https://example.com/5", 1, 1, "five");

    assert!(!b.skip);
    assert_ne!(b.names.vtt, a.names.vtt, "two episodes share one .vtt");
    assert_ne!(b.names.info, a.names.info, "two episodes share one .info.json");
    assert_eq!(read(&a.names.vtt), a_vtt);
    assert_eq!(read(&a.names.info), a_info);
    assert_eq!(read(&a.names.txt), "[00:00:00] six");
    assert_eq!(
        b.names.txt.file_name().unwrap().to_string_lossy(),
        "Ep. 5 (2).txt"
    );
    assert_eq!(
        b.names.vtt.file_name().unwrap().to_string_lossy(),
        "Ep. 5 (2).vtt"
    );
}

#[tokio::test]
async fn dotted_titles_without_ext_do_not_share_audio() {
    let env = Env::new("dotted-audio");
    let mut settings = env.settings("{title}");
    settings.keep_downloaded_audio = true;
    save_url_audio(&env, &env.window(), &settings, "Ep. 6", "https://example.com/6", b"six").await;
    assert_eq!(read(&env.out_file("Ep.m4a")), "six");

    save_url_audio(&env, &env.window(), &settings, "Ep. 5", "https://example.com/5", b"five").await;

    assert_eq!(read(&env.out_file("Ep.m4a")), "six", "two episodes share one audio file");
    assert_eq!(read(&env.out_file("Ep. 5 (2).m4a")), "five");
}

#[test]
fn ext_template_with_dotted_titles_keeps_template_names() {
    let env = Env::new("dotted-ext");
    let mut settings = env.settings("{title}.{ext}");
    settings.export_webvtt = true;
    asr_track(&env, &env.window(), &settings, "Ep. 6", "https://example.com/6", 1, 1, "six");
    let b = asr_track(&env, &env.window(), &settings, "Ep. 5", "https://example.com/5", 1, 1, "five");
    assert_eq!(b.names.txt, env.out_file("Ep. 5.txt"));
    assert_eq!(b.names.vtt, env.out_file("Ep. 5.vtt"));
}

// ── Problem 6: "save video" for a channel not on YouTube ────────────────────

fn video_settings(env: &Env) -> AppSettings {
    let mut s = env.settings("{title}_{date}.{ext}");
    s.keep_downloaded_video = true;
    s
}

fn video_template(env: &Env, law: &OutputLaw, source: &str, hint: PlaylistHint) -> String {
    video_output_template_for_job(
        law,
        &quiet(),
        "job",
        &video_settings(env),
        &env.out,
        "Channel",
        DATE,
        1,
        source,
        "url",
        hint,
    )
    .unwrap()
    .expect("video is kept")
}

#[test]
fn save_video_for_a_non_youtube_channel_has_one_path_per_entry() {
    let env = Env::new("video-channel");
    let channel = "https://vimeo.com/channels/staffpicks";

    let listed = video_template(&env, &env.window(), channel, PlaylistHint::Multi);
    let unknown = video_template(&env, &env.window(), channel, PlaylistHint::Unknown);

    assert!(listed.contains("%(id)s"), "one path for every entry: {listed}");
    assert!(
        unknown.contains("%(playlist_index"),
        "one path for every entry: {unknown}"
    );
}

#[test]
fn save_video_does_not_overwrite_a_foreign_file() {
    let env = Env::new("video-foreign");
    fs::write(env.out_file("Channel_2026-11-26.mp4"), b"their video").unwrap();

    let template = video_template(&env, &env.window(), "https://vimeo.com/123", PlaylistHint::Single);

    assert!(
        template.ends_with("/Channel_2026-11-26 (2).mp4"),
        "{template}"
    );
}

#[test]
fn rest_video_template_is_unchanged() {
    let env = Env::new("video-rest");
    fs::write(env.out_file("Channel_2026-11-26.mp4"), b"their video").unwrap();
    for source in [
        "https://vimeo.com/channels/staffpicks",
        "https://vimeo.com/123",
        "https://www.youtube.com/playlist?list=PL1",
        "https://www.youtube.com/watch?v=abc",
    ] {
        for hint in [PlaylistHint::Single, PlaylistHint::Multi, PlaylistHint::Unknown] {
            let expected = output_template::video_yt_dlp_output_template(
                &env.out,
                "{title}_{date}.{ext}",
                "Channel",
                DATE,
                1,
                source,
                subs::is_pure_playlist_url(source),
            )
            .unwrap();
            assert_eq!(video_template(&env, &env.rest(), source, hint), expected);
        }
    }
}

// ── Required: resume, no new names, REST unchanged ──────────────────────────

#[test]
fn window_resume_of_the_same_source_skips_finished_tracks() {
    let env = Env::new("resume");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.export_webvtt = true;
    settings.keep_media_info = true;
    let url = "https://www.youtube.com/playlist?list=PL1";
    let first: Vec<TranscriptPlan> = (1..=2)
        .map(|t| asr_track(&env, &env.window(), &settings, "Show", url, t, 2, "text"))
        .collect();

    for t in 1..=2u32 {
        let again = asr_track(&env, &env.window(), &settings, "Show", url, t, 2, "other");
        assert!(again.skip, "track {t} transcribed again");
        assert_eq!(again.names, first[(t - 1) as usize].names);
    }
    // Browser engine, same source: tracks are marked as done too.
    let tracks = prepare_browser_tracks(
        &env.window(),
        &quiet(),
        "job",
        &settings,
        &env.out,
        "Show",
        DATE,
        1,
        url,
        &["a.wav".to_string(), "b.wav".to_string()],
        &CancellationToken::new(),
    )
    .unwrap();
    assert!(tracks.iter().all(|t| t.skip_transcribe), "{tracks:?}");
}

#[tokio::test]
async fn no_collision_keeps_template_names() {
    let env = Env::new("no-collision");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.export_webvtt = true;
    settings.keep_srt = true;
    settings.keep_media_info = true;
    settings.keep_downloaded_audio = true;

    let asr = asr_track(&env, &env.window(), &settings, "Talk", "https://example.com/t", 1, 1, "t");
    assert_eq!(asr.names.txt, env.out_file("Talk_2026-11-26.txt"));
    assert_eq!(asr.names.vtt, env.out_file("Talk_2026-11-26.vtt"));
    assert_eq!(asr.names.info, env.out_file("Talk_2026-11-26.info.json"));

    let sub = subtitles(&env, &env.window(), &quiet(), &settings, "Clip", "https://www.youtube.com/watch?v=c", "c");
    assert_eq!(sub, env.out_file("Clip_2026-11-26.txt").canonicalize().unwrap());
    assert!(env.out_file("Clip_2026-11-26.srt").is_file());
    assert!(env.out_file("Clip_2026-11-26.info.json").is_file());

    let scan = ocr(&env, &env.window(), &settings, "Scan", &env.local_source("scan.png"), "s");
    assert_eq!(scan, env.out_file("Scan_2026-11-26.txt").canonicalize().unwrap());

    let tracks = prepare_browser_tracks(
        &env.window(),
        &quiet(),
        "job",
        &settings,
        &env.out,
        "Show",
        DATE,
        1,
        "https://www.youtube.com/playlist?list=PL2",
        &["a.wav".to_string(), "b.wav".to_string()],
        &CancellationToken::new(),
    )
    .unwrap();
    assert_eq!(
        tracks
            .iter()
            .map(|t| PathBuf::from(&t.transcript_path))
            .collect::<Vec<_>>(),
        [
            env.out_file("Show_2026-11-26_t1.txt"),
            env.out_file("Show_2026-11-26_t2.txt")
        ]
    );

    save_url_audio(&env, &env.window(), &settings, "Pod", "https://example.com/p", b"pod").await;
    assert_eq!(read(&env.out_file("Pod_2026-11-26.m4a")), "pod");

    let video = video_template(&env, &env.window(), "https://www.youtube.com/watch?v=abc", PlaylistHint::Single);
    assert!(video.ends_with("/Channel_2026-11-26.mp4"), "{video}");
}

#[tokio::test]
async fn rest_keeps_template_names_and_resume_decisions() {
    let env = Env::new("rest");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.export_webvtt = true;
    settings.keep_downloaded_audio = true;

    // A complete pair of another source: REST still reports "already done".
    let a = asr_track(&env, &env.window(), &settings, "Talk", "https://example.com/a", 1, 1, "A");
    let rest = asr_track(&env, &env.rest(), &settings, "Talk", "https://example.com/b", 1, 1, "B");
    assert_eq!(rest.names, a.names);
    assert_eq!(
        rest.skip,
        outputs_complete_for_resume(&a.names.txt, true).unwrap()
    );
    assert!(rest.skip);

    // OCR over an existing file: REST writes the template name, as before.
    let existing = env.out_file("Scan_2026-11-26.txt");
    fs::write(&existing, "old").unwrap();
    let scan = ocr(&env, &env.rest(), &settings, "Scan", &env.local_source("scan.png"), "new");
    assert_eq!(scan, existing.canonicalize().unwrap());
    assert_eq!(read(&existing), "new");

    // Subtitles over an existing pair: template name, overwritten, as before.
    let clip = env.out_file("Clip_2026-11-26.txt");
    write_transcript_pair(&clip, &timed("old"), true).unwrap();
    let sub = subtitles(&env, &env.rest(), &quiet(), &settings, "Clip", "https://www.youtube.com/watch?v=c", "subs");
    assert_eq!(sub, clip.canonicalize().unwrap());
    assert_eq!(read(&clip), "[00:00:00] subs");

    // Audio over an existing file: template name, as before.
    let audio = env.out_file("Pod_2026-11-26.m4a");
    fs::write(&audio, b"old").unwrap();
    save_url_audio(&env, &env.rest(), &settings, "Pod", "https://example.com/p", b"new").await;
    assert_eq!(read(&audio), "new");
    assert!(!env.out_file("Pod_2026-11-26 (2).m4a").exists());
}

/// REST records the owner of what it writes, so the window does not take it
/// for an old result of unknown origin.
#[test]
fn window_does_not_take_a_rest_result_of_another_source_as_done() {
    let env = Env::new("rest-owner");
    let settings = env.settings("{title}_{date}.{ext}");
    let rest = asr_track(&env, &env.rest(), &settings, "Talk", "https://example.com/a", 1, 1, "A");
    assert!(!rest.skip);

    let window = asr_track(&env, &env.window(), &settings, "Talk", "https://example.com/b", 1, 1, "B");

    assert!(!window.skip, "window reported the REST result of source A as done");
    assert_eq!(read(&rest.names.txt), "A");

    // The same source as REST: resume, same name.
    let same = asr_track(&env, &env.window(), &settings, "Talk", "https://example.com/a", 1, 1, "A2");
    assert!(same.skip);
    assert_eq!(same.names, rest.names);
}

#[test]
fn two_reservations_at_once_get_different_names() {
    let env = Env::new("race");
    let settings = env.settings("{title}_{date}.{ext}");
    let law = env.window();
    const N: usize = 8;
    let barrier = Barrier::new(N);
    let names: Vec<PathBuf> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..N)
            .map(|i| {
                let (barrier, law, settings, env) = (&barrier, &law, &settings, &env);
                scope.spawn(move || {
                    let source = format!("https://example.com/{i}");
                    barrier.wait();
                    plan_transcript_track(
                        law, &quiet(), "job", settings, &env.out, "Talk", DATE, 1, 1, 1, &source,
                        false,
                    )
                    .unwrap()
                    .names
                    .txt
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let unique: std::collections::HashSet<_> = names.iter().collect();
    assert_eq!(unique.len(), N, "{names:?}");
}

#[test]
fn unreadable_registry_does_not_allow_overwrite() {
    let env = Env::new("registry-broken");
    let settings = env.settings("{title}_{date}.{ext}");
    let png = env.local_source("scan.png");
    let first = ocr(&env, &env.window(), &settings, "Scan", &png, "first");
    fs::create_dir_all(env.registry.parent().unwrap()).unwrap();
    fs::write(&env.registry, "{ not json").unwrap();

    let second = ocr(&env, &env.window(), &settings, "Scan", &png, "second");

    assert_eq!(read(&first), "first", "unreadable registry let OCR write over a file");
    assert_ne!(second, first);
    assert_eq!(read(&second), "second");
}

#[test]
fn registry_that_cannot_be_read_is_not_a_job_error() {
    let env = Env::new("registry-dir");
    let settings = env.settings("{title}_{date}.{ext}");
    // A folder where the registry file should be: every read fails.
    fs::create_dir_all(&env.registry).unwrap();
    let existing = env.out_file("Scan_2026-11-26.txt");
    fs::write(&existing, "keep").unwrap();

    let written = ocr(&env, &env.window(), &settings, "Scan", &env.local_source("scan.png"), "ocr");

    assert_eq!(read(&existing), "keep");
    assert_eq!(read(&written), "ocr");
}

#[test]
fn browser_whisper_picks_a_free_name_on_acquire_and_writes_it_on_finish() {
    let env = Env::new("browser");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.export_webvtt = true;
    let a = asr_track(&env, &env.window(), &settings, "Talk", "https://example.com/a", 1, 1, "A");
    let a_txt = read(&a.names.txt);
    let a_vtt = read(&a.names.vtt);

    let tracks = prepare_browser_tracks(
        &env.window(),
        &quiet(),
        "job",
        &settings,
        &env.out,
        "Talk",
        DATE,
        1,
        "https://example.com/b",
        &["b.wav".to_string()],
        &CancellationToken::new(),
    )
    .unwrap();
    assert!(!tracks[0].skip_transcribe, "browser job B marked as done with text of A");

    let work = env.root.join("v2t-work-browser");
    fs::create_dir_all(&work).unwrap();
    let result = finish_browser_tracks(
        &quiet(),
        &CancellationToken::new(),
        "job",
        &tracks,
        &[timed("B")],
        &work.to_string_lossy(),
        true,
        &env.out,
        true,
    )
    .unwrap();

    assert_eq!(read(&a.names.txt), a_txt);
    assert_eq!(read(&a.names.vtt), a_vtt);
    assert_eq!(read(Path::new(&result.transcript_path)), "[00:00:00] B");
}

#[test]
fn multi_track_job_renames_only_the_taken_track() {
    let env = Env::new("multi");
    let settings = env.settings("{title}_{date}.txt");
    let t1 = env.out_file("Show_2026-11-26_t1.txt");
    write_transcript_pair(&t1, &timed("other show"), false).unwrap();
    write_info(&t1, "https://example.com/other-playlist", 1, 3, false);
    let url = "https://www.youtube.com/playlist?list=PL9";

    let plans: Vec<TranscriptPlan> = (1..=2)
        .map(|t| asr_track(&env, &env.window(), &settings, "Show", url, t, 2, "mine"))
        .collect();

    assert!(
        !plans[0].skip,
        "track 1 reported as done with the text of another playlist"
    );
    assert!(!plans[1].skip);
    assert_eq!(plans[0].names.txt, env.out_file("Show_2026-11-26_t1 (2).txt"));
    assert_eq!(plans[1].names.txt, env.out_file("Show_2026-11-26_t2.txt"));
    assert_eq!(read(&t1), "other show");
}

#[test]
fn journal_names_the_taken_file_and_the_new_one() {
    let env = Env::new("journal");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.export_webvtt = true;
    // A text file without its .vtt: not a finished result, and not ours.
    fs::write(env.out_file("Talk_2026-11-26.txt"), "user notes").unwrap();
    let (rec, sink) = recorder();

    let plan = plan_transcript_track(
        &env.window(),
        &sink,
        "job",
        &settings,
        &env.out,
        "Talk",
        DATE,
        1,
        1,
        1,
        &env.local_source("talk.mp3"),
        false,
    )
    .unwrap();

    let events = rec.0.lock().unwrap().join("\n");
    assert!(!plan.skip);
    assert_eq!(read(&env.out_file("Talk_2026-11-26.txt")), "user notes");
    assert!(
        events.contains("Talk_2026-11-26.txt") && events.contains("Talk_2026-11-26 (2).txt"),
        "journal does not name the taken file and the new one: [{events}]"
    );
}
