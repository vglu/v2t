//! Card 31: a source can never be read by yt-dlp as an option.
//!
//! Nothing here starts a tool, reads settings or touches the network: the tests
//! look at the command lines the application builds and at the refusals.

use std::fs;
use std::path::Path;

use axum::http::StatusCode;

use crate::api_server::validate_job_source;
use crate::job::build_brief_video_args;
use crate::media_info::build_info_args;
use crate::pipeline::{build_yt_dlp_download_args, build_yt_dlp_video_args};
use crate::settings::DownloadedAudioFormat;
use crate::subs::{build_probe_args, build_srt_args};
use crate::yt_dlp_args::{check_url_source, YtDlpConfigFiles};
use crate::yt_dlp_metadata::build_metadata_args;

/// A "source" that yt-dlp would obey if it were read as an option.
const HOSTILE: &str = "--exec=calc";
const COOKIES: Option<&str> = Some("firefox");
const JS: Option<&str> = Some("deno");
/// The guard of the source does not depend on this choice (card 70 tests it).
const CONFIG: YtDlpConfigFiles = YtDlpConfigFiles::Ignore;

/// The command line ends with `--` and the source; every option is before it.
fn assert_source_is_last_and_guarded(args: &[String], source: &str) {
    let markers = args.iter().filter(|a| *a == "--").count();
    assert_eq!(markers, 1, "exactly one `--` expected: {args:?}");
    let marker = args.iter().position(|a| a == "--").expect("`--`");
    assert_eq!(&args[marker + 1..], [source.to_string()], "{args:?}");
}

fn assert_cookies_and_js_are_options(args: &[String]) {
    let marker = args.iter().position(|a| a == "--").expect("`--`");
    for (flag, value) in [("--cookies-from-browser", "firefox"), ("--js-runtimes", "deno")] {
        assert!(
            args[..marker].windows(2).any(|w| w[0] == flag && w[1] == value),
            "{flag} {value} must stay an option: {args:?}"
        );
    }
}

#[test]
fn download_args_guard_the_source() {
    // The five requests of the first pass: audio extraction (also its cookie
    // retry), TikTok H.264, best audio, merged video+audio.
    let modes: [(bool, Option<&str>, Option<&str>); 4] = [
        (true, None, None),
        (false, Some(crate::pipeline::YT_DLP_TIKTOK_H264_FORMAT), None),
        (false, Some("ba/b"), None),
        (false, Some("bv*+ba/b"), Some("mp4")),
    ];
    for (extract_audio, selector, merge) in modes {
        let args = build_yt_dlp_download_args(
            HOSTILE,
            "C:/tmp/v2t-%(id)s.%(ext)s",
            JS,
            COOKIES,
            extract_audio,
            Some(DownloadedAudioFormat::M4a),
            selector,
            merge,
            CONFIG,
        );
        assert_source_is_last_and_guarded(&args, HOSTILE);
        assert_cookies_and_js_are_options(&args);
    }
}

#[test]
fn saved_video_args_guard_the_source() {
    let args = build_yt_dlp_video_args(HOSTILE, "C:/out/a.mp4", "b", JS, COOKIES, CONFIG);
    assert_source_is_last_and_guarded(&args, HOSTILE);
    assert_cookies_and_js_are_options(&args);
}

#[test]
fn saved_video_retry_without_cookies_guards_the_source() {
    let args = build_yt_dlp_video_args(HOSTILE, "C:/out/a.mp4", "b", JS, None, CONFIG);
    assert_source_is_last_and_guarded(&args, HOSTILE);
    assert!(!args.iter().any(|a| a == "--cookies-from-browser"), "{args:?}");
}

#[test]
fn subtitle_probe_args_guard_the_source() {
    let args = build_probe_args(HOSTILE, COOKIES, JS, CONFIG);
    assert_source_is_last_and_guarded(&args, HOSTILE);
    assert_cookies_and_js_are_options(&args);
}

#[test]
fn subtitle_download_args_guard_the_source() {
    let args = build_srt_args(HOSTILE, "uk", "C:/tmp/v2t-subs.%(ext)s", COOKIES, JS, CONFIG);
    assert_source_is_last_and_guarded(&args, HOSTILE);
    assert_cookies_and_js_are_options(&args);
}

#[test]
fn playlist_metadata_args_guard_the_source() {
    let args = build_metadata_args(HOSTILE, COOKIES, JS, CONFIG);
    assert_source_is_last_and_guarded(&args, HOSTILE);
    assert_cookies_and_js_are_options(&args);
}

#[test]
fn media_info_args_guard_the_source() {
    let args = build_info_args(HOSTILE, COOKIES, JS, CONFIG);
    assert_source_is_last_and_guarded(&args, HOSTILE);
    assert_cookies_and_js_are_options(&args);
}

#[test]
fn brief_video_args_guard_the_source() {
    let args = build_brief_video_args(Path::new("C:/tmp/brief_video.mp4"), HOSTILE, CONFIG);
    assert_source_is_last_and_guarded(&args, HOSTILE);
}

#[test]
fn ordinary_links_reach_yt_dlp_unchanged() {
    for url in [
        "https://www.youtube.com/watch?v=abc&list=PL123",
        "https://www.youtube.com/playlist?list=PL123",
        "ytsearch1:some words",
    ] {
        assert_source_is_last_and_guarded(&build_metadata_args(url, None, None, CONFIG), url);
        assert_eq!(check_url_source(url, "url"), Ok(()));
    }
}

#[test]
fn url_source_starting_with_dash_is_refused() {
    for source in [
        HOSTILE,
        "-x",
        "-",
        "--",
        "   --config-locations=a.conf",
        "\t\r\n-x",
        "\u{a0}-x",
    ] {
        assert!(
            check_url_source(source, "url").is_err(),
            "{source:?} must be refused"
        );
    }
}

#[test]
fn local_file_named_with_a_dash_is_accepted() {
    for source in ["-clip.mp4", "  -clip.mp4", "C:/in/-clip.mp4"] {
        assert_eq!(check_url_source(source, "file"), Ok(()), "{source:?}");
    }
}

async fn error_text(response: axum::response::Response) -> String {
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("body");
    let json: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON body");
    let object = json.as_object().expect("JSON object");
    assert_eq!(object.len(), 1, "only the `error` field: {json}");
    object["error"].as_str().expect("`error` string").to_string()
}

#[tokio::test]
async fn rest_answers_400_to_a_url_source_starting_with_dash() {
    for source in [HOSTILE, "  -x"] {
        let response = validate_job_source(source, Some("url"))
            .err()
            .unwrap_or_else(|| panic!("{source:?} must be refused"));
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let text = error_text(response).await;
        assert!(text.contains("must not start with '-'"), "{text}");
    }
}

#[tokio::test]
async fn rest_keeps_its_other_answers() {
    let accepted = |source: &str, kind: Option<&str>| validate_job_source(source, kind).ok();
    let pair = |s: &str, k: &str| Some((s.to_string(), k.to_string()));

    assert_eq!(
        accepted(" https://youtu.be/abc ", Some("url")),
        pair("https://youtu.be/abc", "url")
    );
    assert_eq!(accepted("https://youtu.be/abc", None), pair("https://youtu.be/abc", "url"));
    assert_eq!(accepted("-clip.mp4", Some("file")), pair("-clip.mp4", "file"));
    assert_eq!(accepted("-clip.mp4", Some("auto")), pair("-clip.mp4", "file"));
    assert_eq!(accepted("-clip.mp4", None), pair("-clip.mp4", "file"));

    let empty = validate_job_source("   ", Some("url")).expect_err("empty");
    assert_eq!(empty.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error_text(empty).await, "source must be non-empty");

    let kind = validate_job_source("-x", Some("ftp")).expect_err("bad kind");
    assert_eq!(kind.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        error_text(kind).await,
        "sourceKind must be 'url', 'file', or 'auto' (got 'ftp')"
    );
}

/// The real `pipeline::prepare_media_audio` (the Tauri command is gone, card 63).
/// The tool overrides point nowhere and no tool lies next to the test binary, so no
/// process can be started.
#[tokio::test]
async fn interface_command_refuses_a_url_source_starting_with_dash() {
    let never = tokio_util::sync::CancellationToken::new();
    let error = crate::pipeline::prepare_media_audio(
        None,
        "  --exec=calc".to_string(),
        "url".to_string(),
        None,
        None,
        None,
        None,
        crate::yt_dlp_args::YtDlpConfigFiles::from_ignore_setting(true),
        &never,
        false,
        None,
        None,
        None,
        None,
    )
    .await
    .expect_err("must be refused");
    assert!(error.contains("must not start with '-'"), "{error}");
}

fn source_without_whitespace(file: &Path) -> String {
    fs::read_to_string(file)
        .expect("read source")
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(str::chars)
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn src_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

/// The REST job and `acquire_media_item` need a running application, so their
/// shared entry is checked in the text: the refusal comes first.
#[test]
fn acquire_stage_checks_the_source_before_anything_else() {
    let job = source_without_whitespace(&src_dir().join("job.rs"));
    let start = job.find("pubasyncfnrun_acquire_stage(").expect("stage");
    let body = &job[start..];
    let body = &body[body.find("->Result<AcquireOutcome,String>{").expect("body")..];
    assert!(
        body.starts_with(
            "->Result<AcquireOutcome,String>{crate::yt_dlp_args::check_url_source(&source,&source_kind)?;"
        ),
        "run_acquire_stage must check the source first"
    );
}

/// yt-dlp is started only through the runners that take [`YtDlpArgs`] (checked
/// by the compiler). This catches a direct start that would bypass them.
#[test]
fn nothing_starts_yt_dlp_around_the_guarded_runners() {
    let mut direct = Vec::new();
    for entry in fs::read_dir(src_dir()).expect("src") {
        let path = entry.expect("entry").path();
        let name = path.file_name().expect("name").to_string_lossy().into_owned();
        if !name.ends_with(".rs") || name.ends_with("_tests.rs") {
            continue;
        }
        let text = source_without_whitespace(&path);
        for call in [
            "run_cmd(&yt_dlp",
            "run_cmd(yt_dlp",
            "Command::new(&yt_dlp",
            "Command::new(yt_dlp",
        ] {
            for _ in text.matches(call) {
                direct.push(format!("{name}: {call}"));
            }
        }
    }
    // The one allowed direct start passes no source: `yt-dlp --version`.
    assert_eq!(direct, ["tool_download.rs: Command::new(&yt_dlp"]);
    let download = source_without_whitespace(&src_dir().join("tool_download.rs"));
    assert!(download.contains(
        "Command::new(&yt_dlp);cmd.arg(\"--version\");letout=yt_dlp_version_output(&mutcmd,"
    ));
    assert!(download.contains("cmd.kill_on_drop(true);letfut=cmd.output();"));
}
