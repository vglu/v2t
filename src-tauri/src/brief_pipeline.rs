//! Brief pipeline: orchestrates anchor detection → frame extraction → doc generation → PDF.
//!
//! Called from `job.rs` after a successful transcription when `settings.generate_brief` is true.
//! This is a soft-fail stage: errors are reported but do not invalidate the transcript.

use std::path::{Path, PathBuf};

use tokio_util::sync::CancellationToken;

use crate::brief_ado;
use crate::brief_chunks::InParts;
use crate::brief_frames;
use crate::brief_gate;
use crate::brief_input::{self, TranscriptInput};
use crate::brief_key::{self, KeyChoice};
use crate::brief_md;
use crate::brief_openai::OpenAiProvider;
use crate::brief_pdf;
use crate::brief_provider::{BriefAnchor, BriefFrame, BriefProvider, GeminiProvider};
use crate::brief_result::{self, BriefResult, MadeBy};
use crate::deps;
use crate::pipeline;
use crate::progress::{emit_result_file, QueueJobProgressEvent, ResultFileKind, SinkHandle};
use crate::send_consent::{self, Gate};
use crate::settings::{
    AppSettings, BriefDocMode, BriefProviderKind, OsSecretStore, SecretSlot, SecretStore,
};
use crate::settings_file;

/// How long "Check the service" waits.
const CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

const WITHOUT_FRAMES_NOTE: &str =
    "Without frames: the model does not accept images, so this document is made from the text only.";

/// Minimum anchors to keep after scene selection / LLM snap (Brief path).
const MIN_ANCHORS: usize = 5;
/// FDD targets video-to-spec density (~10–20 product screenshots).
const FDD_MIN_ANCHORS: usize = 10;
const FDD_MAX_ANCHORS: usize = 20;
/// Grab the frame a couple of seconds after the spoken cue (screen has settled).
const FDD_ANCHOR_OFFSET_SECS: f64 = 2.0;
/// Prefer a nearby scene-cut when one exists; otherwise keep the LLM timestamp.
const FDD_SOFT_SNAP_SECS: f64 = 3.0;
/// Minimum spacing between FDD screenshots.
const FDD_MIN_GAP_SECS: f64 = 8.0;

/// The ffmpeg that takes the screenshots.
pub(crate) fn frames_ffmpeg(setting: Option<&str>) -> Result<PathBuf, String> {
    deps::resolve_tool_path(setting, "ffmpeg").ok_or_else(|| {
        crate::component_fault::missing("ffmpeg", "ffmpeg not found — cannot extract frames for Brief")
    })
}

/// Run the full Brief pipeline for one job.
///
/// Returns the path to the generated `.fdd.pdf` / `.brief.pdf` on success.
/// On error, returns `Err(message)` — the caller decides whether to fail the job
/// based on `settings.brief_fail_policy`.
pub async fn run_brief_pipeline(
    sink: &SinkHandle,
    job_id: &str,
    transcript_path: &Path,
    vtt_path: Option<&Path>,
    video_path: Option<&Path>,
    settings: &AppSettings,
    cancel: &CancellationToken,
) -> Result<PathBuf, String> {
    if cancel.is_cancelled() {
        return Err(pipeline::JOB_CANCELLED_MSG.to_string());
    }

    let provider = build_provider(settings, &OsSecretStore)?.provider;

    let mode_label = settings.brief_doc_mode.label();
    emit_brief_progress(
        sink,
        job_id,
        "brief-start",
        &format!("Starting {mode_label} generation…"),
    );

    run_pipeline_with_provider(sink, job_id, transcript_path, vtt_path, video_path, settings, cancel, provider).await
}

/// The service that writes the document, as the settings name it.
pub(crate) struct BriefService {
    pub provider: Box<dyn BriefProvider>,
}

pub(crate) fn build_provider(
    settings: &AppSettings,
    secrets: &dyn SecretStore,
) -> Result<BriefService, String> {
    let provider: Box<dyn BriefProvider> = match settings.brief_provider {
        BriefProviderKind::NotChosen => {
            return Err(
                "Choose the service for Brief / FDD in Settings → Brief / FDD.".to_string(),
            )
        }
        BriefProviderKind::Gemini => {
            // Same keyring entry as Vision OCR (D10).
            let api_key = secrets
                .get(SecretSlot::GeminiApiKey)
                .map_err(|e| format!("Could not read Gemini API key: {e}"))?
                .or_else(|| {
                    (!settings.gemini_api_key.is_empty()).then(|| settings.gemini_api_key.clone())
                })
                .ok_or(
                    "Design document requires a Gemini API key — add it in Settings → Brief / FDD.",
                )?;
            // Model selected by quality profile (accurate uses full Flash for FDD).
            let model = settings.effective_brief_model();
            Box::new(GeminiProvider::new(api_key, model, settings.brief_doc_mode))
        }
        BriefProviderKind::OpenAiCompatible => {
            let address = &settings.brief_base_url;
            // Without the saved entry nothing says whose the key is.
            let (key, notice) = match secrets.get(SecretSlot::BriefApiKey) {
                Ok(stored) => {
                    match brief_key::choose(stored.as_deref(), &settings.brief_api_key, address) {
                        KeyChoice::Send(key) => (Some(key), None),
                        KeyChoice::NoKey => (None, None),
                        KeyChoice::Withheld => (
                            None,
                            Some(
                                "The saved key belongs to another address and was not sent. \
                                 Enter a key for this address in Settings → Brief / FDD."
                                    .to_string(),
                            ),
                        ),
                    }
                }
                Err(_) => (
                    None,
                    Some(
                        "The credential store could not be read: no key was sent.".to_string(),
                    ),
                ),
            };
            Box::new(
                OpenAiProvider::new(
                    address,
                    &settings.brief_openai_model,
                    key,
                    settings.brief_doc_mode,
                )?
                .with_notice(notice),
            )
        }
    };
    Ok(BriefService { provider })
}

/// Result of "Check the service".
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub(crate) struct ServiceCheck {
    /// The address is on this computer.
    pub local: bool,
}

/// For a check, the Gemini key typed in the window comes before the saved one.
struct TypedFirst<'a> {
    gemini: &'a str,
    saved: &'a dyn SecretStore,
}

impl SecretStore for TypedFirst<'_> {
    fn get(&self, slot: SecretSlot) -> Result<Option<String>, String> {
        if matches!(slot, SecretSlot::GeminiApiKey) && !self.gemini.is_empty() {
            return Ok(Some(self.gemini.to_string()));
        }
        self.saved.get(slot)
    }

    fn set(&self, slot: SecretSlot, value: &str) -> Result<(), String> {
        self.saved.set(slot, value)
    }
}

/// One small request to the chosen service; no text of the user goes with it.
pub(crate) fn check_service(
    settings: &AppSettings,
    secrets: &dyn SecretStore,
) -> impl std::future::Future<Output = Result<ServiceCheck, String>> + Send {
    let typed = TypedFirst {
        gemini: &settings.gemini_api_key,
        saved: secrets,
    };
    let service = build_provider(settings, &typed);
    let local = settings.brief_provider == BriefProviderKind::OpenAiCompatible
        && crate::brief_openai::is_local_address(&settings.brief_base_url);
    async move {
        let provider = service?.provider;
        let cancel = CancellationToken::new();
        tokio::time::timeout(CHECK_TIMEOUT, provider.check(&cancel))
            .await
            .map_err(|_| "The service did not answer in time".to_string())??;
        Ok(ServiceCheck { local })
    }
}

/// A summary of a finished transcript file (card 85): the file is only read, a
/// bad one is refused before anything goes out, and nothing is written over.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_brief_from_file(
    sink: &SinkHandle,
    job_id: &str,
    transcript_path: &Path,
    video_path: Option<&Path>,
    settings: &AppSettings,
    cancel: &CancellationToken,
    secrets: &(dyn SecretStore + Sync),
    gate: &Gate,
    // The record's text, when it was changed in the app (card 149).
    edited: Option<TranscriptInput>,
) -> Result<PathBuf, String> {
    let input = match edited {
        Some(input) => input,
        None => brief_input::read_input(transcript_path)?,
    };
    if !input.has_text() {
        return Err("The file has no text to summarize".to_string());
    }
    // The recording of the answer: nothing leaves without it.
    let video = video_path.is_some_and(Path::is_file);
    gate.require(send_consent::outgoing_summary(settings, video).as_ref())?;
    let provider = build_provider(settings, secrets)?.provider;
    let stem = brief_input::free_stem(
        transcript_path.parent().unwrap_or(Path::new(".")),
        transcript_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("brief"),
        settings.brief_doc_mode.pdf_suffix(),
    );
    emit_brief_progress(
        sink,
        job_id,
        "brief-start",
        &format!("Starting {} generation…", settings.brief_doc_mode.label()),
    );
    run_on_input(
        sink,
        job_id,
        transcript_path,
        input,
        &stem,
        video_path,
        settings,
        cancel,
        provider,
    )
    .await
}

/// The transcript of one track and the video its screenshots come from.
pub(crate) struct TrackBrief {
    pub transcript: PathBuf,
    pub video: Option<PathBuf>,
    /// The record's text, when a reused result was changed in the app: it is
    /// summarized in place of the file (card 149).
    pub edited: Option<TranscriptInput>,
}

/// Marks a recognizer writes where nothing was said (`isNoSpeech` in
/// `errorCatalog.ts`).
const SILENCE_MARKS: [&str; 8] = [
    "blank_audio",
    "silence",
    "music",
    "noise",
    "inaudible",
    "музыка",
    "музика",
    "тишина",
];

fn is_silence_mark(inside: &str) -> bool {
    let inside = inside.trim().to_lowercase();
    inside == "тиша" || SILENCE_MARKS.contains(&inside.as_str())
}

/// Whether a text holds words: something besides punctuation and silence marks.
fn has_speech(text: &str) -> bool {
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '[' || c == '(' {
            if let Some(end) = rest.find([']', ')']) {
                if is_silence_mark(&rest[1..end]) {
                    rest = &rest[end + 1..];
                    continue;
                }
            }
        }
        if c.is_alphanumeric() {
            return true;
        }
        rest = &rest[c.len_utf8()..];
    }
    false
}

/// The tracks the transcribe stage summarizes: none when it was not asked, and
/// none with no speech in them (card 101). A file that cannot be read stays, so
/// that the summary reports it.
pub(crate) fn tracks_to_summarize(
    asked: bool,
    mut tracks: Vec<TrackBrief>,
) -> Option<Vec<TrackBrief>> {
    tracks.retain(|track| {
        asked
            && match &track.edited {
                Some(edited) => edited.has_text(),
                None => {
                    std::fs::read_to_string(&track.transcript).map_or(true, |text| has_speech(&text))
                }
            }
    });
    (!tracks.is_empty()).then_some(tracks)
}

type MakeProvider<'a> =dyn Fn() -> Result<Box<dyn BriefProvider>, String> + Send + Sync + 'a;

/// [`run_brief_tracks`] with the service the settings name.
pub(crate) async fn run_brief_for_tracks(
    sink: &SinkHandle,
    job_id: &str,
    tracks: &[TrackBrief],
    settings: &AppSettings,
    cancel: &CancellationToken,
) -> Result<PathBuf, String> {
    if cancel.is_cancelled() {
        return Err(pipeline::JOB_CANCELLED_MSG.to_string());
    }
    // A service that cannot be built is said once, before anything starts.
    build_provider(settings, &OsSecretStore)?;
    emit_brief_progress(
        sink,
        job_id,
        "brief-start",
        &format!("Starting {} generation…", settings.brief_doc_mode.label()),
    );
    let make = || build_provider(settings, &OsSecretStore).map(|service| service.provider);
    run_brief_tracks(sink, job_id, tracks, settings, cancel, &make).await
}

/// One document for every track. A track that fails does not stop the others;
/// the error then names the tracks left without a summary. Stop stops all.
pub(crate) async fn run_brief_tracks(
    sink: &SinkHandle,
    job_id: &str,
    tracks: &[TrackBrief],
    settings: &AppSettings,
    cancel: &CancellationToken,
    make_provider: &MakeProvider<'_>,
) -> Result<PathBuf, String> {
    let mut done = std::collections::HashSet::new();
    let mut last = None;
    let mut failures = Vec::new();
    for track in tracks {
        // Two tracks of the same audio share one transcript.
        if !done.insert(&track.transcript) {
            continue;
        }
        if cancel.is_cancelled() {
            return Err(pipeline::JOB_CANCELLED_MSG.to_string());
        }
        let vtt = track.transcript.with_extension("vtt");
        let outcome = match make_provider() {
            Ok(_) if track.edited.as_ref().is_some_and(|e| !e.has_text()) => {
                Err("The file has no text to summarize".to_string())
            }
            Ok(provider) if track.edited.is_some() => {
                let stem = track.transcript.file_stem().and_then(|s| s.to_str());
                run_on_input(
                    sink,
                    job_id,
                    &track.transcript,
                    track.edited.clone().expect("checked above"),
                    stem.unwrap_or("brief"),
                    track.video.as_deref(),
                    settings,
                    cancel,
                    provider,
                )
                .await
            }
            Ok(provider) => {
                run_pipeline_with_provider(
                    sink,
                    job_id,
                    &track.transcript,
                    Some(&vtt),
                    track.video.as_deref(),
                    settings,
                    cancel,
                    provider,
                )
                .await
            }
            Err(e) => Err(e),
        };
        match outcome {
            Ok(pdf) => last = Some(pdf),
            Err(e) if e == pipeline::JOB_CANCELLED_MSG || tracks.len() == 1 => return Err(e),
            Err(e) => {
                let name = track.transcript.file_name().unwrap_or_default();
                failures.push(format!("{}: {e}", name.to_string_lossy()));
            }
        }
    }
    if !failures.is_empty() {
        return Err(failures.join("; "));
    }
    last.ok_or_else(|| "No transcript written".to_string())
}

/// Same as run_brief_pipeline but accepts a provider parameter (testable).
pub async fn run_pipeline_with_provider(
    sink: &SinkHandle,
    job_id: &str,
    transcript_path: &Path,
    vtt_path: Option<&Path>,
    video_path: Option<&Path>,
    settings: &AppSettings,
    cancel: &CancellationToken,
    provider: Box<dyn BriefProvider>,
) -> Result<PathBuf, String> {
    if cancel.is_cancelled() {
        return Err(pipeline::JOB_CANCELLED_MSG.to_string());
    }

    // ── Read transcript ───────────────────────────────────────────────────────
    let text = std::fs::read_to_string(transcript_path)
        .map_err(|e| format!("Could not read transcript: {e}"))?;
    // Prefer VTT for richer timestamps; fall back to plain TXT.
    let vtt = vtt_path
        .filter(|p| p.is_file())
        .and_then(|p| std::fs::read_to_string(p).ok());
    let stem = transcript_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("brief");

    run_on_input(
        sink,
        job_id,
        transcript_path,
        TranscriptInput { text, vtt },
        stem,
        video_path,
        settings,
        cancel,
        provider,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn run_on_input(
    sink: &SinkHandle,
    job_id: &str,
    transcript_path: &Path,
    input: TranscriptInput,
    stem: &str,
    video_path: Option<&Path>,
    settings: &AppSettings,
    cancel: &CancellationToken,
    provider: Box<dyn BriefProvider>,
) -> Result<PathBuf, String> {
    if cancel.is_cancelled() {
        return Err(pipeline::JOB_CANCELLED_MSG.to_string());
    }

    for notice in provider.notices() {
        emit_brief_progress(sink, job_id, "brief-service", &notice);
    }

    let vtt_text = input.vtt.as_deref();
    let timed = input.is_timed();

    // Nothing is cut off: a long transcript is read part by part.
    let transcript_llm = input.for_model().to_string();
    let on_part = |message: String| emit_brief_progress(sink, job_id, "brief-part", &message);
    let provider = InParts {
        provider: provider.as_ref(),
        limit: settings.brief_part_limit(),
        progress: &on_part,
    };

    // Check for ASR hallucination gaps (long repeated phrases)
    let has_gaps = detect_transcript_gaps(&transcript_llm);
    if has_gaps {
        emit_brief_progress(
            sink, job_id, "brief-gaps",
            "Detected possible ASR gaps or repeated phrases in transcript. Brief quality may be reduced.",
        );
    }

    // ── Determine source name ──────────────────────────────────────────────────
    let source_name = video_path
        .or(Some(transcript_path))
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("recording");

    let out_dir = transcript_path
        .parent()
        .unwrap_or(Path::new("."));
    let frames_dir;
    // Length of the recording, to tell a real mark from a mistyped one.
    let mut video_secs = None;

    // ── Frames: scene-change first; LLM only selects/captions ─────────────────
    let frames: Vec<BriefFrame> = if let Some(video) = video_path.filter(|p| p.is_file()) {
        let ffmpeg_path = frames_ffmpeg(settings.ffmpeg_path.as_deref())?;

        emit_brief_progress(
            sink, job_id, "brief-scenes",
            "Detecting scene changes for screenshots…",
        );

        let scenes = brief_frames::detect_scene_changes(&ffmpeg_path, video, cancel).await?;
        emit_brief_progress(
            sink, job_id, "brief-scenes-done",
            &format!("Found {} scene-change candidate(s).", scenes.len()),
        );

        if cancel.is_cancelled() {
            return Err(pipeline::JOB_CANCELLED_MSG.to_string());
        }

        let duration_secs = brief_frames::probe_duration_secs(&ffmpeg_path, video, cancel)
            .await?
            .unwrap_or(0.0);
        if duration_secs > 1.0 {
            video_secs = Some(duration_secs);
            emit_brief_progress(
                sink,
                job_id,
                "brief-duration",
                &format!("Video duration ≈ {:.0}s.", duration_secs),
            );
        }

        // FDD: LLM timestamps (validated to duration). Brief: scene-first.
        let anchors = select_scene_anchors(
            &provider,
            &transcript_llm,
            &scenes,
            brief_frames::MAX_FRAMES,
            settings.brief_doc_mode,
            duration_secs,
            cancel,
            sink,
            job_id,
        )
        .await?;

        let crop_note = if settings.brief_crop_participant_panel {
            " (screen-only crop when layout looks like Teams/Meet)"
        } else {
            ""
        };
        emit_brief_progress(
            sink, job_id, "brief-frames",
            &format!("Extracting {} screenshot(s){crop_note}…", anchors.len()),
        );

        frames_dir = tempfile::Builder::new()
            .prefix("v2t-brief-frames-")
            .tempdir()
            .map_err(|e| format!("Could not create temporary Brief frames directory: {e}"))?;
        let extracted = brief_frames::extract_frames(
            &ffmpeg_path,
            video,
            &anchors,
            frames_dir.path(),
            settings.brief_crop_participant_panel,
            cancel,
        )
        .await?;
        emit_brief_progress(
            sink, job_id, "brief-frames-done",
            &format!("Extracted {} unique screenshot(s).", extracted.len()),
        );
        extracted
    } else {
        // No video — Brief without screenshots + warning (D5)
        emit_brief_progress(
            sink, job_id, "brief-no-video",
            "No video available — Brief will be generated without screenshots.",
        );
        vec![]
    };

    if cancel.is_cancelled() {
        return Err(pipeline::JOB_CANCELLED_MSG.to_string());
    }

    // ── FDD caption-gate: drop attendees / calendar / chat-only frames ────────
    let frames = if matches!(settings.brief_doc_mode, BriefDocMode::Fdd) && !frames.is_empty() {
        let before = frames.len();
        emit_brief_progress(
            sink,
            job_id,
            "brief-gate",
            &format!("Caption-gate: classifying {before} screenshot(s) for product UI…"),
        );
        let decisions = match provider.gate_frames(&frames, cancel).await {
            Ok(d) => d,
            Err(e) if e == pipeline::JOB_CANCELLED_MSG => return Err(e),
            Err(e) => {
                emit_brief_progress(
                    sink,
                    job_id,
                    "brief-gate-fallback",
                    &format!("Caption-gate LLM failed ({e}) — heuristic filter."),
                );
                brief_gate::heuristic_decisions(&frames)
            }
        };
        let dropped: Vec<String> = frames
            .iter()
            .zip(decisions.iter())
            .filter(|(_, d)| !d.keep)
            .map(|(f, d)| {
                format!(
                    "{}@{} ({})",
                    f.label,
                    f.timestamp_str(),
                    if d.reason.is_empty() { "chrome" } else { d.reason.as_str() }
                )
            })
            .collect();
        let gated = brief_gate::apply_gate_decisions(&frames, &decisions);
        emit_brief_progress(
            sink,
            job_id,
            "brief-gate-done",
            &format!(
                "Caption-gate kept {}/{} frame(s).{}",
                gated.len(),
                before,
                if dropped.is_empty() {
                    String::new()
                } else {
                    format!(" Dropped: {}.", dropped.join("; "))
                }
            ),
        );
        gated
    } else {
        frames
    };

    // ── Pass 2: generate design doc ───────────────────────────────────────────
    let mode_label = settings.brief_doc_mode.label();
    emit_brief_progress(
        sink,
        job_id,
        "brief-doc",
        &format!("Generating {mode_label} (LLM)…"),
    );

    let mut doc = match provider.generate_doc(&transcript_llm, &frames, source_name, cancel).await {
        _ if cancel.is_cancelled() => return Err(pipeline::JOB_CANCELLED_MSG.to_string()),
        Ok(d) => d,
        Err(e) if e == pipeline::JOB_CANCELLED_MSG => return Err(e),
        Err(e) => return Err(format!("{mode_label} document generation failed: {e}")),
    };
    doc.doc_mode = settings.brief_doc_mode;
    if !timed {
        brief_input::drop_marks(&mut doc);
    } else if let Some(recording_secs) = video_secs.or_else(|| vtt_text.and_then(last_cue_end)) {
        repair_document_marks(&mut doc, recording_secs);
    }

    // Annotate with any pipeline context
    if has_gaps {
        doc.has_transcript_gaps = true;
    }
    if frames.is_empty() && video_path.map(|p| !p.is_file()).unwrap_or(true) {
        doc.no_video_warning = Some(
            "Video was not available during design-doc generation — visual appendix is empty. \
             Enable 'Save downloaded video' or use a local video file for screenshots."
                .to_string(),
        );
    }
    // What the model has not seen is not in its document.
    let mut frames = frames;
    if doc.without_frames {
        frames.clear();
        doc.no_video_warning = Some(WITHOUT_FRAMES_NOTE.to_string());
        emit_brief_progress(sink, job_id, "brief-no-frames", WITHOUT_FRAMES_NOTE);
    }
    // Update frame captions from screenshot_annotations
    let mut frames_with_captions: Vec<BriefFrame> = frames;
    for ann in &doc.screenshot_annotations {
        if let Some(frame) = frames_with_captions.iter_mut().find(|f| f.index == ann.frame_index) {
            frame.caption = ann.caption.clone();
        }
    }

    // Harvest ADO / work-item ids from transcript + captions (FDD); never invent.
    if matches!(settings.brief_doc_mode, BriefDocMode::Fdd) {
        let mut hay = transcript_llm.clone();
        for f in &frames_with_captions {
            if !f.caption.is_empty() {
                hay.push('\n');
                hay.push_str(&f.caption);
            }
        }
        let ids = brief_ado::harvest_ado_ids(&hay);
        if !ids.is_empty() {
            brief_ado::merge_work_items_into_doc(&mut doc, &ids, "transcript+captions");
            emit_brief_progress(
                sink,
                job_id,
                "brief-ado",
                &format!("Harvested {} ADO work-item id(s): {}.", ids.len(), ids.join(", ")),
            );
        }
    }

    if cancel.is_cancelled() {
        return Err(pipeline::JOB_CANCELLED_MSG.to_string());
    }

    // The one source of both documents and of what is saved beside them.
    let mut result = BriefResult::from_doc(
        &doc,
        MadeBy::from_settings(settings),
        frames_with_captions.is_empty(),
    );

    // Both documents are prepared in temp files and published together, so Stop
    // before publication leaves the previous export untouched.

    // ── Markdown (primary shareable doc, video-to-spec style) ─────────────────
    emit_brief_progress(sink, job_id, "brief-md", "Writing Markdown + screenshots…");
    if cancel.is_cancelled() {
        return Err(pipeline::JOB_CANCELLED_MSG.to_string());
    }
    // Rendering and file work block: off the async threads.
    let frames_with_captions = std::sync::Arc::new(frames_with_captions);
    let staged_md = {
        let (result, frames) = (result.clone(), frames_with_captions.clone());
        let (out_dir, stem) = (out_dir.to_path_buf(), stem.to_string());
        tokio::task::spawn_blocking(move || {
            brief_md::stage_design_markdown(&result, &frames, &out_dir, &stem)
        })
        .await
        .map_err(|e| format!("Markdown task failed: {e}"))?
    };

    if cancel.is_cancelled() {
        return Err(pipeline::JOB_CANCELLED_MSG.to_string());
    }

    // ── Render PDF ────────────────────────────────────────────────────────────
    emit_brief_progress(sink, job_id, "brief-pdf", "Rendering PDF…");

    let suffix = settings.brief_doc_mode.pdf_suffix();
    let pdf_path = out_dir.join(format!("{stem}.{suffix}.pdf"));
    let staged_pdf = {
        let pdf_path = pdf_path.clone();
        let result = result.clone();
        tokio::task::spawn_blocking(move || {
            brief_pdf::render_brief_pdf_bytes(&result, &frames_with_captions).and_then(|bytes| {
                settings_file::stage(&pdf_path, &bytes)
                    .map_err(|e| format!("Failed to write PDF: {e}"))
            })
        })
        .await
        .map_err(|e| format!("PDF task failed: {e}"))?
    };

    // Last point where Stop wins: once publication starts, the result is reported.
    if cancel.is_cancelled() {
        return Err(pipeline::JOB_CANCELLED_MSG.to_string());
    }

    let screenshots = staged_md
        .as_ref()
        .map(brief_md::StagedMarkdown::screenshots)
        .unwrap_or_default();
    let md_path = match staged_md.and_then(brief_md::StagedMarkdown::commit) {
        Ok(p) => {
            for file in std::iter::once(&p).chain(&screenshots) {
                emit_result_file(sink, ResultFileKind::Brief, file);
            }
            emit_brief_progress(
                sink,
                job_id,
                "brief-md-done",
                &format!("Markdown saved: {}", p.display()),
            );
            Some(p)
        }
        Err(e) => {
            emit_brief_progress(
                sink,
                job_id,
                "brief-md-warn",
                &format!("Markdown write failed (continuing with PDF): {e}"),
            );
            result.incomplete.missing_parts.push("markdown".to_string());
            None
        }
    };
    staged_pdf
        .and_then(|staged| staged.commit().map_err(|e| format!("Failed to write PDF: {e}")))
        .map_err(|e| format!("PDF rendering failed: {e}"))?;
    emit_result_file(sink, ResultFileKind::Brief, &pdf_path);

    // For the window only: it is not one of the documents a job reports.
    let data_path = out_dir.join(brief_result::file_name(stem, settings.brief_doc_mode));
    let written = serde_json::to_vec_pretty(&result)
        .map_err(|e| e.to_string())
        .and_then(|bytes| {
            settings_file::stage(&data_path, &bytes)
                .and_then(|staged| staged.commit())
                .map_err(|e| e.to_string())
        });
    if let Err(e) = written {
        emit_brief_progress(
            sink,
            job_id,
            "brief-data-warn",
            &format!("The summary could not be saved for showing in the app: {e}"),
        );
    }

    let saved = md_path
        .as_ref()
        .map(|p| format!("{} and {}", p.display(), pdf_path.display()))
        .unwrap_or_else(|| pdf_path.display().to_string());
    emit_brief_progress(
        sink, job_id, "brief-done",
        &format!("{mode_label} saved: {saved}"),
    );

    Ok(pdf_path)
}

// ── Helpers ────────────────────────────────────────────────────────────────────

fn emit_brief_progress(sink: &SinkHandle, job_id: &str, phase: &str, message: &str) {
    sink.emit(crate::progress::JobEvent::QueueJobProgress(QueueJobProgressEvent {
        job_id: job_id.to_string(),
        phase: phase.to_string(),
        message: message.to_string(),
        subtask_index: None,
        subtask_total: None,
        subtask_percent: None,
    }));
}

/// Detect hallucination loops: same line repeated 5+ times in a 100-line window.
fn detect_transcript_gaps(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return false;
    }
    for window in lines.windows(100.min(lines.len())) {
        let mut counts = std::collections::HashMap::new();
        for line in window {
            let trimmed = line.trim();
            if trimmed.len() > 10 {
                *counts.entry(trimmed).or_insert(0u32) += 1;
            }
        }
        if counts.values().any(|&c| c >= 5) {
            return true;
        }
    }
    false
}

/// Choose design-doc anchors.
///
/// - **FDD**: LLM timestamps are authoritative (like video-to-spec). Soft-snap to
///   a nearby scene-cut when one exists; never drop a moment just because ffmpeg
///   found few scene changes.
/// - **Brief**: ≤ `max_frames` scenes → keep all; else LLM pick hard-snapped to scenes.
async fn select_scene_anchors(
    provider: &dyn BriefProvider,
    transcript: &str,
    scenes: &[f64],
    max_frames: usize,
    mode: BriefDocMode,
    duration_secs: f64,
    cancel: &CancellationToken,
    sink: &SinkHandle,
    job_id: &str,
) -> Result<Vec<BriefAnchor>, String> {
    if matches!(mode, BriefDocMode::Fdd) {
        return select_fdd_anchors(
            provider,
            transcript,
            scenes,
            max_frames,
            duration_secs,
            cancel,
            sink,
            job_id,
        )
        .await;
    }

    if scenes.is_empty() {
        emit_brief_progress(
            sink,
            job_id,
            "brief-scenes-empty",
            "No scene changes detected — falling back to transcript heuristics.",
        );
        return Ok(heuristic_anchors(transcript, MIN_ANCHORS, max_frames));
    }

    if scenes.len() <= max_frames {
        return Ok(brief_frames::scenes_to_anchors(scenes));
    }

    emit_brief_progress(
        sink,
        job_id,
        "brief-scene-select",
        &format!("Too many scenes ({}) — asking LLM to pick up to {max_frames}…", scenes.len()),
    );

    match provider
        .detect_moments(transcript, MIN_ANCHORS, max_frames, cancel)
        .await
    {
        Ok(chosen) => Ok(snap_anchors_to_scenes(chosen, scenes, max_frames)),
        Err(e) if e == pipeline::JOB_CANCELLED_MSG => Err(e),
        Err(e) => {
            emit_brief_progress(
                sink,
                job_id,
                "brief-scene-select-fallback",
                &format!("LLM scene pick failed ({e}) — uniform sample of scene changes."),
            );
            let sampled = brief_frames::uniformly_sample(scenes, max_frames);
            Ok(brief_frames::scenes_to_anchors(&sampled))
        }
    }
}

/// FDD: transcript → LLM anchors at real timestamps (not limited by scene count).
async fn select_fdd_anchors(
    provider: &dyn BriefProvider,
    transcript: &str,
    scenes: &[f64],
    max_frames: usize,
    duration_secs: f64,
    cancel: &CancellationToken,
    sink: &SinkHandle,
    job_id: &str,
) -> Result<Vec<BriefAnchor>, String> {
    let want_max = FDD_MAX_ANCHORS.min(max_frames);
    let want_min = FDD_MIN_ANCHORS.min(want_max);

    emit_brief_progress(
        sink,
        job_id,
        "brief-scene-select",
        &format!(
            "FDD mode — asking LLM for {want_min}–{want_max} product moments (LLM timestamps, soft scene snap)…"
        ),
    );

    match provider
        .detect_moments(transcript, want_min, want_max, cancel)
        .await
    {
        Ok(chosen) => {
            let finalized = finalize_fdd_anchors(chosen, scenes, want_max, duration_secs);
            emit_brief_progress(
                sink,
                job_id,
                "brief-anchors-ready",
                &format!(
                    "FDD anchors ready: {} moment(s) (scenes available: {}, duration ≈ {:.0}s).",
                    finalized.len(),
                    scenes.len(),
                    duration_secs
                ),
            );
            Ok(finalized)
        }
        Err(e) if e == pipeline::JOB_CANCELLED_MSG => Err(e),
        Err(e) => {
            emit_brief_progress(
                sink,
                job_id,
                "brief-scene-select-fallback",
                &format!("FDD LLM anchors failed ({e}) — scenes/heuristics fallback."),
            );
            if !scenes.is_empty() {
                let sampled = brief_frames::uniformly_sample(scenes, want_max);
                Ok(brief_frames::scenes_to_anchors(&sampled))
            } else {
                Ok(heuristic_anchors(transcript, want_min, want_max))
            }
        }
    }
}

/// End of the last cue of a WebVTT transcript, in seconds.
fn last_cue_end(vtt: &str) -> Option<f64> {
    vtt.lines()
        .filter_map(|line| line.split_once("-->"))
        .filter_map(|(_, end)| {
            crate::brief_provider::parse_timestamp(end.split_whitespace().next()?)
        })
        .reduce(f64::max)
}

/// Rewrite the marks that point past the recording and can be read as
/// minutes:seconds. Everything else stays as the model wrote it.
fn repair_document_marks(doc: &mut crate::brief_provider::BriefDoc, recording_secs: f64) {
    use crate::brief_provider::{coerce_anchor_seconds, parse_timestamp, MARK_SLACK_SECS};

    let marks = doc
        .decisions
        .iter_mut()
        .chain(doc.open_questions.iter_mut())
        .map(|item| &mut item.timestamp)
        .chain(doc.action_items.iter_mut().map(|item| &mut item.timestamp))
        .chain(doc.business_rules.iter_mut().map(|rule| &mut rule.timestamp))
        .chain(doc.worked_examples.iter_mut().map(|ex| &mut ex.timestamp));
    for mark in marks {
        let repaired = parse_timestamp(mark)
            .filter(|&raw| raw > recording_secs + MARK_SLACK_SECS)
            .and_then(|raw| coerce_anchor_seconds(raw, recording_secs));
        if let Some(seconds) = repaired {
            *mark = format_hms_pipeline(seconds);
        }
    }
}

/// Keep LLM times; coerce to duration; optional soft-snap; gap; top up from scenes.
fn finalize_fdd_anchors(
    chosen: Vec<BriefAnchor>,
    scenes: &[f64],
    max_frames: usize,
    duration_secs: f64,
) -> Vec<BriefAnchor> {
    let mut ranked = chosen;
    ranked.sort_by(|a, b| {
        b.importance
            .cmp(&a.importance)
            .then(
                a.seconds
                    .partial_cmp(&b.seconds)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
    });

    let mut out: Vec<BriefAnchor> = Vec::new();
    for mut anchor in ranked {
        if out.len() >= max_frames {
            break;
        }
        let Some(secs) = crate::brief_provider::coerce_anchor_seconds(anchor.seconds, duration_secs)
            .or_else(|| {
                if duration_secs <= 1.0 && anchor.seconds.is_finite() {
                    Some(anchor.seconds.max(0.0))
                } else {
                    None
                }
            })
        else {
            continue;
        };
        // Screen has usually settled a beat after the spoken cue.
        anchor.seconds = (secs + FDD_ANCHOR_OFFSET_SECS).max(0.5);
        if duration_secs > 1.0 {
            anchor.seconds = anchor.seconds.min((duration_secs - 0.5).max(0.0));
        }

        if let Some(&scene) = scenes
            .iter()
            .min_by(|a, b| {
                (*a - anchor.seconds)
                    .abs()
                    .partial_cmp(&(*b - anchor.seconds).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .filter(|s| (*s - anchor.seconds).abs() <= FDD_SOFT_SNAP_SECS)
        {
            anchor.seconds = scene;
        }

        if out
            .iter()
            .any(|o| (o.seconds - anchor.seconds).abs() < FDD_MIN_GAP_SECS)
        {
            continue;
        }
        if anchor.label.trim().is_empty() {
            anchor.label = format!("moment_{:02}", out.len());
        }
        out.push(anchor);
    }

    // Top up from scene changes when the LLM returned too few.
    if out.len() < FDD_MIN_ANCHORS {
        for &scene in scenes {
            if out.len() >= max_frames {
                break;
            }
            if out
                .iter()
                .any(|o| (o.seconds - scene).abs() < FDD_MIN_GAP_SECS)
            {
                continue;
            }
            out.push(BriefAnchor {
                seconds: scene,
                label: format!("scene_{:02}", out.len()),
                reason: format!("Scene change at {}", format_hms_pipeline(scene)),
                importance: 2,
            });
        }
    }

    out.sort_by(|a, b| a.seconds.partial_cmp(&b.seconds).unwrap_or(std::cmp::Ordering::Equal));
    out.truncate(max_frames);
    out
}

/// Map LLM-chosen moments onto the nearest scene-change timestamps.
fn snap_anchors_to_scenes(
    chosen: Vec<BriefAnchor>,
    scenes: &[f64],
    max_frames: usize,
) -> Vec<BriefAnchor> {
    const MAX_SNAP_SECS: f64 = 20.0;
    let mut out: Vec<BriefAnchor> = Vec::new();
    let mut used: Vec<f64> = Vec::new();

    for mut anchor in chosen {
        let Some((scene, dist)) = scenes
            .iter()
            .map(|&s| (s, (s - anchor.seconds).abs()))
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        else {
            continue;
        };
        if dist > MAX_SNAP_SECS {
            continue;
        }
        if used.iter().any(|&u| (u - scene).abs() < 0.5) {
            continue;
        }
        anchor.seconds = scene;
        if anchor.label.is_empty() {
            anchor.label = format!("scene_{:02}", out.len());
        }
        used.push(scene);
        out.push(anchor);
        if out.len() >= max_frames {
            break;
        }
    }

    if out.len() < MIN_ANCHORS {
        for &scene in scenes {
            if out.len() >= max_frames {
                break;
            }
            if used.iter().any(|&u| (u - scene).abs() < 0.5) {
                continue;
            }
            out.push(BriefAnchor {
                seconds: scene,
                label: format!("scene_{:02}", out.len()),
                reason: format!("Scene change at {}", format_hms_pipeline(scene)),
                importance: 2,
            });
            used.push(scene);
        }
    }

    out.sort_by(|a, b| a.seconds.partial_cmp(&b.seconds).unwrap_or(std::cmp::Ordering::Equal));
    out.truncate(max_frames);
    out
}

fn format_hms_pipeline(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    format!(
        "{:02}:{:02}:{:02}",
        total / 3600,
        (total % 3600) / 60,
        total % 60
    )
}

/// Transcript heuristic when scene-detect found nothing.
fn heuristic_anchors(transcript: &str, min: usize, max: usize) -> Vec<BriefAnchor> {
    let deictic = [
        "here", "screen", "diagram", "code", "this", "look", "see", "table", "shown", "demo",
    ];

    let mut anchors: Vec<BriefAnchor> = Vec::new();
    let mut last_seconds = -60.0f64;

    for line in transcript.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if let Some(seconds) = parse_vtt_start_time(trimmed) {
            if seconds - last_seconds < 60.0 {
                continue;
            }
            last_seconds = seconds;
            anchors.push(BriefAnchor {
                seconds,
                label: format!("moment_{:02}", anchors.len() + 1),
                reason: String::new(),
                importance: 3,
            });
            if anchors.len() >= max {
                break;
            }
            continue;
        }

        let lower = trimmed.to_lowercase();
        if deictic.iter().any(|&d| lower.contains(d)) {
            if let Some(anchor) = anchors.last_mut() {
                if anchor.reason.is_empty() {
                    anchor.reason = trimmed.chars().take(120).collect();
                }
            }
        }
    }

    if anchors.len() < min {
        let total_lines = transcript.lines().count();
        let step = (total_lines / (min + 1)).max(1);
        let mut extra_idx = 0usize;
        for line in transcript.lines().step_by(step) {
            if anchors.len() >= min {
                break;
            }
            if let Some(seconds) = parse_vtt_start_time(line.trim()) {
                if !anchors.iter().any(|a| (a.seconds - seconds).abs() < 60.0) {
                    anchors.push(BriefAnchor {
                        seconds,
                        label: format!("frame_{extra_idx:02}"),
                        reason: String::new(),
                        importance: 2,
                    });
                    extra_idx += 1;
                }
            }
        }
        anchors.sort_by(|a, b| a.seconds.partial_cmp(&b.seconds).unwrap_or(std::cmp::Ordering::Equal));
    }

    anchors
}

/// Parse the start time from a VTT cue timestamp "HH:MM:SS.mmm --> HH:MM:SS.mmm".
fn parse_vtt_start_time(line: &str) -> Option<f64> {
    let arrow = line.find("-->")?;
    let start = &line[..arrow].trim();
    crate::brief_provider::parse_timestamp(start.split('.').next().unwrap_or(start))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "Check" must try the key in the window, not the one saved earlier.
    #[test]
    fn card100_the_check_takes_the_typed_gemini_key_first() {
        struct Saved;
        impl SecretStore for Saved {
            fn get(&self, _: SecretSlot) -> Result<Option<String>, String> {
                Ok(Some("saved".to_string()))
            }
            fn set(&self, _: SecretSlot, _: &str) -> Result<(), String> {
                Err("the check writes nothing".to_string())
            }
        }
        let gemini = |typed: &str| {
            TypedFirst { gemini: typed, saved: &Saved }
                .get(SecretSlot::GeminiApiKey)
                .unwrap()
        };
        assert_eq!(gemini("typed").as_deref(), Some("typed"));
        assert_eq!(gemini("").as_deref(), Some("saved"));
    }

    #[tokio::test]
    async fn card47_stop_during_document_generation_is_cancelled() {
        struct NullSink;
        impl crate::progress::ProgressSink for NullSink {
            fn emit(&self, _: crate::progress::JobEvent) {}
        }

        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("card47-cancel.txt");
        std::fs::write(&transcript, "A discussion about the release.").unwrap();
        let sink: SinkHandle = std::sync::Arc::new(NullSink);
        let cancel = CancellationToken::new();
        let result = run_pipeline_with_provider(
            &sink,
            "card47",
            &transcript,
            None,
            None,
            &AppSettings::default(),
            &cancel,
            Box::new(crate::brief_provider::MockProvider::failing_doc(
                pipeline::JOB_CANCELLED_MSG,
            )),
        )
        .await;

        assert_eq!(result.unwrap_err(), pipeline::JOB_CANCELLED_MSG);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn card47_brief_does_not_remove_another_runs_frames() {
        struct NullSink;
        impl crate::progress::ProgressSink for NullSink {
            fn emit(&self, _: crate::progress::JobEvent) {}
        }

        let other_run = tempfile::Builder::new()
            .prefix("v2t-brief-frames-")
            .tempdir()
            .unwrap();
        let other_frame = other_run.path().join("frame.png");
        std::fs::write(&other_frame, b"another run's frame").unwrap();
        let name = other_run.path().file_name().unwrap().to_str().unwrap();
        let stem = name.strip_prefix("v2t-brief-frames-").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join(format!("{stem}.txt"));
        std::fs::write(&transcript, "A discussion about the release.").unwrap();
        let sink: SinkHandle = std::sync::Arc::new(NullSink);
        let error = run_pipeline_with_provider(
            &sink,
            "card47",
            &transcript,
            None,
            None,
            &AppSettings::default(),
            &CancellationToken::new(),
            Box::new(crate::brief_provider::MockProvider::failing_doc("test failure")),
        )
        .await
        .unwrap_err();
        assert!(error.contains("test failure"));
        assert_eq!(std::fs::read(other_frame).unwrap(), b"another run's frame");
    }

    #[tokio::test]
    async fn card33_empty_transcript_reaches_provider() {
        struct NullSink;
        impl crate::progress::ProgressSink for NullSink {
            fn emit(&self, _: crate::progress::JobEvent) {}
        }

        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("card33-empty.txt");
        std::fs::write(&transcript, "").unwrap();
        let sink: SinkHandle = std::sync::Arc::new(NullSink);
        let result = run_pipeline_with_provider(
            &sink,
            "card33",
            &transcript,
            None,
            None,
            &AppSettings::default(),
            &CancellationToken::new(),
            Box::new(crate::brief_provider::MockProvider::failing_doc("provider reached")),
        ).await;
        assert!(result.unwrap_err().contains("provider reached"));
    }

    #[test]
    fn detect_gaps_repeated_lines() {
        let repeated = "let me share my screen\n".repeat(10);
        assert!(detect_transcript_gaps(&repeated));
    }

    #[test]
    fn detect_gaps_normal_text() {
        let text = "Hello world\nThis is a test\nDifferent content\nMore stuff";
        assert!(!detect_transcript_gaps(text));
    }

    #[test]
    fn parse_vtt_start_time_basic() {
        assert!(parse_vtt_start_time("00:05:30.000 --> 00:05:35.000").is_some());
        assert_eq!(parse_vtt_start_time("00:05:30.000 --> 00:05:35.000"), Some(330.0));
    }

    #[test]
    fn fdd_anchors_keep_llm_times_without_nearby_scene() {
        // Only early scenes — old hard-snap would drop mid-meeting LLM moments.
        let scenes = vec![1.0, 140.0, 154.0];
        let chosen = vec![
            BriefAnchor {
                seconds: 500.0,
                label: "hotfix_scope".into(),
                reason: "earnings without sync".into(),
                importance: 5,
            },
            BriefAnchor {
                seconds: 680.0,
                label: "ui_synced_flag".into(),
                reason: "synced to erp visibility".into(),
                importance: 5,
            },
            BriefAnchor {
                seconds: 1110.0,
                label: "popup_unsynced".into(),
                reason: "popup before statements".into(),
                importance: 4,
            },
        ];
        let out = finalize_fdd_anchors(chosen, &scenes, 20, 40.0 * 60.0);
        assert!(out.len() >= 3, "expected LLM moments kept, got {}", out.len());
        assert!(out.iter().any(|a| a.label == "hotfix_scope"));
        // +2s offset applied when not soft-snapped
        let hotfix = out.iter().find(|a| a.label == "hotfix_scope").unwrap();
        assert!((hotfix.seconds - 502.0).abs() < 0.01);
    }

    #[test]
    fn fdd_anchors_coerce_out_of_range_hour_bug() {
        let scenes: Vec<f64> = vec![];
        let chosen = vec![BriefAnchor {
            // Literal 08:01:19 → 28879s; means 00:08:01 = 481s on a 30min tape.
            seconds: crate::brief_provider::parse_timestamp("08:01:19").unwrap(),
            label: "hotfix_scope".into(),
            reason: "test".into(),
            importance: 5,
        }];
        let out = finalize_fdd_anchors(chosen, &scenes, 20, 30.0 * 60.0);
        assert_eq!(out.len(), 1);
        assert!((out[0].seconds - 483.0).abs() < 1.0, "got {}", out[0].seconds);
    }

    #[test]
    fn card48_nan_anchor_is_not_a_frame_at_the_start() {
        let chosen = vec![BriefAnchor {
            seconds: f64::NAN,
            label: "nan".into(),
            reason: String::new(),
            importance: 5,
        }];
        let out = finalize_fdd_anchors(chosen, &[], 20, 0.0);
        assert!(out.is_empty(), "got {} at {}", out.len(), out[0].seconds);
    }

    /// The mock document with the two given marks.
    struct Marks(&'static str, &'static str);

    #[async_trait::async_trait]
    impl BriefProvider for Marks {
        async fn detect_moments(
            &self,
            _: &str,
            _: usize,
            _: usize,
            _: &CancellationToken,
        ) -> Result<Vec<BriefAnchor>, String> {
            Ok(Vec::new())
        }

        async fn generate_doc(
            &self,
            transcript: &str,
            frames: &[BriefFrame],
            source_name: &str,
            cancel: &CancellationToken,
        ) -> Result<crate::brief_provider::BriefDoc, String> {
            let mut doc = crate::brief_provider::MockProvider::ok(0)
                .generate_doc(transcript, frames, source_name, cancel)
                .await?;
            doc.decisions[0].timestamp = self.0.into();
            doc.action_items[0].timestamp = self.1.into();
            Ok(doc)
        }
    }

    async fn markdown_with_marks(vtt_end: &str, marks: Marks) -> String {
        struct NullSink;
        impl crate::progress::ProgressSink for NullSink {
            fn emit(&self, _: crate::progress::JobEvent) {}
        }
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("card48.txt");
        let vtt = dir.path().join("card48.vtt");
        std::fs::write(&transcript, "A discussion.").unwrap();
        std::fs::write(
            &vtt,
            format!("WEBVTT\n\n00:00:01.000 --> {vtt_end} align:start\nA discussion.\n"),
        )
        .unwrap();
        let sink: SinkHandle = std::sync::Arc::new(NullSink);
        run_pipeline_with_provider(
            &sink,
            "card48",
            &transcript,
            Some(&vtt),
            None,
            &AppSettings::default(),
            &CancellationToken::new(),
            Box::new(marks),
        )
        .await
        .unwrap();
        let md = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|e| e == "md"))
            .expect("markdown");
        std::fs::read_to_string(md).unwrap()
    }

    #[tokio::test]
    async fn card48_document_keeps_marks_past_three_hours() {
        let md = markdown_with_marks("04:00:00.000", Marks("03:15:00", "03:59:00")).await;
        assert!(md.contains("03:15:00"), "{md}");
        assert!(md.contains("03:59:00"), "{md}");
    }

    #[tokio::test]
    async fn card48_document_repairs_marks_past_the_recording() {
        let md = markdown_with_marks("00:30:00.000", Marks("08:01:19", "08:55:00")).await;
        assert!(md.contains("00:08:01"), "{md}");
        assert!(md.contains("00:08:55"), "{md}");
    }

    /// Run the Brief on a made-up 1920×1080 video and return the ffmpeg command
    /// lines that took a frame. The stand-in ffmpeg only records what it is asked.
    #[cfg(windows)]
    async fn frame_commands(crop_setting: Option<bool>) -> Vec<String> {
        struct NullSink;
        impl crate::progress::ProgressSink for NullSink {
            fn emit(&self, _: crate::progress::JobEvent) {}
        }
        let dir = tempfile::tempdir().unwrap();
        let ffmpeg = dir.path().join("fake-ffmpeg.cmd");
        std::fs::write(
            &ffmpeg,
            "@echo off\r\necho %*>>\"%~dp0calls.log\"\r\necho Stream #0:0: Video: h264, yuv420p, 1920x1080, 30 fps 1>&2\r\nexit /b 0\r\n",
        )
        .unwrap();
        let transcript = dir.path().join("card48-crop.txt");
        std::fs::write(&transcript, "A discussion.").unwrap();
        let video = dir.path().join("card48-crop.mp4");
        std::fs::write(&video, "made up").unwrap();

        // Through JSON, as the settings arrive from the file.
        let mut json = serde_json::to_value(AppSettings::default()).unwrap();
        let fields = json.as_object_mut().unwrap();
        fields.insert("ffmpegPath".into(), ffmpeg.to_str().unwrap().into());
        match crop_setting {
            Some(on) => fields.insert("briefCropParticipantPanel".into(), on.into()),
            None => fields.remove("briefCropParticipantPanel"),
        };
        let settings: AppSettings = serde_json::from_value(json).unwrap();

        let sink: SinkHandle = std::sync::Arc::new(NullSink);
        run_pipeline_with_provider(
            &sink,
            "card48",
            &transcript,
            None,
            Some(&video),
            &settings,
            &CancellationToken::new(),
            Box::new(crate::brief_provider::MockProvider::ok(0)),
        )
        .await
        .unwrap();
        let log = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
        let frames: Vec<String> = log
            .lines()
            .filter(|line| line.contains("-frames:v"))
            .map(String::from)
            .collect();
        assert!(!frames.is_empty(), "no frame was asked for: {log}");
        frames
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn card48_participant_panel_is_cut_off_by_default_and_when_on() {
        // No key: settings saved before the setting existed.
        for setting in [None, Some(true)] {
            for line in frame_commands(setting).await {
                assert!(line.contains("crop=1613:994:0:0"), "{setting:?}: {line}");
            }
        }
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn card48_frames_are_whole_when_the_crop_is_off() {
        for line in frame_commands(Some(false)).await {
            assert!(!line.contains("crop="), "{line}");
            assert!(line.contains("scale="), "{line}");
        }
    }

    // Integration test omitted from unit tests (requires tauri mock app + AppHandle).
    // Covered by manual smoke test and e2e tests.
}
