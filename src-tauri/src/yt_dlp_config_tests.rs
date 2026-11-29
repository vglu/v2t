//! Card 70: by default yt-dlp reads no configuration file of this computer.
//!
//! Nothing here starts a tool, reads real settings or touches the network: the
//! tests look at the command lines the application builds and at its sources.

use std::fs;
use std::path::Path;

use crate::job::build_brief_video_args;
use crate::media_info::build_info_args;
use crate::pipeline::{build_yt_dlp_download_args, build_yt_dlp_video_args};
use crate::settings::{AppSettings, DownloadedAudioFormat};
use crate::subs::{build_probe_args, build_srt_args};
use crate::yt_dlp_args::{YtDlpArgs, YtDlpConfigFiles};
use crate::yt_dlp_metadata::build_metadata_args;

const URL: &str = "https://youtu.be/abc";
const FLAG: &str = "--ignore-config";
const COOKIES: Option<&str> = Some("firefox");
const JS: Option<&str> = Some("deno");

/// Ignoring adds exactly the flag, before `--`. Reading leaves the command line
/// as it was without the setting.
fn assert_flag_follows_the_choice(build: impl Fn(YtDlpConfigFiles) -> YtDlpArgs) {
    let ignoring = build(YtDlpConfigFiles::Ignore).to_vec();
    let reading = build(YtDlpConfigFiles::Read).to_vec();

    assert!(!reading.iter().any(|a| a == FLAG), "{reading:?}");

    let marker = ignoring.iter().position(|a| a == "--").expect("`--`");
    let flags: Vec<usize> = ignoring
        .iter()
        .enumerate()
        .filter(|(_, a)| *a == FLAG)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(flags.len(), 1, "exactly one {FLAG}: {ignoring:?}");
    assert!(flags[0] < marker, "{FLAG} must be an option: {ignoring:?}");

    let without_flag: Vec<String> = ignoring.into_iter().filter(|a| a != FLAG).collect();
    assert_eq!(without_flag, reading);
}

#[test]
fn download_args_follow_the_choice() {
    let modes: [(bool, Option<&str>, Option<&str>); 4] = [
        (true, None, None),
        (false, Some(crate::pipeline::YT_DLP_TIKTOK_H264_FORMAT), None),
        (false, Some("ba/b"), None),
        (false, Some("bv*+ba/b"), Some("mp4")),
    ];
    for (extract_audio, selector, merge) in modes {
        assert_flag_follows_the_choice(|config_files| {
            build_yt_dlp_download_args(
                URL,
                "C:/tmp/v2t-%(id)s.%(ext)s",
                JS,
                COOKIES,
                extract_audio,
                Some(DownloadedAudioFormat::M4a),
                selector,
                merge,
                config_files,
            )
        });
    }
}

#[test]
fn saved_video_args_follow_the_choice() {
    // With cookies, and the retry without them.
    for cookies in [COOKIES, None] {
        assert_flag_follows_the_choice(|config_files| {
            build_yt_dlp_video_args(URL, "C:/out/a.mp4", "b", JS, cookies, config_files)
        });
    }
}

#[test]
fn subtitle_probe_args_follow_the_choice() {
    assert_flag_follows_the_choice(|config_files| {
        build_probe_args(URL, COOKIES, JS, config_files)
    });
}

#[test]
fn subtitle_download_args_follow_the_choice() {
    assert_flag_follows_the_choice(|config_files| {
        build_srt_args(URL, "uk", "C:/tmp/v2t-subs.%(ext)s", COOKIES, JS, config_files)
    });
}

#[test]
fn playlist_metadata_args_follow_the_choice() {
    assert_flag_follows_the_choice(|config_files| {
        build_metadata_args(URL, COOKIES, JS, config_files)
    });
}

#[test]
fn media_info_args_follow_the_choice() {
    assert_flag_follows_the_choice(|config_files| {
        build_info_args(URL, COOKIES, JS, config_files)
    });
}

#[test]
fn brief_video_args_follow_the_choice() {
    assert_flag_follows_the_choice(|config_files| {
        build_brief_video_args(Path::new("C:/tmp/brief_video.mp4"), URL, config_files)
    });
}

/// With the setting off, the command line is the one the application always built.
#[test]
fn reading_config_files_keeps_the_previous_command_line() {
    let args = build_brief_video_args(
        Path::new("C:/tmp/brief_video.mp4"),
        URL,
        YtDlpConfigFiles::Read,
    );
    assert_eq!(
        args.to_vec(),
        [
            "-f",
            "bv*+ba/b",
            "--merge-output-format",
            "mp4",
            "--no-playlist",
            "-o",
            "C:/tmp/brief_video.mp4",
            "--",
            URL,
        ]
    );
}

/// Settings as a build without the field wrote them (also what an older webview
/// snapshot or a stored REST configuration looks like).
fn settings_json_with(field: Option<bool>) -> AppSettings {
    let mut doc = serde_json::to_value(AppSettings::default()).expect("serialize");
    let object = doc.as_object_mut().expect("object");
    object.remove("ytDlpIgnoreConfig");
    if let Some(value) = field {
        object.insert("ytDlpIgnoreConfig".into(), value.into());
    }
    serde_json::from_value(doc).expect("deserialize")
}

#[test]
fn a_fresh_install_ignores_config_files() {
    assert_eq!(
        AppSettings::default().yt_dlp_config_files(),
        YtDlpConfigFiles::Ignore
    );
}

#[test]
fn settings_without_the_field_ignore_config_files() {
    assert_eq!(
        settings_json_with(None).yt_dlp_config_files(),
        YtDlpConfigFiles::Ignore
    );
}

#[test]
fn the_stored_choice_decides() {
    assert_eq!(
        settings_json_with(Some(false)).yt_dlp_config_files(),
        YtDlpConfigFiles::Read
    );
    assert_eq!(
        settings_json_with(Some(true)).yt_dlp_config_files(),
        YtDlpConfigFiles::Ignore
    );
}

/// The compiler makes every command line state the choice. This catches a call
/// site that states it by itself instead of taking it from the settings.
#[test]
fn only_the_settings_decide_whether_config_files_are_read() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut literals = Vec::new();
    let mut conversions = Vec::new();
    for entry in fs::read_dir(src).expect("src") {
        let path = entry.expect("entry").path();
        let name = path.file_name().expect("name").to_string_lossy().into_owned();
        if !name.ends_with(".rs") || name.ends_with("_tests.rs") || name == "yt_dlp_args.rs" {
            continue;
        }
        let text: String = fs::read_to_string(&path)
            .expect("read source")
            .lines()
            .take_while(|line| line.trim() != "mod tests {")
            .filter(|line| !line.trim_start().starts_with("//"))
            .flat_map(str::chars)
            .filter(|c| !c.is_whitespace())
            .collect();
        for literal in ["YtDlpConfigFiles::Ignore", "YtDlpConfigFiles::Read"] {
            if text.contains(literal) {
                literals.push(format!("{name}: {literal}"));
            }
        }
        for _ in text.matches("from_ignore_setting(") {
            conversions.push(name.clone());
        }
        // The bare command gets no settings: unless told otherwise, it ignores.
        if name == "lib.rs" {
            assert!(text.contains("from_ignore_setting(yt_dlp_ignore_config.unwrap_or(true))"));
        }
        if name == "settings.rs" {
            assert!(text.contains("from_ignore_setting(self.yt_dlp_ignore_config)"));
        }
    }
    conversions.sort();
    assert_eq!(literals, Vec::<String>::new());
    assert_eq!(conversions, ["lib.rs", "settings.rs"]);
}
