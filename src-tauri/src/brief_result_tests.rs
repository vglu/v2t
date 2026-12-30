//! Card 87: the summary is data. Only the model is a stand-in; the documents,
//! the saved result and the reading of it are the real ones.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::brief_pipeline::{run_brief_tracks, run_pipeline_with_provider, TrackBrief};
use crate::brief_provider::*;
use crate::brief_result::{self, brief_plain_text, BriefResult, ResultTask};
use crate::progress::{JobEvent, ProgressSink, SinkHandle};
use crate::settings::{AppSettings, BriefDocMode, BriefProviderKind};

struct Silent;

impl ProgressSink for Silent {
    fn emit(&self, _: JobEvent) {}
}

/// A model that fills every field, each with a word of its own.
#[derive(Clone, Default)]
struct Full {
    /// Fails for a transcript that says this.
    refuses: Option<&'static str>,
}

#[async_trait]
impl BriefProvider for Full {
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
        source_name: &str,
        _: &CancellationToken,
    ) -> Result<BriefDoc, String> {
        if self.refuses.is_some_and(|word| transcript.contains(word)) {
            return Err("the model said no".to_string());
        }
        let item = |text: &str, timestamp: &str| BriefItem {
            text: text.to_string(),
            timestamp: timestamp.to_string(),
        };
        let words = |word: &str| vec![word.to_string()];
        Ok(BriefDoc {
            title: "qqtitle".into(),
            source: source_name.to_string(),
            summary: "qqsummary".into(),
            purpose: "qqpurpose".into(),
            attendees: words("qqattendee"),
            decisions: vec![item("qqdecision", "00:12:34")],
            action_items: vec![
                BriefActionItem {
                    what: "qqnamedtask".into(),
                    who: "qqwho".into(),
                    deadline: "qqdeadline".into(),
                    timestamp: "00:13:00".into(),
                },
                BriefActionItem {
                    what: "qqorphantask".into(),
                    who: "Not stated".into(),
                    deadline: "  ".into(),
                    timestamp: String::new(),
                },
            ],
            open_questions: vec![item("qqquestion", "")],
            scope_in: words("qqscopein"),
            scope_out: words("qqscopeout"),
            acceptance_criteria: words("qqcriterion"),
            release_notes: words("qqrelease"),
            risks: vec![BriefRisk {
                text: "qqrisk".into(),
                severity: "high".into(),
            }],
            glossary: vec![BriefGlossaryEntry {
                term: "qqterm".into(),
                meaning: "qqmeaning".into(),
                source: String::new(),
                type_format: String::new(),
            }],
            business_rules: vec![BriefBusinessRule {
                id: "BR-01".into(),
                text: "qqrule".into(),
                timestamp: String::new(),
                screenshot_refs: Vec::new(),
            }],
            formulas: vec![BriefFormula {
                name: "qqformulaname".into(),
                formula: "qqformula".into(),
                inputs: String::new(),
                example: String::new(),
            }],
            worked_examples: vec![BriefWorkedExample {
                title: "qqexample".into(),
                steps: words("qqstep"),
                timestamp: String::new(),
            }],
            edge_cases: vec![BriefEdgeCase {
                case: "qqedge".into(),
                expected: "qqexpected".into(),
            }],
            work_items: vec![BriefWorkItem {
                id: "7654321".into(),
                title: "qqworkitem".into(),
                source: String::new(),
            }],
            ..BriefDoc::default()
        })
    }
}

/// Every word of [`Full`] and of the settings that a document must carry.
const EVERYTHING: &[&str] = &[
    "qqsummary",
    "qqpurpose",
    "qqattendee",
    "qqdecision",
    "00:12:34",
    "qqnamedtask",
    "qqwho",
    "qqdeadline",
    "qqorphantask",
    "qqquestion",
    "qqscopein",
    "qqscopeout",
    "qqcriterion",
    "qqrelease",
    "qqrisk",
    "qqterm",
    "qqmeaning",
    "qqrule",
    "qqformula",
    "qqexample",
    "qqstep",
    "qqedge",
    "qqexpected",
    "7654321",
    "qqworkitem",
    // Who made it.
    "qqmodel",
    "example.test",
    // What it lacks: there is no video here.
    "Video was not available",
];

fn settings(mode: BriefDocMode) -> AppSettings {
    AppSettings {
        brief_doc_mode: mode,
        brief_provider: BriefProviderKind::OpenAiCompatible,
        brief_base_url: "http://user:secret@example.test:1234/v1?key=hidden".to_string(),
        brief_openai_model: "qqmodel".to_string(),
        ..AppSettings::default()
    }
}

fn sink() -> SinkHandle {
    Arc::new(Silent)
}

fn transcript(dir: &Path, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path
}

async fn summarize(dir: &Path, mode: BriefDocMode) -> PathBuf {
    let input = transcript(dir, "talk.txt", "[00:12:34] We talked.");
    run_pipeline_with_provider(
        &sink(),
        "card87",
        &input,
        None,
        None,
        &settings(mode),
        &CancellationToken::new(),
        Box::new(Full::default()),
    )
    .await
    .unwrap()
}

/// The words a PDF draws, read back through the fonts' ToUnicode maps.
fn pdf_text(path: &Path) -> String {
    use lopdf::{content::Content, Document, Object};

    fn code(hex: &str) -> Option<u32> {
        u32::from_str_radix(hex.trim_matches(['<', '>']), 16).ok()
    }

    let doc = Document::load(path).unwrap();
    let mut text = String::new();
    for page in doc.get_pages().into_values() {
        let mut maps: HashMap<Vec<u8>, HashMap<u32, char>> = HashMap::new();
        for (name, font) in doc.get_page_fonts(page).unwrap() {
            let id = font.get(b"ToUnicode").unwrap().as_reference().unwrap();
            let stream = doc.get_object(id).unwrap().as_stream().unwrap();
            let cmap = stream
                .decompressed_content()
                .unwrap_or_else(|_| stream.content.clone());
            let mut map = HashMap::new();
            let mut inside = false;
            for line in String::from_utf8_lossy(&cmap).lines() {
                if line.contains("beginbfchar") {
                    inside = true;
                } else if line.contains("endbfchar") {
                    inside = false;
                } else if inside {
                    let mut pair = line.split_whitespace();
                    if let (Some(glyph), Some(unicode)) = (
                        pair.next().and_then(code),
                        pair.next().and_then(code).and_then(char::from_u32),
                    ) {
                        map.insert(glyph, unicode);
                    }
                }
            }
            maps.insert(name, map);
        }
        let content = Content::decode(&doc.get_page_content(page).unwrap()).unwrap();
        let mut font = Vec::new();
        for op in content.operations {
            match op.operator.as_str() {
                "Tf" => font = op.operands[0].as_name().unwrap().to_vec(),
                "Tj" | "TJ" => {
                    let strings = op.operands.iter().flat_map(|operand| match operand {
                        Object::Array(all) => all.clone(),
                        one => vec![one.clone()],
                    });
                    for string in strings {
                        let Object::String(bytes, _) = string else {
                            continue;
                        };
                        for pair in bytes.chunks_exact(2) {
                            let glyph = u32::from(u16::from_be_bytes([pair[0], pair[1]]));
                            text.extend(maps.get(&font).and_then(|map| map.get(&glyph)));
                        }
                    }
                    // A drawn line ends here; wrapped words join with a space.
                    text.push(' ');
                }
                _ => {}
            }
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn read_in(dir: &Path, path: &Path) -> Result<BriefResult, String> {
    brief_result::read(path.to_str().unwrap(), dir.to_str(), &[])
}

async fn assert_every_section(mode: BriefDocMode, name: &str) {
    let dir = tempfile::tempdir().unwrap();
    let pdf = summarize(dir.path(), mode).await;
    let documents = [
        ("pdf", pdf_text(&pdf)),
        (
            "md",
            std::fs::read_to_string(pdf.with_extension("md")).unwrap(),
        ),
    ];
    let result = read_in(dir.path(), &dir.path().join(name)).unwrap();
    let plain = brief_plain_text(&result);
    let mut missing = Vec::new();
    for (kind, text) in documents.iter().chain([&("clipboard", plain)]) {
        for word in EVERYTHING {
            if !text.contains(word) {
                missing.push(format!("{kind}: {word}"));
            }
        }
    }
    assert!(missing.is_empty(), "{mode:?} lacks {missing:?}");
}

#[tokio::test]
async fn every_section_is_in_the_pdf_the_markdown_and_the_clipboard_of_a_brief() {
    assert_every_section(BriefDocMode::Brief, "talk.brief.json").await;
}

#[tokio::test]
async fn every_section_is_in_the_pdf_the_markdown_and_the_clipboard_of_an_fdd() {
    assert_every_section(BriefDocMode::Fdd, "talk.fdd.brief.json").await;
}

#[tokio::test]
async fn the_saved_result_is_the_summary_as_data() {
    let dir = tempfile::tempdir().unwrap();
    summarize(dir.path(), BriefDocMode::Brief).await;

    let saved = json(&dir.path().join("talk.brief.json"));
    assert_eq!(saved["kind"], "brief");
    assert_eq!(saved["summary"], "qqsummary");
    assert_eq!(saved["decisions"][0]["text"], "qqdecision");
    assert_eq!(saved["decisions"][0]["time"], "00:12:34");
    assert_eq!(saved["openQuestions"][0]["text"], "qqquestion");
    assert_eq!(saved["openQuestions"][0]["time"], Value::Null);
    assert_eq!(saved["madeBy"]["provider"], "openAiCompatible");
    assert_eq!(saved["madeBy"]["model"], "qqmodel");
    assert_eq!(saved["madeBy"]["host"], "example.test");
    assert_eq!(saved["incomplete"]["withoutFrames"], true);
    let whole = saved.to_string();
    assert!(!whole.contains("secret") && !whole.contains("hidden"), "{whole}");
}

#[tokio::test]
async fn a_task_without_a_name_or_a_deadline_stays_empty() {
    let dir = tempfile::tempdir().unwrap();
    let pdf = summarize(dir.path(), BriefDocMode::Brief).await;

    let saved = json(&dir.path().join("talk.brief.json"));
    assert_eq!(saved["tasks"][0]["assignee"], "qqwho");
    assert_eq!(saved["tasks"][0]["deadline"], "qqdeadline");
    assert_eq!(saved["tasks"][1]["description"], "qqorphantask");
    assert_eq!(saved["tasks"][1]["assignee"], Value::Null);
    assert_eq!(saved["tasks"][1]["deadline"], Value::Null);

    let result = read_in(dir.path(), &dir.path().join("talk.brief.json")).unwrap();
    let md = std::fs::read_to_string(pdf.with_extension("md")).unwrap();
    for text in [pdf_text(&pdf), md, brief_plain_text(&result)] {
        assert!(!text.contains("Not stated"), "{text}");
        // Only the named task has the two labels.
        assert_eq!(text.matches("Who:").count(), 1, "{text}");
        assert_eq!(text.matches("Deadline:").count(), 1, "{text}");
    }
}

#[tokio::test]
async fn the_saved_result_reads_back_the_same_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    summarize(dir.path(), BriefDocMode::Fdd).await;
    let path = dir.path().join("talk.fdd.brief.json");

    // Nothing is kept in memory: the file is all a new start has.
    let result = read_in(dir.path(), &path).unwrap();

    assert_eq!(serde_json::to_value(&result).unwrap(), json(&path));
    assert_eq!(result.tasks.len(), 2);
    assert_eq!(read_in(dir.path(), &path).unwrap(), result);
}

#[tokio::test]
async fn the_clipboard_text_has_no_markup() {
    let dir = tempfile::tempdir().unwrap();
    summarize(dir.path(), BriefDocMode::Fdd).await;
    let result = read_in(dir.path(), &dir.path().join("talk.fdd.brief.json")).unwrap();

    let text = brief_plain_text(&result);

    assert!(text.starts_with("qqtitle\n"), "{text}");
    assert!(text.contains("\n- qqdecision [00:12:34]\n"), "{text}");
    assert!(
        text.contains("\n- qqnamedtask [00:13:00] (Who: qqwho; Deadline: qqdeadline)\n"),
        "{text}"
    );
    assert!(text.contains("\n- qqorphantask\n"), "{text}");
    for mark in ["# ", "**", "|", "```", "<", "\\", "\n\n\n", "{", "None stated"] {
        assert!(!text.contains(mark), "{mark:?} in {text}");
    }
}

#[tokio::test]
async fn two_tracks_make_two_documents_with_names_of_their_own() {
    let dir = tempfile::tempdir().unwrap();
    let tracks: Vec<TrackBrief> = ["talk_1.txt", "talk_2.txt"]
        .iter()
        .map(|name| TrackBrief {
            transcript: transcript(dir.path(), name, name),
            video: None,
            edited: None,
        })
        .collect();

    run_brief_tracks(
        &sink(),
        "card87",
        &tracks,
        &settings(BriefDocMode::Brief),
        &CancellationToken::new(),
        &|| Ok(Box::new(Full::default()) as Box<dyn BriefProvider>),
    )
    .await
    .unwrap();

    for stem in ["talk_1", "talk_2"] {
        for ending in ["brief.pdf", "brief.md", "brief.json"] {
            let path = dir.path().join(format!("{stem}.{ending}"));
            assert!(path.is_file(), "{}", path.display());
        }
        assert_eq!(
            json(&dir.path().join(format!("{stem}.brief.json")))["source"],
            format!("{stem}.txt")
        );
    }
}

/// Card 149: the job's summary of a reused result takes the record's edit.
#[tokio::test]
async fn a_track_with_an_edited_text_is_summarized_from_it() {
    let dir = tempfile::tempdir().unwrap();
    // The provider refuses the word of the file, so only the edit can pass.
    let tracks = [TrackBrief {
        transcript: transcript(dir.path(), "talk.txt", "unlucky"),
        video: None,
        edited: Some(crate::brief_input::TranscriptInput {
            text: "fine".to_string(),
            vtt: None,
        }),
    }];

    run_brief_tracks(
        &sink(),
        "card149",
        &tracks,
        &settings(BriefDocMode::Brief),
        &CancellationToken::new(),
        &|| {
            Ok(Box::new(Full {
                refuses: Some("unlucky"),
            }) as Box<dyn BriefProvider>)
        },
    )
    .await
    .unwrap();

    assert!(dir.path().join("talk.brief.json").is_file());
}

/// Card 149: the job's summary of a reused result whose words were all removed.
#[tokio::test]
async fn a_track_whose_edited_text_has_no_words_is_not_summarized() {
    let dir = tempfile::tempdir().unwrap();
    let track = || TrackBrief {
        transcript: transcript(dir.path(), "talk.txt", "fine"),
        video: None,
        edited: Some(crate::brief_input::TranscriptInput {
            text: String::new(),
            vtt: None,
        }),
    };
    assert!(crate::brief_pipeline::tracks_to_summarize(true, vec![track()]).is_none());

    let error = run_brief_tracks(
        &sink(),
        "card149",
        &[track()],
        &settings(BriefDocMode::Brief),
        &CancellationToken::new(),
        &|| Ok(Box::new(Full::default()) as Box<dyn BriefProvider>),
    )
    .await
    .unwrap_err();

    assert!(error.contains("no text"), "{error}");
    assert!(!dir.path().join("talk.brief.json").exists());
}

#[tokio::test]
async fn a_track_that_fails_does_not_take_the_others_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let tracks: Vec<TrackBrief> = [("talk_1.txt", "unlucky"), ("talk_2.txt", "fine")]
        .iter()
        .map(|(name, text)| TrackBrief {
            transcript: transcript(dir.path(), name, text),
            video: None,
            edited: None,
        })
        .collect();

    let error = run_brief_tracks(
        &sink(),
        "card87",
        &tracks,
        &settings(BriefDocMode::Brief),
        &CancellationToken::new(),
        &|| {
            Ok(Box::new(Full {
                refuses: Some("unlucky"),
            }) as Box<dyn BriefProvider>)
        },
    )
    .await
    .unwrap_err();

    assert!(error.contains("talk_1.txt") && error.contains("the model said no"), "{error}");
    assert!(dir.path().join("talk_2.brief.json").is_file());
    assert!(!dir.path().join("talk_1.brief.json").exists());
}

#[tokio::test]
async fn a_new_summary_does_not_take_the_name_of_a_saved_result() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("talk.brief.json"), "theirs").unwrap();

    assert_eq!(
        crate::brief_input::free_stem(dir.path(), "talk", "brief"),
        "talk (2)"
    );
}

/// A result file as the pipeline writes it.
fn saved(path: &Path) -> PathBuf {
    let result = BriefResult {
        version: 1,
        summary: "qqsummary".into(),
        ..BriefResult::default()
    };
    std::fs::write(path, serde_json::to_vec(&result).unwrap()).unwrap();
    path.to_path_buf()
}

fn refusal(result: Result<BriefResult, String>) -> String {
    let error = result.expect_err("refused");
    error.split(':').next().unwrap().to_string()
}

#[test]
fn only_a_result_beside_the_results_or_a_stored_record_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let old = dir.path().join("old");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::create_dir_all(&old).unwrap();
    // The form the pipeline stores.
    let record = std::fs::canonicalize(transcript(&old, "talk.txt", "words")).unwrap();
    let records = vec![record.to_str().unwrap().to_string()];
    let read = |path: &Path| brief_result::read(path.to_str().unwrap(), out.to_str(), &records);

    assert!(read(&saved(&out.join("a.brief.json"))).is_ok());
    // The results folder was changed since: the summaries of the record stay.
    for name in [
        "talk.brief.json",
        "talk.fdd.brief.json",
        "talk (2).brief.json",
        "talk (3).fdd.brief.json",
    ] {
        assert!(read(&saved(&old.join(name))).is_ok(), "{name}");
    }
    for name in ["other.brief.json", "talk (x).brief.json", "talk2.brief.json"] {
        assert_eq!(refusal(read(&saved(&old.join(name)))), "brief-outside", "{name}");
    }
    let climbing = out.join("..").join("old").join("other.brief.json");
    assert_eq!(refusal(read(&climbing)), "brief-outside");
    assert_eq!(refusal(read(Path::new("a.brief.json"))), "brief-outside");
}

#[test]
fn a_link_another_kind_of_file_and_a_bad_file_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let read = |path: &Path| brief_result::read(path.to_str().unwrap(), out.to_str(), &[]);

    let secret = saved(&dir.path().join("secret.brief.json"));
    let door = out.join("door.brief.json");
    std::fs::hard_link(&secret, &door).unwrap();
    assert_eq!(refusal(read(&door)), "brief-outside");

    assert_eq!(refusal(read(&saved(&out.join("keys.json")))), "brief-outside");
    assert_eq!(refusal(read(&out.join("gone.brief.json"))), "brief-missing");
    let large = out.join("large.brief.json");
    std::fs::write(&large, vec![b' '; 5 * 1024 * 1024 + 1]).unwrap();
    assert_eq!(refusal(read(&large)), "brief-too-large");
    let broken = out.join("broken.brief.json");
    std::fs::write(&broken, "{\"summary\":").unwrap();
    assert_eq!(refusal(read(&broken)), "brief-not-readable");
    let foreign = out.join("foreign.brief.json");
    std::fs::write(&foreign, "{}").unwrap();
    assert_eq!(refusal(read(&foreign)), "brief-not-readable");
}

// ── Card 99: the window finds the summary of a record ───────────────────────

/// A result file of a kind, last written `age` seconds ago.
pub(crate) fn saved_as(path: &Path, kind: BriefDocMode, age: u64) {
    let result = BriefResult {
        version: 1,
        kind,
        ..BriefResult::default()
    };
    std::fs::write(path, serde_json::to_vec(&result).unwrap()).unwrap();
    let then = std::time::SystemTime::now() - std::time::Duration::from_secs(age);
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(then)
        .unwrap();
}

fn name_of(path: &str) -> String {
    Path::new(path).file_name().unwrap().to_str().unwrap().to_string()
}

#[test]
fn the_newest_summary_of_a_record_is_found_with_its_documents() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path();
    let record = transcript(out, "talk.txt", "words");
    let find = || brief_result::find(record.to_str().unwrap(), out.to_str(), &[]);
    assert!(find().is_none());

    saved_as(&out.join("talk.brief.json"), BriefDocMode::Brief, 60);
    std::fs::write(out.join("talk.brief.pdf"), "pdf").unwrap();
    std::fs::write(out.join("talk.brief.md"), "md").unwrap();
    let found = find().unwrap();
    assert_eq!(name_of(&found.data), "talk.brief.json");
    assert_eq!(name_of(found.pdf.as_deref().unwrap()), "talk.brief.pdf");
    assert_eq!(name_of(found.markdown.as_deref().unwrap()), "talk.brief.md");

    // A repeat takes the next free name; the later one is shown.
    saved_as(&out.join("talk (2).fdd.brief.json"), BriefDocMode::Fdd, 30);
    std::fs::write(out.join("talk (2).fdd.pdf"), "pdf").unwrap();
    let found = find().unwrap();
    assert_eq!(name_of(&found.data), "talk (2).fdd.brief.json");
    assert_eq!(name_of(found.pdf.as_deref().unwrap()), "talk (2).fdd.pdf");
    assert_eq!(found.markdown, None);
}

#[test]
fn the_summary_of_another_record_or_a_bad_file_is_not_taken() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path();
    let record = transcript(out, "talk.txt", "words");
    // `talk (2).txt` is a recording of its own, and so is its summary.
    transcript(out, "talk (2).txt", "other words");
    saved_as(&out.join("talk (2).brief.json"), BriefDocMode::Brief, 0);
    saved_as(&out.join("other.brief.json"), BriefDocMode::Brief, 0);
    std::fs::write(out.join("talk.brief.json"), "broken").unwrap();

    assert!(brief_result::find(record.to_str().unwrap(), out.to_str(), &[]).is_none());
}

#[test]
fn nothing_is_found_for_a_transcript_that_is_not_of_a_record() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let old = dir.path().join("old");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::create_dir_all(&old).unwrap();
    let record = std::fs::canonicalize(transcript(&old, "talk.txt", "words")).unwrap();
    saved_as(&old.join("talk.brief.json"), BriefDocMode::Brief, 0);
    let path = record.to_str().unwrap();

    assert!(brief_result::find(path, out.to_str(), &[]).is_none());
    // The results folder was changed since: the stored record still has it.
    let records = vec![path.to_string()];
    assert!(brief_result::find(path, out.to_str(), &records).is_some());
}

#[test]
fn the_timed_pair_of_the_transcript_comes_with_the_summary() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path();
    let record = transcript(out, "talk.txt", "hello there");
    saved_as(&out.join("talk.brief.json"), BriefDocMode::Brief, 0);
    let find = || brief_result::find(record.to_str().unwrap(), out.to_str(), &[]).unwrap();
    assert_eq!(find().timed, None);

    let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nhello there\n";
    std::fs::write(out.join("talk.vtt"), vtt).unwrap();
    assert_eq!(find().timed.as_deref(), Some(vtt));

    // Times of other words would point at the wrong places.
    std::fs::write(out.join("talk.vtt"), vtt.replace("hello there", "something else")).unwrap();
    assert_eq!(find().timed, None);
}

#[tokio::test]
async fn the_clipboard_command_gives_the_plain_text_under_the_same_rules() {
    let dir = tempfile::tempdir().unwrap();
    summarize(dir.path(), BriefDocMode::Brief).await;
    let path = dir.path().join("talk.brief.json");
    let path = path.to_str().unwrap();

    let text = brief_result::clipboard(path, dir.path().to_str(), &[]).unwrap();

    assert_eq!(text, brief_plain_text(&read_in(dir.path(), Path::new(path)).unwrap()));
    let refused = brief_result::clipboard(path, None, &[]).unwrap_err();
    assert!(refused.starts_with("brief-outside:"), "{refused}");
}

#[test]
fn the_tasks_alone_are_one_line_each_with_only_what_was_said() {
    let task = |description: &str, assignee: Option<&str>, deadline: Option<&str>| ResultTask {
        description: description.into(),
        assignee: assignee.map(Into::into),
        deadline: deadline.map(Into::into),
        time: Some("00:01:00".into()),
    };
    let result = BriefResult {
        title: "qqtitle".into(),
        tasks: vec![
            task("check\nthe installer", Some("Anna"), Some("Thursday")),
            task("write the notes", None, None),
            task("call", Some("Ben"), None),
        ],
        ..BriefResult::default()
    };

    assert_eq!(
        brief_result::brief_tasks_text(&result),
        "Anna — check the installer — Thursday\nwrite the notes\nBen — call"
    );
}

#[tokio::test]
async fn the_tasks_for_the_clipboard_are_read_under_the_same_rules() {
    let dir = tempfile::tempdir().unwrap();
    summarize(dir.path(), BriefDocMode::Brief).await;
    let path = dir.path().join("talk.brief.json");
    let path = path.to_str().unwrap();

    let text = brief_result::tasks_clipboard(path, dir.path().to_str(), &[]).unwrap();

    assert_eq!(text, "qqwho — qqnamedtask — qqdeadline\nqqorphantask");
    let refused = brief_result::tasks_clipboard(path, None, &[]).unwrap_err();
    assert!(refused.starts_with("brief-outside:"), "{refused}");
}

#[cfg(windows)]
#[test]
fn a_network_or_device_path_to_a_result_is_refused() {
    for path in [
        r"\\server\share\a.brief.json",
        r"\\?\UNC\server\share\a.brief.json",
        r"\\.\C:\a.brief.json",
    ] {
        let records = vec![path.to_string()];
        assert_eq!(
            refusal(brief_result::read(path, Some(r"C:\Out"), &records)),
            "brief-outside",
            "{path}"
        );
    }
}
