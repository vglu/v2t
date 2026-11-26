//! What every request to the Gemini API shares: how the key travels and how it is kept
//! out of error texts.
//!
//! Error texts reach the UI, the log, the REST job record, SQLite and the webhook.

/// The HTTP client for every request that carries the key.
pub(crate) fn client() -> reqwest::Client {
    reqwest::Client::new()
}

/// The key goes in this header, never in the query string.
pub(crate) const API_KEY_HEADER: &str = "x-goog-api-key";

/// The key as it is sent. A pasted key may carry spaces or a line break, which a header
/// value must not.
pub(crate) fn header_key(api_key: &str) -> &str {
    api_key.trim()
}

/// Cut the key out of a response body: Google may echo it back, e.g.
/// "Consumer 'api_key:...' has been suspended".
///
/// Call it on the whole body, before any truncation, so that a key cut in two
/// cannot survive.
pub(crate) fn redact_key(body: &str, api_key: &str) -> String {
    let key = header_key(api_key);
    if key.is_empty() {
        return body.to_string();
    }
    body.replace(key, "[redacted]")
}
