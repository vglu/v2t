//! Sending a request to the model service of a Brief: temporary failures are
//! tried again a few times.
//!
//! Stop needs no care here: the caller drops the future, the wait included.

use std::time::Duration;

#[derive(Debug, Clone, Copy)]
pub(crate) struct RetryPolicy {
    /// Requests in all, the first one included.
    pub attempts: u32,
    /// Wait before the second request; doubles before each next one.
    pub delay: Duration,
    /// Longest wait, also when the service asks for more.
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            attempts: 3,
            delay: Duration::from_secs(2),
            max_delay: Duration::from_secs(30),
        }
    }
}

fn is_temporary(status: u16) -> bool {
    matches!(status, 429 | 500 | 502 | 503 | 504)
}

/// Seconds of a `Retry-After` header; the date form is not read.
fn retry_after(response: &reqwest::Response) -> Option<Duration> {
    response
        .headers()
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
        .map(Duration::from_secs)
}

/// The first answer that is not a temporary failure, or the last one. A request
/// that could not be sent is not repeated.
pub(crate) async fn send(
    request: reqwest::RequestBuilder,
    policy: RetryPolicy,
) -> Result<reqwest::Response, reqwest::Error> {
    let mut delay = policy.delay;
    let mut left = policy.attempts.max(1) - 1;
    let mut next = Some(request);
    loop {
        let current = next.take().expect("a request is left to send");
        // A body that cannot be copied leaves a single attempt.
        next = (left > 0).then(|| current.try_clone()).flatten();
        let response = current.send().await?;
        if next.is_none() || !is_temporary(response.status().as_u16()) {
            return Ok(response);
        }
        let wait = retry_after(&response).map_or(delay, |asked| asked.max(delay));
        tokio::time::sleep(wait.min(policy.max_delay)).await;
        delay = delay.saturating_mul(2);
        left -= 1;
    }
}
