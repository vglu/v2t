//! Card 14, step G0-HTTP: golden snapshots of the HTTP engine path before card 14.
//!
//! Owner decision (card 14, variant "c"): the HTTP engine keeps ASR loops as the
//! provider returned them. These sets guard that decision and the HTTP merge,
//! resume and quality output, which card 14 must not change (only step V may,
//! for a blank line inside a cue). Nothing external runs: the provider is a
//! local fake server, and the ffmpeg path does not exist, so a chunk that is not
//! resumed from its checkpoint fails the test.

use super::*;
use crate::timed_transcript::{
    format_webvtt, lost_loop_marker, plain_text_from_segments_with_stamps, read_timed_checkpoint,
    write_timed_checkpoint, TXT_PARAGRAPH_STAMP_MS,
};

const WAV_HEADER_BYTES: u64 = 64;
/// 16 kHz mono s16le: bytes per millisecond of audio.
const PCM_BYTES_PER_MS: u64 = 32;

fn seg(start_ms: u64, end_ms: u64, text: &str) -> TimedSegment {
    TimedSegment {
        start_ms,
        end_ms,
        text: text.to_string(),
        speaker: None,
    }
}

/// The request fields of the HTTP engine for these tests: the provider at `base_url`,
/// model `whisper-1`, no language.
fn http_launch(base_url: &str, export_webvtt: bool) -> HttpLaunch {
    HttpLaunch {
        times_refused: Default::default(),
        base_url: base_url.to_string(),
        model: "whisper-1".to_string(),
        language: None,
        export_webvtt,
        shadow_timings: false,
    }
}

fn wav_of(dir: &Path, media_ms: u64) -> PathBuf {
    let wav = dir.join("input.wav");
    std::fs::File::create(&wav)
        .unwrap()
        .set_len(WAV_HEADER_BYTES + media_ms * PCM_BYTES_PER_MS)
        .unwrap();
    wav
}

/// `.vtt`, `.txt` (as `publish_pair` derives it) and the quality fields of `.info.json`.
fn snapshot(outcome: &TimedTranscribeOutcome) -> String {
    let transcript = &outcome.transcript;
    let mut out = String::from("=== vtt ===\n");
    out.push_str(&format_webvtt(&transcript.segments).unwrap());
    out.push_str("=== txt ===\n");
    if transcript.segments.is_empty() {
        out.push_str(&transcript.text);
    } else {
        out.push_str(&plain_text_from_segments_with_stamps(
            &transcript.segments,
            TXT_PARAGRAPH_STAMP_MS,
        ));
    }
    out.push_str("\n=== asrLoopQuality ===\n");
    out.push_str(&serde_json::to_string(&outcome.asr_loop_quality).unwrap());
    out.push_str("\n=== asrCueQuality ===\n");
    out.push_str(&serde_json::to_string(&outcome.asr_cue_quality).unwrap());
    out.push_str("\n=== asrVad ===\n");
    out.push_str(&serde_json::to_string(&outcome.asr_vad).unwrap());
    out.push('\n');
    out
}

/// Byte-for-byte comparison. `expected` may start with one newline for readability.
fn check(name: &str, actual: String, expected: &str) {
    let expected = expected.strip_prefix('\n').unwrap_or(expected);
    if actual != expected {
        panic!("G0-HTTP snapshot {name} changed.\n<<<<<<< actual\n{actual}>>>>>>> end");
    }
}

/// Answers one transcription request with `body` (HTTP 200).
async fn serve_once(body: String) -> (String, tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut buffer = [0u8; 65_536];
        // The multipart body ends with the closing boundary "--\r\n".
        while !request.ends_with(b"--\r\n") {
            let n = socket.read(&mut buffer).await.unwrap();
            assert!(n > 0, "request ended early");
            request.extend_from_slice(&buffer[..n]);
        }
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
        socket.shutdown().await.unwrap();
    });
    (base, server)
}

#[tokio::test]
async fn http_engine_returns_loops_uncollapsed() {
    let segments: Vec<serde_json::Value> = (0..20)
        .map(|i| {
            serde_json::json!({
                "start": f64::from(i) * 2.0,
                "end": f64::from(i) * 2.0 + 2.0,
                "text": " thank you for watching",
                "avg_logprob": -0.25,
                "no_speech_prob": 0.1
            })
        })
        .collect();
    let body = serde_json::json!({
        "text": "thank you for watching ".repeat(20).trim_end(),
        "segments": segments
    })
    .to_string();
    let (base, server) = serve_once(body).await;

    let dir = tempfile::tempdir().unwrap();
    let wav = wav_of(dir.path(), 45_000);
    let checkpoints = dir.path().join("checkpoints");
    let outcome = transcribe_wav_maybe_split(
        &wav,
        &dir.path().join("no-ffmpeg.exe"),
        dir.path(),
        &checkpoints,
        &http_launch(&base, true),
        "test-key",
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    server.await.unwrap();

    assert_eq!(outcome.transcript.segments.len(), 20);
    assert!(outcome
        .transcript
        .segments
        .iter()
        .all(|s| s.text == "thank you for watching"));
    assert!(outcome.asr_loop_quality.is_none());
    check(
        "loops",
        snapshot(&outcome),
        r##"
=== vtt ===
WEBVTT

00:00:00.000 --> 00:00:02.000
thank you for watching

00:00:02.000 --> 00:00:04.000
thank you for watching

00:00:04.000 --> 00:00:06.000
thank you for watching

00:00:06.000 --> 00:00:08.000
thank you for watching

00:00:08.000 --> 00:00:10.000
thank you for watching

00:00:10.000 --> 00:00:12.000
thank you for watching

00:00:12.000 --> 00:00:14.000
thank you for watching

00:00:14.000 --> 00:00:16.000
thank you for watching

00:00:16.000 --> 00:00:18.000
thank you for watching

00:00:18.000 --> 00:00:20.000
thank you for watching

00:00:20.000 --> 00:00:22.000
thank you for watching

00:00:22.000 --> 00:00:24.000
thank you for watching

00:00:24.000 --> 00:00:26.000
thank you for watching

00:00:26.000 --> 00:00:28.000
thank you for watching

00:00:28.000 --> 00:00:30.000
thank you for watching

00:00:30.000 --> 00:00:32.000
thank you for watching

00:00:32.000 --> 00:00:34.000
thank you for watching

00:00:34.000 --> 00:00:36.000
thank you for watching

00:00:36.000 --> 00:00:38.000
thank you for watching

00:00:38.000 --> 00:00:40.000
thank you for watching
=== txt ===
[00:00:00] thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching
=== asrLoopQuality ===
null
=== asrCueQuality ===
{"cuesTotal":20,"cuesWithMetrics":20,"lowQualityCues":0,"compressionRatioMean":0.733,"logprobThreshold":-1.0,"compressionRatioThreshold":2.4,"noSpeechThreshold":0.6}
=== asrVad ===
{"enabled":false,"speechMinutes":0.667,"totalMinutes":0.75,"speechRatio":0.889}
"##,
    );
}

#[tokio::test]
async fn http_overlap_duplicates_are_dropped_and_loops_kept() {
    let dir = tempfile::tempdir().unwrap();
    let wav = wav_of(dir.path(), 500_000);
    let checkpoints = dir.path().join("checkpoints");
    let first = TimedTranscript::from_segments(vec![
        seg(10_000, 14_000, "opening"),
        seg(262_000, 266_000, "we move to hiring"),
        seg(280_000, 284_000, "the tail of chunk one"),
    ]);
    let mut late = vec![
        // Same cue as chunk 0 at the same track time: dropped.
        seg(7_000, 11_000, "we move to hiring"),
        // Same text, 0.8 s later on the track: still a duplicate.
        seg(25_800, 29_800, "The tail of chunk ONE"),
        // Only the later chunk heard it: kept.
        seg(40_000, 44_000, "filled from the next chunk"),
    ];
    for i in 0..8u64 {
        let start = 100_000 + i * 5_000;
        late.push(seg(start, start + 5_000, "thank you for watching"));
    }
    late.push(seg(200_000, 204_000, "the end"));
    write_timed_checkpoint(&checkpoints.join("chunk-0.json"), &first, 0).unwrap();
    write_timed_checkpoint(
        &checkpoints.join("chunk-1.json"),
        &TimedTranscript::from_segments(late),
        255_000,
    )
    .unwrap();

    let outcome = transcribe_wav_maybe_split(
        &wav,
        &dir.path().join("no-ffmpeg.exe"),
        dir.path(),
        &checkpoints,
        &http_launch("http://127.0.0.1:9/v1", true),
        "test-key",
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(outcome.asr_loop_quality.is_none());
    check(
        "overlap",
        snapshot(&outcome),
        r##"
=== vtt ===
WEBVTT

00:00:10.000 --> 00:00:14.000
opening

00:04:22.000 --> 00:04:26.000
we move to hiring

00:04:40.000 --> 00:04:44.000
the tail of chunk one

00:04:55.000 --> 00:04:59.000
filled from the next chunk

00:05:55.000 --> 00:06:00.000
thank you for watching

00:06:00.000 --> 00:06:05.000
thank you for watching

00:06:05.000 --> 00:06:10.000
thank you for watching

00:06:10.000 --> 00:06:15.000
thank you for watching

00:06:15.000 --> 00:06:20.000
thank you for watching

00:06:20.000 --> 00:06:25.000
thank you for watching

00:06:25.000 --> 00:06:30.000
thank you for watching

00:06:30.000 --> 00:06:35.000
thank you for watching

00:07:35.000 --> 00:07:39.000
the end
=== txt ===
[00:00:00] opening

[00:03:45] we move to hiring

[00:04:30] the tail of chunk one filled from the next chunk

[00:05:15] thank you for watching

[00:06:00] thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching

[00:07:30] the end
=== asrLoopQuality ===
null
=== asrCueQuality ===
{"cuesTotal":13,"cuesWithMetrics":13,"lowQualityCues":0,"compressionRatioMean":0.69,"logprobThreshold":-1.0,"compressionRatioThreshold":2.4,"noSpeechThreshold":0.6}
=== asrVad ===
{"enabled":false,"speechMinutes":1.0,"totalMinutes":8.333,"speechRatio":0.12}
"##,
    );
}

/// Answers `bodies.len()` requests, one connection each, in order (HTTP 200).
async fn serve_many(bodies: Vec<String>) -> (String, tokio::task::JoinHandle<usize>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut served = 0;
        for body in bodies {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 65_536];
            while !request.ends_with(b"--\r\n") {
                let n = socket.read(&mut buffer).await.unwrap();
                assert!(n > 0, "request ended early");
                request.extend_from_slice(&buffer[..n]);
            }
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            socket.shutdown().await.unwrap();
            served += 1;
        }
        served
    });
    (base, server)
}

/// Writes an empty chunk WAV of the length the chunk has; records the cuts.
#[derive(Default)]
struct RecordingCutter {
    cuts: Vec<String>,
    files: Vec<String>,
}

impl ChunkCutter for RecordingCutter {
    async fn cut_chunk(
        &mut self,
        spec: &crate::chunk_loop::ChunkSpec,
        out: &Path,
    ) -> Result<(), String> {
        self.cuts.push(format!("{} {:.3}", spec.index, spec.start_secs));
        self.files
            .push(out.file_name().unwrap().to_string_lossy().into_owned());
        std::fs::File::create(out)
            .unwrap()
            .set_len(WAV_HEADER_BYTES + spec.duration_ms * PCM_BYTES_PER_MS)
            .unwrap();
        Ok(())
    }
}

fn verbose(segments: &[(f64, f64, &str)]) -> String {
    let segments: Vec<serde_json::Value> = segments
        .iter()
        .map(|(start, end, text)| {
            serde_json::json!({
                "start": start, "end": end, "text": format!(" {text}"),
                "avg_logprob": -0.25, "no_speech_prob": 0.1
            })
        })
        .collect();
    serde_json::json!({ "text": "chunk", "segments": segments }).to_string()
}

/// G0-HTTP-fresh (card 15): a run with no checkpoint cuts three chunks, asks the
/// provider for each, writes one checkpoint per chunk and merges the overlaps.
/// Taken at step C1 (the cut is behind its seam, the loop is still the old one);
/// the shared chunk loop of step C2a must give the same bytes.
#[tokio::test]
async fn http_fresh_run_cuts_requests_and_writes_checkpoints() {
    let dir = tempfile::tempdir().unwrap();
    let wav = wav_of(dir.path(), 600_000);
    let checkpoints = dir.path().join("checkpoints");
    let mut late: Vec<(f64, f64, &str)> = vec![(5.0, 9.0, "final words")];
    for i in 0..8 {
        late.push((20.0 + f64::from(i) * 5.0, 25.0 + f64::from(i) * 5.0, "thank you for watching"));
    }
    let (base, server) = serve_many(vec![
        verbose(&[
            (10.0, 14.0, "opening"),
            (262.0, 266.0, "we move to hiring"),
            (280.0, 284.0, "the tail of chunk one"),
        ]),
        verbose(&[
            (7.0, 11.0, "we move to hiring"),
            (25.8, 29.8, "The tail of chunk ONE"),
            (40.0, 44.0, "filled from the next chunk"),
        ]),
        verbose(&late),
    ])
    .await;

    let mut cutter = RecordingCutter::default();
    let outcome = transcribe_wav_maybe_split_with(
        &mut cutter,
        &wav,
        dir.path(),
        &checkpoints,
        &http_launch(&base, true),
        "test-key",
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(server.await.unwrap(), 3);

    assert_eq!(cutter.cuts, ["0 0.000", "1 255.000", "2 510.000"]);
    assert_eq!(
        cutter.files,
        ["v2t-api-chunk-0.wav", "v2t-api-chunk-1.wav", "v2t-api-chunk-2.wav"]
    );
    // The chunk files are gone; the checkpoints stay for the job to remove.
    for name in &cutter.files {
        assert!(!dir.path().join(name).exists(), "{name}");
    }
    for (i, offset) in [(0, 0u64), (1, 255_000), (2, 510_000)] {
        let (stored, _) = read_timed_checkpoint(&checkpoints.join(format!("chunk-{i}.json")))
            .unwrap()
            .unwrap();
        assert_eq!(stored, offset, "chunk {i}");
    }
    assert_eq!(outcome.chunk_checkpoint_dir.as_deref(), Some(checkpoints.as_path()));
    check(
        "fresh",
        snapshot(&outcome),
        r##"
=== vtt ===
WEBVTT

00:00:10.000 --> 00:00:14.000
opening

00:04:22.000 --> 00:04:26.000
we move to hiring

00:04:40.000 --> 00:04:44.000
the tail of chunk one

00:04:55.000 --> 00:04:59.000
filled from the next chunk

00:08:35.000 --> 00:08:39.000
final words

00:08:50.000 --> 00:08:55.000
thank you for watching

00:08:55.000 --> 00:09:00.000
thank you for watching

00:09:00.000 --> 00:09:05.000
thank you for watching

00:09:05.000 --> 00:09:10.000
thank you for watching

00:09:10.000 --> 00:09:15.000
thank you for watching

00:09:15.000 --> 00:09:20.000
thank you for watching

00:09:20.000 --> 00:09:25.000
thank you for watching

00:09:25.000 --> 00:09:30.000
thank you for watching
=== txt ===
[00:00:00] opening

[00:03:45] we move to hiring

[00:04:30] the tail of chunk one filled from the next chunk

[00:08:15] final words thank you for watching thank you for watching

[00:09:00] thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching thank you for watching
=== asrLoopQuality ===
null
=== asrCueQuality ===
{"cuesTotal":13,"cuesWithMetrics":13,"lowQualityCues":0,"compressionRatioMean":0.698,"logprobThreshold":-1.0,"compressionRatioThreshold":2.4,"noSpeechThreshold":0.6}
=== asrVad ===
{"enabled":false,"speechMinutes":1.0,"totalMinutes":10.0,"speechRatio":0.1}
"##,
    );
}

/// Suite item 11 (card 15): the real HTTP decoder asks the provider only for the
/// chunk without a checkpoint, and the result equals the fresh run's bytes.
#[tokio::test]
async fn http_partial_resume_asks_for_the_missing_chunk_only() {
    let dir = tempfile::tempdir().unwrap();
    let wav = wav_of(dir.path(), 600_000);
    let checkpoints = dir.path().join("checkpoints");
    let mut late: Vec<(f64, f64, &str)> = vec![(5.0, 9.0, "final words")];
    for i in 0..8 {
        late.push((20.0 + f64::from(i) * 5.0, 25.0 + f64::from(i) * 5.0, "thank you for watching"));
    }
    let bodies = vec![
        verbose(&[
            (10.0, 14.0, "opening"),
            (262.0, 266.0, "we move to hiring"),
            (280.0, 284.0, "the tail of chunk one"),
        ]),
        verbose(&[
            (7.0, 11.0, "we move to hiring"),
            (25.8, 29.8, "The tail of chunk ONE"),
            (40.0, 44.0, "filled from the next chunk"),
        ]),
        verbose(&late),
    ];
    let (base, server) = serve_many(bodies.clone()).await;
    let mut cutter = RecordingCutter::default();
    let launch = http_launch(&base, true);
    let fresh = transcribe_wav_maybe_split_with(
        &mut cutter,
        &wav,
        dir.path(),
        &checkpoints,
        &launch,
        "test-key",
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(server.await.unwrap(), 3);

    // Chunk 1 is lost; the provider is asked once, for chunk 1 alone.
    std::fs::remove_file(checkpoints.join("chunk-1.json")).unwrap();
    let (base, server) = serve_many(vec![bodies[1].clone()]).await;
    let mut cutter = RecordingCutter::default();
    let resumed = transcribe_wav_maybe_split_with(
        &mut cutter,
        &wav,
        dir.path(),
        &checkpoints,
        &http_launch(&base, true),
        "test-key",
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(server.await.unwrap(), 1);
    assert_eq!(cutter.cuts, ["1 255.000"]);
    assert_eq!(snapshot(&resumed), snapshot(&fresh));
}

#[tokio::test]
async fn http_resume_reads_checkpoints_in_their_current_shape() {
    let dir = tempfile::tempdir().unwrap();
    let wav = wav_of(dir.path(), 500_000);
    let checkpoints = dir.path().join("checkpoints");
    std::fs::create_dir_all(&checkpoints).unwrap();
    // Literal on-disk shape of `TimedCheckpoint`: chunk-relative times.
    std::fs::write(
        checkpoints.join("chunk-0.json"),
        r#"{"text":"intro words","segments":[{"startMs":5000,"endMs":9000,"text":"intro words"}],"chunk_start_ms":0}"#,
    )
    .unwrap();
    // No `chunk_start_ms` (older build): the computed chunk start is used. The
    // second cue is speech worded exactly like a marker; HTTP shifts it as one.
    let marker_like = lost_loop_marker(10_000, 50_000);
    std::fs::write(
        checkpoints.join("chunk-1.json"),
        format!(
            r#"{{"text":"resumed speech {marker_like}","segments":[{{"startMs":20000,"endMs":24000,"text":"resumed speech","speaker":"Person 1"}},{{"startMs":30000,"endMs":34000,"text":"{marker_like}"}}]}}"#
        ),
    )
    .unwrap();

    let outcome = transcribe_wav_maybe_split(
        &wav,
        &dir.path().join("no-ffmpeg.exe"),
        dir.path(),
        &checkpoints,
        &http_launch("http://127.0.0.1:9/v1", true),
        "test-key",
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(outcome.asr_loop_quality.is_none());
    check(
        "resume",
        snapshot(&outcome),
        r##"
=== vtt ===
WEBVTT

00:00:05.000 --> 00:00:09.000
intro words

00:04:35.000 --> 00:04:39.000
<v Person 1>resumed speech</v>

00:04:45.000 --> 00:04:49.000
[lost 00:04:25–00:04:49 — ASR loop collapsed]
=== txt ===
[00:00:00] intro words

[00:04:30] resumed speech [lost 00:04:25–00:04:49 — ASR loop collapsed]
=== asrLoopQuality ===
null
=== asrCueQuality ===
{"cuesTotal":3,"cuesWithMetrics":2,"lowQualityCues":0,"compressionRatioMean":0.607,"logprobThreshold":-1.0,"compressionRatioThreshold":2.4,"noSpeechThreshold":0.6}
=== asrVad ===
{"enabled":false,"speechMinutes":0.133,"totalMinutes":8.333,"speechRatio":0.016}
"##,
    );
}
