# Glossary — v2t

Domain terms of the queue. Design: `docs/adr/0001-queue-lifecycle-and-artifact-ownership.md`.

- **Queue item** (элемент очереди) — one source (file or link) with its two stages and result.
- **Stage** (стадия) — **acquire** (get audio, or a ready text from subtitles/OCR) or
  **transcribe** (artifact → transcript).
- **Artifact** — the temporary files acquire leaves for transcribe, in one **work dir**
  (`%TEMP%/v2t-work-*`). Owned by Rust; opaque to the UI.
- **Holding** (элемент «держит») — a queue item that has an artifact not yet consumed.
- **Paused item** — transcription was stopped; the item keeps its artifact.
- **Release** — delete the work dir. Not the same as releasing a **stage slot**.
- **Stage slot** — the cancel token and reserved output names of a running stage.
- **Intent** (намерение) — what the user asks of the queue: add, start, stop, retry, clear.
