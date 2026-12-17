//! The Hugging Face token belonged to the removed pyannote speaker separation. Nothing reads or
//! writes it any more; this only deletes the entry an older version left in the OS credential
//! store.

const SERVICE: &str = "com.v2t.app";
const ACCOUNT: &str = "hf_token";

/// Delete the leftover entry. A missing entry or a store that cannot be reached is not an error.
pub fn forget() {
    if let Ok(entry) = keyring::Entry::new(SERVICE, ACCOUNT) {
        let _ = entry.delete_credential();
    }
}
