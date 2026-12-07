//! Card 114: what can be checked of `.github/workflows/whisper-build.yml` without running it.

use std::path::Path;

const WHISPER_COMMIT: &str = "96ec4d9823e9d0211944172da35f9f29134af990";
const ACTIONS: &[&str] = &[
    "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
    "actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9",
    "humbletim/setup-vulkan-sdk@c25f41106918cde0bf347e6f201277392b3a9e9d",
];

/// The workflow without comment lines.
fn workflow() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.github/workflows/whisper-build.yml");
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .map(|l| format!("{l}\n"))
        .collect()
}

#[test]
fn card114_workflow_starts_only_by_hand() {
    let text = workflow();
    let triggers: Vec<&str> = text
        .lines()
        .skip_while(|l| l.trim_end() != "on:")
        .skip(1)
        .take_while(|l| l.starts_with(' ') || l.is_empty())
        .filter(|l| !l.trim().is_empty())
        .map(str::trim)
        .collect();
    assert_eq!(triggers, ["workflow_dispatch:"]);
}

#[test]
fn card114_workflow_may_only_read_and_uses_no_secrets() {
    let text = workflow();
    assert!(text.contains("permissions:\n  contents: read\n"));
    assert_eq!(text.matches("permissions:").count(), 1);
    assert!(!text.contains(": write"));
    assert!(!text.contains("secrets."));
}

#[test]
fn card114_workflow_actions_are_pinned_to_the_agreed_commits() {
    let text = workflow();
    let used: Vec<&str> = text
        .lines()
        .filter_map(|l| l.trim().trim_start_matches("- ").strip_prefix("uses:"))
        .map(|rest| rest.split('#').next().unwrap_or("").trim())
        .collect();
    assert!(!used.is_empty());
    for action in &used {
        assert!(ACTIONS.contains(action), "not pinned or not agreed: {action}");
    }
    for action in ACTIONS {
        assert!(used.contains(action), "missing: {action}");
    }
}

#[test]
fn card114_workflow_builds_the_pinned_whisper_commit() {
    let text = workflow();
    assert!(text.contains(&format!("WHISPER_COMMIT: {WHISPER_COMMIT}")));
    assert!(text.contains("repository: ggml-org/whisper.cpp"));
    // Every checkout is whisper.cpp at the commit (not a tag), and is checked.
    let checkouts = text.matches("uses: actions/checkout@").count();
    assert_eq!(text.matches("repository: ggml-org/whisper.cpp").count(), checkouts);
    assert_eq!(text.matches("ref: ${{ env.WHISPER_COMMIT }}").count(), checkouts);
    assert_eq!(text.matches("rev-parse HEAD").count(), checkouts);
}

/// What goes into a release is not built from a cache an earlier run could have filled.
#[test]
fn card114_workflow_does_not_cache_the_vulkan_sdk() {
    let text = workflow();
    let setups = text.matches("uses: humbletim/setup-vulkan-sdk@").count();
    assert_eq!(text.matches("vulkan-use-cache: false").count(), setups);
    assert!(!text.contains("vulkan-use-cache: true"));
}

#[test]
fn card114_workflow_publishes_sums_and_licenses_for_both_systems() {
    let text = workflow();
    let uploads = text.matches("uses: actions/upload-artifact@").count();
    assert_eq!(uploads, 2, "one for the Windows matrix, one for the macOS matrix");
    // Lines of the upload lists, not the steps that write these files.
    let published = |file: &str| text.lines().filter(|l| l.trim() == file).count();
    assert_eq!(published("out/SHA256SUMS"), uploads);
    assert_eq!(published("out/LICENSES.txt"), uploads);
    assert!(text.contains("-DGGML_VULKAN=1"));
    assert!(text.contains("-DBUILD_SHARED_LIBS=OFF"));
    // A build tied to the processor of the runner would crash on other computers.
    assert_eq!(text.matches("-DGGML_NATIVE=OFF").count(), uploads);
}
