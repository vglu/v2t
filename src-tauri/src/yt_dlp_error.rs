//! Error classification for yt-dlp failures.
//!
//! Parses stderr output and assigns a `DownloadFailureKind` so callers can decide
//! whether to retry, surface a hint, or fail immediately.

use serde::Serialize;
use std::time::Duration;

use crate::net_pacing::PacingConfig;

/// Chromium cookie DB lock / app-bound encryption on Windows (yt-dlp #7271 / #10927).
/// Moved here from `pipeline.rs` so `classify` can detect it without a circular import.
pub fn yt_dlp_cookie_db_failure(stderr: &[u8]) -> bool {
    let s = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    s.contains("could not copy") && s.contains("cookie")
        || s.contains("cookie database") && (s.contains("permission denied") || s.contains("failed to decrypt"))
        || s.contains("failed to decrypt with dpapi")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DownloadFailureKind {
    /// HTTP 429 — explicit rate limit.
    RateLimited,
    /// Site rejected this client IP for the post (e.g. TikTok). Not worth retrying.
    IpBlocked,
    /// HTTP 502 / 503 / 504 — server overloaded.
    ServiceUnavailable,
    /// HTTP 403 — session/shield rejection; often clears after a pause.
    Forbidden,
    /// "Unsupported URL" — e.g. TikTok photo posts; no point retrying.
    Unsupported,
    /// 404, private video, removed — permanently gone.
    Unavailable,
    /// The site changed and yt-dlp can no longer read it: yt-dlp is too old.
    ExtractorStale,
    /// YouTube needs a JavaScript runtime (Deno) and yt-dlp found none.
    NoJsRuntime,
    /// Browser cookie DB locked or encrypted; handled separately by existing retry.
    CookieStore,
    /// YouTube asks to confirm that the client is not a bot.
    BotCheck,
    /// The site gives this only to a person who is signed in (age, private, members).
    SignInRequired,
    /// Heartbeat watchdog killed yt-dlp (no output for N seconds).
    Stalled,
    /// Any other non-zero exit code.
    Other,
}

/// The next step for [`DownloadFailureKind::BotCheck`].
pub const BOT_CHECK_HINT: &str = "YouTube asks to confirm that you are not a bot. Choose a browser \
where you are signed in to YouTube (cookies from browser, in Settings), or try again later or from \
another network.";

/// `stderr` without the paths in its lines about cookies: they name the user and
/// the browser profile, and the text goes to the log and to job errors.
pub fn redact_cookie_paths(stderr: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(stderr);
    if !text.to_ascii_lowercase().contains("cookie") {
        return stderr.to_vec();
    }
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        match path_start(body).filter(|_| body.to_ascii_lowercase().contains("cookie")) {
            Some(at) => {
                out.push_str(&body[..at]);
                out.push_str("<path>");
                out.push_str(&line[body.len()..]);
            }
            None => out.push_str(line),
        }
    }
    out.into_bytes()
}

/// Where the first local path of a line begins. The rest of the line is dropped
/// with it: a path may contain spaces. Links are not paths.
fn path_start(line: &str) -> Option<usize> {
    let b = line.as_bytes();
    (0..b.len()).find(|&i| {
        let before = i.checked_sub(1).map(|p| b[p]);
        let next = b.get(i + 1).copied();
        let after_break = matches!(before, None | Some(b' ' | b'"' | b'\'' | b'=' | b'('));
        let drive = b[i].is_ascii_alphabetic()
            && next == Some(b':')
            && matches!(b.get(i + 2), Some(b'\\' | b'/'))
            && !before.is_some_and(|c| c.is_ascii_alphanumeric());
        let network = b[i] == b'\\' && next == Some(b'\\');
        let rooted = after_break
            && ((b[i] == b'/' && next != Some(b'/')) || (b[i] == b'~' && next == Some(b'/')));
        drive || network || rooted
    })
}

/// Classify a yt-dlp failure from its stderr bytes.
pub fn classify(stderr: &[u8]) -> DownloadFailureKind {
    if yt_dlp_cookie_db_failure(stderr) {
        return DownloadFailureKind::CookieStore;
    }

    let text = String::from_utf8_lossy(stderr).to_ascii_lowercase();

    // TikTok (and similar) IP bans: further attempts on the same post are pointless.
    if text.contains("ip address is blocked")
        || text.contains("your ip address is blocked")
        || text.contains("blocked from accessing this post")
    {
        return DownloadFailureKind::IpBlocked;
    }
    // "…confirm you’re not a bot", with a typographic or a plain apostrophe.
    if text.contains("sign in to confirm you") && text.contains("not a bot") {
        return DownloadFailureKind::BotCheck;
    }
    // Only what stopped the run counts below, not what yt-dlp warned about on the way.
    let errors: String = text
        .lines()
        .filter(|line| line.trim_start().starts_with("error:"))
        .collect::<Vec<_>>()
        .join("\n");
    if text.contains("http error 429") || says_rate_limited(&errors) {
        return DownloadFailureKind::RateLimited;
    }
    if asks_to_sign_in(&errors) {
        return DownloadFailureKind::SignInRequired;
    }
    if text.contains("http error 503")
        || text.contains("http error 502")
        || text.contains("http error 504")
    {
        return DownloadFailureKind::ServiceUnavailable;
    }
    if text.contains("http error 403") {
        return DownloadFailureKind::Forbidden;
    }
    // yt-dlp warns about the runtime on every run without Deno.
    let no_runtime = text.contains("no supported javascript runtime");
    // Without a runtime the signature cannot be solved: a newer yt-dlp would not help.
    if no_runtime && youtube_error(&text, &SIGNATURE_MARKS) {
        return DownloadFailureKind::NoJsRuntime;
    }
    if text.contains("unable to extract universal data for rehydration") || youtube_changed(&text) {
        return DownloadFailureKind::ExtractorStale;
    }
    if text.contains("unsupported url") {
        return DownloadFailureKind::Unsupported;
    }
    if text.contains("http error 404")
        || text.contains("video not available")
        || text.contains("this video is private")
        || text.contains("video is unavailable")
        || errors.contains("video unavailable")
        || text.contains("this video has been removed")
    {
        return DownloadFailureKind::Unavailable;
    }
    // Last: the warning is the reason only when no error line names another one.
    if no_runtime && !says_offline(&errors) {
        return DownloadFailureKind::NoJsRuntime;
    }

    DownloadFailureKind::Other
}

const SIGNATURE_MARKS: [&str; 2] = ["signature extraction failed", "nsig extraction failed"];

/// The site tells this client to slow down. Text in lower case, here and below; the sign-in check
/// (`youtube_signin`) reads the same words.
pub(crate) fn says_rate_limited(text: &str) -> bool {
    text.contains("rate-limited")
}

pub(crate) fn asks_to_sign_in(text: &str) -> bool {
    ["sign in to confirm your age", "login required", "registered users", "private video. sign in"]
        .iter()
        .any(|mark| text.contains(mark))
}

pub(crate) fn says_offline(text: &str) -> bool {
    [
        "getaddrinfo failed",
        "name resolution",
        "name or service not known",
        "failed to resolve",
        "network is unreachable",
        "connection refused",
        "timed out",
    ]
    .iter()
    .any(|mark| text.contains(mark))
}

/// An error line of the reader of a YouTube video (not of a playlist page) with one of `marks`.
fn youtube_error(lowercase_stderr: &str, marks: &[&str]) -> bool {
    lowercase_stderr.lines().any(|line| {
        let line = line.trim_start();
        line.starts_with("error: [youtube")
            && !line.starts_with("error: [youtube:tab]")
            && marks.iter().any(|mark| line.contains(mark))
    })
}

/// An error line of the YouTube reader saying it no longer understands the page.
fn youtube_changed(lowercase_stderr: &str) -> bool {
    if youtube_error(lowercase_stderr, &SIGNATURE_MARKS) {
        return true;
    }
    // A consent or "unusual traffic" page has no player data either: that is not a stale reader.
    let stub = ["consent.youtube.com", "consent page", "before you continue", "unusual traffic", "captcha"]
        .iter()
        .any(|mark| lowercase_stderr.contains(mark));
    lowercase_stderr.lines().any(|line| {
        let page_data = line.contains("initial player response") || line.contains("initial data");
        !(stub && page_data) && youtube_error(line, &["unable to extract"])
    })
}

/// Classify a Rust-level error string returned by the yt-dlp runner (not stderr).
/// Used to detect stalled downloads that `classify(stderr)` cannot see.
pub fn classify_runner_error(err: &str) -> DownloadFailureKind {
    if err.starts_with("yt-dlp stalled (no output for ") {
        DownloadFailureKind::Stalled
    } else {
        DownloadFailureKind::Other
    }
}

impl DownloadFailureKind {
    /// Whether it makes sense to pause and retry after this error.
    pub fn is_retryable(self) -> bool {
        matches!(
            self,
            DownloadFailureKind::RateLimited
                | DownloadFailureKind::ServiceUnavailable
                | DownloadFailureKind::Forbidden
                | DownloadFailureKind::Stalled
        )
    }

    /// Permanent for this URL right now — do not fall through to another yt-dlp stage.
    pub fn is_fatal_for_url(self) -> bool {
        matches!(
            self,
            DownloadFailureKind::IpBlocked
                | DownloadFailureKind::BotCheck
                | DownloadFailureKind::SignInRequired
                | DownloadFailureKind::Unsupported
                | DownloadFailureKind::Unavailable
        )
    }

    /// Exponential backoff duration before retry attempt `attempt` (1-based).
    /// Formula: `backoff_base * 2^(attempt-1)`, capped at `backoff_max`.
    pub fn backoff(self, attempt: u32, cfg: &PacingConfig) -> Duration {
        let base_ms = cfg.backoff_base.as_millis() as u64;
        let shift = attempt.saturating_sub(1);
        let multiplied = base_ms.saturating_mul(1u64 << shift.min(62));
        let capped = multiplied.min(cfg.backoff_max.as_millis() as u64);
        Duration::from_millis(capped)
    }

    /// Short camelCase tag for embedding in error messages.
    pub fn label(self) -> &'static str {
        match self {
            DownloadFailureKind::RateLimited => "rateLimited",
            DownloadFailureKind::IpBlocked => "ipBlocked",
            DownloadFailureKind::ServiceUnavailable => "serviceUnavailable",
            DownloadFailureKind::Forbidden => "forbidden",
            DownloadFailureKind::Unsupported => "unsupported",
            DownloadFailureKind::Unavailable => "unavailable",
            DownloadFailureKind::ExtractorStale => "extractorStale",
            DownloadFailureKind::NoJsRuntime => "noJsRuntime",
            DownloadFailureKind::CookieStore => "cookieStore",
            DownloadFailureKind::BotCheck => "botCheck",
            DownloadFailureKind::SignInRequired => "signInRequired",
            DownloadFailureKind::Stalled => "stalled",
            DownloadFailureKind::Other => "other",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> PacingConfig {
        PacingConfig {
            min_interval: Duration::from_millis(100),
            jitter: Duration::ZERO,
            cooldown_on_429: Duration::from_millis(60_000),
            backoff_base: Duration::from_millis(5_000),
            backoff_max: Duration::from_millis(120_000),
            max_attempts: 4,
        }
    }

    #[test]
    fn classify_rate_limited() {
        let kind = classify(b"ERROR: HTTP Error 429: Too Many Requests");
        assert_eq!(kind, DownloadFailureKind::RateLimited);
        assert!(kind.is_retryable());
    }

    #[test]
    fn classify_tiktok_ip_blocked_is_fatal_not_retryable() {
        let kind = classify(
            b"ERROR: [TikTok] 7624508884811582728: Your IP address is blocked from accessing this post",
        );
        assert_eq!(kind, DownloadFailureKind::IpBlocked);
        assert!(!kind.is_retryable());
        assert!(kind.is_fatal_for_url());
    }

    #[test]
    fn classify_service_unavailable_503() {
        let kind = classify(b"ERROR: HTTP Error 503: Service Unavailable");
        assert_eq!(kind, DownloadFailureKind::ServiceUnavailable);
        assert!(kind.is_retryable());
    }

    #[test]
    fn classify_forbidden_403() {
        let kind = classify(b"ERROR: HTTP Error 403: Forbidden");
        assert_eq!(kind, DownloadFailureKind::Forbidden);
        assert!(kind.is_retryable());
    }

    #[test]
    fn classify_unsupported_url() {
        let kind = classify(b"ERROR: Unsupported URL: https://www.tiktok.com/@user/photo/1234");
        assert_eq!(kind, DownloadFailureKind::Unsupported);
        assert!(!kind.is_retryable());
    }

    #[test]
    fn classify_extractor_stale() {
        let kind = classify(
            b"ERROR: Unable to extract universal data for rehydration",
        );
        assert_eq!(kind, DownloadFailureKind::ExtractorStale);
        assert!(!kind.is_retryable());
    }

    #[test]
    fn classify_a_changed_youtube_as_a_stale_extractor() {
        for line in [
            "ERROR: [youtube] x: Unable to extract initial player response",
            "ERROR: [youtube] x: Signature extraction failed: some change",
            "ERROR: [youtube] x: nsig extraction failed",
        ] {
            assert_eq!(classify(line.as_bytes()), DownloadFailureKind::ExtractorStale, "{line}");
        }
        // A warning that did not stop the download is not the reason of another failure.
        assert_eq!(
            classify(b"WARNING: [youtube] x: nsig extraction failed\nERROR: disk"),
            DownloadFailureKind::Other
        );
    }

    #[test]
    fn classify_no_js_runtime() {
        let warning = "WARNING: [youtube] No supported JavaScript runtime could be found.\n";
        let kind = classify(format!("{warning}ERROR: Requested format is not available").as_bytes());
        assert_eq!(kind, DownloadFailureKind::NoJsRuntime);
        assert_eq!(kind.label(), "noJsRuntime");
        assert!(!kind.is_retryable());
        // The refusals of a site keep their own codes: no component would solve them.
        for (line, expected) in [
            ("ERROR: HTTP Error 429", DownloadFailureKind::RateLimited),
            ("ERROR: Sign in to confirm you're not a bot", DownloadFailureKind::BotCheck),
            ("ERROR: This video is private", DownloadFailureKind::Unavailable),
        ] {
            assert_eq!(classify(format!("{warning}{line}").as_bytes()), expected);
        }
    }

    const NO_RUNTIME: &str = "WARNING: [youtube] No supported JavaScript runtime could be found.\n";

    fn warned(line: &str) -> &'static str {
        classify(format!("{NO_RUNTIME}{line}").as_bytes()).label()
    }

    /// yt-dlp prints the warning on every run without Deno: it must not hide the real refusal.
    #[test]
    fn a_refusal_beats_the_warning_about_the_runtime() {
        for line in [
            "ERROR: [youtube] x: Sign in to confirm your age",
            "ERROR: [youtube] x: Private video. Sign in if you've been granted access to this video",
            "ERROR: [Instagram] x: login required",
            "ERROR: [youtube] x: This video is only available to registered users",
        ] {
            assert_eq!(warned(line), "signInRequired", "{line}");
        }
        assert_eq!(
            warned("ERROR: [youtube] x: The current session has been rate-limited by YouTube"),
            "rateLimited"
        );
        assert_eq!(warned("ERROR: [youtube] x: Video unavailable"), "unavailable");
        assert_eq!(
            warned("ERROR: Unable to download webpage: <urlopen error getaddrinfo failed>"),
            "other"
        );
    }

    /// The warning says yt-dlp found no runtime: without one the signature cannot be solved.
    #[test]
    fn a_signature_failure_without_a_runtime_asks_for_the_runtime() {
        let line = "ERROR: [youtube] x: nsig extraction failed";
        assert_eq!(warned(line), "noJsRuntime");
        assert_eq!(classify(line.as_bytes()).label(), "extractorStale");
    }

    #[test]
    fn a_playlist_page_or_a_consent_page_is_not_a_stale_downloader() {
        for stderr in [
            "ERROR: [youtube:tab] PL1: Unable to extract yt initial data",
            "WARNING: [youtube] redirected to consent.youtube.com\nERROR: [youtube] x: Unable to extract initial player response",
            "WARNING: [youtube] x: Our systems have detected unusual traffic\nERROR: [youtube] x: Unable to extract yt initial data",
        ] {
            assert_ne!(classify(stderr.as_bytes()).label(), "extractorStale", "{stderr}");
        }
    }

    #[test]
    fn classify_stalled_via_runner_error() {
        let kind = classify_runner_error("yt-dlp stalled (no output for 120s) — network issue");
        assert_eq!(kind, DownloadFailureKind::Stalled);
        assert!(kind.is_retryable());
        assert_eq!(
            classify_runner_error("Failed to spawn process: stalled-executable not found"),
            DownloadFailureKind::Other
        );
    }

    #[test]
    fn classify_cookie_db_failure() {
        let kind = classify(b"ERROR: Could not copy Chrome cookie database");
        assert_eq!(kind, DownloadFailureKind::CookieStore);
        assert!(!kind.is_retryable());
    }

    #[test]
    fn classify_other_for_unknown_error() {
        let kind = classify(b"ERROR: Some unknown yt-dlp failure");
        assert_eq!(kind, DownloadFailureKind::Other);
        assert!(!kind.is_retryable());
    }

    #[test]
    fn backoff_exponential_growth() {
        let c = cfg();
        // attempt 1: 5000ms
        assert_eq!(
            DownloadFailureKind::RateLimited.backoff(1, &c),
            Duration::from_millis(5_000)
        );
        // attempt 2: 10000ms
        assert_eq!(
            DownloadFailureKind::RateLimited.backoff(2, &c),
            Duration::from_millis(10_000)
        );
        // attempt 3: 20000ms
        assert_eq!(
            DownloadFailureKind::RateLimited.backoff(3, &c),
            Duration::from_millis(20_000)
        );
    }

    #[test]
    fn backoff_caps_at_max() {
        let c = cfg(); // backoff_max = 120_000ms
        // attempt 5: 5000 * 16 = 80000ms, still under cap
        assert_eq!(
            DownloadFailureKind::RateLimited.backoff(5, &c),
            Duration::from_millis(80_000)
        );
        // attempt 6: 5000 * 32 = 160000ms → capped at 120000ms
        assert_eq!(
            DownloadFailureKind::RateLimited.backoff(6, &c),
            Duration::from_millis(120_000)
        );
    }

    #[test]
    fn labels_are_camel_case() {
        assert_eq!(DownloadFailureKind::RateLimited.label(), "rateLimited");
        assert_eq!(DownloadFailureKind::IpBlocked.label(), "ipBlocked");
        assert_eq!(DownloadFailureKind::ServiceUnavailable.label(), "serviceUnavailable");
        assert_eq!(DownloadFailureKind::ExtractorStale.label(), "extractorStale");
        assert_eq!(DownloadFailureKind::CookieStore.label(), "cookieStore");
    }
}
