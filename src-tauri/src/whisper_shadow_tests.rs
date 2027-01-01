//! Card 147: without WebVTT the same whisper run also writes its JSON (the
//! shadow). It gives the record its phrase times and changes nothing else. The
//! chain is the adapter's: read the outputs, repair, chunk body, cleanup,
//! outcome; only whisper-cli itself is replaced by the files it leaves.

use super::*;
use crate::progress::ProgressSink;
use crate::transcript_cleanup::RecordCue;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(Default)]
struct Notes(Mutex<Vec<String>>);

impl ProgressSink for Notes {
    fn emit(&self, event: JobEvent) {
        if let JobEvent::QueueJobProgress(progress) = event {
            self.0.lock().unwrap().push(progress.message);
        }
    }
}

/// What whisper-cli leaves for one chunk.
pub(crate) struct Piece {
    pub start_ms: u64,
    pub duration_ms: u64,
    /// The `-otxt` file.
    pub txt: String,
    /// The `-ojf` file, when it was written.
    pub json: Option<String>,
}

pub(crate) struct LocalRun {
    pub outcome: TimedTranscribeOutcome,
    pub notes: Vec<String>,
    pub retries: usize,
}

/// One whisper.cpp segment without tokens.
fn segment(from_ms: u64, to_ms: u64, text: &str) -> String {
    format!(
        r#"{{"offsets":{{"from":{from_ms},"to":{to_ms}}},"text":{}}}"#,
        serde_json::to_string(&format!(" {text}")).unwrap()
    )
}

fn json_of(segments: &[String]) -> String {
    format!(r#"{{"transcription":[{}]}}"#, segments.join(","))
}

/// A chunk whose every text line is a segment of its own, two seconds long.
pub(crate) fn piece(start_ms: u64, duration_ms: u64, text: &str, shadow: bool) -> Piece {
    let segments: Vec<String> = text
        .lines()
        .enumerate()
        .map(|(i, line)| {
            let from = i as u64 * 3_000;
            segment(from, from + 2_000, line)
        })
        .collect();
    Piece {
        start_ms,
        duration_ms,
        // whisper-cli starts each line with the space of its first word.
        txt: text.lines().map(|line| format!(" {line}\n")).collect(),
        json: shadow.then(|| json_of(&segments)),
    }
}

pub(crate) async fn local_run(dir: &Path, pieces: Vec<Piece>, shadow_timings: bool) -> LocalRun {
    let notes = Arc::new(Notes::default());
    let sink: SinkHandle = notes.clone();
    let cancel = CancellationToken::new();
    let retries = AtomicUsize::new(0);
    let media_ms = pieces.iter().map(|p| p.start_ms + p.duration_ms).max().unwrap();
    let payload = media_ms * PCM_BYTES_PER_SEC / 1_000;
    let mut chunks = Vec::new();
    for (index, piece) in pieces.into_iter().enumerate() {
        let base = dir.join(format!("out-{index}"));
        std::fs::write(base.with_extension("txt"), piece.txt).unwrap();
        if let Some(json) = piece.json {
            std::fs::write(base.with_extension("json"), json).unwrap();
        }
        let (transcript, samples, _) = finish_whisper_run(
            &base,
            false,
            shadow_timings,
            false,
            false,
            &cancel,
            &sink,
            "job",
            None,
            || async {
                retries.fetch_add(1, Ordering::SeqCst);
                Ok(None)
            },
        )
        .await
        .unwrap();
        assert!(!base.with_extension("txt").exists());
        assert!(!base.with_extension("json").exists(), "the shadow file is removed");
        chunks.push(DecodedChunk {
            start_ms: piece.start_ms,
            duration_ms: piece.duration_ms,
            body: chunk_body(transcript, false),
            samples,
        });
    }
    let request = cleanup_request(
        chunks,
        payload,
        payload as f64 / PCM_BYTES_PER_SEC as f64,
        false,
        Some(Path::new("ggml-silero-v5.1.2.bin")),
        &cancel,
    );
    let clean = clean_without_redecode(request, &sink, "job").unwrap();
    let outcome = outcome_from(clean, None, DecodeRuns::new(Vec::new())).unwrap();
    let notes = notes.0.lock().unwrap().clone();
    LocalRun {
        outcome,
        notes,
        retries: retries.load(Ordering::SeqCst),
    }
}

/// The inputs of G0 set 12, each line a segment.
pub(crate) fn set_12(shadow: bool) -> Vec<Piece> {
    let mut first = String::from("first line\n");
    for _ in 0..9 {
        first.push_str("thank you.\n");
    }
    first.push_str("end of part one");
    vec![
        piece(0, 300_000, &first, shadow),
        piece(300_000, 300_000, "part two begins\nok\nok\nok\nok", shadow),
        piece(600_000, 200_000, "ok\nok\nok\nok\nfinal words", shadow),
    ]
}

/// The `.txt` of G0 set 12, byte for byte: a chunk is a paragraph, a mark has its own line.
const SET_12_TXT: &str = "first line thank you.\n[lost — ASR loop collapsed, 8 duplicate lines removed]\nend of part one\n\npart two begins ok ok ok ok\n\nok ok ok ok final words";

fn speech(outcome: &TimedTranscribeOutcome) -> Vec<(u64, u64, &str)> {
    outcome
        .record_cues
        .as_ref()
        .expect("phrase times")
        .cues
        .iter()
        .filter_map(|cue| match cue {
            RecordCue::Speech {
                start_ms,
                end_ms,
                text,
                ..
            } => Some((*start_ms, *end_ms, text.as_str())),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_plain_run_keeps_shadow_timings_and_the_same_txt() {
    let dir = tempfile::tempdir().unwrap();
    let without = local_run(dir.path(), set_12(false), false).await;
    let with = local_run(dir.path(), set_12(true), true).await;

    assert_eq!(without.outcome.transcript.text, SET_12_TXT);
    assert_eq!(with.outcome.transcript, without.outcome.transcript);
    assert!(with.outcome.transcript.segments.is_empty(), "no times reach the files");
    // The report, the notes and the retry do not see the shadow.
    assert_eq!(with.outcome.asr_loop_quality, without.outcome.asr_loop_quality);
    assert_eq!(with.outcome.asr_vad, without.outcome.asr_vad);
    assert_eq!(with.outcome.asr_cue_quality, without.outcome.asr_cue_quality);
    assert_eq!(with.notes, without.notes);
    assert_eq!((with.retries, without.retries), (0, 0));
    assert_eq!(without.outcome.record_cues, None);

    let cues = speech(&with.outcome);
    assert_eq!(cues.first(), Some(&(0, 2_000, "first line")));
    assert_eq!(cues.last(), Some(&(612_000, 614_000, "final words")));
    assert!(cues.windows(2).all(|pair| pair[0].0 <= pair[1].0), "{cues:?}");

    // Card 147, review 142: the words of the record against the words of the
    // `.txt`. They differ in one known place (design-89 §8): the eight "ok" run
    // across two chunks, where the blank line between chunks keeps the line rule
    // of the text from seeing a loop and the cue rule collapses it.
    let record: Vec<&str> = cues.iter().flat_map(|c| c.2.split_whitespace()).collect();
    let mut text: Vec<&str> = SET_12_TXT
        .lines()
        .filter(|line| !line.starts_with("[lost"))
        .flat_map(str::split_whitespace)
        .collect();
    let first_ok = text.iter().position(|w| *w == "ok").unwrap();
    text.drain(first_ok + 1..first_ok + 8);
    assert_eq!(record, text);
}

/// Card 222: whisper-cli ends a line at every phrase, over a hundred in five
/// minutes. The text keeps lines of about half a minute of speech, as before, with
/// every word and nothing else; a script without spaces gets none.
#[tokio::test]
async fn card222_the_short_lines_of_whisper_are_joined() {
    let dir = tempfile::tempdir().unwrap();
    let said: Vec<String> = (0..120)
        .map(|i| match i % 3 {
            0 => format!("Phrase {i} begins,"),
            1 => "goes on".to_string(),
            _ => format!("and ends {i}."),
        })
        .collect();
    let run = local_run(dir.path(), vec![piece(0, 300_000, &said.join("\n"), true)], true).await;
    let text = run.outcome.transcript.text;
    assert!(text.split_whitespace().eq(said.iter().flat_map(|s| s.split_whitespace())));
    let lines: Vec<&str> = text.lines().collect();
    assert!((4..=10).contains(&lines.len()), "{} lines", lines.len());
    assert!(lines.iter().all(|line| line.ends_with('.') && !line.starts_with(' ')), "{text}");

    let mut only = piece(0, 60_000, "", false);
    only.txt = "今日は\n良い天気\nですね。\n".to_string();
    let run = local_run(dir.path(), vec![only], false).await;
    assert_eq!(run.outcome.transcript.text, "今日は良い天気ですね。");

    // Speech without a full stop does not grow into one endless line.
    let said = (0..200).map(|i| format!("word{i} again")).collect::<Vec<_>>().join("\n");
    let run = local_run(dir.path(), vec![piece(0, 300_000, &said, false)], false).await;
    let text = run.outcome.transcript.text;
    assert!(text.lines().all(|line| line.chars().count() < 700), "{text}");
    assert_eq!(text.split_whitespace().count(), 400);
}

#[tokio::test]
async fn repeats_in_the_shadow_start_no_retry() {
    let dir = tempfile::tempdir().unwrap();
    let looped = ["again"; 10].join("\n");
    let run = local_run(dir.path(), vec![piece(0, 60_000, &looped, true)], true).await;
    assert_eq!(run.retries, 0);
    let without = local_run(dir.path(), vec![piece(0, 60_000, &looped, false)], false).await;
    assert_eq!(run.outcome.transcript, without.outcome.transcript);
    assert_eq!(run.notes, without.notes);
}

#[tokio::test]
async fn a_chunk_without_a_shadow_leaves_the_record_without_times() {
    let dir = tempfile::tempdir().unwrap();
    let whole = local_run(dir.path(), set_12(false), false).await;
    for broken in [None, Some("not json".to_string()), Some(json_of(&[]))] {
        let mut pieces = set_12(true);
        pieces[1].json = broken.clone();
        let run = local_run(dir.path(), pieces, true).await;
        assert_eq!(run.outcome.record_cues, None, "{broken:?}");
        assert_eq!(run.outcome.transcript, whole.outcome.transcript, "{broken:?}");
    }
}

#[tokio::test]
async fn a_silent_chunk_does_not_take_the_times_of_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let pieces = vec![
        piece(0, 300_000, "hello", true),
        piece(300_000, 300_000, "", true),
        piece(600_000, 200_000, "bye", true),
    ];
    let run = local_run(dir.path(), pieces, true).await;
    assert_eq!(speech(&run.outcome), [(0, 2_000, "hello"), (600_000, 602_000, "bye")]);
}

#[test]
fn a_saved_chunk_brings_its_shadow_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chunk-0.json");
    let mut transcript = TimedTranscript::plain_text_only("hello");
    transcript.segments = vec![TimedSegment {
        start_ms: 0,
        end_ms: 2_000,
        text: "hello".into(),
        speaker: None,
    }];
    let run = AsrDecodeRun {
        temperature: 0.0,
        selected: true,
        condition_on_previous_text: true,
        isolated_clip: false,
        suppress_nst: true,
        vad_enabled: false,
        vad_model: None,
        vad_min_speech_ms: None,
        detected_language: None,
    };
    write_chunk_checkpoint(&path, &transcript, 0, &[run], false).unwrap();
    let resumed = read_resumed_chunk(&path, false, 300_000).unwrap().unwrap();
    let ChunkBody::Plain { text, shadow } = resumed.chunk.body else {
        panic!("a plain chunk");
    };
    assert_eq!(text, "hello");
    assert_eq!(shadow, Some(transcript.segments));
}

#[test]
fn only_a_window_launch_without_webvtt_adds_the_json_output() {
    let mut launch = WhisperLaunch {
        model: crate::whisper_catalog::catalog_entry("base").unwrap(),
        model_path: PathBuf::from("model.bin"),
        language: "auto".into(),
        tdrz: false,
        vad_model: Some(PathBuf::from("vad.bin")),
        export_webvtt: false,
        shadow_timings: false,
    };
    let args = |launch: &WhisperLaunch| {
        build_whisper_args(Path::new("a.wav"), Path::new("out"), launch, false)
    };
    let plain = [
        "-m", "model.bin", "-f", "a.wav", "-of", "out", "-l", "auto", "-otxt",
        "--suppress-nst",
    ];
    assert_eq!(args(&launch), plain);
    launch.shadow_timings = true;
    let mut with_json = plain.to_vec();
    with_json.push("-ojf");
    assert_eq!(args(&launch), with_json);
}

/// whisper-cli gives some tokens no length. The text has their words, so the
/// record must have them too, and so must the WebVTT parse (card 167).
#[tokio::test]
async fn a_token_without_length_keeps_its_word_in_the_record() {
    let dir = tempfile::tempdir().unwrap();
    let token = |text: &str, from: u64, to: u64| {
        format!(r#"{{"text":"{text}","offsets":{{"from":{from},"to":{to}}}}}"#)
    };
    let json = json_of(&[format!(
        r#"{{"offsets":{{"from":0,"to":3000}},"text":" Open the lid now.","tokens":[{},{},{},{},{}]}}"#,
        token(" Open", 0, 500),
        token(" the", 500, 500),
        token(" lid", 600, 1_000),
        token(" now", 1_100, 1_500),
        token(".", 1_500, 1_500),
    )]);
    let mut only = piece(0, 60_000, "Open the lid now.", true);
    only.json = Some(json.clone());
    let run = local_run(dir.path(), vec![only], true).await;
    assert_eq!(speech(&run.outcome), [(0, 1_500, "Open the lid now.")]);
    assert_eq!(parse_whisper_json(&json, false).unwrap().text, "Open the lid now.");
}
