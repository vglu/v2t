//! Card 52: a job that will not do what was asked says so, with the reason code
//! of card 78. The stages run are the ones of the application; nothing external
//! is started.

use super::*;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Recorded(Mutex<Vec<(String, String)>>);

impl crate::progress::ProgressSink for Recorded {
    fn emit(&self, event: JobEvent) {
        if let JobEvent::SettingNotApplied(e) = event {
            let code = serde_json::to_value(e.reason.reason_code).unwrap();
            self.0
                .lock()
                .unwrap()
                .push((e.reason.field.to_string(), code.as_str().unwrap().to_string()));
        }
    }
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

async fn browser_job(settings: AppSettings) -> Vec<(String, String)> {
    let work = tempfile::Builder::new()
        .prefix("v2t-work-")
        .tempdir()
        .unwrap();
    let wav = work.path().join("audio.wav");
    fs::write(&wav, b"audio").unwrap();
    let prep = pipeline::PrepareAudioResult {
        wav_paths: vec![wav.to_string_lossy().into_owned()],
        summary: String::new(),
        source_media_files: vec![],
        source_media_files_are_audio: false,
        source_media_files_may_be_audio_only: false,
        audio_shortfalls: vec![],
        kept_video: None,
    };
    let recorded = Arc::new(Recorded::default());
    let sink: SinkHandle = recorded.clone();
    finish_acquire(
        &prep,
        work.path(),
        &settings,
        "2026-12-03",
        "label",
        &CancellationToken::new(),
        &sink,
        "job",
        async {},
        async { None },
        async { Ok(vec![]) },
        async { None },
    )
    .await
    .unwrap();
    let got = recorded.0.lock().unwrap().clone();
    got
}

#[tokio::test]
async fn in_app_recognition_says_that_brief_and_info_are_not_written() {
    let asked = AppSettings {
        transcription_mode: TranscriptionMode::BrowserWhisper,
        generate_brief: true,
        keep_media_info: true,
        ..AppSettings::default()
    };
    assert_eq!(
        browser_job(asked.clone()).await,
        pairs(&[
            ("generateBrief", "browserWhisper"),
            ("keepMediaInfo", "browserWhisper"),
        ])
    );
    let nothing_asked = AppSettings {
        generate_brief: false,
        keep_media_info: false,
        ..asked
    };
    assert_eq!(browser_job(nothing_asked).await, pairs(&[]));
}

#[tokio::test]
async fn text_extraction_says_that_brief_and_info_are_not_written() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("page.docx");
    let mut zip = zip::ZipWriter::new(fs::File::create(&source).unwrap());
    zip.start_file("word/document.xml", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(
        br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>text</w:t></w:r></w:p></w:body></w:document>"#,
    )
    .unwrap();
    zip.finish().unwrap();
    let settings = AppSettings {
        output_dir: Some(dir.path().join("out").to_string_lossy().into_owned()),
        generate_brief: true,
        keep_media_info: true,
        ..AppSettings::default()
    };
    fs::create_dir_all(dir.path().join("out")).unwrap();
    let recorded = Arc::new(Recorded::default());
    let sink: SinkHandle = recorded.clone();
    let law = OutputLaw::with_reservations(
        Some(dir.path().join("names.json")),
        Default::default(),
    );
    let outcome = crate::vision::run_vision_job(
        &sink,
        "job",
        1,
        &source.to_string_lossy(),
        "page",
        &settings,
        &CancellationToken::new(),
        &law,
    )
    .await
    .unwrap();

    assert!(matches!(outcome, ProcessQueueItemOutcome::Done { .. }));
    assert_eq!(
        recorded.0.lock().unwrap().clone(),
        pairs(&[
            ("generateBrief", "visionInput"),
            ("keepMediaInfo", "visionInput"),
        ])
    );
}
