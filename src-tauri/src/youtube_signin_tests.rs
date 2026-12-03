//! Card 80: browser cookies only by explicit choice, profiles, the check and the
//! errors. No browser of this computer is read and nothing reaches the network:
//! browser data is made up in temporary folders and yt-dlp is a script.

use std::fs;
use std::path::{Path, PathBuf};

use crate::settings::{load_from, AppSettings, CookiesFromBrowser, SecretSlot, SecretStore};
use crate::youtube_signin::{
    build_check_args, check_profile_is_listed, classify_signin, discover_profiles, BrowserProfile,
    SignInResult,
};
use crate::yt_dlp_args::{YtDlpArgs, YtDlpConfigFiles};
use crate::yt_dlp_error::{self, DownloadFailureKind};

const CONFIG: YtDlpConfigFiles = YtDlpConfigFiles::Ignore;
const URL: &str = "https://www.youtube.com/watch?v=made-up";

struct NoSecrets;
impl SecretStore for NoSecrets {
    fn get(&self, _: SecretSlot) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn set(&self, _: SecretSlot, _: &str) -> Result<(), String> {
        Ok(())
    }
}

/// Every command line of the application for a source that may carry cookies.
fn all_args(cookies: Option<&str>) -> Vec<YtDlpArgs> {
    vec![
        crate::pipeline::build_yt_dlp_download_args(
            URL, "t", None, cookies, true, None, None, None, CONFIG,
        ),
        crate::pipeline::build_yt_dlp_video_args(URL, "o.mp4", "b", None, cookies, CONFIG),
        crate::subs::build_probe_args(URL, cookies, None, CONFIG),
        crate::subs::build_srt_args(URL, "uk", "t", cookies, None, CONFIG),
        crate::media_info::build_info_args(URL, cookies, None, CONFIG),
        crate::yt_dlp_metadata::build_metadata_args(URL, cookies, None, CONFIG),
        build_check_args(cookies, None, CONFIG),
    ]
}

fn cookies_value(args: &[String]) -> Option<&str> {
    args.windows(2)
        .find(|w| w[0] == "--cookies-from-browser")
        .map(|w| w[1].as_str())
}

/// Settings as they are loaded from a file with this `cookiesFromBrowser`
/// (`None`: a file without the field).
fn loaded_with(stored: Option<&str>) -> AppSettings {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut doc = serde_json::to_value(AppSettings::default()).unwrap();
    let fields = doc.as_object_mut().unwrap();
    match stored {
        Some(value) => fields.insert("cookiesFromBrowser".into(), value.into()),
        None => fields.remove("cookiesFromBrowser"),
    };
    fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
    load_from(&path, &NoSecrets).unwrap()
}

fn wire(settings: &AppSettings) -> serde_json::Value {
    serde_json::to_value(settings).unwrap()
}

#[test]
fn no_command_line_carries_cookies_without_a_choice() {
    let dir = tempfile::tempdir().unwrap();
    let missing = load_from(&dir.path().join("settings.json"), &NoSecrets).unwrap();
    let auto = AppSettings {
        cookies_from_browser: CookiesFromBrowser::Auto,
        ..AppSettings::default()
    };
    for (what, settings) in [
        ("default", AppSettings::default()),
        ("new installation", missing),
        ("auto in memory", auto),
        ("auto in the file", loaded_with(Some("auto"))),
        ("file without the field", loaded_with(None)),
        ("none", loaded_with(Some("none"))),
    ] {
        let cookies = settings.cookies_arg();
        assert_eq!(cookies, None, "{what}");
        for args in all_args(cookies.as_deref()) {
            assert!(cookies_value(&args).is_none(), "{what}: {:?}", &args[..]);
        }
    }
}

#[test]
fn a_saved_auto_becomes_none_with_a_notice() {
    for stored in [Some("auto"), None] {
        let settings = wire(&loaded_with(stored));
        assert_eq!(settings["cookiesFromBrowser"], "none", "{stored:?}");
        assert_eq!(settings["cookiesAutoNotice"], true, "{stored:?}");
    }
    for stored in ["none", "firefox", "edge"] {
        let settings = wire(&loaded_with(Some(stored)));
        assert_eq!(settings["cookiesFromBrowser"], stored);
        assert!(settings.get("cookiesAutoNotice").is_none(), "{stored}");
    }
    let dir = tempfile::tempdir().unwrap();
    let new = load_from(&dir.path().join("settings.json"), &NoSecrets).unwrap();
    assert!(wire(&new).get("cookiesAutoNotice").is_none());
    assert_eq!(wire(&new)["cookiesFromBrowser"], "none");
}

#[test]
fn an_acknowledged_notice_does_not_return() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut doc = serde_json::to_value(AppSettings::default()).unwrap();
    doc["cookiesFromBrowser"] = "auto".into();
    fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();

    // Not acknowledged yet: still there after a save of something else.
    let loaded = load_from(&path, &NoSecrets).unwrap();
    crate::settings::save_to(&path, &NoSecrets, &loaded).unwrap();
    let again = load_from(&path, &NoSecrets).unwrap();
    assert_eq!(wire(&again)["cookiesAutoNotice"], true);

    let mut acknowledged = wire(&again);
    acknowledged.as_object_mut().unwrap().remove("cookiesAutoNotice");
    let acknowledged: AppSettings = serde_json::from_value(acknowledged).unwrap();
    crate::settings::save_to(&path, &NoSecrets, &acknowledged).unwrap();

    let last = load_from(&path, &NoSecrets).unwrap();
    assert!(wire(&last).get("cookiesAutoNotice").is_none());
}

fn chosen(browser: &str, profile: &str) -> AppSettings {
    let mut doc = serde_json::to_value(AppSettings::default()).unwrap();
    doc["cookiesFromBrowser"] = browser.into();
    doc["cookiesProfile"] = profile.into();
    serde_json::from_value(doc).unwrap()
}

#[test]
fn a_chosen_browser_and_profile_reach_every_command_line() {
    for (profile, expected) in [
        ("abc123.default-release", "firefox:abc123.default-release"),
        ("  Profile 1  ", "firefox:Profile 1"),
        ("", "firefox"),
        ("   ", "firefox"),
    ] {
        let settings = chosen("firefox", profile);
        assert_eq!(settings.check_cookies_profile(), Ok(()), "{profile:?}");
        let cookies = settings.cookies_arg();
        assert_eq!(cookies.as_deref(), Some(expected), "{profile:?}");
        for args in all_args(cookies.as_deref()) {
            assert_eq!(cookies_value(&args), Some(expected), "{:?}", &args[..]);
        }
    }
    // A profile without a browser reads nothing.
    assert_eq!(chosen("none", "Profile 1").cookies_arg(), None);
}

#[test]
fn an_unusable_profile_is_refused_and_reads_nothing() {
    for profile in ["-x", "..", "../other", "a/../b", "a\\..\\b", "a::container", "a\nb"] {
        let settings = chosen("firefox", profile);
        assert!(settings.check_cookies_profile().is_err(), "{profile:?}");
        // Not the default profile instead of the one asked for.
        assert_eq!(settings.cookies_arg(), None, "{profile:?}");
    }
}

/// A profile is the plain name the discovery lists, never a path: yt-dlp would
/// take a path as the place to read a cookie database from.
#[test]
fn a_profile_that_names_a_path_is_refused() {
    for profile in [
        "C:\\made-up\\profile",
        "C:/made-up/profile",
        "C:",
        "d:profile",
        "\\\\host\\share\\profile",
        "//host/share/profile",
        "\\made-up",
        "/home/made-up",
        "Profiles/abc.default",
        "Profiles\\abc.default",
        "-x",
        ":x",
        "a:b",
        ".",
        "..",
    ] {
        let settings = chosen("firefox", profile);
        assert!(settings.check_cookies_profile().is_err(), "{profile:?}");
        assert_eq!(settings.cookies_arg(), None, "{profile:?}");
    }
}

#[test]
fn only_a_profile_the_discovery_lists_passes() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("profiles.ini"),
        "[Profile0]\nName=default\nIsRelative=1\nPath=Profiles/abc.default\n",
    )
    .unwrap();
    let check = |profile: &str| {
        check_profile_is_listed(&chosen("firefox", profile), |_| {
            Some(dir.path().to_path_buf())
        })
    };
    assert_eq!(check("abc.default"), Ok(()));
    assert_eq!(check("  abc.default  "), Ok(()));
    for other in ["xyz.default", "Profiles/abc.default", "C:\\made-up"] {
        let refused = check(other).unwrap_err();
        assert!(!refused.contains(other), "{refused}");
    }
    // Without a profile, or without a browser, no list is read.
    for settings in [chosen("firefox", "  "), chosen("none", "abc.default")] {
        let result = check_profile_is_listed(&settings, |_| -> Option<PathBuf> {
            panic!("looked for browser data")
        });
        assert_eq!(result, Ok(()));
    }
    // A browser that is not there lists nothing.
    assert!(check_profile_is_listed(&chosen("firefox", "abc.default"), |_| None).is_err());
}

#[test]
fn every_request_takes_the_choice_from_one_place() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for entry in fs::read_dir(src).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !name.ends_with(".rs") || name.ends_with("_tests.rs") || name == "settings.rs" {
            continue;
        }
        let text: String = fs::read_to_string(&path)
            .unwrap()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        assert!(!text.contains("cookies_from_browser.yt_dlp_arg"), "{name}");
    }
}

// ── Profiles ────────────────────────────────────────────────────────────────

fn profile(id: &str, name: &str) -> BrowserProfile {
    BrowserProfile {
        id: id.into(),
        name: name.into(),
    }
}

fn discover(browser: CookiesFromBrowser, dir: &Path) -> crate::youtube_signin::BrowserDiscovery {
    discover_profiles(browser, |_| Some(dir.to_path_buf())).unwrap()
}

#[test]
fn nothing_is_read_unless_a_browser_is_named() {
    for browser in [CookiesFromBrowser::Auto, CookiesFromBrowser::Disabled] {
        let result = discover_profiles(browser.clone(), |_| -> Option<PathBuf> {
            panic!("looked for browser data of {browser:?}")
        });
        assert!(result.is_err(), "{browser:?}");
    }
}

#[test]
fn firefox_profiles_come_from_profiles_ini() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("profiles.ini"),
        "[Install4F96D1932A9F858E]\r\nDefault=Profiles/abc.default-release\r\n\r\n\
         [Profile1]\r\nName=default\r\nIsRelative=1\r\nPath=Profiles/xyz.default\r\n\r\n\
         [Profile0]\r\nName=default-release\r\nIsRelative=1\r\nPath=Profiles/abc.default-release\r\n\r\n\
         ; a profile kept elsewhere is not listed: its id would be a path\r\n\
         [Profile2]\r\nName=elsewhere\r\nIsRelative=0\r\nPath=D:\\made-up\\profile\r\n\r\n\
         [General]\r\nStartWithLastProfile=1\r\n",
    )
    .unwrap();

    let found = discover(CookiesFromBrowser::Firefox, dir.path());

    assert!(found.found);
    assert_eq!(
        found.profiles,
        [
            profile("xyz.default", "default"),
            profile("abc.default-release", "default-release"),
        ]
    );
}

#[test]
fn a_browser_that_is_not_installed_is_not_found() {
    let dir = tempfile::tempdir().unwrap();
    for browser in [
        CookiesFromBrowser::Firefox,
        CookiesFromBrowser::Chrome,
        CookiesFromBrowser::Edge,
        CookiesFromBrowser::Brave,
    ] {
        let found = discover(browser.clone(), &dir.path().join("nowhere"));
        assert!(!found.found, "{browser:?}");
        assert!(found.profiles.is_empty(), "{browser:?}");
        let unknown = discover_profiles(browser, |_| None).unwrap();
        assert!(!unknown.found);
    }
}

#[test]
fn chromium_profiles_come_from_local_state_names_only() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("Local State"),
        r#"{"os_crypt":{"encrypted_key":"made-up-key"},
            "profile":{"info_cache":{
              "Profile 1":{"name":"Work","user_name":"made-up@example.test"},
              "Default":{"name":"Home"},
              "..":{"name":"bad"}}}}"#,
    )
    .unwrap();

    let found = discover(CookiesFromBrowser::Chrome, dir.path());

    assert!(found.found);
    assert_eq!(
        found.profiles,
        [profile("Default", "Home"), profile("Profile 1", "Work")]
    );
    let sent = serde_json::to_string(&found).unwrap();
    assert!(!sent.contains("made-up"), "{sent}");
}

// ── The reason of a failure ─────────────────────────────────────────────────

const BOT_CHECK: &str = "ERROR: [youtube] abc: Sign in to confirm you\u{2019}re not a bot. \
Use --cookies-from-browser or --cookies for the authentication.";
const RATE_LIMIT: &str = "ERROR: [youtube] abc: Unable to download API page: HTTP Error 429: Too Many Requests";

#[test]
fn stderr_maps_to_a_check_result() {
    use SignInResult::*;
    let table: &[(bool, &str, SignInResult)] = &[
        (true, "", Ok),
        (true, "WARNING: Your yt-dlp version is older than 90 days!", Ok),
        (false, "ERROR: could not find firefox cookies database in 'C:\\made-up'", BrowserNotFound),
        (false, "ERROR: unsupported browser: \"netscape\"", BrowserNotFound),
        (false, "ERROR: Could not copy Chrome cookie database. See https://github.com/yt-dlp/yt-dlp/issues/7271", CookieStoreLocked),
        (false, "ERROR: Failed to decrypt with DPAPI", CookieStoreLocked),
        (false, "sqlite3.OperationalError: database is locked", CookieStoreLocked),
        (false, RATE_LIMIT, RateLimited),
        (false, "ERROR: [youtube] abc: This content isn't available, try again later. Your account has been rate-limited by YouTube", RateLimited),
        (false, BOT_CHECK, BotCheck),
        (false, "ERROR: [youtube] abc: Sign in to confirm you're not a bot", BotCheck),
        (false, "ERROR: [youtube] abc: Sign in to confirm your age", NotSignedIn),
        (true, "WARNING: [youtube] The provided YouTube account cookies are no longer valid.", NotSignedIn),
        (false, "ERROR: [youtube] abc: Failed to extract any player response; Confirm you are on the latest version using yt-dlp -U", YtdlpOutdated),
        (false, "ERROR: [youtube] abc: Unable to extract initial data", YtdlpOutdated),
        (false, "ERROR: [youtube] abc: Unable to download webpage: <urlopen error [Errno 11001] getaddrinfo failed>", Offline),
        (false, "ERROR: Unable to download webpage: [Errno -3] Temporary failure in name resolution", Offline),
        (false, "ERROR: something made up", Unknown),
    ];
    for (success, stderr, expected) in table {
        assert_eq!(classify_signin(*success, stderr.as_bytes()), *expected, "{stderr}");
    }
}

#[test]
fn bot_check_is_its_own_reason_apart_from_429() {
    let bot = yt_dlp_error::classify(BOT_CHECK.as_bytes());
    assert_eq!(bot.label(), "botCheck");
    assert!(!bot.is_retryable());
    assert!(bot.is_fatal_for_url());
    assert_eq!(
        yt_dlp_error::classify(RATE_LIMIT.as_bytes()),
        DownloadFailureKind::RateLimited
    );
}

#[test]
fn the_job_error_names_the_reason_and_the_next_step() {
    let bot = crate::pipeline::format_yt_dlp_fail(1, BOT_CHECK.as_bytes());
    assert!(bot.contains("[botCheck]"), "{bot}");
    assert!(bot.contains("YouTube asks to confirm that you are not a bot"), "{bot}");
    let limited = crate::pipeline::format_yt_dlp_fail(1, RATE_LIMIT.as_bytes());
    assert!(limited.contains("[rateLimited]"), "{limited}");
    assert!(limited.contains("Rate limited by the site"), "{limited}");
}

// ── A stand-in yt-dlp ───────────────────────────────────────────────────────

#[cfg(windows)]
mod stand_in {
    use super::*;
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;

    use crate::youtube_signin::run_check;

    /// A script that records its command line, prints `stderr.txt` and exits.
    fn fake_yt_dlp(dir: &Path, stderr: &str, exit: i32, sleep_secs: u32) -> PathBuf {
        let path = dir.join("fake-yt-dlp.cmd");
        fs::write(dir.join("stderr.txt"), stderr).unwrap();
        let sleep = if sleep_secs > 0 {
            format!("ping -n {} 127.0.0.1 >nul\r\n", sleep_secs + 1)
        } else {
            String::new()
        };
        fs::write(
            &path,
            format!(
                "@echo off\r\necho %*>>\"%~dp0calls.log\"\r\n{sleep}type \"%~dp0stderr.txt\" 1>&2\r\nexit /b {exit}\r\n"
            ),
        )
        .unwrap();
        path
    }

    async fn check(
        stderr: &str,
        exit: i32,
        cookies: Option<&str>,
    ) -> (Result<SignInResult, String>, String) {
        let dir = tempfile::tempdir().unwrap();
        let tool = fake_yt_dlp(dir.path(), stderr, exit, 0);
        let args = build_check_args(cookies, None, CONFIG);
        let result = run_check(&tool, &args, Duration::from_secs(20), &CancellationToken::new()).await;
        let calls = fs::read_to_string(dir.path().join("calls.log")).unwrap_or_default();
        (result, calls)
    }

    #[tokio::test]
    async fn the_check_asks_for_one_public_video_without_downloading() {
        let (result, calls) = check("", 0, None).await;
        assert_eq!(result, Ok(SignInResult::Ok));
        assert!(calls.contains("--skip-download"), "{calls}");
        assert!(calls.contains("watch?v=jNQXAC9IVRw"), "{calls}");
        assert!(!calls.contains("--cookies-from-browser"), "{calls}");

        let (_, calls) = check("", 0, Some("firefox:abc.default")).await;
        assert!(calls.contains("--cookies-from-browser firefox:abc.default"), "{calls}");
    }

    #[tokio::test]
    async fn the_check_names_the_reason() {
        let (result, _) = check("ERROR: HTTP Error 429: Too Many Requests", 1, None).await;
        assert_eq!(result, Ok(SignInResult::RateLimited));
    }

    #[tokio::test]
    async fn a_check_that_does_not_answer_ends_as_offline() {
        let dir = tempfile::tempdir().unwrap();
        let tool = fake_yt_dlp(dir.path(), "", 0, 20);
        let args = build_check_args(None, None, CONFIG);
        let result =
            run_check(&tool, &args, Duration::from_millis(500), &CancellationToken::new()).await;
        assert_eq!(result, Ok(SignInResult::Offline));
    }

    #[tokio::test]
    async fn the_check_can_be_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let tool = fake_yt_dlp(dir.path(), "", 0, 20);
        let args = build_check_args(None, None, CONFIG);
        let cancel = CancellationToken::new();
        cancel.cancel();
        let result = run_check(&tool, &args, Duration::from_secs(20), &cancel).await;
        assert_eq!(result, Err(crate::pipeline::JOB_CANCELLED_MSG.to_string()));
    }

    #[tokio::test]
    async fn cookie_paths_leave_the_output_of_a_job() {
        let dir = tempfile::tempdir().unwrap();
        let stderr = "[debug] Extracting cookies from \"C:\\Users\\made up\\AppData\\cookies.sqlite\"\r\n\
ERROR: could not find firefox cookies database in 'C:\\Users\\made up\\AppData\\Mozilla'\r\n\
ERROR: [Errno 13] Permission denied: '/home/madeup/.config/Cookies'\r\n\
ERROR: [youtube] abc: see https://example.test/cookies-help\r\n";
        let tool = fake_yt_dlp(dir.path(), stderr, 1, 0);
        let args = crate::subs::build_probe_args(URL, Some("firefox"), None, CONFIG);

        let out = crate::pipeline::run_yt_dlp_maybe_paced(
            None,
            None,
            URL,
            &tool,
            &args,
            Duration::from_secs(20),
            &CancellationToken::new(),
            None,
            "yt-dlp",
        )
        .await
        .unwrap();

        let kept = String::from_utf8_lossy(&out.stderr);
        for secret in ["made up", "madeup", "AppData", "cookies.sqlite", ".config"] {
            assert!(!kept.contains(secret), "{secret}: {kept}");
        }
        assert!(kept.contains("could not find firefox cookies database"), "{kept}");
        assert!(kept.contains("https://example.test/cookies-help"), "{kept}");
    }
}
