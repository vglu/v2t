# 0005. yt-dlp: pinned SHA-256 now, GPG check of `SHA2-256SUMS.sig` deferred

Status: Accepted: the sums are pinned in the manifest; the GPG check is deferred until the owner
decides on a dependency (sequoia / pgp). Card 112.

## Decision

1. The trust anchor is the SHA-256 pinned in `components.manifest.json` (ADR 0004). The manifest is
   part of the app, which we sign; the download is checked against the sum before anything is
   unpacked or run. A compromised release host cannot change the sum.
2. The sums were taken from the primary source: `SHA2-256SUMS` of the same yt-dlp release
   (https://github.com/yt-dlp/yt-dlp/releases/tag/2026.12.06) and recomputed on the downloaded files
   by the lead; they matched.
3. `SHA2-256SUMS.sig` is a GPG signature (yt-dlp README; public key
   https://github.com/yt-dlp/yt-dlp/blob/master/public.key; the fingerprint was not read). The project
   has no OpenPGP crate (`Cargo.lock` has only `ring`, which does not parse OpenPGP) and
   cryptography is not hand-written. So the check of the signature, for **newer** yt-dlp versions
   that a future manifest refresh may bring in, is **deferred**: until then a new version is taken
   into the manifest by a person who checks the signature by hand (`gpg --verify`) and pins the sum.
4. Replacement test: the manifest accepts only entries with a pinned 64-hex sum; a missing, `null`,
   empty or malformed sum is refused (`entry_without_a_pinned_sum_is_refused`,
   `empty_or_malformed_checksum_is_a_manifest_error`, `every_real_entry_has_a_pinned_sum`).
   The test "a valid signature is accepted, a changed sums file is refused" is **not written**: no
   crate, waits for the owner.

## Platforms

The manifest schema has no platform field; names are `yt-dlp`, `deno`, `ffmpeg`. This card pins
the **Windows x64** files only. macOS entries (yt-dlp_macos, Deno arm64 and x64) come with card 124;
the sums are recorded in card 112 (`## Answer`).

## Risks recorded

- ffmpeg is downloaded from `github.com/FFmpeg-Builds/FFmpeg-Builds` (the BtbN organisation, renamed;
  the redirect from the old name was not checked). If the host changes, the pinned URL breaks and
  the update fails with a network error; nothing wrong is installed, because the sum is pinned.
- No LGPL ffmpeg for macOS was found at a primary source (evermeet.cx is GPL and Intel only;
  osxexperts was unreachable). No macOS ffmpeg entry: an owner decision or card 124.
- The ffmpeg archive keeps a folder (`ffmpeg-n9.1-10-g918444b930-win64-lgpl-9.1/bin/`); `files` and
  `entry` use that nested path. A new autobuild changes the folder name: the entry is changed with it.

## Consequences

A version bump of yt-dlp is a manifest edit with a hand-checked signature and a pinned sum; nothing
in the app fetches or trusts an unpinned sum.

Update rule until the GPG check is automated: for every bump, a person downloads the file, computes
its SHA-256 and compares it with `SHA2-256SUMS` of the same release; the key fingerprint of
`public.key` (yt-dlp repository) is to be written here at the first manual `gpg --verify`. A wrong
64-hex sum is not caught by the tests (no network in tests), only by this manual step. Smoke run
of card 112 (lead, 2026-12-06): yt-dlp.exe `--ignore-config --version` = 2026.12.06, deno.exe
`--version` = 2.9.8, ffmpeg/ffprobe LGPLv3 (no `--enable-gpl`), m4a, mp3, jpg frames and
`yt-dlp --ffmpeg-location` work.
