//! The key of the OpenAI-compatible Brief service belongs to the address it was
//! saved with. The credential store keeps both in one entry, so that a changed
//! or lost settings file cannot send the key somewhere else.

/// `scheme://host:port` of an address; empty when it is not one.
pub(crate) fn origin_of(address: &str) -> String {
    match reqwest::Url::parse(address.trim()) {
        Ok(url) if url.has_host() => url.origin().ascii_serialization(),
        _ => String::new(),
    }
}

/// The entry of the credential store.
pub(crate) fn entry(origin: &str, key: &str) -> String {
    format!("{origin}\n{key}")
}

/// `(origin, key)` of an entry.
pub(crate) fn split(entry: &str) -> (&str, &str) {
    entry.split_once('\n').unwrap_or(("", entry))
}

/// The entry to store for `key` when the settings name `address`: a key that was
/// not typed anew stays with the address it was saved with.
pub(crate) fn entry_to_save(previous: Option<&str>, key: &str, address: &str) -> String {
    match previous.map(split) {
        Some((origin, stored)) if stored == key && !origin.is_empty() => entry(origin, key),
        _ => entry(&origin_of(address), key),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum KeyChoice {
    Send(String),
    NoKey,
    /// The saved key belongs to another address.
    Withheld,
}

/// What to send to `address` for the key in the settings, given the stored
/// entry. A key that differs from the stored one was typed for this address.
pub(crate) fn choose(stored: Option<&str>, typed: &str, address: &str) -> KeyChoice {
    if typed.trim().is_empty() {
        return KeyChoice::NoKey;
    }
    match stored.map(split) {
        Some((origin, key))
            if key == typed && !origin.is_empty() && origin != origin_of(address) =>
        {
            KeyChoice::Withheld
        }
        _ => KeyChoice::Send(typed.trim().to_string()),
    }
}
