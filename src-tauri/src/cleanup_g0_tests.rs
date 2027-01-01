//! Card 14, step G0: golden snapshots of the local whisper cleanup chain as it
//! behaves before card 14 (release 3.0.0).
//!
//! The harness feeds raw chunks through the chain of
//! `transcribe_wav_maybe_split_whisper` (split) or `single_whisper_pass`
//! (single): per chunk `finish_whisper_decode`, then `transcript_cleanup`
//! through the adapter `clean_with` (cut to the chunk length, merge, second
//! collapse, range re-decode, quality).
//! Before card 14 the same chain was spelled out here with the functions the
//! module now calls. The anti-loop temperature retry answers "no readable
//! result". Range clips are answered by a script instead of ffmpeg +
//! whisper-cli; each scripted clip goes through `finish_whisper_decode`, as
//! `transcribe_one_wav_opts` does. The recording length comes from the size of a
//! temporary WAV (`File::set_len`).
//!
//! Expectations were taken by running this code on the commit before card 14.
//! They may change only as listed in table 5.3 of `research/design-14.md`.

use super::*;
use crate::timed_transcript::{
    format_webvtt, lost_loop_marker, plain_text_from_segments_with_stamps, AsrCueQuality,
    AsrLoopQuality, AsrVadQuality, TXT_PARAGRAPH_STAMP_MS,
};
use std::cell::{Cell, RefCell};

const JOB: &str = "g0-job";
const TOKEN: &str = "g0";
const VAD_FILE: &str = "ggml-silero-v5.1.2.bin";
/// 16 kHz mono s16le: bytes per millisecond of audio.
const PCM_BYTES_PER_MS: u64 = 32;
const WAV_HEADER_BYTES: u64 = 64;

#[derive(Default)]
struct LogSink {
    lines: Mutex<Vec<String>>,
}

impl crate::progress::ProgressSink for LogSink {
    fn emit(&self, event: JobEvent) {
        if let JobEvent::QueueJobProgress(e) = event {
            self.lines
                .lock()
                .unwrap()
                .push(format!("[{}] {}", e.phase, e.message));
        }
    }
}

#[derive(Clone, Copy)]
enum Chain {
    /// `transcribe_wav_maybe_split_whisper` with more than one chunk.
    Split,
    /// `single_whisper_pass`: one decode, no merge and no second collapse.
    Single,
}

#[derive(Clone)]
enum Clip {
    /// The clip decodes to these clip-relative cues (raw, as whisper-cli returned them).
    Speech(Vec<TimedSegment>),
    /// ffmpeg ran but failed (`Ok(false)`).
    FfmpegFailed,
    /// whisper-cli failed on the clip.
    DecodeFailed,
}

struct Chunk {
    start_ms: u64,
    duration_ms: u64,
    segments: Vec<TimedSegment>,
    text: String,
    samples: Vec<SegmentQualitySample>,
}

struct Case {
    chain: Chain,
    export_webvtt: bool,
    media_ms: u64,
    chunks: Vec<Chunk>,
    /// `(span index, attempt) -> answer`; an attempt that is not listed fails to decode.
    script: Vec<(usize, u32, Clip)>,
}

impl Case {
    fn answer(&self, key: (usize, u32)) -> Clip {
        self.script
            .iter()
            .find(|(span, attempt, _)| (*span, *attempt) == key)
            .map(|(_, _, clip)| clip.clone())
            .unwrap_or(Clip::DecodeFailed)
    }
}

fn seg(start_ms: u64, end_ms: u64, text: &str) -> TimedSegment {
    TimedSegment {
        start_ms,
        end_ms,
        text: text.to_string(),
        speaker: None,
    }
}

fn spk(start_ms: u64, end_ms: u64, text: &str, speaker: &str) -> TimedSegment {
    TimedSegment {
        speaker: Some(speaker.to_string()),
        ..seg(start_ms, end_ms, text)
    }
}

/// `count` identical cues of `step_ms` each, starting at `from_ms`.
fn repeat(from_ms: u64, count: u64, step_ms: u64, text: &str) -> Vec<TimedSegment> {
    (0..count)
        .map(|i| {
            let start = from_ms + i * step_ms;
            seg(start, start + step_ms, text)
        })
        .collect()
}

fn with_speaker(mut segments: Vec<TimedSegment>, speaker: &str) -> Vec<TimedSegment> {
    for segment in &mut segments {
        segment.speaker = Some(speaker.to_string());
    }
    segments
}

fn sample(start_ms: u64, end_ms: u64, avg_logprob: f64) -> SegmentQualitySample {
    SegmentQualitySample {
        start_ms,
        end_ms,
        avg_logprob: Some(avg_logprob),
        compression_ratio: None,
        no_speech_prob: Some(0.05),
    }
}

fn timed(start_ms: u64, duration_ms: u64, segments: Vec<TimedSegment>) -> Chunk {
    Chunk {
        start_ms,
        duration_ms,
        segments,
        text: String::new(),
        samples: Vec::new(),
    }
}

fn plain(start_ms: u64, duration_ms: u64, text: &str) -> Chunk {
    Chunk {
        start_ms,
        duration_ms,
        segments: Vec::new(),
        text: text.to_string(),
        samples: Vec::new(),
    }
}

fn clip_key(path: &Path) -> (usize, u32) {
    let name = path.file_name().and_then(|n| n.to_str()).expect("clip name");
    let rest = name
        .strip_prefix(&format!("v2t-whisper-{TOKEN}-loop-"))
        .and_then(|r| r.strip_suffix(".wav"))
        .expect("clip name shape");
    let (span, attempt) = rest.split_once("-a").expect("attempt in clip name");
    (span.parse().unwrap(), attempt.parse().unwrap())
}

/// What `transcribe_one_wav_opts` does after whisper-cli returned `raw`.
async fn decode_like_whisper(
    raw: TimedTranscript,
    samples: Vec<SegmentQualitySample>,
    export_webvtt: bool,
    cancel: &CancellationToken,
    sink: &SinkHandle,
) -> Result<(TimedTranscript, Vec<SegmentQualitySample>), String> {
    let (transcript, samples, _) = finish_whisper_decode(
        raw,
        samples,
        export_webvtt,
        true,
        cancel,
        sink,
        JOB,
        None,
        || async { Ok(None) },
    )
    .await?;
    Ok((transcript, samples))
}

async fn run_local_chain(case: &Case) -> String {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("input.wav");
    std::fs::File::create(&wav)
        .unwrap()
        .set_len(WAV_HEADER_BYTES + case.media_ms * PCM_BYTES_PER_MS)
        .unwrap();
    let log = Arc::new(LogSink::default());
    let sink: SinkHandle = log.clone();
    let cancel = CancellationToken::new();
    let vtt = case.export_webvtt;

    let payload = pcm_payload_bytes(&wav).unwrap();
    let duration_sec = (payload as f64 / PCM_BYTES_PER_SEC as f64).max(1.0);

    let raw = |chunk: &Chunk| {
        if vtt {
            TimedTranscript::from_segments(chunk.segments.clone())
        } else {
            TimedTranscript::plain_text_only(chunk.text.clone())
        }
    };

    if let Chain::Single = case.chain {
        assert_eq!(case.chunks.len(), 1, "single pass has one chunk");
    }
    // What the adapter does per chunk before cleanup: the anti-loop retry only.
    // Since step M2b-2 the chunk stays raw; cleanup collapses it.
    let mut chunks = Vec::new();
    for chunk in &case.chunks {
        let (piece, samples) =
            decode_like_whisper(raw(chunk), chunk.samples.clone(), vtt, &cancel, &sink)
                .await
                .unwrap();
        let body = if vtt {
            ChunkBody::Timed(piece)
        } else {
            ChunkBody::Plain {
                text: piece.text,
                shadow: None,
            }
        };
        chunks.push(DecodedChunk {
            start_ms: chunk.start_ms,
            duration_ms: match case.chain {
                Chain::Single => secs_to_ms(duration_sec),
                Chain::Split => chunk.duration_ms,
            },
            body,
            samples,
        });
    }
    let request = cleanup_request(
        chunks,
        payload,
        duration_sec,
        vtt,
        Some(Path::new(VAD_FILE)),
        &cancel,
    );

    let clips = RefCell::new(Vec::<String>::new());
    let decodes = Cell::new(0u32);
    let sink_ref = &sink;
    let cancel_ref = &cancel;
    let clean = if vtt {
        clean_with(
            request,
            &wav,
            dir.path(),
            &sink,
            JOB,
            TOKEN,
            |args: Vec<String>| {
                let out = PathBuf::from(args.last().expect("clip output path"));
                clips.borrow_mut().push(format!(
                    "{} -ss {} -t {}",
                    out.file_name().and_then(|n| n.to_str()).unwrap(),
                    args[2],
                    args[6]
                ));
                let ok = !matches!(case.answer(clip_key(&out)), Clip::FfmpegFailed);
                async move { Ok(ok) }
            },
            |clip_path: PathBuf, _out_base: PathBuf, _attempt: u32| {
                decodes.set(decodes.get() + 1);
                let answer = case.answer(clip_key(&clip_path));
                async move {
                    match answer {
                        Clip::Speech(segments) => {
                            decode_like_whisper(
                                TimedTranscript::from_segments(segments),
                                Vec::new(),
                                true,
                                cancel_ref,
                                sink_ref,
                            )
                            .await
                        }
                        Clip::FfmpegFailed | Clip::DecodeFailed => {
                            Err("whisper-cli failed (exit 1): g0".to_string())
                        }
                    }
                }
            },
        )
        .await
        .unwrap()
    } else {
        clean_without_redecode(request, &sink, JOB).unwrap()
    };

    let transcript = clean.render();
    let report = clean.report();
    let asr_vad = Some(report.vad.clone()).filter(|q| !q.is_empty());
    let asr_cue_quality = Some(report.cue_quality.clone()).filter(|q| !q.is_empty());
    let asr_loop_quality = Some(report.loops.clone()).filter(|q| !q.is_empty());

    let log_lines = log.lines.lock().unwrap().clone();
    snapshot(
        &transcript,
        vtt,
        &asr_loop_quality,
        &asr_cue_quality,
        &asr_vad,
        &clips.into_inner(),
        decodes.get(),
        &log_lines,
    )
}

/// `.txt` exactly as `publish_pair` derives it.
fn txt_of(transcript: &TimedTranscript, export_webvtt: bool) -> String {
    if transcript.segments.is_empty() {
        transcript.text.clone()
    } else if export_webvtt {
        plain_text_from_segments_with_stamps(&transcript.segments, TXT_PARAGRAPH_STAMP_MS)
    } else {
        plain_text_from_segments(&transcript.segments)
    }
}

#[allow(clippy::too_many_arguments)]
fn snapshot(
    transcript: &TimedTranscript,
    export_webvtt: bool,
    asr_loop_quality: &Option<AsrLoopQuality>,
    asr_cue_quality: &Option<AsrCueQuality>,
    asr_vad: &Option<AsrVadQuality>,
    clips: &[String],
    decodes: u32,
    log: &[String],
) -> String {
    let mut out = String::from("=== vtt ===\n");
    if export_webvtt {
        out.push_str(&format_webvtt(&transcript.segments).unwrap());
    } else {
        out.push_str("(not written)\n");
    }
    out.push_str("=== txt ===\n");
    out.push_str(&txt_of(transcript, export_webvtt));
    out.push_str("\n=== asrLoopQuality ===\n");
    out.push_str(&serde_json::to_string(asr_loop_quality).unwrap());
    out.push_str("\n=== asrCueQuality ===\n");
    out.push_str(&serde_json::to_string(asr_cue_quality).unwrap());
    out.push_str("\n=== asrVad ===\n");
    out.push_str(&serde_json::to_string(asr_vad).unwrap());
    out.push_str(&format!("\n=== clips (decoder calls: {decodes}) ===\n"));
    for clip in clips {
        out.push_str(clip);
        out.push('\n');
    }
    out.push_str("=== log ===\n");
    for line in log {
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Byte-for-byte comparison. `expected` may start with one newline for readability.
fn check(name: &str, actual: String, expected: &str) {
    let expected = expected.strip_prefix('\n').unwrap_or(expected);
    if actual != expected {
        panic!("G0 snapshot {name} changed.\n<<<<<<< actual\n{actual}>>>>>>> end");
    }
}

// Split layout with WebVTT: chunk step 255 s, chunk length 300 s.
const SPLIT_STEP_MS: u64 = 255_000;

// ---------------------------------------------------------------- set 1

#[tokio::test]
async fn g0_01_late_loop_in_the_second_chunk() {
    let mut c0 = timed(
        0,
        300_000,
        vec![
            seg(10_000, 14_000, "welcome to the meeting"),
            seg(102_000, 106_000, "the budget was approved"),
            seg(262_000, 266_000, "we move to hiring"),
        ],
    );
    c0.samples = vec![
        sample(10_000, 14_000, -0.3),
        sample(102_000, 106_000, -0.4),
        sample(262_000, 266_000, -0.2),
    ];
    let mut late = vec![
        seg(7_000, 11_000, "we move to hiring"),
        seg(60_000, 64_000, "second part begins"),
    ];
    late.extend(repeat(100_400, 8, 5_000, "thank you for watching"));
    late.push(seg(200_000, 204_000, "second part ends"));
    let mut c1 = timed(SPLIT_STEP_MS, 245_000, late);
    c1.samples = vec![sample(60_000, 64_000, -1.3), sample(100_400, 140_400, -0.9)];
    let case = Case {
        chain: Chain::Split,
        export_webvtt: true,
        media_ms: 500_000,
        chunks: vec![c0, c1],
        script: vec![(
            0,
            1,
            Clip::Speech(vec![
                seg(58_000, 63_000, "lead in words"),
                seg(63_000, 75_000, "recovered first half"),
                seg(75_000, 99_000, "recovered second half"),
                seg(130_000, 135_000, "after words"),
            ]),
        )],
    };
    check(
        "01",
        run_local_chain(&case).await,
        r##"
=== vtt ===
WEBVTT

00:00:10.000 --> 00:00:14.000
welcome to the meeting

00:01:42.000 --> 00:01:46.000
the budget was approved

00:04:22.000 --> 00:04:26.000
we move to hiring

00:05:15.000 --> 00:05:19.000
second part begins

00:05:55.400 --> 00:05:58.400
lead in words

00:05:58.400 --> 00:06:10.400
recovered first half

00:06:10.400 --> 00:06:34.400
recovered second half

00:07:35.000 --> 00:07:39.000
second part ends
=== txt ===
[00:00:00] welcome to the meeting

[00:01:30] the budget was approved

[00:03:45] we move to hiring

[00:05:15] second part begins lead in words recovered first half

[00:06:00] recovered second half

[00:07:30] second part ends
=== asrLoopQuality ===
{"loopSpansFound":1,"minutesRetried":2.6666666666666665,"minutesUnrecoverable":0.0,"minutesRecovered":0.6666666666666666}
=== asrCueQuality ===
{"cuesTotal":8,"cuesWithMetrics":8,"lowQualityCues":1,"avgLogprobMean":-0.7,"compressionRatioMean":0.703,"noSpeechProbMean":0.05,"logprobThreshold":-1.0,"compressionRatioThreshold":2.4,"noSpeechThreshold":0.6,"lowQualitySpans":[{"fromMs":315000,"toMs":319000,"avgLogprob":-1.3,"compressionRatio":0.692,"noSpeechProb":0.05,"reasons":["avgLogprob"]}]}
=== asrVad ===
{"enabled":true,"modelFile":"ggml-silero-v5.1.2.bin","speechMinutes":0.983,"totalMinutes":8.333,"speechRatio":0.118}
=== clips (decoder calls: 1) ===
v2t-whisper-g0-loop-0-a1.wav -ss 295.400 -t 160.000
=== log ===
[whisper] ASR loop detected — retrying chunk with temperature + VAD…
[whisper] ASR retry produced no readable result; keeping the first result
[whisper] Collapsed 1 ASR loop(s) (~0.7 min marked lost)
[whisper] ASR loop recovery: 1 span(s) — re-decoding ±60s clips…
[whisper] Span 1 retry 1/2: 00:05:55–00:06:35 (±margin)
[whisper] Replaced 00:05:55–00:06:35 (the retry repairs a sure loop). Was: thank you for watching [lost 00:05:55–00:06:35 — ASR loop collapsed] | Now: lead in words recovered first half recovered second half
"##,
    );
}

// ---------------------------------------------------------------- set 2

#[tokio::test]
async fn g0_02_third_chunk_with_speakers_and_a_loop_seen_by_two_chunks() {
    let mut c0 = vec![spk(20_000, 24_000, "good morning", "Person 1")];
    c0.extend(with_speaker(
        repeat(265_000, 8, 4_000, "see you next time"),
        "Person 1",
    ));
    let mut c1 = with_speaker(repeat(12_500, 9, 4_000, "see you next time"), "Person 1");
    c1.push(spk(60_000, 64_000, "middle of the talk", "Person 2"));
    let mut c2 = vec![spk(5_000, 9_000, "final part", "Person 2")];
    c2.extend(with_speaker(
        repeat(50_000, 8, 4_000, "okay let us go"),
        "Person 2",
    ));
    c2.push(spk(120_000, 124_000, "closing words", "Person 1"));
    let case = Case {
        chain: Chain::Split,
        export_webvtt: true,
        media_ms: 700_000,
        chunks: vec![
            timed(0, 300_000, c0),
            timed(SPLIT_STEP_MS, 300_000, c1),
            timed(2 * SPLIT_STEP_MS, 190_000, c2),
        ],
        script: vec![
            (
                0,
                1,
                Clip::Speech(vec![
                    spk(60_000, 80_000, "we said goodbye", "Person 1"),
                    spk(80_000, 98_000, "and left the room", "Person 2"),
                ]),
            ),
            (
                1,
                1,
                Clip::Speech(with_speaker(
                    repeat(60_000, 8, 4_000, "okay let us go"),
                    "Person 2",
                )),
            ),
            (
                1,
                2,
                Clip::Speech(vec![spk(60_000, 92_000, "we wrapped it up", "Person 2")]),
            ),
        ],
    };
    check(
        "02",
        run_local_chain(&case).await,
        r##"
=== vtt ===
WEBVTT

00:00:20.000 --> 00:00:24.000
<v Person 1>good morning</v>

00:04:25.000 --> 00:04:45.000
<v Person 1>we said goodbye</v>

00:04:45.000 --> 00:05:03.000
<v Person 2>and left the room</v>

00:05:15.000 --> 00:05:19.000
<v Person 2>middle of the talk</v>

00:08:35.000 --> 00:08:39.000
<v Person 2>final part</v>

00:09:20.000 --> 00:09:52.000
<v Person 2>we wrapped it up</v>

00:10:30.000 --> 00:10:34.000
<v Person 1>closing words</v>
=== txt ===
[00:00:00] good morning

[00:03:45] we said goodbye

[00:04:30] and left the room

[00:05:15] middle of the talk

[00:08:15] final part

[00:09:00] we wrapped it up

[00:10:30] closing words
=== asrLoopQuality ===
{"loopSpansFound":2,"minutesRetried":5.175,"minutesUnrecoverable":0.0,"minutesRecovered":1.175}
=== asrCueQuality ===
{"cuesTotal":7,"cuesWithMetrics":7,"lowQualityCues":0,"compressionRatioMean":0.638,"logprobThreshold":-1.0,"compressionRatioThreshold":2.4,"noSpeechThreshold":0.6}
=== asrVad ===
{"enabled":true,"modelFile":"ggml-silero-v5.1.2.bin","speechMinutes":1.433,"totalMinutes":11.667,"speechRatio":0.123}
=== clips (decoder calls: 3) ===
v2t-whisper-g0-loop-0-a1.wav -ss 205.000 -t 158.500
v2t-whisper-g0-loop-1-a1.wav -ss 500.000 -t 152.000
v2t-whisper-g0-loop-1-a2.wav -ss 500.000 -t 152.000
=== log ===
[whisper] ASR loop detected — retrying chunk with temperature + VAD…
[whisper] ASR retry produced no readable result; keeping the first result
[whisper] ASR loop detected — retrying chunk with temperature + VAD…
[whisper] ASR retry produced no readable result; keeping the first result
[whisper] ASR loop detected — retrying chunk with temperature + VAD…
[whisper] ASR retry produced no readable result; keeping the first result
[whisper] Collapsed 1 ASR loop(s) (~0.5 min marked lost)
[whisper] Collapsed 1 ASR loop(s) (~0.6 min marked lost)
[whisper] Collapsed 1 ASR loop(s) (~0.5 min marked lost)
[whisper] ASR loop recovery: 2 span(s) — re-decoding ±60s clips…
[whisper] Span 1 retry 1/2: 00:04:25–00:05:03 (±margin)
[whisper] Replaced 00:04:25–00:05:03 (the retry repairs a sure loop). Was: see you next time [lost 00:04:25–00:04:57 — ASR loop collapsed] [lost 00:04:27–00:05:03 — ASR loop collapsed] | Now: we said goodbye and left the room
[whisper] Span 2 retry 1/2: 00:09:20–00:09:52 (±margin)
[whisper] ASR loop detected — retrying chunk with temperature + VAD…
[whisper] ASR retry produced no readable result; keeping the first result
[whisper] Collapsed 1 ASR loop(s) (~0.5 min marked lost)
[whisper] Span 2 retry 2/2: 00:09:20–00:09:52 (±margin)
[whisper] Replaced 00:09:20–00:09:52 (the retry repairs a sure loop). Was: okay let us go [lost 00:09:20–00:09:52 — ASR loop collapsed] | Now: we wrapped it up
"##,
    );
}

// ---------------------------------------------------------------- set 3

#[tokio::test]
async fn g0_03_loops_at_the_end_of_a_chunk() {
    let mut c0 = vec![seg(30_000, 34_000, "opening remarks")];
    // Runs 10 s past the end of the chunk audio: the marker is cut at the chunk end.
    c0.extend(repeat(270_000, 8, 5_000, "music playing"));
    let mut c1 = vec![seg(50_000, 54_000, "after the break")];
    // Starts 3.5 s before the end of the chunk. Before step M4b its marker did not
    // survive the cut; since M4b the loss is kept up to the chunk end, becomes a
    // target, and (no clip scripted) ends unrecoverable. Its first copy fills the
    // whole span and stays (card 221).
    c1.extend(repeat(241_500, 8, 5_000, "subscribe to the channel"));
    let case = Case {
        chain: Chain::Split,
        export_webvtt: true,
        media_ms: 500_000,
        chunks: vec![timed(0, 300_000, c0), timed(SPLIT_STEP_MS, 245_000, c1)],
        script: vec![(
            0,
            1,
            Clip::Speech(vec![seg(62_000, 88_000, "the music fades out")]),
        )],
    };
    check(
        "03",
        run_local_chain(&case).await,
        r##"
=== vtt ===
WEBVTT

00:00:30.000 --> 00:00:34.000
opening remarks

00:04:32.000 --> 00:04:58.000
the music fades out

00:05:05.000 --> 00:05:09.000
after the break

00:08:16.500 --> 00:08:20.000
subscribe to the channel

00:08:19.999 --> 00:08:20.000
[unrecoverable 00:08:16–00:08:20 — ASR loop persisted after retry]
=== txt ===
[00:00:00] opening remarks

[00:04:30] the music fades out after the break

[00:08:15] subscribe to the channel [unrecoverable 00:08:16–00:08:20 — ASR loop persisted after retry]
=== asrLoopQuality ===
{"loopSpansFound":2,"minutesRetried":3.5583333333333336,"minutesUnrecoverable":0.058333333333333334,"minutesRecovered":0.5}
=== asrCueQuality ===
{"cuesTotal":5,"cuesWithMetrics":4,"lowQualityCues":0,"compressionRatioMean":0.69,"logprobThreshold":-1.0,"compressionRatioThreshold":2.4,"noSpeechThreshold":0.6}
=== asrVad ===
{"enabled":true,"modelFile":"ggml-silero-v5.1.2.bin","speechMinutes":0.625,"totalMinutes":8.333,"speechRatio":0.075}
=== clips (decoder calls: 3) ===
v2t-whisper-g0-loop-0-a1.wav -ss 210.000 -t 150.000
v2t-whisper-g0-loop-1-a1.wav -ss 436.500 -t 63.500
v2t-whisper-g0-loop-1-a2.wav -ss 436.500 -t 63.500
=== log ===
[whisper] ASR loop detected — retrying chunk with temperature + VAD…
[whisper] ASR retry produced no readable result; keeping the first result
[whisper] ASR loop detected — retrying chunk with temperature + VAD…
[whisper] ASR retry produced no readable result; keeping the first result
[whisper] Collapsed 1 ASR loop(s) (~0.7 min marked lost)
[whisper] Collapsed 1 ASR loop(s) (~0.7 min marked lost)
[whisper] ASR loop recovery: 2 span(s) — re-decoding ±60s clips…
[whisper] Span 1 retry 1/2: 00:04:30–00:05:00 (±margin)
[whisper] Replaced 00:04:30–00:05:00 (the retry repairs a sure loop). Was: music playing [lost 00:04:30–00:05:00 — ASR loop collapsed] | Now: the music fades out
[whisper] Span 2 retry 1/2: 00:08:16–00:08:20 (±margin)
[whisper] Span 2 retry 2/2: 00:08:16–00:08:20 (±margin)
[whisper] Replaced 00:08:16–00:08:20 (sure loop not repaired). Was: subscribe to the channel [lost 00:08:16–00:08:20 — ASR loop collapsed] | Now: subscribe to the channel [unrecoverable 00:08:16–00:08:20 — ASR loop persisted after retry]
"##,
    );
}

// ---------------------------------------------------------------- set 4

#[tokio::test]
async fn g0_04_accepted_clip_with_a_small_loop_inside() {
    let mut cues = vec![seg(5_000, 9_000, "intro")];
    cues.extend(repeat(60_000, 10, 3_000, "uh huh"));
    cues.push(seg(150_000, 154_000, "outro"));
    let mut clip = vec![seg(61_000, 70_000, "real answer one")];
    clip.extend(repeat(70_000, 8, 1_000, "yes"));
    clip.push(seg(78_000, 89_000, "real answer two"));
    let case = Case {
        chain: Chain::Single,
        export_webvtt: true,
        media_ms: 200_000,
        chunks: vec![timed(0, 200_000, cues)],
        script: vec![(0, 1, Clip::Speech(clip))],
    };
    check(
        "04",
        run_local_chain(&case).await,
        r##"
=== vtt ===
WEBVTT

00:00:05.000 --> 00:00:09.000
intro

00:01:01.000 --> 00:01:10.000
real answer one

00:01:10.000 --> 00:01:11.000
yes

00:01:11.000 --> 00:01:18.000
[lost 00:01:10–00:01:18 — ASR loop collapsed]

00:01:18.000 --> 00:01:29.000
real answer two

00:02:30.000 --> 00:02:34.000
outro
=== txt ===
[00:00:00] intro

[00:00:45] real answer one yes [lost 00:01:10–00:01:18 — ASR loop collapsed] real answer two

[00:02:15] outro
=== asrLoopQuality ===
{"loopSpansFound":1,"minutesRetried":2.5,"minutesUnrecoverable":0.0,"minutesRecovered":0.5}
=== asrCueQuality ===
{"cuesTotal":6,"cuesWithMetrics":5,"lowQualityCues":0,"compressionRatioMean":0.469,"logprobThreshold":-1.0,"compressionRatioThreshold":2.4,"noSpeechThreshold":0.6}
=== asrVad ===
{"enabled":true,"modelFile":"ggml-silero-v5.1.2.bin","speechMinutes":0.483,"totalMinutes":3.333,"speechRatio":0.145}
=== clips (decoder calls: 1) ===
v2t-whisper-g0-loop-0-a1.wav -ss 0.000 -t 150.000
=== log ===
[whisper] ASR loop detected — retrying chunk with temperature + VAD…
[whisper] ASR retry produced no readable result; keeping the first result
[whisper] Collapsed 1 ASR loop(s) (~0.5 min marked lost)
[whisper] ASR loop recovery: 1 span(s) — re-decoding ±60s clips…
[whisper] Span 1 retry 1/2: 00:01:00–00:01:30 (±margin)
[whisper] ASR loop detected — retrying chunk with temperature + VAD…
[whisper] ASR retry produced no readable result; keeping the first result
[whisper] Collapsed 1 ASR loop(s) (~0.1 min marked lost)
[whisper] Replaced 00:01:00–00:01:30 (the retry repairs a sure loop). Was: uh huh [lost 00:01:00–00:01:30 — ASR loop collapsed] | Now: real answer one yes [lost 00:01:10–00:01:18 — ASR loop collapsed] real answer two
"##,
    );
}

// ---------------------------------------------------------------- set 5

#[tokio::test]
async fn g0_05_both_attempts_fail() {
    let mut c0 = vec![seg(15_000, 19_000, "hello everyone")];
    c0.extend(repeat(120_250, 8, 4_000, "thanks for listening"));
    c0.push(seg(200_000, 204_000, "moving on"));
    let c1 = vec![seg(100_000, 104_000, "second chunk speech")];
    let case = Case {
        chain: Chain::Split,
        export_webvtt: true,
        media_ms: 500_000,
        chunks: vec![timed(0, 300_000, c0), timed(SPLIT_STEP_MS, 245_000, c1)],
        script: vec![(0, 1, Clip::FfmpegFailed), (0, 2, Clip::DecodeFailed)],
    };
    check(
        "05",
        run_local_chain(&case).await,
        r##"
=== vtt ===
WEBVTT

00:00:15.000 --> 00:00:19.000
hello everyone

00:02:00.250 --> 00:02:04.250
thanks for listening

00:02:04.250 --> 00:02:32.250
[unrecoverable 00:02:00–00:02:32 — ASR loop persisted after retry]

00:03:20.000 --> 00:03:24.000
moving on

00:05:55.000 --> 00:05:59.000
second chunk speech
=== txt ===
[00:00:00] hello everyone

[00:01:30] thanks for listening [unrecoverable 00:02:00–00:02:32 — ASR loop persisted after retry]

[00:03:00] moving on

[00:05:15] second chunk speech
=== asrLoopQuality ===
{"loopSpansFound":1,"minutesRetried":2.533333333333333,"minutesUnrecoverable":0.5333333333333333,"minutesRecovered":0.0}
=== asrCueQuality ===
{"cuesTotal":5,"cuesWithMetrics":4,"lowQualityCues":0,"compressionRatioMean":0.646,"logprobThreshold":-1.0,"compressionRatioThreshold":2.4,"noSpeechThreshold":0.6}
=== asrVad ===
{"enabled":true,"modelFile":"ggml-silero-v5.1.2.bin","speechMinutes":0.267,"totalMinutes":8.333,"speechRatio":0.032}
=== clips (decoder calls: 1) ===
v2t-whisper-g0-loop-0-a1.wav -ss 60.250 -t 152.000
v2t-whisper-g0-loop-0-a2.wav -ss 60.250 -t 152.000
=== log ===
[whisper] ASR loop detected — retrying chunk with temperature + VAD…
[whisper] ASR retry produced no readable result; keeping the first result
[whisper] Collapsed 1 ASR loop(s) (~0.5 min marked lost)
[whisper] ASR loop recovery: 1 span(s) — re-decoding ±60s clips…
[whisper] Span 1 retry 1/2: 00:02:00–00:02:32 (±margin)
[whisper] Span 1 retry 2/2: 00:02:00–00:02:32 (±margin)
[whisper] Replaced 00:02:00–00:02:32 (sure loop not repaired). Was: thanks for listening [lost 00:02:00–00:02:32 — ASR loop collapsed] | Now: thanks for listening [unrecoverable 00:02:00–00:02:32 — ASR loop persisted after retry]
"##,
    );
}

// ---------------------------------------------------------------- set 6

#[tokio::test]
async fn g0_06_marker_form_run_of_identical_cues() {
    // The accepted clip continues four "thank you" cues that precede the target;
    // the final pass collapses the eight of them in the "run of cues" form.
    let mut cues = repeat(2_000, 4, 2_000, "thank you");
    cues.extend(repeat(12_000, 8, 4_000, "loop phrase here"));
    cues.push(seg(60_000, 64_000, "closing line"));
    let mut clip = repeat(12_000, 4, 2_000, "thank you");
    clip.push(seg(22_000, 42_000, "and then we started"));
    let case = Case {
        chain: Chain::Single,
        export_webvtt: true,
        media_ms: 120_000,
        chunks: vec![timed(0, 120_000, cues)],
        script: vec![(0, 1, Clip::Speech(clip))],
    };
    check(
        "06",
        run_local_chain(&case).await,
        r##"
=== vtt ===
WEBVTT

00:00:02.000 --> 00:00:04.000
thank you

00:00:04.000 --> 00:00:20.000
[lost 00:00:02–00:00:20 — ASR loop collapsed]

00:00:22.000 --> 00:00:42.000
and then we started

00:01:00.000 --> 00:01:04.000
closing line
=== txt ===
[00:00:00] thank you [lost 00:00:02–00:00:20 — ASR loop collapsed] and then we started

[00:00:45] closing line
=== asrLoopQuality ===
{"loopSpansFound":1,"minutesRetried":1.7333333333333334,"minutesUnrecoverable":0.0,"minutesRecovered":0.5333333333333333}
=== asrCueQuality ===
{"cuesTotal":4,"cuesWithMetrics":3,"lowQualityCues":0,"compressionRatioMean":0.611,"logprobThreshold":-1.0,"compressionRatioThreshold":2.4,"noSpeechThreshold":0.6}
=== asrVad ===
{"enabled":true,"modelFile":"ggml-silero-v5.1.2.bin","speechMinutes":0.433,"totalMinutes":2.0,"speechRatio":0.217}
=== clips (decoder calls: 1) ===
v2t-whisper-g0-loop-0-a1.wav -ss 0.000 -t 104.000
=== log ===
[whisper] ASR loop detected — retrying chunk with temperature + VAD…
[whisper] ASR retry produced no readable result; keeping the first result
[whisper] Collapsed 1 ASR loop(s) (~0.5 min marked lost)
[whisper] ASR loop recovery: 1 span(s) — re-decoding ±60s clips…
[whisper] Span 1 retry 1/2: 00:00:12–00:00:44 (±margin)
[whisper] Replaced 00:00:12–00:00:44 (the retry repairs a sure loop). Was: loop phrase here [lost 00:00:12–00:00:44 — ASR loop collapsed] | Now: thank you thank you thank you thank you and then we started
[whisper] Post-recovery collapse: 1 remaining loop(s) marked lost
"##,
    );
}

// ---------------------------------------------------------------- set 7

#[tokio::test]
async fn g0_07_marker_form_ngram_across_cues() {
    // "one two three" four times before the target and four times in the clip:
    // the final pass collapses it in the n-gram form (marker overlaps the first cue).
    let ngram_cues = |from: u64| {
        vec![
            seg(from, from + 2_000, "one two three one"),
            seg(from + 2_000, from + 4_000, "two three one two"),
            seg(from + 4_000, from + 6_000, "three one two three"),
        ]
    };
    let mut cues = vec![seg(1_000, 3_000, "hello there")];
    cues.extend(ngram_cues(4_000));
    cues.extend(repeat(12_000, 8, 4_000, "loop phrase here"));
    cues.push(seg(60_000, 64_000, "closing line"));
    cues.push(seg(70_000, 74_000, "good bye"));
    cues.push(seg(80_000, 84_000, "see you"));
    let mut clip = ngram_cues(12_000);
    clip.push(seg(20_000, 40_000, "and then we started"));
    let case = Case {
        chain: Chain::Single,
        export_webvtt: true,
        media_ms: 120_000,
        chunks: vec![timed(0, 120_000, cues)],
        script: vec![(0, 1, Clip::Speech(clip))],
    };
    check(
        "07",
        run_local_chain(&case).await,
        r##"
=== vtt ===
WEBVTT

00:00:01.000 --> 00:00:03.000
hello there

00:00:04.000 --> 00:00:06.000
one two three one

00:00:04.000 --> 00:00:18.000
[lost 00:00:04–00:00:18 — ASR loop collapsed]

00:00:20.000 --> 00:00:40.000
and then we started

00:01:00.000 --> 00:01:04.000
closing line

00:01:10.000 --> 00:01:14.000
good bye

00:01:20.000 --> 00:01:24.000
see you
=== txt ===
[00:00:00] hello there one two three one [lost 00:00:04–00:00:18 — ASR loop collapsed] and then we started

[00:00:45] closing line good bye see you
=== asrLoopQuality ===
{"loopSpansFound":1,"minutesRetried":1.7333333333333334,"minutesUnrecoverable":0.0,"minutesRecovered":0.5333333333333333}
=== asrCueQuality ===
{"cuesTotal":7,"cuesWithMetrics":6,"lowQualityCues":0,"compressionRatioMean":0.588,"logprobThreshold":-1.0,"compressionRatioThreshold":2.4,"noSpeechThreshold":0.6}
=== asrVad ===
{"enabled":true,"modelFile":"ggml-silero-v5.1.2.bin","speechMinutes":0.6,"totalMinutes":2.0,"speechRatio":0.3}
=== clips (decoder calls: 1) ===
v2t-whisper-g0-loop-0-a1.wav -ss 0.000 -t 104.000
=== log ===
[whisper] ASR loop detected — retrying chunk with temperature + VAD…
[whisper] ASR retry produced no readable result; keeping the first result
[whisper] Collapsed 1 ASR loop(s) (~0.5 min marked lost)
[whisper] ASR loop recovery: 1 span(s) — re-decoding ±60s clips…
[whisper] Span 1 retry 1/2: 00:00:12–00:00:44 (±margin)
[whisper] Replaced 00:00:12–00:00:44 (the retry repairs a sure loop). Was: loop phrase here [lost 00:00:12–00:00:44 — ASR loop collapsed] | Now: one two three one two three one two three one two three and then we started
[whisper] Post-recovery collapse: 1 remaining loop(s) marked lost
"##,
    );
}

// ---------------------------------------------------------------- set 8

#[tokio::test]
async fn g0_08_marker_form_word_repeated_inside_one_cue() {
    let cues = vec![
        seg(2_000, 6_000, "good evening"),
        seg(10_000, 20_000, "la la la la la la la la la la"),
        seg(30_000, 34_000, "back to the topic"),
    ];
    let clip = vec![
        seg(9_000, 11_000, "so"),
        seg(11_000, 13_500, "na na na na na na na na"),
        seg(13_500, 19_000, "and more"),
        seg(40_000, 44_000, "later"),
    ];
    let case = Case {
        chain: Chain::Single,
        export_webvtt: true,
        media_ms: 120_000,
        chunks: vec![timed(0, 120_000, cues)],
        script: vec![(0, 1, Clip::Speech(clip))],
    };
    check(
        "08",
        run_local_chain(&case).await,
        r##"
=== vtt ===
WEBVTT

00:00:02.000 --> 00:00:06.000
good evening

00:00:10.000 --> 00:00:11.000
so

00:00:11.000 --> 00:00:13.500
[lost 00:00:11–00:00:13 — ASR loop collapsed]

00:00:13.500 --> 00:00:19.000
and more

00:00:30.000 --> 00:00:34.000
back to the topic
=== txt ===
[00:00:00] good evening so [lost 00:00:11–00:00:13 — ASR loop collapsed] and more back to the topic
=== asrLoopQuality ===
{"loopSpansFound":1,"minutesRetried":1.3333333333333333,"minutesUnrecoverable":0.0,"minutesRecovered":0.16666666666666666}
=== asrCueQuality ===
{"cuesTotal":5,"cuesWithMetrics":4,"lowQualityCues":0,"compressionRatioMean":0.51,"logprobThreshold":-1.0,"compressionRatioThreshold":2.4,"noSpeechThreshold":0.6}
=== asrVad ===
{"enabled":true,"modelFile":"ggml-silero-v5.1.2.bin","speechMinutes":0.242,"totalMinutes":2.0,"speechRatio":0.121}
=== clips (decoder calls: 1) ===
v2t-whisper-g0-loop-0-a1.wav -ss 0.000 -t 80.000
=== log ===
[whisper] Collapsed 1 ASR loop(s) (~0.2 min marked lost)
[whisper] ASR loop recovery: 1 span(s) — re-decoding ±60s clips…
[whisper] Span 1 retry 1/2: 00:00:10–00:00:20 (±margin)
[whisper] Collapsed 1 ASR loop(s) (~0.0 min marked lost)
[whisper] Replaced 00:00:10–00:00:20 (the retry repairs a sure loop). Was: [lost 00:00:10–00:00:20 — ASR loop collapsed] | Now: so [lost 00:00:11–00:00:13 — ASR loop collapsed] and more
"##,
    );
}

// ---------------------------------------------------------------- set 9

#[tokio::test]
async fn g0_09_loop_on_both_sides_of_a_lost_span() {
    // "go on" four times on each side of a word-salad cue. The marker is a barrier
    // for the collapse, but the target search reads across it.
    let mut cues = vec![seg(1_000, 3_000, "hello")];
    cues.extend(repeat(4_000, 4, 2_000, "go on"));
    cues.push(seg(12_000, 20_000, "la la la la la la la la la"));
    cues.extend(repeat(20_000, 4, 2_000, "go on"));
    cues.push(seg(40_000, 44_000, "the end"));
    let case = Case {
        chain: Chain::Single,
        export_webvtt: true,
        media_ms: 120_000,
        chunks: vec![timed(0, 120_000, cues)],
        script: vec![(
            0,
            1,
            Clip::Speech(vec![seg(4_000, 28_000, "we kept going on and on")]),
        )],
    };
    check(
        "09",
        run_local_chain(&case).await,
        r##"
=== vtt ===
WEBVTT

00:00:01.000 --> 00:00:03.000
hello

00:00:04.000 --> 00:00:28.000
we kept going on and on

00:00:40.000 --> 00:00:44.000
the end
=== txt ===
[00:00:00] hello we kept going on and on the end
=== asrLoopQuality ===
{"loopSpansFound":1,"minutesRetried":1.4666666666666666,"minutesUnrecoverable":0.0,"minutesRecovered":0.4}
=== asrCueQuality ===
{"cuesTotal":3,"cuesWithMetrics":3,"lowQualityCues":0,"compressionRatioMean":0.531,"logprobThreshold":-1.0,"compressionRatioThreshold":2.4,"noSpeechThreshold":0.6}
=== asrVad ===
{"enabled":true,"modelFile":"ggml-silero-v5.1.2.bin","speechMinutes":0.5,"totalMinutes":2.0,"speechRatio":0.25}
=== clips (decoder calls: 1) ===
v2t-whisper-g0-loop-0-a1.wav -ss 0.000 -t 88.000
=== log ===
[whisper] ASR loop detected — retrying chunk with temperature + VAD…
[whisper] ASR retry produced no readable result; keeping the first result
[whisper] Collapsed 1 ASR loop(s) (~0.1 min marked lost)
[whisper] ASR loop recovery: 1 span(s) — re-decoding ±60s clips…
[whisper] Span 1 retry 1/2: 00:00:04–00:00:28 (±margin)
[whisper] Replaced 00:00:04–00:00:28 (the retry repairs a sure loop). Was: go on go on go on go on [lost 00:00:12–00:00:20 — ASR loop collapsed] go on go on go on go on | Now: we kept going on and on
"##,
    );
}

// ---------------------------------------------------------------- set 10

#[tokio::test]
async fn g0_10_seven_speech_cues_and_a_lost_span() {
    // Seven cues alone are under the eight-cue threshold; the marker makes eight.
    let mut cues = repeat(2_000, 7, 2_000, "right right");
    cues.push(seg(16_000, 24_000, "no no no no no no no no no"));
    let case = Case {
        chain: Chain::Single,
        export_webvtt: true,
        media_ms: 120_000,
        chunks: vec![timed(0, 120_000, cues)],
        script: vec![(
            0,
            1,
            Clip::Speech(vec![seg(2_000, 23_000, "we agreed on everything")]),
        )],
    };
    check(
        "10",
        run_local_chain(&case).await,
        r##"
=== vtt ===
WEBVTT

00:00:02.000 --> 00:00:23.000
we agreed on everything
=== txt ===
[00:00:00] we agreed on everything
=== asrLoopQuality ===
{"loopSpansFound":1,"minutesRetried":1.4,"minutesUnrecoverable":0.0,"minutesRecovered":0.36666666666666664}
=== asrCueQuality ===
{"cuesTotal":1,"cuesWithMetrics":1,"lowQualityCues":0,"compressionRatioMean":0.742,"logprobThreshold":-1.0,"compressionRatioThreshold":2.4,"noSpeechThreshold":0.6}
=== asrVad ===
{"enabled":true,"modelFile":"ggml-silero-v5.1.2.bin","speechMinutes":0.35,"totalMinutes":2.0,"speechRatio":0.175}
=== clips (decoder calls: 1) ===
v2t-whisper-g0-loop-0-a1.wav -ss 0.000 -t 84.000
=== log ===
[whisper] ASR loop detected — retrying chunk with temperature + VAD…
[whisper] ASR retry produced no readable result; keeping the first result
[whisper] Collapsed 2 ASR loop(s) (~0.4 min marked lost)
[whisper] ASR loop recovery: 1 span(s) — re-decoding ±60s clips…
[whisper] Span 1 retry 1/2: 00:00:02–00:00:24 (±margin)
[whisper] Replaced 00:00:02–00:00:24 (the retry repairs a sure loop). Was: right right [lost 00:00:02–00:00:16 — ASR loop collapsed] [lost 00:00:16–00:00:24 — ASR loop collapsed] | Now: we agreed on everything
"##,
    );
}

// ---------------------------------------------------------------- set 11

#[tokio::test]
async fn g0_11_target_with_a_clip_window_under_half_a_second() {
    // Speech that reads exactly like a marker past the end of the recording.
    // Before card 14 step M3 it was a target with an empty clip window (skipped).
    // Since M3 (L1) it is speech: not a target, and counted as speech. The skip of
    // a tiny clip window is covered by `target_with_a_tiny_clip_window_is_skipped`.
    let mut cues = vec![seg(2_000, 6_000, "start")];
    cues.extend(repeat(20_000, 8, 3_000, "we will be right back"));
    cues.push(seg(
        60_000,
        64_000,
        &lost_loop_marker(3_000_000, 3_060_000),
    ));
    let case = Case {
        chain: Chain::Single,
        export_webvtt: true,
        media_ms: 120_000,
        chunks: vec![timed(0, 120_000, cues)],
        script: vec![(
            0,
            1,
            Clip::Speech(vec![seg(20_000, 43_000, "we are back with the news")]),
        )],
    };
    check(
        "11",
        run_local_chain(&case).await,
        r##"
=== vtt ===
WEBVTT

00:00:02.000 --> 00:00:06.000
start

00:00:20.000 --> 00:00:43.000
we are back with the news

00:01:00.000 --> 00:01:04.000
[lost 00:50:00–00:51:00 — ASR loop collapsed]
=== txt ===
[00:00:00] start we are back with the news

[00:00:45] [lost 00:50:00–00:51:00 — ASR loop collapsed]
=== asrLoopQuality ===
{"loopSpansFound":1,"minutesRetried":1.7333333333333334,"minutesUnrecoverable":0.0,"minutesRecovered":0.4}
=== asrCueQuality ===
{"cuesTotal":3,"cuesWithMetrics":3,"lowQualityCues":0,"compressionRatioMean":0.653,"logprobThreshold":-1.0,"compressionRatioThreshold":2.4,"noSpeechThreshold":0.6}
=== asrVad ===
{"enabled":true,"modelFile":"ggml-silero-v5.1.2.bin","speechMinutes":0.517,"totalMinutes":2.0,"speechRatio":0.258}
=== clips (decoder calls: 1) ===
v2t-whisper-g0-loop-0-a1.wav -ss 0.000 -t 104.000
=== log ===
[whisper] ASR loop detected — retrying chunk with temperature + VAD…
[whisper] ASR retry produced no readable result; keeping the first result
[whisper] Collapsed 1 ASR loop(s) (~0.4 min marked lost)
[whisper] ASR loop recovery: 1 span(s) — re-decoding ±60s clips…
[whisper] Span 1 retry 1/2: 00:00:20–00:00:44 (±margin)
[whisper] Replaced 00:00:20–00:00:44 (the retry repairs a sure loop). Was: we will be right back [lost 00:00:20–00:00:44 — ASR loop collapsed] | Now: we are back with the news
"##,
    );
}

// ---------------------------------------------------------------- set 12

#[tokio::test]
async fn g0_12_plain_path_without_webvtt() {
    // Without WebVTT the chunk step is the full 300 s and splitting needs > 22 MiB.
    // whisper-cli starts each line with the space of its first word.
    let mut first = String::from("first line\n");
    for _ in 0..9 {
        first.push_str(" thank you.\n");
    }
    first.push_str(" end of part one");
    let case = Case {
        chain: Chain::Split,
        export_webvtt: false,
        media_ms: 800_000,
        chunks: vec![
            plain(0, 300_000, &first),
            plain(300_000, 300_000, "part two begins\n ok\n ok\n ok\n ok"),
            plain(600_000, 200_000, "ok\n ok\n ok\n ok\n final words"),
        ],
        script: Vec::new(),
    };
    check(
        "12",
        run_local_chain(&case).await,
        r##"
=== vtt ===
(not written)
=== txt ===
first line thank you.
[lost — ASR loop collapsed, 8 duplicate lines removed]
end of part one

part two begins ok ok ok ok

ok ok ok ok final words
=== asrLoopQuality ===
null
=== asrCueQuality ===
null
=== asrVad ===
{"enabled":false,"modelFile":"ggml-silero-v5.1.2.bin","speechMinutes":0.0,"totalMinutes":13.333,"speechRatio":0.0}
=== clips (decoder calls: 0) ===
=== log ===
[whisper] Collapsed 1 ASR loop(s) (~0.0 min marked lost)
"##,
    );
}
