//! Nothing is installed without a checksum, and an archive cannot write outside its folder
//! (card 42).
//!
//! Same rules as `tool_download_tests.rs`: the install functions behind the Tauri commands,
//! temporary folders and a local HTTP server on 127.0.0.1 only. The hostile archive names point
//! inside the temporary folder of the test, so even unprotected code cannot damage anything else.

use std::io::{Cursor, Write};

use flate2::write::GzEncoder;
use zip::ZipArchive;

use super::tests::{
    assert_tree, expected, good_zip, old_media, old_whisper, payload, run_deno, run_media,
    run_whisper, serve, serve_with, sha256, sink, snapshot, source, Reply, Sandbox, Server,
    WHISPER_EXE,
};
use super::*;

// ── A download without a valid checksum is refused before the network ─────────

fn invalid_sums() -> Vec<String> {
    vec![
        String::new(),
        "   ".to_string(),
        "abc".to_string(),
        "a".repeat(63),
        "a".repeat(65),
        "g".repeat(64),
    ]
}

#[track_caller]
fn assert_refused<T>(result: Result<T, String>, server: &Server, bad: &str) {
    let error = match result {
        Ok(_) => panic!("installed with the checksum {bad:?}"),
        Err(e) => e,
    };
    assert!(error.contains("SHA-256"), "unclear error for {bad:?}: {error}");
    assert_eq!(
        server.requested_paths(),
        Vec::<String>::new(),
        "the network was used with the checksum {bad:?}"
    );
}

#[tokio::test]
async fn yt_dlp_without_a_valid_checksum_is_refused_before_the_network() {
    for bad in invalid_sums() {
        let sandbox = Sandbox::new();
        old_media(&sandbox);
        let before = snapshot(&sandbox.bin);
        let yt = payload("NEW-YT");
        let server = serve(vec![("/yt", Reply::Body(yt))]);

        let result = run_media(
            sandbox.bin.clone(),
            source(&server, "/yt", bad.clone()),
            source(&server, "/ff", sha256(b"ff")),
        )
        .await;

        assert_refused(result, &server, &bad);
        assert_tree(&snapshot(&sandbox.bin), &before, "the old tools changed");
    }
}

/// The ffmpeg entry is checked before yt-dlp is fetched: nothing is half-updated.
#[tokio::test]
async fn ffmpeg_without_a_valid_checksum_is_refused_before_the_network() {
    for bad in invalid_sums() {
        let sandbox = Sandbox::new();
        old_media(&sandbox);
        let before = snapshot(&sandbox.bin);
        let yt = payload("NEW-YT");
        let zip = good_zip(&[("build/bin/ffmpeg.exe", &payload("NEW-FFMPEG"))]);
        let server = serve(vec![
            ("/yt", Reply::Body(yt.clone())),
            ("/ff", Reply::Body(zip)),
        ]);

        let result = run_media(
            sandbox.bin.clone(),
            source(&server, "/yt", sha256(&yt)),
            source(&server, "/ff", bad.clone()),
        )
        .await;

        assert_refused(result, &server, &bad);
        assert_tree(&snapshot(&sandbox.bin), &before, "the old tools changed");
    }
}

#[tokio::test]
async fn whisper_without_a_valid_checksum_is_refused_before_the_network() {
    for bad in invalid_sums() {
        let sandbox = Sandbox::new();
        old_whisper(&sandbox);
        let before = snapshot(&sandbox.bin);
        let zip = good_zip(&[(WHISPER_EXE, &payload("NEW-WHISPER"))]);
        let server = serve(vec![("/whisper", Reply::Body(zip))]);

        let result = run_whisper(sandbox.bin.clone(), source(&server, "/whisper", bad.clone())).await;

        assert_refused(result, &server, &bad);
        assert_tree(&snapshot(&sandbox.bin), &before, "the old whisper folder changed");
    }
}

#[tokio::test]
async fn deno_without_a_valid_checksum_is_refused_before_the_network() {
    for bad in invalid_sums() {
        let sandbox = Sandbox::new();
        sandbox.write("deno.exe", &payload("OLD-DENO"));
        let before = snapshot(&sandbox.bin);
        let zip = good_zip(&[("deno.exe", &payload("NEW-DENO"))]);
        let server = serve(vec![("/deno", Reply::Body(zip))]);

        let result = run_deno(sandbox.bin.clone(), source(&server, "/deno", bad.clone())).await;

        assert_refused(result, &server, &bad);
        assert_tree(&snapshot(&sandbox.bin), &before, "the old Deno changed");
    }
}

#[tokio::test]
async fn an_upper_case_checksum_is_accepted() {
    let sandbox = Sandbox::new();
    let new = payload("NEW-DENO");
    let zip = good_zip(&[("deno.exe", &new)]);
    let server = serve(vec![("/deno", Reply::Body(zip.clone()))]);

    run_deno(
        sandbox.bin.clone(),
        source(&server, "/deno", sha256(&zip).to_ascii_uppercase()),
    )
    .await
    .expect("install");

    assert_tree(
        &snapshot(&sandbox.bin),
        &expected(&[("deno.exe", Some(&new))]),
        "wrong result",
    );
}

// ── Vulkan: upstream publishes no build ───────────────────────────────────────

/// What the manifest says about Vulkan: no address and no checksum.
#[tokio::test]
async fn vulkan_without_an_official_build_fails_clearly_and_touches_nothing() {
    let sandbox = Sandbox::new();
    old_whisper(&sandbox);
    sandbox.write("whisper-cpp-vulkan/whisper-cli.exe", &payload("OWN-VULKAN"));
    sandbox.write(".v2t-part-whisper-cli-killed/half.dll", &payload("HALF"));
    let before = snapshot(sandbox.root());
    let entry = ToolDownloadEntry {
        url: String::new(),
        sha256: String::new(),
    };

    let error = download_whisper_cli_windows(
        &sandbox.bin,
        &sink(),
        WhisperAcceleration::Vulkan,
        &entry,
        &CancellationToken::new(),
    )
    .await
    .expect_err("there is nothing to download");

    for part in ["Vulkan", "no official", "CPU", "CUDA", "whisper-cli"] {
        assert!(error.contains(part), "'{part}' is missing from: {error}");
    }
    assert_tree(&snapshot(sandbox.root()), &before, "something changed");
}

/// The entry the command really passes. The address is checked first: this test must never be
/// able to reach the internet.
#[tokio::test]
async fn vulkan_from_the_embedded_manifest_reports_the_missing_build() {
    let entry = &tools_manifest().windows_whisper_zip_vulkan;
    assert!(entry.url.is_empty(), "Vulkan got a download address: {}", entry.url);
    let sandbox = Sandbox::new();

    let error = download_whisper_cli_windows(
        &sandbox.bin,
        &sink(),
        resolve_whisper_acceleration(WhisperAcceleration::Vulkan),
        entry,
        &CancellationToken::new(),
    )
    .await
    .expect_err("there is nothing to download");

    assert!(error.contains("no official Vulkan build"), "unclear error: {error}");
    assert_tree(&snapshot(&sandbox.bin), &expected(&[]), "something was created");
}

// ── Hostile archives ──────────────────────────────────────────────────────────

/// Names that are not safe to run through unprotected code, so they are checked on the rule alone.
#[test]
fn only_plain_relative_names_are_accepted() {
    for name in [
        "whisper-cli.exe",
        "models/read me.v1.8..txt",
        ".keep",
        "console.dll",
        "com.dll",
    ] {
        assert!(safe_relative_path(name).is_some(), "{name} was refused");
    }
    for name in [
        "",
        ".",
        "..",
        "../x",
        "a/../../x",
        "a/./x",
        "a//x",
        "/x",
        "//server/share/x",
        "C:x",
        "C:/x",
        ".. /x",
        ".../x",
        "x.",
        "x ",
        "x:stream",
        "x\0",
        "NUL",
        "nul.dll",
        "a/COM1",
        "lpt9.txt",
        "aux /x",
    ] {
        assert_eq!(safe_relative_path(name), None, "{name:?} was accepted");
    }
}

/// A folder entry is not written as a file, but a hostile one still rejects the archive.
#[tokio::test]
async fn whisper_zip_with_a_hostile_folder_entry_is_rejected() {
    let sandbox = Sandbox::new();
    old_whisper(&sandbox);
    let before = snapshot(sandbox.root());
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    writer.start_file(WHISPER_EXE, options).expect("entry");
    writer.write_all(&payload("NEW-WHISPER")).expect("data");
    writer
        .add_directory("Release/../escaped-folder/", options)
        .expect("folder entry");
    let zip = writer.finish().expect("zip").into_inner();
    assert_zip_has_entry(&zip, "Release/../escaped-folder/");
    let server = serve(vec![("/whisper", Reply::Body(zip.clone()))]);

    let error = run_whisper(sandbox.bin.clone(), source(&server, "/whisper", sha256(&zip)))
        .await
        .expect_err("a hostile folder entry");

    assert!(error.contains("unsafe path"), "unclear error: {error}");
    assert_tree(&snapshot(sandbox.root()), &before, "something changed");
}

/// Entry names that try to leave the destination folder. All targets are inside `root`.
fn hostile_names(root: &Path) -> Vec<String> {
    let target = root.join("escaped.txt");
    let target = target.to_string_lossy().into_owned();
    let (drive, rooted) = target.split_at(2);
    assert!(drive.ends_with(':'), "the temp folder is not on a drive: {target}");
    vec![
        "Release/../escaped.txt".to_string(),
        "release/../../escaped.txt".to_string(),
        "Release/sub/../../../escaped.txt".to_string(),
        "Release\\..\\escaped.txt".to_string(),
        // Absolute paths: rooted, with a drive, and the two UNC forms.
        format!("Release/{}", rooted.replace('\\', "/")),
        format!("Release/{}", target.replace('\\', "/")),
        format!("Release/{target}"),
        format!("Release/\\\\?\\{target}"),
        "Release/\\\\127.0.0.1\\v2t-no-such-share\\escaped.txt".to_string(),
        // An NTFS alternate data stream.
        "Release/whisper-cli.exe:hidden".to_string(),
    ]
}

fn assert_zip_has_entry(bytes: &[u8], name: &str) {
    let archive = ZipArchive::new(Cursor::new(bytes)).expect("fixture zip");
    assert!(
        archive.file_names().any(|n| n == name),
        "the fixture lost the hostile name {name}"
    );
}

#[tokio::test]
async fn whisper_zip_that_leaves_its_folder_is_rejected_as_a_whole() {
    let mut problems = Vec::new();
    let count = hostile_names(Sandbox::new().root()).len();
    for index in 0..count {
        let sandbox = Sandbox::new();
        old_whisper(&sandbox);
        let before = snapshot(sandbox.root());
        let name = hostile_names(sandbox.root()).swap_remove(index);
        // A valid executable comes first: without the check the install would succeed.
        let zip = good_zip(&[
            (WHISPER_EXE, &payload("NEW-WHISPER")),
            (name.as_str(), &payload("EVIL")),
        ]);
        assert_zip_has_entry(&zip, &name);
        let server = serve(vec![("/whisper", Reply::Body(zip.clone()))]);

        let result = run_whisper(sandbox.bin.clone(), source(&server, "/whisper", sha256(&zip))).await;

        match result {
            Ok(_) => problems.push(format!("{name}: installed")),
            Err(e) if !e.contains("unsafe path") => {
                problems.push(format!("{name}: unclear error: {e}"))
            }
            Err(_) => {}
        }
        let after = snapshot(sandbox.root());
        if after != before {
            let changed: Vec<&String> = after
                .iter()
                .filter(|(path, content)| before.get(*path) != Some(*content))
                .map(|(path, _)| path)
                .collect();
            problems.push(format!("{name}: changed on disk: {changed:?}"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[tokio::test]
async fn whisper_zip_with_ordinary_subfolders_still_installs() {
    let sandbox = Sandbox::new();
    let zip = good_zip(&[
        (WHISPER_EXE, &payload("NEW-WHISPER")),
        ("Release/models/read me.v1.8..txt", &payload("NOTE")),
        ("outside-release.txt", &payload("IGNORED")),
    ]);
    let server = serve(vec![("/whisper", Reply::Body(zip.clone()))]);

    run_whisper(sandbox.bin.clone(), source(&server, "/whisper", sha256(&zip)))
        .await
        .expect("install");

    assert_tree(
        &snapshot(&sandbox.bin),
        &expected(&[
            ("whisper-cpp-cpu", None),
            ("whisper-cpp-cpu/models", None),
            ("whisper-cpp-cpu/models/read me.v1.8..txt", Some(&payload("NOTE"))),
            ("whisper-cpp-cpu/whisper-cli.exe", Some(&payload("NEW-WHISPER"))),
        ]),
        "wrong result",
    );
}

/// ffmpeg and Deno take one entry and write it to a fixed name: the name in the zip is never used
/// as a path.
#[tokio::test]
async fn ffmpeg_entry_name_is_never_used_as_a_path() {
    let sandbox = Sandbox::new();
    let yt = payload("NEW-YT");
    let ff = payload("NEW-FFMPEG");
    let zip = good_zip(&[("../../escaped/bin/ffmpeg.exe", &ff)]);
    assert_zip_has_entry(&zip, "../../escaped/bin/ffmpeg.exe");
    let server = serve(vec![
        ("/yt", Reply::Body(yt.clone())),
        ("/ff", Reply::Body(zip.clone())),
    ]);

    run_media(
        sandbox.bin.clone(),
        source(&server, "/yt", sha256(&yt)),
        source(&server, "/ff", sha256(&zip)),
    )
    .await
    .expect("install");

    assert_tree(
        &snapshot(sandbox.root()),
        &expected(&[
            ("bin", None),
            ("bin/ffmpeg.exe", Some(&ff)),
            ("bin/yt-dlp.exe", Some(&yt)),
        ]),
        "something was written elsewhere",
    );
}

#[tokio::test]
async fn deno_entry_name_is_never_used_as_a_path() {
    let sandbox = Sandbox::new();
    let new = payload("NEW-DENO");
    let zip = good_zip(&[("../../deno.exe", &new)]);
    assert_zip_has_entry(&zip, "../../deno.exe");
    let server = serve(vec![("/deno", Reply::Body(zip.clone()))]);

    run_deno(sandbox.bin.clone(), source(&server, "/deno", sha256(&zip)))
        .await
        .expect("install");

    assert_tree(
        &snapshot(sandbox.root()),
        &expected(&[("bin", None), ("bin/deno.exe", Some(&new))]),
        "something was written elsewhere",
    );
}

// ── The Homebrew bottle (macOS code, plain enough to be verified here) ────────

const TOKEN_ROUTE: &str = "/token?scope=repository%3Ahomebrew%2Fcore%2Fwhisper-cpp%3Apull";

enum TarItem<'a> {
    File(&'a str, &'a [u8]),
    Symlink(&'a str, &'a str),
}

/// Writes the name bytes directly: `tar::Builder` refuses `..` in names, an attacker does not.
fn tar_gz(items: &[TarItem<'_>]) -> Vec<u8> {
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    for item in items {
        let mut header = tar::Header::new_gnu();
        let (name, data): (&str, &[u8]) = match item {
            TarItem::File(name, data) => {
                header.set_entry_type(tar::EntryType::Regular);
                (name, data)
            }
            TarItem::Symlink(name, target) => {
                header.set_entry_type(tar::EntryType::Symlink);
                header.set_link_name(target).expect("link name");
                (name, &[])
            }
        };
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.set_size(data.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        builder.append(&header, data).expect("tar entry");
    }
    let mut encoder = builder.into_inner().expect("tar finish");
    encoder.flush().expect("flush");
    encoder.finish().expect("gzip finish")
}

/// Formula API, token service and blob store of one bottle. `sum` is what the formula declares.
fn bottle_server(bottle: Vec<u8>, sum: String) -> Server {
    serve_with(move |base| {
        let file = serde_json::json!({ "url": format!("{base}/blob"), "sha256": sum });
        let formula = serde_json::json!({
            "bottle": { "stable": { "files": { "sonoma": file, "arm64_sequoia": file } } }
        });
        vec![
            ("/formula", Reply::Body(formula.to_string().into_bytes())),
            (TOKEN_ROUTE, Reply::Body(br#"{"token":"test"}"#.to_vec())),
            ("/blob", Reply::Body(bottle)),
        ]
    })
}

/// Runs the bottle chain into `<bin>/staged`, as the macOS install does.
async fn run_bottle(sandbox: &Sandbox, server: &Server) -> Result<PathBuf, String> {
    crate::whisper_bottle_macos::download_whisper_cli_from_bottle(
        &sink(),
        &sandbox.bin.join("staged"),
        &format!("{}/formula", server.base),
        &format!("{}/token?scope=", server.base),
        &CancellationToken::new(),
    )
    .await
}

#[tokio::test]
async fn bottle_without_a_valid_checksum_is_refused_before_the_download() {
    for bad in invalid_sums() {
        let sandbox = Sandbox::new();
        let bottle = tar_gz(&[TarItem::File("whisper-cpp/1.0/bin/whisper-cli", b"binary")]);
        let server = bottle_server(bottle, bad.clone());

        let error = run_bottle(&sandbox, &server)
            .await
            .expect_err("installed without a checksum");

        assert!(error.contains("SHA-256"), "unclear error for {bad:?}: {error}");
        assert_eq!(server.requested_paths(), ["/formula"], "checksum {bad:?}");
        assert_tree(
            &snapshot(&sandbox.bin),
            &expected(&[("staged", None)]),
            "something was written",
        );
    }
}

#[tokio::test]
async fn bottle_entry_name_is_never_used_as_a_path() {
    let sandbox = Sandbox::new();
    let bottle = tar_gz(&[TarItem::File("../../bin/whisper-cli", b"binary")]);
    let server = bottle_server(bottle.clone(), sha256(&bottle));

    run_bottle(&sandbox, &server).await.expect("install");

    assert_eq!(server.requested_paths(), ["/formula", TOKEN_ROUTE, "/blob"]);
    assert_tree(
        &snapshot(sandbox.root()),
        &expected(&[
            ("bin", None),
            ("bin/staged", None),
            ("bin/staged/whisper-cli", Some(b"binary")),
        ]),
        "something was written elsewhere",
    );
}

/// A link entry carries no data: copying it would "install" an empty executable.
#[tokio::test]
async fn bottle_link_entry_is_skipped_in_favour_of_the_real_file() {
    let sandbox = Sandbox::new();
    let bottle = tar_gz(&[
        TarItem::Symlink("whisper-cpp/1.0/bin/whisper-cli", "../libexec/whisper-cli"),
        TarItem::File("whisper-cpp/1.0/libexec/whisper-cli", b"binary"),
    ]);
    let server = bottle_server(bottle.clone(), sha256(&bottle));

    let exe = run_bottle(&sandbox, &server).await.expect("install");

    assert_eq!(std::fs::read(exe).expect("installed file"), b"binary");
}

#[tokio::test]
async fn bottle_with_only_a_link_or_an_empty_file_is_an_error() {
    let bottles = [
        tar_gz(&[TarItem::Symlink("whisper-cpp/1.0/bin/whisper-cli", "/etc/passwd")]),
        tar_gz(&[TarItem::File("whisper-cpp/1.0/bin/whisper-cli", b"")]),
    ];
    for bottle in bottles {
        let sandbox = Sandbox::new();
        let server = bottle_server(bottle.clone(), sha256(&bottle));

        let result = run_bottle(&sandbox, &server).await;

        assert!(result.is_err(), "an empty executable was installed");
    }
}
