//! What every request to the Gemini API shares: how the key travels and how it is kept
//! out of error texts.
//!
//! Error texts reach the UI, the log, the REST job record, SQLite and the webhook.

use reqwest::header::HeaderValue;
use reqwest::redirect::Policy;

/// The key goes in this header, never in the query string.
const API_KEY_HEADER: &str = "x-goog-api-key";

/// The HTTP client for every request that carries the key.
///
/// reqwest keeps a custom header across redirects, whatever the target, so this client
/// follows a redirect only within the origin (scheme, host, port) it first asked. A
/// redirect elsewhere is not followed: the 3xx response is what the caller gets.
pub(crate) fn client() -> reqwest::Client {
    same_origin_builder()
        .build()
        // `reqwest::Client::new()` panics on the same failure.
        .expect("failed to build the Gemini HTTP client")
}

/// A client builder with that redirect rule, for any request that carries a key
/// or the user's text.
pub(crate) fn same_origin_builder() -> reqwest::ClientBuilder {
    let same_origin_only = Policy::custom(|attempt| {
        let same_origin = attempt
            .previous()
            .first()
            .is_some_and(|first| first.origin() == attempt.url().origin());
        if same_origin {
            // The default policy keeps its limit on the number of hops.
            Policy::default().redirect(attempt)
        } else {
            attempt.stop()
        }
    });
    reqwest::Client::builder().redirect(same_origin_only)
}

/// The key as it is sent. A pasted key may carry spaces or a line break, which a header
/// value must not.
fn header_key(api_key: &str) -> &str {
    api_key.trim()
}

/// Add the key to a request. The value is marked sensitive, so that `Debug` output of the
/// headers does not show it.
pub(crate) fn with_key(request: reqwest::RequestBuilder, api_key: &str) -> reqwest::RequestBuilder {
    let key = header_key(api_key);
    match HeaderValue::from_str(key) {
        Ok(mut value) => {
            value.set_sensitive(true);
            request.header(API_KEY_HEADER, value)
        }
        // Not a legal header value: reqwest reports that when the request is sent.
        Err(_) => request.header(API_KEY_HEADER, key),
    }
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
