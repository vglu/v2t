//! Card 16: one contract for publishing a finished track, run for every source.
//!
//! The four sources (speech recognition, browser Whisper, subtitles, OCR) decide the
//! result name, resume, duplicates and writing through `OutputLaw` and the writers the
//! app calls. These tests run the same scenarios P1-P9 for each source through the real
//! entry points (`plan_transcript_track` + `write_planned_track`,
//! `prepare_browser_tracks` + `finish_browser_tracks`, `publish_subs_result`,
//! `vision::publish_ocr_text`). The differences between sources are data
//! (`Source::contract`), not code.
//!
//! They fix the CURRENT behaviour. P5-P7 describe what a changed model, language or
//! WebVTT setting does to a finished result (ADR 0009); if the owner changes that
//! behaviour, exactly these tests change. Nothing starts ffmpeg, whisper, yt-dlp or the
//! network; files live in a fresh temp folder with a temp owner registry.

use super::output_law_tests::{quiet, read, recorder, snapshot, subs_probe, timed, Env, DATE};
use super::*;
use std::sync::atomic::{AtomicU32, Ordering};

const LABEL: &str = "Talk";
/// A source that is not one of the four under test.
const FOREIGN: &str = "https://example.com/foreign";
const TEMPLATE_TXT: &str = "Talk_2026-11-26.txt";
const TEMPLATE_VTT: &str = "Talk_2026-11-26.vtt";
const SECOND_TXT: &str = "Talk_2026-11-26 (2).txt";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Asr,
    Browser,
    Subtitles,
    Ocr,
}

const SOURCES: [Source; 4] = [Source::Asr, Source::Browser, Source::Subtitles, Source::Ocr];

/// What one source does; the differences between sources are data, not code.
struct Contract {
    /// An old complete file without an owner record counts as done.
    unknown_old_file_is_done: bool,
    /// A rerun of the same source after its own result writes nothing.
    rerun_is_done: bool,
    /// The same after the speech language changed.
    other_language_is_done: bool,
    /// The job writes the `.vtt` sibling.
    writes_vtt: bool,
}

impl Source {
    fn contract(self) -> Contract {
        match self {
            Source::Asr | Source::Browser => Contract {
                unknown_old_file_is_done: true,
                rerun_is_done: true,
                other_language_is_done: false,
                writes_vtt: true,
            },
            Source::Subtitles => Contract {
                unknown_old_file_is_done: false,
                rerun_is_done: true,
                other_language_is_done: true,
                writes_vtt: true,
            },
            Source::Ocr => Contract {
                unknown_old_file_is_done: false,
                rerun_is_done: false,
                other_language_is_done: false,
                writes_vtt: false,
            },
        }
    }

    fn link(self, env: &Env) -> String {
        match self {
            Source::Asr => "https://example.com/talk-asr".to_string(),
            Source::Browser => "https://example.com/talk-browser".to_string(),
            Source::Subtitles => "https://www.youtube.com/watch?v=mine".to_string(),
            Source::Ocr => env.local_source("scan.png"),
        }
    }
}

struct Outcome {
    /// Canonical path of the transcript the job reports.
    txt: PathBuf,
    skipped: bool,
    /// Every event the job sent to the window, one string.
    journal: String,
}

fn canon(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap().to_string_lossy().into_owned()
}

fn next_job_id(prefix: &str) -> String {
    static SEQ: AtomicU32 = AtomicU32::new(0);
    format!("contract-{prefix}-{}", SEQ.fetch_add(1, Ordering::Relaxed))
}

/// Settings of every scenario: one template, no `.srt`, no `.info.json`.
fn settings(env: &Env, export_webvtt: bool) -> AppSettings {
    let mut s = env.settings("{title}_{date}.{ext}");
    s.export_webvtt = export_webvtt;
    s.keep_media_info = false;
    s.keep_srt = false;
    s
}

/// One whole job of `source` through its real entry point.
fn publish(
    env: &Env,
    law: &OutputLaw,
    settings: &AppSettings,
    source: Source,
    link: &str,
    lang: &str,
    text: &str,
) -> Outcome {
    let (rec, sink) = recorder();
    let (txt, skipped) = match source {
        Source::Asr => {
            let job_id = next_job_id("asr");
            let plan = plan_transcript_track(
                law,
                &sink,
                &job_id,
                settings,
                &env.out,
                LABEL,
                DATE,
                1,
                1,
                1,
                link,
                settings.keep_media_info,
            )
            .unwrap();
            let txt = plan.names.txt.clone();
            let skipped = plan.skip;
            if !skipped {
                write_planned_track(
                    &sink,
                    &job_id,
                    1,
                    plan,
                    &timed(text),
                    settings.export_webvtt,
                    None,
                )
                .unwrap();
            }
            (txt, skipped)
        }
        Source::Browser => {
            let job_id = next_job_id("browser");
            let cancel = CancellationToken::new();
            let tracks = prepare_browser_tracks(
                law,
                &sink,
                &job_id,
                settings,
                &env.out,
                LABEL,
                DATE,
                1,
                link,
                &["b.wav".to_string()],
                &cancel,
            )
            .unwrap();
            let txt = PathBuf::from(&tracks[0].transcript_path);
            let skipped = tracks[0].skip_transcribe;
            if skipped {
                output_names::release_job_claims(&job_id);
            } else {
                let work = env.root.join("v2t-work-browser");
                fs::create_dir_all(&work).unwrap();
                finish_browser_tracks(
                    &sink,
                    &cancel,
                    &job_id,
                    &tracks,
                    &[timed(text)],
                    &work.to_string_lossy(),
                    true,
                    &env.out,
                    settings.export_webvtt,
                )
                .unwrap();
            }
            (txt, skipped)
        }
        Source::Subtitles => {
            let work = env.root.join("subs-work");
            fs::create_dir_all(&work).unwrap();
            let srt = work.join("x.srt");
            fs::write(&srt, format!("1\n00:00:00,000 --> 00:00:01,000\n{text}\n")).unwrap();
            let outcome = publish_subs_result(
                law,
                &sink,
                &next_job_id("subs"),
                1,
                link,
                LABEL,
                DATE,
                settings,
                &env.out,
                &timed(text),
                &srt,
                lang,
                &subs_probe(LABEL),
            )
            .unwrap()
            .0;
            let ProcessQueueItemOutcome::Done {
                transcript_path, ..
            } = outcome
            else {
                panic!("unexpected {outcome:?}");
            };
            let skipped = rec.0.lock().unwrap().join("\n").contains("already done");
            (PathBuf::from(transcript_path), skipped)
        }
        Source::Ocr => {
            let outcome = crate::vision::publish_ocr_text(
                law,
                &sink,
                &next_job_id("ocr"),
                1,
                link,
                LABEL,
                settings,
                &env.out,
                DATE,
                text,
            )
            .unwrap();
            let ProcessQueueItemOutcome::Done {
                transcript_path, ..
            } = outcome
            else {
                panic!("unexpected {outcome:?}");
            };
            (PathBuf::from(transcript_path), false)
        }
    };
    let journal = rec.0.lock().unwrap().join("\n");
    Outcome {
        txt: canon(&txt),
        skipped,
        journal,
    }
}

/// A job of `source` that planned its name and failed before writing anything.
fn plan_and_fail(env: &Env, settings: &AppSettings, source: Source, link: &str) {
    let law = env.window();
    match source {
        Source::Asr => drop(
            plan_transcript_track(
                &law,
                &quiet(),
                &next_job_id("asr-fail"),
                settings,
                &env.out,
                LABEL,
                DATE,
                1,
                1,
                1,
                link,
                false,
            )
            .unwrap(),
        ),
        Source::Browser => {
            let job_id = next_job_id("browser-fail");
            prepare_browser_tracks(
                &law,
                &quiet(),
                &job_id,
                settings,
                &env.out,
                LABEL,
                DATE,
                1,
                link,
                &["b.wav".to_string()],
                &CancellationToken::new(),
            )
            .unwrap();
            // The job ended without the browser writing: whatever it holds is released.
            output_names::release_job_claims(&job_id);
        }
        Source::Subtitles => {
            // The planning step of `publish_subs_result`, with its own request builder.
            let (filename, srt_filename) = subs_file_names(settings, LABEL, DATE, 1, link);
            drop(
                law.plan_transcript(&subs_request(
                    settings,
                    &env.out,
                    link,
                    &filename,
                    srt_filename.as_deref(),
                ))
                .unwrap(),
            );
        }
        Source::Ocr => unreachable!("OCR plans and writes inside one function (see the report)"),
    }
}

/// Every file of `before` is still there with the same text.
fn assert_unchanged(env: &Env, before: &[(String, String)]) {
    for (name, text) in before {
        assert_eq!(&read(&env.out_file(name)), text, "{name} changed");
    }
}

fn vtt_of(txt: &Path) -> PathBuf {
    txt.with_extension("vtt")
}

// ── P1: a file of another source is never written over ──────────────────────

#[test]
fn p1_a_file_of_another_source_is_not_overwritten() {
    for source in SOURCES {
        let env = Env::new("p1");
        let s = settings(&env, true);
        publish(&env, &env.window(), &s, Source::Asr, FOREIGN, "en", "foreign words");
        let before = snapshot(&env);
        assert_eq!(
            before.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            [TEMPLATE_TXT, TEMPLATE_VTT],
        );

        let out = publish(&env, &env.window(), &s, source, &source.link(&env), "en", "my words");

        assert!(!out.skipped, "{source:?}: reported as done with a foreign file");
        assert_unchanged(&env, &before);
        assert_eq!(name_of(&out.txt), SECOND_TXT, "{source:?}");
        assert!(read(&out.txt).contains("my words"), "{source:?}");
    }
}

// ── P2: a complete old file without an owner record ─────────────────────────

#[test]
fn p2_a_complete_old_file_without_owner_follows_the_contract() {
    for source in SOURCES {
        let env = Env::new("p2");
        let s = settings(&env, true);
        let old = env.out_file(TEMPLATE_TXT);
        crate::timed_transcript::write_transcript_pair(&old, &timed("old text"), true).unwrap();
        let before = snapshot(&env);

        let out = publish(&env, &env.window(), &s, source, &source.link(&env), "en", "new text");

        assert_unchanged(&env, &before);
        if source.contract().unknown_old_file_is_done {
            assert!(out.skipped, "{source:?}: an old complete result was made again");
            assert_eq!(out.txt, canon(&old), "{source:?}");
        } else {
            assert!(!out.skipped, "{source:?}: a file of unknown origin counted as done");
            assert_eq!(name_of(&out.txt), SECOND_TXT, "{source:?}");
            assert!(read(&out.txt).contains("new text"), "{source:?}");
        }
    }
}

// ── P3: a rerun of the same source keeps a hand-edited result ───────────────

#[test]
fn p3_a_rerun_of_the_same_source_follows_the_contract() {
    for source in SOURCES {
        let env = Env::new("p3");
        let s = settings(&env, true);
        let link = source.link(&env);
        let first = publish(&env, &env.window(), &s, source, &link, "en", "first text");
        assert!(!first.skipped, "{source:?}");
        fs::write(&first.txt, "edited by hand").unwrap();
        let before = snapshot(&env);
        // Only the files and the owner registry are left.
        env.restart();

        let second = publish(&env, &env.window(), &s, source, &link, "en", "second text");

        assert_eq!(second.txt, first.txt, "{source:?}: another name");
        if source.contract().rerun_is_done {
            assert!(second.skipped, "{source:?}: a finished result was made again");
            assert_unchanged(&env, &before);
            assert_eq!(read(&second.txt), "edited by hand", "{source:?}");
        } else {
            assert!(!second.skipped, "{source:?}");
            assert_eq!(read(&second.txt), "second text", "{source:?}");
        }
    }
}

// ── P4: WebVTT on: stamps in the .txt and the .vtt next to it ───────────────

#[test]
fn p4_webvtt_on_keeps_the_stamps_in_the_txt() {
    for source in SOURCES {
        let env = Env::new("p4");
        let s = settings(&env, true);

        let out = publish(&env, &env.window(), &s, source, &source.link(&env), "en", "hello");

        if source.contract().writes_vtt {
            assert_eq!(read(&out.txt), "[00:00:00] hello", "{source:?}");
            let vtt = read(&vtt_of(&out.txt));
            assert!(vtt.contains("-->") && vtt.contains("hello"), "{source:?}: {vtt}");
        } else {
            assert_eq!(read(&out.txt), "hello", "{source:?}");
            assert!(!vtt_of(&out.txt).exists(), "{source:?}: wrote a .vtt");
        }
    }
}

#[test]
fn p4_a_vtt_of_another_source_survives_every_source() {
    for source in SOURCES {
        let env = Env::new("p4-foreign-vtt");
        let s = settings(&env, false);
        let theirs = env.out_file(TEMPLATE_VTT);
        fs::write(&theirs, "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\ntheirs\n").unwrap();
        let before = snapshot(&env);

        let out = publish(&env, &env.window(), &s, source, &source.link(&env), "en", "mine");

        assert!(!out.skipped, "{source:?}");
        assert_unchanged(&env, &before);
        assert_eq!(name_of(&out.txt), SECOND_TXT, "{source:?}");
        assert_eq!(read(&out.txt), "mine", "{source:?}");
    }
}

// ── P5: a changed model does not bring a new text silently; a language does ─

#[test]
fn p5_a_changed_model_reuses_the_finished_result() {
    for source in SOURCES {
        let env = Env::new("p5");
        let mut s = settings(&env, true);
        s.whisper_model = "small".to_string();
        s.language = None;
        let link = source.link(&env);
        let first = publish(&env, &env.window(), &s, source, &link, "en", "first text");
        let before = snapshot(&env);
        env.restart();
        s.whisper_model = "large-v3".to_string();

        let second = publish(&env, &env.window(), &s, source, &link, "en", "text of the new model");

        assert_eq!(second.txt, first.txt, "{source:?}");
        if source.contract().rerun_is_done {
            assert!(second.skipped, "{source:?}");
            assert_unchanged(&env, &before);
            assert_eq!(env.out_names().len(), before.len(), "{source:?}: a new file");
            assert!(second.journal.contains("already done"), "{source:?}: {}", second.journal);
            if matches!(source, Source::Asr | Source::Browser) {
                assert!(
                    second.journal.contains("using existing transcript (resume)"),
                    "{source:?}: {}",
                    second.journal
                );
            }
            // The journal says nothing about the different settings.
            assert!(!second.journal.contains("large-v3"), "{source:?}: {}", second.journal);
        } else {
            // OCR has no finished result to reuse: the same name is written again.
            assert!(!second.skipped, "{source:?}");
            assert_eq!(read(&second.txt), "text of the new model", "{source:?}");
        }
    }
}

#[test]
fn p5_another_speech_language_makes_a_new_recognition() {
    for source in SOURCES {
        let env = Env::new("p5-language");
        let mut s = settings(&env, true);
        let link = source.link(&env);
        let first = publish(&env, &env.window(), &s, source, &link, "en", "first text");
        env.restart();
        s.language = Some("ru".to_string());

        let second = publish(&env, &env.window(), &s, source, &link, "ru", "new text");

        match source {
            Source::Ocr => assert_eq!(second.txt, first.txt, "{source:?}"),
            _ if source.contract().other_language_is_done => {
                assert!(second.skipped, "{source:?}");
                assert_eq!(second.txt, first.txt, "{source:?}");
            }
            _ => {
                assert!(!second.skipped, "{source:?}");
                assert_eq!(name_of(&second.txt), SECOND_TXT, "{source:?}");
                assert_eq!(read(&first.txt), "[00:00:00] first text", "{source:?}");
            }
        }
    }
}

// ── P6: WebVTT on, then off: the finished result with its stamps is kept ────

#[test]
fn p6_webvtt_turned_off_reuses_the_stamped_result() {
    for source in SOURCES {
        let env = Env::new("p6");
        let link = source.link(&env);
        let first = publish(&env, &env.window(), &settings(&env, true), source, &link, "en", "first text");
        let before = snapshot(&env);
        env.restart();

        let second = publish(&env, &env.window(), &settings(&env, false), source, &link, "en", "second text");

        assert_eq!(second.txt, first.txt, "{source:?}");
        if source.contract().rerun_is_done {
            assert!(second.skipped, "{source:?}");
            assert_unchanged(&env, &before);
            assert_eq!(env.out_names().len(), before.len(), "{source:?}");
            assert_eq!(read(&second.txt), "[00:00:00] first text", "{source:?}");
            assert!(vtt_of(&second.txt).is_file(), "{source:?}: the .vtt was removed");
        } else {
            assert!(!second.skipped, "{source:?}");
            assert_eq!(read(&second.txt), "second text", "{source:?}");
        }
    }
}

// ── P7: WebVTT off, then on: an own result without .vtt is made again ───────

#[test]
fn p7_webvtt_turned_on_makes_an_own_result_without_vtt_again() {
    for source in SOURCES {
        let env = Env::new("p7");
        let link = source.link(&env);
        let first = publish(&env, &env.window(), &settings(&env, false), source, &link, "en", "first text");
        fs::write(&first.txt, "edited by hand").unwrap();
        env.restart();

        let second = publish(&env, &env.window(), &settings(&env, true), source, &link, "en", "second text");

        // The same name, not "(2)": the old text, edits included, is replaced.
        assert_eq!(second.txt, first.txt, "{source:?}");
        assert!(!second.skipped, "{source:?}");
        if source.contract().writes_vtt {
            assert_eq!(read(&second.txt), "[00:00:00] second text", "{source:?}");
            assert!(vtt_of(&second.txt).is_file(), "{source:?}: no .vtt");
        } else {
            assert_eq!(read(&second.txt), "second text", "{source:?}");
            assert!(!vtt_of(&second.txt).exists(), "{source:?}");
        }
        assert_eq!(env.out_names().len(), if source.contract().writes_vtt { 2 } else { 1 }, "{source:?}");
    }
}

// ── P7 in the window (ADR 0010, card 160): a hand-changed .txt is kept ──────
//
// The window's law has the record store (`recording`); a REST law has none, so the
// contract test above stays as it is for REST.

/// A window law whose records are kept in `data`.
fn window_with_records(env: &Env, data: &Path) -> (OutputLaw, std::sync::Arc<crate::record_store::Records>) {
    let records = std::sync::Arc::new(crate::record_store::Records::open(data, data));
    (env.window().recording(Some(records.clone())), records)
}

/// The record the app makes of a published `.txt`, noting the hash of the file as it is now.
fn record_of(records: &crate::record_store::Records, txt: &Path) {
    use crate::record_store::{MadeBy, NewRecord, SourceKindOfRecord, VoicesFrom};
    use crate::transcript_cleanup::{RecordCue, RecordCues};
    let record = NewRecord {
        queue_item_id: "row".to_string(),
        track: 1,
        title: "Talk".to_string(),
        source_kind: SourceKindOfRecord::Local,
        source: "C:\\media\\talk.wav".to_string(),
        media_path: None,
        kept_video: None,
        txt: txt.to_path_buf(),
        language: Some("en".to_string()),
        made_by: MadeBy::Local,
        voices_from: VoicesFrom::Source,
        duration_ms: Some(1_000),
        engine: None,
        model: None,
        provenance_json: None,
        cues: RecordCues {
            cues: vec![RecordCue::Speech {
                start_ms: 0,
                end_ms: 1_000,
                text: "first text".to_string(),
                speaker: None,
            }],
        },
        words: Vec::new(),
        collapsed: Vec::new(),
        sound: None,
    };
    records.store().unwrap().create_from_job(record).unwrap();
}

const CHANGED_LINE: &str =
    "The text file was changed outside the app, so the new result has a new name.";

#[test]
fn p7_window_a_text_changed_outside_the_app_is_never_written_over() {
    for source in SOURCES {
        let env = Env::new("p7-window-changed");
        let data = tempfile::tempdir().unwrap();
        let (law, records) = window_with_records(&env, data.path());
        let link = source.link(&env);
        let first = publish(&env, &law, &settings(&env, false), source, &link, "en", "first text");
        record_of(&records, &first.txt);
        fs::write(&first.txt, "edited by hand").unwrap();
        env.restart();
        let (law, _) = window_with_records(&env, data.path());

        let second = publish(&env, &law, &settings(&env, true), source, &link, "en", "second text");

        assert!(!second.skipped, "{source:?}");
        // The earlier file is as the person left it, byte for byte.
        assert_eq!(fs::read(&first.txt).unwrap(), b"edited by hand", "{source:?}");
        assert_eq!(name_of(&second.txt), SECOND_TXT, "{source:?}");
        assert!(read(&second.txt).contains("second text"), "{source:?}");
        assert!(second.journal.contains(CHANGED_LINE), "{source:?}: {}", second.journal);
        assert!(!vtt_of(&first.txt).exists(), "{source:?}: a .vtt next to the kept file");
    }
}

#[test]
fn p7_window_an_unchanged_text_is_made_again_under_the_same_name() {
    for source in SOURCES {
        let env = Env::new("p7-window-unchanged");
        let data = tempfile::tempdir().unwrap();
        let (law, records) = window_with_records(&env, data.path());
        let link = source.link(&env);
        let first = publish(&env, &law, &settings(&env, false), source, &link, "en", "first text");
        record_of(&records, &first.txt);
        env.restart();
        let (law, _) = window_with_records(&env, data.path());

        let second = publish(&env, &law, &settings(&env, true), source, &link, "en", "second text");

        assert_eq!(second.txt, first.txt, "{source:?}");
        assert!(!second.skipped, "{source:?}");
        assert!(!second.journal.contains(CHANGED_LINE), "{source:?}: {}", second.journal);
        assert_eq!(env.out_names().len(), if source.contract().writes_vtt { 2 } else { 1 }, "{source:?}");
    }
}

#[test]
fn p7_window_a_text_without_a_record_follows_the_old_rule() {
    // Subtitles save their own record inside `publish_subs_result`, so there is no
    // "without a record" for them here.
    for source in SOURCES.into_iter().filter(|s| *s != Source::Subtitles) {
        let env = Env::new("p7-window-no-record");
        let data = tempfile::tempdir().unwrap();
        let (law, _) = window_with_records(&env, data.path());
        let link = source.link(&env);
        let first = publish(&env, &law, &settings(&env, false), source, &link, "en", "first text");
        fs::write(&first.txt, "edited by hand").unwrap();
        env.restart();
        let (law, _) = window_with_records(&env, data.path());

        let second = publish(&env, &law, &settings(&env, true), source, &link, "en", "second text");

        assert_eq!(second.txt, first.txt, "{source:?}");
        assert!(!second.journal.contains(CHANGED_LINE), "{source:?}");
    }
}

// ── P8: "make again" takes a new name and leaves the old files ──────────────

#[test]
fn p8_make_again_takes_a_new_name_and_keeps_the_old_files() {
    for source in SOURCES {
        let env = Env::new("p8");
        let s = settings(&env, true);
        let link = source.link(&env);
        let first = publish(&env, &env.window(), &s, source, &link, "en", "first text");
        let before = snapshot(&env);
        assert_eq!(name_of(&first.txt), TEMPLATE_TXT, "{source:?}");

        let again = publish(&env, &env.window().redoing(true), &s, source, &link, "en", "second text");

        assert!(!again.skipped, "{source:?}");
        assert_eq!(name_of(&again.txt), SECOND_TXT, "{source:?}");
        assert_unchanged(&env, &before);
        assert!(read(&again.txt).contains("second text"), "{source:?}");
    }
}

// ── P9: a job that fails before writing frees its name ──────────────────────

#[test]
fn p9_a_failed_job_frees_its_name_and_records_no_owner() {
    // OCR is not here: it plans and writes inside one function, so a failure between
    // the two cannot be made without changing the code.
    for source in [Source::Asr, Source::Browser, Source::Subtitles] {
        let env = Env::new("p9");
        let s = settings(&env, true);

        plan_and_fail(&env, &s, source, &source.link(&env));

        assert!(env.out_names().is_empty(), "{source:?}: wrote something");
        assert!(
            !env.registry_text().to_lowercase().contains("talk_2026-11-26"),
            "{source:?}: an owner was recorded: {}",
            env.registry_text()
        );
        let other = publish(&env, &env.window(), &s, Source::Asr, FOREIGN, "en", "other");
        assert!(!other.skipped, "{source:?}");
        assert_eq!(name_of(&other.txt), TEMPLATE_TXT, "{source:?}: the name stayed reserved");
    }
}
