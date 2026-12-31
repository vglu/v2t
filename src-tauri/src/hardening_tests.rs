use crate::hardening::{
    check_links_target, is_openable_result, is_yt_dlp_candidate, locate_openable_result,
    windows_system_tool,
};
use crate::test_files::{link_file, link_folder, on_disk, short_name};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// `<tmp>/out` is the results folder, `<tmp>/other` is not.
fn disk() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = on_disk(tmp.path());
    let out = root.join("out");
    let other = root.join("other");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    (tmp, out, other)
}

fn text(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn put(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, b"x").unwrap();
    p
}

#[test]
fn open_result_refuses_a_document_outside_the_results_folder() {
    let (_tmp, out, other) = disk();
    let docx = put(&other, "secret.docx");
    let txt = put(&other, "secret.txt");
    for f in [&docx, &txt] {
        assert!(locate_openable_result(text(f), Some(text(&out)), &[]).is_err(), "{f:?}");
    }
    assert!(locate_openable_result(text(&docx), None, &[]).is_err());
}

#[test]
fn open_result_accepts_a_document_of_the_results_folder_or_of_a_record() {
    let (_tmp, out, other) = disk();
    let inside = put(&out, "a.txt");
    assert!(locate_openable_result(text(&inside), Some(text(&out)), &[]).is_ok());
    // A program in the results folder is not a document.
    let exe = put(&out, "a.exe");
    assert!(locate_openable_result(text(&exe), Some(text(&out)), &[]).is_err());
    // The file a stored record names may lie elsewhere (the folder was changed since).
    let moved = put(&other, "old.txt");
    let stored = std::fs::canonicalize(&moved).unwrap();
    let records = vec![stored.to_string_lossy().into_owned()];
    assert!(locate_openable_result(text(&moved), Some(text(&out)), &records).is_ok());
    let neighbour = put(&other, "b.txt");
    assert!(locate_openable_result(text(&neighbour), Some(text(&out)), &records).is_err());
}

/// The queue holds the path as the window wrote it, not the canonical form (live check).
#[test]
fn open_result_accepts_the_file_of_a_record_stored_as_written() {
    let (_tmp, out, other) = disk();
    let moved = put(&other, "of-record.txt");
    let records = vec![text(&moved).to_string()];
    assert!(locate_openable_result(text(&moved), Some(text(&out)), &records).is_ok());
    // On Windows slashes and another letter case spell the same file.
    if cfg!(windows) {
        let spelled = text(&moved).replace('\\', "/").to_uppercase();
        assert!(locate_openable_result(&spelled, Some(text(&out)), &records).is_ok());
    }
}

#[test]
fn open_result_refuses_a_link_that_leads_out_of_the_results_folder() {
    let (_tmp, out, other) = disk();
    put(&other, "secret.docx");
    let door = out.join("door");
    link_folder(&door, &other);
    let through = door.join("secret.docx");
    assert!(through.is_file());
    assert!(locate_openable_result(text(&through), Some(text(&out)), &[]).is_err());
}

/// Card 224: the folder of a record stands behind a junction or a link, and is not the
/// results folder any more. The row holds the path as every version of the app stored it:
/// with its links resolved.
#[test]
fn open_result_accepts_the_file_of_a_record_stored_through_a_link() {
    let (_tmp, out, other) = disk();
    let door = out.with_file_name("door");
    link_folder(&door, &other);
    let through = put(&door, "of-record.txt");
    put(&door, "secret.txt");
    let stored = std::fs::canonicalize(&through).unwrap();
    let records = vec![text(&stored).to_string()];
    for asked in [&through, &other.join("of-record.txt")] {
        assert!(locate_openable_result(text(asked), Some(text(&out)), &records).is_ok(), "{asked:?}");
    }
    for secret in [door.join("secret.txt"), other.join("secret.txt")] {
        assert!(
            locate_openable_result(text(&secret), Some(text(&out)), &records).is_err(),
            "{secret:?}"
        );
    }
}

/// Card 224, review: the app stores no path with a link in it. A row that has one is no
/// reason to open what the link leads to now, whichever folder the results are in.
#[test]
fn open_result_refuses_a_stored_path_that_goes_through_a_link() {
    let (tmp, out, other) = disk();
    put(&other, "secret.txt");
    link_folder(&out.join("inner"), &other);
    // Another way to the results folder, and one to the link in it.
    let way = out.with_file_name("way");
    link_folder(&way, &out);
    let door = out.with_file_name("door");
    link_folder(&door, &out.join("inner"));
    let new = tmp.path().join("new");
    std::fs::create_dir(&new).unwrap();
    for folder in [out.join("inner"), way.join("inner"), door] {
        let through = folder.join("secret.txt");
        assert!(through.is_file());
        let mut spelled = vec![text(&through).to_string()];
        if cfg!(windows) {
            spelled.push(format!(r"\\?\{}", text(&through)));
            spelled.push(format!("//?/{}", text(&through).replace('\\', "/")));
        }
        for stored in spelled {
            let records = vec![stored.clone()];
            // The results folder, by a link too; changed since; not set; gone.
            let gone = tmp.path().join("gone");
            for results in [Some(&out), Some(&way), Some(&new), Some(&gone), None] {
                assert!(
                    locate_openable_result(text(&through), results.map(|r| text(r)), &records)
                        .is_err(),
                    "{stored} {results:?}"
                );
            }
        }
    }
}

#[test]
fn open_result_refuses_a_record_whose_file_is_a_link() {
    let (_tmp, out, other) = disk();
    let secret = put(&other, "secret.txt");
    let door = out.with_file_name("secret.txt");
    if !link_file(&door, &secret) {
        return;
    }
    let records = vec![text(&door).to_string()];
    for asked in [&door, &secret] {
        assert!(
            locate_openable_result(text(asked), Some(text(&out)), &records).is_err(),
            "{asked:?}"
        );
    }
}

#[test]
fn open_result_refuses_a_link_put_in_the_way_of_a_record() {
    let (_tmp, out, other) = disk();
    let written = put(&other, "a.txt");
    let resolved = std::fs::canonicalize(&written).unwrap();
    let both = [text(&written).to_string(), text(&resolved).to_string()];
    let opens = |stored: &String| {
        locate_openable_result(text(&written), Some(text(&out)), std::slice::from_ref(stored)).is_ok()
    };
    assert!(both.iter().all(opens));
    let private = out.with_file_name("private");
    std::fs::rename(&other, out.with_file_name("gone")).unwrap();
    std::fs::create_dir(&private).unwrap();
    put(&private, "a.txt");
    link_folder(&other, &private);
    assert!(written.is_file());
    assert!(!both.iter().any(opens));
}

/// The share is this computer's own; whether it answers or not, it is not opened.
#[cfg(windows)]
#[test]
fn open_result_refuses_a_link_that_leads_to_a_share() {
    let (_tmp, out, other) = disk();
    let file = put(&other, "a.txt");
    let share = format!(r"\\localhost\{}", text(&other).replacen(':', "$", 1));
    let door = out.with_file_name("door");
    if std::os::windows::fs::symlink_dir(&share, &door).is_err() {
        eprintln!("NOT VERIFIED: a link to a share cannot be made here");
        return;
    }
    eprintln!("the share answers: {}", door.join("a.txt").is_file());
    let through = door.join("a.txt");
    for stored in [&through, &Path::new(&share).join("a.txt"), &file] {
        let records = vec![text(stored).to_string()];
        assert!(
            locate_openable_result(text(&through), Some(text(&out)), &records).is_err(),
            "{stored:?}"
        );
    }
}

/// Card 224: Windows may hand out a folder by its short name, such as `RUNNER~1`. The
/// short name of a file that is gone may come to name another one.
#[test]
fn open_result_takes_a_short_name_from_the_window_but_not_from_a_row() {
    let (_tmp, out, other) = disk();
    let file = put(&other, "a record with a long name.txt");
    let Some(short) = short_name(&file) else { return };
    assert_ne!(short, file);
    let open = |stored: &Path| {
        locate_openable_result(text(&short), Some(text(&out)), &[text(stored).to_string()]).is_ok()
    };
    assert!(open(&file));
    std::fs::remove_file(&file).unwrap();
    put(&other, "a record with another name.txt");
    assert!(short.is_file(), "the short name is taken over");
    assert!(!open(&file));
    assert!(!open(&short));
}

#[test]
fn failed_links_are_written_only_as_txt_inside_the_results_folder() {
    let (_tmp, out, other) = disk();
    let results = Some(text(&out));
    let good = out.join("broken_links.txt");
    assert!(check_links_target(&good, Some(&out), results).is_ok());
    // Folders that do not exist yet are created only inside the results folder.
    let nested = out.join("new").join("sub").join("broken_links.txt");
    assert!(check_links_target(&nested, Some(&out), results).is_ok());

    let startup = PathBuf::from(
        std::env::var("APPDATA").unwrap_or_else(|_| text(&other).to_string()),
    )
    .join("Microsoft/Windows/Start Menu/Programs/Startup");
    for bad in [
        other.join("x.cmd"),
        other.join("broken_links.txt"),
        out.join("x.cmd"),
        out.join("x.bat"),
        startup.join("x.cmd"),
        startup.join("broken_links.txt"),
        out.join("..").join("other").join("broken_links.txt"),
    ] {
        assert!(check_links_target(&bad, None, results).is_err(), "{bad:?}");
    }
    assert!(check_links_target(&good, Some(&other), results).is_err(), "copy outside");
    assert!(check_links_target(&good, Some(&startup), results).is_err(), "copy to startup");
    assert!(check_links_target(&good, None, None).is_err(), "no results folder saved");
}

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
    // The window talks to the app through ipc and asset only; nothing local over http.
    assert!(!csp.contains("127.0.0.1") && !csp.contains("localhost:"), "{csp}");
    // The wasm of browser Whisper: the path of one package version, not all of the CDN.
    assert!(!csp.contains("https://cdn.jsdelivr.net "), "{csp}");
    assert!(
        csp.contains("https://cdn.jsdelivr.net/npm/@xenova/transformers@2.17.2/dist/"),
        "{csp}"
    );
    let code = include_str!("../../src/lib/browserWhisper.ts");
    assert!(code.contains(r#"TRANSFORMERS_NPM_VERSION = "2.17.2""#), "version drifted from the CSP");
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

/// The names listed in `generate_handler![ … ]`, whatever the indentation or line breaks.
fn registered_commands() -> Vec<String> {
    let start = LIB_RS.find("generate_handler![").expect("invoke_handler") + "generate_handler![".len();
    let body = &LIB_RS[start..];
    let body = &body[..body.find(']').expect("end of handler list")];
    body.split(',')
        .map(|name| name.trim().rsplit("::").next().unwrap_or("").to_string())
        .filter(|name| !name.is_empty())
        .collect()
}

#[test]
fn the_handler_list_is_parsed_by_names() {
    let names = registered_commands();
    assert!(names.iter().any(|n| n == "open_result_file"), "{names:?}");
    assert!(names.len() > 20, "{names:?}");
}

/// Each command in lib.rs that takes `settings: AppSettings` from the window, with its body.
fn commands_taking_window_settings() -> Vec<(String, String)> {
    let source = LIB_RS.replace("\r\n", "\n");
    source
        .split("#[tauri::command]")
        .skip(1)
        .filter_map(|chunk| {
            let chunk = &chunk[..chunk.find("\n}\n").unwrap_or(chunk.len())];
            let open = chunk.find(") ->").or_else(|| chunk.find(") {"))?;
            let signature = &chunk[..open];
            if !signature.contains("settings: AppSettings") {
                return None;
            }
            let name = signature.split("fn ").nth(1)?.split('(').next()?.trim().to_string();
            Some((name, chunk[open..].to_string()))
        })
        .collect()
}

/// Card 131, A: settings the window sends with a job. Not jobs: saving settings (the
/// saved results folder is what makes a network folder allowed) and `pending_sends`
/// (it only lists the hosts a job would send to; it runs and writes nothing),
/// `check_brief_service` (one request to the summary service; no local path is used).
#[test]
fn every_command_with_settings_from_the_window_checks_their_paths() {
    let not_jobs = ["save_settings", "pending_sends", "check_brief_service"];
    let commands: Vec<_> = commands_taking_window_settings()
        .into_iter()
        .filter(|(name, _)| !not_jobs.contains(&name.as_str()))
        .collect();
    assert!(
        commands.iter().any(|(name, _)| name == "begin_browser_queue_job"),
        "the scan no longer finds the commands: {:?}",
        commands.iter().map(|(n, _)| n).collect::<Vec<_>>()
    );
    for (name, body) in &commands {
        assert!(
            body.contains("check_window_paths("),
            "{name} uses settings from the window without check_window_paths"
        );
    }
}

#[test]
fn unused_prepare_media_audio_is_not_a_command() {
    assert!(
        !registered_commands().iter().any(|n| n == "prepare_media_audio"),
        "prepare_media_audio is still in invoke_handler"
    );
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

#[cfg(windows)]
#[test]
fn system_programs_are_taken_from_the_system_directory() {
    for relative in ["taskkill.exe", r"WindowsPowerShell\v1.0\powershell.exe"] {
        let path = windows_system_tool(relative);
        assert!(path.is_absolute(), "{path:?} is found by name");
        assert!(
            path.to_string_lossy().to_ascii_lowercase().contains("system32"),
            "{path:?}"
        );
        assert!(path.is_file(), "{path:?}");
    }
}

// Card 131, A: paths of programs and folders sent by the window with a job.

type Setter = fn(&mut crate::settings::AppSettings, String);

const PATH_FIELDS: [Setter; 4] = [
    |s, p| s.ffmpeg_path = Some(p),
    |s, p| s.yt_dlp_path = Some(p),
    |s, p| s.whisper_cli_path = Some(p),
    |s, p| s.whisper_models_dir = Some(p),
];

fn window_with(set: impl FnOnce(&mut crate::settings::AppSettings)) -> crate::settings::AppSettings {
    let mut s = crate::settings::AppSettings::default();
    s.output_dir = None;
    set(&mut s);
    s
}

#[test]
fn a_program_path_on_a_network_share_is_refused_before_anything_runs() {
    use crate::hardening::check_window_settings;
    for set in PATH_FIELDS {
        for unc in [r"\\host\share\x.exe", "//host/share/x.exe"] {
            let window = window_with(|s| set(s, unc.to_string()));
            assert!(check_window_settings(&window, None).is_err(), "{unc} accepted");
        }
    }
}

#[test]
fn a_relative_program_path_or_one_with_dot_dot_is_refused() {
    use crate::hardening::check_window_settings;
    let (_tmp, out, _other) = disk();
    let sep = std::path::MAIN_SEPARATOR;
    let up = format!("{}{sep}..{sep}ffmpeg.exe", text(&out));
    for set in PATH_FIELDS {
        for bad in ["ffmpeg.exe", r".\tools\ffmpeg.exe", "../ffmpeg.exe", up.as_str()] {
            let window = window_with(|s| set(s, bad.to_string()));
            assert!(check_window_settings(&window, None).is_err(), "{bad} accepted");
        }
    }
}

#[test]
fn ordinary_program_paths_and_empty_ones_are_accepted() {
    use crate::hardening::check_window_settings;
    let (_tmp, out, _other) = disk();
    let exe = put(&out, "ffmpeg.exe");
    let window = window_with(|s| {
        s.ffmpeg_path = Some(text(&exe).to_string());
        s.yt_dlp_path = Some(String::new());
        s.whisper_cli_path = Some("  ".to_string());
        s.whisper_models_dir = Some(text(&out).to_string());
        s.output_dir = Some(text(&out).to_string());
    });
    assert_eq!(check_window_settings(&window, None), Ok(()));
    assert_eq!(check_window_settings(&window_with(|_| {}), None), Ok(()));
}

#[test]
fn the_results_folder_from_the_window_must_be_absolute_and_a_share_only_the_saved_one() {
    use crate::hardening::{check_window_output_dir, check_window_settings};
    let (_tmp, out, _other) = disk();
    assert_eq!(check_window_output_dir(text(&out), None), Ok(()));
    assert!(check_window_output_dir("results", None).is_err());
    let up = format!("{}{}..", text(&out), std::path::MAIN_SEPARATOR);
    assert!(check_window_output_dir(&up, None).is_err());
    let share = r"\\host\share\v2t";
    assert!(check_window_output_dir(share, None).is_err());
    assert!(check_window_output_dir(share, Some(r"\\host\share\other")).is_err());
    let window = window_with(|s| s.output_dir = Some(share.to_string()));
    assert!(check_window_settings(&window, None).is_err());
    // Only Windows reads `\\host\share` as a full path; elsewhere it stays refused.
    if cfg!(windows) {
        assert_eq!(check_window_output_dir(share, Some(share)), Ok(()));
        assert_eq!(check_window_settings(&window, Some(share)), Ok(()));
    }
}
