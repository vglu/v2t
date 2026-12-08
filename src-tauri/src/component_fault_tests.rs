//! Card 116: a job error says by a code which component it is about.

use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

use crate::component_fault::{missing, spawn_failed};
use crate::components::{test_env, Manifest};

#[test]
fn a_missing_program_carries_its_code() {
    assert_eq!(
        missing("ffmpeg", "ffmpeg not found (x)"),
        "ffmpeg not found (x) [componentMissing:ffmpeg]"
    );
}

#[test]
fn a_program_that_is_not_there_to_start_is_missing() {
    let e = Error::from(ErrorKind::NotFound);
    let text = spawn_failed(Path::new("C:/a/yt-dlp.exe"), "Failed to spawn process", &e);
    assert!(text.starts_with("Failed to spawn process: "), "{text}");
    assert!(text.ends_with(" [componentMissing:yt-dlp]"), "{text}");
}

#[test]
fn a_program_that_does_not_start_is_broken() {
    let e = Error::other("not a valid application");
    for (program, name) in [
        ("C:/a/ffmpeg.exe", "ffmpeg"),
        ("C:/a/ffprobe.exe", "ffmpeg"),
        ("/opt/yt-dlp_macos", "yt-dlp"),
        ("C:/a/whisper-cli.exe", "whisper-cli"),
        ("C:/a/main.exe", "whisper-cli"),
        ("C:/a/deno.exe", "deno"),
    ] {
        let text = spawn_failed(Path::new(program), "Failed to spawn process", &e);
        assert!(text.ends_with(&format!(" [componentBroken:{name}]")), "{text}");
    }
}

/// A program folder with a bundled ffmpeg, and a store with a download of the offered version.
struct Layout {
    _dir: tempfile::TempDir,
    _guard: test_env::Guard,
    manifest: Manifest,
    exe_dir: PathBuf,
    store: PathBuf,
    own: PathBuf,
}

/// `bundled_version`: what the manifest says about the file beside the program.
fn layout(bundled_version: Option<&str>) -> Layout {
    let dir = tempfile::tempdir().unwrap();
    let (exe_dir, store) = (dir.path().join("app"), dir.path().join("components"));
    let mut manifest = Manifest::embedded().clone();
    let entry = manifest.components.iter_mut().find(|c| c.name == "ffmpeg").unwrap();
    entry.bundled_version = bundled_version.map(|v| match v {
        "offered" => entry.version.clone(),
        other => other.to_string(),
    });
    let own = dir.path().join("own").join("ffmpeg.exe");
    let entry = manifest.get("ffmpeg").unwrap().clone();
    let file = Path::new(&entry.entry).file_name().unwrap();
    for path in [exe_dir.join(file), own.clone()] {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
    }
    let guard = test_env::enter(test_env::Env {
        store: Some(store.clone()),
        manifest: Some(manifest.clone()),
        exe_dir: Some(exe_dir.clone()),
    });
    Layout { _dir: dir, _guard: guard, manifest, exe_dir, store, own }
}

impl Layout {
    /// What a download of the offered version leaves in the store.
    fn download(&self) {
        let e = self.manifest.get("ffmpeg").unwrap();
        let file = self.store.join("ffmpeg").join(&e.version).join(&e.entry);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"x").unwrap();
        let pointer = format!(r#"{{"version":1,"current":"{}","previous":null}}"#, e.version);
        std::fs::write(self.store.join("ffmpeg").join("pointer.json"), pointer).unwrap();
    }

    fn picked(&self) -> PathBuf {
        crate::components::pipeline_tool("ffmpeg").unwrap()
    }

    fn code_of(&self, program: &Path) -> String {
        let text = spawn_failed(program, "Failed to spawn process", &Error::other("x"));
        text.rsplit(' ').next().unwrap().to_string()
    }
}

#[test]
fn a_bundled_copy_that_a_download_would_not_replace_says_so() {
    let l = layout(Some("offered"));
    let bundled = l.picked();
    l.download();
    // The download of the same version changes nothing: the file beside the program still runs.
    assert_eq!(l.picked(), bundled);
    assert_eq!(l.code_of(&bundled), "[componentBundled:ffmpeg]");
}

#[test]
fn a_copy_that_a_download_replaces_is_broken() {
    let l = layout(None);
    let legacy = l.picked();
    assert_eq!(l.code_of(&legacy), "[componentBroken:ffmpeg]");
    l.download();
    assert_ne!(l.picked(), legacy);
    assert!(l.picked().starts_with(&l.store));
    assert_eq!(l.code_of(&l.picked()), "[componentBroken:ffmpeg]");
    assert!(legacy.starts_with(&l.exe_dir));
}

#[test]
fn a_program_of_ones_own_says_so() {
    let l = layout(None);
    assert_eq!(l.code_of(&l.own), "[componentOwn:ffmpeg]");
}

/// R4: only a program that could not be started is told as broken.
#[cfg(windows)]
#[tokio::test]
async fn a_failure_to_contain_a_started_program_carries_no_code() {
    use crate::component_fault::tree_failed;
    use crate::process_kill::{SpawnError, StreamingProcessTree};

    let fine = std::env::current_exe().unwrap();
    let mut cmd = tokio::process::Command::new(&fine);
    cmd.arg("--list").stdout(std::process::Stdio::null());
    let failed = StreamingProcessTree::spawn_with(&mut cmd, |_| Err(Error::other("no resume")))
        .err()
        .unwrap();
    assert!(matches!(failed, SpawnError::Contain(_)));
    let text = tree_failed(Path::new("C:/a/ffmpeg.exe"), "Failed to spawn process", &failed);
    assert_eq!(text, "Failed to spawn process: no resume");

    let mut cmd = tokio::process::Command::new("C:/nowhere/ffmpeg.exe");
    let failed = StreamingProcessTree::spawn(&mut cmd).err().unwrap();
    assert!(matches!(failed, SpawnError::Start(_)));
    let text = tree_failed(Path::new("C:/nowhere/ffmpeg.exe"), "Failed to spawn process", &failed);
    assert!(text.ends_with(" [componentMissing:ffmpeg]"), "{text}");
}

#[test]
fn a_summary_without_ffmpeg_for_frames_carries_the_code() {
    let dir = tempfile::tempdir().unwrap();
    let _guard = test_env::enter(test_env::Env {
        exe_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    });
    let text = crate::brief_pipeline::frames_ffmpeg(None).unwrap_err();
    assert!(text.ends_with(" [componentMissing:ffmpeg]"), "{text}");
}

/// R7: the sign-in check uses the same runtime as a download.
#[test]
fn the_sign_in_check_is_told_about_the_apps_deno() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = Manifest::embedded();
    let entry = manifest.get("deno").unwrap();
    let deno = dir.path().join(Path::new(&entry.entry).file_name().unwrap());
    std::fs::write(&deno, b"x").unwrap();
    let _guard = test_env::enter(test_env::Env {
        exe_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    });
    let args = crate::youtube_signin::check_args(&crate::settings::AppSettings::default()).to_vec();
    let at = args.iter().position(|a| a == "--js-runtimes").expect("--js-runtimes");
    assert_eq!(args[at + 1], format!("deno:{}", deno.display()));
}

#[test]
fn another_program_gets_no_code() {
    let e = Error::other("x");
    assert_eq!(
        spawn_failed(Path::new("C:/a/python.exe"), "Failed to spawn process", &e),
        "Failed to spawn process: x"
    );
}
