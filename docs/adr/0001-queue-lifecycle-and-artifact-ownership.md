# 0001. Queue lifecycle in TypeScript, artifact ownership in Rust

Status: proposed (cards 12 and 13; not implemented; independent architect review pending).

## Context

Decisions about a queue item and its temporary files were spread over the React panel, two runner
loops, the Rust restore code and the Tauri commands. Fixing one event kept breaking another.

## Decision

- One TypeScript module without React owns queue item state, transitions, scheduling, restore and
  persistence timing. Tauri is behind a seam with two adapters (Tauri, in-memory fake).
- One Rust module owns the artifact: path ownership check, presence, release, stage slot. The UI
  passes the artifact back without building or changing it.
- Persistence only stores rows and reports what is on disk.
- Stop never deletes downloaded files.
- REST behaviour does not change.

## Consequences

- Paused items keep disk space until Clear all or a successful run.
- The in-app (browser) transcription stays isolated in one adapter file, because it is going to be
  removed.
