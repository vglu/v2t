# Glossary — v2t

Domain terms of the queue. Design: `docs/adr/0001-queue-lifecycle-and-artifact-ownership.md`.

- **Queue item** (элемент очереди) — one source (file or link) with its two stages and result.
- **Stage** (стадия) — **acquire** (get audio, or a ready text from subtitles/OCR) or
  **transcribe** (artifact → transcript).
- **Artifact** — the temporary files acquire leaves for transcribe, in one **work dir**
  (`%TEMP%/v2t-work-*`). Owned by Rust; opaque to the UI.
- **Holding** (элемент «держит») — a queue item that has an artifact, or the prepared audio of the
  in-app transcription (`browserPrepared`), not yet consumed.
- **Release** — delete the work dir of a holding. Not the same as releasing a **stage slot**.
- **Stage slot** — the cancel token and reserved output names of a running stage.
- **Intent** (намерение) — what the user asks of the queue: add, start, stop, retry, clear.
- **Run** (запуск) — everything one Start does until nothing is running and nothing can start. Its
  set of items is fixed at Start.

## Queue item states

| State | Acquire | Transcribe | Holding |
|---|---|---|---|
| **Queued** | pending | pending | no |
| **Held** (waits for the limit of unconsumed holdings) | waiting | pending | no |
| **Acquiring** | running | pending | no |
| **AcquireFailed** | error | pending | no |
| **AcquireStopped** | cancelled | pending | no |
| **Unsupported** | unsupported | cancelled | no |
| **Ready** | done | pending | yes |
| **Transcribing** | done | running | yes |
| **Paused** (transcription stopped) | done | cancelled | yes, unless the files are gone |
| **Failed** | done | error | yes, unless the files are gone |
| **Done** | done | done | never |
| **Requeued** (after restore only: files gone) | pending, waiting or running | cancelled or error | no |
