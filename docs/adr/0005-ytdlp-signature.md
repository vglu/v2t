# 0005. yt-dlp: check `SHA2-256SUMS.sig` with a key built into the app

Status: Proposed, blocked (card 112). Nothing below is implemented.

## Decision (intended)

For yt-dlp the pinned SHA-256 in `components.manifest.json` stays the trust anchor (ADR 0004). When
the manifest is refreshed from a new release, the release file `SHA2-256SUMS` is accepted only if its
detached signature `SHA2-256SUMS.sig` verifies against a public key embedded in the app source.
A changed sums file is rejected.

## Not yet known (facts not collected: network was refused in the session)

- The signature format and key type of `SHA2-256SUMS.sig`, and where the project publishes the key.
- A small crate that verifies that format. No crate is vendored; `Cargo.lock` has only `ring`, which
  does not parse OpenPGP. Hand-written cryptography is not an option: if no suitable crate exists,
  this stays a manual check made when the manifest is updated, and the ADR records that.

## Consequences

Until this is settled, no signature code exists and the tests for it are not written. The pinned
sums in the manifest still protect the user at download time.
