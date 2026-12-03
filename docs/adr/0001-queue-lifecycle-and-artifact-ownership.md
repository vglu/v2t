# 0001. Queue lifecycle in TypeScript, artifact ownership in Rust

Status: proposed (cards 12 and 13; stage A is in release/3.0; independent architect review: accept
with changes).

## Context

Decisions about a queue item and its temporary files were spread over the React panel, two runner
loops, the Rust restore code and the Tauri commands. Fixing one event kept breaking another.

## Decision

- One TypeScript module without React owns queue item state, transitions, scheduling, restore and
  persistence timing. Tauri is behind a seam with two adapters (Tauri, in-memory fake). Its tests go
  through the `Queue` interface, not through the internal transition function.
- One Rust module owns the artifact: path ownership check, presence, release, stage slot. The UI
  passes the artifact back without building or changing it: a field the UI does not know reaches
  transcribe unchanged (test).
- The Rust test seam is arguments (temp root, stages passed as functions), not a trait: there is
  one adapter.
- `WorkDirGuard` moves into the artifact module; no second guard type is added.
- Persistence only stores rows and reports what is on disk.
- Stop never releases downloaded files.
- Release of artifact files differs between the two callers:

| Caller | Outcome | Files |
|---|---|---|
| UI | success | released |
| UI | error or cancel | kept (the user can retry) |
| UI | Clear all, Retry download | released |
| REST and `process_queue_item` | done or error | released (nobody can retry) |
| REST and `process_queue_item` | prepared for in-app transcription | kept |

- REST results do not change: the exact `Ok` and error strings are pinned by tests of the
  composition of the REST chain.

## Consequences

- Paused items keep disk space until Clear all or a successful run.
- The in-app (browser) transcription stays isolated in one adapter file, because it is going to be
  removed. It is the only reader of the "stopped" callback; other stages are cancelled by token.
