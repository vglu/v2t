//! whisper-cli in the component manifest (ADR 0006): the four own builds of whisper.cpp v1.9.6,
//! published in the release `whisper-cli-v1.9.6` of this repository. Entries per platform, the
//! Standard installer takes only the processor build, and the pipeline picks the build by the
//! acceleration setting. No network.

use super::*;
use crate::settings::WhisperAcceleration;

const RELEASE: &str = "https://github.com/vglu/v2t/releases/download/whisper-cli-v1.9.6/";
const COMMIT: &str = "96ec4d9823e9d0211944172da35f9f29134af990";
/// Hosts a component of the real manifest may be downloaded from.
const ALLOWED_HOSTS: &[&str] = &["github.com"];

fn raw() -> Manifest {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/components.manifest.json")).unwrap();
    Manifest::parse(&text).expect("components.manifest.json breaks the manifest rules")
}

fn on(platform: &str, name: &str) -> ComponentEntry {
    raw()
        .for_platform(Some(platform))
        .get(name)
        .unwrap_or_else(|| panic!("{platform}: no entry {name:?}"))
        .clone()
}

/// (platform, component, archive, sha256, size, file)
const BUILDS: [(&str, &str, &str, &str, u64, &str); 4] = [
    (
        "windows-x64",
        "whisper-cli",
        "whisper-cli-v1.9.6-windows-x64-cpu.zip",
        "3e3a3b8fc28f41bc7e7f4d4b1244709dd16ef1329f85e352c0a4a33a6639addc",
        1_121_350,
        "whisper-cli.exe",
    ),
    (
        "windows-x64",
        "whisper-cli-vulkan",
        "whisper-cli-v1.9.6-windows-x64-vulkan.zip",
        "45637b3399fb41a7b2fe1e31fbebf4165ffde788e865ca5d14a0d869aad5ab21",
        13_587_348,
        "whisper-cli.exe",
    ),
    (
        "macos-arm64",
        "whisper-cli",
        "whisper-cli-v1.9.6-macos-arm64.zip",
        "d1d1c21cc50a55e544775ea70dc940f10a91fc54d784bdfa0c98a1504f80c8ef",
        2_133_499,
        "whisper-cli",
    ),
    (
        "macos-x64",
        "whisper-cli",
        "whisper-cli-v1.9.6-macos-x64.zip",
        "ecd4167ed61ef516374590b2e9b2992fdaf85b107a8d9a86ed5c115851c73f92",
        2_320_145,
        "whisper-cli",
    ),
];

#[test]
fn the_manifest_pins_the_four_whisper_cli_builds_of_the_release() {
    for (platform, name, archive, sum, size, file) in BUILDS {
        let e = on(platform, name);
        let what = format!("{platform}/{name}");
        assert_eq!(e.platform.as_deref(), Some(platform), "{what}: platform");
        assert_eq!(e.version, "1.9.6", "{what}: version");
        assert_eq!(e.url, format!("{RELEASE}{archive}"), "{what}: url");
        assert_eq!(e.sha256, sum, "{what}: sha256");
        assert_eq!(e.size, size, "{what}: size");
        assert_eq!(e.archive, ArchiveKind::Zip, "{what}: a zip");
        assert_eq!(e.files, [file], "{what}: files");
        assert_eq!(e.entry, file, "{what}: entry");
        assert_eq!(e.probe_args, ["--help"], "{what}: probe_args");
        assert_eq!(e.license.as_deref(), Some(if name == "whisper-cli-vulkan" { "MIT AND (Apache-2.0 OR MIT)" } else { "MIT" }));
        let license_file = e.license_file.clone().unwrap();
        let on_disk = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(&license_file);
        let text = std::fs::read_to_string(&on_disk).unwrap_or_else(|x| panic!("{what}: {license_file}: {x}"));
        assert!(text.contains("Permission is hereby granted, free of charge"), "{what}: the MIT text itself");
        assert!(!text.contains("placeholder"), "{what}: not a placeholder");
        assert!(e.source_url.as_deref().is_some_and(|s| s.contains(COMMIT)), "{what}: source at the pinned commit");
    }
}

#[test]
fn only_the_processor_build_goes_into_the_standard_installer() {
    assert!(on("windows-x64", "whisper-cli").in_standard());
    assert!(!on("windows-x64", "whisper-cli-vulkan").in_standard(), "Vulkan is downloaded on request");
    // The other entries keep their meaning: no field = in the installer.
    for name in ["yt-dlp", "deno", "ffmpeg"] {
        assert!(on("windows-x64", name).in_standard(), "{name}");
    }
}

#[test]
fn every_url_of_the_manifest_is_https_on_an_allowed_host_and_carries_its_version() {
    for e in &raw().components {
        let url = reqwest::Url::parse(&e.url).unwrap_or_else(|x| panic!("{}: {x}", e.name));
        assert_eq!(url.scheme(), "https", "{}", e.name);
        let host = url.host_str().unwrap_or_default();
        assert!(host_allowed(host, ALLOWED_HOSTS), "{}: host {host}", e.name);
        assert!(url_allowed(&url, false), "{}", e.name);
        assert!(is_sha256(&e.sha256), "{}: sha256 is 64 hex", e.name);
        assert!(plain_token(&e.version) && e.url.contains(&e.version), "{}: version {}", e.name, e.version);
    }
}

#[test]
fn url_allowed_lets_the_whisper_cli_release_through() {
    let u = |s: &str| reqwest::Url::parse(s).unwrap();
    for (_, _, archive, ..) in BUILDS {
        assert!(url_allowed(&u(&format!("{RELEASE}{archive}")), false), "{archive}");
    }
    assert!(!url_allowed(&u(&format!("http://github.com/vglu/v2t/releases/download/whisper-cli-v1.9.6/x.zip")), false));
}

// ---------- platforms ----------

fn one(name: &str, platform: Option<&str>) -> String {
    let p = platform.map(|p| format!(r#""platform":"{p}","#)).unwrap_or_default();
    format!(
        r#"{{"name":"{name}","version":"1.0",{p}"url":"https://github.com/a/b/releases/download/1.0/t.zip","size":10,"sha256":"{}","files":["t.exe"],"entry":"t.exe","probe_args":["-h"]}}"#,
        "a".repeat(64)
    )
}

fn manifest_of(entries: &[String]) -> Result<Manifest, ComponentError> {
    Manifest::parse(&format!(r#"{{"schema_version":1,"components":[{}]}}"#, entries.join(",")))
}

#[test]
fn one_name_on_several_platforms_is_one_component_on_each() {
    let m = manifest_of(&[
        one("w", Some("windows-x64")),
        one("w", Some("macos-arm64")),
        one("w", Some("macos-x64")),
        one("all", None),
    ])
    .unwrap();
    for p in PLATFORMS {
        let here = m.for_platform(Some(p));
        let names: Vec<&str> = here.components.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["w", "all"], "{p}");
        assert_eq!(here.get("w").unwrap().platform.as_deref(), Some(p));
    }
    // A platform without builds keeps only what is for every platform.
    let names: Vec<String> = m.for_platform(None).components.into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["all"]);
}

#[test]
fn a_name_twice_on_one_platform_is_refused() {
    for pair in [
        [one("w", Some("windows-x64")), one("w", Some("windows-x64"))],
        [one("w", None), one("w", Some("macos-x64"))],
        [one("w", None), one("w", None)],
    ] {
        assert!(matches!(manifest_of(&pair), Err(ComponentError::Manifest(_))), "{pair:?}");
    }
}

#[test]
fn an_unknown_platform_is_refused() {
    for p in ["linux-x64", "windows", "", "Windows-x64"] {
        assert!(matches!(manifest_of(&[one("w", Some(p))]), Err(ComponentError::Manifest(_))), "{p:?}");
    }
}

#[test]
fn the_embedded_manifest_holds_only_what_this_platform_runs() {
    let here = current_platform();
    for e in &Manifest::embedded().components {
        assert!(e.platform.is_none() || e.platform.as_deref() == here, "{}: {:?}", e.name, e.platform);
    }
    let names: Vec<&str> = Manifest::embedded().components.iter().map(|c| c.name.as_str()).collect();
    if cfg!(all(windows, target_arch = "x86_64")) {
        assert!(names.contains(&"whisper-cli") && names.contains(&"whisper-cli-vulkan"), "{names:?}");
    }
    if cfg!(target_os = "macos") {
        assert!(names.contains(&"whisper-cli") && !names.contains(&"whisper-cli-vulkan"), "{names:?}");
    }
}

#[tokio::test]
async fn the_window_is_told_which_entries_are_builds_for_this_platform() {
    let m = manifest_of(&[one("w", Some("windows-x64")), one("all", None)]).unwrap().for_platform(Some("windows-x64"));
    let tmp = tempfile::tempdir().unwrap();
    let list = ComponentManager::new(
        tmp.path().to_path_buf(),
        m,
        "3.0.0",
        HttpFetch::for_tests(),
        ProcessLaunch,
        BusyRegistry::default(),
    )
    .statuses()
    .await;
    let by: HashMap<&str, bool> = list.iter().map(|s| (s.name.as_str(), s.platform_build)).collect();
    assert_eq!(by["w"], true);
    assert_eq!(by["all"], false);
}

// ---------- which build runs ----------

fn whisper_manifest() -> Manifest {
    let entry = |name: &str, bundle: bool| {
        format!(
            r#"{{"name":"{name}","version":"1.9.6","url":"https://github.com/vglu/v2t/releases/download/whisper-cli-v1.9.6/{name}.zip","size":10,"sha256":"{}","files":["whisper-cli.exe"],"entry":"whisper-cli.exe","probe_args":["--help"]{}}}"#,
            "b".repeat(64),
            if bundle { "" } else { r#","bundle":false"# }
        )
    };
    manifest_of(&[entry("whisper-cli", true), entry("whisper-cli-vulkan", false)]).unwrap()
}

fn put(store: &Path, name: &str) -> PathBuf {
    let dir = store.join(name).join("1.9.6");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("whisper-cli.exe"), b"exe").unwrap();
    std::fs::write(store.join(name).join("pointer.json"), r#"{"version":1,"current":"1.9.6","previous":null}"#).unwrap();
    dir.join("whisper-cli.exe")
}

#[test]
fn the_acceleration_setting_picks_the_installed_build() {
    use WhisperAcceleration::{Auto, Cpu, Cuda, Vulkan};
    let tmp = tempfile::tempdir().unwrap();
    let (store, exe_dir) = (tmp.path().join("components"), tmp.path().join("app"));
    std::fs::create_dir_all(&exe_dir).unwrap();
    let m = whisper_manifest();
    let pick = |acc| whisper_cli_in(Some(&store), &m, acc, Some(&exe_dir));

    // Nothing installed: nothing to run.
    for acc in [Auto, Cpu, Cuda, Vulkan] {
        assert_eq!(pick(acc), None, "{acc:?}");
    }
    // Only the processor build: every setting runs it (CUDA builds come from a path of one's own).
    let cpu = put(&store, "whisper-cli");
    for acc in [Auto, Cpu, Cuda, Vulkan] {
        assert_eq!(pick(acc), Some(cpu.clone()), "{acc:?}");
    }
    // The Vulkan build too: Vulkan and Auto take it, CPU and CUDA keep the processor build.
    let vulkan = put(&store, "whisper-cli-vulkan");
    assert_eq!(pick(Vulkan), Some(vulkan.clone()));
    assert_eq!(pick(Auto), Some(vulkan.clone()));
    assert_eq!(pick(Cpu), Some(cpu.clone()));
    assert_eq!(pick(Cuda), Some(cpu));
}

#[test]
fn only_the_vulkan_build_is_not_run_for_the_processor_setting() {
    let tmp = tempfile::tempdir().unwrap();
    let store = tmp.path().join("components");
    let m = whisper_manifest();
    let vulkan = put(&store, "whisper-cli-vulkan");
    assert_eq!(whisper_cli_in(Some(&store), &m, WhisperAcceleration::Vulkan, None), Some(vulkan));
    assert_eq!(whisper_cli_in(Some(&store), &m, WhisperAcceleration::Cpu, None), None);
}

#[test]
fn the_processor_build_beside_the_program_is_run_and_is_never_taken_for_vulkan() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, exe_dir) = (tmp.path().join("components"), tmp.path().join("app"));
    std::fs::create_dir_all(&exe_dir).unwrap();
    std::fs::write(exe_dir.join("whisper-cli.exe"), b"bundled cpu").unwrap();
    let m = whisper_manifest();
    // The Standard installer: whisper-cli.exe beside the program is the processor build.
    let cpu = hints_for(m.get("whisper-cli").unwrap(), None, Some(&exe_dir), None);
    assert_eq!(cpu.legacy, Some(exe_dir.join("whisper-cli.exe")));
    // The Vulkan component is never in the installer: the same file is not its copy.
    let vulkan = hints_for(m.get("whisper-cli-vulkan").unwrap(), None, Some(&exe_dir), None);
    assert_eq!((vulkan.bundled, vulkan.legacy), (None, None));
    assert_eq!(tool_in(Some(&store), &m, "whisper-cli-vulkan", Some(&exe_dir)), None);
    assert_eq!(
        whisper_cli_in(Some(&store), &m, WhisperAcceleration::Vulkan, Some(&exe_dir)),
        Some(exe_dir.join("whisper-cli.exe"))
    );
}
