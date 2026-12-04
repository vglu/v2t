//! Card 49: work-item ids, retries, the reason of a refusal, error excerpts,
//! the frame filter, PDF line breaks and Markdown. The model service is a local
//! stand-in.

use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::brief_ado::{harvest_ado_ids, merge_work_items_into_doc};
use crate::brief_provider::{
    BriefDoc, BriefGlossaryEntry, BriefItem, BriefProvider, GeminiProvider,
};
use crate::settings::BriefDocMode;
use crate::test_http::{MockServer, Reply};

const KEY: &str = "ZQXFAKE-GEMINI-KEY-MARKER-49";

// ── Work-item ids ───────────────────────────────────────────────────────────

#[test]
fn a_date_a_colour_or_an_amount_is_not_a_work_item() {
    for text in [
        "ADO work item was opened on 20260115.",
        "The bug appeared 19991231 for the first time.",
        "Background color #123456 for the header.",
        "Цвет фона #202020, как на макете.",
        "color: #12345678;",
        "The requirement covers 1500000.50 dollars.",
        "The requirement mentions $1500000 per year.",
        "A user story about 1,500000 rows",
        "avocado 1234567",
    ] {
        assert_eq!(harvest_ado_ids(text), Vec::<String>::new(), "{text}");
    }
    for (text, id) in [
        ("ADO 1129017.", "1129017"),
        ("see #1125575, then colour of the button", "1125575"),
        ("work item #112957", "112957"),
        ("Requirement 1129517, impact analysis", "1129517"),
        ("баг в (ADO: 1129018)", "1129018"),
    ] {
        assert_eq!(harvest_ado_ids(text), [id], "{text}");
    }
}

#[test]
fn an_id_inside_a_longer_one_keeps_its_glossary_line() {
    let mut doc = BriefDoc {
        glossary: vec![BriefGlossaryEntry {
            term: "ADO #11290170".into(),
            meaning: "another item".into(),
            source: "llm".into(),
            type_format: String::new(),
        }],
        ..BriefDoc::default()
    };
    merge_work_items_into_doc(&mut doc, &["1129017".into()], "transcript");
    let terms: Vec<&str> = doc.glossary.iter().map(|g| g.term.as_str()).collect();
    assert_eq!(terms, ["ADO #11290170", "ADO #1129017"]);

    // An entry that names the id is not repeated.
    merge_work_items_into_doc(&mut doc, &["11290170".into()], "transcript");
    assert_eq!(doc.glossary.len(), 2);
}

#[test]
fn ado_counts_only_as_a_whole_word() {
    use crate::brief_gate::looks_like_product_ui;
    for text in ["a drop shadow", "avocado toast", "the tornado"] {
        assert!(!looks_like_product_ui(text), "{text}");
    }
    for text in ["ADO board", "board in ADO", "ado: item", "open (ADO)"] {
        assert!(looks_like_product_ui(text), "{text}");
    }
}

// ── PDF and Markdown ────────────────────────────────────────────────────────

#[test]
fn pdf_lines_are_measured_in_characters() {
    // Ten characters, nineteen bytes.
    assert_eq!(crate::brief_pdf::wrap_text("привет мир", 10), ["привет мир"]);
    assert_eq!(
        crate::brief_pdf::wrap_text("привет мир снова", 10),
        ["привет мир", "снова"]
    );
}

#[test]
fn text_of_the_model_cannot_change_the_markdown_structure() {
    let doc = BriefDoc {
        title: "Plan\n## not a section".into(),
        summary: "# not a heading\n- not a list\n1. not numbered\n> not a quote".into(),
        decisions: vec![BriefItem {
            text: "use <img src=x> and [a link](http://example.invalid) *now*\n## next".into(),
            timestamp: String::new(),
        }],
        ..BriefDoc::default()
    };
    let doc = crate::brief_result::BriefResult::from_doc(&doc, Default::default(), false);
    let dir = tempfile::tempdir().unwrap();
    let path = crate::brief_md::stage_design_markdown(&doc, &[], dir.path(), "m")
        .unwrap()
        .commit()
        .unwrap();
    let md = std::fs::read_to_string(path).unwrap();

    let headings: Vec<&str> = md.lines().filter(|l| l.starts_with('#')).collect();
    // The title and the sections of a Brief, none of the model's own.
    assert_eq!(headings.len(), 11, "{md}");
    for line in ["- not a list", "1. not numbered", "> not a quote"] {
        assert!(!md.lines().any(|l| l == line), "{md}");
    }
    assert!(!md.contains("<img"), "{md}");
    assert!(!md.contains("[a link]("), "{md}");
    // The words stay.
    for words in ["not a heading", "not a list", "img src=x", "a link", "now"] {
        assert!(md.contains(words), "{words}: {md}");
    }
}

// ── The service ─────────────────────────────────────────────────────────────

fn provider(server: &MockServer) -> GeminiProvider {
    GeminiProvider::new(KEY.into(), "model".into(), BriefDocMode::Brief)
        .with_base_url(&server.url)
}

fn answer(text: &str) -> Reply {
    Reply::ok(serde_json::json!({
        "candidates": [{"finishReason": "STOP", "content": {"parts": [{"text": text}]}}]
    }))
}

const DOC: &str = r#"{"title":"t","summary":"done"}"#;

async fn generate(provider: &GeminiProvider) -> Result<BriefDoc, String> {
    provider
        .generate_doc("transcript", &[], "rec.mp4", &CancellationToken::new())
        .await
}

#[tokio::test]
async fn a_temporary_failure_is_tried_again() {
    for status in [429, 500, 502, 503, 504] {
        let server = MockServer::start(move |_, n| {
            if n < 2 {
                Reply::status(status, "{}")
            } else {
                answer(DOC)
            }
        });
        let doc = generate(&provider(&server)).await.unwrap();
        assert_eq!(doc.summary, "done", "{status}");
        assert_eq!(server.requests().len(), 3, "{status}");
    }
}

#[tokio::test]
async fn the_attempts_are_limited_and_a_lasting_error_is_not_retried() {
    let server = MockServer::always(Reply::status(503, "busy"));
    let error = generate(&provider(&server)).await.unwrap_err();
    assert!(error.contains("503"), "{error}");
    assert_eq!(server.requests().len(), 3);

    for status in [400, 401, 403, 404] {
        let server = MockServer::always(Reply::status(status, "no"));
        generate(&provider(&server)).await.unwrap_err();
        assert_eq!(server.requests().len(), 1, "{status}");
    }
}

#[tokio::test]
async fn stop_interrupts_the_wait_between_attempts() {
    let server = MockServer::always(Reply::status(429, "{}"));
    let provider = provider(&server).with_retry_delay(Duration::from_secs(60));
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        stop.cancel();
    });
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        provider.generate_doc("transcript", &[], "rec.mp4", &cancel),
    )
    .await
    .expect("the wait went on after Stop");
    assert_eq!(result.unwrap_err(), crate::pipeline::JOB_CANCELLED_MSG);
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn the_reason_of_a_refusal_is_named() {
    for (body, reason) in [
        (r#"{"promptFeedback":{"blockReason":"SAFETY"}}"#, "SAFETY"),
        (r#"{"candidates":[{"finishReason":"RECITATION"}]}"#, "RECITATION"),
        (
            r#"{"candidates":[{"finishReason":"MAX_TOKENS","content":{"parts":[{"text":"{\"summary\":\"cu"}]}}]}"#,
            "MAX_TOKENS",
        ),
    ] {
        let server = MockServer::always(Reply::ok(body));
        let error = generate(&provider(&server)).await.unwrap_err();
        assert!(error.contains(reason), "{error}");
    }
}

#[tokio::test]
async fn a_raw_answer_in_an_error_is_cut_and_without_the_key() {
    let raw = format!("{KEY} {}TAIL", "x".repeat(2000));
    let server = MockServer::always(answer(&raw));
    let provider = provider(&server);
    let cancel = CancellationToken::new();
    for error in [
        provider
            .detect_moments("transcript", 1, 2, &cancel)
            .await
            .unwrap_err(),
        generate(&provider).await.unwrap_err(),
    ] {
        assert!(!error.contains("ZQXFA"), "{error}");
        assert!(!error.contains("TAIL"), "{error}");
        assert!(error.len() < 900, "{}", error.len());
        assert!(error.contains("xxxx"), "{error}");
    }
}
