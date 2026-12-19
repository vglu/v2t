use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use tauri::Manager;
use utoipa::ToSchema;

use crate::api_key_store;
use crate::settings_file;

const SETTINGS_FILE: &str = "settings.json";

/// Number of the settings file format. Files of 2.x carry none.
const SCHEMA_VERSION: u32 = 1;

fn default_onboarding_completed_for_serde() -> bool {
    // Missing field in existing settings.json → treat as completed (no wizard for upgrades).
    true
}

fn default_true() -> bool {
    true
}

fn default_yt_dlp_ignore_config() -> bool {
    true
}

fn default_whisper_model_id() -> String {
    "base".to_string()
}

fn default_subtitle_priority_langs() -> Vec<String> {
    vec!["uk".to_string(), "ru".to_string(), "en".to_string()]
}

fn default_api_server_port() -> u16 {
    8788
}

fn default_gemini_model() -> String {
    "gemini-2.5-flash".to_string()
}

fn default_gemini_free_tier() -> bool {
    true
}

fn default_download_min_interval_ms() -> u32 {
    // TikTok IP-blocks aggressive clients; 1.5s was far too low for bulk queues.
    20_000
}

fn default_download_jitter_ms() -> u32 {
    5_000
}

fn default_download_max_attempts() -> u8 {
    4
}

fn default_download_backoff_base_ms() -> u32 {
    5000
}

fn default_download_backoff_max_ms() -> u32 {
    120_000
}

fn default_download_cooldown_ms() -> u32 {
    60_000
}

fn default_acquire_concurrency() -> u8 {
    1
}

fn default_transcribe_concurrency() -> u8 {
    1
}

fn default_max_pending_artifacts() -> u8 {
    10
}

fn default_max_pending_artifacts_mb() -> u32 {
    4096
}

fn default_brief_model() -> String {
    "gemini-3.1-flash-lite".to_string()
}

fn default_brief_model_accurate() -> String {
    // Stronger multimodal Flash — full pass-2 quality for dense FDD (ADO, formulas, UI grids).
    // gemini-3.1-flash-lite is confirmed working; gemini-3.1-flash is the step-up variant.
    // gemini-2.5-flash returned 404 on this key — do not use as default.
    "gemini-3.1-flash".to_string()
}

fn default_brief_crop_participant_panel() -> bool {
    true
}

fn default_brief_model_profile() -> BriefModelProfile {
    BriefModelProfile::Fast
}

fn default_brief_doc_mode() -> BriefDocMode {
    BriefDocMode::Brief
}

fn default_profile_id_for_serde() -> String {
    // Missing field in existing settings.json → custom (do not rewrite power-user configs).
    "custom".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ApiServerSettings {
    /// When true, an HTTP REST server starts on `127.0.0.1:{port}` while the app runs.
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_api_server_port")]
    pub port: u16,
    /// Static bearer token. Generated on first enable; visible in the API panel.
    /// Cleared from disk, stored in keyring.
    #[serde(default)]
    pub bearer_token: String,
    /// Hosts a webhook may be sent to besides localhost, 127.0.0.1 and ::1.
    /// Kept as typed; empty entries are ignored.
    #[serde(default)]
    pub webhook_allowed_hosts: Vec<String>,
    /// Folders REST requests may name besides the results folder.
    /// Kept as typed; empty and relative entries are ignored.
    #[serde(default)]
    pub allowed_folders: Vec<String>,
}

impl Default for ApiServerSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: default_api_server_port(),
            bearer_token: String::new(),
            webhook_allowed_hosts: Vec::new(),
            allowed_folders: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum VisionMode {
    #[default]
    Disabled,
    Gemini,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum TranscriptionMode {
    #[default]
    HttpApi,
    LocalWhisper,
    /// Transformers.js / WASM in the webview after Rust prepare.
    BrowserWhisper,
}

/// Which browser yt-dlp should read cookies from.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum CookiesFromBrowser {
    /// What 2.x stored by default: a browser picked by the OS. It is not a
    /// choice of the user, so it reads nothing; loading turns it into `none`.
    Auto,
    Chrome,
    Brave,
    Edge,
    Firefox,
    /// Disabled — do not pass --cookies-from-browser.
    #[default]
    #[serde(rename = "none")]
    Disabled,
}

/// Backend used by `whisper-cli`. `Auto` picks CUDA if NVIDIA is detected, else CPU.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum WhisperAcceleration {
    #[default]
    Auto,
    Cuda,
    Vulkan,
    Cpu,
}

/// UI language code. `Auto` defers to the OS locale (`navigator.language` on
/// the React side); other variants are ISO 639-1 codes for the locales
/// supported by the i18n catalogs in `src/locales/`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum UiLanguage {
    #[default]
    Auto,
    En,
    Uk,
    Ru,
    De,
    Es,
    Fr,
    Pl,
    Pt,
}

/// Light or dark interface; `System` follows the OS.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum UiTheme {
    #[default]
    System,
    Light,
    Dark,
}

/// Look of the interface; `Auto` leaves the choice to the app.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum UiSkin {
    #[default]
    Auto,
    Paper,
    Studio,
}

/// Audio format for saved downloaded audio.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum DownloadedAudioFormat {
    /// Keep bestaudio from yt-dlp (URL) or `-c:a copy` for local video — no re-encoding.
    #[default]
    Original,
    Mp3,
    M4a,
}

impl DownloadedAudioFormat {
    /// Value for yt-dlp `--audio-format`, or `None` when the original container should be preserved.
    pub fn yt_dlp_arg(&self) -> Option<&'static str> {
        match self {
            DownloadedAudioFormat::Original => None,
            DownloadedAudioFormat::Mp3 => Some("mp3"),
            DownloadedAudioFormat::M4a => Some("m4a"),
        }
    }
}

impl CookiesFromBrowser {
    /// Returns the yt-dlp `--cookies-from-browser` value, or `None` if disabled.
    pub fn yt_dlp_arg(&self) -> Option<&'static str> {
        match self {
            CookiesFromBrowser::Chrome => Some("chrome"),
            CookiesFromBrowser::Brave => Some("brave"),
            CookiesFromBrowser::Edge => Some("edge"),
            CookiesFromBrowser::Firefox => Some("firefox"),
            CookiesFromBrowser::Auto | CookiesFromBrowser::Disabled => None,
        }
    }
}

/// A file without the field was written by a build that read it as `auto`.
fn cookies_as_2x_read_them() -> CookiesFromBrowser {
    CookiesFromBrowser::Auto
}

/// Whether a profile name can follow `browser:` on a yt-dlp command line. It is
/// the plain folder name the discovery lists: yt-dlp takes a path as the place
/// to read cookies from, so no separator and no `:` (drive letter, container).
/// It must not read as an option either.
pub(crate) fn is_usable_profile(profile: &str) -> bool {
    !profile.starts_with('-')
        && profile != "."
        && profile != ".."
        && !profile.contains(['/', '\\', ':'])
        && !profile.chars().any(char::is_control)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub output_dir: Option<String>,
    pub filename_template: String,
    pub ffmpeg_path: Option<String>,
    pub yt_dlp_path: Option<String>,
    /// Passed to yt-dlp as `--js-runtimes` when non-empty (YouTube EJS).
    #[serde(default)]
    pub yt_dlp_js_runtimes: Option<String>,
    /// Pass `--ignore-config` to yt-dlp, so that no configuration file on this
    /// computer adds options to a request. On unless the user turns it off, also
    /// for settings saved before the field existed.
    #[serde(default = "default_yt_dlp_ignore_config")]
    pub yt_dlp_ignore_config: bool,
    pub delete_audio_after: bool,
    /// After URL download + transcribe, also save best merged video (mp4) to the output folder.
    #[serde(default)]
    pub keep_downloaded_video: bool,
    /// Also save extracted audio (URL: copy from yt-dlp output; local video: ffmpeg extract).
    #[serde(default)]
    pub keep_downloaded_audio: bool,
    /// Keep a compact copy of the sound with each record (card 165): the player,
    /// the speaker tools and the frames need it. Off: no copy is made.
    #[serde(default = "default_true")]
    pub keep_record_audio: bool,
    /// Also write `{stem}.info.json` next to the transcript (title, URL, dates, yt-dlp fields).
    #[serde(default)]
    pub keep_media_info: bool,
    /// Format for saved audio. `Original` keeps bestaudio / copies the source audio stream without re-encoding.
    #[serde(default)]
    pub downloaded_audio_format: DownloadedAudioFormat,
    pub api_base_url: String,
    pub api_model: String,
    pub api_key: String,
    pub language: Option<String>,
    /// When adding a folder to the queue, scan subfolders for media.
    #[serde(default)]
    pub recursive_folder_scan: bool,
    /// First-run setup wizard; `false` only for fresh installs (see `Default`). Absent in old JSON → completed.
    #[serde(default = "default_onboarding_completed_for_serde")]
    pub onboarding_completed: bool,
    /// Intent preset: `simple` | `quality` | `power` | `custom`. Absent in old JSON → `custom`.
    #[serde(default = "default_profile_id_for_serde")]
    pub profile_id: String,
    /// OpenAI-compatible HTTP API vs local whisper.cpp CLI.
    #[serde(default)]
    pub transcription_mode: TranscriptionMode,
    /// Path to `whisper-cli` or legacy `main` binary (optional — search next to app).
    #[serde(default)]
    pub whisper_cli_path: Option<String>,
    /// Directory for `ggml-*.bin` files (optional — default `app_data_dir/models`).
    #[serde(default)]
    pub whisper_models_dir: Option<String>,
    /// Catalog id: `tiny`, `base`, `small`, …
    #[serde(default = "default_whisper_model_id")]
    pub whisper_model: String,
    /// Browser for yt-dlp `--cookies-from-browser` (helps with age-gated YouTube / TikTok).
    #[serde(default = "cookies_as_2x_read_them")]
    pub cookies_from_browser: CookiesFromBrowser,
    /// Profile of that browser; empty → the one yt-dlp picks.
    #[serde(default)]
    pub cookies_profile: Option<String>,
    /// The user has not yet been told that `auto` no longer reads a browser.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cookies_auto_notice: bool,
    /// `local Whisper` backend (CPU vs CUDA vs Vulkan). `Auto` resolves based on detected GPU.
    #[serde(default)]
    pub whisper_acceleration: WhisperAcceleration,
    /// When a YouTube video has manual subtitles in a priority language, fetch
    /// them via yt-dlp and skip the download + Whisper passes entirely.
    /// Auto-generated captions are intentionally never used (lower quality than
    /// Whisper-medium for non-English).
    #[serde(default)]
    pub use_subtitles_when_available: bool,
    /// Priority order for picking which manual subtitle track to fetch.
    /// First match wins; missing field deserializes to `["uk", "ru", "en"]`.
    #[serde(default = "default_subtitle_priority_langs")]
    pub subtitle_priority_langs: Vec<String>,
    /// When the subtitle fast-path runs, also save the raw `.srt` file
    /// next to the `.txt` transcript (preserves timings).
    #[serde(default)]
    pub keep_srt: bool,
    /// Also save a timed WebVTT transcript next to the plain-text output.
    #[serde(default, rename = "exportWebVtt")]
    pub export_webvtt: bool,
    /// Label speakers as Person 1 / Person 2 via local whisper.cpp tinydiarize (`-tdrz`).
    /// Only the REST API asks for it now (until 4.0); the window no longer offers it, but a
    /// saved value is kept. Experimental; requires `ggml-small.en-tdrz` and WebVTT. English-only — use
    /// [`label_speakers_effective`] before applying (ignored unless language is `en`).
    #[serde(default, rename = "labelSpeakers")]
    pub label_speakers: bool,
    /// UI language; `Auto` lets the React layer derive from `navigator.language`.
    #[serde(default)]
    pub ui_language: UiLanguage,
    #[serde(default)]
    pub ui_theme: UiTheme,
    #[serde(default)]
    pub ui_skin: UiSkin,
    /// "Copy" takes the text with timestamps; off by default, plain text.
    #[serde(default)]
    pub copy_with_timestamps: bool,
    /// Vision/OCR mode — Disabled by default.
    #[serde(default)]
    pub vision_mode: VisionMode,
    /// Gemini model for Vision OCR.
    #[serde(default = "default_gemini_model")]
    pub gemini_model: String,
    /// Google API key for Gemini; cleared from disk, stored in keyring.
    #[serde(default)]
    pub gemini_api_key: String,
    /// True = warn about free-tier rate limits in UI.
    #[serde(default = "default_gemini_free_tier")]
    pub gemini_free_tier: bool,
    /// REST API server config (M2 wave). Disabled by default; bind only to 127.0.0.1.
    #[serde(default)]
    pub api_server: ApiServerSettings,

    // ── Download pacing & retry (TASK-Q2-2) ──────────────────────────────────

    /// Minimum gap (ms) between yt-dlp spawns for the same host.
    #[serde(default = "default_download_min_interval_ms")]
    pub download_min_interval_ms: u32,
    /// Random jitter (ms) added on top of `download_min_interval_ms`.
    #[serde(default = "default_download_jitter_ms")]
    pub download_jitter_ms: u32,
    /// Maximum download attempts per item when the error is retryable.
    #[serde(default = "default_download_max_attempts")]
    pub download_max_attempts: u8,
    /// Base duration (ms) for exponential backoff between retry attempts.
    #[serde(default = "default_download_backoff_base_ms")]
    pub download_backoff_base_ms: u32,
    /// Upper cap (ms) for both backoff and per-host cooldown.
    #[serde(default = "default_download_backoff_max_ms")]
    pub download_backoff_max_ms: u32,
    /// Per-host cooldown (ms) applied after a 429 response.
    #[serde(default = "default_download_cooldown_ms")]
    pub download_cooldown_ms: u32,
    /// Number of concurrent URL downloads (Acquire lane).
    #[serde(default = "default_acquire_concurrency")]
    pub acquire_concurrency: u8,
    /// Number of concurrent transcriptions (Transcribe lane).
    #[serde(default = "default_transcribe_concurrency")]
    pub transcribe_concurrency: u8,
    /// Backpressure: max downloaded-but-not-yet-transcribed items.
    #[serde(default = "default_max_pending_artifacts")]
    pub max_pending_artifacts: u8,
    /// Backpressure: max total size (MiB) of pending artifacts.
    #[serde(default = "default_max_pending_artifacts_mb")]
    pub max_pending_artifacts_mb: u32,

    // ── Brief / FDD (Design Doc PDF) ─────────────────────────────────────────

    /// When true, run the design-doc stage after a successful transcription.
    #[serde(default)]
    pub generate_brief: bool,
    /// Output shape: meeting Brief (default) or Functional Design Document.
    #[serde(default = "default_brief_doc_mode")]
    pub brief_doc_mode: BriefDocMode,
    /// Gemini model for design-doc generation (separate from Vision OCR model).
    #[serde(default = "default_brief_model")]
    pub brief_model: String,
    /// User has acknowledged that transcripts + screenshots will be sent to a cloud provider.
    #[serde(default)]
    pub brief_provider_privacy_acknowledged: bool,
    /// Sent with one job only and never stored: the user asked to make a result
    /// again although a finished one exists (card 90).
    #[serde(default, skip_serializing)]
    pub redo_existing: bool,
    /// When the design-doc stage fails: keep transcript (soft fail) or fail the whole job.
    #[serde(default)]
    pub brief_fail_policy: BriefFailPolicy,
    /// Quality profile for Brief / FDD generation (fast = lite model, accurate = full Flash).
    #[serde(default = "default_brief_model_profile")]
    pub brief_model_profile: BriefModelProfile,
    /// Gemini model used when `brief_model_profile` = Accurate (default: gemini-3.1-flash).
    #[serde(default = "default_brief_model_accurate")]
    pub brief_model_accurate: String,
    /// Cut the right strip and the bottom bar off Brief screenshots, where a call
    /// shows the participants. On unless the user turns it off, also for
    /// settings saved before the field existed.
    #[serde(default = "default_brief_crop_participant_panel")]
    pub brief_crop_participant_panel: bool,
    /// Which service writes Brief / FDD.
    #[serde(default)]
    pub brief_provider: BriefProviderKind,
    /// Address of the OpenAI-compatible service, e.g. `http://127.0.0.1:11434/v1`.
    #[serde(default)]
    pub brief_base_url: String,
    /// Model of the OpenAI-compatible service.
    #[serde(default)]
    pub brief_openai_model: String,
    /// Optional key of that service; cleared from disk, stored in keyring
    /// together with the address it was saved with.
    #[serde(default)]
    pub brief_api_key: String,
    /// Longest part of a transcript sent in one Brief request, in characters;
    /// 0 → the default of the service, see `brief_part_limit`.
    #[serde(default)]
    pub brief_part_chars: u32,

    /// Secrets the credential store failed to read at load time. An empty value
    /// for such a secret means "unknown", not "delete". Travels to the webview
    /// and back; never written to the file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unread_secrets: Vec<SecretSlot>,
}

/// Behavior when the Brief (design-doc) stage fails after a successful transcription.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum BriefFailPolicy {
    /// Job succeeds with a warning; transcript is kept, PDF is missing (default).
    #[default]
    KeepTranscript,
    /// Mark the whole job as failed so the operator can retry.
    FailJob,
}

/// The service that writes Brief / FDD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum BriefProviderKind {
    /// A new installation: nothing is sent anywhere until the user chooses.
    #[serde(rename = "none")]
    NotChosen,
    /// What settings saved before the choice existed meant.
    #[default]
    Gemini,
    /// Any `/v1/chat/completions` service, a local one included.
    #[serde(rename = "openaiCompatible")]
    OpenAiCompatible,
}

/// Quality profile for Brief / FDD generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum BriefModelProfile {
    /// Fast / lite model — `brief_model` field (default: gemini-3.1-flash-lite).
    #[default]
    Fast,
    /// Accurate — stronger multimodal Flash for FDD with dense UI / ADO / formulas.
    /// Uses `brief_model_accurate` field (default: gemini-3.1-flash).
    Accurate,
}

/// Shape of the post-transcription design document PDF.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum BriefDocMode {
    /// Functional Design Document — business rules, glossary, formulas.
    Fdd,
    /// Meeting brief — attendees, decisions, action items (default).
    #[default]
    Brief,
}

impl BriefDocMode {
    pub fn pdf_suffix(self) -> &'static str {
        match self {
            BriefDocMode::Fdd => "fdd",
            BriefDocMode::Brief => "brief",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            BriefDocMode::Fdd => "FDD",
            BriefDocMode::Brief => "Brief",
        }
    }
}

/// The rule lives with the other settings dependencies.
pub use crate::effective_settings::label_speakers_effective;

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            output_dir: None,
            filename_template: "{title}_{date}.{ext}".to_string(),
            ffmpeg_path: None,
            yt_dlp_path: None,
            yt_dlp_js_runtimes: None,
            yt_dlp_ignore_config: default_yt_dlp_ignore_config(),
            delete_audio_after: true,
            keep_downloaded_video: false,
            keep_downloaded_audio: false,
            keep_record_audio: true,
            keep_media_info: false,
            downloaded_audio_format: DownloadedAudioFormat::Original,
            api_base_url: crate::cloud_service::GROQ_BASE_URL.to_string(),
            api_model: crate::cloud_service::GROQ_MODEL.to_string(),
            api_key: String::new(),
            language: None,
            recursive_folder_scan: false,
            onboarding_completed: false,
            profile_id: "simple".to_string(),
            transcription_mode: TranscriptionMode::HttpApi,
            whisper_cli_path: None,
            whisper_models_dir: None,
            whisper_model: default_whisper_model_id(),
            cookies_from_browser: CookiesFromBrowser::Disabled,
            cookies_profile: None,
            cookies_auto_notice: false,
            whisper_acceleration: WhisperAcceleration::Auto,
            use_subtitles_when_available: true,
            subtitle_priority_langs: default_subtitle_priority_langs(),
            keep_srt: false,
            export_webvtt: false,
            label_speakers: false,
            ui_language: UiLanguage::Auto,
            ui_theme: UiTheme::System,
            ui_skin: UiSkin::Auto,
            copy_with_timestamps: false,
            vision_mode: VisionMode::Disabled,
            gemini_model: default_gemini_model(),
            gemini_api_key: String::new(),
            gemini_free_tier: true,
            api_server: ApiServerSettings::default(),
            download_min_interval_ms: default_download_min_interval_ms(),
            download_jitter_ms: default_download_jitter_ms(),
            download_max_attempts: default_download_max_attempts(),
            download_backoff_base_ms: default_download_backoff_base_ms(),
            download_backoff_max_ms: default_download_backoff_max_ms(),
            download_cooldown_ms: default_download_cooldown_ms(),
            acquire_concurrency: default_acquire_concurrency(),
            transcribe_concurrency: default_transcribe_concurrency(),
            max_pending_artifacts: default_max_pending_artifacts(),
            max_pending_artifacts_mb: default_max_pending_artifacts_mb(),
            generate_brief: false,
            brief_doc_mode: BriefDocMode::Brief,
            brief_model: default_brief_model(),
            brief_provider_privacy_acknowledged: false,
            redo_existing: false,
            brief_fail_policy: BriefFailPolicy::KeepTranscript,
            brief_model_profile: BriefModelProfile::Fast,
            brief_model_accurate: default_brief_model_accurate(),
            brief_crop_participant_panel: default_brief_crop_participant_panel(),
            brief_provider: BriefProviderKind::Gemini,
            brief_base_url: String::new(),
            brief_openai_model: String::new(),
            brief_api_key: String::new(),
            brief_part_chars: 0,
            unread_secrets: Vec::new(),
        }
    }
}

impl AppSettings {
    /// What a computer without a settings file starts with: local transcription,
    /// results in `v2t` inside Documents. [`Default`] and the serde defaults stay
    /// as 2.x read them, so that an existing file means what it meant.
    pub fn new_install(documents: Option<&Path>) -> Self {
        Self {
            output_dir: documents.and_then(|d| d.join("v2t").to_str().map(String::from)),
            transcription_mode: TranscriptionMode::LocalWhisper,
            whisper_model: crate::whisper_catalog::DEFAULT_MODEL_ID.to_string(),
            // No service for Brief until the user chooses one.
            brief_provider: BriefProviderKind::NotChosen,
            ..Self::default()
        }
    }

    /// The `--cookies-from-browser` value of the requests built for these settings.
    /// `None` without a chosen browser, and with a profile that cannot be passed
    /// on: another profile must not be read instead.
    pub(crate) fn cookies_arg(&self) -> Option<String> {
        let browser = self.cookies_from_browser.yt_dlp_arg()?;
        match self.chosen_profile() {
            None => Some(browser.to_string()),
            Some(p) if is_usable_profile(p) => Some(format!("{browser}:{p}")),
            Some(_) => None,
        }
    }

    pub(crate) fn chosen_profile(&self) -> Option<&str> {
        self.cookies_profile
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
    }

    /// Whether the stored browser profile can be passed to yt-dlp.
    pub(crate) fn check_cookies_profile(&self) -> Result<(), String> {
        match self.chosen_profile() {
            Some(p) if self.cookies_from_browser.yt_dlp_arg().is_some() && !is_usable_profile(p) => {
                Err("The browser profile is not usable: it must be a profile name, not a path, \
                     without '/', '\\' or ':' and not starting with '-'. Choose the profile \
                     again in Settings."
                    .to_string())
            }
            _ => Ok(()),
        }
    }

    /// What every yt-dlp request built for these settings must be told.
    pub(crate) fn yt_dlp_config_files(&self) -> crate::yt_dlp_args::YtDlpConfigFiles {
        crate::yt_dlp_args::YtDlpConfigFiles::from_ignore_setting(self.yt_dlp_ignore_config)
    }

    /// Characters of transcript in one Brief request. By default Gemini gets as
    /// much as it got before parts existed; an OpenAI-compatible service gets
    /// what a small local model can hold.
    pub(crate) fn brief_part_limit(&self) -> usize {
        const SMALLEST: u32 = 1_000;
        match self.brief_part_chars {
            0 if self.brief_provider == BriefProviderKind::OpenAiCompatible => 8_000,
            0 => 50_000,
            chosen => chosen.max(SMALLEST) as usize,
        }
    }

    /// Returns the Gemini model to use for Brief / FDD generation.
    ///
    /// - `Accurate` profile + FDD mode → `brief_model_accurate` (stronger Flash)
    /// - `Fast` profile or Brief mode → `brief_model` (lite model)
    pub fn effective_brief_model(&self) -> String {
        let effective = crate::effective_settings::effective_settings(
            self,
            crate::effective_settings::SourceKind::File,
        );
        if effective.brief_model_profile == BriefModelProfile::Accurate {
            if self.brief_model_accurate.trim().is_empty() {
                default_brief_model_accurate()
            } else {
                self.brief_model_accurate.clone()
            }
        } else if self.brief_model.trim().is_empty() {
            default_brief_model()
        } else {
            self.brief_model.clone()
        }
    }
}

fn settings_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("Failed to resolve app config dir: {e}"))?;
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create config dir: {e}"))?;
    Ok(dir.join(SETTINGS_FILE))
}

/// Secrets that live in the OS credential store rather than in `settings.json`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SecretSlot {
    ApiKey,
    GeminiApiKey,
    ApiBearerToken,
    BriefApiKey,
}

/// Where the secrets of removed features sat in `settings.json` (JSON pointers).
/// They are removed from the file and its copies whenever secrets are.
const RETIRED_SECRETS: [&str; 1] = ["/hfToken"];

impl SecretSlot {
    const ALL: [SecretSlot; 4] = [
        Self::ApiKey,
        Self::GeminiApiKey,
        Self::ApiBearerToken,
        Self::BriefApiKey,
    ];

    /// The secret as it is read from an entry of the credential store.
    fn from_entry(self, entry: String) -> String {
        match self {
            Self::BriefApiKey => crate::brief_key::split(&entry).1.to_string(),
            _ => entry,
        }
    }

    /// What the credential store keeps for `value`. The Brief key is kept with
    /// its address; `previous` is the entry there is.
    fn to_entry(self, value: &str, previous: Option<&str>, settings: &AppSettings) -> String {
        match self {
            Self::BriefApiKey => {
                crate::brief_key::entry_to_save(previous, value, &settings.brief_base_url)
            }
            _ => value.to_string(),
        }
    }

    /// Where the secret sits in `settings.json` (JSON pointer).
    fn pointer(self) -> &'static str {
        match self {
            Self::ApiKey => "/apiKey",
            Self::GeminiApiKey => "/geminiApiKey",
            Self::ApiBearerToken => "/apiServer/bearerToken",
            Self::BriefApiKey => "/briefApiKey",
        }
    }

    fn value(self, s: &AppSettings) -> &str {
        match self {
            Self::ApiKey => &s.api_key,
            Self::GeminiApiKey => &s.gemini_api_key,
            Self::ApiBearerToken => &s.api_server.bearer_token,
            Self::BriefApiKey => &s.brief_api_key,
        }
    }

    fn value_mut(self, s: &mut AppSettings) -> &mut String {
        match self {
            Self::ApiKey => &mut s.api_key,
            Self::GeminiApiKey => &mut s.gemini_api_key,
            Self::ApiBearerToken => &mut s.api_server.bearer_token,
            Self::BriefApiKey => &mut s.brief_api_key,
        }
    }
}

/// Credential store behind settings persistence; tests substitute an in-memory one.
pub trait SecretStore {
    fn get(&self, slot: SecretSlot) -> Result<Option<String>, String>;
    /// An empty value removes the entry.
    fn set(&self, slot: SecretSlot, value: &str) -> Result<(), String>;
    /// Forget the secrets of removed features (best effort, errors are not reported).
    fn forget_retired(&self) {}
}

/// The real OS credential store.
pub struct OsSecretStore;

impl SecretStore for OsSecretStore {
    fn get(&self, slot: SecretSlot) -> Result<Option<String>, String> {
        match slot {
            SecretSlot::ApiKey => api_key_store::get(),
            SecretSlot::GeminiApiKey => crate::gemini_key_store::get(),
            SecretSlot::ApiBearerToken => crate::api_token_store::get(),
            SecretSlot::BriefApiKey => crate::brief_key_store::get(),
        }
    }

    fn set(&self, slot: SecretSlot, value: &str) -> Result<(), String> {
        match slot {
            SecretSlot::ApiKey => api_key_store::set(value),
            SecretSlot::GeminiApiKey => crate::gemini_key_store::set(value),
            SecretSlot::ApiBearerToken => crate::api_token_store::set(value),
            SecretSlot::BriefApiKey => crate::brief_key_store::set(value),
        }
    }

    fn forget_retired(&self) {
        crate::hf_token_store::forget();
    }
}

pub fn load(app: &tauri::AppHandle) -> Result<AppSettings, String> {
    let documents = app.path().document_dir().ok();
    load_with_documents(&settings_path(app)?, &OsSecretStore, documents.as_deref())
}

pub fn save(app: &tauri::AppHandle, settings: &AppSettings) -> Result<(), String> {
    save_to(&settings_path(app)?, &OsSecretStore, settings)
}

/// Serialises every read-then-write of the settings file within the process
/// (UI commands and REST handlers run on different threads).
static SETTINGS_IO: Mutex<()> = Mutex::new(());

fn lock_settings_io() -> MutexGuard<'static, ()> {
    SETTINGS_IO.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether `value` can be read back from the store.
fn reads_back(store: &dyn SecretStore, slot: SecretSlot, value: &str) -> bool {
    matches!(store.get(slot), Ok(Some(stored)) if stored == value)
}

fn secret_in<'a>(doc: Option<&'a Value>, slot: SecretSlot) -> &'a str {
    doc.and_then(|d| d.pointer(slot.pointer()))
        .and_then(Value::as_str)
        .unwrap_or("")
}

/// Empty the given secrets in a settings document. Returns whether it changed.
fn blank_secrets(doc: &mut Value, slots: &[SecretSlot]) -> bool {
    let mut changed = false;
    for slot in slots {
        if secret_in(Some(doc), *slot).is_empty() {
            continue;
        }
        if let Some(secret) = doc.pointer_mut(slot.pointer()) {
            *secret = Value::String(String::new());
            changed = true;
        }
    }
    for pointer in RETIRED_SECRETS {
        let Some((parent, key)) = pointer.rsplit_once('/') else {
            continue;
        };
        let parent = if parent.is_empty() {
            Some(&mut *doc)
        } else {
            doc.pointer_mut(parent)
        };
        if let Some(object) = parent.and_then(Value::as_object_mut) {
            changed |= object.remove(key).is_some();
        }
    }
    changed
}

/// Whether the document still holds the secret of a removed feature in plaintext.
fn holds_retired_secret(doc: &Value) -> bool {
    RETIRED_SECRETS.iter().any(|pointer| {
        doc.pointer(pointer)
            .and_then(Value::as_str)
            .is_some_and(|secret| !secret.trim().is_empty())
    })
}

fn to_file_bytes<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    serde_json::to_vec_pretty(value).map_err(|e| format!("Failed to serialize settings: {e}"))
}

/// The code in brackets is what the screen chooses its words by.
fn write_error(e: &std::io::Error) -> String {
    use std::io::ErrorKind;
    let code = match e.kind() {
        ErrorKind::StorageFull => "[diskFull] ",
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => "[noAccess] ",
        _ => "",
    };
    format!("Failed to write settings: {code}{e}")
}

fn write_settings_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    settings_file::write_atomic(path, bytes).map_err(|e| write_error(&e))
}

/// Remove secrets from an existing copy so that it never outlives them in plaintext.
fn scrub_copy(copy: &Path, slots: &[SecretSlot]) -> Result<(), String> {
    let Ok(Some(bytes)) = settings_file::read_optional(copy) else {
        return Ok(());
    };
    let Ok(mut doc) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(());
    };
    if blank_secrets(&mut doc, slots) {
        write_settings_file(copy, &to_file_bytes(&doc)?)?;
    }
    Ok(())
}

/// [`scrub_copy`] of every copy kept next to the settings file.
fn scrub_copies(path: &Path, slots: &[SecretSlot]) -> Result<(), String> {
    scrub_copy(&settings_file::backup_path(path), slots)?;
    scrub_copy(&settings_file::pre_schema_path(path), slots)
}

/// Keep the file of 2.x as it was before the numbered format first replaces it.
/// The first copy stays. It holds no secret that the new file does not.
fn keep_pre_schema_copy(
    path: &Path,
    bytes: &[u8],
    doc: &Value,
    not_on_disk: &[SecretSlot],
) -> Result<(), String> {
    let copy = settings_file::pre_schema_path(path);
    let exists = copy
        .try_exists()
        .map_err(|e| format!("Failed to look for the copy of the old settings: {e}"))?;
    if exists {
        return scrub_copy(&copy, not_on_disk);
    }
    if doc.get("schemaVersion").is_some() {
        return Ok(());
    }
    let mut kept = doc.clone();
    if blank_secrets(&mut kept, not_on_disk) {
        write_settings_file(&copy, &to_file_bytes(&kept)?)
    } else {
        write_settings_file(&copy, bytes)
    }
}

/// Drop secrets that now live in the store from the file, leaving everything else
/// (including fields this build does not know) as it is.
fn remove_from_file(path: &Path, current: &[u8], slots: &[SecretSlot]) -> Result<(), String> {
    let mut doc: Value =
        serde_json::from_slice(current).map_err(|e| format!("Invalid settings JSON: {e}"))?;
    blank_secrets(&mut doc, slots);
    let bytes = to_file_bytes(&doc)?;
    // Copies first: if they cannot be written, the file keeps the keys and the
    // next load tries again.
    write_settings_file(&settings_file::backup_path(path), &bytes)?;
    scrub_copy(&settings_file::pre_schema_path(path), slots)?;
    write_settings_file(path, &bytes)
}

/// [`load_with_documents`] for a caller that has no Documents folder to offer.
pub fn load_from(path: &Path, store: &dyn SecretStore) -> Result<AppSettings, String> {
    load_with_documents(path, store, None)
}

/// Read settings from `path` and overlay the secrets held by `store`.
///
/// [`AppSettings::new_install`] is returned only when the file does not exist;
/// the API address is then left empty if the store holds, or cannot be asked
/// for, an API key. A secret the store fails to read is listed in
/// `unread_secrets`. A plaintext secret leaves the file once the store is known
/// to hold one.
pub fn load_with_documents(
    path: &Path,
    store: &dyn SecretStore,
    documents: Option<&Path>,
) -> Result<AppSettings, String> {
    let _guard = lock_settings_io();
    let bytes =
        settings_file::read_optional(path).map_err(|e| format!("Failed to read settings: {e}"))?;
    let mut s: AppSettings = match &bytes {
        None => AppSettings::new_install(documents),
        Some(raw) => {
            serde_json::from_slice(raw).map_err(|e| format!("Invalid settings JSON: {e}"))?
        }
    };
    s.unread_secrets.clear();
    // Cookies are read only by explicit choice. The notice stays in the settings
    // until the interface saves them without it.
    if s.cookies_from_browser == CookiesFromBrowser::Auto {
        s.cookies_from_browser = CookiesFromBrowser::Disabled;
        s.cookies_auto_notice = true;
    }

    let mut redundant_in_file = Vec::new();
    for slot in SecretSlot::ALL {
        let in_file = !slot.value(&s).trim().is_empty();
        match store.get(slot) {
            Ok(Some(stored)) => {
                *slot.value_mut(&mut s) = slot.from_entry(stored);
                if in_file {
                    redundant_in_file.push(slot);
                }
            }
            Ok(None) => {
                let entry = slot.to_entry(slot.value(&s), None, &s);
                if in_file && store.set(slot, &entry).is_ok() && reads_back(store, slot, &entry) {
                    redundant_in_file.push(slot);
                }
            }
            // Headless / no credential store: keep the key from the file if present.
            Err(_) => s.unread_secrets.push(slot),
        }
    }
    store.forget_retired();
    let retired_in_file = bytes
        .as_deref()
        .and_then(|raw| serde_json::from_slice::<Value>(raw).ok())
        .is_some_and(|doc| holds_retired_secret(&doc));
    if let Some(current) = bytes
        .as_deref()
        .filter(|_| !redundant_in_file.is_empty() || retired_in_file)
    {
        if let Err(e) = remove_from_file(path, current, &redundant_in_file) {
            eprintln!("[v2t] could not remove migrated keys from the settings file: {e}");
        }
    }

    // Without the file nothing says which service a stored (or unreadable) API
    // key belongs to, so it must not be sent to the default address.
    if bytes.is_none() && (!s.api_key.is_empty() || s.unread_secrets.contains(&SecretSlot::ApiKey))
    {
        s.api_base_url.clear();
    }

    // Bump of the pre-2.0.17 pacing default (1.5s) that burned TikTok IPs. Only
    // that exact value: the settings screen writes whole seconds, so any other
    // short interval is the user's own choice.
    if s.download_min_interval_ms == 1_500 {
        s.download_min_interval_ms = default_download_min_interval_ms();
        if s.download_jitter_ms <= 750 {
            s.download_jitter_ms = default_download_jitter_ms();
        }
    }

    Ok(s)
}

/// Persist `settings` to `path`; secrets go to `store`.
///
/// The file keeps a secret only when it already held it and the store cannot
/// take it: a new key is never written to disk in plaintext. An empty secret
/// deletes the stored entry unless `unread_secrets` lists it. The previous
/// version is kept as a backup, or as a byte copy if it cannot be parsed.
pub fn save_to(
    path: &Path,
    store: &dyn SecretStore,
    settings: &AppSettings,
) -> Result<(), String> {
    let _guard = lock_settings_io();
    let previous = settings_file::read_optional(path)
        .map_err(|e| format!("Failed to read settings before saving: {e}"))?;
    let previous_doc: Option<Value> = previous
        .as_deref()
        .and_then(|raw| serde_json::from_slice(raw).ok());
    let previous_is_broken = previous
        .as_deref()
        .is_some_and(|raw| serde_json::from_slice::<AppSettings>(raw).is_err());

    let mut for_disk = settings.clone();
    for_disk.unread_secrets.clear();
    let mut not_on_disk = Vec::new();
    for slot in SecretSlot::ALL {
        let value = slot.value(settings);
        let on_disk = secret_in(previous_doc.as_ref(), slot);
        let keep = if value.trim().is_empty() {
            if settings.unread_secrets.contains(&slot) {
                // "Not read" is not "delete".
                on_disk.to_string()
            } else {
                store.set(slot, value)?;
                String::new()
            }
        } else {
            // Without knowing the address a saved Brief key belongs to, it must
            // not be given a new one.
            let previous_entry = match slot {
                SecretSlot::BriefApiKey => store.get(slot)?,
                _ => None,
            };
            let entry = slot.to_entry(value, previous_entry.as_deref(), settings);
            match store.set(slot, &entry) {
                Ok(()) if on_disk == value && !reads_back(store, slot, &entry) => value.to_string(),
                Ok(()) => String::new(),
                Err(_) if on_disk == value => value.to_string(),
                Err(e) => return Err(e),
            }
        };
        if keep.is_empty() {
            not_on_disk.push(slot);
        }
        *slot.value_mut(&mut for_disk) = keep;
    }
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct OnDisk<'a> {
        schema_version: u32,
        #[serde(flatten)]
        settings: &'a AppSettings,
    }
    let raw = to_file_bytes(&OnDisk {
        schema_version: SCHEMA_VERSION,
        settings: &for_disk,
    })?;

    if let (Some(bytes), Some(doc), false) = (&previous, &previous_doc, previous_is_broken) {
        keep_pre_schema_copy(path, bytes, doc, &not_on_disk)?;
    }

    match (previous, previous_doc) {
        (Some(bytes), _) if previous_is_broken => {
            settings_file::keep_broken_copy(path, &bytes)
                .map_err(|e| format!("Failed to keep a copy of the broken settings file: {e}"))?;
            // The backup stays the last good version.
            scrub_copies(path, &not_on_disk)?;
        }
        (Some(_), Some(mut doc)) => {
            blank_secrets(&mut doc, &not_on_disk);
            write_settings_file(&settings_file::backup_path(path), &to_file_bytes(&doc)?)?;
        }
        _ => scrub_copies(path, &not_on_disk)?,
    }
    write_settings_file(path, &raw)
}

/// What the UI shows when settings cannot be read: the cause and where to look.
/// Kept out of `load` so that REST error bodies stay as they were.
pub fn load_error_details(path: &Path, error: &str) -> String {
    let backup = settings_file::backup_path(path);
    let copy = if backup.is_file() {
        backup.display().to_string()
    } else {
        "none yet".to_string()
    };
    format!(
        "{error}\nSettings file: {}\nCopy of the previous version: {copy}",
        path.display()
    )
}

pub fn describe_load_error(app: &tauri::AppHandle, error: String) -> String {
    match settings_path(app) {
        Ok(path) => load_error_details(&path, &error),
        Err(_) => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The screen picks its words by the code, not by the text of the system.
    #[test]
    fn a_failed_write_carries_a_code() {
        use std::io::{Error, ErrorKind};
        let said = |kind| write_error(&Error::from(kind));
        assert!(said(ErrorKind::StorageFull).starts_with("Failed to write settings: [diskFull] "));
        assert!(said(ErrorKind::PermissionDenied)
            .starts_with("Failed to write settings: [noAccess] "));
        assert!(said(ErrorKind::ReadOnlyFilesystem)
            .starts_with("Failed to write settings: [noAccess] "));
        assert!(!said(ErrorKind::Other).contains('['));
    }

    #[test]
    fn load_error_details_name_the_file_and_the_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let without_copy = load_error_details(&path, "boom");
        assert!(without_copy.contains("boom"));
        assert!(without_copy.contains(&path.display().to_string()));
        assert!(without_copy.contains("none yet"));

        let backup = settings_file::backup_path(&path);
        fs::write(&backup, "{}").unwrap();
        assert!(load_error_details(&path, "boom").contains(&backup.display().to_string()));
    }

    #[test]
    fn default_settings_roundtrip_json() {
        let s = AppSettings::default();
        let json = serde_json::to_string(&s).unwrap();
        let back: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(s, back);
    }

    #[test]
    fn missing_recursive_folder_scan_defaults_false() {
        let json = r#"{"outputDir":null,"filenameTemplate":"{title}_{date}.txt","ffmpegPath":null,"ytDlpPath":null,"deleteAudioAfter":true,"apiBaseUrl":"https://api.openai.com/v1","apiModel":"whisper-1","apiKey":"","language":null}"#;
        let s: AppSettings = serde_json::from_str(json).unwrap();
        assert!(!s.recursive_folder_scan);
    }

    #[test]
    fn missing_onboarding_completed_deserializes_true() {
        let json = r#"{"outputDir":null,"filenameTemplate":"{title}_{date}.txt","ffmpegPath":null,"ytDlpPath":null,"deleteAudioAfter":true,"apiBaseUrl":"https://api.openai.com/v1","apiModel":"whisper-1","apiKey":"","language":null,"recursiveFolderScan":false}"#;
        let s: AppSettings = serde_json::from_str(json).unwrap();
        assert!(s.onboarding_completed);
    }

    #[test]
    fn missing_ui_language_defaults_to_auto() {
        let json = r#"{"outputDir":null,"filenameTemplate":"{title}_{date}.txt","ffmpegPath":null,"ytDlpPath":null,"deleteAudioAfter":true,"apiBaseUrl":"https://api.openai.com/v1","apiModel":"whisper-1","apiKey":"","language":null,"recursiveFolderScan":false}"#;
        let s: AppSettings = serde_json::from_str(json).unwrap();
        assert_eq!(s.ui_language, UiLanguage::Auto);
    }

    #[test]
    fn ui_language_roundtrip_uk() {
        let mut s = AppSettings::default();
        s.ui_language = UiLanguage::Uk;
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"uiLanguage\":\"uk\""));
        let back: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.ui_language, UiLanguage::Uk);
    }

    #[test]
    fn missing_api_server_section_defaults_disabled() {
        let json = r#"{"outputDir":null,"filenameTemplate":"{title}_{date}.txt","ffmpegPath":null,"ytDlpPath":null,"deleteAudioAfter":true,"apiBaseUrl":"https://api.openai.com/v1","apiModel":"whisper-1","apiKey":"","language":null}"#;
        let s: AppSettings = serde_json::from_str(json).unwrap();
        assert!(!s.api_server.enabled);
        assert_eq!(s.api_server.port, 8788);
        assert!(s.api_server.bearer_token.is_empty());
    }

    #[test]
    fn vision_mode_defaults_disabled() {
        let s = AppSettings::default();
        assert_eq!(s.vision_mode, VisionMode::Disabled);
        assert_eq!(s.gemini_model, "gemini-2.5-flash");
        assert!(s.gemini_free_tier);
    }

    #[test]
    fn missing_subtitle_fields_use_defaults() {
        let json = r#"{"outputDir":null,"filenameTemplate":"{title}_{date}.txt","ffmpegPath":null,"ytDlpPath":null,"deleteAudioAfter":true,"apiBaseUrl":"https://api.openai.com/v1","apiModel":"whisper-1","apiKey":"","language":null,"recursiveFolderScan":false}"#;
        let s: AppSettings = serde_json::from_str(json).unwrap();
        assert!(!s.use_subtitles_when_available);
        assert_eq!(
            s.subtitle_priority_langs,
            vec!["uk".to_string(), "ru".to_string(), "en".to_string()]
        );
        assert!(!s.keep_srt);
    }

    #[test]
    fn missing_export_webvtt_defaults_false() {
        let json = r#"{"outputDir":null,"filenameTemplate":"{title}_{date}.txt","ffmpegPath":null,"ytDlpPath":null,"deleteAudioAfter":true,"apiBaseUrl":"https://api.openai.com/v1","apiModel":"whisper-1","apiKey":"","language":null}"#;
        let s: AppSettings = serde_json::from_str(json).unwrap();
        assert!(!s.export_webvtt);
    }

    #[test]
    fn export_webvtt_uses_typescript_wire_name() {
        let mut s = AppSettings::default();
        s.export_webvtt = true;
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains(r#""exportWebVtt":true"#));
        let back: AppSettings = serde_json::from_str(&json).unwrap();
        assert!(back.export_webvtt);
    }

    #[test]
    fn missing_label_speakers_defaults_false() {
        let json = r#"{"outputDir":null,"filenameTemplate":"{title}_{date}.txt","ffmpegPath":null,"ytDlpPath":null,"deleteAudioAfter":true,"apiBaseUrl":"https://api.openai.com/v1","apiModel":"whisper-1","apiKey":"","language":null}"#;
        let s: AppSettings = serde_json::from_str(json).unwrap();
        assert!(!s.label_speakers);
    }

    #[test]
    fn label_speakers_effective_requires_explicit_english() {
        assert!(!label_speakers_effective(true, true, None));
        assert!(!label_speakers_effective(true, true, Some("")));
        assert!(!label_speakers_effective(true, true, Some("ru")));
        assert!(!label_speakers_effective(true, true, Some("uk")));
        assert!(!label_speakers_effective(true, false, Some("en")));
        assert!(!label_speakers_effective(false, true, Some("en")));
        assert!(label_speakers_effective(true, true, Some("en")));
        assert!(label_speakers_effective(true, true, Some("EN")));
        assert!(label_speakers_effective(true, true, Some(" en ")));
    }

    #[test]
    fn missing_profile_id_deserializes_custom() {
        let json = r#"{"outputDir":null,"filenameTemplate":"{title}_{date}.txt","ffmpegPath":null,"ytDlpPath":null,"deleteAudioAfter":true,"apiBaseUrl":"https://api.openai.com/v1","apiModel":"whisper-1","apiKey":"","language":null}"#;
        let s: AppSettings = serde_json::from_str(json).unwrap();
        assert_eq!(s.profile_id, "custom");
    }

    #[test]
    fn default_profile_id_is_simple() {
        assert_eq!(AppSettings::default().profile_id, "simple");
        assert!(AppSettings::default().use_subtitles_when_available);
    }

    #[test]
    fn card48_participant_panel_crop_is_on_unless_turned_off() {
        let key = "briefCropParticipantPanel";
        let mut json = serde_json::to_value(AppSettings::default()).unwrap();
        assert_eq!(json[key], true);
        // Settings saved before the setting existed.
        json.as_object_mut().unwrap().remove(key);
        let old: AppSettings = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(serde_json::to_value(old).unwrap()[key], true);
        json[key] = false.into();
        let off: AppSettings = serde_json::from_value(json).unwrap();
        assert_eq!(serde_json::to_value(off).unwrap()[key], false);
    }

    #[test]
    fn brief_model_profile_defaults_fast() {
        let s = AppSettings::default();
        assert_eq!(s.brief_model_profile, BriefModelProfile::Fast);
        assert_eq!(s.brief_model_accurate, "gemini-3.1-flash");
        assert_eq!(s.brief_doc_mode, BriefDocMode::Brief);
    }

    #[test]
    fn effective_brief_model_fast_profile_returns_lite() {
        let mut s = AppSettings::default();
        s.brief_doc_mode = BriefDocMode::Fdd;
        s.brief_model_profile = BriefModelProfile::Fast;
        s.brief_model = "gemini-3.1-flash-lite".to_string();
        s.brief_model_accurate = "gemini-3.1-flash".to_string();
        assert_eq!(s.effective_brief_model(), "gemini-3.1-flash-lite");
    }

    #[test]
    fn effective_brief_model_accurate_fdd_returns_flash() {
        let mut s = AppSettings::default();
        s.brief_doc_mode = BriefDocMode::Fdd;
        s.brief_model_profile = BriefModelProfile::Accurate;
        s.brief_model = "gemini-3.1-flash-lite".to_string();
        s.brief_model_accurate = "gemini-3.1-flash".to_string();
        assert_eq!(s.effective_brief_model(), "gemini-3.1-flash");
    }

    #[test]
    fn effective_brief_model_accurate_brief_mode_uses_fast() {
        let mut s = AppSettings::default();
        s.brief_doc_mode = BriefDocMode::Brief;
        s.brief_model_profile = BriefModelProfile::Accurate;
        s.brief_model = "gemini-3.1-flash-lite".to_string();
        s.brief_model_accurate = "gemini-3.1-flash".to_string();
        // Brief mode always uses the fast model even if accurate profile is set
        assert_eq!(s.effective_brief_model(), "gemini-3.1-flash-lite");
    }

    #[test]
    fn brief_model_profile_roundtrip() {
        let mut s = AppSettings::default();
        s.brief_model_profile = BriefModelProfile::Accurate;
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"briefModelProfile\":\"accurate\""));
        let back: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.brief_model_profile, BriefModelProfile::Accurate);
    }

    #[test]
    fn missing_brief_model_profile_defaults_fast() {
        let json = r#"{"outputDir":null,"filenameTemplate":"{title}_{date}.txt","ffmpegPath":null,"ytDlpPath":null,"deleteAudioAfter":true,"apiBaseUrl":"https://api.openai.com/v1","apiModel":"whisper-1","apiKey":"","language":null}"#;
        let s: AppSettings = serde_json::from_str(json).unwrap();
        assert_eq!(s.brief_model_profile, BriefModelProfile::Fast);
        assert_eq!(s.brief_model_accurate, "gemini-3.1-flash");
    }
}
