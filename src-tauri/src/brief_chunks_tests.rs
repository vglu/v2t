//! Card 84: long transcripts are processed in parts, nothing is cut off. The
//! provider is a recording stand-in or a service on 127.0.0.1.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use crate::brief_chunks::split_transcript;
use crate::brief_openai::OpenAiProvider;
use crate::brief_pipeline::run_pipeline_with_provider;
use crate::brief_provider::{
    BriefActionItem, BriefAnchor, BriefDoc, BriefFrame, BriefItem, BriefProvider, FoldedSummary,
};
use crate::progress::{JobEvent, ProgressSink, SinkHandle};
use crate::settings::{AppSettings, BriefDocMode, BriefProviderKind};
use crate::test_http::{MockServer, Reply};

fn hms(seconds: usize) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds % 3600 / 60,
        seconds % 60
    )
}

/// A WebVTT call in Cyrillic of at least `chars` characters, one cue per 5 s.
fn call(chars: usize) -> (String, Vec<String>) {
    let mut vtt = String::from("WEBVTT\n\n");
    let mut cues = Vec::new();
    let mut written = 0;
    while written < chars {
        let n = cues.len();
        let cue = format!(
            "{}.000 --> {}.000\nРеплика номер {n}: обсуждаем выпуск и сроки поставки.\n\n",
            hms(n * 5),
            hms(n * 5 + 4),
        );
        written += cue.chars().count();
        vtt.push_str(&cue);
        cues.push(cue);
    }
    (vtt, cues)
}

/// The part as the transcript has it, without the line that tells the model
/// which part it is.
fn bare(sent: &str) -> &str {
    match sent.split_once("]\n\n") {
        Some((head, rest)) if head.starts_with("[This is part ") => rest,
        _ => sent,
    }
}

fn marks(part: &str) -> (String, String) {
    let starts: Vec<&str> = part
        .lines()
        .filter_map(|line| line.split_once(" --> "))
        .map(|(start, _)| &start[..8])
        .collect();
    (
        starts.first().unwrap_or(&"").to_string(),
        starts.last().unwrap_or(&"").to_string(),
    )
}

#[derive(Default)]
struct Recorder {
    parts: Mutex<Vec<String>>,
    folds: Mutex<Vec<String>>,
    /// Fail on this part, counted from 1.
    fail_at: Option<usize>,
    /// Press Stop while this part is processed.
    stop_at: Option<(usize, CancellationToken)>,
    /// Length of the summary of each part.
    summary_chars: usize,
}

#[async_trait]
impl BriefProvider for Arc<Recorder> {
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
        _: &[BriefFrame],
        _: &str,
        _: &CancellationToken,
    ) -> Result<BriefDoc, String> {
        let number = {
            let mut parts = self.parts.lock().unwrap();
            parts.push(transcript.to_string());
            parts.len()
        };
        if self.fail_at == Some(number) {
            return Err("the service broke".to_string());
        }
        if let Some((at, stop)) = &self.stop_at {
            if *at == number {
                stop.cancel();
            }
        }
        let (first, last) = marks(bare(transcript));
        Ok(BriefDoc {
            title: format!("Part {number}"),
            summary: "с".repeat(self.summary_chars.max(10)),
            decisions: vec![BriefItem {
                text: format!("decision {number}"),
                timestamp: first,
            }],
            action_items: vec![BriefActionItem {
                what: format!("task {number}"),
                who: "Not stated".to_string(),
                deadline: "Not stated".to_string(),
                timestamp: last,
            }],
            ..BriefDoc::default()
        })
    }

    async fn fold_summaries(
        &self,
        summaries: &str,
        _: &CancellationToken,
    ) -> Result<FoldedSummary, String> {
        let mut folds = self.folds.lock().unwrap();
        folds.push(summaries.to_string());
        Ok(FoldedSummary {
            title: "The whole call".to_string(),
            summary: format!("folded {} {}", folds.len(), "ф".repeat(self.summary_chars)),
        })
    }
}

#[derive(Default)]
struct Log(Mutex<Vec<String>>);

impl ProgressSink for Log {
    fn emit(&self, event: JobEvent) {
        if let JobEvent::QueueJobProgress(p) = event {
            self.0.lock().unwrap().push(p.message);
        }
    }
}

struct Run {
    result: Result<std::path::PathBuf, String>,
    log: Vec<String>,
    dir: tempfile::TempDir,
}

impl Run {
    fn markdown(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("call.brief.md")).unwrap()
    }
}

async fn run(
    vtt: &str,
    part_chars: u32,
    provider: Box<dyn BriefProvider>,
    cancel: CancellationToken,
) -> Run {
    let dir = tempfile::tempdir().unwrap();
    let transcript = dir.path().join("call.txt");
    let vtt_path = dir.path().join("call.vtt");
    std::fs::write(&transcript, "plain").unwrap();
    std::fs::write(&vtt_path, vtt).unwrap();
    let log = Arc::new(Log::default());
    let sink: SinkHandle = log.clone();
    let settings = AppSettings {
        brief_part_chars: part_chars,
        ..AppSettings::default()
    };
    let result = run_pipeline_with_provider(
        &sink,
        "job",
        &transcript,
        Some(&vtt_path),
        None,
        &settings,
        &cancel,
        provider,
    )
    .await;
    let log = log.0.lock().unwrap().clone();
    Run { result, log, dir }
}

#[test]
fn parts_add_up_to_the_transcript_and_keep_every_cue_whole() {
    let (vtt, cues) = call(300_000);
    let parts = split_transcript(&vtt, 8_000);
    assert!(parts.len() > 30);
    assert_eq!(parts.concat(), vtt);
    assert!(parts.iter().all(|p| p.chars().count() <= 8_000));
    for cue in &cues {
        assert_eq!(parts.iter().filter(|p| p.contains(cue.as_str())).count(), 1, "{cue}");
    }

    // Plain text is cut between lines; one endless line between words.
    let text = "перша репліка\nдруга репліка\n".repeat(500);
    let parts = split_transcript(&text, 1_000);
    assert_eq!(parts.concat(), text);
    assert!(parts.iter().all(|p| p.ends_with('\n') && p.chars().count() <= 1_000));

    let line = "слово ".repeat(1_000);
    let parts = split_transcript(&line, 1_000);
    assert_eq!(parts.concat(), line);
    assert!(parts.iter().all(|p| p.ends_with(' ') && p.chars().count() <= 1_000));

    let unbroken = "я".repeat(2_500);
    assert_eq!(split_transcript(&unbroken, 1_000).concat(), unbroken);
    assert_eq!(split_transcript("short", 1_000), ["short"]);
    assert_eq!(split_transcript("", 1_000), [""]);
}

#[tokio::test]
async fn a_long_call_reaches_the_service_whole_and_marks_stay_in_their_part() {
    let (vtt, cues) = call(300_000);
    let recorder = Arc::new(Recorder::default());

    let run = run(&vtt, 0, Box::new(recorder.clone()), CancellationToken::new()).await;

    run.result.as_ref().unwrap();
    let sent = recorder.parts.lock().unwrap().clone();
    assert!(sent.len() > 1);
    let joined: String = sent.iter().map(|p| bare(p)).collect();
    assert_eq!(joined, vtt);
    assert!(joined.contains(cues.last().unwrap().as_str()));

    let md = run.markdown();
    let total = sent.len();
    for (i, part) in sent.iter().enumerate() {
        let number = i + 1;
        let (first, last) = marks(bare(part));
        assert!(part.starts_with(&format!("[This is part {number} of {total}")), "{number}");
        assert!(md.contains(&format!("decision {number}  \n[Video @ {first}]")), "{md}");
        assert!(md.contains(&format!("task {number}  \n[Video @ {last}]")), "{md}");
        assert!(run.log.iter().any(|l| l.contains(&format!("Part {number} of {total}"))));
    }
    assert!(md.starts_with("# The whole call"), "{md}");
}

#[tokio::test]
async fn a_short_call_is_one_request_as_before() {
    let (vtt, _) = call(2_000);
    let recorder = Arc::new(Recorder::default());
    let run = run(&vtt, 0, Box::new(recorder.clone()), CancellationToken::new()).await;
    run.result.as_ref().unwrap();
    assert_eq!(*recorder.parts.lock().unwrap(), [vtt]);
    assert!(recorder.folds.lock().unwrap().is_empty());
    assert!(!run.log.iter().any(|l| l.contains("Part 1 of")));
}

#[tokio::test]
async fn a_failed_part_is_named_and_no_document_is_issued() {
    let (vtt, _) = call(10_000);
    let recorder = Arc::new(Recorder {
        fail_at: Some(3),
        ..Recorder::default()
    });
    let run = run(&vtt, 2_000, Box::new(recorder.clone()), CancellationToken::new()).await;
    let error = run.result.as_ref().unwrap_err();
    assert!(error.contains("part 3 of "), "{error}");
    assert!(error.contains("the service broke"), "{error}");
    assert_eq!(recorder.parts.lock().unwrap().len(), 3);
    let left: Vec<String> = std::fs::read_dir(run.dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains("brief"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[tokio::test]
async fn stop_between_parts_is_cancelled() {
    let (vtt, _) = call(10_000);
    let cancel = CancellationToken::new();
    let recorder = Arc::new(Recorder {
        stop_at: Some((2, cancel.clone())),
        ..Recorder::default()
    });
    let run = run(&vtt, 2_000, Box::new(recorder.clone()), cancel).await;
    assert_eq!(run.result.unwrap_err(), crate::pipeline::JOB_CANCELLED_MSG);
    assert_eq!(recorder.parts.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn long_part_summaries_are_folded_in_levels() {
    let (vtt, _) = call(20_000);
    let recorder = Arc::new(Recorder {
        summary_chars: 900,
        ..Recorder::default()
    });
    let run = run(&vtt, 2_000, Box::new(recorder.clone()), CancellationToken::new()).await;
    run.result.as_ref().unwrap();
    let parts = recorder.parts.lock().unwrap().len();
    let folds = recorder.folds.lock().unwrap().clone();
    // Not all summaries at once, and the folds are folded again.
    assert!(folds.len() > 2, "{}", folds.len());
    assert!(folds.iter().all(|f| f.chars().count() < parts * 900));
    assert!(!folds[0].contains("folded "));
    assert!(folds.last().unwrap().contains("folded "));
    assert!(run.markdown().contains(&format!("folded {} ", folds.len())));
}

#[tokio::test]
async fn a_temporary_error_repeats_only_that_part() {
    let server = MockServer::start(|_, n| {
        if n == 1 {
            Reply::status(503, "busy")
        } else {
            Reply::ok(serde_json::json!({
                "choices": [{"finish_reason": "stop", "message": {
                    "content": r#"{"title":"t","summary":"done"}"#
                }}]
            }))
        }
    });
    let provider = OpenAiProvider::new(
        &format!("{}/v1", server.url),
        "m",
        None,
        BriefDocMode::Brief,
    )
    .unwrap()
    .with_retry_delay(Duration::from_millis(1));
    let (vtt, _) = call(5_000);
    let parts = split_transcript(&vtt, 2_000).len();

    let run = run(&vtt, 2_000, Box::new(provider), CancellationToken::new()).await;

    run.result.unwrap();
    let requests = server.requests();
    // Each part once, the second one twice, then the summaries.
    assert_eq!(requests.len(), parts + 2);
    assert_eq!(requests[1].body, requests[2].body);
    assert_ne!(requests[0].body, requests[1].body);
}

#[test]
fn the_part_size_follows_the_service() {
    let mut settings = AppSettings::default();
    assert_eq!(settings.brief_part_limit(), 50_000);
    settings.brief_provider = BriefProviderKind::OpenAiCompatible;
    assert_eq!(settings.brief_part_limit(), 8_000);
    settings.brief_part_chars = 20_000;
    assert_eq!(settings.brief_part_limit(), 20_000);
    settings.brief_part_chars = 5;
    assert_eq!(settings.brief_part_limit(), 1_000);
}
