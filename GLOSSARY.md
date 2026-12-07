# Glossary — v2t

Domain terms of the queue. Design: `docs/adr/0001-queue-lifecycle-and-artifact-ownership.md`.

- **Queue item** (элемент очереди) — one source (file or link) with its two stages and result.
- **Stage** (стадия) — **acquire** (get audio, or a ready text from subtitles/OCR) or
  **transcribe** (artifact → transcript).
- **Artifact** — the temporary files acquire leaves for transcribe, in one **work dir**
  (`%TEMP%/v2t-work-*`). Defined and owned by Rust. The UI carries it back unchanged and reads only
  its work dir, size and Brief video.
- **Brief video** — the video Brief takes frames from. When it lives outside the work dir it
  outlives the artifact and a repeat of Brief reads it (`briefVideo`).
- **Job index** — the number behind `{index}` in output names. A row gets it at its first run: the
  first number no row in the queue holds. A repeat keeps it. No two rows in the queue share one; a
  number freed by removing a row may be given again (the output name reservation then adds a suffix
  rather than overwrite another source's file).
- **Holding** (элемент «держит») — a queue item that has an artifact, or the prepared audio of the
  in-app transcription (`browserPrepared`), not yet consumed.
- **Release** — delete the work dir of a holding. Not the same as releasing a **stage slot**.
- **Stage slot** — the cancel token and reserved output names of a running stage.
- **Intent** (намерение) — what the user asks of the queue: add, start, stop, retry, clear.
- **Run** (запуск) — everything one Start does until nothing is running and nothing can start. Its
  set of items is fixed at Start.

## Local recognition

- **Acceleration** (ускорение (видеокарта)) — local Whisper running on the graphics card (CUDA,
  Vulkan) instead of the processor; the setting `whisperAcceleration`. In the interface:
  ru «Ускорение», «ускорение видеокартой»; uk «Прискорення», «прискорення відеокартою»;
  en "Acceleration", "graphics card acceleration".
- **Fall-back to the processor** (откат на процессор) — after a failed accelerated run, one repeat
  on the processor; the rest of the job stays there (`accelerationFailed`). In the interface:
  ru «Не удалось использовать видеокарту. Расшифровка идёт на процессоре и будет медленнее.»;
  uk «Не вдалося використати відеокарту. Розшифровка триває на процесорі й буде повільнішою.»;
  en "The video card could not be used. Transcribing continues on the processor and will be slower."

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
