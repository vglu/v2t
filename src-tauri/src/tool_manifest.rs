//! Embedded `tools.manifest.json`: pinned download URLs and their SHA-256.

use serde::Deserialize;
use std::sync::OnceLock;

const MANIFEST_STR: &str = include_str!("../tools.manifest.json");

#[derive(Debug, Clone, Deserialize)]
pub struct ToolDownloadEntry {
    /// Empty only for an entry marked `"official_build": false`: there is nothing to download.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub sha256: String,
}

/// The expected checksum in the form it is compared in (lower case). Nothing may be downloaded
/// without one: call this before the first request.
pub(crate) fn require_sha256(tool: &str, value: &str) -> Result<String, String> {
    let sum = value.trim().to_ascii_lowercase();
    if sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(sum);
    }
    Err(format!(
        "{tool}: not downloaded, because there is no valid SHA-256 (64 hex characters) to verify it with. Update v2t, or install {tool} yourself and set its path in Settings."
    ))
}

#[derive(Debug, Deserialize)]
struct ToolsManifestFile {
    #[serde(default)]
    schema_version: u32,
    windows: WindowsSection,
    macos: MacosSection,
}

#[derive(Debug, Deserialize)]
struct WindowsSection {
    yt_dlp_exe: ToolDownloadEntry,
    ffmpeg_zip: ToolDownloadEntry,
    whisper_zip_cpu: ToolDownloadEntry,
    whisper_zip_cublas: ToolDownloadEntry,
    whisper_zip_vulkan: ToolDownloadEntry,
    deno_zip: ToolDownloadEntry,
}

#[derive(Debug, Deserialize)]
struct MacosSection {
    yt_dlp: ToolDownloadEntry,
    ffmpeg_darwin_arm64: ToolDownloadEntry,
    ffmpeg_darwin_x64: ToolDownloadEntry,
    deno_darwin_arm64: ToolDownloadEntry,
    deno_darwin_x64: ToolDownloadEntry,
}

#[allow(dead_code)]
pub struct ToolsManifest {
    pub windows_yt_dlp_exe: ToolDownloadEntry,
    pub windows_ffmpeg_zip: ToolDownloadEntry,
    pub windows_whisper_zip_cpu: ToolDownloadEntry,
    pub windows_whisper_zip_cublas: ToolDownloadEntry,
    pub windows_whisper_zip_vulkan: ToolDownloadEntry,
    pub windows_deno_zip: ToolDownloadEntry,
    pub macos_yt_dlp: ToolDownloadEntry,
    pub macos_ffmpeg_darwin_arm64: ToolDownloadEntry,
    pub macos_ffmpeg_darwin_x64: ToolDownloadEntry,
    pub macos_deno_darwin_arm64: ToolDownloadEntry,
    pub macos_deno_darwin_x64: ToolDownloadEntry,
}

static MANIFEST: OnceLock<ToolsManifest> = OnceLock::new();

pub fn tools_manifest() -> &'static ToolsManifest {
    MANIFEST.get_or_init(|| {
        let f: ToolsManifestFile =
            serde_json::from_str(MANIFEST_STR).expect("tools.manifest.json must parse");
        let _ = f.schema_version;
        ToolsManifest {
            windows_yt_dlp_exe: f.windows.yt_dlp_exe,
            windows_ffmpeg_zip: f.windows.ffmpeg_zip,
            windows_whisper_zip_cpu: f.windows.whisper_zip_cpu,
            windows_whisper_zip_cublas: f.windows.whisper_zip_cublas,
            windows_whisper_zip_vulkan: f.windows.whisper_zip_vulkan,
            windows_deno_zip: f.windows.deno_zip,
            macos_yt_dlp: f.macos.yt_dlp,
            macos_ffmpeg_darwin_arm64: f.macos.ffmpeg_darwin_arm64,
            macos_ffmpeg_darwin_x64: f.macos.ffmpeg_darwin_x64,
            macos_deno_darwin_arm64: f.macos.deno_darwin_arm64,
            macos_deno_darwin_x64: f.macos.deno_darwin_x64,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every download entry of the manifest file as written, so a new one cannot escape the rules.
    fn raw_entries() -> Vec<(String, serde_json::Value)> {
        let manifest: serde_json::Value = serde_json::from_str(MANIFEST_STR).expect("json");
        let mut entries = Vec::new();
        for section in ["windows", "macos"] {
            for (name, entry) in manifest[section].as_object().expect("section") {
                entries.push((format!("{section}.{name}"), entry.clone()));
            }
        }
        entries
    }

    #[test]
    fn embedded_manifest_parses() {
        let m = tools_manifest();
        assert!(m.windows_yt_dlp_exe.url.contains("yt-dlp"));
        assert!(m.windows_ffmpeg_zip.url.contains("win64-gpl"));
        assert!(m.windows_whisper_zip_cpu.url.contains("whisper-bin-x64"));
        assert!(m.windows_whisper_zip_cublas.url.contains("whisper-cublas"));
        assert!(m.macos_yt_dlp.url.contains("yt-dlp_macos"));
    }

    #[test]
    fn every_downloadable_entry_is_pinned_and_has_a_sha256() {
        let mut problems = Vec::new();
        for (name, entry) in raw_entries() {
            let sha = entry["sha256"].as_str().unwrap_or("");
            let Some(url) = entry["url"].as_str() else {
                // Without an address the entry must say why, instead of looking forgotten.
                if entry["official_build"] != serde_json::Value::Bool(false) {
                    problems.push(format!("{name}: no url and not marked official_build=false"));
                }
                if !sha.is_empty() {
                    problems.push(format!("{name}: a checksum without an url"));
                }
                continue;
            };
            if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                problems.push(format!("{name}: sha256 is not 64 hex characters: {sha:?}"));
            }
            if !url.starts_with("https://") {
                problems.push(format!("{name}: not https: {url}"));
            }
            for moving in ["releases/latest", "download/latest"] {
                if url.contains(moving) {
                    problems.push(format!("{name}: moving address ({moving}): {url}"));
                }
            }
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// yt-dlp is pinned to the release whose checksums were read from the official
    /// `SHA2-256SUMS` file and the GitHub release API (card 66, 03.12.2026). Both sources agreed.
    #[test]
    fn yt_dlp_is_pinned_to_release_2026_11_23_with_its_official_checksums() {
        let expected = [
            (
                "windows.yt_dlp_exe",
                "https://github.com/yt-dlp/yt-dlp/releases/download/2026.11.23/yt-dlp.exe",
                "622ed48023cac1daa52a3bf3a6ac38f03514de214b5f0fa069389fd0f6d17e5c",
            ),
            (
                "macos.yt_dlp",
                "https://github.com/yt-dlp/yt-dlp/releases/download/2026.11.23/yt-dlp_macos",
                "57654854886d0398a798895aadf5173e2749fbb5e249b9f3728022ab376e11fb",
            ),
        ];
        let entries = raw_entries();
        for (name, url, sha) in expected {
            let entry = entries
                .iter()
                .find(|(n, _)| n == name)
                .unwrap_or_else(|| panic!("manifest has no entry {name}"));
            assert_eq!(entry.1["url"].as_str(), Some(url), "{name} url");
            assert_eq!(entry.1["sha256"].as_str(), Some(sha), "{name} sha256");
        }
    }

    #[test]
    fn only_vulkan_has_no_download() {
        let without_url: Vec<String> = raw_entries()
            .into_iter()
            .filter(|(_, entry)| entry["url"].as_str().unwrap_or("").is_empty())
            .map(|(name, _)| name)
            .collect();
        assert_eq!(without_url, ["windows.whisper_zip_vulkan"]);
    }

    #[test]
    fn each_platform_gets_its_own_deno_archive() {
        let m = tools_manifest();
        for (entry, file) in [
            (&m.windows_deno_zip, "/deno-x86_64-pc-windows-msvc.zip"),
            (&m.macos_deno_darwin_arm64, "/deno-aarch64-apple-darwin.zip"),
            (&m.macos_deno_darwin_x64, "/deno-x86_64-apple-darwin.zip"),
        ] {
            assert!(entry.url.ends_with(file), "{}", entry.url);
        }
    }

    #[test]
    fn deno_is_listed_in_the_manifest() {
        let names: Vec<String> = raw_entries().into_iter().map(|(name, _)| name).collect();
        for wanted in [
            "windows.deno_zip",
            "macos.deno_darwin_arm64",
            "macos.deno_darwin_x64",
        ] {
            assert!(names.iter().any(|n| n == wanted), "{wanted} is missing");
        }
    }
}
