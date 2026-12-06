use crate::hardening::{is_openable_result, is_yt_dlp_candidate, windows_system_tool};
use serde_json::Value;
use std::path::Path;

const CONF: &str = include_str!("../tauri.conf.json");
const CAPABILITY: &str = include_str!("../capabilities/default.json");
const LIB_RS: &str = include_str!("lib.rs");

fn conf() -> Value {
    serde_json::from_str(CONF).unwrap()
}

#[test]
fn csp_is_set_and_closed() {
    let csp = conf()["app"]["security"]["csp"]
        .as_str()
        .expect("csp must be a string, not null")
        .to_string();
    assert!(csp.contains("default-src 'self'"), "{csp}");
    assert!(!csp.replace("wasm-unsafe-eval", "").contains("unsafe-eval"), "{csp}");
    assert!(csp.contains("'wasm-unsafe-eval'"), "{csp}");
    assert!(!csp.contains("script-src 'self' 'unsafe-inline'"), "{csp}");
    assert!(csp.contains("object-src 'none'"), "{csp}");
    assert!(csp.contains("frame-ancestors 'none'") || csp.contains("frame-src 'none'"), "{csp}");
    for open in [" *;", " * ", "https: ", "http: "] {
        assert!(!csp.contains(open), "CSP lets everything through ({open:?}): {csp}");
    }
}

#[test]
fn asset_scope_is_not_the_whole_disk() {
    let scope = conf()["app"]["security"]["assetProtocol"]["scope"].clone();
    let scope = scope.as_array().expect("asset scope list");
    assert!(!scope.is_empty());
    for entry in scope {
        let entry = entry.as_str().unwrap();
        assert!(entry.contains("v2t-work-"), "asset scope too wide: {entry}");
        assert!(!entry.starts_with("**") && !entry.starts_with('*'), "{entry}");
    }
}

#[test]
fn opener_cannot_open_any_path() {
    let capability: Value = serde_json::from_str(CAPABILITY).unwrap();
    for permission in capability["permissions"].as_array().unwrap() {
        assert_ne!(
            permission.as_str(),
            Some("opener:allow-open-path"),
            "open-path without a scope lets the webview open any file"
        );
    }
}

#[test]
fn unused_prepare_media_audio_is_not_a_command() {
    let registered = format!("{}\n            prepare_media_audio,", "");
    assert!(!LIB_RS.contains(&registered), "prepare_media_audio is still in invoke_handler");
    assert!(
        !LIB_RS.contains("async fn prepare_media_audio("),
        "the unused command is still defined"
    );
}

#[test]
fn only_yt_dlp_programs_run_for_the_version_check() {
    let ok = if cfg!(windows) { r"C:\tools\yt-dlp.exe" } else { "/opt/tools/yt-dlp" };
    assert!(is_yt_dlp_candidate(Path::new(ok)));
    for refused in [
        r"C:\Windows\System32\cmd.exe",
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
        r"C:\tools\yt-dlp.bat",
        r"C:\tools\yt-dlp.cmd",
        r"\\evil\share\yt-dlp.exe",
        "yt-dlp.exe",
        r"..\yt-dlp.exe",
        "/bin/sh",
    ] {
        assert!(!is_yt_dlp_candidate(Path::new(refused)), "{refused}");
    }
}

#[test]
fn only_result_documents_are_opened() {
    let dir = tempfile::tempdir().unwrap();
    let make = |name: &str| {
        let p = dir.path().join(name);
        std::fs::write(&p, b"x").unwrap();
        p
    };
    for good in ["a.txt", "b.MD", "c.vtt", "d.srt", "e.json", "f.pdf", "g.docx"] {
        assert!(is_openable_result(&make(good)), "{good}");
    }
    for bad in ["a.exe", "b.bat", "c.cmd", "d.lnk", "e.ps1", "f.msi", "g.js", "h.hta", "noext"] {
        assert!(!is_openable_result(&make(bad)), "{bad}");
    }
    assert!(!is_openable_result(&dir.path().join("missing.txt")));
    assert!(!is_openable_result(dir.path()));
    assert!(!is_openable_result(Path::new("relative.txt")));
}

#[test]
fn system_programs_are_taken_from_the_system_directory() {
    for relative in ["taskkill.exe", r"WindowsPowerShell\v1.0\powershell.exe"] {
        let path = windows_system_tool(relative);
        assert!(path.is_absolute(), "{path:?} is found by name");
        assert!(
            path.to_string_lossy().to_ascii_lowercase().contains("system32"),
            "{path:?}"
        );
        if cfg!(windows) {
            assert!(path.is_file(), "{path:?}");
        }
    }
}

#[test]
fn diarize_script_is_never_taken_from_the_working_directory() {
    let exe = if cfg!(windows) { r"C:\app\v2t.exe" } else { "/app/v2t" };
    let candidates = crate::diarize::diarize_script_candidates(Some(Path::new(exe)));
    assert!(!candidates.is_empty());
    for c in &candidates {
        assert!(c.is_absolute(), "relative candidate {c:?} depends on the working directory");
    }
    assert!(crate::diarize::diarize_script_candidates(None).is_empty());
}
