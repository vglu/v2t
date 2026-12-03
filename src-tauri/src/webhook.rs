//! Outgoing webhook delivery for the REST API (M2 wave).
//!
//! Single-shot POST with HMAC-SHA256 signature in `X-V2T-Signature` and an
//! idempotency token in `X-V2T-Delivery-Id`. Retries with exponential backoff
//! on transport errors and 5xx; best-effort overall — failures are reported
//! back to the caller but never block the originating job.
//!
//! A webhook goes only to this computer or to a host the user listed in
//! Settings. The name is resolved here, the addresses are checked and the
//! connection is pinned to them; redirects are not followed and no proxy is
//! used, so nothing else can pick the destination.

use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use hmac::{Hmac, Mac};
use reqwest::Url;
use serde::Serialize;
use sha2::Sha256;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

const MAX_ATTEMPTS: u32 = 3;
const BASE_BACKOFF: Duration = Duration::from_millis(500);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Delivery target metadata captured at job-submission time. Held in
/// `ApiJob.callback` so the dispatcher can read it without locking the registry
/// for the duration of the round-trip.
#[derive(Debug, Clone)]
pub struct WebhookTarget {
    pub url: String,
    pub secret: Option<String>,
    /// Hosts allowed besides localhost, 127.0.0.1 and ::1.
    pub allowed_hosts: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookPayload<'a, T: Serialize> {
    pub event: &'a str,
    pub job_id: &'a str,
    pub data: T,
}

/// Where an accepted URL points.
struct Destination {
    url: Url,
    /// Host as the URL parser normalised it, IPv6 without brackets.
    host: String,
    /// localhost, 127.0.0.1 or ::1.
    local: bool,
}

/// `host` in the form the URL parser gives it: lower case, punycode, canonical
/// IP, no brackets, no trailing dot. `None` for anything but a bare host.
fn normalize_host(host: &str) -> Option<String> {
    let host = host.trim();
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    // IPv6 is written differently by `std` and by the URL parser (IPv4-mapped).
    let authority = if bare.parse::<Ipv6Addr>().is_ok() {
        format!("[{bare}]")
    } else if bare.contains(['/', '\\', ':', '@', '?', '#', '[', ']']) {
        return None;
    } else {
        bare.to_string()
    };
    let url = Url::parse(&format!("http://{authority}/")).ok()?;
    let name = url
        .host_str()?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.');
    (!name.is_empty()).then(|| name.to_string())
}

fn check_url(url: &str, allowed_hosts: &[String]) -> Result<Destination, String> {
    let mut url =
        Url::parse(url).map_err(|e| format!("callback.url is not a valid URL: {e}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!(
            "callback.url must start with http:// or https:// (got '{}:')",
            url.scheme()
        ));
    }
    let raw = url.host_str().ok_or("callback.url has no host")?.to_string();
    // `host.` and `host` are one name. The request carries the form that is
    // checked and pinned, so the client has no other name to resolve.
    if raw.ends_with('.') {
        url.set_host(Some(raw.trim_end_matches('.')))
            .map_err(|e| format!("callback.url has no usable host: {e}"))?;
    }
    let host = url
        .host_str()
        .ok_or("callback.url has no host")?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let name = host.as_str();
    let local = matches!(name, "localhost" | "127.0.0.1" | "::1");
    let listed = allowed_hosts
        .iter()
        .filter_map(|h| normalize_host(h))
        .any(|h| h == name);
    if !local && !listed {
        return Err(format!(
            "callback.url host \"{name}\" is not allowed. Add \"{name}\" to Settings → REST API → \
             Webhook allowed hosts (without that list only localhost, 127.0.0.1 and ::1 are allowed)"
        ));
    }
    Ok(Destination { url, host, local })
}

/// The check made when a job is submitted: scheme and host name only. The
/// addresses behind the name are checked at delivery time.
pub fn validate_url(url: &str, allowed_hosts: &[String]) -> Result<(), String> {
    check_url(url, allowed_hosts).map(drop)
}

/// DNS rebinding guard. A local name must resolve to loopback only. A listed
/// name may resolve to a public or private-network address, never to this
/// computer, a link-local, unspecified or multicast one.
fn check_addresses(host: &str, local: bool, addrs: &[SocketAddr]) -> Result<(), String> {
    if addrs.is_empty() {
        return Err(format!("webhook host \"{host}\" has no address"));
    }
    for addr in addrs {
        let ip = addr.ip().to_canonical();
        let allowed = if local {
            ip.is_loopback()
        } else {
            let link_local = match ip {
                IpAddr::V4(v4) => v4.is_link_local() || v4.is_broadcast() || v4.octets()[0] == 0,
                IpAddr::V6(v6) => v6.segments()[0] & 0xffc0 == 0xfe80,
            };
            !(ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() || link_local)
        };
        if !allowed {
            return Err(format!(
                "webhook host \"{host}\" resolves to {ip}, which is not allowed for this name"
            ));
        }
    }
    Ok(())
}

/// A client that can reach the checked destination and nothing else.
async fn client_for(destination: &Destination) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy();
    // A literal address is what the user allowed; there is nothing to resolve.
    if destination.host.parse::<IpAddr>().is_err() {
        let name = destination.host.as_str();
        let port = destination.url.port_or_known_default().unwrap_or(80);
        let addrs: Vec<SocketAddr> =
            tokio::time::timeout(REQUEST_TIMEOUT, tokio::net::lookup_host((name, port)))
                .await
                .map_err(|_| format!("webhook resolve \"{name}\": timed out"))?
                .map_err(|e| format!("webhook resolve \"{name}\": {e}"))?
                .collect();
        check_addresses(name, destination.local, &addrs)?;
        builder = builder.resolve_to_addrs(name, &addrs);
    }
    builder.build().map_err(|e| format!("webhook client: {e}"))
}

fn sign_body(secret: &str, body: &[u8]) -> String {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key size");
    mac.update(body);
    hex::encode(mac.finalize().into_bytes())
}

/// Deliver a single webhook event. Returns `Ok(())` on 2xx, `Err(msg)` on the
/// final failure after all retries.
pub async fn deliver<T: Serialize>(
    target: &WebhookTarget,
    event: &str,
    job_id: &str,
    data: T,
) -> Result<(), String> {
    let body_struct = WebhookPayload { event, job_id, data };
    let body_bytes =
        serde_json::to_vec(&body_struct).map_err(|e| format!("webhook serialize: {e}"))?;
    let delivery_id = Uuid::new_v4().to_string();

    let destination = check_url(&target.url, &target.allowed_hosts)?;

    let mut last_err = String::new();

    for attempt in 0..MAX_ATTEMPTS {
        if attempt > 0 {
            // Exponential backoff with a small base — total wait under 2s for 3 tries.
            tokio::time::sleep(BASE_BACKOFF * (1 << (attempt - 1))).await;
        }

        // Resolved and checked again for every attempt.
        let client = match client_for(&destination).await {
            Ok(client) => client,
            Err(e) => {
                last_err = e;
                continue;
            }
        };

        let mut req = client
            .post(destination.url.clone())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header("X-V2T-Delivery-Id", &delivery_id)
            .header("X-V2T-Event", event);

        if let Some(ref secret) = target.secret {
            if !secret.is_empty() {
                req = req.header("X-V2T-Signature", sign_body(secret, &body_bytes));
            }
        }

        match req.body(body_bytes.clone()).send().await {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() {
                    return Ok(());
                }
                last_err = format!("webhook HTTP {status}");
                if status.is_redirection() {
                    return Err(format!("{last_err} (redirects are not followed)"));
                }
                // Don't retry 4xx — they won't get better.
                if status.is_client_error() {
                    return Err(last_err);
                }
            }
            Err(e) => {
                last_err = format!("webhook transport: {e}");
            }
        }
    }

    Err(last_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_signature_is_stable_hex() {
        let sig1 = sign_body("secret", b"{\"a\":1}");
        let sig2 = sign_body("secret", b"{\"a\":1}");
        assert_eq!(sig1, sig2);
        assert_eq!(sig1.len(), 64); // SHA-256 hex
    }

    #[test]
    fn hmac_changes_with_different_secret() {
        let a = sign_body("k1", b"hello");
        let b = sign_body("k2", b"hello");
        assert_ne!(a, b);
    }

    #[test]
    fn hmac_changes_with_different_body() {
        let a = sign_body("k", b"hello");
        let b = sign_body("k", b"world");
        assert_ne!(a, b);
    }

    fn addrs(ips: &[&str]) -> Vec<SocketAddr> {
        ips.iter()
            .map(|ip| SocketAddr::new(ip.parse().unwrap(), 80))
            .collect()
    }

    #[test]
    fn a_listed_name_may_not_resolve_to_this_computer_or_link_local() {
        for ip in [
            "127.0.0.1",
            "127.8.8.8",
            "0.0.0.0",
            "0.1.2.3",
            "169.254.169.254",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fe80::1",
            "ff02::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(check_addresses("h", false, &addrs(&[ip])).is_err(), "{ip}");
            // One bad address among good ones is enough.
            assert!(check_addresses("h", false, &addrs(&["192.0.2.1", ip])).is_err(), "{ip}");
        }
        let fine = addrs(&["192.0.2.1", "10.0.0.5", "192.168.1.2", "2001:db8::1", "fd00::1"]);
        assert!(check_addresses("h", false, &fine).is_ok());
        assert!(check_addresses("h", false, &[]).is_err());
    }

    #[test]
    fn localhost_must_resolve_to_loopback_only() {
        assert!(check_addresses("localhost", true, &addrs(&["127.0.0.1", "::1"])).is_ok());
        assert!(check_addresses("localhost", true, &addrs(&["127.0.0.1", "192.0.2.1"])).is_err());
    }

    #[test]
    fn list_entries_are_matched_as_hosts_only() {
        let allowed = |url: &str, entry: &str| validate_url(url, &[entry.to_string()]).is_ok();
        assert!(allowed("http://example.com./x", "EXAMPLE.com"));
        assert!(allowed("http://example.com/x", "example.com."));
        assert!(allowed("http://[fd00::1]:8/x", "fd00:0:0::1"));
        assert!(allowed("http://[fd00::1]/x", "[fd00::1]"));
        assert!(allowed("http://bücher.example/x", "bücher.example"));
        // Not a bare host: matches nothing.
        for entry in ["http://example.com", "example.com/x", "example.com:80", "a@example.com", "*", ""] {
            assert!(!allowed("http://example.com/x", entry), "{entry}");
        }
        assert!(!allowed("http://sub.example.com/x", "example.com"));
        assert!(!allowed("http://example.com/x", "sub.example.com"));
    }

    /// The name the addresses are pinned to must be the one the request carries,
    /// or the client would resolve it again on its own.
    #[test]
    fn the_request_names_exactly_the_checked_host() {
        let listed = ["example.com".to_string()];
        for url in ["http://example.com./x", "http://localhost./x", "http://[::1]:8/x"] {
            let d = check_url(url, &listed).ok().expect(url);
            let sent = d.url.host_str().unwrap().trim_start_matches('[').trim_end_matches(']');
            assert_eq!(sent, d.host, "{url}");
            assert!(!d.host.ends_with('.'), "{url}");
        }
    }

    #[test]
    fn an_ipv4_mapped_entry_matches_the_same_address_in_a_url() {
        let listed = ["::ffff:192.0.2.1".to_string()];
        assert!(validate_url("http://[::ffff:192.0.2.1]/x", &listed).is_ok());
    }

    #[tokio::test]
    async fn delivery_checks_the_list_itself() {
        let target = WebhookTarget {
            url: "http://hooks.example.invalid/x".into(),
            secret: None,
            allowed_hosts: Vec::new(),
        };
        let error = deliver(&target, "e", "api-1", ()).await.unwrap_err();
        assert!(error.contains("is not allowed"), "{error}");
    }

    #[tokio::test]
    async fn localhost_by_name_is_resolved_and_reached() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = axum::Router::new().route("/", axum::routing::post(|| async {}));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let target = WebhookTarget {
            url: format!("http://localhost:{port}/"),
            secret: None,
            allowed_hosts: Vec::new(),
        };
        deliver(&target, "e", "api-1", ()).await.unwrap();
    }
}
