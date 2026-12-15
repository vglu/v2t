//! Card 153: phrase times that cannot be true are spread over their segment
//! before a record keeps them (whisper.cpp #4211: `--vad` with `-ml`).

use std::fs;
use std::path::Path;

use crate::record_store::{MadeBy, NewRecord, RecordStore, SourceKindOfRecord, VoicesFrom};
use crate::transcript_cleanup::{RecordCue, RecordCues};
use crate::whisper_local::parse_whisper_json;
use crate::word_log::WordLog;

/// One `-ojf` segment with a token per word, `token_ms` long each from `token_from`.
fn segment(from: u64, to: u64, token_from: u64, token_ms: u64, text: &str) -> String {
    let tokens: Vec<String> = text
        .split(' ')
        .enumerate()
        .map(|(i, word)| {
            let at = token_from + i as u64 * token_ms;
            format!(
                r#"{{"text":" {word}","offsets":{{"from":{at},"to":{}}}}}"#,
                at + token_ms
            )
        })
        .collect();
    format!(
        r#"{{"offsets":{{"from":{from},"to":{to}}},"text":" {text}","tokens":[{}]}}"#,
        tokens.join(",")
    )
}

const PIECES: [&str; 5] = [
    "First piece is here.",
    "Then a second one follows it.",
    "Third.",
    "And the fourth piece is the longest of all of them.",
    "Fifth piece.",
];
const LAST: &str = "The last piece keeps the whole segment.";

/// The shape of #4211: the pieces of one 20 s segment share its first 0.1 s,
/// the last one keeps the span to its end. Token times are on the shortened
/// VAD timeline, as whisper.cpp 1.9.6 writes them.
fn collapsed() -> String {
    let mut segments = vec![segment(0, 900, 0, 300, "Before it all.")];
    let mut token_from = 900;
    for text in PIECES {
        segments.push(segment(10_000, 10_100, token_from, 200, text));
        token_from += text.split(' ').count() as u64 * 200;
    }
    segments.push(segment(10_000, 30_000, token_from, 200, LAST));
    segments.push(segment(31_000, 32_000, token_from + 2_000, 300, "After it all."));
    format!(r#"{{"transcription":[{}]}}"#, segments.join(","))
}

fn new_record(txt: &Path, cues: RecordCues, log: WordLog) -> NewRecord {
    let log_collapsed = log.collapsed_for(&cues);
    let words = log.words_for(&cues);
    NewRecord {
        queue_item_id: "row-1".to_string(),
        track: 1,
        title: "Meeting".to_string(),
        source_kind: SourceKindOfRecord::Local,
        source: "meeting.wav".to_string(),
        media_path: None,
        kept_video: None,
        txt: txt.to_path_buf(),
        language: None,
        made_by: MadeBy::Local,
        voices_from: VoicesFrom::Source,
        duration_ms: Some(40_000),
        engine: None,
        model: None,
        provenance_json: None,
        cues,
        words,
        collapsed: log_collapsed,
        sound: None,
    }
}

struct Kept {
    _dir: tempfile::TempDir,
    /// (start, end, approximate, text) of each phrase, in order.
    phrases: Vec<(u64, u64, bool, String)>,
    recognised: Vec<(u64, u64, Option<String>)>,
}

fn keep(record: impl FnOnce(&Path) -> NewRecord) -> Kept {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let store = RecordStore::open(&data, &dir.path().join("local")).unwrap();
    let txt = dir.path().join("a.txt");
    fs::write(&txt, "text").unwrap();
    store.create_from_job(record(&txt)).unwrap();
    let sql = rusqlite::Connection::open(crate::record_store::db_path(&data)).unwrap();
    let phrases = sql
        .prepare("SELECT start_ms, end_ms, time_approx, text FROM phrases ORDER BY ord")
        .unwrap()
        .query_map([], |r| {
            Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64, r.get(2)?, r.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let recognised = sql
        .prepare("SELECT start_ms, end_ms, words_json FROM recognition_phrases ORDER BY seq")
        .unwrap()
        .query_map([], |r| {
            Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64, r.get(2)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    Kept {
        _dir: dir,
        phrases,
        recognised,
    }
}

/// Parsed as the app parses a decode, inside the word log of a job.
async fn decoded(json: &str) -> (RecordCues, WordLog) {
    let (transcript, log) =
        crate::word_log::capture(async { parse_whisper_json(json, false).unwrap() }).await;
    (RecordCues::all_speech(&transcript.segments), log)
}

#[tokio::test]
async fn collapsed_pieces_are_spread_over_their_segment() {
    let (cues, log) = decoded(&collapsed()).await;
    let kept = keep(|txt| new_record(txt, cues, log));
    let phrases = &kept.phrases;

    let texts: Vec<&str> = phrases.iter().map(|p| p.3.as_str()).collect();
    let mut expected = vec!["Before it all."];
    expected.extend(PIECES);
    expected.extend([LAST, "After it all."]);
    assert_eq!(texts, expected);

    let pieces = &phrases[1..7];
    assert_eq!(pieces[0].0, 10_000);
    assert_eq!(pieces[5].1, 30_000);
    for pair in pieces.windows(2) {
        assert_eq!(pair[0].1, pair[1].0, "{pieces:?}");
    }
    // By the length of the text: 20 s over 162 characters.
    let chars: u64 = pieces.iter().map(|p| p.3.chars().count() as u64).sum();
    for (start, end, approx, text) in pieces {
        assert!(*approx, "{text}");
        let share = 20_000 * text.chars().count() as u64 / chars;
        assert!((end - start).abs_diff(share) <= 1, "{pieces:?}");
    }
    // What lies outside the segment keeps its times and is not marked.
    assert_eq!((phrases[0].0, phrases[0].1, phrases[0].2), (0, 900, false));
    assert_eq!((phrases[7].0, phrases[7].2), (31_000, false));
    assert!(phrases.windows(2).all(|p| p[0].0 <= p[1].0));
    // The recognition is what the document starts from; word times that were
    // squeezed into 0.1 s are not kept.
    for (phrase, (start, end, words)) in phrases.iter().zip(&kept.recognised) {
        assert_eq!((*start, *end), (phrase.0, phrase.1));
        assert_eq!(words.is_none(), phrase.2, "{words:?}");
    }
}

fn speech(start_ms: u64, end_ms: u64, text: &str) -> RecordCue {
    RecordCue::Speech {
        start_ms,
        end_ms,
        text: text.to_string(),
        speaker: None,
    }
}

fn from_cues(cues: Vec<RecordCue>) -> Vec<(u64, u64, bool, String)> {
    keep(|txt| new_record(txt, RecordCues { cues }, WordLog::default())).phrases
}

fn times(phrases: &[(u64, u64, bool, String)]) -> Vec<(u64, u64, bool)> {
    phrases.iter().map(|p| (p.0, p.1, p.2)).collect()
}

/// The card's fixture with nothing known of the segment but its neighbours:
/// five phrases of 0.1 s in one slot, then the next one at 5 s.
#[test]
fn five_phrases_of_a_tenth_in_one_slot_are_spread_up_to_the_next_one() {
    let mut cues: Vec<RecordCue> = (0..5).map(|_| speech(1_000, 1_100, "ten chars.")).collect();
    cues.push(speech(5_000, 6_000, "Next."));
    let phrases = from_cues(cues);

    // 50 characters at 70 ms each: not stretched over the whole silence.
    assert_eq!(
        times(&phrases),
        vec![
            (1_000, 1_700, true),
            (1_700, 2_400, true),
            (2_400, 3_100, true),
            (3_100, 3_800, true),
            (3_800, 4_500, true),
            (5_000, 6_000, false),
        ]
    );
}

#[test]
fn a_start_that_steps_back_is_put_in_order() {
    let phrases = from_cues(vec![
        speech(1_000, 4_000, "ten chars."),
        speech(500, 2_500, "ten chars."),
        speech(6_000, 7_000, "Next."),
    ]);
    assert_eq!(
        times(&phrases),
        vec![(500, 2_250, true), (2_250, 4_000, true), (6_000, 7_000, false)]
    );
}

/// QA 153: a hand-reordered file can step back more than once.
#[test]
fn starts_that_step_back_twice_still_come_out_in_order() {
    let phrases = from_cues(vec![
        speech(1_000, 3_000, "ten chars."),
        speech(5_000, 5_050, "ten chars."),
        speech(500, 2_500, "ten chars."),
        speech(9_000, 10_000, "Next."),
    ]);
    let t = times(&phrases);
    assert!(t.windows(2).all(|w| w[0].0 <= w[1].0), "{t:?}");
    assert!(t.iter().all(|x| x.0 < x.1), "{t:?}");
}

#[test]
fn times_that_can_be_true_are_left_alone() {
    let cues = vec![
        speech(0, 200, "Yes."),
        speech(200, 3_000, "That is right, and it goes on."),
        // Two voices at once: an overlap with starts in order is real speech.
        speech(2_500, 4_000, "Sure it does."),
        // A short word with nothing to share: not squeezed in by its neighbour.
        speech(4_000, 4_150, "No."),
        speech(4_150, 6_000, "Not at all, never."),
    ];
    let expected = vec![
        (0, 200, false),
        (200, 3_000, false),
        (2_500, 4_000, false),
        (4_000, 4_150, false),
        (4_150, 6_000, false),
    ];
    assert_eq!(times(&from_cues(cues)), expected);
}

/// A lost span is data about the recording: no phrase is moved across it.
#[test]
fn a_lost_span_bounds_what_is_spread() {
    let phrases = from_cues(vec![
        speech(1_000, 1_050, "ten chars."),
        speech(1_000, 1_100, "ten chars."),
        RecordCue::Lost {
            from_ms: 1_500,
            to_ms: 9_000,
            cue_from_ms: 1_500,
            cue_to_ms: 9_000,
            unrecoverable: false,
        },
        speech(9_000, 10_000, "Next."),
    ]);
    assert_eq!(
        times(&phrases),
        vec![(1_000, 1_250, true), (1_250, 1_500, true), (1_500, 9_000, false), (9_000, 10_000, false)]
    );
}

/// Card 170: the record keeps times put to the sound; the cues it was given are what the
/// result files were written from, and they are not touched.
#[tokio::test]
async fn a_record_keeps_the_times_the_sound_gives_and_the_cues_stay() {
    let json = format!(
        r#"{{"transcription":[{}]}}"#,
        segment(0, 6_200, 0, 400, "Three seconds of nothing then this.")
    );
    let (cues, log) = decoded(&json).await;
    let before = cues.cues.clone();
    let map = crate::speech_edges::SpeechMap::from_spans(&[(3_000, 6_000)], 7_000);
    let kept = keep(|txt| {
        let mut record = new_record(txt, cues.clone(), log);
        record.sound = Some(crate::phrase_snap::Sound { map, vad: true, real: vec![] });
        record
    });
    assert_eq!(kept.phrases[0].0, 2_960);
    assert_eq!(kept.recognised[0].0, 2_960);
    assert_eq!(cues.cues, before);
}
