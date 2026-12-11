# 0007. Lost spans are data; transcript cleanup is one module

Status: proposed (card 14). The owner accepts it.

## Context

Lost spans lived only as marker text. Every step that moved times had to rewrite the text, and
recovery parsed times back out of it; a marker from a late chunk pointed at the start of the
recording (B6). The recovery policy lived inside the whisper adapter and was not tested as a whole.

## Decision

- One Rust module (`src-tauri/src/transcript_cleanup.rs`) takes raw local whisper chunks and a range
  re-decode seam and returns the final transcript, its lost spans and a quality report.
- The local decoder returns raw results: it never collapses loops and never writes markers.
- On the local path only rendering writes a marker, and nothing parses one.
- Range re-decode targets come from data, exact to the millisecond.
- Range re-decode is a seam (`RangeDecoder`) with a production adapter (clip + decoder) and a fake
  for tests.
- A lost span stays inside its chunk and inside the recording; overlapping lost spans of one kind
  are joined after range re-decode.
- Local whisper checkpoints from before this change are not read: the local checkpoint key scope
  goes from `localWhisper:v4` to `localWhisper:v5`. The HTTP key and checkpoint format do not change.
- Detector thresholds, retry margin and attempts, marker wording and `.info.json` shape are unchanged.
- The HTTP engine does not collapse loops and does not go through the module; its merge and
  quality functions keep their text rules (see ADR 0008: no end date; the owner's call).

## Consequences

- An interrupted long local job is decoded again once after the update; the old checkpoint folder
  stays orphaned, as after the v3 → v4 bump.
- On the local path, speech that looks like a marker is speech.
- "Zero loops in the final text" applies to local whisper; HTTP output keeps loops.
- A loss at the end of a chunk, which used to vanish when the chunk was cut, is now kept and
  re-decoded; a transcript can show an `[unrecoverable …]` marker where it used to show one copy of
  the looped phrase.
