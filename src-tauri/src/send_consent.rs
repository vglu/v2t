//! Consent before anything of the user leaves this computer from the window
//! (card 86). It is kept for the pair "kind of send + host" in a file only Rust
//! writes. A local address needs none. The REST API does not come through here.

use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::brief_openai::is_local_address;
use crate::settings::{AppSettings, BriefProviderKind, TranscriptionMode, VisionMode};

/// Start of every refusal, so that the window can tell it from other errors.
pub(crate) const CONSENT_REQUIRED: &str = "consent-required";

const GEMINI_HOST: &str = "generativelanguage.googleapis.com";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SendKind {
    Recognition,
    Images,
    Summary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Part {
    Text,
    Frames,
    Audio,
    Images,
    /// The name of the file, as the title of the document.
    Title,
}

/// One send the settings would make: who receives it and what goes.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Outgoing {
    pub kind: SendKind,
    pub host: String,
    pub local: bool,
    pub parts: Vec<Part>,
}

/// `host` or `host:port` of an address, lower case; the address itself when it
/// cannot be read, so that nothing passes by being malformed.
fn host_of(address: &str) -> String {
    reqwest::Url::parse(address.trim())
        .ok()
        .and_then(|url| {
            let host = url.host_str()?.to_ascii_lowercase();
            Some(match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host,
            })
        })
        .unwrap_or_else(|| address.trim().to_string())
}

fn to_address(kind: SendKind, address: &str, parts: Vec<Part>) -> Outgoing {
    Outgoing {
        kind,
        host: host_of(address),
        local: is_local_address(address),
        parts,
    }
}

fn to_gemini(kind: SendKind, parts: Vec<Part>) -> Outgoing {
    Outgoing {
        kind,
        host: GEMINI_HOST.to_string(),
        local: false,
        parts,
    }
}

/// The summary: the transcript text, frames when there is a video, and the name
/// of the file.
pub fn outgoing_summary(settings: &AppSettings, has_video: bool) -> Option<Outgoing> {
    let mut parts = vec![Part::Text];
    if has_video {
        parts.push(Part::Frames);
    }
    parts.push(Part::Title);
    match settings.brief_provider {
        BriefProviderKind::NotChosen => None,
        BriefProviderKind::Gemini => Some(to_gemini(SendKind::Summary, parts)),
        BriefProviderKind::OpenAiCompatible => Some(to_address(
            SendKind::Summary,
            &settings.brief_base_url,
            parts,
        )),
    }
}

/// Recognition through an HTTP service sends the sound.
pub fn outgoing_recognition(settings: &AppSettings) -> Option<Outgoing> {
    (settings.transcription_mode == TranscriptionMode::HttpApi).then(|| {
        to_address(
            SendKind::Recognition,
            &settings.api_base_url,
            vec![Part::Audio],
        )
    })
}

/// Text recognition of pictures and scanned pages sends the files.
pub fn outgoing_images(settings: &AppSettings) -> Option<Outgoing> {
    (settings.vision_mode == VisionMode::Gemini)
        .then(|| to_gemini(SendKind::Images, vec![Part::Images]))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Consent {
    pub kind: SendKind,
    pub host: String,
}

/// Serialises the read-then-write of the consent file within the process.
static CONSENT_IO: Mutex<()> = Mutex::new(());

pub struct ConsentStore {
    path: PathBuf,
}

impl ConsentStore {
    /// Whether the 2.x acknowledgement was given to the saved Gemini service.
    pub fn had_gemini_consent(saved: &AppSettings) -> bool {
        saved.brief_provider_privacy_acknowledged
            && saved.brief_provider == BriefProviderKind::Gemini
    }

    /// The first opening writes the file, so a revoked consent does not return.
    pub fn open(path: PathBuf, had_gemini_consent: bool) -> Self {
        let store = ConsentStore { path };
        if had_gemini_consent && !store.path.exists() {
            if let Err(e) = store.grant(SendKind::Summary, GEMINI_HOST) {
                eprintln!("[v2t] could not keep the earlier consent: {e}");
            }
        }
        store
    }

    /// An unreadable file grants nothing.
    pub fn list(&self) -> Vec<Consent> {
        std::fs::read(&self.path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn allows(&self, kind: SendKind, host: &str) -> bool {
        self.list()
            .iter()
            .any(|c| c.kind == kind && c.host == host)
    }

    pub fn grant(&self, kind: SendKind, host: &str) -> Result<(), String> {
        self.change(kind, host, true)
    }

    pub fn revoke(&self, kind: SendKind, host: &str) -> Result<(), String> {
        self.change(kind, host, false)
    }

    fn change(&self, kind: SendKind, host: &str, granted: bool) -> Result<(), String> {
        let _guard = CONSENT_IO.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = self.list();
        all.retain(|c| !(c.kind == kind && c.host == host));
        if granted {
            all.push(Consent {
                kind,
                host: host.to_string(),
            });
        }
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create consent dir: {e}"))?;
        }
        let bytes = serde_json::to_vec_pretty(&all).map_err(|e| format!("write consent: {e}"))?;
        crate::settings_file::stage(&self.path, &bytes)
            .and_then(|staged| staged.commit())
            .map_err(|e| format!("write consent: {e}"))
    }
}

/// Asked before every send of the window.
pub struct Gate {
    store: ConsentStore,
    local_is_free: bool,
}

impl Gate {
    pub fn new(store: ConsentStore) -> Self {
        Gate {
            store,
            local_is_free: true,
        }
    }

    /// Tests only: the stand-in service on 127.0.0.1 counts as an outside one.
    #[cfg(test)]
    pub fn strict(store: ConsentStore) -> Self {
        Gate {
            store,
            local_is_free: false,
        }
    }

    pub fn require(&self, outgoing: Option<&Outgoing>) -> Result<(), String> {
        let Some(send) = outgoing else {
            return Ok(());
        };
        if (send.local && self.local_is_free) || self.store.allows(send.kind, &send.host) {
            return Ok(());
        }
        Err(format!(
            "{CONSENT_REQUIRED}: nothing was sent to {} — allow sending to it first",
            send.host
        ))
    }

    /// Whether a send still waits for the user's yes.
    pub fn waits(&self, send: &Outgoing) -> bool {
        self.require(Some(send)).is_err()
    }
}

// ── Admission of the window's stages ─────────────────────────────────────────

/// Asked before Acquire: a picture or a scan goes out for text recognition
/// there. The gate is opened only when something would go.
pub fn admit_acquire(
    gate: impl FnOnce() -> Result<Gate, String>,
    source: &str,
    settings: &AppSettings,
) -> Result<(), String> {
    if crate::vision::is_vision_input(source) && source_sends_images(source) {
        gate()?.require(outgoing_images(settings).as_ref())?;
    }
    Ok(())
}

/// Asked before Transcribe: without consent for the sound nothing is done;
/// without consent for the summary the transcript is made and the summary is
/// left out, and the refusal is returned as a warning.
pub fn admit_transcribe(
    gate: Result<Gate, String>,
    settings: &mut AppSettings,
    has_video: bool,
) -> Result<Option<String>, String> {
    let gate = gate?;
    gate.require(outgoing_recognition(settings).as_ref())?;
    if !settings.generate_brief {
        return Ok(None);
    }
    let warning = gate
        .require(outgoing_summary(settings, has_video).as_ref())
        .err();
    if warning.is_some() {
        settings.generate_brief = false;
    }
    Ok(warning)
}

/// The sends of a run over `sources` that still wait for consent.
pub fn pending(
    gate: &Gate,
    settings: &AppSettings,
    sources: &[String],
    summary: bool,
) -> Vec<Outgoing> {
    let mut sends = planned(settings, sources, summary);
    sends.retain(|send| gate.waits(send));
    sends
}

// ── What a set of sources would send ─────────────────────────────────────────

const PICTURES: [&str; 8] = ["jpg", "jpeg", "png", "gif", "webp", "bmp", "tiff", "tif"];
const SOUND_ONLY: [&str; 7] = ["mp3", "wav", "m4a", "flac", "ogg", "opus", "aac"];

fn extension(source: &str) -> String {
    std::path::Path::new(source)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// A picture always goes out for recognition; a PDF only when it has no text of
/// its own; a DOCX is read here.
pub fn source_sends_images(source: &str) -> bool {
    match extension(source).as_str() {
        "pdf" => !matches!(
            crate::doc_extract::extract_pdf_text(std::path::Path::new(source)),
            Ok(Some(_))
        ),
        ext => PICTURES.contains(&ext),
    }
}

/// The sends a run over `sources` would make with these settings.
pub fn planned(settings: &AppSettings, sources: &[String], summary: bool) -> Vec<Outgoing> {
    let vision = |s: &&String| crate::vision::is_vision_input(s);
    let mut sends = Vec::new();
    if sources.iter().any(|s| !vision(&s)) {
        sends.extend(outgoing_recognition(settings));
    }
    if sources.iter().filter(vision).any(|s| source_sends_images(s)) {
        sends.extend(outgoing_images(settings));
    }
    if summary {
        let video = sources
            .iter()
            .any(|s| !vision(&s) && !SOUND_ONLY.contains(&extension(s).as_str()));
        sends.extend(outgoing_summary(settings, video));
    }
    sends
}
