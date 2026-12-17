//! Card 86: nothing of the user leaves from the window without consent for the
//! pair "kind of send + host". The service is a stand-in on 127.0.0.1; the gate
//! is made strict, so that this address counts as an outside one.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use crate::brief_openai::OpenAiProvider;
use crate::brief_pipeline::run_brief_from_file;
use crate::brief_provider::{BriefFrame, BriefProvider};
use crate::progress::{JobEvent, ProgressSink, SinkHandle};
use crate::send_consent::{
    admit_acquire, admit_transcribe, outgoing_images, outgoing_recognition, outgoing_summary,
    pending, planned, ConsentStore, Gate, Part, SendKind, CONSENT_REQUIRED,
};
use crate::settings::{
    AppSettings, BriefDocMode, BriefProviderKind, SecretSlot, SecretStore, TranscriptionMode,
    VisionMode,
};
use crate::test_http::{MockServer, Reply};

struct NoSecrets;

impl SecretStore for NoSecrets {
    fn get(&self, _: SecretSlot) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn set(&self, _: SecretSlot, _: &str) -> Result<(), String> {
        Ok(())
    }
}

struct Silent;

impl ProgressSink for Silent {
    fn emit(&self, _: JobEvent) {}
}

fn service() -> MockServer {
    MockServer::always(Reply::ok(serde_json::json!({
        "choices": [{"finish_reason": "stop", "message": {"role": "assistant",
            "content": r#"{"title":"Call","summary":"done"}"#}}]
    })))
}

fn settings_for(url: &str) -> AppSettings {
    AppSettings {
        brief_provider: BriefProviderKind::OpenAiCompatible,
        brief_base_url: url.to_string(),
        brief_openai_model: "small-model".to_string(),
        ..AppSettings::default()
    }
}

fn store(dir: &Path) -> ConsentStore {
    ConsentStore::open(dir.join("send-consent.json"), false)
}

async fn summarize(settings: &AppSettings, gate: &Gate, dir: &Path) -> Result<PathBuf, String> {
    let input = dir.join("talk.txt");
    std::fs::write(&input, "We agreed.").unwrap();
    let sink: SinkHandle = Arc::new(Silent);
    run_brief_from_file(
        &sink,
        "job",
        &input,
        None,
        settings,
        &CancellationToken::new(),
        &NoSecrets,
        gate,
        None,
    )
    .await
}

#[tokio::test]
async fn no_request_without_consent_and_one_after_it() {
    let server = service();
    let dir = tempfile::tempdir().unwrap();
    let settings = settings_for(&format!("{}/v1", server.url));
    let gate = Gate::strict(store(dir.path()));

    let refused = summarize(&settings, &gate, dir.path()).await.unwrap_err();

    assert!(refused.starts_with(CONSENT_REQUIRED), "{refused}");
    assert!(server.requests().is_empty());

    let outgoing = outgoing_summary(&settings, false).unwrap();
    store(dir.path()).grant(outgoing.kind, &outgoing.host).unwrap();
    summarize(&settings, &gate, dir.path()).await.unwrap();
    assert!(!server.requests().is_empty());

    store(dir.path()).revoke(outgoing.kind, &outgoing.host).unwrap();
    assert!(summarize(&settings, &gate, dir.path()).await.is_err());
}

#[test]
fn consent_is_for_one_kind_and_one_host() {
    let dir = tempfile::tempdir().unwrap();
    let gate = Gate::new(store(dir.path()));
    let running = settings_for("https://one.example/v1");
    let outgoing = outgoing_summary(&running, false).unwrap();
    assert_eq!((outgoing.kind, outgoing.host.as_str()), (SendKind::Summary, "one.example"));
    store(dir.path()).grant(SendKind::Summary, "one.example").unwrap();

    // The job in progress keeps the settings it was started with.
    gate.require(outgoing_summary(&running, false).as_ref()).unwrap();
    // The host was changed meanwhile: the next job needs its own consent.
    let next = settings_for("https://two.example:8443/v1");
    assert!(gate.require(outgoing_summary(&next, false).as_ref()).is_err());
    // The same host for another kind of send is another consent.
    let speech = AppSettings {
        transcription_mode: TranscriptionMode::HttpApi,
        api_base_url: "https://one.example/v1".to_string(),
        ..AppSettings::default()
    };
    assert!(gate.require(outgoing_recognition(&speech).as_ref()).is_err());
}

/// Card 162: "Switch to Groq" changes the host, so the sound is not sent until the
/// user allows that host; the consent for OpenAI does not carry over.
#[test]
fn consent_for_openai_does_not_cover_groq_after_the_switch() {
    let dir = tempfile::tempdir().unwrap();
    let gate = Gate::new(store(dir.path()));
    let openai = AppSettings {
        transcription_mode: TranscriptionMode::HttpApi,
        api_base_url: "https://api.openai.com/v1".to_string(),
        api_model: "whisper-1".to_string(),
        ..AppSettings::default()
    };
    store(dir.path()).grant(SendKind::Recognition, "api.openai.com").unwrap();
    gate.require(outgoing_recognition(&openai).as_ref()).unwrap();

    let groq = AppSettings {
        api_base_url: crate::cloud_service::GROQ_BASE_URL.to_string(),
        api_model: crate::cloud_service::GROQ_MODEL.to_string(),
        ..openai
    };
    let ask = outgoing_recognition(&groq).unwrap();
    assert_eq!((ask.kind, ask.host.as_str()), (SendKind::Recognition, "api.groq.com"));
    let refused = gate.require(Some(&ask)).unwrap_err();
    assert!(refused.starts_with(CONSENT_REQUIRED) && refused.contains("api.groq.com"), "{refused}");
    assert_eq!(pending(&gate, &groq, &["talk.mp3".to_string()], false), vec![ask.clone()]);

    store(dir.path()).grant(SendKind::Recognition, "api.groq.com").unwrap();
    gate.require(Some(&ask)).unwrap();
}

#[test]
fn a_local_address_needs_no_consent() {
    let dir = tempfile::tempdir().unwrap();
    let gate = Gate::new(store(dir.path()));
    for address in ["http://127.0.0.1:11434/v1", "http://localhost/v1", "http://[::1]:8080/v1"] {
        gate.require(outgoing_summary(&settings_for(address), true).as_ref())
            .unwrap();
    }
    assert!(gate
        .require(outgoing_summary(&settings_for("http://192.168.1.5/v1"), true).as_ref())
        .is_err());
}

#[test]
fn only_network_modes_send_anything() {
    let local = AppSettings {
        transcription_mode: TranscriptionMode::LocalWhisper,
        vision_mode: VisionMode::Disabled,
        brief_provider: BriefProviderKind::NotChosen,
        ..AppSettings::default()
    };
    assert!(outgoing_recognition(&local).is_none());
    assert!(outgoing_images(&local).is_none());
    assert!(outgoing_summary(&local, true).is_none());

    let cloud = AppSettings {
        transcription_mode: TranscriptionMode::HttpApi,
        api_base_url: "https://api.openai.com/v1".to_string(),
        vision_mode: VisionMode::Gemini,
        ..AppSettings::default()
    };
    assert_eq!(outgoing_recognition(&cloud).unwrap().parts, [Part::Audio]);
    let images = outgoing_images(&cloud).unwrap();
    assert_eq!(images.host, "generativelanguage.googleapis.com");
    assert_eq!(images.parts, [Part::Images]);
}

#[tokio::test]
async fn the_list_of_what_goes_matches_the_request() {
    let dir = tempfile::tempdir().unwrap();
    let picture = dir.path().join("frame.png");
    std::fs::write(&picture, b"pixels").unwrap();
    let frame = BriefFrame {
        index: 0,
        seconds: 1.0,
        label: "screen".to_string(),
        path: picture,
        caption: String::new(),
    };
    for frames in [vec![], vec![frame]] {
        let server = service();
        let url = format!("{}/v1", server.url);
        let provider = OpenAiProvider::new(&url, "small-model", None, BriefDocMode::Brief).unwrap();
        provider
            .generate_doc("We agreed.", &frames, "quarterly-review.mp4", &CancellationToken::new())
            .await
            .unwrap();
        let body = format!("{:?}", server.requests());

        let listed = outgoing_summary(&settings_for(&url), !frames.is_empty()).unwrap().parts;

        assert!(listed.contains(&Part::Text) && body.contains("We agreed."));
        // The name of the file goes too, as the title of the document.
        assert!(listed.contains(&Part::Title) && body.contains("quarterly-review.mp4"));
        assert_eq!(listed.contains(&Part::Frames), body.contains("image_url"), "{body}");
        assert!(!listed.contains(&Part::Audio) && !body.contains("input_audio"));
    }
}

fn cloud_settings() -> AppSettings {
    AppSettings {
        transcription_mode: TranscriptionMode::HttpApi,
        api_base_url: "https://speech.example/v1".to_string(),
        vision_mode: VisionMode::Gemini,
        ..settings_for("https://summary.example/v1")
    }
}

#[test]
fn sound_is_not_admitted_to_cloud_recognition_without_consent() {
    let dir = tempfile::tempdir().unwrap();
    let mut settings = cloud_settings();
    settings.generate_brief = false;

    let refused = admit_transcribe(Ok(Gate::new(store(dir.path()))), &mut settings, false)
        .unwrap_err();
    assert!(refused.starts_with(CONSENT_REQUIRED), "{refused}");
    assert!(refused.contains("speech.example"), "{refused}");
    // A consent store that cannot be opened admits nothing.
    assert!(admit_transcribe(Err("no app data".to_string()), &mut settings, false).is_err());

    store(dir.path()).grant(SendKind::Recognition, "speech.example").unwrap();
    admit_transcribe(Ok(Gate::new(store(dir.path()))), &mut settings, false).unwrap();
}

#[test]
fn without_consent_for_the_summary_the_transcript_is_made_without_it() {
    let dir = tempfile::tempdir().unwrap();
    store(dir.path()).grant(SendKind::Recognition, "speech.example").unwrap();
    let mut settings = cloud_settings();
    settings.generate_brief = true;

    let warning = admit_transcribe(Ok(Gate::new(store(dir.path()))), &mut settings, true)
        .unwrap()
        .expect("the summary is refused aloud");
    assert!(warning.contains("summary.example"), "{warning}");
    assert!(!settings.generate_brief);

    store(dir.path()).grant(SendKind::Summary, "summary.example").unwrap();
    settings.generate_brief = true;
    let warning = admit_transcribe(Ok(Gate::new(store(dir.path()))), &mut settings, true).unwrap();
    assert_eq!(warning, None);
    assert!(settings.generate_brief);
}

#[test]
fn pictures_are_not_admitted_to_text_recognition_without_consent() {
    let dir = tempfile::tempdir().unwrap();
    let settings = cloud_settings();
    let gate = || Ok(Gate::new(store(dir.path())));

    for source in ["C:/in/photo.png", "C:/in/PHOTO.JPG", "C:/in/no-such-scan.pdf"] {
        let refused = admit_acquire(gate, source, &settings).unwrap_err();
        assert!(refused.starts_with(CONSENT_REQUIRED), "{source}: {refused}");
    }
    assert!(admit_acquire(|| Err("no app data".to_string()), "C:/in/photo.png", &settings).is_err());
    // Nothing of these leaves at this stage: the consent file is not even read.
    for source in ["C:/in/talk.mp3", "C:/in/notes.docx", "https://example.com/v"] {
        admit_acquire(|| panic!("no consent is needed"), source, &settings).unwrap();
    }

    store(dir.path())
        .grant(SendKind::Images, "generativelanguage.googleapis.com")
        .unwrap();
    admit_acquire(gate, "C:/in/photo.png", &settings).unwrap();
}

#[test]
fn the_planned_sends_follow_the_sources_and_the_consents() {
    let settings = cloud_settings();
    let kinds = |sources: &[&str], summary: bool| {
        let sources: Vec<String> = sources.iter().map(|s| s.to_string()).collect();
        planned(&settings, &sources, summary)
            .into_iter()
            .map(|send| (send.kind, send.parts))
            .collect::<Vec<_>>()
    };
    let sound = (SendKind::Recognition, vec![Part::Audio]);
    let pictures = (SendKind::Images, vec![Part::Images]);

    assert_eq!(kinds(&["a.mp3"], false), [sound.clone()]);
    assert_eq!(kinds(&["a.png"], false), [pictures.clone()]);
    assert_eq!(kinds(&["a.docx"], false), []);
    assert_eq!(kinds(&["a.mp4", "b.png"], false), [sound.clone(), pictures]);
    assert_eq!(
        kinds(&["a.mp3"], true),
        [sound.clone(), (SendKind::Summary, vec![Part::Text, Part::Title])]
    );
    assert_eq!(
        kinds(&["https://example.com/v"], true),
        [sound, (SendKind::Summary, vec![Part::Text, Part::Frames, Part::Title])]
    );

    let dir = tempfile::tempdir().unwrap();
    store(dir.path()).grant(SendKind::Recognition, "speech.example").unwrap();
    let sources = vec!["a.mp3".to_string(), "b.png".to_string()];
    let waiting = pending(&Gate::new(store(dir.path())), &settings, &sources, false);
    assert_eq!(
        waiting.iter().map(|send| send.kind).collect::<Vec<_>>(),
        [SendKind::Images]
    );
}

/// The body of a function of `lib.rs`, without whitespace.
fn command_body(name: &str) -> String {
    let source = include_str!("lib.rs").replace("\r\n", "\n");
    let start = source.find(&format!("fn {name}(")).expect(name);
    let end = start + source[start..].find("\n}\n").expect("end of function");
    source[start..end].split_whitespace().collect()
}

/// The commands need a running application, so their wiring is checked in the
/// text: the admission comes before the stage, and a refusal ends the command.
#[test]
fn the_commands_of_the_window_ask_for_consent_before_they_send() {
    let acquire = command_body("acquire_media_item");
    let admitted = acquire
        .find("send_consent::admit_acquire(||consent_gate(&app),&source,&settings)?;")
        .expect("acquire asks");
    assert!(admitted < acquire.find("job::run_acquire_stage(").unwrap());

    let transcribe = command_body("transcribe_artifact");
    let admitted = transcribe
        .find("send_consent::admit_transcribe(consent_gate(&app),&mutsettings,")
        .expect("transcribe asks");
    let refusal = transcribe
        .find(".map_err(|e|job::StageFailure::new(e,None,&files))?;")
        .expect("a refusal ends the command");
    let stage = transcribe.find("job::run_transcribe_stage(").unwrap();
    assert!(admitted < refusal && refusal < stage);

    assert!(command_body("pending_sends")
        .contains("send_consent::pending(&consent_gate(&app)?,&settings,&sources,summary)"));
    assert!(command_body("run_brief_for_item").contains("&consent_gate(&app)?,"));
}

/// The command ran a whole job without asking; the window never needed it.
#[test]
fn the_window_cannot_run_a_job_past_the_consent() {
    let source = include_str!("lib.rs");
    let handler = &source[source.find("generate_handler![").unwrap()..];
    let handler = &handler[..handler.find(']').unwrap()];
    assert!(!handler.contains("process_queue_item"));
}

#[test]
fn the_old_acknowledgement_moves_to_the_saved_gemini_only_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("send-consent.json");
    let gemini = AppSettings {
        brief_provider: BriefProviderKind::Gemini,
        brief_provider_privacy_acknowledged: true,
        ..AppSettings::default()
    };
    let outgoing = outgoing_summary(&gemini, false).unwrap();

    let migrated = ConsentStore::open(path.clone(), ConsentStore::had_gemini_consent(&gemini));
    assert!(migrated.allows(outgoing.kind, &outgoing.host));

    migrated.revoke(outgoing.kind, &outgoing.host).unwrap();
    let again = ConsentStore::open(path, ConsentStore::had_gemini_consent(&gemini));
    assert!(!again.allows(outgoing.kind, &outgoing.host), "revoked consent returned");

    let other = AppSettings {
        brief_provider: BriefProviderKind::OpenAiCompatible,
        ..gemini
    };
    assert!(!ConsentStore::had_gemini_consent(&other));
}
