# Glossary — v2t

Domain terms of the queue. Design: `docs/adr/0001-queue-lifecycle-and-artifact-ownership.md`.

## Interface model

Design: `docs/adr/0014-interface-model.md` (accepted, redesign 3.x). User-facing vocabulary. The 8
locales follow these headwords (card 203); the queue terms below are the backend view of the same
things.

- **Source** (источник) — what the user brings: "видео или звук" / "ссылка" / "файл" / "папка". The
  word «запись» is **not** used for the source (owner decision 3).
- **Record** (запись) — a row in the feed: one source and everything made from it. Holds a Text, an
  optional Summary, a Player sound, and Key frames. This is the only meaning of «запись» in the UI.
- **Text** (текст) — always present on a finished record; the single source of truth (timed phrases,
  speakers, edits, versions — ADR 0010). «расшифровка»/«транскрипт» are not shown to the user.
- **Summary** (итоги) — an optional derived result of a record (short points, tasks, decisions,
  questions). A super-set of Text, not a separate kind of record. Chosen by one remembered radio
  «Получить текст / Итоги созвано» (owner decision 1); the words «Краткое содержание», «Brief» are
  not shown on primary surfaces.
- **Player sound** (звук для плеера) — the audio kept for the player and speakers.
- **Key frames** (ключевые кадры) — video frames, on request.
- **Result files** (файлы результата) — what the program wrote to the result folder: `.txt` always,
  the rest per "what to save". A copy as of the moment; edits reach the file only on "Обновить файл".
- **Service** (сервис) — where processing happens: "на этом компьютере" / "в интернете: <name>".
  Roles: recognition and summary.
- **Component** (компонент) — an installable part (ffmpeg, yt-dlp, model, speakers module). On the
  main screen the words ffmpeg / yt-dlp / model are not shown. Own screen from the left column
  (card 215). Names (`readiness.component_name.*`) never hold ffmpeg / yt-dlp / model: the speech
  model is **Speech pack** (речевой набор, мовний набір; «пакет» is banned: it reads as batch); `setupWords.test.ts` guards it.

### State verbs

Record states: Подготовлено → В очереди → В работе (Скачивание / Распознавание / Итоги) → Готово;
plus «Нужно внимание» (error/stopped), «Нет речи». Summary is orthogonal: нет / в работе / готовы /
неполные / не получились / ждут согласия.

- **Получить текст** — start a prepared record.
- **Повторить** — the same step again after an error.
- **Продолжить** — after a stop, from where it stopped.
- **Расшифровать заново** — a finished Text from scratch (the old result file stays).
- **Сделать итоги** / **Сделать итоги заново** — make / remake the summary.
- **Удалить** — the one verb for removing a record.

Not used (ambiguous, do not ship): «Сделать заново», «Убрать».

## Queue (backend terms)

- **Queue item** (элемент очереди) — one source (file or link) with its two stages and result.
- **Job** (работа) — what was added in one go: a folder, several files, the episodes of a channel.
  Its queue items stay separate and carry `groupId` (and `groupTitle` when it has a name). A job of
  one item is shown as the item, and is still not started by the add screen; a playlist is one item with subtasks and reads as a job. Not the
  **job index** below and not the `jobId` of backend events, which is the id of one item.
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

## Transcript cleanup

Design: `docs/adr/0007-lost-spans-are-data.md` (proposed).

- **Track timeline** — time from the start of one track's audio. Every stored time is on it.
- **Chunk** — a piece of a track decoded on its own: start on the track timeline and length.
- **Loop** (повтор распознавания) — the same cue or phrase repeated 8+ times in a row by the decoder,
  or one word repeated 8+ times inside one cue.
- **Lost span** — a range of the track whose speech was not recognised: a collapsed loop, or a span
  that stayed a loop after range re-decode (unrecoverable). It is data and is never read back from
  text on the local whisper path. It lies inside its chunk and inside the recording; two lost spans
  of one kind that overlap (or lie within 1 s) are one.
- **Marker** — the `[lost …]` / `[unrecoverable …]` text written for a lost span in `.txt` and `.vtt`.
  Written at output only; `.info.json` does not use it.
- **Range re-decode** — decoding a lost span ±60 s of the track in isolation to replace it.
- **Cleanup** — local whisper chunks in, final transcript and quality report out. The HTTP engine
  does not collapse loops (owner decision, card 14).

## Recognition engines

- **Decode plan** — how one track is decoded by the HTTP or local whisper engine: engine, model,
  language sent to the decoder, speaker labels (tinydiarize), VAD model, WebVTT. The checkpoint key,
  every decoder launch and the provenance in `.info.json` are read from it, never from settings
  directly. The in-app (browser) engine has no plan.
- **Engine adapter** — decodes one WAV chunk and returns the raw result (HTTP provider or whisper-cli).
  It knows nothing about chunks, resume or cleanup. The temperature retry of a looping chunk is part
  of the whisper-cli adapter.
- **Chunk checkpoint** — the saved raw result of one chunk, so a retried job does not decode (or pay
  for) it again. Its file format and resume rules belong to the engine; the whole set is versioned by
  its key. Only the job removes checkpoints, after the transcript is written.

## Results

Design: `docs/adr/0009-one-output-law-for-every-source.md` (proposed). Tests:
`src-tauri/src/publish_contract_tests.rs`.

- **Output law** — the one rule for every result name: a file of another source is never written over;
  a finished result of the same source and speech language is reused. Speech recognition (HTTP, local, in-app), subtitles
  and OCR all go through it (`output_names`).
- **Same source** — the same link (tracking parameters dropped; a YouTube link is its video and list
  id) or the same local file, and the same track number. Kept as a hash in `output-owners.json`.
- **Finished result** — a nonempty `.txt` of this source, plus its `.vtt` when WebVTT is on. Model
  and engine are not part of it: a finished result is reused after they change. The speech language
  is: a recognition asked in another language is made anew (`output-owners.json` records it).
- **Make again** (сделать заново) — the window-only setting `redoExisting`: ignore the finished result;
  the new result gets a free name and the old files stay. REST has no such request.
- **Same audio** — another source whose audio hash matches; its finished result is reused and the job
  log says so (card 76). Decided outside the output law and only for speech recognition.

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

## Records

Design: `docs/adr/0010-record-store-is-the-source-of-truth.md`, `docs/adr/0011-speaker-separation-seam.md`
(proposed). Detail: `.scratch/v2t-3.0/research/design-records.md`.

- **Record** (запись) — one published transcript of one track, as the window keeps it: its
  recognition, current text, speakers, history and audio. A queue item has one record per transcript
  (a playlist has several; "make again" adds one). A record outlives its queue row and is found again
  by its `.txt`. REST jobs have no records.
- **Record store** — the app's own database of records (`v2t-records.db`) and the folder of their
  files (`records/<id>/`). The source of truth for what a record says; result files are written out
  from it, never read back into it.
- **Recognition** (распознавание) — the phrases one recognition (or one import of an old record)
  produced. Never changed after it is written. Shown as "Original" in versions.
- **Phrase** (фраза) — the smallest timed piece of a record's text, with a stable id that is never
  reused. Editing changes its text, never its time. A paragraph is built from phrases for showing and
  for TXT; paragraphs are not stored.
- **Phrase times** (время фраз) — start and end of each phrase on the track timeline. A record without
  them (old, OCR, text-only provider) has no subtitles, no synced player and no speakers.
- **Speaker** (говорящий) — one entry of a record's speaker list: id and an optional name ("Speaker 2"
  until named). Phrases point at it, so a name is changed in one place.
- **Separation** (разделение говорящих) — one run of a speaker separation method over a record: turns
  with labels on the track timeline. Stored unchanged; applying it assigns phrases to speakers.
- **Merge speakers** — all phrases of one speaker go to another, the first is removed.
- **Split speaker** — some phrases of one speaker go to a new speaker (by selection, or suggested by
  voice vectors).
- **Voice vector** — a numeric description of a voice computed locally during one action. Never
  stored, never sent out.
- **Operation** — one change of the current text or speakers, stored with its inverse; undo and redo
  walk the operations.
- **Version** (версия) — a stored copy of a record's text and speakers at one moment: Original,
  automatic snapshots before large changes, and ones the user saves. Restoring makes a new revision.
- **Audio copy** — the compact sound of a record kept in the record store (AAC in `.m4a`), made from
  the same audio the recognition heard.
  A text that came from site subtitles had no recognition: the audio of its link is downloaded for it.
- **Playback copy** — a converted copy of a local original the app window cannot play (for example
  AVI). The original is never changed.
- **Export** (выгрузить) — writing the current text to a file the user picks: TXT, SRT, VTT, JSON.
  Never replaces a result file or a file of another source.
- **Hand-changed file** — a result `.txt` whose content differs from what the app published. The
  window would never write over it (proposed, ADR 0010; waits for the owner, ADR 0009 P7 holds until then).
