//! "Sign in to YouTube": which browser profiles exist, and whether the chosen one
//! lets yt-dlp through (card 80).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::settings::CookiesFromBrowser;
use crate::yt_dlp_args::{YtDlpArgs, YtDlpConfigFiles};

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

/// Profiles of one named browser. `data_dir` says where that browser keeps its
/// data and is asked only for a browser that was named.
pub fn discover_profiles(
    _browser: CookiesFromBrowser,
    _data_dir: impl FnOnce(CookiesFromBrowser) -> Option<PathBuf>,
) -> Result<BrowserDiscovery, String> {
    let _: Option<&Path> = None;
    Err("not implemented".to_string())
}

pub fn classify_signin(_success: bool, _stderr: &[u8]) -> SignInResult {
    SignInResult::Unknown
}

/// Command line of the check.
pub(crate) fn build_check_args(
    _cookies: Option<&str>,
    _js_runtimes: Option<&str>,
    config_files: YtDlpConfigFiles,
) -> YtDlpArgs {
    YtDlpArgs::for_source(Vec::new(), config_files, "")
}

pub(crate) async fn run_check(
    _yt_dlp: &Path,
    _args: &YtDlpArgs,
    _timeout: Duration,
    _cancel: &CancellationToken,
) -> Result<SignInResult, String> {
    Err("not implemented".to_string())
}
