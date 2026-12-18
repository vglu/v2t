//! Card 147: the window asks an HTTP provider for times on a track that is cut
//! into chunks. Cutting is a fake; the provider is a local stand-in.

use super::*;
use crate::record_store::Word;
use crate::test_http::{MockServer, Reply};
use crate::transcript_cleanup::RecordCue;
use crate::word_log::WordLog;

/// Writes ten seconds of audio for every chunk.
struct ShortCut;

impl ChunkCutter for ShortCut {
    async fn cut_chunk(&mut self, _spec: &ChunkSpec, out: &Path) -> Result<(), String> {
        std::fs::write(out, vec![0u8; 64 + 10 * PCM_BYTES_PER_SEC as usize])
            .map_err(|e| e.to_string())
    }
}

fn verbose(text: &str) -> String {
    format!(
        r#"{{"text":"{text}","words":[{{"word":"{text}","start":1.0,"end":2.0}}]}}"#
    )
}

/// Writes the audio of every chunk but one, where the run is cut off.
struct CutOffAt(u32);

impl ChunkCutter for CutOffAt {
    async fn cut_chunk(&mut self, spec: &ChunkSpec, out: &Path) -> Result<(), String> {
        if spec.index == self.0 {
            return Err("connection lost".to_string());
        }
        ShortCut.cut_chunk(spec, out).await
    }
}

fn launch_of(server: &MockServer, shadow_timings: bool) -> HttpLaunch {
    HttpLaunch {
        times_refused: Default::default(),
        base_url: server.url.clone(),
        model: "whisper-1".to_string(),
        language: None,
        export_webvtt: false,
        shadow_timings,
    }
}

/// A track over the upload cap: three chunks, at 0, 300 and 600 s. The same
/// `dir` is the same track and the same checkpoints.
async fn run_track<C: ChunkCutter>(
    cutter: &mut C,
    dir: &Path,
    launch: &HttpLaunch,
) -> (Result<TimedTranscribeOutcome, String>, WordLog) {
    let wav = dir.join("long.wav");
    std::fs::File::create(&wav)
        .unwrap()
        .set_len(MAX_UPLOAD_BYTES + 64 + 1)
        .unwrap();
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    crate::word_log::capture(transcribe_wav_maybe_split_with(
        cutter,
        &wav,
        &work,
        &dir.join("checkpoints"),
        launch,
        "test-key",
        &CancellationToken::new(),
    ))
    .await
}

async fn split(
    dir: &Path,
    server: &MockServer,
    shadow_timings: bool,
) -> (TimedTranscribeOutcome, WordLog) {
    let (outcome, words) = run_track(&mut ShortCut, dir, &launch_of(server, shadow_timings)).await;
    (outcome.unwrap(), words)
}

fn speech_starts(outcome: &TimedTranscribeOutcome) -> Vec<u64> {
    outcome
        .record_cues
        .as_ref()
        .expect("phrase times")
        .cues
        .iter()
        .map(|cue| match cue {
            RecordCue::Speech { start_ms, .. } => *start_ms,
            other => panic!("{other:?}"),
        })
        .collect()
}

fn asked_for_times(server: &MockServer) -> Vec<bool> {
    server
        .requests()
        .iter()
        .map(|r| r.body.contains("verbose_json"))
        .collect()
}

#[tokio::test]
async fn every_chunk_gives_its_times_on_the_track() {
    let plain_dir = tempfile::tempdir().unwrap();
    let server = MockServer::start(|_, n| Reply::ok(verbose(["one", "two", "three"][n % 3])));
    let (plain, _) = split(plain_dir.path(), &server, false).await;

    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::start(|_, n| Reply::ok(verbose(["one", "two", "three"][n])));
    let (timed, words) = split(dir.path(), &server, true).await;

    assert_eq!(asked_for_times(&server), [true, true, true]);
    assert_eq!(timed.transcript.text, "one\n\ntwo\n\nthree");
    assert_eq!(timed.transcript, plain.transcript);
    assert_eq!(timed.asr_vad, plain.asr_vad);
    assert_eq!(timed.asr_cue_quality, plain.asr_cue_quality);
    let cues = timed.record_cues.expect("phrase times");
    let starts: Vec<u64> = cues
        .cues
        .iter()
        .map(|cue| match cue {
            RecordCue::Speech { start_ms, .. } => *start_ms,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(starts, [1_000, 301_000, 601_000]);
    let third: Vec<Word> = vec![(601_000, 602_000, "three".to_string())];
    assert_eq!(words.words_for(&cues)[2], third);
}

#[tokio::test]
async fn one_chunk_without_segments_leaves_no_times_and_costs_no_second_request() {
    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::start(|_, n| {
        Reply::ok(if n == 1 {
            r#"{"text":"two"}"#.to_string()
        } else {
            verbose(["one", "two", "three"][n])
        })
    });
    let (outcome, words) = split(dir.path(), &server, true).await;

    assert_eq!(server.requests().len(), 3);
    assert_eq!(outcome.transcript.text, "one\n\ntwo\n\nthree");
    assert_eq!(outcome.record_cues, None);
    assert!(words.untimed().unwrap().contains("no usable times"), "{:?}", words.untimed());
}

#[tokio::test]
async fn after_a_server_error_the_other_chunks_are_not_asked_for_times() {
    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::start(|request, _| {
        if request.body.contains("verbose_json") {
            Reply::status(503, "no")
        } else {
            Reply::ok(r#"{"text":"part"}"#)
        }
    });
    let (outcome, _) = split(dir.path(), &server, true).await;

    assert_eq!(asked_for_times(&server), [true, true, true, false, false, false]);
    assert_eq!(outcome.transcript.text, "part\n\npart\n\npart");
    assert_eq!(outcome.record_cues, None);
}

/// The provider refused once: the rest of the track is not asked again.
#[tokio::test]
async fn a_refusal_is_repeated_plain_and_the_other_chunks_go_plain() {
    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::start(|request, _| {
        if request.body.contains("verbose_json") {
            Reply::status(400, "unsupported response_format")
        } else {
            Reply::ok(r#"{"text":"part"}"#)
        }
    });
    let (outcome, words) = split(dir.path(), &server, true).await;

    assert_eq!(asked_for_times(&server), [true, false, false, false]);
    assert_eq!(outcome.transcript.text, "part\n\npart\n\npart");
    assert_eq!(outcome.record_cues, None);
    assert!(words.untimed().unwrap().contains("HTTP 400"), "{:?}", words.untimed());
}

/// Card 168: the run is cut off at the last chunk and started again. The chunks
/// it saved bring their times from `chunk-N.times.json`, so the record has the
/// times of every chunk, and only the missing chunk is sent.
#[tokio::test]
async fn a_retry_after_a_cut_off_keeps_the_times_of_the_saved_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::start(|_, n| Reply::ok(verbose(["one", "two", "three"][n])));
    let launch = launch_of(&server, true);

    let (first, _) = run_track(&mut CutOffAt(2), dir.path(), &launch).await;
    assert!(first.is_err());
    assert_eq!(server.requests().len(), 2);
    let saved = dir.path().join("checkpoints");
    assert!(saved.join("chunk-0.txt").is_file());
    assert!(saved.join("chunk-0.times.json").is_file());

    let (second, _) = run_track(&mut ShortCut, dir.path(), &launch).await;
    let second = second.unwrap();
    assert_eq!(server.requests().len(), 3, "only the missing chunk is sent");
    assert_eq!(second.transcript.text, "one\n\ntwo\n\nthree");
    assert_eq!(speech_starts(&second), [1_000, 301_000, 601_000]);
}

/// A checkpoint set of an older run has no times file: it is read as before.
#[tokio::test]
async fn a_saved_chunk_without_a_times_file_is_used_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::start(|_, n| Reply::ok(verbose(["one", "two", "three"][n])));
    let launch = launch_of(&server, true);
    let (first, _) = run_track(&mut CutOffAt(2), dir.path(), &launch).await;
    assert!(first.is_err());
    let saved = dir.path().join("checkpoints");
    std::fs::remove_file(saved.join("chunk-0.times.json")).unwrap();
    std::fs::write(saved.join("chunk-1.times.json"), "not json").unwrap();

    let (second, _) = run_track(&mut ShortCut, dir.path(), &launch).await;
    let second = second.unwrap();
    assert_eq!(second.transcript.text, "one\n\ntwo\n\nthree");
    assert_eq!(second.record_cues, None);
    assert_eq!(server.requests().len(), 3);
}

/// Card 168: the next track of the job does not ask the provider again.
#[tokio::test]
async fn after_a_refusal_the_next_track_is_not_asked_for_times() {
    let first_dir = tempfile::tempdir().unwrap();
    let second_dir = tempfile::tempdir().unwrap();
    let server = MockServer::start(|request, _| {
        if request.body.contains("verbose_json") {
            Reply::status(400, "unsupported response_format")
        } else {
            Reply::ok(r#"{"text":"part"}"#)
        }
    });
    let launch = launch_of(&server, true);

    let (first, _) = run_track(&mut ShortCut, first_dir.path(), &launch).await;
    first.unwrap();
    let (second, _) = run_track(&mut ShortCut, second_dir.path(), &launch).await;
    second.unwrap();

    assert_eq!(
        asked_for_times(&server),
        [true, false, false, false, false, false, false]
    );
}

/// The handle is the job's: a launch of another job asks again.
#[tokio::test]
async fn a_refusal_is_not_kept_for_the_next_job() {
    let first_dir = tempfile::tempdir().unwrap();
    let second_dir = tempfile::tempdir().unwrap();
    let server = MockServer::start(|request, _| {
        if request.body.contains("verbose_json") {
            Reply::status(400, "unsupported response_format")
        } else {
            Reply::ok(r#"{"text":"part"}"#)
        }
    });
    run_track(&mut ShortCut, first_dir.path(), &launch_of(&server, true))
        .await
        .0
        .unwrap();
    run_track(&mut ShortCut, second_dir.path(), &launch_of(&server, true))
        .await
        .0
        .unwrap();

    let asked = asked_for_times(&server);
    assert_eq!(asked.iter().filter(|asked| **asked).count(), 2);
}

/// Not blocking (QA 147): after a 5xx the plain request is sent once; two
/// failures in a row end the job.
#[tokio::test]
async fn two_server_errors_in_a_row_fail_the_job_with_one_plain_request() {
    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::start(|_, _| Reply::status(503, "down"));
    let (outcome, _) = run_track(&mut ShortCut, dir.path(), &launch_of(&server, true)).await;

    assert!(outcome.is_err());
    // Three tries for times, then one plain request.
    assert_eq!(asked_for_times(&server), [true, true, true, false]);
}
