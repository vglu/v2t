//! Card 15, step C2a: one suite for the chunk loop, run for both engine profiles
//! (HTTP with and without WebVTT, local whisper with and without WebVTT).
//!
//! The engines are fakes behind the two seams (`ChunkCutter`, `ChunkDecoder`):
//! neither ffmpeg nor whisper-cli nor a provider runs. The real HTTP decoder is
//! covered in `http_g0_tests.rs` with a fake server on 127.0.0.1.

use super::*;
use crate::timed_transcript::TimedSegment;
use std::path::PathBuf;

const PCM_PER_SEC: u64 = PCM_BYTES_PER_SEC;

fn pcm(secs: u64) -> u64 {
    secs * PCM_PER_SEC
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Http,
    Local,
}

#[derive(Clone, Copy, Debug)]
struct Combo {
    kind: Kind,
    webvtt: bool,
}

const COMBOS: [Combo; 4] = [
    Combo { kind: Kind::Http, webvtt: true },
    Combo { kind: Kind::Http, webvtt: false },
    Combo { kind: Kind::Local, webvtt: true },
    Combo { kind: Kind::Local, webvtt: false },
];

impl Combo {
    fn profile(self) -> ChunkingProfile {
        match self.kind {
            Kind::Http => ChunkingProfile::http(),
            Kind::Local => ChunkingProfile::local("tok"),
        }
    }

    /// Three chunks: WebVTT steps 255 s over 600 s; plain steps 300 s over 800 s.
    fn payload(self) -> u64 {
        if self.webvtt {
            pcm(600)
        } else {
            pcm(800)
        }
    }

    fn starts(self) -> [u64; 3] {
        if self.webvtt {
            [0, 255_000, 510_000]
        } else {
            [0, 300_000, 600_000]
        }
    }

    fn durations(self) -> [u64; 3] {
        if self.webvtt {
            [300_000, 300_000, 90_000]
        } else {
            [300_000, 300_000, 200_000]
        }
    }

    fn checkpoint_name(self, index: u32) -> String {
        if self.kind == Kind::Http && !self.webvtt {
            format!("chunk-{index}.txt")
        } else {
            format!("chunk-{index}.json")
        }
    }

    fn wav_name(self, index: u32) -> String {
        match self.kind {
            Kind::Http => format!("v2t-api-chunk-{index}.wav"),
            Kind::Local => format!("v2t-whisper-tok-chunk-{index}.wav"),
        }
    }

    fn text(index: u32) -> String {
        format!("words {index}")
    }

    /// What the fake engine returns for chunk `index`.
    fn decode_of(self, index: u32) -> ChunkDecode {
        let transcript = if self.webvtt {
            TimedTranscript::from_segments(vec![TimedSegment {
                start_ms: 1_000,
                end_ms: 3_000,
                text: Self::text(index),
                speaker: None,
            }])
        } else {
            TimedTranscript::plain_text_only(Self::text(index))
        };
        let runs = match self.kind {
            Kind::Http => Vec::new(),
            Kind::Local => vec![run_of(index)],
        };
        ChunkDecode {
            transcript,
            samples: Vec::new(),
            runs,
        }
    }

    /// The chunk line of `describe`, as a fresh run gives it.
    fn expected_line(self, index: u32) -> String {
        let i = index as usize;
        let body = if self.webvtt {
            format!("timed 1000-3000 {}", Self::text(index))
        } else {
            format!("plain {}", Self::text(index))
        };
        format!("{} {} {body}", self.starts()[i], self.durations()[i])
    }

    fn expected_fresh(self) -> Vec<String> {
        (0..3).map(|i| self.expected_line(i)).collect()
    }

    fn expected_runs(self) -> Vec<String> {
        match self.kind {
            Kind::Http => Vec::new(),
            Kind::Local => (0..3).map(|i| format!("l{i}")).collect(),
        }
    }
}

fn run_of(index: u32) -> AsrDecodeRun {
    AsrDecodeRun {
        temperature: 0.0,
        selected: true,
        condition_on_previous_text: true,
        isolated_clip: false,
        suppress_nst: true,
        vad_enabled: false,
        vad_model: None,
        vad_min_speech_ms: None,
        detected_language: Some(format!("l{index}")),
    }
}

/// One line per chunk, and the detected languages of the runs, in order.
fn describe(outcome: &SplitOutcome) -> (Vec<String>, Vec<String>) {
    let chunks = outcome
        .chunks
        .iter()
        .map(|c| {
            let body = match &c.body {
                ChunkBody::Timed(t) => format!(
                    "timed {}",
                    t.segments
                        .iter()
                        .map(|s| format!("{}-{} {}", s.start_ms, s.end_ms, s.text))
                        .collect::<Vec<_>>()
                        .join(";")
                ),
                ChunkBody::Plain { text, .. } => format!("plain {text}"),
            };
            format!("{} {} {body}", c.start_ms, c.duration_ms)
        })
        .collect();
    let runs = outcome
        .runs
        .iter()
        .map(|r| r.detected_language.clone().unwrap_or_default())
        .collect();
    (chunks, runs)
}

#[derive(Clone)]
enum Step {
    Ok,
    Err(&'static str),
    /// Stop arrives during the decode; the decoder gives up.
    Cancel,
    /// Stop arrives during the decode; the decoder returns its result anyway.
    OkAndCancel,
    /// The checkpoint folder is replaced by a file, then the decode succeeds.
    BreakCheckpointDir(PathBuf),
}

struct FakeDecoder<'a> {
    combo: Combo,
    steps: Vec<(u32, Step)>,
    cancel: &'a CancellationToken,
    calls: Vec<u32>,
}

impl<'a> FakeDecoder<'a> {
    fn new(combo: Combo, cancel: &'a CancellationToken) -> Self {
        Self {
            combo,
            steps: Vec::new(),
            cancel,
            calls: Vec::new(),
        }
    }

    fn at(mut self, index: u32, step: Step) -> Self {
        self.steps.push((index, step));
        self
    }
}

impl ChunkDecoder for FakeDecoder<'_> {
    async fn decode_chunk(&mut self, wav: &Path, spec: &ChunkSpec) -> Result<ChunkDecode, String> {
        assert!(wav.exists(), "the chunk is cut before it is decoded");
        self.calls.push(spec.index);
        let step = self
            .steps
            .iter()
            .find(|(i, _)| *i == spec.index)
            .map(|(_, s)| s.clone())
            .unwrap_or(Step::Ok);
        match step {
            Step::Ok => Ok(self.combo.decode_of(spec.index)),
            Step::Err(text) => Err(text.to_string()),
            Step::Cancel => {
                self.cancel.cancel();
                Err(JOB_CANCELLED_MSG.to_string())
            }
            Step::OkAndCancel => {
                self.cancel.cancel();
                Ok(self.combo.decode_of(spec.index))
            }
            Step::BreakCheckpointDir(dir) => {
                std::fs::remove_dir_all(&dir).unwrap();
                std::fs::write(&dir, b"a file where the folder was").unwrap();
                Ok(self.combo.decode_of(spec.index))
            }
        }
    }
}

#[derive(Default)]
struct FakeCutter<'a> {
    calls: Vec<String>,
    fail_at: Option<(u32, &'static str)>,
    /// Stop arrives while this chunk is cut: the cutter reports it as ffmpeg does.
    cancel_at: Option<(u32, Option<&'a CancellationToken>)>,
}

impl ChunkCutter for FakeCutter<'_> {
    async fn cut_chunk(&mut self, spec: &ChunkSpec, out: &Path) -> Result<(), String> {
        self.calls.push(format!(
            "{} {}",
            spec.index,
            out.file_name().unwrap().to_string_lossy()
        ));
        if let Some((index, text)) = self.fail_at {
            if index == spec.index {
                return Err(text.to_string());
            }
        }
        if let Some((index, Some(token))) = self.cancel_at {
            if index == spec.index {
                token.cancel();
                return Err(JOB_CANCELLED_MSG.to_string());
            }
        }
        std::fs::write(out, b"chunk").unwrap();
        Ok(())
    }
}

struct Rig {
    dir: tempfile::TempDir,
    combo: Combo,
    layout: ChunkLayout,
}

impl Rig {
    fn new(combo: Combo) -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("work")).unwrap();
        let layout = chunk_layout(combo.payload(), combo.webvtt);
        assert_eq!(layout.chunks.len(), 3, "{combo:?}");
        Self { dir, combo, layout }
    }

    fn work(&self) -> PathBuf {
        self.dir.path().join("work")
    }

    fn checkpoints(&self) -> PathBuf {
        self.dir.path().join("checkpoints")
    }

    fn checkpoint(&self, index: u32) -> PathBuf {
        self.checkpoints().join(self.combo.checkpoint_name(index))
    }

    async fn run(
        &self,
        cutter: &mut FakeCutter<'_>,
        decoder: &mut FakeDecoder<'_>,
        cancel: &CancellationToken,
    ) -> Result<SplitOutcome, String> {
        let work = self.work();
        let checkpoints = self.checkpoints();
        run_split(
            SplitRun {
                layout: &self.layout,
                profile: self.combo.profile(),
                export_webvtt: self.combo.webvtt,
                work_dir: &work,
                checkpoint_dir: &checkpoints,
                cancel,
            },
            cutter,
            decoder,
        )
        .await
    }

    /// A full run with no stop, for the tests that need checkpoints to start from.
    async fn run_fresh(&self) -> SplitOutcome {
        let cancel = CancellationToken::new();
        let mut cutter = FakeCutter::default();
        let mut decoder = FakeDecoder::new(self.combo, &cancel);
        self.run(&mut cutter, &mut decoder, &cancel).await.unwrap()
    }

    fn wavs_left(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.work())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

/// Fresh run: cut, decode and checkpoint every chunk in order; the WAVs go,
/// the checkpoints stay for the job to remove (C6).
#[tokio::test]
async fn a_fresh_run_cuts_decodes_and_keeps_the_checkpoints() {
    for combo in COMBOS {
        let rig = Rig::new(combo);
        let cancel = CancellationToken::new();
        let mut cutter = FakeCutter::default();
        let mut decoder = FakeDecoder::new(combo, &cancel);
        let outcome = rig.run(&mut cutter, &mut decoder, &cancel).await.unwrap();

        let want_cuts: Vec<String> = (0..3).map(|i| format!("{i} {}", combo.wav_name(i))).collect();
        assert_eq!(cutter.calls, want_cuts, "{combo:?}");
        assert_eq!(decoder.calls, [0, 1, 2], "{combo:?}");
        let (chunks, runs) = describe(&outcome);
        assert_eq!(chunks, combo.expected_fresh(), "{combo:?}");
        assert_eq!(runs, combo.expected_runs(), "{combo:?}");
        // C6: the loop never removes checkpoints; the chunk files are gone.
        for i in 0..3 {
            assert!(rig.checkpoint(i).is_file(), "{combo:?} checkpoint {i}");
        }
        assert!(rig.wavs_left().is_empty(), "{combo:?}: {:?}", rig.wavs_left());
    }
}

/// C2: a chunk with a good checkpoint is neither cut nor decoded, and the
/// result is the one of a fresh run (same chunks, same order of runs).
#[tokio::test]
async fn a_partial_resume_decodes_only_the_missing_chunk() {
    for combo in COMBOS {
        let rig = Rig::new(combo);
        rig.run_fresh().await;
        std::fs::remove_file(rig.checkpoint(1)).unwrap();

        let cancel = CancellationToken::new();
        let mut cutter = FakeCutter::default();
        let mut decoder = FakeDecoder::new(combo, &cancel);
        let outcome = rig.run(&mut cutter, &mut decoder, &cancel).await.unwrap();
        assert_eq!(decoder.calls, [1], "{combo:?}");
        assert_eq!(cutter.calls, [format!("1 {}", combo.wav_name(1))], "{combo:?}");
        let (chunks, runs) = describe(&outcome);
        assert_eq!(chunks, combo.expected_fresh(), "{combo:?}");
        assert_eq!(runs, combo.expected_runs(), "{combo:?}");
        assert!(rig.checkpoint(1).is_file(), "{combo:?}");
    }
}

/// Where a resumed chunk is placed depends on the format (not on the loop).
#[tokio::test]
async fn a_resumed_chunk_is_placed_by_the_rule_of_its_format() {
    let timed_without_start =
        r#"{"text":"x","segments":[{"startMs":1000,"endMs":3000,"text":"x"}]}"#;
    let timed_with = |start: u64| {
        format!(
            r#"{{"text":"x","segments":[{{"startMs":1000,"endMs":3000,"text":"x"}}],"chunk_start_ms":{start}}}"#
        )
    };
    let local_with = |start: u64| {
        format!(
            r#"{{"transcript":{{"text":"x","segments":[{{"startMs":1000,"endMs":3000,"text":"x"}}]}},"chunk_start_ms":{start},"decode_runs":[{{"temperature":0.0,"selected":true,"conditionOnPreviousText":true,"isolatedClip":false,"suppressNst":true,"vadEnabled":false}}]}}"#
        )
    };
    let local_plain = |start: u64| {
        format!(
            r#"{{"transcript":{{"text":"x","segments":[]}},"chunk_start_ms":{start},"decode_runs":[{{"temperature":0.0,"selected":true,"conditionOnPreviousText":true,"isolatedClip":false,"suppressNst":true,"vadEnabled":false}}]}}"#
        )
    };
    // (combo, file text, start of chunk 1 expected)
    let cases: Vec<(Combo, String, u64)> = vec![
        // HTTP WebVTT: no stored start (older build) -> the layout's; stored -> stored; stored 0 -> the layout's.
        (COMBOS[0], timed_without_start.to_string(), 255_000),
        (COMBOS[0], timed_with(123_000), 123_000),
        (COMBOS[0], timed_with(0), 255_000),
        // HTTP plain: always the layout's.
        (COMBOS[1], "plain words".to_string(), 300_000),
        // Local: the stored start, always, even 0 for a chunk after the first.
        (COMBOS[2], local_with(123_000), 123_000),
        (COMBOS[2], local_with(0), 0),
        (COMBOS[3], local_plain(777_000), 777_000),
    ];
    for (combo, text, want_start) in cases {
        let rig = Rig::new(combo);
        std::fs::create_dir_all(rig.checkpoints()).unwrap();
        std::fs::write(rig.checkpoint(1), &text).unwrap();
        let cancel = CancellationToken::new();
        let mut cutter = FakeCutter::default();
        let mut decoder = FakeDecoder::new(combo, &cancel);
        let outcome = rig.run(&mut cutter, &mut decoder, &cancel).await.unwrap();
        assert_eq!(decoder.calls, [0, 2], "{combo:?} {text}");
        assert_eq!(outcome.chunks[1].start_ms, want_start, "{combo:?} {text}");
        // The length is always the layout's.
        assert_eq!(outcome.chunks[1].duration_ms, combo.durations()[1], "{combo:?}");
    }
}

/// A file that cannot be used is a miss: the chunk is decoded again.
#[tokio::test]
async fn a_broken_or_old_checkpoint_is_decoded_again() {
    let broken: Vec<(Combo, &str)> = vec![
        (COMBOS[0], "not json at all"),
        (COMBOS[0], ""),
        // Text without cues and without the plain-fallback flag.
        (COMBOS[0], r#"{"text":"hi","segments":[]}"#),
        (COMBOS[1], "   \n"),
        (COMBOS[2], "not json at all"),
        // No selected run in a local checkpoint.
        (
            COMBOS[2],
            r#"{"transcript":{"text":"x","segments":[{"startMs":1000,"endMs":3000,"text":"x"}]},"chunk_start_ms":255000,"decode_runs":[]}"#,
        ),
        // Text without cues in a WebVTT local checkpoint.
        (
            COMBOS[2],
            r#"{"transcript":{"text":"x","segments":[]},"chunk_start_ms":255000,"decode_runs":[{"temperature":0.0,"selected":true,"conditionOnPreviousText":true,"isolatedClip":false,"suppressNst":true,"vadEnabled":false}]}"#,
        ),
        // Empty text in a plain local checkpoint.
        (
            COMBOS[3],
            r#"{"transcript":{"text":"  ","segments":[]},"chunk_start_ms":300000,"decode_runs":[{"temperature":0.0,"selected":true,"conditionOnPreviousText":true,"isolatedClip":false,"suppressNst":true,"vadEnabled":false}]}"#,
        ),
    ];
    for (combo, text) in broken {
        let rig = Rig::new(combo);
        std::fs::create_dir_all(rig.checkpoints()).unwrap();
        std::fs::write(rig.checkpoint(1), text).unwrap();
        let cancel = CancellationToken::new();
        let mut cutter = FakeCutter::default();
        let mut decoder = FakeDecoder::new(combo, &cancel);
        let outcome = rig.run(&mut cutter, &mut decoder, &cancel).await.unwrap();
        assert_eq!(decoder.calls, [0, 1, 2], "{combo:?} {text:?}");
        assert_eq!(describe(&outcome).0, combo.expected_fresh(), "{combo:?}");
    }
}

/// A cut that fails ends the run with the cutter's text; nothing is decoded for
/// that chunk and the checkpoint of the chunk before stays.
#[tokio::test]
async fn a_failed_cut_stops_with_its_text_and_keeps_the_earlier_checkpoint() {
    for combo in COMBOS {
        let rig = Rig::new(combo);
        let cancel = CancellationToken::new();
        let mut cutter = FakeCutter {
            fail_at: Some((1, "ffmpeg could not start: not found")),
            ..Default::default()
        };
        let mut decoder = FakeDecoder::new(combo, &cancel);
        let err = rig
            .run(&mut cutter, &mut decoder, &cancel)
            .await
            .err()
            .unwrap();
        assert_eq!(err, "ffmpeg could not start: not found", "{combo:?}");
        assert_eq!(decoder.calls, [0], "{combo:?}");
        assert!(rig.checkpoint(0).is_file(), "{combo:?}");
        assert!(!rig.checkpoint(1).exists(), "{combo:?}");
    }
}

/// The text of an ffmpeg exit failure is the profile's, then the stderr tail;
/// a start-up failure of ffmpeg passes as it is, without the profile's text.
#[tokio::test]
async fn the_ffmpeg_cut_failure_texts_are_the_profiles() {
    assert_eq!(
        cut_failed_text(ChunkingProfile::http().cut_failure, b"Invalid data"),
        "ffmpeg chunk failed: Invalid data"
    );
    assert_eq!(
        cut_failed_text(ChunkingProfile::local("t").cut_failure, b"Invalid data"),
        "ffmpeg whisper chunk failed: Invalid data"
    );
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("no-such-ffmpeg.exe");
    let cancel = CancellationToken::new();
    let spec = ChunkSpec {
        index: 0,
        start_secs: 0.0,
        start_ms: 0,
        duration_ms: 1_000,
    };
    let out = dir.path().join("chunk.wav");
    let direct = pipeline::run_cmd(
        &missing,
        &ffmpeg_cut_args(Path::new("in.wav"), &spec, &out),
        FFMPEG_CHUNK_TIMEOUT,
        &cancel,
    )
    .await
    .err()
    .unwrap();
    let mut cutter = FfmpegCutter {
        ffmpeg: &missing,
        wav: Path::new("in.wav"),
        cancel: &cancel,
        cut_failure: "ffmpeg chunk failed",
    };
    let err = cutter.cut_chunk(&spec, &out).await.unwrap_err();
    assert_eq!(err, direct);
    assert!(!err.starts_with("ffmpeg chunk failed"), "{err}");
}

/// Stop, case a: before a chunk. Nothing is cut, the earlier checkpoints stay.
#[tokio::test]
async fn stop_before_a_chunk_cuts_nothing() {
    for combo in COMBOS {
        let rig = Rig::new(combo);
        rig.run_fresh().await;
        std::fs::remove_file(rig.checkpoint(1)).unwrap();
        std::fs::remove_file(rig.checkpoint(2)).unwrap();

        let cancel = CancellationToken::new();
        cancel.cancel();
        let mut cutter = FakeCutter::default();
        let mut decoder = FakeDecoder::new(combo, &cancel);
        let err = rig
            .run(&mut cutter, &mut decoder, &cancel)
            .await
            .err()
            .unwrap();
        assert_eq!(err, JOB_CANCELLED_MSG, "{combo:?}");
        assert!(cutter.calls.is_empty() && decoder.calls.is_empty(), "{combo:?}");
        assert!(rig.checkpoint(0).is_file(), "{combo:?}");
    }
}

/// Stop, case b: during the cut. Nothing is decoded.
#[tokio::test]
async fn stop_during_the_cut_decodes_nothing() {
    for combo in COMBOS {
        let rig = Rig::new(combo);
        let cancel = CancellationToken::new();
        let mut cutter = FakeCutter {
            cancel_at: Some((1, Some(&cancel))),
            ..Default::default()
        };
        let mut decoder = FakeDecoder::new(combo, &cancel);
        let err = rig
            .run(&mut cutter, &mut decoder, &cancel)
            .await
            .err()
            .unwrap();
        assert_eq!(err, JOB_CANCELLED_MSG, "{combo:?}");
        assert_eq!(decoder.calls, [0], "{combo:?}");
        assert!(!rig.checkpoint(1).exists(), "{combo:?}");
    }
}

/// Stop, case c: the decoder gave up (an HTTP request cut off by the stop).
#[tokio::test]
async fn stop_inside_a_request_saves_nothing_for_that_chunk() {
    for combo in COMBOS {
        let rig = Rig::new(combo);
        let cancel = CancellationToken::new();
        let mut cutter = FakeCutter::default();
        let mut decoder = FakeDecoder::new(combo, &cancel).at(1, Step::Cancel);
        let err = rig
            .run(&mut cutter, &mut decoder, &cancel)
            .await
            .err()
            .unwrap();
        assert_eq!(err, JOB_CANCELLED_MSG, "{combo:?}");
        assert!(rig.checkpoint(0).is_file(), "{combo:?}");
        assert!(!rig.checkpoint(1).exists(), "{combo:?}");
    }
}

/// Stop, cases d and e: the stop arrives while the decoder works and its result
/// comes back. HTTP saves the reply it was paid for; local whisper does not
/// (card 57). A retry decodes only what has no checkpoint.
#[tokio::test]
async fn a_result_after_stop_is_kept_by_http_and_dropped_by_local() {
    for combo in COMBOS {
        let rig = Rig::new(combo);
        let cancel = CancellationToken::new();
        let mut cutter = FakeCutter::default();
        let mut decoder = FakeDecoder::new(combo, &cancel).at(1, Step::OkAndCancel);
        let err = rig
            .run(&mut cutter, &mut decoder, &cancel)
            .await
            .err()
            .unwrap();
        assert_eq!(err, JOB_CANCELLED_MSG, "{combo:?}");
        let first_run_cuts = cutter.calls.len();
        let retry_calls: Vec<u32> = match combo.kind {
            Kind::Http => {
                assert!(rig.checkpoint(1).is_file(), "{combo:?}: the reply is saved");
                assert_eq!(first_run_cuts, 2, "{combo:?}: no cut after the stop");
                vec![2]
            }
            Kind::Local => {
                assert!(!rig.checkpoint(1).exists(), "{combo:?}: the result is dropped");
                vec![1, 2]
            }
        };
        assert!(rig.checkpoint(0).is_file(), "{combo:?}");

        // Case e: a retry with no stop decodes only what is missing.
        let cancel = CancellationToken::new();
        let mut cutter = FakeCutter::default();
        let mut decoder = FakeDecoder::new(combo, &cancel);
        let outcome = rig.run(&mut cutter, &mut decoder, &cancel).await.unwrap();
        assert_eq!(decoder.calls, retry_calls, "{combo:?}");
        assert_eq!(describe(&outcome).0, combo.expected_fresh(), "{combo:?}");
    }
}

/// Stop on the last chunk: HTTP keeps the reply and the run ends `Ok` (nothing
/// after the loop looks at the stop); local whisper drops the result.
#[tokio::test]
async fn a_stop_on_the_last_chunk_ends_by_the_profile() {
    for combo in COMBOS {
        let rig = Rig::new(combo);
        let cancel = CancellationToken::new();
        let mut cutter = FakeCutter::default();
        let mut decoder = FakeDecoder::new(combo, &cancel).at(2, Step::OkAndCancel);
        let result = rig.run(&mut cutter, &mut decoder, &cancel).await;
        match combo.kind {
            Kind::Http => {
                let outcome = result.unwrap();
                assert_eq!(describe(&outcome).0, combo.expected_fresh(), "{combo:?}");
                assert!(rig.checkpoint(2).is_file(), "{combo:?}");
            }
            Kind::Local => {
                assert_eq!(result.err().unwrap(), JOB_CANCELLED_MSG, "{combo:?}");
                assert!(!rig.checkpoint(2).exists(), "{combo:?}");
            }
        }
    }
}

/// An error of the decoder reaches the job as it is; that chunk has no checkpoint.
#[tokio::test]
async fn a_decoder_error_keeps_its_text_and_saves_nothing() {
    for combo in COMBOS {
        let rig = Rig::new(combo);
        let cancel = CancellationToken::new();
        let mut cutter = FakeCutter::default();
        let mut decoder =
            FakeDecoder::new(combo, &cancel).at(1, Step::Err("Transcription API error 500: boom"));
        let err = rig
            .run(&mut cutter, &mut decoder, &cancel)
            .await
            .err()
            .unwrap();
        assert_eq!(err, "Transcription API error 500: boom", "{combo:?}");
        assert!(rig.checkpoint(0).is_file(), "{combo:?}");
        assert!(!rig.checkpoint(1).exists(), "{combo:?}");
    }
}

/// The texts of checkpoint read and write errors are the format's.
#[tokio::test]
async fn checkpoint_errors_keep_the_text_of_their_format() {
    for combo in COMBOS {
        // Read: a folder where the checkpoint file should be.
        let rig = Rig::new(combo);
        std::fs::create_dir_all(rig.checkpoint(1)).unwrap();
        let cancel = CancellationToken::new();
        let mut cutter = FakeCutter::default();
        let mut decoder = FakeDecoder::new(combo, &cancel);
        let err = rig
            .run(&mut cutter, &mut decoder, &cancel)
            .await
            .err()
            .unwrap();
        let path = rig.checkpoint(1);
        let want = match (combo.kind, combo.webvtt) {
            (Kind::Http, true) => format!("Failed to read timed checkpoint {}: ", path.display()),
            (Kind::Http, false) => "read checkpoint: ".to_string(),
            (Kind::Local, _) => format!("read checkpoint {}: ", path.display()),
        };
        assert!(err.starts_with(&want), "{combo:?}: {err}");

        // Write: the checkpoint folder becomes a file while chunk 1 is decoded.
        let rig = Rig::new(combo);
        let cancel = CancellationToken::new();
        let mut cutter = FakeCutter::default();
        let mut decoder =
            FakeDecoder::new(combo, &cancel).at(1, Step::BreakCheckpointDir(rig.checkpoints()));
        let err = rig
            .run(&mut cutter, &mut decoder, &cancel)
            .await
            .err()
            .unwrap();
        let want = match (combo.kind, combo.webvtt) {
            (Kind::Http, true) => "Failed to create checkpoint dir ".to_string(),
            (Kind::Http, false) => "write checkpoint: ".to_string(),
            (Kind::Local, _) => format!("write checkpoint {}: ", rig.checkpoint(1).display()),
        };
        assert!(err.starts_with(&want), "{combo:?}: {err}");
    }
}

/// The folder of the checkpoints is made first, with the loop's own text on failure.
#[tokio::test]
async fn the_checkpoint_folder_error_has_the_loops_text() {
    for combo in COMBOS {
        let rig = Rig::new(combo);
        std::fs::write(rig.checkpoints(), b"a file").unwrap();
        let cancel = CancellationToken::new();
        let mut cutter = FakeCutter::default();
        let mut decoder = FakeDecoder::new(combo, &cancel);
        let err = rig
            .run(&mut cutter, &mut decoder, &cancel)
            .await
            .err()
            .unwrap();
        assert!(err.starts_with("create checkpoint dir: "), "{combo:?}: {err}");
        assert!(cutter.calls.is_empty(), "{combo:?}");
    }
}

/// The loop's safety limit has the profile's text (the layout never reaches it).
#[tokio::test]
async fn the_safety_limit_has_the_profiles_text() {
    for combo in COMBOS {
        let mut rig = Rig::new(combo);
        rig.layout.max_chunks = 1;
        let cancel = CancellationToken::new();
        let mut cutter = FakeCutter::default();
        let mut decoder = FakeDecoder::new(combo, &cancel);
        let err = rig
            .run(&mut cutter, &mut decoder, &cancel)
            .await
            .err()
            .unwrap();
        let want = match combo.kind {
            Kind::Http => "Chunk split safety limit exceeded",
            Kind::Local => "Whisper chunk split safety limit exceeded",
        };
        assert_eq!(err, want, "{combo:?}");
        assert_eq!(decoder.calls, [0], "{combo:?}");
    }
}
