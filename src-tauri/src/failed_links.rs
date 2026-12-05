use std::collections::HashSet;
use std::fs;
use std::path::Path;

fn normalize_url_for_retry(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    // Remove list/index/start_radio query params, same intent as
    // src/components/QueuePanel.tsx → stripPlaylistParams.
    let (base, query_plus_frag) = match trimmed.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (trimmed, None),
    };

    let query_plus_frag = match query_plus_frag {
        Some(q) => q,
        None => return base.to_string(),
    };

    let (query, frag) = query_plus_frag.split_once('#').map_or((query_plus_frag, None), |(q, f)| (q, Some(f)));

    let mut kept: Vec<&str> = Vec::new();
    for kv in query.split('&') {
        if kv.is_empty() {
            continue;
        }
        let (k, _v) = kv.split_once('=').map_or((kv, ""), |p| (p.0, p.1));
        let key = k.trim();
        if key.eq_ignore_ascii_case("list")
            || key.eq_ignore_ascii_case("index")
            || key.eq_ignore_ascii_case("start_radio")
        {
            continue;
        }
        kept.push(kv);
    }

    let mut out = String::from(base);
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(f) = frag {
        out.push('#');
        out.push_str(f);
    }
    out
}

/// Adds to a links file the `urls` it does not hold yet, compared after
/// `normalize_url_for_retry`. The lines already there stay as they are, except
/// those named in `moved`. Returns how many lines the file then holds.
fn add_links(path: &Path, urls: &[String], moved: &HashSet<String>) -> Result<u32, String> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        // A file that cannot be read must not be written over.
        Err(e) => return Err(format!("Read links file failed: {e}")),
    };

    let mut lines: Vec<&str> = Vec::new();
    let mut seen = HashSet::new();
    for line in raw.lines() {
        let t = line.trim_start_matches('\u{feff}').trim();
        if t.is_empty() {
            continue;
        }
        let norm = normalize_url_for_retry(t);
        if !moved.contains(&norm) {
            seen.insert(norm);
            lines.push(line);
        }
    }
    for url in urls {
        let norm = normalize_url_for_retry(url);
        if !moved.contains(&norm) && seen.insert(norm) {
            lines.push(url);
        }
    }

    let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
    fs::write(path, body).map_err(|e| format!("Write links file failed: {e}"))?;
    Ok(lines.len() as u32)
}

/// Add the failed URLs to a links file, which is created when it is missing.
/// Nothing saved earlier is dropped: the app does not know which of those links
/// have been downloaded since. A link that turned out to be unsupported moves to
/// `<name>.unsupported.txt` next to the file.
///
/// If `copy_to_dir` is provided, the same links are also added to a file of the
/// same name there.
pub fn save_failed_links_sidecar(
    links_file_path: &Path,
    failed_urls: &[String],
    unsupported_urls: &[String],
    copy_to_dir: Option<&Path>,
) -> Result<u32, String> {
    let failed_urls_trimmed: Vec<String> = failed_urls
        .iter()
        .map(|u| u.trim())
        .filter(|u| !u.is_empty())
        .map(|u| u.to_string())
        .collect();

    if failed_urls_trimmed.is_empty() {
        return Ok(0);
    }

    let unsupported_urls_trimmed: Vec<String> = unsupported_urls
        .iter()
        .map(|u| u.trim())
        .filter(|u| !u.is_empty())
        .map(|u| u.to_string())
        .collect();

    let mut unsupported_norm = HashSet::new();
    for u in &unsupported_urls_trimmed {
        unsupported_norm.insert(normalize_url_for_retry(u));
    }

    let basename = links_file_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Invalid links file path basename".to_string())?;

    let unsupported_file_path = {
        let parent = links_file_path
            .parent()
            .ok_or_else(|| "links file parent is missing".to_string())?;
        let stem = links_file_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(basename);
        parent.join(format!("{stem}.unsupported.txt"))
    };

    // Ensure parent dir exists.
    if let Some(parent) = links_file_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Create links file parent failed: {e}"))?;
    }

    // The unsupported file first: a link must be there before it leaves the other.
    if !unsupported_urls_trimmed.is_empty() {
        add_links(&unsupported_file_path, &unsupported_urls_trimmed, &HashSet::new())?;
    }

    let count = add_links(links_file_path, &failed_urls_trimmed, &unsupported_norm)?;

    if let Some(copy_dir) = copy_to_dir {
        let _ = fs::create_dir_all(copy_dir);
        add_links(&copy_dir.join(basename), &failed_urls_trimmed, &unsupported_norm)?;
    }

    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_strips_list_params() {
        let in_url = "https://youtu.be/abc?list=PLx&index=3&start_radio=1&v=abc";
        let out = normalize_url_for_retry(in_url);
        assert!(!out.contains("list="));
        assert!(!out.contains("index="));
        assert!(!out.contains("start_radio="));
        assert!(out.contains("v=abc"));
    }

    #[test]
    fn excludes_unsupported_from_broken_links_and_writes_sidecar() {
        let tmp = std::env::temp_dir().join(format!(
            "v2t-failed-links-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let broken_path = tmp.join("broken_links.txt");
        fs::write(
            &broken_path,
            "https://tiktok.com/@user\nhttps://example.com/video1\n",
        )
        .unwrap();

        let failed_urls = vec![
            "https://example.com/video1".to_string(),
            "https://tiktok.com/@user".to_string(),
        ];
        let unsupported_urls = vec!["https://tiktok.com/@user".to_string()];

        let saved = save_failed_links_sidecar(
            &broken_path,
            &failed_urls,
            &unsupported_urls,
            None,
        )
        .unwrap();
        assert_eq!(saved, 1);

        let broken_body = fs::read_to_string(&broken_path).unwrap();
        assert!(broken_body.contains("https://example.com/video1"));
        assert!(!broken_body.contains("https://tiktok.com/@user"));

        let unsupported_path = tmp.join("broken_links.unsupported.txt");
        let unsupported_body = fs::read_to_string(&unsupported_path).unwrap();
        assert!(unsupported_body.contains("https://tiktok.com/@user"));
        assert!(!unsupported_body.contains("https://example.com/video1"));

        let _ = fs::remove_dir_all(&tmp);
    }

    fn lines(path: &Path) -> Vec<String> {
        fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn urls(list: &[&str]) -> Vec<String> {
        list.iter().map(|u| u.to_string()).collect()
    }

    #[test]
    fn adds_new_links_and_keeps_the_saved_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let broken = tmp.path().join("broken_links.txt");
        // No line break at the end, as a hand-edited file may have.
        fs::write(&broken, "https://example.com/a\nhttps://youtu.be/b?list=PL1").unwrap();

        let failed = urls(&[
            "https://example.com/c",
            "https://youtu.be/b",
            "https://example.com/c",
        ]);
        let saved = save_failed_links_sidecar(&broken, &failed, &[], Some(tmp.path())).unwrap();

        assert_eq!(saved, 3);
        assert_eq!(
            lines(&broken),
            urls(&[
                "https://example.com/a",
                "https://youtu.be/b?list=PL1",
                "https://example.com/c",
            ])
        );
    }

    #[test]
    fn a_copy_elsewhere_keeps_its_own_lines() {
        let tmp = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let copy = other.path().join("broken_links.txt");
        fs::write(&copy, "https://example.com/old\n").unwrap();

        let broken = tmp.path().join("broken_links.txt");
        let failed = urls(&["https://example.com/c"]);
        save_failed_links_sidecar(&broken, &failed, &[], Some(other.path())).unwrap();

        assert_eq!(
            lines(&copy),
            urls(&["https://example.com/old", "https://example.com/c"])
        );
    }

    #[test]
    fn adds_new_unsupported_links_and_keeps_the_saved_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let broken = tmp.path().join("broken_links.txt");
        let sidecar = tmp.path().join("broken_links.unsupported.txt");
        fs::write(&sidecar, "https://tiktok.com/photo/1\n").unwrap();

        let failed = urls(&["https://example.com/c"]);
        let unsupported = urls(&["https://tiktok.com/photo/2", "https://tiktok.com/photo/1"]);
        save_failed_links_sidecar(&broken, &failed, &unsupported, None).unwrap();

        assert_eq!(
            lines(&sidecar),
            urls(&["https://tiktok.com/photo/1", "https://tiktok.com/photo/2"])
        );
    }

    #[test]
    fn writes_unsupported_sidecar_when_main_file_is_new() {
        let tmp = std::env::temp_dir().join(format!(
            "v2t-failed-links-{}-{}-new",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let broken_path = tmp.join("broken_links.txt");

        let failed_urls = vec!["https://example.com/video1".to_string()];
        let unsupported_urls = vec![
            "https://tiktok.com/photo/123".to_string(),
            "https://tiktok.com/photo/123".to_string(),
        ];

        let saved = save_failed_links_sidecar(
            &broken_path,
            &failed_urls,
            &unsupported_urls,
            None,
        )
        .unwrap();
        assert_eq!(saved, 1);

        let unsupported_path = tmp.join("broken_links.unsupported.txt");
        let unsupported_body = fs::read_to_string(&unsupported_path).unwrap();
        assert!(unsupported_body.contains("https://tiktok.com/photo/123"));
        // De-dup.
        assert_eq!(
            unsupported_body.lines().filter(|l| !l.trim().is_empty()).count(),
            1
        );

        let _ = fs::remove_dir_all(&tmp);
    }
}

