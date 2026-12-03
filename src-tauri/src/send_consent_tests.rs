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
    outgoing_images, outgoing_recognition, outgoing_summary, ConsentStore, Gate, Part, SendKind,
    CONSENT_REQUIRED,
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
            .generate_doc("We agreed.", &frames, "talk", &CancellationToken::new())
            .await
            .unwrap();
        let body = format!("{:?}", server.requests());

        let listed = outgoing_summary(&settings_for(&url), !frames.is_empty()).unwrap().parts;

        assert!(listed.contains(&Part::Text) && body.contains("We agreed."));
        assert_eq!(listed.contains(&Part::Frames), body.contains("image_url"), "{body}");
        assert!(!listed.contains(&Part::Audio) && !body.contains("input_audio"));
    }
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
