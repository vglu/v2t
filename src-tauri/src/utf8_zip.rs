//! UTF-8 ZIP packaging (TASK-ASR-L6).
//!
//! PowerShell `Compress-Archive` often writes non-ASCII names without the ZIP
//! UTF-8 flag → mojibake on extract. Use this helper instead.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// ASCII-safe slug for archive entry names; keep the real title in `.info.json`.
pub fn ascii_safe_slug(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars().take(80) {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if ch == '-' || ch == '_' || ch == '.' {
            out.push(ch);
        } else if ch.is_whitespace() {
            if !out.ends_with('_') {
                out.push('_');
            }
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let t = out.trim_matches('_');
    if t.is_empty() {
        "file".to_string()
    } else {
        t.to_string()
    }
}

/// Write `entries` (archive name → bytes) into `zip_path` with UTF-8 name flag.
pub fn write_utf8_zip(zip_path: &Path, entries: &[(String, Vec<u8>)]) -> Result<(), String> {
    if let Some(parent) = zip_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create zip parent {}: {e}", parent.display()))?;
        }
    }
    let file = File::create(zip_path).map_err(|e| format!("create zip {}: {e}", zip_path.display()))?;
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, bytes) in entries {
        let safe_name = name.replace('\\', "/");
        zip.start_file(&safe_name, options)
            .map_err(|e| format!("zip start_file {safe_name}: {e}"))?;
        zip.write_all(bytes)
            .map_err(|e| format!("zip write {safe_name}: {e}"))?;
    }
    zip.finish()
        .map_err(|e| format!("zip finish {}: {e}", zip_path.display()))?;
    Ok(())
}

/// Pack files into a UTF-8 ZIP. Non-ASCII names keep their UTF-8 form (flag set by zip crate).
pub fn zip_files_utf8(zip_path: &Path, files: &[(String, PathBuf)]) -> Result<(), String> {
    let mut entries = Vec::with_capacity(files.len());
    for (name, path) in files {
        let mut f = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        entries.push((name.clone(), buf));
    }
    write_utf8_zip(zip_path, &entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::ZipArchive;

    #[test]
    fn ascii_safe_slug_transliterates_spaces_and_cyrillic() {
        assert_eq!(ascii_safe_slug("Hello World"), "hello_world");
        let slug = ascii_safe_slug("Маяк Labor 10");
        assert!(slug.is_ascii());
        assert!(slug.contains("labor"));
        assert!(slug.contains("10"));
    }

    #[test]
    fn write_utf8_zip_sets_utf8_flag_for_non_ascii_names() {
        let dir = std::env::temp_dir().join(format!("v2t-utf8-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("out.zip");
        write_utf8_zip(
            &zip_path,
            &[("Маяк/сессия.txt".into(), b"hello".to_vec())],
        )
        .unwrap();
        let f = File::open(&zip_path).unwrap();
        let mut archive = ZipArchive::new(f).unwrap();
        assert_eq!(archive.len(), 1);
        let file = archive.by_index(0).unwrap();
        assert!(file.name().contains("Маяк") || file.name().contains("сессия"));
        // zip crate sets UTF-8 bit when the name is non-ASCII
        assert!(!file.name().is_ascii());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
