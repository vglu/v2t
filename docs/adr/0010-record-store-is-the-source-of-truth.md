# 0010. The record store inside the app is the source of truth for a record

Status: proposed (design `.scratch/v2t-3.0/research/design-records.md` revision 2, cards 145-166;
independent review: card 142). The change to ADR 0009 P7 below was agreed by the owner on 2026-12-14
(it replaces his decision of 2026-12-11 for the window; card 160). Replaces the file-based store of the
card 89 design (never implemented).

## Context

The owner wants a synced player, speakers with names, typo editing and version comparison in 3.0, and
asked to keep everything inside the app, in a database, with files written out as a separate step.
Phrase times existed only in `.vtt`, which is off by default; an edit could only be made in the `.txt`,
which a later run may replace; speakers were a free string on each line.

## Decision

- A window record (one published transcript of one track) lives in `<app_data>/v2t-records.db`
  (SQLite through the bundled `rusqlite` the app already uses) and in `<app_local_data>/records/<id>/`
  for its audio and frames. One Rust module, `record_store`, writes both. REST jobs write no records.
- A separate database file, not tables in `v2t-queue.db`: the queue is saved as a whole snapshot and
  has its own rules for unreadable rows.
- A recognition and a speaker separation are written once and never changed (database triggers).
  The current document is a separate table of phrases with stable ids and a table of speakers.
- Editing text never moves a phrase's time; only splitting a phrase does.
- Every change is one transaction with an operation and its inverse; undo and redo walk that log.
  A snapshot is taken before replace-all, speaker merge, a new separation and a restore. The original
  recognition can always be shown and compared; a restore is a new revision.
- The `.txt` in the result folder is still written after recognition. The store never rewrites it.
  In the window, a result file whose hash differs from the one the record noted at publication is
  never written over: a new result takes a free name and the journal says "The text file was changed
  outside the app, so the new result has a new name." (amends ADR 0009 P7 for the window; REST unchanged).
  A file without a record, or a record without a noted hash, is judged as before. "Update the text file in
  the folder" follows the same check: a changed file is refused and a free name is offered; saving under
  it is a separate step, and a successful update notes the new hash.
- Copy and Export (TXT, SRT, VTT, JSON) take the current document, subtitles included. This replaces
  the 03.12 rule "subtitles from the original transcript".
- Every new window record has phrase times: local whisper without WebVTT also writes its JSON in the
  same run; HTTP in the window asks for `verbose_json` and keeps the record without times if the
  provider refuses.
- A record lives apart from its queue row. Queue actions (remove, clear finished, clear all) never
  delete records; a row finds its record by queue item or by its `.txt` (one record per `.txt`), so a
  result reused as "already done" opens the same record. Records are deleted only by actions that name
  them.
- Audio and frames live in the local (not roaming) app data folder. A store that cannot be opened, or
  was written by a newer build, is left untouched and turned off for the session.
- A compact audio copy (AAC-LC in `.m4a`, made from the same normalized WAV the recognition used) is
  kept by default, with its size on screen and a delete button. Video is not copied. A window job
  whose text came from site subtitles downloads the audio of its link for this copy (owner,
  2026-12-14); a failed download leaves the job done and the record without audio.
- The player gets a file only through a command that reads the path from the store and allows that one
  file in the asset protocol scope at run time. The static scope does not grow.

## Consequences

- One place answers "what is the text of this record" for the screen, copy, export, summaries and
  the player.
- Records made before 3.0 are moved in lazily on first open: from `.vtt` with times, from `.txt`
  without. Records without times must be made again for subtitles, the player and speakers.
- The app data folder grows by about 14 MB per hour of kept audio plus a small database; nothing is
  removed by age. Removing a row keeps its records; "Delete record" and "Delete records not in the
  list" remove them after a confirmation.
- The database file is not human-readable; the JSON export is the readable form.
