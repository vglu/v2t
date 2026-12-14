//! Card 73: REST jobs must not overwrite files of another source.
//!
//! The chain is the real REST one: HTTP request → `submit_job` → the spawned job
//! → `ApiHost::run_job` → job registry → `GET /v1/jobs/{id}`, `/transcript`,
//! SSE and the webhook. The production host needs a running app, so [`Pipeline`]
//! stands in for `run_process_queue_item`: it calls the same publishing functions
//! of `job.rs` / `vision.rs` / `pipeline.rs` with the output law. Nothing
//! starts yt-dlp, ffmpeg or whisper. Settings are in memory, the outputs and the
//! owner registry are in a temp folder, and the only sockets are on 127.0.0.1.

use super::*;
use crate::api_job_registry::ApiJobRegistry;
use crate::api_server::{router, ApiHost, ApiJobRun, ApiServerState};
use crate::audio_save::FfmpegRun;
use crate::output_names::{Reservations, REGISTRY_FILE_NAME};
use crate::pipeline::VideoDownloader;
use crate::timed_transcript::TimedSegment;
use async_trait::async_trait;
use axum::body::{Body, Bytes};
use axum::http::{header, Method, Request, StatusCode};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tower::ServiceExt;

const DATE: &str = "2026-11-26";
const TOKEN: &str = "names-token";
/// Upper bound for anything a test waits for.
const PATIENCE: Duration = Duration::from_secs(30);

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

/// What the `.txt` of a transcript with a WebVTT pair holds.
fn stamped(text: &str) -> String {
    format!("[00:00:00] {text}")
}

fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

// ── The pipeline of one test ────────────────────────────────────────────────

/// What happens after an ASR job picked its name and before it writes.
#[derive(Clone)]
enum AfterPlan {
    Write,
    /// Wait until this many jobs hold a planned name, then write.
    Meet(Arc<tokio::sync::Barrier>),
    Fail,
    /// Run until the job is cancelled.
    UntilCancelled,
}

#[derive(Clone)]
enum Work {
    /// One transcript per track.
    Asr {
        tracks: Vec<&'static str>,
        after_plan: AfterPlan,
    },
    Ocr(&'static str),
    Subtitles(&'static str),
    /// Save the audio and / or video of the job, then transcribe it.
    Media,
    /// "Save video" of a link with two entries: one file each.
    PlaylistVideo,
    /// Transcribe, then write the Brief documents.
    Brief,
}

/// The second yt-dlp request of a two-entry link: writes what its per-entry
/// template would.
struct TwoEntryDownloader;

#[async_trait]
impl VideoDownloader for TwoEntryDownloader {
    async fn download(
        &self,
        _: Option<(&SinkHandle, &str)>,
        _: &str,
        output_template: &str,
        _: &str,
        _: &CancellationToken,
    ) -> Result<(), String> {
        let (base, _) = output_template
            .split_once("/%(playlist_title)s/")
            .ok_or("per-entry template expected")?;
        let list = Path::new(base).join("My list");
        fs::create_dir_all(&list).unwrap();
        for name in ["001_aaa_First.mp4", "002_bbb_Second.mp4", "002_bbb_Second.mp4.part"] {
            fs::write(list.join(name), name).unwrap();
        }
        Ok(())
    }
}

fn asr(text: &'static str) -> Work {
    Work::Asr {
        tracks: vec![text],
        after_plan: AfterPlan::Write,
    }
}

struct Pipeline {
    root: PathBuf,
    registry_file: PathBuf,
    reserved: Reservations,
    settings: Mutex<AppSettings>,
    cancel: JobCancelRegistry,
    work: Mutex<HashMap<String, Work>>,
    /// `-o` of every second yt-dlp request of "save video".
    video_requests: Mutex<Vec<String>>,
    /// Jobs that picked a name and did not write yet.
    planned: Mutex<Vec<String>>,
}

struct NoFfmpeg;

#[async_trait]
impl FfmpegRun for NoFfmpeg {
    async fn run(&self, _: &Path, _: &[String], _: &CancellationToken) -> Result<(), String> {
        panic!("ffmpeg must not run on this path");
    }
}

struct RecordingDownloader<'a>(&'a Mutex<Vec<String>>);

#[async_trait]
impl VideoDownloader for RecordingDownloader<'_> {
    async fn download(
        &self,
        _: Option<(&SinkHandle, &str)>,
        _: &str,
        output_template: &str,
        _: &str,
        _: &CancellationToken,
    ) -> Result<(), String> {
        self.0.lock().unwrap().push(output_template.to_string());
        Ok(())
    }
}

fn done(txt: &Path, summary_prefix: &str) -> Result<ProcessQueueItemOutcome, String> {
    let transcript_path = txt
        .canonicalize()
        .map_err(|e| e.to_string())?
        .to_str()
        .ok_or("Transcript path UTF-8")?
        .to_string();
    Ok(ProcessQueueItemOutcome::Done {
        summary: format!("{summary_prefix}: {transcript_path}"),
        transcript_path,
    })
}

impl Pipeline {
    /// The output law of every job of this process, REST and window alike.
    fn law(&self) -> OutputLaw {
        OutputLaw::with_reservations(Some(self.registry_file.clone()), self.reserved.clone())
    }

    async fn transcribe(
        &self,
        run: &ApiJobRun,
        out_dir: &Path,
        tracks: &[&'static str],
        after_plan: AfterPlan,
    ) -> Result<ProcessQueueItemOutcome, String> {
        let law = self.law();
        let n_tracks = tracks.len() as u32;
        let mut last = None;
        for (ti, text) in tracks.iter().enumerate() {
            let track = (ti + 1) as u32;
            let plan = plan_transcript_track(
                &law,
                &run.sink,
                &run.job_id,
                &run.settings,
                out_dir,
                &run.display_label,
                DATE,
                run.job_index,
                track,
                n_tracks,
                &run.source,
                run.settings.keep_media_info,
            )?;
            let dest = plan.names.txt.clone();
            if plan.skip {
                last = Some(dest);
                continue;
            }
            self.planned.lock().unwrap().push(run.job_id.clone());
            match &after_plan {
                AfterPlan::Write => {}
                AfterPlan::Meet(barrier) => {
                    tokio::time::timeout(PATIENCE, barrier.wait())
                        .await
                        .map_err(|_| "the other job never came".to_string())?;
                }
                AfterPlan::Fail => return Err("recognition failed".to_string()),
                AfterPlan::UntilCancelled => {
                    run.cancel.cancelled().await;
                    return Err(pipeline::JOB_CANCELLED_MSG.to_string());
                }
            }
            let info = run.settings.keep_media_info.then(|| {
                media_info::build_document(
                    &run.display_label,
                    &run.source,
                    &run.source_kind,
                    DATE,
                    None,
                    &run.job_id,
                    track,
                    n_tracks,
                    &dest,
                    run.settings.export_webvtt,
                    None,
                    None,
                )
            });
            write_planned_track(
                &run.sink,
                &run.job_id,
                track,
                plan,
                &timed(text),
                run.settings.export_webvtt,
                info.as_ref(),
            )?;
            last = Some(dest);
        }
        done(&last.ok_or("No transcript written")?, "Saved")
    }

    async fn subtitles(
        &self,
        run: &ApiJobRun,
        out_dir: &Path,
        text: &str,
    ) -> Result<ProcessQueueItemOutcome, String> {
        let law = self.law();
        // The early "already done" check; yt-dlp does not exist, so everything
        // past it falls through.
        let missing_yt_dlp = self.root.join("tools").join("no-such-yt-dlp.exe");
        if let Some(outcome) = try_subs_fast_path(
            &law,
            &run.sink,
            &run.job_id,
            run.job_index,
            &run.source,
            &run.display_label,
            DATE,
            &run.settings,
            out_dir,
            &missing_yt_dlp,
            &run.cancel,
            None,
            None,
            &mut None,
        )
        .await?
        {
            return Ok(outcome);
        }
        let work = self.root.join(format!("subs-{}", run.job_id));
        fs::create_dir_all(&work).unwrap();
        let srt = work.join("x.en.srt");
        fs::write(&srt, format!("1\n00:00:00,000 --> 00:00:01,000\n{text}\n")).unwrap();
        publish_subs_result(
            &law,
            &run.sink,
            &run.job_id,
            run.job_index,
            &run.source,
            &run.display_label,
            DATE,
            &run.settings,
            out_dir,
            &timed(text),
            &srt,
            "en",
            &subs::SubsProbe {
                id: Some("abc".to_string()),
                title: Some(run.display_label.clone()),
                subtitles: HashMap::new(),
                automatic_captions: HashMap::new(),
            },
        )
        .map(|done| done.0)
    }

    /// "Save audio" and "save video" of a URL job. The first yt-dlp pass left one
    /// audio file, or the video files when only the video is kept.
    async fn save_media(&self, run: &ApiJobRun, out_dir: &Path) -> Result<(), String> {
        let law = self.law();
        let target = video_target_for_job(
            &law,
            &run.settings,
            out_dir,
            &run.display_label,
            DATE,
            run.job_index,
            &run.source,
            &run.source_kind,
        )?;
        let work = self.root.join(format!("media-{}", run.job_id));
        fs::create_dir_all(&work).unwrap();
        let first_pass = |name: &str| {
            let p = work.join(name);
            fs::write(&p, format!("{name} of {}", run.source)).unwrap();
            p
        };
        if let Some(target) = target {
            let media = if run.source.contains("/channels/") {
                vec![first_pass("v2t-1.mp4"), first_pass("v2t-2.mp4")]
            } else {
                vec![first_pass("v2t-1.mp4")]
            };
            pipeline::save_kept_video(
                Some((&run.sink, &run.job_id)),
                &target,
                &run.source,
                &media,
                false,
                &run.cancel,
                &RecordingDownloader(&self.video_requests),
            )
            .await;
        }
        if run.settings.keep_downloaded_audio {
            save_downloaded_audio(
                &run.sink,
                &run.job_id,
                &[first_pass("audio.m4a")],
                true,
                &run.source,
                &run.source_kind,
                &run.display_label,
                DATE,
                run.job_index,
                1,
                &run.settings,
                out_dir,
                None,
                &run.cancel,
                &law,
                &NoFfmpeg,
            )
            .await;
        }
        Ok(())
    }
}

#[async_trait]
impl ApiHost for Pipeline {
    fn load_settings(&self) -> Result<AppSettings, String> {
        Ok(self.settings.lock().unwrap().clone())
    }

    fn cancel_registry(&self) -> &JobCancelRegistry {
        &self.cancel
    }

    fn log(&self, _: Option<&str>, _: &str, _: &str) {}

    async fn run_job(&self, run: ApiJobRun) -> Result<ProcessQueueItemOutcome, String> {
        let work = self
            .work
            .lock()
            .unwrap()
            .get(&run.source)
            .cloned()
            .ok_or_else(|| format!("no work for {}", run.source))?;
        let out_dir = require_output_dir(&run.settings)?;
        match work {
            Work::Asr { tracks, after_plan } => {
                self.transcribe(&run, &out_dir, &tracks, after_plan).await
            }
            Work::Ocr(text) => crate::vision::publish_ocr_text(
                &self.law(),
                &run.sink,
                &run.job_id,
                run.job_index,
                &run.source,
                &run.display_label,
                &run.settings,
                &out_dir,
                DATE,
                text,
            ),
            Work::Subtitles(text) => self.subtitles(&run, &out_dir, text).await,
            Work::Media => {
                self.save_media(&run, &out_dir).await?;
                self.transcribe(&run, &out_dir, &["media text"], AfterPlan::Write)
                    .await
            }
            Work::PlaylistVideo => {
                let target = video_target_for_job(
                    &self.law(),
                    &run.settings,
                    &out_dir,
                    &run.display_label,
                    DATE,
                    run.job_index,
                    &run.source,
                    &run.source_kind,
                )?
                .ok_or("video is off")?;
                let work = self.root.join(format!("list-{}", run.job_id));
                fs::create_dir_all(&work).unwrap();
                let media = ["v2t-0000000001-aaa.mp4", "v2t-0000000002-bbb.mp4"].map(|n| {
                    fs::write(work.join(n), n).unwrap();
                    work.join(n)
                });
                pipeline::save_kept_video(
                    Some((&run.sink, &run.job_id)),
                    &target,
                    &run.source,
                    &media,
                    false,
                    &run.cancel,
                    &TwoEntryDownloader,
                )
                .await;
                self.transcribe(&run, &out_dir, &["list text"], AfterPlan::Write)
                    .await
            }
            Work::Brief => {
                let outcome = self
                    .transcribe(&run, &out_dir, &["brief text"], AfterPlan::Write)
                    .await?;
                let ProcessQueueItemOutcome::Done {
                    transcript_path, ..
                } = &outcome
                else {
                    return Err("no transcript".to_string());
                };
                crate::brief_pipeline::run_pipeline_with_provider(
                    &run.sink,
                    &run.job_id,
                    Path::new(transcript_path),
                    None,
                    None,
                    &run.settings,
                    &run.cancel,
                    Box::new(crate::brief_provider::MockProvider::ok(2)),
                )
                .await?;
                Ok(outcome)
            }
        }
    }
}

// ── REST client of one test ─────────────────────────────────────────────────

struct Rest {
    // Removed when the test ends.
    _dir: tempfile::TempDir,
    out: PathBuf,
    host: Arc<Pipeline>,
    state: Arc<ApiServerState>,
}

impl Drop for Rest {
    fn drop(&mut self) {
        self.host.cancel.cancel_all();
    }
}

impl Rest {
    fn new(change: impl FnOnce(&mut AppSettings)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        fs::create_dir_all(&out).unwrap();
        let mut settings = AppSettings {
            output_dir: Some(out.to_string_lossy().into_owned()),
            filename_template: "{title}_{date}.{ext}".to_string(),
            export_webvtt: true,
            transcription_mode: TranscriptionMode::LocalWhisper,
            ..AppSettings::default()
        };
        // Card 46b: the made-up local source of the OCR test.
        settings.api_server.allowed_folders = vec!["C:/media".to_string()];
        change(&mut settings);
        let host = Arc::new(Pipeline {
            root: dir.path().to_path_buf(),
            registry_file: dir.path().join("appdata").join(REGISTRY_FILE_NAME),
            reserved: Reservations::new(),
            settings: Mutex::new(settings),
            cancel: JobCancelRegistry::default(),
            work: Mutex::default(),
            video_requests: Mutex::default(),
            planned: Mutex::default(),
        });
        let state = Arc::new(ApiServerState::new(
            host.clone(),
            Arc::new(ApiJobRegistry::new()),
            TOKEN.to_string(),
        ));
        Self {
            _dir: dir,
            out,
            host,
            state,
        }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.out.join(name)
    }

    /// A file the user (or another program) keeps in the output folder.
    fn user_file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.file(name);
        fs::write(&path, text).unwrap();
        path
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.out)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn registry_text(&self) -> String {
        fs::read_to_string(&self.host.registry_file).unwrap_or_default()
    }

    async fn send(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Bytes) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
        if body.is_some() {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        let body = body.map_or_else(Body::empty, |b| Body::from(b.to_string()));
        let response = router(self.state.clone())
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = tokio::time::timeout(PATIENCE, axum::body::to_bytes(response.into_body(), usize::MAX))
            .await
            .expect("response body did not end")
            .unwrap();
        (status, body)
    }

    async fn submit_with(
        &self,
        source: &str,
        label: &str,
        work: Work,
        callback: Option<&str>,
    ) -> String {
        self.host
            .work
            .lock()
            .unwrap()
            .insert(source.to_string(), work);
        let mut request = json!({ "source": source, "displayLabel": label });
        if let Some(url) = callback {
            request["callback"] = json!({ "url": url });
        }
        let (status, body) = self.send(Method::POST, "/v1/jobs", Some(request)).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body:?}");
        let body: Value = serde_json::from_slice(&body).unwrap();
        body["jobId"].as_str().unwrap().to_string()
    }

    async fn submit(&self, source: &str, label: &str, work: Work) -> String {
        self.submit_with(source, label, work, None).await
    }

    async fn job(&self, id: &str) -> Value {
        let (status, body) = self.send(Method::GET, &format!("/v1/jobs/{id}"), None).await;
        assert_eq!(status, StatusCode::OK);
        serde_json::from_slice(&body).unwrap()
    }

    /// The job once it is no longer queued or running.
    async fn finished(&self, id: &str) -> Value {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let job = self.job(id).await;
            if !matches!(job["status"].as_str(), Some("queued" | "running")) {
                return job;
            }
            assert!(Instant::now() < deadline, "job never finished: {job}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Run a job that must succeed; the path the status answer gives.
    async fn run(&self, source: &str, label: &str, work: Work) -> PathBuf {
        let id = self.submit(source, label, work).await;
        let job = self.finished(&id).await;
        assert_eq!(job["status"], "done", "{job}");
        PathBuf::from(job["transcriptPath"].as_str().unwrap())
    }

    async fn transcript(&self, id: &str) -> String {
        let (status, body) = self
            .send(Method::GET, &format!("/v1/jobs/{id}/transcript"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{body:?}");
        String::from_utf8(body.to_vec()).unwrap()
    }

    async fn wait_planned(&self, id: &str) {
        let deadline = Instant::now() + PATIENCE;
        while !self.host.planned.lock().unwrap().iter().any(|j| j == id) {
            assert!(Instant::now() < deadline, "job {id} never picked a name");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// A window job that picked a name and is still running.
    fn window_plan(&self, source: &str, label: &str) -> TranscriptPlan {
        let settings = self.host.load_settings().unwrap();
        plan_transcript_track(
            &self.host.law(),
            &(Arc::new(Silent) as SinkHandle),
            "window-job",
            &settings,
            &self.out,
            label,
            DATE,
            1,
            1,
            1,
            source,
            settings.keep_media_info,
        )
        .unwrap()
    }
}

struct Silent;

impl crate::progress::ProgressSink for Silent {
    fn emit(&self, _: JobEvent) {}
}

fn canonical(p: &Path) -> PathBuf {
    p.canonicalize()
        .unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// A local webhook receiver: its address and the bodies it got.
async fn webhook_receiver() -> (String, tokio::sync::mpsc::UnboundedReceiver<Value>) {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let app = axum::Router::new().route(
        "/hook",
        axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(body);
                StatusCode::NO_CONTENT
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/hook", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, rx)
}

// ── Foreign files stay; every answer names the file that was written ────────

#[tokio::test]
async fn user_file_is_kept_and_status_transcript_sse_and_webhook_name_the_new_file() {
    let rest = Rest::new(|_| {});
    // Without its `.vtt` this is not a finished result.
    let notes = rest.user_file("meeting_2026-11-26.txt", "user notes");
    let (hook, mut deliveries) = webhook_receiver().await;

    let id = rest
        .submit_with("https://example.com/m", "meeting", asr("spoken"), Some(&hook))
        .await;
    let job = rest.finished(&id).await;

    assert_eq!(read(&notes), "user notes", "REST wrote over a user file");
    assert_eq!(job["status"], "done", "{job}");
    let written = canonical(&rest.file("meeting_2026-11-26 (2).txt"));
    let expected = written.to_str().unwrap();
    assert_eq!(job["transcriptPath"], expected);
    assert_eq!(rest.transcript(&id).await, stamped("spoken"));
    let delivery = tokio::time::timeout(PATIENCE, deliveries.recv())
        .await
        .expect("no webhook")
        .unwrap();
    assert_eq!(delivery["event"], "job.completed", "{delivery}");
    assert_eq!(delivery["data"]["transcriptPath"], expected);
    assert_eq!(delivery["data"]["summary"], format!("Saved: {expected}"));
    let (status, events) = rest
        .send(Method::GET, &format!("/v1/jobs/{id}/events"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let events = String::from_utf8(events.to_vec()).unwrap();
    let data = events
        .lines()
        .find_map(|l| l.strip_prefix("data:"))
        .expect("snapshot");
    let snapshot: Value = serde_json::from_str(data.trim()).unwrap();
    assert_eq!(snapshot["transcriptPath"], expected);
}

#[tokio::test]
async fn finished_result_of_another_source_is_not_reported_as_done() {
    let rest = Rest::new(|_| {});
    let a = rest.run("https://example.com/a", "meeting", asr("A")).await;

    let b = rest.run("https://example.com/b", "meeting", asr("B")).await;

    assert_ne!(a, b, "job B reports the text of source A");
    assert_eq!(read(&a), stamped("A"));
    assert_eq!(read(&b), stamped("B"));
}

#[tokio::test]
async fn old_result_whose_info_names_another_source_is_not_done() {
    let rest = Rest::new(|_| {});
    let old = rest.file("meeting_2026-11-26.txt");
    write_transcript_pair(&old, &timed("other"), true).unwrap();
    let info = media_info::build_document(
        "meeting", "https://example.com/other", "url", DATE, None, "job", 1, 1, &old, true, None,
        None,
    );
    media_info::write_media_info(&old, &info).unwrap();

    let path = rest
        .run("https://example.com/mine", "meeting", asr("mine"))
        .await;

    assert_eq!(path, canonical(&rest.file("meeting_2026-11-26 (2).txt")));
    assert_eq!(read(&old), stamped("other"));
}

#[tokio::test]
async fn ocr_does_not_overwrite_a_user_file() {
    let rest = Rest::new(|_| {});
    let notes = rest.user_file("scan_2026-11-26.txt", "user notes");

    let path = rest
        .run("C:/media/scan.png", "scan", Work::Ocr("recognised"))
        .await;

    assert_eq!(read(&notes), "user notes");
    assert_eq!(path, canonical(&rest.file("scan_2026-11-26 (2).txt")));
    assert_eq!(read(&path), "recognised");
}

#[tokio::test]
async fn subtitles_do_not_overwrite_or_delete_user_files() {
    // The `.txt` name is free: each sibling alone makes the name taken.
    for sibling in ["srt", "info.json", "vtt"] {
        let rest = Rest::new(|s| {
            s.use_subtitles_when_available = true;
            s.keep_srt = true;
            s.keep_media_info = true;
            // Without WebVTT the writer would delete a sibling `.vtt`.
            s.export_webvtt = false;
        });
        let theirs = rest.user_file(&format!("clip_2026-11-26.{sibling}"), "theirs");

        let path = rest
            .run(
                "https://www.youtube.com/watch?v=c",
                "clip",
                Work::Subtitles("subs"),
            )
            .await;

        assert!(theirs.is_file(), "{sibling} deleted");
        assert_eq!(read(&theirs), "theirs", "{sibling} overwritten");
        assert_eq!(path, canonical(&rest.file("clip_2026-11-26 (2).txt")), "{sibling}");
        assert!(rest.file("clip_2026-11-26 (2).srt").is_file(), "{sibling}");
        assert!(rest.file("clip_2026-11-26 (2).info.json").is_file(), "{sibling}");
    }
}

#[tokio::test]
async fn saved_audio_and_video_do_not_overwrite_user_files() {
    let rest = Rest::new(|s| {
        s.keep_downloaded_audio = true;
        s.keep_downloaded_video = true;
    });
    let audio = rest.user_file("pod_2026-11-26.m4a", "their audio");
    let video = rest.user_file("pod_2026-11-26.mp4", "their video");
    let source = "https://vimeo.com/123";

    rest.run(source, "pod", Work::Media).await;

    assert_eq!(read(&audio), "their audio");
    assert_eq!(read(&video), "their video");
    assert_eq!(
        read(&rest.file("pod_2026-11-26 (2).m4a")),
        format!("audio.m4a of {source}")
    );
    assert_eq!(
        read(&rest.file("pod_2026-11-26 (2).mp4")),
        format!("v2t-1.mp4 of {source}")
    );
}

#[tokio::test]
async fn saved_video_of_a_channel_has_one_path_per_entry() {
    let rest = Rest::new(|s| s.keep_downloaded_video = true);

    rest.run("https://vimeo.com/channels/staffpicks", "channel", Work::Media)
        .await;

    let requests = rest.host.video_requests.lock().unwrap().clone();
    assert!(
        requests.len() == 1 && requests[0].contains("%(id)s"),
        "every entry must get its own path: {requests:?}, files {:?}",
        rest.names()
    );
}

#[tokio::test]
async fn playlist_renames_only_the_taken_track_and_answers_with_the_last_file() {
    let rest = Rest::new(|_| {});
    let notes = rest.user_file("show_2026-11-26_t2.txt", "user notes");
    let url = "https://www.youtube.com/playlist?list=PL1";
    let work = || Work::Asr {
        tracks: vec!["one", "two"],
        after_plan: AfterPlan::Write,
    };

    let first = rest.run(url, "show", work()).await;

    assert_eq!(read(&notes), "user notes");
    assert_eq!(first, canonical(&rest.file("show_2026-11-26_t2 (2).txt")));
    assert_eq!(read(&rest.file("show_2026-11-26_t1.txt")), stamped("one"));
    assert_eq!(read(&first), stamped("two"));

    // Again: both tracks are done under the same names, nothing new is written.
    let names = rest.names();
    let again = rest.run(url, "show", work()).await;
    assert_eq!(again, first);
    assert_eq!(rest.names(), names);
}

// ── The list of result files (card 46, part B) ──────────────────────────────

/// `kind name` of every entry of `files`, sorted; every path must be a file.
fn listed(job: &Value) -> Vec<String> {
    let mut out: Vec<String> = job["files"]
        .as_array()
        .unwrap_or_else(|| panic!("no files: {job}"))
        .iter()
        .map(|f| {
            let path = Path::new(f["path"].as_str().unwrap());
            assert!(path.is_file(), "not a file: {f}");
            format!(
                "{} {}",
                f["kind"].as_str().unwrap(),
                path.file_name().unwrap().to_string_lossy()
            )
        })
        .collect();
    out.sort();
    out
}

impl Rest {
    async fn files_of(&self, source: &str, label: &str, work: Work) -> Vec<String> {
        let id = self.submit(source, label, work).await;
        let job = self.finished(&id).await;
        assert_eq!(job["status"], "done", "{job}");
        listed(&job)
    }
}

#[tokio::test]
async fn files_of_every_track_with_subtitles_and_info() {
    let rest = Rest::new(|s| s.keep_media_info = true);
    let url = "https://example.com/two";
    let work = || Work::Asr {
        tracks: vec!["one", "two"],
        after_plan: AfterPlan::Write,
    };
    let expected = vec![
        "info show_2026-11-26_t1.info.json",
        "info show_2026-11-26_t2.info.json",
        "subtitles show_2026-11-26_t1.vtt",
        "subtitles show_2026-11-26_t2.vtt",
        "text show_2026-11-26_t1.txt",
        "text show_2026-11-26_t2.txt",
    ];
    assert_eq!(rest.files_of(url, "show", work()).await, expected);
    // A repeat writes nothing and still names the files.
    assert_eq!(rest.files_of(url, "show", work()).await, expected);
}

#[tokio::test]
async fn files_of_the_subtitle_path_also_when_already_done() {
    let rest = Rest::new(|s| {
        s.use_subtitles_when_available = true;
        s.keep_srt = true;
        s.keep_media_info = true;
    });
    let url = "https://www.youtube.com/watch?v=files";
    let expected = vec![
        "info clip_2026-11-26.info.json",
        "subtitles clip_2026-11-26.srt",
        "subtitles clip_2026-11-26.vtt",
        "text clip_2026-11-26.txt",
    ];
    assert_eq!(
        rest.files_of(url, "clip", Work::Subtitles("subs")).await,
        expected
    );
    assert_eq!(
        rest.files_of(url, "clip", Work::Subtitles("again")).await,
        expected
    );
}

#[tokio::test]
async fn files_include_the_saved_audio_and_video() {
    let rest = Rest::new(|s| {
        s.keep_downloaded_audio = true;
        s.keep_downloaded_video = true;
    });
    assert_eq!(
        rest.files_of("https://vimeo.com/1", "pod", Work::Media).await,
        vec![
            "audio pod_2026-11-26.m4a",
            "subtitles pod_2026-11-26.vtt",
            "text pod_2026-11-26.txt",
            "video pod_2026-11-26.mp4",
        ]
    );
}

#[tokio::test]
async fn files_include_every_video_of_a_list_and_nothing_older() {
    let rest = Rest::new(|s| s.keep_downloaded_video = true);
    fs::create_dir_all(rest.file("My list")).unwrap();
    fs::write(rest.file("My list").join("001_zzz_Old.mp4"), "old").unwrap();
    assert_eq!(
        rest.files_of("https://vimeo.com/channels/x", "list", Work::PlaylistVideo)
            .await,
        vec![
            "subtitles list_2026-11-26.vtt",
            "text list_2026-11-26.txt",
            "video 001_aaa_First.mp4",
            "video 002_bbb_Second.mp4",
        ]
    );
}

#[tokio::test]
async fn files_of_recognised_text_are_the_text_alone() {
    let rest = Rest::new(|_| {});
    assert_eq!(
        rest.files_of("https://example.com/scan", "scan", Work::Ocr("recognised"))
            .await,
        vec!["text scan_2026-11-26.txt"]
    );
}

#[tokio::test]
async fn files_include_the_brief_documents() {
    let rest = Rest::new(|_| {});
    assert_eq!(
        rest.files_of("https://example.com/call", "call", Work::Brief).await,
        vec![
            "brief call_2026-11-26.brief.md",
            "brief call_2026-11-26.brief.pdf",
            "subtitles call_2026-11-26.vtt",
            "text call_2026-11-26.txt",
        ]
    );
}

// ── "Already done" for the same source ──────────────────────────────────────

#[tokio::test]
async fn repeat_of_a_source_skips_its_own_result_under_a_new_name() {
    let rest = Rest::new(|_| {});
    let notes = rest.user_file("meeting_2026-11-26.txt", "user notes");
    let url = "https://example.com/m";
    let first = rest.run(url, "meeting", asr("first")).await;
    fs::remove_file(&notes).unwrap();

    let again = rest.run(url, "meeting", asr("paid twice")).await;

    assert_eq!(again, first);
    assert_eq!(read(&again), stamped("first"));
    assert!(!notes.exists(), "a second copy was written");
}

#[tokio::test]
async fn repeat_of_subtitles_keeps_the_edited_transcript() {
    let rest = Rest::new(|s| s.use_subtitles_when_available = true);
    let url = "https://www.youtube.com/watch?v=mine";
    let first = rest.run(url, "clip", Work::Subtitles("subs")).await;
    fs::write(&first, "corrected by hand").unwrap();
    let names = rest.names();

    let id = rest.submit(url, "clip", Work::Subtitles("subs again")).await;
    let job = rest.finished(&id).await;

    assert_eq!(job["status"], "done", "{job}");
    assert_eq!(job["transcriptPath"], first.to_str().unwrap());
    assert_eq!(rest.transcript(&id).await, "corrected by hand");
    assert_eq!(rest.names(), names);
}

/// The rule for old results is the window's: a complete pair without a record
/// counts as done.
#[tokio::test]
async fn old_result_without_a_record_still_counts_as_done() {
    let rest = Rest::new(|_| {});
    let old = rest.file("meeting_2026-11-26.txt");
    write_transcript_pair(&old, &timed("old"), true).unwrap();

    let path = rest.run("https://example.com/m", "meeting", asr("again")).await;

    assert_eq!(path, canonical(&old));
    assert_eq!(read(&old), stamped("old"));
}

// ── Jobs at the same time ───────────────────────────────────────────────────

#[tokio::test]
async fn two_rest_jobs_with_one_name_write_two_files() {
    let rest = Rest::new(|_| {});
    // Both jobs hold a name before either of them writes.
    let meet = Arc::new(tokio::sync::Barrier::new(2));
    let work = |text| Work::Asr {
        tracks: vec![text],
        after_plan: AfterPlan::Meet(meet.clone()),
    };

    let a = rest.submit("https://example.com/a", "meeting", work("A")).await;
    let b = rest.submit("https://example.com/b", "meeting", work("B")).await;
    let job_a = rest.finished(&a).await;
    let job_b = rest.finished(&b).await;

    assert_eq!(job_a["status"], "done", "{job_a}");
    assert_eq!(job_b["status"], "done", "{job_b}");
    assert_ne!(job_a["transcriptPath"], job_b["transcriptPath"]);
    assert_eq!(rest.transcript(&a).await, stamped("A"));
    assert_eq!(rest.transcript(&b).await, stamped("B"));
}

#[tokio::test]
async fn rest_does_not_take_a_name_a_window_job_holds() {
    let rest = Rest::new(|_| {});
    let window = rest.window_plan("https://example.com/window", "meeting");
    let held = window.names.txt.clone();

    let path = rest
        .run("https://example.com/rest", "meeting", asr("rest"))
        .await;

    assert!(!held.exists(), "REST wrote the name of a running window job");
    assert_eq!(path, canonical(&rest.file("meeting_2026-11-26 (2).txt")));
}

#[tokio::test]
async fn window_does_not_take_a_name_a_rest_job_holds() {
    let rest = Rest::new(|_| {});
    let work = Work::Asr {
        tracks: vec!["rest"],
        after_plan: AfterPlan::UntilCancelled,
    };
    let id = rest.submit("https://example.com/rest", "meeting", work).await;
    rest.wait_planned(&id).await;

    let window = rest.window_plan("https://example.com/window", "meeting");

    assert_eq!(window.names.txt, rest.file("meeting_2026-11-26 (2).txt"));
}

/// The files of a running job are on disk before their owner is recorded. A job
/// of another source must not take them for an old finished result.
#[tokio::test]
async fn result_a_running_job_is_still_saving_is_not_done_for_another_source() {
    let rest = Rest::new(|_| {});
    let window = rest.window_plan("https://example.com/window", "meeting");
    write_transcript_pair(&window.names.txt, &timed("window"), true).unwrap();

    let path = rest
        .run("https://example.com/rest", "meeting", asr("rest"))
        .await;

    assert_eq!(read(&path), stamped("rest"), "REST answered with the window's text");
    assert_eq!(read(&window.names.txt), stamped("window"));
    drop(window);
}

#[tokio::test]
async fn cancelled_job_releases_its_name_and_owns_nothing() {
    let rest = Rest::new(|_| {});
    let work = Work::Asr {
        tracks: vec!["never"],
        after_plan: AfterPlan::UntilCancelled,
    };
    let id = rest.submit("https://example.com/a", "meeting", work).await;
    rest.wait_planned(&id).await;
    let (status, _) = rest
        .send(Method::POST, &format!("/v1/jobs/{id}/cancel"), None)
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(rest.finished(&id).await["status"], "cancelled");
    assert_eq!(rest.registry_text(), "");

    let path = rest.run("https://example.com/b", "meeting", asr("B")).await;

    assert_eq!(path, canonical(&rest.file("meeting_2026-11-26.txt")));
}

#[tokio::test]
async fn failed_job_releases_its_name_and_owns_nothing() {
    let rest = Rest::new(|_| {});
    let work = Work::Asr {
        tracks: vec!["never"],
        after_plan: AfterPlan::Fail,
    };
    let id = rest.submit("https://example.com/a", "meeting", work).await;
    assert_eq!(rest.finished(&id).await["status"], "failed");
    assert_eq!(rest.registry_text(), "");

    let path = rest.run("https://example.com/b", "meeting", asr("B")).await;

    assert_eq!(path, canonical(&rest.file("meeting_2026-11-26.txt")));
}
