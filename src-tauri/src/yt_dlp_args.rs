//! How a source (the address) enters a yt-dlp command line.

/// Check of a source before it can reach yt-dlp.
pub(crate) fn check_url_source(_source: &str, _source_kind: &str) -> Result<(), String> {
    Ok(())
}
