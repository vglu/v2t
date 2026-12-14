//! Card 55: results must not overwrite files of another source.
//!
//! Every test drives the functions the app calls (`plan_transcript_track`,
//! `prepare_browser_tracks`, `finish_browser_tracks`, `publish_subs_result`,
//! `vision::publish_ocr_text`, `save_downloaded_audio`,
//! `video_target_for_job`, `pipeline::save_kept_video`). Nothing starts yt-dlp,
//! ffmpeg, whisper or the network: ffmpeg is replaced through `audio_save::FfmpegRun`,
//! the second yt-dlp request through `pipeline::VideoDownloader`. Files live in a
//! fresh temp folder; the owner registry is a temp file, never the app data folder.
//!
//! The same law serves window commands and REST jobs; the REST chain itself is
//! covered by `rest_names_tests.rs` (card 73).

use super::*;
use crate::audio_save::FfmpegRun;
use crate::output_names::{Reservations, TranscriptNames, REGISTRY_FILE_NAME};
use crate::pipeline::{VideoDownloader, VideoTarget};
use crate::progress::ProgressSink;
use crate::settings::DownloadedAudioFormat;
use crate::timed_transcript::TimedSegment;
use std::collections::HashMap;
use std::sync::{Arc, Barrier, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const DATE: &str = "2026-11-26";

#[test]
fn card62_invalid_utf8_old_transcript_does_not_abort_planning() {
    let env = Env::new("card62-invalid-utf8");
    let settings = env.settings("{title}.{ext}");
    let txt = env.out_file("Talk.txt");
    fs::write(&txt, [0xff, 0xfe]).unwrap();

    let plan = plan_track(&env, &env.window(), &settings, "Talk", "https://example.com/a", 1, 1);
    assert!(!plan.skip);
    assert_ne!(plan.names.txt, txt);
    assert_eq!(fs::read(txt).unwrap(), [0xff, 0xfe]);
}

#[test]
fn card62_empty_owned_transcript_resumes_without_webvtt() {
    let env = Env::new("card62-empty");
    let mut settings = env.settings("{title}.{ext}");
    settings.export_webvtt = false;
    let source = "https://example.com/a";
    let plan = plan_track(&env, &env.window(), &settings, "Talk", source, 1, 1);
    finish_track(plan, &settings, source, 1, 1, "");
    env.restart();

    let again = plan_track(&env, &env.window(), &settings, "Talk", source, 1, 1);
    assert!(again.skip, "finished empty transcript was not resumed");
}

pub(super) struct Recorder(pub(super) Mutex<Vec<String>>);

impl ProgressSink for Recorder {
    fn emit(&self, event: JobEvent) {
        self.0.lock().unwrap().push(format!("{event:?}"));
    }
}

pub(super) fn recorder() -> (Arc<Recorder>, SinkHandle) {
    let rec = Arc::new(Recorder(Mutex::new(Vec::new())));
    let sink: SinkHandle = rec.clone();
    (rec, sink)
}

pub(super) fn quiet() -> SinkHandle {
    recorder().1
}

#[test]
fn browser_playlist_resumes_the_original_track_after_a_gap() {
    let env = Env::new("sparse-browser-playlist");
    let law = env.window();
    let mut settings = env.settings("{title}.{ext}");
    settings.export_webvtt = false;
    let source = "https://www.youtube.com/playlist?list=PL123";
    let plan = plan_track(&env, &law, &settings, "Playlist", source, 10, 3);
    finish_track(plan, &settings, source, 10, 3, "already transcribed");
    let (rec, sink) = recorder();
    let job_id = "sparse-browser-playlist";
    let template = pipeline::download_template_path(&env.root);
    let template = template.to_str().unwrap();
    for (index, id) in [(1, "z-last"), (2, "m-middle"), (10, "a-first")] {
        let name = template
            .replace("%(playlist_index)010d", &format!("{index:010}"))
            .replace("%(id)s", id)
            .replace("%(ext)s", "m4a");
        fs::write(name, id).unwrap();
    }
    let media = pipeline::sorted_downloaded_media(&env.root).unwrap();
    let wavs: Vec<_> = media
        .iter()
        .enumerate()
        .map(|(position, file)| {
            pipeline::normalized_wav_path(&env.root, position, Some(file))
                .to_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    let tracks = prepare_browser_tracks(
        &law,
        &sink,
        job_id,
        &settings,
        &env.out,
        "Playlist",
        DATE,
        1,
        source,
        &wavs,
        &CancellationToken::new(),
    )
    .unwrap();
    output_names::release_job_claims(job_id);
    assert_eq!(
        Path::new(&tracks[2].transcript_path),
        env.out_file("Playlist_t10.txt"),
    );
    assert!(tracks[2].skip_transcribe);
    let events = rec.0.lock().unwrap().join("\n");
    assert!(
        events.contains("subtask_index: 10, status: \"skipped\""),
        "{events}"
    );
}

pub(super) struct Env {
    pub(super) root: PathBuf,
    pub(super) out: PathBuf,
    registry: PathBuf,
    /// Names held by running jobs of this "process"; `restart` starts a new one.
    reserved: Mutex<Reservations>,
}

impl Env {
    pub(super) fn new(name: &str) -> Self {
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
            reserved: Mutex::new(Reservations::new()),
        }
    }

    pub(super) fn window(&self) -> OutputLaw {
        OutputLaw::with_reservations(
            Some(self.registry.clone()),
            self.reserved.lock().unwrap().clone(),
        )
    }

    /// The app is closed and opened again: only what is on disk is left.
    pub(super) fn restart(&self) {
        *self.reserved.lock().unwrap() = Reservations::new();
    }

    pub(super) fn registry_text(&self) -> String {
        fs::read_to_string(&self.registry).unwrap_or_default()
    }

    pub(super) fn settings(&self, template: &str) -> AppSettings {
        AppSettings {
            output_dir: Some(self.out.to_string_lossy().into_owned()),
            filename_template: template.to_string(),
            ..AppSettings::default()
        }
    }

    /// A local media file that stands for a queue source.
    pub(super) fn local_source(&self, name: &str) -> String {
        let dir = self.root.join("media");
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        fs::write(&p, b"media").unwrap();
        p.to_string_lossy().into_owned()
    }

    pub(super) fn out_file(&self, name: &str) -> PathBuf {
        self.out.join(name)
    }

    pub(super) fn out_names(&self) -> Vec<String> {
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

pub(super) fn timed(text: &str) -> TimedTranscript {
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

pub(super) fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

/// Name and text of every file in the output folder.
pub(super) fn snapshot(env: &Env) -> Vec<(String, String)> {
    env.out_names()
        .into_iter()
        .map(|n| {
            let text = read(&env.out_file(&n));
            (n, text)
        })
        .collect()
}

/// Result of [`asr_track`]: the names it planned and whether it skipped.
#[derive(Debug)]
struct Track {
    names: TranscriptNames,
    skip: bool,
}

/// Plan one ASR track the way `run_transcribe_stage` does (the job is running).
#[allow(clippy::too_many_arguments)]
fn plan_track(
    env: &Env,
    law: &OutputLaw,
    settings: &AppSettings,
    label: &str,
    source: &str,
    track: u32,
    n_tracks: u32,
) -> TranscriptPlan {
    plan_transcript_track(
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
    .unwrap()
}

/// Finish a planned track the way `run_transcribe_stage` does.
fn finish_track(
    plan: TranscriptPlan,
    settings: &AppSettings,
    source: &str,
    track: u32,
    n_tracks: u32,
    text: &str,
) {
    // The fields of the sidecar that `run_transcribe_stage` fills from the run.
    let doc = settings.keep_media_info.then(|| {
        media_info::build_document_with_asr(
            "title",
            source,
            "url",
            DATE,
            settings.language.as_deref(),
            "job",
            track,
            n_tracks,
            &plan.names.txt,
            settings.export_webvtt,
            None,
            None,
            None,
            None,
            None,
            None,
            Some("content-hash".to_string()),
            None,
        )
    });
    write_planned_track(
        &quiet(),
        "job",
        track,
        plan,
        &timed(text),
        settings.export_webvtt,
        doc.as_ref(),
    )
    .unwrap();
}

/// One whole ASR track: plan the name, then write the pair (and the info
/// sidecar) unless the plan says "already done".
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
) -> Track {
    let plan = plan_track(env, law, settings, label, source, track, n_tracks);
    let result = Track {
        names: plan.names.clone(),
        skip: plan.skip,
    };
    if !plan.skip {
        finish_track(plan, settings, source, track, n_tracks, text);
    }
    result
}

fn info_doc(
    txt: &Path,
    source: &str,
    track: u32,
    n_tracks: u32,
    export_webvtt: bool,
) -> media_info::MediaInfoDocument {
    media_info::build_document(
        "title", source, "url", DATE, None, "job", track, n_tracks, txt, export_webvtt, None, None,
    )
}

/// An `.info.json` written outside the app (or by an old version).
fn write_info(txt: &Path, source: &str, track: u32, n_tracks: u32, export_webvtt: bool) {
    let doc = info_doc(txt, source, track, n_tracks, export_webvtt);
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

pub(super) fn subs_probe(label: &str) -> subs::SubsProbe {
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
    .unwrap()
    .0;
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
async fn save_local_video_audio(env: &Env, law: &OutputLaw, ffmpeg: &dyn FfmpegRun) {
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

/// Stands in for the second yt-dlp request: records its `-o` and `-f` values.
/// Writes nothing (yt-dlp leaves an existing file as it is).
#[derive(Default)]
struct FakeDownloader {
    outputs: Mutex<Vec<String>>,
    formats: Mutex<Vec<String>>,
    create_file: bool,
}

#[async_trait::async_trait]
impl VideoDownloader for FakeDownloader {
    async fn download(
        &self,
        _: Option<(&SinkHandle, &str)>,
        _: &str,
        output_template: &str,
        format: &str,
        _: &CancellationToken,
    ) -> Result<(), String> {
        self.outputs.lock().unwrap().push(output_template.to_string());
        self.formats.lock().unwrap().push(format.to_string());
        if self.create_file {
            fs::write(output_template, b"saved video").map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

/// Video target as `run_acquire_stage` builds it (the pre-resolve result no longer
/// matters: the first pass decides).
fn video_target(
    env: &Env,
    law: &OutputLaw,
    settings: &AppSettings,
    source: &str,
) -> Result<Option<VideoTarget>, String> {
    video_target_for_job(law, settings, &env.out, "Channel", DATE, 1, source, "url")
}

fn kept_video_target(env: &Env, law: &OutputLaw, source: &str) -> VideoTarget {
    video_target(env, law, &video_settings(env), source)
        .unwrap()
        .expect("video is kept")
}

struct KeptVideo {
    /// `-o` of every second yt-dlp request.
    downloads: Vec<String>,
    /// `-f` of every second yt-dlp request.
    formats: Vec<String>,
    events: String,
    path: Option<PathBuf>,
}

/// The first yt-dlp pass left `files` in its work folder; run the "save video" step.
async fn keep_video(
    env: &Env,
    target: &VideoTarget,
    source: &str,
    files: &[&str],
    are_audio: bool,
) -> KeptVideo {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let work = env.root.join(format!("video-work-{nonce}"));
    fs::create_dir_all(&work).unwrap();
    let media: Vec<PathBuf> = files
        .iter()
        .map(|name| {
            let p = work.join(name);
            fs::write(&p, format!("first pass {name}")).unwrap();
            p
        })
        .collect();
    let (rec, sink) = recorder();
    let downloader = FakeDownloader::default();
    let path = pipeline::save_kept_video(
        Some((&sink, "job")),
        target,
        source,
        &media,
        are_audio,
        &CancellationToken::new(),
        &downloader,
    )
    .await;
    let events = rec.0.lock().unwrap().join("\n");
    KeptVideo {
        downloads: downloader.outputs.into_inner().unwrap(),
        formats: downloader.formats.into_inner().unwrap(),
        events,
        path,
    }
}

/// The output folder as yt-dlp templates spell it.
fn out_slash(env: &Env) -> String {
    env.out.to_string_lossy().replace('\\', "/")
}

#[tokio::test]
async fn save_video_for_a_non_youtube_channel_has_one_path_per_entry() {
    let env = Env::new("video-channel");
    let channel = "https://vimeo.com/channels/staffpicks";
    let target = kept_video_target(&env, &env.window(), channel);

    let kept = keep_video(&env, &target, channel, &["v2t-1.mp4", "v2t-2.mp4"], false).await;

    assert_eq!(kept.downloads.len(), 1, "{:?}", kept.downloads);
    assert!(
        kept.downloads[0].contains("%(id)s"),
        "one path for every entry: {:?}",
        kept.downloads
    );
}

/// D3: pre-resolve failed, the first pass gave one video — copy it, no second request.
#[tokio::test]
async fn one_first_pass_video_is_reused_without_a_second_request() {
    let env = Env::new("video-reuse");
    let channel = "https://vimeo.com/channels/staffpicks";
    let target = kept_video_target(&env, &env.window(), channel);

    let kept = keep_video(&env, &target, channel, &["v2t-1.mp4"], false).await;

    assert!(kept.downloads.is_empty(), "second request: {:?}", kept.downloads);
    assert_eq!(read(&env.out_file("Channel_2026-11-26.mp4")), "first pass v2t-1.mp4");
    assert_eq!(kept.path, Some(env.out_file("Channel_2026-11-26.mp4")));
    assert!(kept.events.contains("Reused downloaded video"), "{}", kept.events);
}

/// The first pass gave audio only: one second request, to one plain path.
#[tokio::test]
async fn first_pass_audio_downloads_the_video_to_one_free_name() {
    let env = Env::new("video-audio-first");
    let source = "https://vimeo.com/123";
    let target = kept_video_target(&env, &env.window(), source);

    let kept = keep_video(&env, &target, source, &["v2t-1.m4a"], true).await;

    assert_eq!(
        kept.downloads,
        [format!("{}/Channel_2026-11-26.mp4", out_slash(&env))]
    );
}

#[tokio::test]
async fn stalled_download_is_retried() {
    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt;
    #[cfg(windows)]
    use std::os::windows::process::ExitStatusExt;
    use std::process::{ExitStatus, Output};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct StalledTools {
        work: PathBuf,
        calls: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl pipeline::RemoteMediaTools for StalledTools {
        async fn download(&self, _: &crate::yt_dlp_args::YtDlpArgs) -> Result<Output, String> {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                fs::write(self.work.join("v2t-incomplete.webm"), b"partial").unwrap();
                return Err("yt-dlp stalled (no output for 120s)".into());
            }
            assert!(!self.work.join("v2t-incomplete.webm").exists());
            fs::write(self.work.join("v2t-NA-track.m4a"), b"audio").unwrap();
            Ok(Output { status: ExitStatus::from_raw(0), stdout: vec![], stderr: vec![] })
        }

        async fn lacks_audio(&self, _: &[PathBuf]) -> Result<bool, String> {
            Ok(false)
        }
    }

    let env = Env::new("stalled-retry");
    let tools = StalledTools { work: env.root.join("work"), calls: AtomicUsize::new(0) };
    fs::create_dir(&tools.work).unwrap();
    let pacing = crate::net_pacing::PacingConfig {
        min_interval: std::time::Duration::ZERO,
        jitter: std::time::Duration::ZERO,
        cooldown_on_429: std::time::Duration::ZERO,
        backoff_base: std::time::Duration::ZERO,
        backoff_max: std::time::Duration::ZERO,
        max_attempts: 2,
    };
    let result = pipeline::prepare_remote_media(
        "https://example.com/video", &tools.work, None, None,
        crate::yt_dlp_args::YtDlpConfigFiles::Ignore, None, None,
        &CancellationToken::new(), None, Some(&pacing), &tools,
        &FakeDownloader::default(),
    ).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(tools.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn stalled_download_obeys_attempt_limit_and_cancellation() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FailingTools {
        calls: AtomicUsize,
        error: &'static str,
        cancel: Option<CancellationToken>,
    }

    #[async_trait::async_trait]
    impl pipeline::RemoteMediaTools for FailingTools {
        async fn download(&self, _: &crate::yt_dlp_args::YtDlpArgs) -> Result<std::process::Output, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(cancel) = &self.cancel {
                cancel.cancel();
            }
            Err(self.error.to_string())
        }

        async fn lacks_audio(&self, _: &[PathBuf]) -> Result<bool, String> {
            panic!("download did not succeed")
        }
    }

    for (error, cancel_on_download, expected_calls, expected_error) in [
        ("yt-dlp stalled (no output for 120s)", false, 3, "yt-dlp stalled"),
        ("unexpected runner error", false, 1, "unexpected runner error"),
        ("yt-dlp stalled (no output for 120s)", true, 1, pipeline::JOB_CANCELLED_MSG),
    ] {
        let env = Env::new("stalled-retry-limit");
        let work = env.root.join("work");
        fs::create_dir(&work).unwrap();
        let cancel = CancellationToken::new();
        let tools = FailingTools {
            calls: AtomicUsize::new(0),
            error,
            cancel: cancel_on_download.then(|| cancel.clone()),
        };
        let pacing = crate::net_pacing::PacingConfig {
            min_interval: std::time::Duration::ZERO,
            jitter: std::time::Duration::ZERO,
            cooldown_on_429: std::time::Duration::ZERO,
            backoff_base: std::time::Duration::from_secs(1),
            backoff_max: std::time::Duration::from_secs(10),
            max_attempts: 3,
        };
        let result = pipeline::prepare_remote_media(
            "https://example.com/video", &work, None, None,
            crate::yt_dlp_args::YtDlpConfigFiles::Ignore, None, None, &cancel,
            None, Some(&pacing), &tools, &FakeDownloader::default(),
        ).await;
        assert!(result.unwrap_err().contains(expected_error));
        assert_eq!(tools.calls.load(Ordering::SeqCst), expected_calls);
        assert!(!work.exists());
    }
}

#[tokio::test]
async fn best_audio_retry_is_not_copied_as_video() {
    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt;
    #[cfg(windows)]
    use std::os::windows::process::ExitStatusExt;
    use std::process::{ExitStatus, Output};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct RetryTools {
        work: PathBuf,
        calls: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl pipeline::RemoteMediaTools for RetryTools {
        async fn download(&self, args: &crate::yt_dlp_args::YtDlpArgs) -> Result<Output, String> {
            let call = self.calls.fetch_add(1, Ordering::Relaxed);
            let (status, stderr) = match call {
                0 => {
                    assert!(args.iter().any(|arg| arg == "-x"), "{args:?}");
                    fs::write(self.work.join("v2t-NA-incomplete.webm"), b"partial").unwrap();
                    (
                        ExitStatus::from_raw(1),
                        b"ERROR: Postprocessing: unable to obtain file audio codec with ffprobe"
                            .to_vec(),
                    )
                }
                1 => {
                    assert!(
                        args.windows(2).any(|pair| pair == ["-f", "ba/b"]),
                        "{args:?}"
                    );
                    assert!(!args.iter().any(|arg| arg == "-x"), "{args:?}");
                    assert!(!self.work.join("v2t-NA-incomplete.webm").exists());
                    fs::write(self.work.join("v2t-NA-track.webm"), b"audio only").unwrap();
                    (ExitStatus::from_raw(0), Vec::new())
                }
                _ => panic!("unexpected extra first-pass request: {args:?}"),
            };
            Ok(Output {
                status,
                stderr,
                stdout: Vec::new(),
            })
        }

        async fn lacks_audio(&self, media: &[PathBuf]) -> Result<bool, String> {
            assert_eq!(media, [self.work.join("v2t-NA-track.webm")]);
            Ok(false)
        }
    }

    let env = Env::new("video-best-audio-retry");
    let source = "https://vimeo.com/123";
    let target = kept_video_target(&env, &env.window(), source);
    let tools = RetryTools {
        work: env.root.join("work"),
        calls: AtomicUsize::new(0),
    };
    fs::create_dir(&tools.work).unwrap();
    let (rec, sink) = recorder();
    let downloader = FakeDownloader {
        create_file: true,
        ..FakeDownloader::default()
    };

    let (_, are_audio, may_be_audio_only, kept) = pipeline::prepare_remote_media(
        source,
        &tools.work,
        None,
        None,
        crate::yt_dlp_args::YtDlpConfigFiles::Ignore,
        None,
        Some(&target),
        &CancellationToken::new(),
        Some((&sink, "job")),
        None,
        &tools,
        &downloader,
    )
    .await
    .unwrap();

    assert_eq!(tools.calls.load(Ordering::Relaxed), 2);
    assert!(!are_audio);
    assert!(may_be_audio_only);
    let events = rec.0.lock().unwrap().join("\n");
    assert_eq!(
        downloader.outputs.into_inner().unwrap(),
        [format!("{}/Channel_2026-11-26.mp4", out_slash(&env))],
        "must download video: {events}"
    );
    assert_eq!(kept, Some(env.out_file("Channel_2026-11-26.mp4")));
    assert_eq!(read(&kept.unwrap()), "saved video");
    assert!(!env.out_file("Channel_2026-11-26.webm").exists());
}

#[tokio::test]
async fn saved_video_path_is_available_for_brief_after_audio_first_pass() {
    let env = Env::new("video-audio-brief");
    let source = "https://vimeo.com/123";
    let target = kept_video_target(&env, &env.window(), source);
    let downloader = FakeDownloader {
        create_file: true,
        ..FakeDownloader::default()
    };
    let saved = pipeline::save_kept_video(
        None,
        &target,
        source,
        &[env.root.join("audio.m4a")],
        true,
        &CancellationToken::new(),
        &downloader,
    )
    .await;
    assert_eq!(saved, Some(env.out_file("Channel_2026-11-26.mp4")));
    assert!(saved.unwrap().is_file());
}

#[tokio::test]
async fn save_video_does_not_overwrite_a_foreign_file() {
    let env = Env::new("video-foreign");
    let foreign = env.out_file("Channel_2026-11-26.mp4");
    fs::write(&foreign, b"their video").unwrap();
    let source = "https://www.youtube.com/watch?v=abc";
    let target = kept_video_target(&env, &env.window(), source);

    let kept = keep_video(&env, &target, source, &["v2t-abc.mp4"], false).await;

    assert!(kept.downloads.is_empty(), "{:?}", kept.downloads);
    assert_eq!(read(&foreign), "their video");
    assert_eq!(
        read(&env.out_file("Channel_2026-11-26 (2).mp4")),
        "first pass v2t-abc.mp4"
    );
}

/// Writes what an interrupted yt-dlp leaves behind, then gets stopped.
struct StoppedDownloader;

#[async_trait::async_trait]
impl VideoDownloader for StoppedDownloader {
    async fn download(
        &self,
        _: Option<(&SinkHandle, &str)>,
        _: &str,
        output_template: &str,
        _: &str,
        cancel: &CancellationToken,
    ) -> Result<(), String> {
        let stem = output_template.trim_end_matches(".mp4");
        for left in [
            format!("{output_template}.part"),
            format!("{stem}.f137.mp4.part"),
            format!("{stem}.fhls-950.mp4.part"),
            format!("{output_template}.ytdl"),
        ] {
            fs::write(left, b"half").map_err(|e| e.to_string())?;
        }
        cancel.cancel();
        Err(pipeline::JOB_CANCELLED_MSG.to_string())
    }
}

#[tokio::test]
async fn a_stopped_video_download_leaves_no_partial_files() {
    let env = Env::new("video-stopped");
    let foreign = env.out_file("Other.mp4.part");
    let older = env.out_file("Channel_2026-11-26.f22.mp4.part");
    fs::write(&foreign, b"their part").unwrap();
    fs::write(&older, b"was here before").unwrap();
    let source = "https://www.youtube.com/watch?v=abc";
    let target = kept_video_target(&env, &env.window(), source);

    pipeline::save_kept_video(
        None,
        &target,
        source,
        &[env.root.join("v2t-abc.m4a")],
        true,
        &CancellationToken::new(),
        &StoppedDownloader,
    )
    .await;

    for name in [
        "Channel_2026-11-26.mp4.part",
        "Channel_2026-11-26.f137.mp4.part",
        "Channel_2026-11-26.fhls-950.mp4.part",
        "Channel_2026-11-26.mp4.ytdl",
    ] {
        assert!(!env.out_file(name).exists(), "{name} was left behind");
    }
    assert_eq!(read(&foreign), "their part");
    assert_eq!(read(&older), "was here before");
}

/// A killed yt-dlp may hold its `.part` open for a moment longer.
#[cfg(windows)]
struct SlowToExitDownloader;

#[cfg(windows)]
#[async_trait::async_trait]
impl VideoDownloader for SlowToExitDownloader {
    async fn download(
        &self,
        _: Option<(&SinkHandle, &str)>,
        _: &str,
        output_template: &str,
        _: &str,
        cancel: &CancellationToken,
    ) -> Result<(), String> {
        use std::os::windows::fs::OpenOptionsExt;

        let part = format!("{output_template}.part");
        let held = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(0)
            .open(part)
            .map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            drop(held);
        });
        cancel.cancel();
        Err(pipeline::JOB_CANCELLED_MSG.to_string())
    }
}

#[cfg(windows)]
#[tokio::test]
async fn a_partial_file_still_held_open_is_removed_once_released() {
    let env = Env::new("video-stopped-held");
    let source = "https://www.youtube.com/watch?v=abc";
    let target = kept_video_target(&env, &env.window(), source);

    pipeline::save_kept_video(
        None,
        &target,
        source,
        &[env.root.join("v2t-abc.m4a")],
        true,
        &CancellationToken::new(),
        &SlowToExitDownloader,
    )
    .await;

    assert!(!env.out_file("Channel_2026-11-26.mp4.part").exists());
}

/// D2: the copy keeps the extension of the first pass; a foreign file with that
/// extension is not overwritten.
#[tokio::test]
async fn reused_video_does_not_overwrite_a_foreign_file_of_its_extension() {
    let env = Env::new("video-foreign-webm");
    let foreign = env.out_file("Channel_2026-11-26.webm");
    fs::write(&foreign, b"their webm").unwrap();
    let source = "https://www.youtube.com/watch?v=abc";
    let target = kept_video_target(&env, &env.window(), source);

    keep_video(&env, &target, source, &["v2t-abc.webm"], false).await;

    assert_eq!(read(&foreign), "their webm", "foreign .webm overwritten");
    assert_eq!(
        read(&env.out_file("Channel_2026-11-26 (2).webm")),
        "first pass v2t-abc.webm"
    );
}

/// D2: a file that appears after the job started (the download takes minutes) is
/// not overwritten either.
#[tokio::test]
async fn reused_video_does_not_overwrite_a_file_that_appeared_during_the_job() {
    let env = Env::new("video-appeared");
    let source = "https://www.youtube.com/watch?v=abc";
    let target = kept_video_target(&env, &env.window(), source);
    let foreign = env.out_file("Channel_2026-11-26.mp4");
    fs::write(&foreign, b"saved by the user meanwhile").unwrap();

    keep_video(&env, &target, source, &["v2t-abc.mp4"], false).await;

    assert_eq!(read(&foreign), "saved by the user meanwhile");
    assert_eq!(
        read(&env.out_file("Channel_2026-11-26 (2).mp4")),
        "first pass v2t-abc.mp4"
    );
}

/// A video name that cannot be planned is a logged warning, not a failed job.
#[tokio::test]
async fn video_name_failure_does_not_fail_the_job() {
    let env = Env::new("video-plan-fails");
    let mut settings = env.settings("{title}/{date}.{ext}");
    settings.keep_downloaded_video = true;
    // A file where the video subfolder should be: the folder cannot be created.
    fs::write(env.out_file("Channel"), b"not a folder").unwrap();
    let source = "https://vimeo.com/123";

    let target = video_target(&env, &env.window(), &settings, source);
    assert!(
        target.is_ok(),
        "video naming failed the job: {:?}",
        target.as_ref().err()
    );

    if let Some(target) = target.unwrap() {
        let kept = keep_video(&env, &target, source, &["v2t-1.mp4"], false).await;
        assert!(kept.events.contains("Could not save video"), "{}", kept.events);
    }
    assert_eq!(read(&env.out_file("Channel")), "not a folder");
}

#[tokio::test]
async fn youtube_playlist_video_keeps_the_per_entry_template() {
    let env = Env::new("video-yt-playlist");
    let source = "https://www.youtube.com/playlist?list=PL1";
    let expected = output_template::video_yt_dlp_output_template(
        &env.out,
        "{title}_{date}.{ext}",
        "Channel",
        DATE,
        1,
        source,
        true,
    )
    .unwrap();
    let target = kept_video_target(&env, &env.window(), source);

    // One request with a path per entry, whatever the first pass produced.
    for (files, are_audio) in [(["v2t-1.m4a"], true), (["v2t-1.mp4"], false)] {
        let kept = keep_video(&env, &target, source, &files, are_audio).await;
        assert_eq!(kept.downloads, [expected.clone()]);
        assert_eq!(kept.formats, [pipeline::YT_DLP_VIDEO_FORMAT_720]);
    }
}

// ── Required: resume, no new names ──────────────────────────────────────────

#[test]
fn window_resume_of_the_same_source_skips_finished_tracks() {
    let env = Env::new("resume");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.export_webvtt = true;
    settings.keep_media_info = true;
    let url = "https://www.youtube.com/playlist?list=PL1";
    let first: Vec<Track> = (1..=2)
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
        "browser-resume-skipped",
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
    output_names::release_job_claims("browser-resume-skipped");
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
        "browser-template",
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
    output_names::release_job_claims("browser-template");

    save_url_audio(&env, &env.window(), &settings, "Pod", "https://example.com/p", b"pod").await;
    assert_eq!(read(&env.out_file("Pod_2026-11-26.m4a")), "pod");

    let watch = "https://www.youtube.com/watch?v=abc";
    let video = kept_video_target(&env, &env.window(), watch);
    let kept = keep_video(&env, &video, watch, &["v2t-abc.mp4"], false).await;
    assert!(kept.downloads.is_empty(), "{:?}", kept.downloads);
    assert_eq!(read(&env.out_file("Channel_2026-11-26.mp4")), "first pass v2t-abc.mp4");
}

#[test]
fn two_reservations_at_once_get_different_names() {
    let env = Env::new("race");
    let settings = env.settings("{title}_{date}.{ext}");
    let law = env.window();
    const N: usize = 8;
    let barrier = Barrier::new(N);
    // Every job keeps its plan (it is still running) until all have planned.
    let plans: Vec<TranscriptPlan> = std::thread::scope(|scope| {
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
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let names: Vec<&PathBuf> = plans.iter().map(|p| &p.names.txt).collect();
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
        "browser-free-name",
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
        "browser-free-name",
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
fn browser_finish_cannot_overwrite_another_job_after_releasing_its_name() {
    let env = Env::new("browser-released");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.export_webvtt = true;
    let registry = JobCancelRegistry::default();
    let sink = quiet();
    let acquire = |job_id: &str, source: &str| {
        let cancel = registry.register_job(&format!("{job_id}:acquire"));
        let tracks = prepare_browser_tracks(
            &env.window(),
            &sink,
            job_id,
            &settings,
            &env.out,
            "Talk",
            DATE,
            1,
            source,
            &[format!("{job_id}.wav")],
            &cancel,
        )
        .unwrap();
        crate::finish_acquire_job(
            crate::artifact::StageSlot::register(&registry, job_id, ":acquire"),
            &registry,
            job_id,
            &Ok(AcquireOutcome::BrowserPrepared {
                tracks: tracks.clone(),
                work_dir: String::new(),
                delete_audio_after: false,
                language: None,
                whisper_model_id: "base".into(),
                export_webvtt: true,
            }),
        );
        tracks
    };
    let finish = |job_id: &str, tracks: &[BrowserTrackInfo], text| {
        registry.ensure_browser_stage(job_id);
        let result = finish_browser_queue_job_with_sink(
            &sink,
            &registry,
            job_id,
            tracks,
            &[timed(text)],
            "",
            false,
            &env.out,
            true,
        );
        crate::finish_browser_slot(&registry, job_id);
        result
    };

    let a = acquire("browser-released-a", "https://example.com/a");
    crate::finish_browser_slot(&registry, "browser-released-a");
    let b = acquire("browser-released-b", "https://example.com/b");
    assert_eq!(a[0].transcript_path, b[0].transcript_path);
    let begin = |job_id, source, tracks: &[BrowserTrackInfo]| {
        begin_browser_queue_job(
            &env.window(),
            &sink,
            &registry,
            job_id,
            1,
            source,
            "Talk",
            DATE,
            &settings,
            tracks,
        )
        .unwrap()
    };
    assert!(begin("browser-released-b", "https://example.com/b", &b).is_none());
    finish("browser-released-b", &b, "B").unwrap();
    let b_files = snapshot(&env);
    assert_eq!(b_files.len(), 2);

    let stale = finish("browser-released-a", &a, "A");
    assert_eq!(snapshot(&env), b_files, "stale finish changed job B's files");
    assert!(stale.is_err(), "stale finish must not report success");

    let replanned = begin("browser-released-a", "https://example.com/a", &a)
        .expect("retry must replan released names");
    let result = finish("browser-released-a", &replanned, "A").unwrap();
    assert_eq!(
        PathBuf::from(result.transcript_path),
        env.out_file("Talk_2026-11-26 (2).txt")
            .canonicalize()
            .unwrap()
    );
    assert_eq!(read(&env.out_file("Talk_2026-11-26 (2).txt")), "[00:00:00] A");
    assert!(read(&env.out_file("Talk_2026-11-26 (2).vtt")).ends_with("\nA\n"));
    for (name, contents) in b_files {
        assert_eq!(read(&env.out_file(&name)), contents);
    }
}

#[test]
fn multi_track_job_renames_only_the_taken_track() {
    let env = Env::new("multi");
    let settings = env.settings("{title}_{date}.txt");
    let t1 = env.out_file("Show_2026-11-26_t1.txt");
    write_transcript_pair(&t1, &timed("other show"), false).unwrap();
    write_info(&t1, "https://example.com/other-playlist", 1, 3, false);
    let url = "https://www.youtube.com/playlist?list=PL9";

    let plans: Vec<Track> = (1..=2)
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

// ── Rework: own results under any name (D1) ─────────────────────────────────

/// (a) B was saved as "(2)" next to a foreign file; the foreign file is gone.
#[test]
fn own_result_under_a_new_name_is_done_after_the_foreign_file_is_gone() {
    let env = Env::new("d1-a");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.export_webvtt = true;
    let foreign = env.out_file("Talk_2026-11-26.txt");
    fs::write(&foreign, "user notes").unwrap();
    let url = "https://example.com/b";
    let first = asr_track(&env, &env.window(), &settings, "Talk", url, 1, 1, "text B");
    assert_eq!(first.names.txt, env.out_file("Talk_2026-11-26 (2).txt"));
    fs::remove_file(&foreign).unwrap();
    env.restart();

    let again = asr_track(&env, &env.window(), &settings, "Talk", url, 1, 1, "paid again");

    assert!(again.skip, "own result in (2) transcribed again");
    assert_eq!(again.names, first.names);
    assert!(!foreign.exists(), "a second copy was written under the template name");
}

/// (b) A held the template name and failed without writing; B went to "(2)".
#[test]
fn own_result_is_done_after_a_failed_job_freed_the_template_name() {
    let env = Env::new("d1-b");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.export_webvtt = true;
    let a = plan_track(&env, &env.window(), &settings, "Talk", "https://example.com/a", 1, 1);
    let url = "https://example.com/b";
    let b = asr_track(&env, &env.window(), &settings, "Talk", url, 1, 1, "text B");
    assert_eq!(b.names.txt, env.out_file("Talk_2026-11-26 (2).txt"));
    drop(a);
    env.restart();

    let again = asr_track(&env, &env.window(), &settings, "Talk", url, 1, 1, "paid again");

    assert!(again.skip, "own result in (2) transcribed again");
    assert_eq!(again.names, b.names);
    assert!(!env.out_file("Talk_2026-11-26.txt").exists());
}

/// (c) Template without `{ext}`, dotted titles, no WebVTT: A held the absent
/// `Ep.vtt` while B planned, so B went to "(2)".
#[test]
fn dotted_title_result_under_a_new_name_is_done_after_restart() {
    let env = Env::new("d1-c");
    let settings = env.settings("{title}");
    let a = plan_track(&env, &env.window(), &settings, "Ep. 6", "https://example.com/6", 1, 1);
    let url = "https://example.com/5";
    let b = asr_track(&env, &env.window(), &settings, "Ep. 5", url, 1, 1, "five");
    assert_eq!(b.names.txt, env.out_file("Ep. 5 (2).txt"));
    finish_track(a, &settings, "https://example.com/6", 1, 1, "six");
    env.restart();

    let again = asr_track(&env, &env.window(), &settings, "Ep. 5", url, 1, 1, "paid again");

    assert!(again.skip, "own result in (2) transcribed again");
    assert_eq!(again.names, b.names);
    assert!(!env.out_file("Ep. 5").exists());
}

/// (d) A is finished; after a restart B holds the absent `Ep.vtt` while A runs again.
#[test]
fn finished_result_is_done_while_another_job_holds_an_absent_sibling() {
    let env = Env::new("d1-d");
    let settings = env.settings("{title}");
    let url = "https://example.com/6";
    let a = asr_track(&env, &env.window(), &settings, "Ep. 6", url, 1, 1, "six");
    assert_eq!(a.names.txt, env.out_file("Ep. 6"));
    let text = read(&a.names.txt);
    env.restart();
    let _b_running = plan_track(&env, &env.window(), &settings, "Ep. 5", "https://example.com/5", 1, 1);

    let again = asr_track(&env, &env.window(), &settings, "Ep. 6", url, 1, 1, "paid again");

    assert!(again.skip, "finished result transcribed again");
    assert_eq!(again.names, a.names);
    assert_eq!(read(&a.names.txt), text);
}

/// Subtitles: an own result under "(2)" is kept as is after the foreign file is gone.
#[test]
fn own_subtitles_under_a_new_name_are_kept_after_restart() {
    let env = Env::new("d1-subs");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.export_webvtt = true;
    settings.keep_srt = true;
    let foreign = env.out_file("Clip_2026-11-26.txt");
    fs::write(&foreign, "user notes").unwrap();
    let url = "https://www.youtube.com/watch?v=mine";
    let first = subtitles(&env, &env.window(), &quiet(), &settings, "Clip", url, "subs text");
    assert_eq!(
        first.file_name().unwrap().to_string_lossy(),
        "Clip_2026-11-26 (2).txt"
    );
    fs::write(&first, "subs text, corrected by hand").unwrap();
    fs::remove_file(&foreign).unwrap();
    env.restart();
    let before = snapshot(&env);

    let (rec, sink) = recorder();
    let second = subtitles(&env, &env.window(), &sink, &settings, "Clip", url, "subs text");

    assert_eq!(second, first);
    assert_eq!(snapshot(&env), before, "subtitles written again");
    let events = rec.0.lock().unwrap().join("\n");
    assert!(events.contains("already done"), "{events}");
}

// ── Rework: the owner is recorded only after the file is written ────────────

#[test]
fn failed_job_does_not_own_a_file_the_user_saves_later() {
    let env = Env::new("owner-after-write");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.export_webvtt = true;
    let src = env.local_source("talk.mp3");
    // The job planned its name and failed before writing anything.
    drop(plan_track(&env, &env.window(), &settings, "Talk", &src, 1, 1));
    env.restart();
    let user = env.out_file("Talk_2026-11-26.txt");
    fs::write(&user, "user notes").unwrap();

    let again = asr_track(&env, &env.window(), &settings, "Talk", &src, 1, 1, "new text");

    assert_eq!(read(&user), "user notes", "the user's file was taken as the job's own");
    assert_ne!(again.names.txt, user);
}

#[test]
fn failed_job_releases_its_name() {
    let env = Env::new("owner-release");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.export_webvtt = true;
    drop(plan_track(&env, &env.window(), &settings, "Talk", "https://example.com/a", 1, 1));

    let b = asr_track(&env, &env.window(), &settings, "Talk", "https://example.com/b", 1, 1, "B");

    assert_eq!(b.names.txt, env.out_file("Talk_2026-11-26.txt"));
}

#[tokio::test]
async fn stopped_audio_save_does_not_own_a_file_the_user_saves_later() {
    let env = Env::new("owner-audio");
    let stopped = FakeFfmpeg {
        body: b"frag",
        outcome: Err(pipeline::JOB_CANCELLED_MSG.to_string()),
    };
    save_local_video_audio(&env, &env.window(), &stopped).await;
    env.restart();
    let user = env.out_file("talk_2026-11-26.mp3");
    fs::write(&user, b"user audio").unwrap();

    let ok = FakeFfmpeg {
        body: b"complete audio",
        outcome: Ok(()),
    };
    save_local_video_audio(&env, &env.window(), &ok).await;

    assert_eq!(read(&user), "user audio");
    assert_eq!(read(&env.out_file("talk_2026-11-26 (2).mp3")), "complete audio");
}

/// Writes the output like ffmpeg, while the user saves a file under the final name.
struct IntruderFfmpeg {
    intruder: PathBuf,
}

#[async_trait::async_trait]
impl FfmpegRun for IntruderFfmpeg {
    async fn run(&self, _: &Path, args: &[String], _: &CancellationToken) -> Result<(), String> {
        fs::write(Path::new(args.last().expect("output argument")), b"complete audio").unwrap();
        fs::write(&self.intruder, b"saved by the user meanwhile").unwrap();
        Ok(())
    }
}

#[tokio::test]
async fn audio_file_that_appears_while_ffmpeg_runs_is_not_overwritten() {
    let env = Env::new("audio-intruder");
    let intruder = env.out_file("talk_2026-11-26.mp3");

    save_local_video_audio(
        &env,
        &env.window(),
        &IntruderFfmpeg {
            intruder: intruder.clone(),
        },
    )
    .await;

    assert_eq!(read(&intruder), "saved by the user meanwhile");
    assert_eq!(read(&env.out_file("talk_2026-11-26 (2).mp3")), "complete audio");
}

// ── Rework: the temp audio name does not depend on the title ────────────────

#[tokio::test]
async fn long_title_audio_is_saved() {
    let env = Env::new("audio-long");
    let template = "{title}_{source}.{ext}";
    let mut settings = env.settings(template);
    settings.keep_downloaded_audio = true;
    let title = "T".repeat(120);
    let source = format!("https://example.com/{}", "a".repeat(100));
    let name =
        output_template::audio_filename_for_job(template, &title, DATE, 1, 1, 1, &source, "m4a");
    assert!(name.len() > 230 && name.len() < 255, "{} chars", name.len());

    save_url_audio(&env, &env.window(), &settings, &title, &source, b"long audio").await;

    let saved = env.out_file(&name);
    assert!(saved.is_file(), "audio with a long name not saved");
    assert_eq!(read(&saved), "long audio");
    assert_eq!(env.out_names(), [name], "temp file left behind");
}

// ── Rework: the same video by another link is the same source ───────────────

#[test]
fn same_video_by_another_link_is_already_done() {
    let env = Env::new("same-video");
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.export_webvtt = true;
    let first = asr_track(
        &env,
        &env.window(),
        &settings,
        "Talk",
        "https://youtu.be/abc123XYZ_-?si=share1",
        1,
        1,
        "paid once",
    );

    for link in [
        "https://www.youtube.com/watch?v=abc123XYZ_-&feature=share",
        "https://youtube.com/shorts/abc123XYZ_-",
        "https://m.youtube.com/watch?v=abc123XYZ_-&utm_source=chat#t=10",
        " https://youtu.be/abc123XYZ_- ",
    ] {
        let again = asr_track(&env, &env.window(), &settings, "Talk", link, 1, 1, "paid twice");
        assert!(again.skip, "{link} transcribed again");
        assert_eq!(again.names, first.names, "{link}");
    }
    assert_eq!(env.out_names(), ["Talk_2026-11-26.txt", "Talk_2026-11-26.vtt"]);
}

#[test]
fn tracking_parameters_do_not_make_another_source() {
    let env = Env::new("tracking");
    let settings = env.settings("{title}_{date}.{ext}");
    let first = asr_track(
        &env,
        &env.window(),
        &settings,
        "Talk",
        "https://vimeo.com/123?utm_source=newsletter&utm_medium=mail&fbclid=XYZ#t=5",
        1,
        1,
        "paid once",
    );

    let again = asr_track(&env, &env.window(), &settings, "Talk", "https://vimeo.com/123", 1, 1, "x");

    assert!(again.skip);
    assert_eq!(again.names, first.names);
}

#[test]
fn different_videos_and_lists_stay_different_sources() {
    for (a, b) in [
        ("https://youtu.be/abc", "https://www.youtube.com/watch?v=abd"),
        (
            "https://www.youtube.com/playlist?list=PL1",
            "https://www.youtube.com/playlist?list=PL2",
        ),
        (
            "https://www.youtube.com/watch?v=abc",
            "https://www.youtube.com/watch?v=abc&list=PL1",
        ),
        ("https://example.com/watch?id=1", "https://example.com/watch?id=2"),
        ("https://example.com/a?si=1", "https://example.com/b?si=1"),
    ] {
        let env = Env::new("different-videos");
        let settings = env.settings("{title}_{date}.{ext}");
        let first = asr_track(&env, &env.window(), &settings, "Talk", a, 1, 1, "text A");

        let second = asr_track(&env, &env.window(), &settings, "Talk", b, 1, 1, "text B");

        assert!(!second.skip, "{b} reported as done with the text of {a}");
        assert_ne!(second.names, first.names, "{a} / {b}");
        assert_eq!(read(&first.names.txt), "text A");
    }
}

#[test]
fn old_result_whose_info_names_the_same_video_by_another_link_is_done() {
    let env = Env::new("info-same-video");
    let settings = env.settings("{title}_{date}.{ext}");
    let txt = env.out_file("Talk_2026-11-26.txt");
    write_transcript_pair(&txt, &timed("old text"), false).unwrap();
    write_info(&txt, "https://youtu.be/abc?si=x1", 1, 1, false);

    let same = asr_track(&env, &env.window(), &settings, "Talk", "https://www.youtube.com/watch?v=abc", 1, 1, "new");

    assert!(same.skip, "same video by another link transcribed again");
    assert_eq!(same.names.txt, txt);
    assert_eq!(read(&txt), "old text");

    let other = asr_track(&env, &env.window(), &settings, "Talk", "https://www.youtube.com/watch?v=abd", 1, 1, "B");
    assert!(!other.skip, "another video reported as done");
    assert_eq!(read(&txt), "old text");
}

#[test]
fn registry_does_not_store_links() {
    let env = Env::new("registry-hash");
    let settings = env.settings("{title}_{date}.{ext}");
    let link = "https://example.com/watch?v=1&token=SECRET-123";

    asr_track(&env, &env.window(), &settings, "Talk", link, 1, 1, "text");

    let text = env.registry_text();
    assert!(text.contains("talk_2026-11-26.txt") || text.contains("Talk_2026-11-26.txt"), "nothing recorded: {text}");
    assert!(
        !text.contains("SECRET-123") && !text.contains("example.com"),
        "the registry keeps the link: {text}"
    );
}

// ── Rework 2: early "already done" only for a source that is one track ──────

fn fake_subtitle_yt_dlp(env: &Env, fail_metadata: bool, multiple: bool) -> PathBuf {
    #[cfg(windows)]
    let (name, script) = ("fake-yt-dlp.cmd", r#"@echo off
setlocal
rem %0 moves with shift, so the folder is kept first.
set "HERE=%~dp0"
:args
if "%~1"=="" exit /b 2
if "%~1"=="--flat-playlist" goto metadata
if "%~1"=="--dump-json" goto probe
if "%~1"=="--write-subs" goto subs
if "%~1"=="-f" goto audio
shift
goto args
:audio
if "%~1"=="" exit /b 2
if "%~1"=="-o" goto save
shift
goto audio
:save
>>"%HERE%audio-calls.txt" echo asked
echo [download] 100.0%% of 1.00KiB in 00:00:01
for %%F in ("%~2") do copy /y "%HERE%sound.wav" "%%~dpFaudio.wav" >nul
exit /b %errorlevel%
:metadata
echo {"_type":"playlist","entries":[{"id":"one"},{"id":"two"}]}
exit /b 0
:probe
echo {"id":"one","title":"First","subtitles":{"en":[{"ext":"srt"}]}}
echo {"id":"two","subtitles":{"en":[{"ext":"srt"}]}}
exit /b 0
:subs
if "%~1"=="" exit /b 2
if "%~1"=="-o" goto write
shift
goto subs
:write
for %%F in ("%~2") do (
  >"%%~dpFv2t-subs.en.srt" echo 1
  >>"%%~dpFv2t-subs.en.srt" echo 00:00:00,000 --^> 00:00:01,000
  >>"%%~dpFv2t-subs.en.srt" echo First video
)
exit /b 0
"#);
    #[cfg(unix)]
    let (name, script) = ("fake-yt-dlp", r#"#!/bin/sh
while [ "$#" -gt 0 ]; do
  case "$1" in
    --flat-playlist) echo '{"_type":"playlist","entries":[{"id":"one"},{"id":"two"}]}'; exit 0 ;;
    --dump-json) echo '{"id":"one","title":"First","subtitles":{"en":[{"ext":"srt"}]}}'; echo '{"id":"two","subtitles":{"en":[{"ext":"srt"}]}}'; exit 0 ;;
    --write-subs) shift; break ;;
    -f)
      echo asked >> "$(dirname "$0")/audio-calls.txt"
      echo '[download] 100.0% of 1.00KiB in 00:00:01'
      while [ "$#" -gt 0 ]; do
        if [ "$1" = "-o" ]; then
          cp "$(dirname "$0")/sound.wav" "$(dirname "$2")/audio.wav"
          exit $?
        fi
        shift
      done
      exit 2 ;;
  esac
  shift
done
while [ "$#" -gt 0 ]; do
  if [ "$1" = "-o" ]; then
    printf '1\n00:00:00,000 --> 00:00:01,000\nFirst video\n' > "$(dirname "$2")/v2t-subs.en.srt"
    exit 0
  fi
  shift
done
exit 2
"#);
    let path = env.root.join(name);
    #[cfg(windows)]
    let script = if fail_metadata {
        script.replace(
            "echo {\"_type\":\"playlist\",\"entries\":[{\"id\":\"one\"},{\"id\":\"two\"}]}",
            "exit /b 1",
        )
    } else {
        script.to_string()
    };
    #[cfg(unix)]
    let script = if fail_metadata {
        script.replace(
            "echo '{\"_type\":\"playlist\",\"entries\":[{\"id\":\"one\"},{\"id\":\"two\"}]}'",
            "exit 1",
        )
    } else {
        script.to_string()
    };
    #[cfg(windows)]
    let script = if multiple {
        script
    } else {
        script.replace("echo {\"id\":\"two\",\"subtitles\":{\"en\":[{\"ext\":\"srt\"}]}}\n", "")
    };
    #[cfg(unix)]
    let script = if multiple {
        script
    } else {
        script.replace(
            "echo '{\"id\":\"two\",\"subtitles\":{\"en\":[{\"ext\":\"srt\"}]}}'; ",
            "",
        )
    };
    fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

#[tokio::test]
async fn resolved_channel_with_two_videos_must_not_finish_from_first_subtitle() {
    let env = Env::new("subs-channel");
    let yt = fake_subtitle_yt_dlp(&env, false, true);
    let mut settings = env.settings("{title}.{ext}");
    settings.use_subtitles_when_available = true;
    settings.subtitle_priority_langs = vec!["en".into()];
    let cancel = CancellationToken::new();
    for source in [
        "https://www.youtube.com/@channel/videos",
        "https://vimeo.com/showcase/123",
    ] {
        let meta = yt_dlp_metadata::resolve_playlist_metadata(
            &yt, source, None, None, settings.yt_dlp_config_files(), &cancel, None, None,
        ).await.unwrap();
        assert_eq!(meta.info.entries.as_ref().unwrap().len(), 2);
        let outcome = try_resolved_subs_fast_path(
            &env.window(), &quiet(), "channel", 1, source, "url", "Channel", DATE,
            &settings, &env.out, yt.to_str(), Some(&meta.info), &cancel, None, None,
            &mut None,
        ).await.unwrap();
        assert!(outcome.is_none(), "{source} incorrectly completed with only the first video: {outcome:?}");
    }
    assert!(env.out_names().is_empty());
}

#[tokio::test]
async fn single_video_still_completes_from_manual_subtitles() {
    let env = Env::new("subs-single");
    let yt = fake_subtitle_yt_dlp(&env, false, false);
    let source = "https://www.youtube.com/watch?v=one";
    let mut settings = env.settings("{title}.{ext}");
    settings.use_subtitles_when_available = true;
    settings.subtitle_priority_langs = vec!["en".into()];
    let outcome = try_resolved_subs_fast_path(
        &env.window(), &quiet(), "single", 1, source, "url", "Video", DATE,
        &settings, &env.out, yt.to_str(), None, &CancellationToken::new(), None, None,
            &mut None,
    ).await.unwrap();
    let Some(ProcessQueueItemOutcome::Done { transcript_path, .. }) = outcome else {
        panic!("single video did not use subtitles");
    };
    assert!(read(Path::new(&transcript_path)).contains("First video"));
}

#[tokio::test]
async fn unresolved_ambiguous_urls_do_not_use_subtitles() {
    let env = Env::new("subs-unresolved");
    let yt = fake_subtitle_yt_dlp(&env, true, true);
    let mut settings = env.settings("{title}.{ext}");
    settings.use_subtitles_when_available = true;
    settings.subtitle_priority_langs = vec!["en".into()];
    let cancel = CancellationToken::new();
    for source in [
        "https://www.youtube.com/@channel/videos",
        "https://vimeo.com/showcase/123",
        "https://example.com/youtube.com/watch?v=one",
    ] {
        let meta = yt_dlp_metadata::resolve_playlist_metadata(
            &yt, source, None, None, settings.yt_dlp_config_files(), &cancel, None, None,
        ).await;
        assert!(meta.is_err(), "metadata should fail for {source}");
        let outcome = try_resolved_subs_fast_path(
            &env.window(), &quiet(), "unresolved", 1, source, "url", "Channel", DATE,
            &settings, &env.out, yt.to_str(), None, &cancel, None, None,
            &mut None,
        ).await.unwrap();
        assert!(outcome.is_none(), "unresolved {source} completed: {outcome:?}");
    }
    assert!(env.out_names().is_empty());
}

#[tokio::test]
async fn resolved_single_entry_and_single_video_metadata_can_use_subtitles() {
    for json in [
        r#"{"entries":[{"id":"one"}]}"#,
        r#"{"id":"one","title":"Video"}"#,
    ] {
        let env = Env::new("subs-resolved-one");
        let yt = fake_subtitle_yt_dlp(&env, false, false);
        let source = "https://example.com/video";
        let mut settings = env.settings("{title}.{ext}");
        settings.use_subtitles_when_available = true;
        settings.subtitle_priority_langs = vec!["en".into()];
        let meta = yt_dlp_metadata::parse_playlist_info(json).unwrap();
        let outcome = try_resolved_subs_fast_path(
            &env.window(), &quiet(), "resolved-one", 1, source, "url", "Video", DATE,
            &settings, &env.out, yt.to_str(), Some(&meta), &CancellationToken::new(), None, None,
            &mut None,
        ).await.unwrap();
        assert!(matches!(outcome, Some(ProcessQueueItemOutcome::Done { .. })), "{outcome:?}");
    }
}

/// Runs the subtitle fast path as `run_acquire_stage` does; yt-dlp does not
/// exist, so anything past the early check falls through (`Ok(None)`).
async fn subs_fast_path(
    env: &Env,
    sink: &SinkHandle,
    settings: &AppSettings,
    label: &str,
    source: &str,
) -> Result<Option<ProcessQueueItemOutcome>, String> {
    let missing_yt_dlp = env.root.join("tools").join("no-such-yt-dlp.exe");
    try_subs_fast_path(
        &env.window(),
        sink,
        "job",
        1,
        source,
        label,
        DATE,
        settings,
        &env.out,
        &missing_yt_dlp,
        &CancellationToken::new(),
        None,
        None,
            &mut None,
    )
    .await
}

#[tokio::test]
async fn early_check_does_not_finish_a_list_with_only_track_one_done() {
    for source in [
        "https://vimeo.com/showcase/1",
        "https://www.tiktok.com/@user",
        "https://www.youtube.com/watch?v=abc&list=PL1",
        "https://www.youtube.com/watch_videos?video_ids=abc,abd",
    ] {
        let env = Env::new("subs-early-list");
        let mut settings = env.settings("{title}_{track}.{ext}");
        settings.use_subtitles_when_available = true;
        let one = asr_track(&env, &env.window(), &settings, "Show", source, 1, 3, "track one");
        assert!(!one.skip);

        let outcome = subs_fast_path(&env, &quiet(), &settings, "Show", source).await;

        assert!(
            matches!(outcome, Ok(None)),
            "{source}: tracks 2..3 would never be transcribed: {outcome:?}"
        );
        assert_eq!(read(&one.names.txt), "track one");
    }
}

#[tokio::test]
async fn early_check_keeps_the_edited_subtitles_of_one_video() {
    let env = Env::new("subs-early-single");
    let mut settings = env.settings("{title}_{track}.{ext}");
    settings.use_subtitles_when_available = true;
    settings.export_webvtt = true;
    let url = "https://www.youtube.com/watch?v=mine";
    let first = subtitles(&env, &env.window(), &quiet(), &settings, "Clip", url, "subs text");
    fs::write(&first, "subs text, corrected by hand").unwrap();
    let before = snapshot(&env);

    let (rec, sink) = recorder();
    let outcome = subs_fast_path(&env, &sink, &settings, "Clip", url).await;

    assert!(matches!(outcome, Ok(Some(ProcessQueueItemOutcome::Done { .. }))), "{outcome:?}");
    assert_eq!(snapshot(&env), before, "subtitles written again");
    let events = rec.0.lock().unwrap().join("\n");
    assert!(events.contains("already done"), "{events}");
}

#[tokio::test]
async fn early_check_does_not_finish_a_job_that_has_to_save_media() {
    for (keep_video, keep_audio) in [(true, false), (false, true)] {
        let env = Env::new("subs-early-keep-media");
        let mut settings = env.settings("{title}_{track}.{ext}");
        settings.use_subtitles_when_available = true;
        let url = "https://www.youtube.com/watch?v=mine";
        let first = subtitles(&env, &env.window(), &quiet(), &settings, "Clip", url, "subs text");
        fs::write(&first, "subs text, corrected by hand").unwrap();
        let before = snapshot(&env);
        settings.keep_downloaded_video = keep_video;
        settings.keep_downloaded_audio = keep_audio;

        let outcome = subs_fast_path(&env, &quiet(), &settings, "Clip", url).await;

        assert!(
            matches!(outcome, Ok(None)),
            "keep video={keep_video}, audio={keep_audio}: the media would never be downloaded: {outcome:?}"
        );
        assert_eq!(snapshot(&env), before, "the edited transcript changed");
    }
}

// ── Rework 2: the second request never targets a video of another source ────

#[tokio::test]
async fn second_video_request_goes_to_a_free_name() {
    let env = Env::new("video-second-request");
    let a = "https://vimeo.com/111";
    let b = "https://vimeo.com/222";
    let target_a = kept_video_target(&env, &env.window(), a);
    keep_video(&env, &target_a, a, &["v2t-a.mp4"], false).await;
    let video = env.out_file("Channel_2026-11-26.mp4");
    let of_a = read(&video);

    // Job B: the first pass gave audio.
    let target_b = kept_video_target(&env, &env.window(), b);
    let kept = keep_video(&env, &target_b, b, &["v2t-b.m4a"], true).await;
    assert_eq!(
        kept.downloads,
        [format!("{}/Channel_2026-11-26 (2).mp4", out_slash(&env))]
    );
    assert_eq!(read(&video), of_a);

    // Job B again, now with a video: the video of A is not B's.
    let target_b = kept_video_target(&env, &env.window(), b);
    keep_video(&env, &target_b, b, &["v2t-b.mp4"], false).await;

    assert_eq!(read(&video), of_a, "the video of source A was overwritten");
    assert_eq!(
        read(&env.out_file("Channel_2026-11-26 (2).mp4")),
        "first pass v2t-b.mp4"
    );
}

// ── Rework 2: links that differ stay different ──────────────────────────────

#[test]
fn different_links_outside_youtube_stay_different_sources() {
    for (a, b) in [
        ("https://example.com/#/video/1", "https://example.com/#/video/2"),
        (
            "https://www.youtube.com/embed/live_stream?channel=A",
            "https://www.youtube.com/embed/live_stream?channel=B",
        ),
        ("https://example.com/watch?si=1", "https://example.com/watch?si=2"),
        ("https://example.com/watch?feature=1", "https://example.com/watch?feature=2"),
    ] {
        let env = Env::new("different-links");
        let settings = env.settings("{title}_{date}.{ext}");
        let first = asr_track(&env, &env.window(), &settings, "Talk", a, 1, 1, "text A");

        let second = asr_track(&env, &env.window(), &settings, "Talk", b, 1, 1, "text B");

        assert!(!second.skip, "{b} reported as done with the text of {a}");
        assert_ne!(second.names, first.names, "{a} / {b}");
        assert_eq!(read(&first.names.txt), "text A");
    }
}

// ── Rework 2: TikTok entries keep the TikTok format ─────────────────────────

#[tokio::test]
async fn tiktok_entries_are_downloaded_in_the_tiktok_format() {
    let env = Env::new("video-tiktok");
    let channel = "https://www.tiktok.com/@user";
    let target = kept_video_target(&env, &env.window(), channel);

    let kept = keep_video(&env, &target, channel, &["v2t-1.mp4", "v2t-2.mp4"], false).await;

    assert_eq!(kept.formats, [pipeline::YT_DLP_TIKTOK_H264_FORMAT]);

    // Other sites keep the general format.
    let vimeo = "https://vimeo.com/channels/staffpicks";
    let target = kept_video_target(&env, &env.window(), vimeo);
    let kept = keep_video(&env, &target, vimeo, &["v2t-1.mp4", "v2t-2.mp4"], false).await;
    assert_eq!(kept.formats, [pipeline::YT_DLP_VIDEO_FORMAT_720]);
}

// ── Card 71: markup of the subtitle file stays out of the `.txt` ────────────

#[test]
fn subtitle_txt_has_no_markup_and_vtt_keeps_it() {
    let srt = "1\n00:00:01,000 --> 00:00:02,000\n<i>Hello</i> <font color=\"#fff\">there</font>\n\n\
               2\n00:00:50,000 --> 00:00:51,000\nI <3 you\n";
    for export_webvtt in [false, true] {
        let env = Env::new("subs-markup");
        let settings = AppSettings {
            export_webvtt,
            ..env.settings("{title}_{date}.{ext}")
        };
        let work = env.root.join("subs-work");
        fs::create_dir_all(&work).unwrap();
        let srt_path = work.join("x.en.srt");
        fs::write(&srt_path, srt).unwrap();
        let transcript = subs::srt_to_timed_transcript(srt, export_webvtt).unwrap();

        let outcome = publish_subs_result(
            &env.window(),
            &quiet(),
            "job",
            1,
            "https://youtu.be/abc",
            "Talk",
            DATE,
            &settings,
            &env.out,
            &transcript,
            &srt_path,
            "en",
            &subs_probe("Talk"),
        )
        .unwrap()
        .0;
        let ProcessQueueItemOutcome::Done {
            transcript_path, ..
        } = outcome
        else {
            panic!("unexpected {outcome:?}");
        };

        let txt = PathBuf::from(transcript_path);
        let expected = if export_webvtt {
            "[00:00:00] Hello there\n\n[00:00:45] I <3 you"
        } else {
            "Hello there I <3 you"
        };
        assert_eq!(read(&txt), expected, "export_webvtt={export_webvtt}");
        if export_webvtt {
            assert!(read(&txt.with_extension("vtt")).contains("<i>Hello</i>"));
        }
    }
}

// ── A finished result is reused only for the language it was made with ───────

const TALK: &str = "https://example.com/talk";

fn speaking(env: &Env, language: Option<&str>) -> AppSettings {
    let mut settings = env.settings("{title}_{date}.{ext}");
    settings.keep_media_info = true;
    settings.language = language.map(str::to_string);
    settings
}

fn talk(env: &Env, settings: &AppSettings, text: &str) -> Track {
    asr_track(env, &env.window(), settings, "Talk", TALK, 1, 1, text)
}

#[test]
fn another_language_makes_a_new_result_and_keeps_the_old_one() {
    let env = Env::new("lang-other");
    let en = talk(&env, &speaking(&env, Some("en")), "english");
    let before = snapshot(&env);

    let ru = talk(&env, &speaking(&env, Some("ru")), "russian");

    assert!(!ru.skip, "the English result is reported as done for Russian");
    assert_eq!(ru.names.txt, env.out_file("Talk_2026-11-26 (2).txt"));
    for (name, text) in before {
        assert_eq!(read(&env.out_file(&name)), text, "{name} rewritten");
    }

    let ru_again = talk(&env, &speaking(&env, Some("ru")), "unused");
    assert!(ru_again.skip, "the same language twice must reuse");
    assert_eq!(ru_again.names.txt, ru.names.txt);
    let en_again = talk(&env, &speaking(&env, Some(" EN ")), "unused");
    assert!(en_again.skip);
    assert_eq!(en_again.names.txt, en.names.txt);
}

#[test]
fn automatic_does_not_reuse_a_forced_language() {
    for automatic in [None, Some("auto")] {
        let env = Env::new("lang-auto");
        talk(&env, &speaking(&env, Some("en")), "english");

        let auto = talk(&env, &speaking(&env, automatic), "heard");

        assert!(!auto.skip, "{automatic:?}: a forced English result is reported as done");
        let again = talk(&env, &speaking(&env, automatic), "unused");
        assert!(again.skip, "{automatic:?}");
        assert_eq!(again.names.txt, auto.names.txt);
    }
}

/// The registry as an earlier version wrote it: owners, no languages.
fn forget_languages(env: &Env) {
    let mut registry: serde_json::Value = serde_json::from_str(&env.registry_text()).unwrap();
    registry.as_object_mut().unwrap().remove("languages");
    fs::write(&env.registry, registry.to_string()).unwrap();
    env.restart();
}

#[test]
fn a_result_without_language_information_is_reused_as_before() {
    // An old registry, and a sidecar with no language in it.
    let env = Env::new("lang-unrecorded");
    let first = talk(&env, &speaking(&env, None), "heard");
    forget_languages(&env);
    let again = talk(&env, &speaking(&env, Some("ru")), "unused");
    assert!(again.skip);
    assert_eq!(again.names.txt, first.names.txt);

    // An old registry and no sidecar at all.
    let env = Env::new("lang-no-sidecar");
    let mut settings = speaking(&env, Some("en"));
    settings.keep_media_info = false;
    talk(&env, &settings, "english");
    forget_languages(&env);
    settings.language = Some("ru".to_string());
    assert!(talk(&env, &settings, "unused").skip);
}

#[test]
fn the_language_is_remembered_without_a_sidecar() {
    for (made, asked) in [
        (Some("en"), Some("ru")),
        (Some("en"), None),
        (None, Some("ru")),
    ] {
        let env = Env::new("lang-registry");
        let with = |language: Option<&str>| {
            let mut settings = speaking(&env, language);
            settings.keep_media_info = false;
            settings
        };
        let first = talk(&env, &with(made), "first");
        env.restart();

        let second = talk(&env, &with(asked), "second");

        assert!(!second.skip, "made with {made:?}, reported as done for {asked:?}");
        assert_eq!(read(&first.names.txt), "first");
        for (language, names) in [(made, &first.names), (asked, &second.names)] {
            let again = talk(&env, &with(language), "unused");
            assert!(again.skip, "{language:?}");
            assert_eq!(again.names.txt, names.txt, "{language:?}");
        }
    }
}

/// Automatic leaves the sidecar without a language: the registry knows.
#[test]
fn an_automatic_result_with_a_sidecar_is_not_done_for_a_chosen_language() {
    let env = Env::new("lang-auto-sidecar");
    talk(&env, &speaking(&env, None), "heard");
    assert!(!talk(&env, &speaking(&env, Some("ru")), "russian").skip);
}

/// Subtitles follow the priority list, so the speech language does not matter to
/// them; a recognition of the same link asked in another language is not them.
#[test]
fn subtitles_without_a_sidecar_are_reused_by_subtitles_only() {
    let env = Env::new("lang-subs-bare");
    let url = "https://www.youtube.com/watch?v=mine";
    let mut en = speaking(&env, Some("en"));
    en.keep_media_info = false;
    let mut ru = speaking(&env, Some("ru"));
    ru.keep_media_info = false;
    let first = subtitles(&env, &env.window(), &quiet(), &en, "Clip", url, "subs");

    let found = subs_early_check(&env, &ru, url).expect("subtitles are reused");
    assert_eq!(found.file_name(), first.file_name());

    let recognized = asr_track(&env, &env.window(), &ru, "Clip", url, 1, 1, "russian");
    assert!(!recognized.skip, "English subtitles reported as done for Russian speech");
    assert_eq!(read(&first), "subs");
}

#[test]
fn an_unrecorded_result_with_another_language_is_not_done() {
    let env = Env::new("lang-unknown-owner");
    let en = talk(&env, &speaking(&env, Some("en")), "english");
    fs::remove_file(&env.registry).unwrap();
    env.restart();

    let ru = talk(&env, &speaking(&env, Some("ru")), "russian");

    assert!(!ru.skip);
    assert_ne!(ru.names.txt, en.names.txt);
}

#[test]
fn the_newer_result_is_reused_also_without_its_own_sidecar() {
    let env = Env::new("lang-second-bare");
    talk(&env, &speaking(&env, Some("en")), "english");
    let mut bare = speaking(&env, Some("ru"));
    bare.keep_media_info = false;
    let ru = talk(&env, &bare, "russian");
    assert!(!ru.skip);

    let again = talk(&env, &bare, "unused");

    assert!(again.skip);
    assert_eq!(again.names.txt, ru.names.txt);
}

/// The early check of the subtitle path, before any probe or download.
fn subs_early_check(env: &Env, settings: &AppSettings, source: &str) -> Option<PathBuf> {
    let (filename, srt) = subs_file_names(settings, "Clip", DATE, 1, source);
    env.window()
        .find_finished_transcript(&subs_request(
            settings,
            &env.out,
            source,
            &filename,
            srt.as_deref(),
        ))
        .unwrap()
        .map(|names| names.txt)
}

#[test]
fn subtitles_do_not_reuse_or_replace_a_recognition_in_another_language() {
    let env = Env::new("lang-subs");
    let url = "https://www.youtube.com/watch?v=mine";
    let en = speaking(&env, Some("en"));
    let first = asr_track(&env, &env.window(), &en, "Clip", url, 1, 1, "english").names.txt;
    let ru = speaking(&env, Some("ru"));

    assert_eq!(subs_early_check(&env, &ru, url), None);
    let subs = subtitles(&env, &env.window(), &quiet(), &ru, "Clip", url, "subs");

    assert_ne!(subs.file_name(), first.file_name(), "the old result was written over");
    assert_eq!(read(&first), "english");
}

#[test]
fn a_subtitle_result_does_not_depend_on_the_speech_language() {
    let env = Env::new("lang-subs-own");
    let url = "https://www.youtube.com/watch?v=mine";
    let ru = speaking(&env, Some("ru"));
    // Saved from the manual "en" track: the priority list chose it, not the speech language.
    let first = subtitles(&env, &env.window(), &quiet(), &ru, "Clip", url, "subs");

    let found = subs_early_check(&env, &ru, url).expect("reused");

    assert_eq!(found.file_name(), first.file_name());
    let second = subtitles(&env, &env.window(), &quiet(), &ru, "Clip", url, "subs");
    assert_eq!(second, first);
}

/// The same audio from another file: the plan takes a free name, then this check.
#[test]
fn same_audio_is_not_reused_across_languages_by_the_registry() {
    let env = Env::new("lang-hash");
    let auto = speaking(&env, None);
    let first = talk(&env, &auto, "heard").names.txt;
    let find = |language| {
        env.window()
            .find_same_audio(&env.out, "content-hash-of-source", false, language)
            .unwrap()
    };
    let mut doc: serde_json::Value =
        serde_json::from_str(&read(&first.with_extension("info.json"))).unwrap();
    doc["sourceContentHash"] = "content-hash-of-source".into();
    fs::write(first.with_extension("info.json"), doc.to_string()).unwrap();

    assert_eq!(find(Some("ru")), None);
    assert_eq!(find(None), Some(first.clone()));

    forget_languages(&env);
    assert_eq!(find(Some("ru")), Some(first.clone()));
}

// Card 145: a site's subtitles give a record with their times.
#[tokio::test]
async fn subtitles_of_a_window_job_give_a_record() {
    let env = Env::new("subs-record");
    let yt = fake_subtitle_yt_dlp(&env, false, false);
    let mut settings = env.settings("{title}.{ext}");
    settings.use_subtitles_when_available = true;
    settings.subtitle_priority_langs = vec!["en".into()];
    let data = tempfile::tempdir().unwrap();
    let records = std::sync::Arc::new(crate::record_store::Records::open(
        data.path(),
        data.path(),
    ));
    let outcome = try_resolved_subs_fast_path(
        &env.window().recording(Some(records.clone())), &quiet(), "row", 1,
        "https://www.youtube.com/watch?v=one", "url", "Video", DATE,
        &settings, &env.out, yt.to_str(), None, &CancellationToken::new(), None, None,
            &mut None,
    ).await.unwrap();
    let Some(ProcessQueueItemOutcome::Done { transcript_path, .. }) = outcome else {
        panic!("subtitles were not used");
    };

    let store = records.store().unwrap();
    let id = store
        .open_for_item("row", 1, Some(Path::new(&transcript_path)))
        .unwrap()
        .expect("a record");
    let doc = store.read(&id).unwrap();
    assert_eq!(doc.made_by, "subtitles");
    assert_eq!(doc.source_kind, "link");
    assert!(doc.phrases[0].start_ms.is_some());
    assert!(doc.phrases[0].text.contains("First video"));
}

/// Card 146: without subtitles to take, the title the probe saw still names the record.
#[tokio::test]
async fn a_probe_without_usable_subtitles_still_tells_the_title() {
    let env = Env::new("subs-title");
    let yt = fake_subtitle_yt_dlp(&env, false, false);
    let mut settings = env.settings("{title}.{ext}");
    settings.use_subtitles_when_available = true;
    settings.subtitle_priority_langs = vec!["de".into()];
    let mut seen = None;
    let outcome = try_resolved_subs_fast_path(
        &env.window(), &quiet(), "title", 1, "https://www.youtube.com/watch?v=one", "url",
        "Video", DATE, &settings, &env.out, yt.to_str(), None, &CancellationToken::new(), None,
        None, &mut seen,
    ).await.unwrap();
    assert!(outcome.is_none(), "{outcome:?}");
    assert_eq!(seen.as_deref(), Some("First"));
}

/// Card 150: one window job whose text comes from site subtitles.
async fn subtitle_job(
    env: &Env,
    records: Option<std::sync::Arc<crate::record_store::Records>>,
) -> Option<ProcessQueueItemOutcome> {
    subtitle_job_on(env, &quiet(), records).await
}

async fn subtitle_job_on(
    env: &Env,
    sink: &SinkHandle,
    records: Option<std::sync::Arc<crate::record_store::Records>>,
) -> Option<ProcessQueueItemOutcome> {
    let yt = env.root.join(if cfg!(windows) { "fake-yt-dlp.cmd" } else { "fake-yt-dlp" });
    let mut settings = env.settings("{title}.{ext}");
    settings.use_subtitles_when_available = true;
    settings.subtitle_priority_langs = vec!["en".into()];
    // The app finds ffmpeg beside itself; a test names the one on PATH.
    settings.ffmpeg_path = which::which("ffmpeg").ok().map(|p| p.to_string_lossy().into_owned());
    try_resolved_subs_fast_path(
        &env.window().recording(records), sink, "row", 1,
        "https://www.youtube.com/watch?v=one", "url", "Video", DATE,
        &settings, &env.out, yt.to_str(), None, &CancellationToken::new(), None, None,
        &mut None,
    )
    .await
    .unwrap()
}

fn audio_requests(env: &Env) -> usize {
    fs::read_to_string(env.root.join("audio-calls.txt")).map_or(0, |t| t.lines().count())
}

#[tokio::test]
async fn a_link_with_site_subtitles_keeps_its_downloaded_audio() {
    use crate::record_audio::tests::{probe, tool, write_wav};
    let (Some(_), Some(ffprobe)) = (tool("ffmpeg"), tool("ffprobe")) else {
        return;
    };
    let env = Env::new("subs-audio");
    fake_subtitle_yt_dlp(&env, false, false);
    write_wav(&env.root.join("sound.wav"), 2_000);
    let data = tempfile::tempdir().unwrap();
    let records = std::sync::Arc::new(crate::record_store::Records::open(data.path(), data.path()));

    let outcome = subtitle_job(&env, Some(records.clone())).await;

    assert!(matches!(outcome, Some(ProcessQueueItemOutcome::Done { .. })), "{outcome:?}");
    assert_eq!(audio_requests(&env), 1);
    let store = records.store().unwrap();
    let doc = store.read(&store.list("row").unwrap()[0].id).unwrap();
    assert_eq!(doc.made_by, "subtitles");
    assert!(doc.phrases[0].text.contains("First video"));
    assert!(doc.audio_bytes.is_some());
    let audio = data.path().join("records").join(&doc.id).join("audio.m4a");
    let (stream, seconds) = probe(&ffprobe, &audio);
    assert_eq!(stream, "aac,16000,1");
    assert!((seconds - 2.0).abs() <= 0.1, "{seconds}");
}

#[tokio::test]
async fn a_failed_audio_download_leaves_the_subtitle_job_done() {
    let env = Env::new("subs-audio-fail");
    // No `sound.wav`: the request for the audio fails.
    fake_subtitle_yt_dlp(&env, false, false);
    let data = tempfile::tempdir().unwrap();
    let records = std::sync::Arc::new(crate::record_store::Records::open(data.path(), data.path()));

    let outcome = subtitle_job(&env, Some(records.clone())).await;

    assert!(matches!(outcome, Some(ProcessQueueItemOutcome::Done { .. })), "{outcome:?}");
    let store = records.store().unwrap();
    let doc = store.read(&store.list("row").unwrap()[0].id).unwrap();
    assert_eq!(doc.audio_bytes, None);
}

/// REST keeps no records, so it asks the site for nothing more than before.
#[tokio::test]
async fn a_job_without_records_downloads_no_audio() {
    let env = Env::new("subs-audio-rest");
    fake_subtitle_yt_dlp(&env, false, false);

    let outcome = subtitle_job(&env, None).await;

    assert!(matches!(outcome, Some(ProcessQueueItemOutcome::Done { .. })), "{outcome:?}");
    assert_eq!(audio_requests(&env), 0);
}

/// The last progress of a finished job says it is done, not how far the audio got.
#[tokio::test]
async fn done_is_the_last_progress_after_the_audio_download() {
    use crate::record_audio::tests::{tool, write_wav};
    if tool("ffmpeg").is_none() {
        return;
    }
    let env = Env::new("subs-audio-done");
    fake_subtitle_yt_dlp(&env, false, false);
    write_wav(&env.root.join("sound.wav"), 500);
    let data = tempfile::tempdir().unwrap();
    let records = std::sync::Arc::new(crate::record_store::Records::open(data.path(), data.path()));
    let phases = std::sync::Arc::new(Phases::default());
    let sink: SinkHandle = phases.clone();

    subtitle_job_on(&env, &sink, Some(records)).await;

    let seen = phases.0.lock().unwrap().clone();
    assert!(seen.iter().any(|p| p == "yt-dlp-record-audio"), "{seen:?}");
    assert_eq!(seen.last().map(String::as_str), Some("done"), "{seen:?}");
    assert_eq!(seen.iter().filter(|p| *p == "done").count(), 1, "{seen:?}");
}

#[derive(Default)]
struct Phases(std::sync::Mutex<Vec<String>>);

impl crate::progress::ProgressSink for Phases {
    fn emit(&self, event: JobEvent) {
        if let JobEvent::QueueJobProgress(progress) = event {
            self.0.lock().unwrap().push(progress.phase);
        }
    }
}
