//! "Sign in to YouTube": which browser profiles exist, and whether the chosen one
//! lets yt-dlp through (card 80).
//!
//! Nothing here reads cookies: yt-dlp does, for the browser the user named. What
//! this module opens itself is the list of profiles of that one browser.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::pipeline::{self, JOB_CANCELLED_MSG};
use crate::settings::{is_usable_profile, AppSettings, CookiesFromBrowser};
use crate::yt_dlp_args::{YtDlpArgs, YtDlpConfigFiles};
use crate::yt_dlp_error::{self, DownloadFailureKind};

/// A public video that has been there since 2005.
const CHECK_URL: &str = "https://www.youtube.com/watch?v=jNQXAC9IVRw";
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserProfile {
    /// What goes after `browser:` for yt-dlp.
    pub id: String,
    /// What the browser calls the profile.
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserDiscovery {
    pub found: bool,
    pub profiles: Vec<BrowserProfile>,
}

impl BrowserDiscovery {
    fn not_found() -> Self {
        Self {
            found: false,
            profiles: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SignInResult {
    Ok,
    BrowserNotFound,
    CookieStoreLocked,
    RateLimited,
    BotCheck,
    NotSignedIn,
    YtdlpOutdated,
    Offline,
    /// A failure none of the others describes.
    Unknown,
}

/// The one check that can be running; starting another or cancelling ends it.
#[derive(Default)]
pub struct RunningCheck(Mutex<CancellationToken>);

impl RunningCheck {
    pub fn start(&self) -> CancellationToken {
        let mut current = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        current.cancel();
        *current = CancellationToken::new();
        current.clone()
    }

    pub fn cancel(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).cancel();
    }
}

/// Where the browser keeps the list of its profiles on this computer.
pub fn browser_data_dir(browser: CookiesFromBrowser) -> Option<PathBuf> {
    use CookiesFromBrowser::{Auto, Brave, Chrome, Disabled, Edge, Firefox};
    let (variable, below): (&str, &str) = if cfg!(target_os = "windows") {
        match browser {
            Firefox => ("APPDATA", "Mozilla/Firefox"),
            Chrome => ("LOCALAPPDATA", "Google/Chrome/User Data"),
            Edge => ("LOCALAPPDATA", "Microsoft/Edge/User Data"),
            Brave => ("LOCALAPPDATA", "BraveSoftware/Brave-Browser/User Data"),
            Auto | Disabled => return None,
        }
    } else if cfg!(target_os = "macos") {
        match browser {
            Firefox => ("HOME", "Library/Application Support/Firefox"),
            Chrome => ("HOME", "Library/Application Support/Google/Chrome"),
            Edge => ("HOME", "Library/Application Support/Microsoft Edge"),
            Brave => ("HOME", "Library/Application Support/BraveSoftware/Brave-Browser"),
            Auto | Disabled => return None,
        }
    } else {
        match browser {
            Firefox => ("HOME", ".mozilla/firefox"),
            Chrome => ("HOME", ".config/google-chrome"),
            Edge => ("HOME", ".config/microsoft-edge"),
            Brave => ("HOME", ".config/BraveSoftware/Brave-Browser"),
            Auto | Disabled => return None,
        }
    };
    std::env::var_os(variable).map(|root| PathBuf::from(root).join(below))
}

/// Profiles of one named browser. `data_dir` says where that browser keeps its
/// data and is asked only for a browser that was named.
pub fn discover_profiles(
    browser: CookiesFromBrowser,
    data_dir: impl FnOnce(CookiesFromBrowser) -> Option<PathBuf>,
) -> Result<BrowserDiscovery, String> {
    if browser.yt_dlp_arg().is_none() {
        return Err("Name a browser to look for".to_string());
    }
    let Some(dir) = data_dir(browser.clone()) else {
        return Ok(BrowserDiscovery::not_found());
    };
    let profiles = if browser == CookiesFromBrowser::Firefox {
        read_list(&dir.join("profiles.ini"))?.map(|text| firefox_profiles(&text))
    } else {
        // `Local State` is the browser's list of profiles; only names are taken.
        read_list(&dir.join("Local State"))?.map(|text| chromium_profiles(&text))
    };
    Ok(match profiles {
        Some(profiles) => BrowserDiscovery {
            found: true,
            profiles,
        },
        None => BrowserDiscovery::not_found(),
    })
}

/// A profile chosen in the settings must be one the browser lists. Nothing is
/// read without a browser and a profile. The error names neither.
pub(crate) fn check_profile_is_listed(
    settings: &AppSettings,
    data_dir: impl FnOnce(CookiesFromBrowser) -> Option<PathBuf>,
) -> Result<(), String> {
    settings.check_cookies_profile()?;
    let browser = &settings.cookies_from_browser;
    let (Some(_), Some(profile)) = (browser.yt_dlp_arg(), settings.chosen_profile()) else {
        return Ok(());
    };
    let found = discover_profiles(browser.clone(), data_dir)?;
    if found.profiles.iter().any(|p| p.id == profile) {
        Ok(())
    } else {
        Err("The browser does not list the chosen profile. Choose the profile again in \
             Settings."
            .to_string())
    }
}

/// `None` when there is no such file. The error names no path.
fn read_list(path: &Path) -> Result<Option<String>, String> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Could not read the browser's list of profiles: {}", e.kind())),
    }
}

/// `[ProfileN]` sections of `profiles.ini`. A profile kept outside the browser's
/// own folder (`IsRelative=0`) is left out: only its full path would name it.
fn firefox_profiles(ini: &str) -> Vec<BrowserProfile> {
    #[derive(Default)]
    struct Section<'a> {
        name: Option<&'a str>,
        path: Option<&'a str>,
        relative: bool,
    }
    fn finish(section: Option<Section>, out: &mut Vec<BrowserProfile>) {
        let Some(Section {
            name,
            path: Some(path),
            relative: true,
        }) = section
        else {
            return;
        };
        let id = path.rsplit(['/', '\\']).next().unwrap_or_default();
        if !id.is_empty() && is_usable_profile(id) {
            out.push(BrowserProfile {
                id: id.to_string(),
                name: name.unwrap_or(id).to_string(),
            });
        }
    }

    let mut out = Vec::new();
    let mut section: Option<Section> = None;
    for line in ini.lines().map(str::trim) {
        if let Some(title) = line.strip_prefix('[') {
            finish(section.take(), &mut out);
            section = title.starts_with("Profile").then(Section::default);
        } else if let (Some(section), Some((key, value))) = (section.as_mut(), line.split_once('=')) {
            match key.trim() {
                "Name" => section.name = Some(value.trim()),
                "Path" => section.path = Some(value.trim()),
                "IsRelative" => section.relative = value.trim() == "1",
                _ => {}
            }
        }
    }
    finish(section, &mut out);
    out
}

/// `profile.info_cache` of `Local State`: folder name → what the browser shows.
fn chromium_profiles(local_state: &str) -> Vec<BrowserProfile> {
    let Ok(doc) = serde_json::from_str::<Value>(local_state) else {
        return Vec::new();
    };
    let Some(cache) = doc.pointer("/profile/info_cache").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut out: Vec<BrowserProfile> = cache
        .iter()
        .filter(|(id, _)| is_usable_profile(id))
        .map(|(id, entry)| BrowserProfile {
            id: id.clone(),
            name: entry
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(id)
                .to_string(),
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// What the check's exit status and stderr say.
pub fn classify_signin(success: bool, stderr: &[u8]) -> SignInResult {
    let text = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    let has = |needle: &str| text.contains(needle);
    // yt-dlp goes on without a session it cannot use, so this comes with success.
    if has("cookies are no longer valid") {
        return SignInResult::NotSignedIn;
    }
    if success {
        return SignInResult::Ok;
    }
    if has("could not find") && has("cookies database") || has("unsupported browser") {
        return SignInResult::BrowserNotFound;
    }
    if yt_dlp_error::yt_dlp_cookie_db_failure(stderr) || has("database is locked") {
        return SignInResult::CookieStoreLocked;
    }
    match yt_dlp_error::classify(stderr) {
        DownloadFailureKind::BotCheck => return SignInResult::BotCheck,
        DownloadFailureKind::RateLimited => return SignInResult::RateLimited,
        _ => {}
    }
    if yt_dlp_error::says_rate_limited(&text) {
        SignInResult::RateLimited
    } else if yt_dlp_error::asks_to_sign_in(&text) {
        SignInResult::NotSignedIn
    } else if yt_dlp_error::says_offline(&text) {
        SignInResult::Offline
    } else if [
        "unable to extract",
        "failed to extract",
        "signature extraction failed",
        "nsig extraction failed",
        "confirm you are on the latest version",
    ]
    .into_iter()
    .any(has)
    {
        SignInResult::YtdlpOutdated
    } else {
        SignInResult::Unknown
    }
}

/// Command line of the check: one public video, nothing downloaded.
pub(crate) fn build_check_args(
    cookies: Option<&str>,
    js_runtimes: Option<&str>,
    config_files: YtDlpConfigFiles,
) -> YtDlpArgs {
    let mut args: Vec<String> = Vec::new();
    if let Some(b) = cookies.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--cookies-from-browser".into());
        args.push(b.to_string());
    }
    if let Some(j) = js_runtimes.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--js-runtimes".into());
        args.push(j.to_string());
    }
    args.extend(
        ["--skip-download", "--no-playlist", "--print", "id", "--encoding", "utf-8"]
            .map(String::from),
    );
    YtDlpArgs::for_source(args, config_files, CHECK_URL)
}

/// The check as a download would run it: the same sign-in and the same JavaScript runtime.
pub(crate) fn check_args(settings: &crate::settings::AppSettings) -> YtDlpArgs {
    build_check_args(
        settings.cookies_arg().as_deref(),
        crate::components::js_runtimes_arg(settings.yt_dlp_js_runtimes.as_deref()).as_deref(),
        settings.yt_dlp_config_files(),
    )
}

/// Only the reason leaves this function: the output of yt-dlp may name paths.
pub(crate) async fn run_check(
    yt_dlp: &Path,
    args: &YtDlpArgs,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<SignInResult, String> {
    if cancel.is_cancelled() {
        return Err(JOB_CANCELLED_MSG.to_string());
    }
    match pipeline::run_yt_dlp_with_timeout(yt_dlp, args, timeout, cancel).await {
        Ok(out) => Ok(classify_signin(out.status.success(), &out.stderr)),
        // No answer within the time given.
        Err(e) if e.starts_with("Process timed out") => Ok(SignInResult::Offline),
        Err(e) => Err(e),
    }
}
