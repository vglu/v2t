//! Card 145: a cue must get the words of its own decoding, or none. Chunks are
//! run through the real split loop and cleanup; only cutting and decoding are fakes.

use crate::chunk_loop::{
    chunk_layout, run_split, ChunkCutter, ChunkDecode, ChunkDecoder, ChunkSpec, ChunkingProfile,
    SplitRun,
};
use crate::record_store::Word;
use crate::timed_transcript::{TimedSegment, TimedTranscript};
use crate::transcript_cleanup::{
    clean_transcript, clean_transcript_without_redecode, CleanTranscript, CleanupRequest,
    ClipRequest, DecodedChunk, RangeAbort, RangeDecode, RangeDecoder,
};
use crate::transcript_cleanup::{ChunkBody, RecordCue};
use crate::whisper_local::parse_whisper_json;
use std::path::Path;
use tokio_util::sync::CancellationToken;

/// One whisper.cpp segment of two tokens "Yes" + "sir." split at `split_ms`.
fn said(from_ms: u64, split_ms: u64) -> String {
    let to_ms = from_ms + 1_000;
    format!(
        r#"{{"offsets":{{"from":{from_ms},"to":{to_ms}}},"text":" Yes sir.","tokens":[
            {{"text":" Yes","offsets":{{"from":{from_ms},"to":{split_ms}}}}},
            {{"text":" sir.","offsets":{{"from":{split_ms},"to":{to_ms}}}}}]}}"#
    )
}

fn json(segments: &[String]) -> String {
    format!(r#"{{"transcription":[{}]}}"#, segments.join(","))
}

fn words(from_ms: u64, split_ms: u64) -> Vec<Word> {
    vec![
        (from_ms, split_ms, "Yes".to_string()),
        (split_ms, from_ms + 1_000, "sir.".to_string()),
    ]
}

struct NoCut;

impl ChunkCutter for NoCut {
    async fn cut_chunk(&mut self, _spec: &ChunkSpec, _out: &Path) -> Result<(), String> {
        Ok(())
    }
}

struct FakeDecoder(Vec<String>);

impl ChunkDecoder for FakeDecoder {
    async fn decode_chunk(&mut self, _wav: &Path, spec: &ChunkSpec) -> Result<ChunkDecode, String> {
        Ok(ChunkDecode {
            transcript: parse_whisper_json(&self.0[spec.index as usize], false)?,
            samples: Vec::new(),
            runs: vec![crate::timed_transcript::AsrDecodeRun {
                temperature: 0.0,
                selected: true,
                condition_on_previous_text: true,
                isolated_clip: false,
                suppress_nst: true,
                vad_enabled: false,
                vad_model: None,
                vad_min_speech_ms: None,
                detected_language: None,
            }],
        })
    }
}

/// Two chunks of a 400 s track: the second one starts at 255 s.
async fn split(dir: &Path, chunks: [String; 2]) -> Vec<DecodedChunk> {
    let layout = chunk_layout(400 * 32_000, true);
    assert_eq!(layout.chunks.len(), 2);
    assert_eq!(layout.chunks[1].start_ms, 255_000);
    let cancel = CancellationToken::new();
    run_split(
        SplitRun {
            layout: &layout,
            profile: ChunkingProfile::local("t"),
            export_webvtt: true,
            work_dir: dir,
            checkpoint_dir: &dir.join("checkpoints"),
            cancel: &cancel,
        },
        &mut NoCut,
        &mut FakeDecoder(chunks.into()),
    )
    .await
    .unwrap()
    .chunks
}

fn request<'a>(chunks: Vec<DecodedChunk>, cancel: &'a CancellationToken) -> CleanupRequest<'a> {
    CleanupRequest {
        chunks,
        media_end_ms: 400_000,
        total_ms: 400_000,
        vad_enabled: false,
        vad_model_file: None,
        cancel,
    }
}

/// (start, words) of each speech cue.
fn by_cue(clean: &CleanTranscript, log: crate::word_log::WordLog) -> Vec<(u64, Vec<Word>)> {
    let cues = clean.record_cues().unwrap();
    let words = log.words_for(&cues);
    cues.cues
        .iter()
        .zip(words)
        .filter_map(|(cue, words)| match cue {
            RecordCue::Speech { start_ms, .. } => Some((*start_ms, words)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn an_overlap_and_a_later_equal_cue_keep_their_own_words() {
    let dir = tempfile::tempdir().unwrap();
    // 260 s is heard by both chunks (split differently), 355 s by the second only.
    let first = json(&[said(260_000, 260_300)]);
    let second = json(&[said(5_000, 5_600), said(100_000, 100_800)]);
    let (chunks, log) =
        crate::word_log::capture(split(dir.path(), [first, second])).await;
    let cancel = CancellationToken::new();
    let clean =
        clean_transcript_without_redecode(request(chunks, &cancel), &mut |_| {}).unwrap();

    assert_eq!(
        by_cue(&clean, log),
        vec![
            (260_000, words(260_000, 260_300)),
            (355_000, words(355_000, 355_800)),
        ]
    );
}

/// The first chunk comes from its checkpoint, so its words are not known. The
/// second chunk heard the same cue: its words are not the first one's.
#[tokio::test]
async fn a_resumed_cue_takes_no_words_from_the_overlapping_chunk() {
    let dir = tempfile::tempdir().unwrap();
    let first = json(&[said(260_000, 260_300)]);
    let second = json(&[said(5_000, 5_600)]);
    split(dir.path(), [first.clone(), second.clone()]).await;
    std::fs::remove_file(dir.path().join("checkpoints").join("chunk-1.json")).unwrap();

    let (chunks, log) =
        crate::word_log::capture(split(dir.path(), [first, second])).await;
    let cancel = CancellationToken::new();
    let clean =
        clean_transcript_without_redecode(request(chunks, &cancel), &mut |_| {}).unwrap();

    assert_eq!(by_cue(&clean, log), vec![(260_000, Vec::new())]);
}

struct FakeClip {
    json: String,
    vad: bool,
}

impl RangeDecoder for FakeClip {
    async fn decode_range(&mut self, _clip: ClipRequest) -> Result<RangeDecode, RangeAbort> {
        if self.vad {
            crate::word_log::note_vad();
        }
        Ok(RangeDecode::Segments(
            parse_whisper_json(&self.json, false).unwrap().segments,
        ))
    }
}

/// A lost span at 100 s is decoded again from 40 s: what the clip adds gets the
/// clip's words on the track timeline, what the track kept is not overwritten.
#[tokio::test]
async fn a_re_decoded_clip_gives_words_only_to_what_it_replaced() {
    let mut first = vec![said(50_000, 50_300)];
    // Once a segment has tokens, only tokens give words: the loop needs them too.
    first.extend((0..10).map(|i| {
        let from = 100_000 + i * 500;
        let to = from + 500;
        format!(
            r#"{{"offsets":{{"from":{from},"to":{to}}},"text":" Again.","tokens":[
                {{"text":" Again.","offsets":{{"from":{from},"to":{to}}}}}]}}"#
        )
    }));
    // Clip times are relative to 40 s; the first one repeats the kept cue at 50 s.
    let clip = json(&[said(10_000, 10_700), said(61_000, 61_400)]);
    let cancel = CancellationToken::new();
    let (clean, log) = crate::word_log::capture(async {
        let chunk = DecodedChunk {
            start_ms: 0,
            duration_ms: 400_000,
            body: ChunkBody::Timed(parse_whisper_json(&json(&first), false).unwrap()),
            samples: Vec::new(),
        };
        clean_transcript(request(vec![chunk], &cancel), &mut FakeClip { json: clip, vad: false }, &mut |_| {})
            .await
            .unwrap()
    })
    .await;

    let cues = by_cue(&clean, log);
    let at = |start: u64| cues.iter().find(|(s, _)| *s == start).map(|(_, w)| w.clone());
    assert_eq!(at(101_000), Some(words(101_000, 101_400)), "{cues:?}");
    let kept = at(50_000).expect("the cue outside the lost span stays");
    assert_ne!(kept, words(50_000, 50_700), "the words of the discarded margin cue");
}

/// Card 221: the first attempt at a clip may run with VAD, and then its times are
/// not on the real timeline; without VAD they are.
#[tokio::test]
async fn a_clip_has_real_times_only_when_it_ran_without_vad() {
    let looped: Vec<TimedSegment> = (0..10)
        .map(|i| TimedSegment {
            start_ms: 100_000 + i * 500,
            end_ms: 100_500 + i * 500,
            text: "again".into(),
            speaker: None,
        })
        .collect();
    for vad in [false, true] {
        let cancel = CancellationToken::new();
        let (clean, log) = crate::word_log::capture(async {
            let chunk = DecodedChunk {
                start_ms: 0,
                duration_ms: 400_000,
                body: ChunkBody::Timed(TimedTranscript::from_segments(looped.clone())),
                samples: Vec::new(),
            };
            let mut clip = FakeClip { json: json(&[said(61_000, 61_400)]), vad };
            clean_transcript(request(vec![chunk], &cancel), &mut clip, &mut |_| {})
                .await
                .unwrap()
        })
        .await;
        let cues = clean.record_cues().unwrap();
        assert_eq!(log.real_for(&cues), vec![!vad], "vad {vad}: {cues:?}");
    }
}

/// Card 153: a span of collapsed pieces is told on the track's timeline, and
/// does not hold where another decode gave the phrases.
#[tokio::test]
async fn a_collapsed_span_moves_with_its_chunk_and_goes_with_its_decode() {
    let dir = tempfile::tempdir().unwrap();
    let pieces = json(&[
        r#"{"offsets":{"from":5000,"to":5100},"text":" Yes."}"#.to_string(),
        r#"{"offsets":{"from":5000,"to":9000},"text":" Sir."}"#.to_string(),
    ]);
    let (chunks, log) = crate::word_log::capture(async {
        split(dir.path(), [json(&[said(1_000, 1_300)]), pieces.clone()]).await
    })
    .await;
    let cancel = CancellationToken::new();
    let clean =
        clean_transcript_without_redecode(request(chunks, &cancel), &mut |_| {}).unwrap();
    assert_eq!(
        log.collapsed_for(&clean.record_cues().unwrap()),
        [(260_000, 264_000)]
    );

    let (better, log) = crate::word_log::capture(async {
        let (_, first) = crate::word_log::capture(async { parse_whisper_json(&pieces, false) }).await;
        crate::word_log::heard(first, 0, &[]);
        let better = parse_whisper_json(&json(&[said(5_000, 5_600)]), false).unwrap();
        crate::word_log::redecoded(Default::default(), 0, &better.segments);
        crate::transcript_cleanup::RecordCues::all_speech(&better.segments)
    })
    .await;
    assert!(log.collapsed_for(&better).is_empty());
}

/// Card 153 review: both chunks hear the overlap. The second one collapsed
/// there, and the merge keeps the first one's phrases: its span is not theirs.
#[tokio::test]
async fn a_collapsed_span_does_not_touch_the_phrases_of_another_chunk() {
    let dir = tempfile::tempdir().unwrap();
    let first = json(&[said(260_000, 260_300), said(262_000, 262_500)]);
    let second = json(&[
        r#"{"offsets":{"from":5000,"to":5100},"text":" Yes sir."}"#.to_string(),
        r#"{"offsets":{"from":5000,"to":12000},"text":" Yes sir."}"#.to_string(),
    ]);
    let (chunks, log) = crate::word_log::capture(split(dir.path(), [first, second])).await;
    let cancel = CancellationToken::new();
    let clean =
        clean_transcript_without_redecode(request(chunks, &cancel), &mut |_| {}).unwrap();
    let mut cues = clean.record_cues().unwrap();
    let as_heard = cues.cues.clone();

    let collapsed = log.collapsed_for(&cues);
    let approx = crate::phrase_times::guard(&mut cues.cues, &collapsed, None);

    assert_eq!(cues.cues, as_heard);
    assert!(!approx.contains(&true), "{approx:?}");
}
