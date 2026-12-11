# 0001. Queue lifecycle in TypeScript, artifact ownership in Rust

Status: proposed (cards 12 and 13; stages A and B are in release/3.0; stage C, which connects the
queue panel, is on `feat/queue-lifecycle-v` and not merged; not tried in the running app;
independent architect review of the design: accept with changes). Becomes accepted once stage C is
merged and green.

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
- Persistence only stores rows and reports what is on disk. The restore rules live in the
  TypeScript module; temp cleanup protects every work dir any stored row names.
- The UI reads the module's immutable snapshots and sends intents; it never changes queue items.
- The artifact's wire form is unchanged; Rust and the Tauri adapter tests share one fixture file of
  the envelopes. No type generator.
- A row keeps the job index of its first run, so `{index}` in output names does not shift on retry.
  A row without one gets the first number no row in the queue holds, never its place in the list: a
  retried row may still hold that number. Uniqueness is per queue, not for all time: keeping files
  apart is the job of the output name law, which never gives one source another source's name.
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
- The HTTP engine does not collapse ASR loops (owner decision, card 14, 2026-12-11): "zero loops in
  the final text" applies to local whisper only, so HTTP and REST transcripts keep loops as the
  provider returned them.
