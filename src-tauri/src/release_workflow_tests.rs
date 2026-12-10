//! Card 123: what can be checked of `.github/workflows/release.yml` without running it.

use std::path::Path;

/// The only actions the release may use: the commits already agreed for whisper-build.yml.
const ACTIONS: &[&str] = &[
    "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
    "actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9",
];

fn raw(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The workflow without comment lines.
fn workflow() -> String {
    raw("../.github/workflows/release.yml")
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .map(|l| format!("{l}\n"))
        .collect()
}

/// The text of one job: from `  <name>:` to the next job (two-space key) or the end.
fn job(text: &str, name: &str) -> String {
    let head = format!("  {name}:");
    let mut out = String::new();
    let mut inside = false;
    for l in text.lines() {
        let is_job_key = l.starts_with("  ") && !l.starts_with("   ") && l.trim_end().ends_with(':');
        if is_job_key {
            inside = l.trim_end() == head;
        }
        if inside {
            out.push_str(l);
            out.push('\n');
        }
    }
    assert!(!out.is_empty(), "job {name} not found");
    out
}

#[test]
fn card123_release_starts_only_on_version_tags() {
    let text = workflow();
    let triggers: Vec<&str> = text
        .lines()
        .skip_while(|l| l.trim_end() != "on:")
        .skip(1)
        .take_while(|l| l.starts_with(' ') || l.is_empty())
        .filter(|l| !l.trim().is_empty())
        .map(str::trim)
        .collect();
    assert_eq!(triggers, ["push:", "tags:", "- \"v*\""]);
    assert!(!text.contains("branches"));
    assert!(!text.contains("pull_request"));
    assert!(!text.contains("workflow_dispatch"));
}

/// The release is a draft the owner publishes by hand (it used to go public at once).
#[test]
fn card123_release_is_only_a_draft() {
    let text = workflow();
    assert!(!text.contains("releaseDraft: false"));
    assert!(!text.contains("--draft=false"));
    assert!(!text.contains("gh release edit"));
    let creates: Vec<&str> = text.lines().filter(|l| l.contains("gh release create")).collect();
    assert_eq!(creates.len(), 1, "one place creates the release");
    let publish = job(&text, "publish");
    assert!(publish.contains("gh release create"));
    assert!(publish.contains("--draft"));
    assert!(publish.contains("--verify-tag"));
    assert!(publish.contains("--notes-file"));
}

#[test]
fn card123_every_action_is_pinned_to_an_agreed_commit() {
    let text = workflow();
    let lines: Vec<&str> = text.lines().filter(|l| l.trim().trim_start_matches("- ").starts_with("uses:")).collect();
    assert!(!lines.is_empty());
    for l in &lines {
        let rest = l.trim().trim_start_matches("- ").trim_start_matches("uses:");
        let (action, comment) = rest.split_once('#').unwrap_or((rest, ""));
        let action = action.trim();
        let sha = action.rsplit_once('@').map(|(_, s)| s).unwrap_or("");
        assert!(sha.len() == 40 && sha.chars().all(|c| c.is_ascii_hexdigit()), "not pinned to a commit: {l}");
        assert!(comment.trim().starts_with('v'), "no version comment: {l}");
        assert!(ACTIONS.contains(&action), "commit not agreed: {action}");
    }
    // The old release used tauri-action, rust-toolchain, rust-cache and setup-node by tag.
    for gone in ["tauri-apps/tauri-action", "dtolnay/rust-toolchain", "Swatinem/rust-cache", "actions/setup-node", "actions/cache"] {
        assert!(!text.contains(gone), "{gone}");
    }
    // Every checkout leaves no token behind for the build steps.
    let checkouts = text.matches("uses: actions/checkout@").count();
    assert!(checkouts > 0);
    assert_eq!(text.matches("persist-credentials: false").count(), checkouts);
}

#[test]
fn card123_no_secrets_but_the_github_token_in_the_publish_job() {
    let text = raw("../.github/workflows/release.yml");
    for bad in ["ghp_", "gho_", "github_pat_", "-----BEGIN", "AKIA"] {
        assert!(!text.contains(bad), "{bad}");
    }
    let body = workflow();
    let uses: Vec<&str> = body.match_indices("secrets.").map(|(i, _)| &body[i..]).collect();
    assert_eq!(uses.len(), 1, "one reference to secrets");
    assert!(uses[0].starts_with("secrets.GITHUB_TOKEN }}"));
    assert!(job(&body, "publish").contains("secrets.GITHUB_TOKEN"));
}

#[test]
fn card123_permissions_are_minimal() {
    let text = workflow();
    assert!(text.contains("\npermissions:\n  contents: read\n"), "the default is read only");
    assert_eq!(text.matches("contents: write").count(), 1);
    assert_eq!(text.matches(": write").count(), 1, "nothing else may write");
    assert!(job(&text, "publish").contains("contents: write"));
}

#[test]
fn card123_holds_no_control_characters() {
    for rel in ["../.github/workflows/release.yml", "../.github/release-template.md"] {
        let text = raw(rel);
        let bad: Vec<_> = text.chars().filter(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')).collect();
        assert!(bad.is_empty(), "{rel}: control characters: {bad:?}");
    }
}

#[test]
fn card123_publish_checks_size_and_writes_sha256sums() {
    let publish = job(&workflow(), "publish");
    assert!(publish.contains("2147483648"), "every file under 2 GiB");
    assert!(publish.contains("node scripts/make-sha256sums.mjs"));
    assert!(publish.contains("SHA256SUMS"));
    // Size check and sums come before the release is created.
    let size = publish.find("2147483648").unwrap();
    let sums = publish.find("make-sha256sums").unwrap();
    let create = publish.find("gh release create").unwrap();
    assert!(size < create && sums < create);
}

#[test]
fn card123_builds_every_variant_and_keeps_msi_and_linux() {
    let text = workflow();
    // Standard: components downloaded by the manifest and checked by prepare-bundle itself.
    assert!(text.contains("node scripts/prepare-bundle.mjs --download"));
    assert!(text.contains("--config src-tauri/tauri.bundle.conf.json"));
    assert!(text.contains("--config src-tauri/tauri.lite.conf.json"));
    assert!(text.contains("node scripts/make-portable.mjs"));
    assert!(text.contains("node scripts/source-archive.mjs"));
    assert!(text.contains("licenses/"));
    // macOS Lite per arch; Standard macOS stays pending (no macOS components in the manifest).
    assert!(text.contains("aarch64-apple-darwin"));
    assert!(text.contains("x86_64-apple-darwin"));
    assert!(text.contains("--bundles dmg"));
    // The MSI and Linux builds of the old release stay (card 134 decides).
    assert!(text.contains("--bundles msi"));
    assert!(text.contains("ubuntu-22.04"));
    assert!(text.contains("deb,appimage"));
}

#[test]
fn card123_release_template_tells_what_to_download_and_warns() {
    let t = raw("../.github/release-template.md");
    for word in ["Standard", "Lite", "Portable", "macOS", "SHA256SUMS", "SmartScreen", "Smart App Control", "whisper"] {
        assert!(t.contains(word), "template lacks {word}");
    }
    assert!(t.contains("| "), "a table of what to download");
}
