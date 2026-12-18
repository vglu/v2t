use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

use crate::chunk_loop::{
    chunk_layout, run_split, ChunkCutter, ChunkDecode, ChunkDecoder, ChunkSpec, ChunkingProfile,
    FfmpegCutter, SplitRun,
};
use crate::decode_plan::HttpLaunch;
use crate::pipeline::JOB_CANCELLED_MSG;
use crate::transcript_cleanup::{ChunkBody, DecodedChunk, RecordCues};
use crate::timed_transcript::{
    build_cues_from_words, chunk_checkpoint_set_key, merge_overlapping_chunk_transcripts,
    plain_text_from_segments, require_timed_segments_for_export, secs_to_ms,
    sha256_file_hex, summarize_cue_quality, text_compression_ratio,
    validate_segments_against_media_duration, SegmentQualitySample,
    TimedSegment, TimedTranscript, TimedWord, CHUNK_OVERLAP_SECS, SEGMENT_END_DURATION_TOLERANCE_MS,
};

const HTTP_RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(2)];

const HTTP_TIMEOUT: Duration = Duration::from_secs(600);
pub(crate) const FFMPEG_CHUNK_TIMEOUT: Duration = Duration::from_secs(600);
/// Stay under typical 25 MB API limits (PCM 16 kHz mono ≈ 32kB/s).
pub(crate) const MAX_UPLOAD_BYTES: u64 = 22 * 1024 * 1024;
/// Media window length for split transcription (seconds).
///
/// Kept at 5 minutes so a single Local Whisper pass usually covers the whole
/// window. Empirically, 8-minute windows often lose the last ~2–3 minutes of
/// speech even when the audio is intact (see meeting-batch gap analysis).
pub(crate) const CHUNK_SECS: f64 = 300.0;
const WAV_HEADER_SKIP: u64 = 64;
pub(crate) const PCM_BYTES_PER_SEC: u64 = 32000;

/// Hard cap on transcription HTTP response bodies (including chunked transfer).
/// Verbose JSON for an 8-minute chunk is far smaller; this bounds memory.
pub const MAX_TRANSCRIPTION_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Deserialize)]
struct TranscriptionResponse {
    text: String,
}

#[derive(Debug, Deserialize)]
struct VerboseSegment {
    start: f64,
    end: f64,
    text: String,
    #[serde(default)]
    avg_logprob: Option<f64>,
    #[serde(default)]
    compression_ratio: Option<f64>,
    #[serde(default)]
    no_speech_prob: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct VerboseWord {
    start: f64,
    end: f64,
    #[serde(default)]
    word: Option<String>,
    #[serde(default)]
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct VerboseTranscriptionResponse {
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    segments: Option<Vec<VerboseSegment>>,
    #[serde(default)]
    words: Option<Vec<VerboseWord>>,
}

/// Outcome of a (possibly chunked) HTTP transcription.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimedTranscribeOutcome {
    pub transcript: TimedTranscript,
    /// Stable checkpoint directory used for resume; caller cleans up after pair save.
    #[serde(skip)]
    pub chunk_checkpoint_dir: Option<PathBuf>,
    /// Loop detection / span-retry stats for `.info.json` (local Whisper L2).
    pub asr_loop_quality: Option<crate::timed_transcript::AsrLoopQuality>,
    /// VAD gating + speech/total minutes for `.info.json` (TASK-ASR-L3).
    pub asr_vad: Option<crate::timed_transcript::AsrVadQuality>,
    /// Per-cue logprob/compression/no-speech summary (TASK-ASR-L4).
    pub asr_cue_quality: Option<crate::timed_transcript::AsrCueQuality>,
    /// Actual local decoder attempts, including those restored from checkpoints.
    pub asr_decode_runs: Vec<crate::timed_transcript::AsrDecodeRun>,
    /// The cues behind the transcript for the record store (card 145). `None`
    /// without phrase times: no WebVTT, or an older cached pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) record_cues: Option<RecordCues>,
}

pub fn parse_transcription_json(body: &str) -> Result<String, String> {
    let v: TranscriptionResponse =
        serde_json::from_str(body).map_err(|e| format!("Invalid transcription JSON: {e}"))?;
    Ok(v.text)
}

/// Parse OpenAI-compatible `verbose_json` into a timed transcript.
///
/// Missing / empty / invalid `segments` for a nonempty body is a fatal compatibility error
/// (no synthetic timestamps). Empty text on any returned segment is also fatal.
/// When `media_duration_ms` is set, the latest segment end must not exceed
/// duration + [`SEGMENT_END_DURATION_TOLERANCE_MS`] (no unit guessing).
pub fn parse_verbose_transcription_json(
    body: &str,
    base_url: &str,
    model: &str,
    media_duration_ms: Option<u64>,
) -> Result<TimedTranscript, String> {
    Ok(parse_verbose_transcription_json_with_quality(body, base_url, model, media_duration_ms)?.0)
}

pub fn parse_verbose_transcription_json_with_quality(
    body: &str,
    base_url: &str,
    model: &str,
    media_duration_ms: Option<u64>,
) -> Result<(TimedTranscript, Vec<SegmentQualitySample>), String> {
    let parsed: VerboseTranscriptionResponse = serde_json::from_str(body).map_err(|e| {
        http_timestamp_incompatibility_error(base_url, model, &format!("invalid JSON ({e})"))
    })?;

    let text_from_root = parsed.text.as_deref().unwrap_or("").trim().to_string();
    let words_raw = parsed.words.unwrap_or_default();
    let segments_raw = parsed.segments.unwrap_or_default();
    let quality_samples = quality_samples_from_verbose_segments(&segments_raw);

    let segments =
        if let Some(from_words) = try_segments_from_verbose_words(&words_raw, base_url, model)? {
            from_words
        } else if !segments_raw.is_empty() {
            parse_verbose_segments(&segments_raw, base_url, model)?
        } else if text_from_root.is_empty() {
            return Ok((TimedTranscript::plain_text_only(String::new()), Vec::new()));
        } else {
            return Err(http_timestamp_incompatibility_error(
                base_url,
                model,
                "response had neither usable words nor segments",
            ));
        };

    let text = if segments.is_empty() {
        text_from_root
    } else {
        plain_text_from_segments(&segments)
    };

    if !text.trim().is_empty() && segments.is_empty() {
        return Err(http_timestamp_incompatibility_error(
            base_url,
            model,
            "timestamps were present but none were usable",
        ));
    }

    if let Some(duration_ms) = media_duration_ms {
        validate_segments_against_media_duration(
            &segments,
            duration_ms,
            SEGMENT_END_DURATION_TOLERANCE_MS,
        )
        .map_err(|detail| http_timestamp_incompatibility_error(base_url, model, &detail))?;
    }

    Ok((TimedTranscript { text, segments }, quality_samples))
}

fn quality_samples_from_verbose_segments(segments: &[VerboseSegment]) -> Vec<SegmentQualitySample> {
    let mut out = Vec::new();
    for segment in segments {
        if !segment.start.is_finite() || !segment.end.is_finite() {
            continue;
        }
        let start_ms = secs_to_ms(segment.start);
        let end_ms = secs_to_ms(segment.end);
        if end_ms <= start_ms {
            continue;
        }
        let text = segment.text.trim();
        let compression_ratio = segment.compression_ratio.or_else(|| {
            if text.is_empty() {
                None
            } else {
                Some(text_compression_ratio(text))
            }
        });
        if segment.avg_logprob.is_none()
            && compression_ratio.is_none()
            && segment.no_speech_prob.is_none()
        {
            continue;
        }
        out.push(SegmentQualitySample {
            start_ms,
            end_ms,
            avg_logprob: segment.avg_logprob,
            compression_ratio,
            no_speech_prob: segment.no_speech_prob,
        });
    }
    out
}

fn try_segments_from_verbose_words(
    words_raw: &[VerboseWord],
    base_url: &str,
    model: &str,
) -> Result<Option<Vec<TimedSegment>>, String> {
    if words_raw.is_empty() {
        return Ok(None);
    }
    let mut words = Vec::with_capacity(words_raw.len());
    for (index, word) in words_raw.iter().enumerate() {
        if !word.start.is_finite() || !word.end.is_finite() {
            return Err(http_timestamp_incompatibility_error(
                base_url,
                model,
                &format!("word {index} has non-finite start/end"),
            ));
        }
        let start_ms = secs_to_ms(word.start);
        let end_ms = secs_to_ms(word.end);
        if end_ms <= start_ms {
            return Err(http_timestamp_incompatibility_error(
                base_url,
                model,
                &format!("word {index} has end <= start"),
            ));
        }
        let text = word
            .word
            .as_deref()
            .or(word.text.as_deref())
            .unwrap_or("")
            .trim();
        if text.is_empty() {
            continue;
        }
        words.push(TimedWord {
            start_ms,
            end_ms,
            text: text.to_string(),
            speaker: None,
        });
    }
    if words.is_empty() {
        return Ok(None);
    }
    let segments = build_cues_from_words(&words)
        .map_err(|detail| http_timestamp_incompatibility_error(base_url, model, &detail))?;
    if segments.is_empty() {
        return Ok(None);
    }
    Ok(Some(segments))
}

fn parse_verbose_segments(
    segments_raw: &[VerboseSegment],
    base_url: &str,
    model: &str,
) -> Result<Vec<TimedSegment>, String> {
    let mut segments = Vec::with_capacity(segments_raw.len());
    for (index, segment) in segments_raw.iter().enumerate() {
        if !segment.start.is_finite() || !segment.end.is_finite() {
            return Err(http_timestamp_incompatibility_error(
                base_url,
                model,
                &format!("segment {index} has non-finite start/end"),
            ));
        }
        let start_ms = secs_to_ms(segment.start);
        let end_ms = secs_to_ms(segment.end);
        if end_ms <= start_ms {
            return Err(http_timestamp_incompatibility_error(
                base_url,
                model,
                &format!("segment {index} has end <= start"),
            ));
        }
        let text = segment.text.trim();
        if text.is_empty() {
            return Err(http_timestamp_incompatibility_error(
                base_url,
                model,
                &format!("segment {index} has empty text"),
            ));
        }
        segments.push(TimedSegment {
            start_ms,
            end_ms,
            text: text.to_string(),
            speaker: None,
        });
    }
    Ok(segments)
}

pub(crate) fn http_timestamp_incompatibility_error(
    base_url: &str,
    model: &str,
    detail: &str,
) -> String {
    format!(
        "HTTP API WebVTT export failed: provider at {base_url} (model {model}) did not return segment timestamps ({detail}). Disable \"Export WebVTT\" or use a timestamp-capable endpoint / Local Whisper / Browser mode."
    )
}

/// OpenAI-compatible `POST {base}/audio/transcriptions` (multipart).
pub async fn transcribe_wav_file(
    wav_path: &Path,
    base_url: &str,
    model: &str,
    api_key: &str,
    language: Option<&str>,
    export_webvtt: bool,
    cancel: &CancellationToken,
) -> Result<TimedTranscript, String> {
    let request = transcribe_wav_file_inner(
        wav_path,
        base_url,
        model,
        api_key,
        language,
        export_webvtt,
        false,
        cancel,
    );
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(JOB_CANCELLED_MSG.to_string()),
        r = request => r.map_err(|failure| match failure {
            RequestFailure::Error(message) => message,
            // Only a request for the record's times is refused.
            RequestFailure::Refused(status) => format!("Transcription API error {status}"),
        }),
    }
}

/// One piece of a track, as the launch asks. With `shadow_timings` (card 147)
/// the text is that of a plain request and the segments are for the record
/// only. A provider that refuses is asked once more the plain way, and
/// `launch.times_refused` keeps the rest of the job plain. After a 5xx that plain request is sent
/// once, with no retries: its error is the job's.
async fn transcribe_piece(
    wav_path: &Path,
    launch: &HttpLaunch,
    api_key: &str,
    cancel: &CancellationToken,
) -> Result<TimedTranscript, String> {
    let language = launch.language.as_deref();
    if launch.shadow_timings && !launch.times_refused.get() {
        let request = transcribe_wav_file_inner(
            wav_path,
            &launch.base_url,
            &launch.model,
            api_key,
            language,
            false,
            true,
            cancel,
        );
        let answer = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(JOB_CANCELLED_MSG.to_string()),
            r = request => r,
        };
        match answer {
            Ok(transcript) => return Ok(transcript),
            Err(RequestFailure::Error(message)) => return Err(message),
            Err(RequestFailure::Refused(status)) => {
                // The job's other tracks go plain at once (card 168).
                launch.times_refused.set();
                crate::word_log::note_untimed(format!(
                    "the provider refused the request for times (HTTP {status})"
                ));
                if status >= 500 {
                    return transcribe_once_plain(wav_path, launch, api_key, cancel).await;
                }
            }
        }
    }
    transcribe_wav_file(
        wav_path,
        &launch.base_url,
        &launch.model,
        api_key,
        language,
        launch.export_webvtt,
        cancel,
    )
    .await
}

/// One plain request, never retried.
async fn transcribe_once_plain(
    wav_path: &Path,
    launch: &HttpLaunch,
    api_key: &str,
    cancel: &CancellationToken,
) -> Result<TimedTranscript, String> {
    let request = transcribe_wav_http_once(
        wav_path,
        &launch.base_url,
        &launch.model,
        api_key,
        launch.language.as_deref(),
        false,
        false,
    );
    let answer = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(JOB_CANCELLED_MSG.to_string()),
        r = request => r,
    };
    match answer {
        TranscribeAttempt::Ok(transcript) => Ok(transcript),
        TranscribeAttempt::Fatal(message)
        | TranscribeAttempt::Retry(message)
        | TranscribeAttempt::Throttled(message, _)
        | TranscribeAttempt::ServerError(_, message, _) => Err(message),
        TranscribeAttempt::Refused(status) => Err(format!("Transcription API error {status}")),
    }
}

/// The segments of a `verbose_json` answer whose text is read as a plain one.
/// An answer with no usable times keeps its text: it is paid for.
fn record_segments(body: &str, wav_path: &Path, text: &str) -> Vec<TimedSegment> {
    let cues = match (serde_json::from_str(body), wav_duration_ms(wav_path)) {
        (Ok(answer), Ok(duration_ms)) => record_cues_of(
            answer,
            duration_ms.saturating_add(SEGMENT_END_DURATION_TOLERANCE_MS),
        ),
        _ => Vec::new(),
    };
    if cues.is_empty() && !text.trim().is_empty() {
        crate::word_log::note_untimed("the provider answered with no usable times");
    }
    cues
}

/// The record's phrases of one answer. The segments carry the punctuation of
/// the text, so they come first and the words only give them their word times;
/// the words make the phrases where there are no segments. Unlike the WebVTT
/// parse, a bad item does not fail the rest.
fn record_cues_of(answer: VerboseTranscriptionResponse, limit_ms: u64) -> Vec<TimedSegment> {
    let words: Vec<TimedWord> = answer
        .words
        .unwrap_or_default()
        .iter()
        .filter(|word| word.start.is_finite() && word.end.is_finite())
        .filter_map(|word| {
            let text = word.word.as_deref().or(word.text.as_deref())?.trim();
            let start_ms = secs_to_ms(word.start);
            (!text.is_empty()).then(|| TimedWord {
                start_ms,
                end_ms: secs_to_ms(word.end).max(start_ms),
                text: text.to_string(),
                speaker: None,
            })
        })
        .collect();

    let segments = answer.segments.unwrap_or_default();
    if segments.is_empty() {
        let cues = build_cues_from_words(&words).unwrap_or_default();
        let inside = cues.iter().all(|cue| cue.end_ms <= limit_ms);
        return if inside { cues } else { Vec::new() };
    }

    let mut cues: Vec<TimedSegment> = Vec::new();
    // Text of segments with bad bounds before the first good one.
    let mut unplaced = String::new();
    for segment in &segments {
        let text = segment.text.trim();
        if text.is_empty() {
            continue;
        }
        let (start_ms, end_ms) = (secs_to_ms(segment.start), secs_to_ms(segment.end));
        let timed = segment.start.is_finite()
            && segment.end.is_finite()
            && end_ms > start_ms
            && end_ms <= limit_ms;
        if timed {
            cues.push(TimedSegment {
                start_ms,
                end_ms,
                text: format!("{unplaced}{text}"),
                speaker: None,
            });
            unplaced.clear();
        } else if let Some(previous) = cues.last_mut() {
            // Its words stay in the record, without times of their own.
            previous.text.push(' ');
            previous.text.push_str(text);
        } else {
            unplaced.push_str(text);
            unplaced.push(' ');
        }
    }

    // A word belongs to the last segment that began before it.
    let mut spoken: Vec<Vec<TimedWord>> = vec![Vec::new(); cues.len()];
    for word in words {
        let at = cues.iter().rposition(|cue| cue.start_ms <= word.start_ms);
        if let Some(of_cue) = spoken.get_mut(at.unwrap_or(0)) {
            of_cue.push(word);
        }
    }
    for (cue, of_cue) in cues.iter().zip(&spoken) {
        crate::word_log::note(cue, of_cue);
    }
    cues
}

#[derive(Debug)]
enum TranscribeAttempt {
    Ok(TimedTranscript),
    Fatal(String),
    Retry(String),
    /// A 429 or a response with `Retry-After`: retry later than usual. Holds
    /// the wait the server asked for, if it named one.
    Throttled(String, Option<Duration>),
    /// A 4xx to the request for times (card 147).
    Refused(u16),
    /// A 5xx to the request for times: retried like any other, and when the
    /// retries are spent the provider is asked once the plain way.
    ServerError(u16, String, Option<Duration>),
}

/// Why a request gave no transcript.
#[derive(Debug)]
enum RequestFailure {
    Error(String),
    /// The provider refused the request for times, or kept failing on it
    /// (a 5xx status); a plain one may still work.
    Refused(u16),
}

/// Waits after a 429 that names no `Retry-After`.
const RATE_LIMIT_DELAYS: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(15)];
/// A longer `Retry-After` is cut to this.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(60);

/// `Retry-After` in seconds; the HTTP-date form is not read.
fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    let value = headers.get(reqwest::header::RETRY_AFTER)?.to_str().ok()?;
    let secs = value.trim().parse().ok()?;
    Some(Duration::from_secs(secs).min(MAX_RETRY_AFTER))
}

pub(crate) fn http_status_is_retryable(status: u16) -> bool {
    status == 429 || (500..=599).contains(&status)
}

fn reqwest_error_is_retryable(e: &reqwest::Error) -> bool {
    e.is_timeout() || e.is_connect() || e.is_request()
}

async fn sleep_or_cancel(duration: Duration, cancel: &CancellationToken) -> Result<(), String> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(JOB_CANCELLED_MSG.to_string()),
        _ = tokio::time::sleep(duration) => Ok(()),
    }
}

async fn read_response_body_capped(resp: reqwest::Response) -> Result<String, TranscribeAttempt> {
    if let Some(len) = resp.content_length() {
        if len as usize > MAX_TRANSCRIPTION_RESPONSE_BYTES {
            return Err(TranscribeAttempt::Fatal(format!(
                "Transcription response Content-Length {len} exceeds cap of {MAX_TRANSCRIPTION_RESPONSE_BYTES} bytes"
            )));
        }
    }

    let mut body = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk
            .map_err(|e| TranscribeAttempt::Retry(format!("Failed to read response body: {e}")))?;
        if body.len().saturating_add(chunk.len()) > MAX_TRANSCRIPTION_RESPONSE_BYTES {
            return Err(TranscribeAttempt::Fatal(format!(
                "Transcription response body exceeds cap of {MAX_TRANSCRIPTION_RESPONSE_BYTES} bytes"
            )));
        }
        body.extend_from_slice(&chunk);
    }
    String::from_utf8(body).map_err(|e| {
        TranscribeAttempt::Fatal(format!("Transcription response body is not UTF-8: {e}"))
    })
}

fn wav_duration_ms(wav_path: &Path) -> Result<u64, String> {
    let payload = pcm_payload_bytes(wav_path)?;
    let secs = payload as f64 / PCM_BYTES_PER_SEC as f64;
    Ok(secs_to_ms(secs))
}

async fn transcribe_wav_http_once(
    wav_path: &Path,
    base_url: &str,
    model: &str,
    api_key: &str,
    language: Option<&str>,
    export_webvtt: bool,
    ask_times: bool,
) -> TranscribeAttempt {
    let key = api_key.trim();
    if key.is_empty() {
        return TranscribeAttempt::Fatal("API key is empty (Settings)".to_string());
    }

    let base = base_url.trim_end_matches('/');
    if base.trim().is_empty() {
        return TranscribeAttempt::Fatal("API base URL is empty (Settings)".to_string());
    }
    let url = format!("{base}/audio/transcriptions");

    let file_bytes = match fs::read(wav_path) {
        Ok(b) => b,
        Err(e) => return TranscribeAttempt::Fatal(format!("Failed to read WAV: {e}")),
    };

    let part = match reqwest::multipart::Part::bytes(file_bytes)
        .file_name("audio.wav")
        .mime_str("audio/wav")
    {
        Ok(p) => p,
        Err(e) => return TranscribeAttempt::Fatal(format!("multipart: {e}")),
    };

    let mut form = reqwest::multipart::Form::new()
        .part("file", part)
        .text("model", model.to_string());

    if export_webvtt || ask_times {
        form = form
            .text("response_format", "verbose_json".to_string())
            .text("timestamp_granularities[]", "segment".to_string())
            .text("timestamp_granularities[]", "word".to_string());
    }

    if let Some(lang) = language {
        let t = lang.trim();
        if !t.is_empty() {
            form = form.text("language", t.to_string());
        }
    }

    let client = match reqwest::Client::builder().timeout(HTTP_TIMEOUT).build() {
        Ok(c) => c,
        Err(e) => return TranscribeAttempt::Fatal(format!("HTTP client: {e}")),
    };

    let resp = match client
        .post(&url)
        .header("Authorization", format!("Bearer {key}"))
        .multipart(form)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            let msg = format!("Transcription request failed: {e}");
            if reqwest_error_is_retryable(&e) {
                return TranscribeAttempt::Retry(msg);
            }
            return TranscribeAttempt::Fatal(msg);
        }
    };

    let status = resp.status();
    let asked_wait = retry_after(resp.headers());
    let body = match read_response_body_capped(resp).await {
        Ok(b) => b,
        Err(attempt) => return attempt,
    };

    if !status.is_success() {
        // Redact the key before truncating: a server that echoes the
        // Authorization header back must not leak it into the job's error.
        let safe = if key.is_empty() { body.clone() } else { body.replace(key, "[redacted]") };
        let tail: String = safe.chars().take(800).collect();
        let msg = format!("Transcription API error {}: {}", status.as_u16(), tail);
        if ask_times && status.is_server_error() {
            return TranscribeAttempt::ServerError(status.as_u16(), msg, asked_wait);
        }
        if http_status_is_retryable(status.as_u16()) {
            if status.as_u16() == 429 || asked_wait.is_some() {
                return TranscribeAttempt::Throttled(msg, asked_wait);
            }
            return TranscribeAttempt::Retry(msg);
        }
        if ask_times && status.is_client_error() {
            return TranscribeAttempt::Refused(status.as_u16());
        }
        return TranscribeAttempt::Fatal(msg);
    }

    if export_webvtt {
        let duration_ms = match wav_duration_ms(wav_path) {
            Ok(ms) => Some(ms),
            Err(e) => return TranscribeAttempt::Fatal(e),
        };
        match parse_verbose_transcription_json(&body, base, model, duration_ms) {
            Ok(t) => TranscribeAttempt::Ok(t),
            // Compatibility miss on HTTP 200 is fatal — do not retry the same plain/no-segment shape.
            Err(e) => TranscribeAttempt::Fatal(e),
        }
    } else {
        match parse_transcription_json(&body) {
            Ok(t) => {
                let mut transcript = TimedTranscript::plain_text_only(t);
                if ask_times {
                    transcript.segments = record_segments(&body, wav_path, &transcript.text);
                }
                TranscribeAttempt::Ok(transcript)
            }
            Err(e) => TranscribeAttempt::Fatal(e),
        }
    }
}

async fn transcribe_wav_file_inner(
    wav_path: &Path,
    base_url: &str,
    model: &str,
    api_key: &str,
    language: Option<&str>,
    export_webvtt: bool,
    ask_times: bool,
    cancel: &CancellationToken,
) -> Result<TimedTranscript, RequestFailure> {
    let mut last_err = String::new();
    // The status of the last attempt, when it was a 5xx to a request for times.
    let mut server_error = None;
    let mut next_wait = Duration::ZERO;
    for attempt in 0..3 {
        if attempt > 0 {
            sleep_or_cancel(next_wait, cancel)
                .await
                .map_err(RequestFailure::Error)?;
        }
        let usual_wait = HTTP_RETRY_DELAYS.get(attempt).copied().unwrap_or_default();
        let answer = transcribe_wav_http_once(
            wav_path,
            base_url,
            model,
            api_key,
            language,
            export_webvtt,
            ask_times,
        )
        .await;
        server_error = None;
        match answer {
            TranscribeAttempt::Ok(s) => return Ok(s),
            TranscribeAttempt::Fatal(e) => return Err(RequestFailure::Error(e)),
            TranscribeAttempt::Refused(status) => return Err(RequestFailure::Refused(status)),
            TranscribeAttempt::Retry(msg) => {
                last_err = msg;
                next_wait = usual_wait;
            }
            TranscribeAttempt::ServerError(status, msg, asked) => {
                server_error = Some(status);
                last_err = msg;
                next_wait = asked.map_or(usual_wait, |wait| wait.max(usual_wait));
            }
            TranscribeAttempt::Throttled(msg, asked) => {
                last_err = msg;
                let wait = asked
                    .or_else(|| RATE_LIMIT_DELAYS.get(attempt).copied())
                    .unwrap_or_default();
                next_wait = wait.max(usual_wait);
            }
        }
    }
    Err(match server_error {
        Some(status) => RequestFailure::Refused(status),
        None => RequestFailure::Error(last_err),
    })
}

pub(crate) fn pcm_payload_bytes(path: &Path) -> Result<u64, String> {
    let len = fs::metadata(path)
        .map_err(|e| format!("metadata: {e}"))?
        .len();
    Ok(len.saturating_sub(WAV_HEADER_SKIP))
}

/// Build a stable checkpoint-set key from WAV content + transcription contract.
///
/// `provider_scope` is a normalized HTTP `api_base_url` or [`LOCAL_WHISPER_PROVIDER_SCOPE`].
pub fn build_chunk_checkpoint_key(
    wav_path: &Path,
    mode: &str,
    provider_scope: &str,
    model: &str,
    language: Option<&str>,
    export_webvtt: bool,
) -> Result<String, String> {
    use crate::timed_transcript::CHECKPOINT_SCHEMA_VERSION;
    let content = sha256_file_hex(wav_path)?;
    Ok(chunk_checkpoint_set_key(
        &content,
        mode,
        provider_scope,
        model,
        language,
        export_webvtt,
        CHECKPOINT_SCHEMA_VERSION,
        CHUNK_SECS,
    ))
}

pub(crate) fn api_chunk_checkpoint_path(checkpoint_dir: &Path, i: u32, timed: bool) -> PathBuf {
    let ext = if timed { "json" } else { "txt" };
    checkpoint_dir.join(format!("chunk-{i}.{ext}"))
}

pub(crate) fn read_plain_checkpoint(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(saved) if !saved.trim().is_empty() => Ok(Some(saved)),
        Ok(_) => Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("read checkpoint: {e}")),
    }
}

/// `chunk-{i}.times.json` next to `chunk-{i}.txt` (card 168).
fn times_checkpoint_path(text_path: &Path) -> PathBuf {
    text_path.with_extension("times.json")
}

/// Saves the record's times of a plain chunk, relative to the chunk: a JSON array
/// of `TimedSegment` (camelCase `startMs`, `endMs`, `text`), as the segments of a
/// timed checkpoint. A chunk without times leaves no file (and drops a stale one).
pub(crate) fn write_times_checkpoint(
    text_path: &Path,
    segments: &[TimedSegment],
) -> Result<(), String> {
    let path = times_checkpoint_path(text_path);
    if segments.is_empty() {
        let _ = fs::remove_file(&path);
        return Ok(());
    }
    let json = serde_json::to_vec(segments).map_err(|e| format!("times checkpoint: {e}"))?;
    crate::settings_file::write_atomic(&path, &json)
        .map_err(|e| format!("write times checkpoint: {e}"))
}

/// The times saved by [`write_times_checkpoint`]; `None` when there is no usable file.
pub(crate) fn read_times_checkpoint(text_path: &Path) -> Option<Vec<TimedSegment>> {
    let body = fs::read_to_string(times_checkpoint_path(text_path)).ok()?;
    serde_json::from_str::<Vec<TimedSegment>>(&body)
        .ok()
        .filter(|segments| !segments.is_empty())
}

/// If WAV is large, split with ffmpeg into ~8 min PCM chunks, transcribe each, join text.
///
/// `work_dir` holds temporary chunk WAV files. `checkpoint_dir` is a stable app-data
/// cache keyed by content+settings so retries across unique work dirs can resume.
///
/// The request fields come from `launch` (the decode plan), the key from the job.
#[allow(clippy::too_many_arguments)]
pub async fn transcribe_wav_maybe_split(
    wav_path: &Path,
    ffmpeg: &Path,
    work_dir: &Path,
    checkpoint_dir: &Path,
    launch: &HttpLaunch,
    api_key: &str,
    cancel: &CancellationToken,
) -> Result<TimedTranscribeOutcome, String> {
    let mut cutter = FfmpegCutter {
        ffmpeg,
        wav: wav_path,
        cancel,
        cut_failure: ChunkingProfile::http().cut_failure,
    };
    transcribe_wav_maybe_split_with(
        &mut cutter,
        wav_path,
        work_dir,
        checkpoint_dir,
        launch,
        api_key,
        cancel,
    )
    .await
}

/// [`transcribe_wav_maybe_split`] with the cut behind the [`ChunkCutter`] seam.
#[allow(clippy::too_many_arguments)]
async fn transcribe_wav_maybe_split_with<C: ChunkCutter>(
    cutter: &mut C,
    wav_path: &Path,
    work_dir: &Path,
    checkpoint_dir: &Path,
    launch: &HttpLaunch,
    api_key: &str,
    cancel: &CancellationToken,
) -> Result<TimedTranscribeOutcome, String> {
    let export_webvtt = launch.export_webvtt;
    let payload = pcm_payload_bytes(wav_path)?;
    let layout = chunk_layout(payload, export_webvtt);
    let duration_sec = layout.duration_sec;
    if !layout.split {
        let mut transcript =
            transcribe_piece(wav_path, launch, api_key, cancel).await?;
        require_timed_segments_for_export(&transcript, export_webvtt, "HTTP API")?;
        // Taken out first: the files and the report see a plain transcript.
        let shadow = launch
            .shadow_timings
            .then(|| std::mem::take(&mut transcript.segments))
            .filter(|segments| !segments.is_empty());
        let total_ms = secs_to_ms(duration_sec);
        let asr_vad = Some(crate::timed_transcript::compute_asr_vad_quality(
            &transcript,
            total_ms,
            false,
            None,
        ))
        .filter(|q| !q.is_empty());
        // HTTP verbose_json metrics are optional; compression_ratio still comes from cue text.
        let asr_cue_quality = Some(summarize_cue_quality(&transcript, &[]))
            .filter(|q| !q.is_empty());
        let record_cues = match shadow {
            Some(segments) => Some(RecordCues::all_speech(&segments)),
            None => http_record_cues(&transcript, export_webvtt),
        };
        return Ok(TimedTranscribeOutcome {
            record_cues,
            transcript,
            chunk_checkpoint_dir: None,
            asr_loop_quality: None,
            asr_vad,
            asr_cue_quality,
            asr_decode_runs: Vec::new(),
        });
    }

    let mut decoder = HttpChunkDecoder {
        launch,
        api_key,
        cancel,
    };
    let split = run_split(
        SplitRun {
            layout: &layout,
            profile: ChunkingProfile::http(),
            export_webvtt,
            work_dir,
            checkpoint_dir,
            cancel,
        },
        cutter,
        &mut decoder,
    )
    .await?;
    finish_http_chunks(split.chunks, export_webvtt, duration_sec, checkpoint_dir)
}

/// The HTTP path writes no lost markers: every timed cue is speech.
fn http_record_cues(transcript: &TimedTranscript, export_webvtt: bool) -> Option<RecordCues> {
    export_webvtt.then(|| RecordCues::all_speech(&transcript.segments))
}

/// Production [`ChunkDecoder`] of the HTTP engine: one request per chunk, and the
/// provider's answer must carry timed segments when WebVTT is asked for.
struct HttpChunkDecoder<'a> {
    launch: &'a HttpLaunch,
    api_key: &'a str,
    cancel: &'a CancellationToken,
}

impl ChunkDecoder for HttpChunkDecoder<'_> {
    async fn decode_chunk(&mut self, wav: &Path, _spec: &ChunkSpec) -> Result<ChunkDecode, String> {
        let piece = transcribe_piece(
            wav,
            self.launch,
            self.api_key,
            self.cancel,
        )
        .await?;
        require_timed_segments_for_export(&piece, self.launch.export_webvtt, "HTTP API")?;
        Ok(ChunkDecode {
            transcript: piece,
            samples: Vec::new(),
            runs: Vec::new(),
        })
    }
}

/// Joins the chunks of an HTTP run (the provider's text rules, not the local
/// cleanup: owner decision "c" of card 14) and builds the outcome.
fn finish_http_chunks(
    chunks: Vec<DecodedChunk>,
    export_webvtt: bool,
    duration_sec: f64,
    checkpoint_dir: &Path,
) -> Result<TimedTranscribeOutcome, String> {
    let shadow = shadow_of(&chunks);
    let chunks: Vec<(u64, TimedTranscript)> = chunks
        .into_iter()
        .map(|chunk| {
            let transcript = match chunk.body {
                ChunkBody::Timed(transcript) => transcript,
                ChunkBody::Plain { text, .. } => TimedTranscript::plain_text_only(text),
            };
            (chunk.start_ms, transcript)
        })
        .collect();
    let transcript = if export_webvtt {
        let overlap_ms = secs_to_ms(CHUNK_OVERLAP_SECS);
        merge_overlapping_chunk_transcripts(chunks, overlap_ms)?
    } else {
        TimedTranscript::plain_text_only(
            chunks
                .into_iter()
                .map(|(_, t)| t.text)
                .collect::<Vec<_>>()
                .join("\n\n"),
        )
    };

    let total_ms = secs_to_ms(duration_sec);
    let asr_vad = Some(crate::timed_transcript::compute_asr_vad_quality(
        &transcript,
        total_ms,
        false,
        None,
    ))
    .filter(|q| !q.is_empty());
    let asr_cue_quality = Some(summarize_cue_quality(&transcript, &[]))
        .filter(|q| !q.is_empty());
    let record_cues = match shadow {
        Some(segments) => Some(RecordCues::all_speech(&segments)),
        None => http_record_cues(&transcript, export_webvtt),
    };
    Ok(TimedTranscribeOutcome {
        record_cues,
        transcript,
        chunk_checkpoint_dir: Some(checkpoint_dir.to_path_buf()),
        asr_loop_quality: None,
        asr_vad,
        asr_cue_quality,
        asr_decode_runs: Vec::new(),
    })
}

/// The record's times of plain chunks on the track timeline; chunks without
/// WebVTT do not overlap. All or nothing. The HTTP path keeps loops as they are.
fn shadow_of(chunks: &[DecodedChunk]) -> Option<Vec<TimedSegment>> {
    let mut out = Vec::new();
    for chunk in chunks {
        let ChunkBody::Plain {
            shadow: Some(segments),
            ..
        } = &chunk.body
        else {
            return None;
        };
        out.extend(segments.iter().map(|segment| TimedSegment {
            start_ms: segment.start_ms.saturating_add(chunk.start_ms),
            end_ms: segment.end_ms.saturating_add(chunk.start_ms),
            ..segment.clone()
        }));
    }
    Some(out).filter(|segments| !segments.is_empty())
}

#[cfg(test)]
#[path = "http_g0_tests.rs"]
mod http_g0_tests;

#[cfg(test)]
#[path = "http_wire_g0_tests.rs"]
mod http_wire_g0_tests;

#[cfg(test)]
#[path = "http_times_tests.rs"]
mod http_times_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timed_transcript::{
        merge_chunk_transcripts, read_timed_checkpoint, write_timed_checkpoint,
    };

    /// Answers 429 once, then succeeds; returns how long the client took.
    async fn time_one_rate_limit(retry_after: Option<u64>) -> Duration {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let header = retry_after
            .map(|s| format!("Retry-After: {s}\r\n"))
            .unwrap_or_default();
        let server = tokio::spawn(async move {
            for (status, extra, body) in [
                ("429 Too Many Requests", header.as_str(), "slow down"),
                ("200 OK", "", r#"{"text":"ok"}"#),
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let mut buffer = [0u8; 4096];
                // The multipart body ends with the closing boundary "--\r\n".
                while !request.ends_with(b"--\r\n") {
                    let n = socket.read(&mut buffer).await.unwrap();
                    assert!(n > 0, "request ended early");
                    request.extend_from_slice(&buffer[..n]);
                }
                let response = format!(
                    "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
                socket.shutdown().await.unwrap();
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        std::fs::write(&wav, [0u8; 128]).unwrap();

        let started = std::time::Instant::now();
        let result = transcribe_wav_file(
            &wav,
            &base,
            "m",
            "test-key",
            None,
            false,
            &CancellationToken::new(),
        )
        .await;
        let elapsed = started.elapsed();
        assert_eq!(result.unwrap().text, "ok");
        server.await.unwrap();
        elapsed
    }

    #[tokio::test]
    async fn a_rate_limit_waits_as_long_as_the_server_asks() {
        let elapsed = time_one_rate_limit(Some(3)).await;
        assert!(elapsed >= Duration::from_secs(3), "{elapsed:?}");
    }

    #[tokio::test]
    async fn a_rate_limit_without_retry_after_waits_longer_than_a_server_error() {
        let elapsed = time_one_rate_limit(None).await;
        assert!(elapsed >= Duration::from_secs(5), "{elapsed:?}");
    }

    #[test]
    fn parses_openai_shape() {
        let t = parse_transcription_json(r#"{"text":"hello world"}"#).unwrap();
        assert_eq!(t, "hello world");
    }

    #[test]
    fn parse_invalid_json_errors() {
        assert!(parse_transcription_json("not json").is_err());
    }

    #[test]
    fn parses_verbose_json_segments_to_ms() {
        let body = r#"{
            "text": "Hello world",
            "segments": [
                {"start": 0.0, "end": 1.5, "text": " Hello"},
                {"start": 1.5, "end": 2.25, "text": " world"}
            ]
        }"#;
        let timed = parse_verbose_transcription_json(
            body,
            "https://api.example/v1",
            "whisper-1",
            Some(3_000),
        )
        .unwrap();
        assert_eq!(timed.text, "Hello world");
        assert_eq!(timed.segments.len(), 2);
        assert_eq!(timed.segments[0].start_ms, 0);
        assert_eq!(timed.segments[0].end_ms, 1_500);
        assert_eq!(timed.segments[1].start_ms, 1_500);
        assert_eq!(timed.segments[1].end_ms, 2_250);
        assert_eq!(timed.segments[0].text, "Hello");
    }

    #[test]
    fn verbose_json_without_segments_is_fatal_compatibility_error() {
        let err = parse_verbose_transcription_json(
            r#"{"text":"only plain"}"#,
            "https://api.example/v1",
            "whisper-1",
            None,
        )
        .unwrap_err();
        assert!(err.contains("HTTP API"));
        assert!(err.contains("https://api.example/v1"));
        assert!(err.contains("whisper-1"));
        assert!(err.contains("WebVTT"));
        assert!(err.contains("neither usable words nor segments"));
        assert!(!err.to_lowercase().contains("falling back to local"));
    }

    #[test]
    fn verbose_json_prefers_words_over_segments() {
        let body = r#"{
            "text": "Hello world.",
            "segments": [
                {"start": 0.0, "end": 5.0, "text": " ignored long segment"}
            ],
            "words": [
                {"start": 0.0, "end": 0.4, "word": "Hello"},
                {"start": 0.45, "end": 0.9, "word": "world."}
            ]
        }"#;
        let timed = parse_verbose_transcription_json(
            body,
            "https://api.example/v1",
            "whisper-1",
            Some(2_000),
        )
        .unwrap();
        assert_eq!(timed.segments.len(), 1);
        assert_eq!(timed.segments[0].text, "Hello world.");
        assert_eq!(timed.segments[0].end_ms, 900);
    }

    #[test]
    fn verbose_json_invalid_segment_bounds_are_fatal() {
        let err = parse_verbose_transcription_json(
            r#"{"text":"x","segments":[{"start":2.0,"end":1.0,"text":"bad"}]}"#,
            "https://api.example/v1",
            "m",
            None,
        )
        .unwrap_err();
        assert!(err.contains("HTTP API"));
        assert!(err.contains("end <= start"));
    }

    #[test]
    fn verbose_json_empty_segment_text_is_fatal() {
        let err = parse_verbose_transcription_json(
            r#"{"text":"x","segments":[{"start":0.0,"end":1.0,"text":"  "}]}"#,
            "https://api.example/v1",
            "m",
            None,
        )
        .unwrap_err();
        assert!(err.contains("empty text"));
    }

    #[test]
    fn verbose_json_rejects_millisecond_scale_vs_wav_duration() {
        // Provider returned ms as if they were seconds → end far beyond a 2s WAV.
        let err = parse_verbose_transcription_json(
            r#"{"text":"x","segments":[{"start":0.0,"end":5000.0,"text":"bad units"}]}"#,
            "https://api.example/v1",
            "m",
            Some(2_000),
        )
        .unwrap_err();
        assert!(err.contains("exceeds media duration"));
    }

    #[test]
    fn http_retry_codes() {
        assert!(http_status_is_retryable(429));
        assert!(http_status_is_retryable(503));
        assert!(http_status_is_retryable(500));
        assert!(!http_status_is_retryable(401));
        assert!(!http_status_is_retryable(400));
    }

    #[test]
    fn pcm_payload_skips_header() {
        let dir = std::env::temp_dir().join("v2t-pcm-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.wav");
        std::fs::write(&p, vec![0u8; 64 + 32000]).unwrap();
        let pl = pcm_payload_bytes(&p).unwrap();
        assert_eq!(pl, 32000);
    }

    #[test]
    fn checkpoint_key_stable_for_same_wav_and_contract() {
        let dir = std::env::temp_dir().join("v2t-fp-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.wav");
        std::fs::write(&p, b"normalized-wav-bytes").unwrap();
        let scope = "https://api.example/v1";
        let a = build_chunk_checkpoint_key(&p, "httpApi", scope, "whisper-1", Some("en"), true)
            .unwrap();
        let b = build_chunk_checkpoint_key(&p, "httpApi", scope, "whisper-1", Some("en"), true)
            .unwrap();
        let c = build_chunk_checkpoint_key(&p, "httpApi", scope, "whisper-1", Some("en"), false)
            .unwrap();
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.len(), 64);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn checkpoint_key_changes_with_http_endpoint() {
        let dir = std::env::temp_dir().join("v2t-fp-endpoint");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.wav");
        std::fs::write(&p, b"wav").unwrap();
        let a = build_chunk_checkpoint_key(
            &p,
            "httpApi",
            "https://api.openai.com/v1",
            "whisper-1",
            None,
            true,
        )
        .unwrap();
        let b = build_chunk_checkpoint_key(
            &p,
            "httpApi",
            "https://api.other.com/v1",
            "whisper-1",
            None,
            true,
        )
        .unwrap();
        let slash = build_chunk_checkpoint_key(
            &p,
            "httpApi",
            &crate::timed_transcript::normalize_http_provider_scope("https://api.openai.com/v1/"),
            "whisper-1",
            None,
            true,
        )
        .unwrap();
        assert_ne!(a, b);
        assert_eq!(a, slash);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn checkpoint_key_encodes_schema_and_chunk_secs() {
        use crate::timed_transcript::{chunk_checkpoint_set_key, CHECKPOINT_SCHEMA_VERSION};
        let with_current = chunk_checkpoint_set_key(
            "deadbeef",
            "httpApi",
            "https://api.example/v1",
            "m",
            None,
            true,
            CHECKPOINT_SCHEMA_VERSION,
            CHUNK_SECS,
        );
        let other_schema = chunk_checkpoint_set_key(
            "deadbeef",
            "httpApi",
            "https://api.example/v1",
            "m",
            None,
            true,
            CHECKPOINT_SCHEMA_VERSION + 1,
            CHUNK_SECS,
        );
        let other_chunk = chunk_checkpoint_set_key(
            "deadbeef",
            "httpApi",
            "https://api.example/v1",
            "m",
            None,
            true,
            CHECKPOINT_SCHEMA_VERSION,
            CHUNK_SECS / 2.0,
        );
        assert_ne!(with_current, other_schema);
        assert_ne!(with_current, other_chunk);
        // build_chunk_checkpoint_key must wire the same schema + CHUNK_SECS.
        let dir = std::env::temp_dir().join("v2t-fp-schema");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.wav");
        std::fs::write(&p, b"x").unwrap();
        let from_builder =
            build_chunk_checkpoint_key(&p, "httpApi", "https://api.example/v1", "m", None, true)
                .unwrap();
        let content = sha256_file_hex(&p).unwrap();
        let expected = chunk_checkpoint_set_key(
            &content,
            "httpApi",
            "https://api.example/v1",
            "m",
            None,
            true,
            CHECKPOINT_SCHEMA_VERSION,
            CHUNK_SECS,
        );
        assert_eq!(from_builder, expected);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn timed_checkpoint_resume_uses_stored_chunk_start() {
        let dir = std::env::temp_dir().join("v2t-api-ckpt-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("chunk-1.json");
        let transcript = TimedTranscript {
            text: "later".into(),
            segments: vec![TimedSegment {
                start_ms: 0,
                end_ms: 100,
                text: "later".into(),
                speaker: None,
            }],
        };
        write_timed_checkpoint(&path, &transcript, 480_000).unwrap();
        let (offset, restored) = read_timed_checkpoint(&path).unwrap().unwrap();
        assert_eq!(offset, 480_000);
        assert_eq!(restored.text, "later");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_txt_checkpoint_ignored_when_reading_timed_path() {
        let dir = std::env::temp_dir().join("v2t-api-legacy-ckpt");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("chunk-0.txt");
        fs::write(&path, "legacy").unwrap();
        assert!(read_timed_checkpoint(&path).unwrap().is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cleanup_removes_checkpoint_dir_after_pair() {
        let dir = std::env::temp_dir().join("v2t-api-cleanup");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("chunk-0.txt"), "a").unwrap();
        fs::write(dir.join("chunk-1.json"), "{}").unwrap();
        crate::chunk_loop::cleanup_chunk_checkpoints(&dir);
        assert!(!dir.exists());
    }

    #[test]
    fn resume_saved_chunk_then_remaining_merge_equivalence() {
        let saved = TimedTranscript {
            text: "first".into(),
            segments: vec![TimedSegment {
                start_ms: 0,
                end_ms: 100,
                text: "first".into(),
                speaker: None,
            }],
        };
        let second = TimedTranscript {
            text: "second".into(),
            segments: vec![TimedSegment {
                start_ms: 0,
                end_ms: 50,
                text: "second".into(),
                speaker: None,
            }],
        };
        let resumed =
            merge_chunk_transcripts(vec![(0, saved.clone()), (480_000, second.clone())]).unwrap();
        let fresh = merge_chunk_transcripts(vec![(0, saved), (480_000, second)]).unwrap();
        assert_eq!(resumed, fresh);
        assert_eq!(resumed.segments[1].start_ms, 480_000);
    }

    #[test]
    fn response_body_cap_constant_is_documented_bound() {
        assert_eq!(MAX_TRANSCRIPTION_RESPONSE_BYTES, 16 * 1024 * 1024);
    }
}
