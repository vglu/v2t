# 0008. One decode plan; one chunk loop for every engine

Status: proposed (card 15). The owner accepts it.

## Context

The model and language of a decode were worked out separately for the checkpoint key, the launch and
the provenance; the copies drifted apart (B8). The HTTP and local whisper engines each had their own
copy of the chunk loop with resume, so neither loop was tested as a whole.

## Decision

- A decode plan is built once per track from settings, for the HTTP and local whisper engines. The
  checkpoint key, every decoder launch and the provenance are read only from it.
- One chunk loop cuts the track, resumes from checkpoints and calls an engine adapter that only decodes
  a WAV chunk. Cutting is a seam too, so the loop is tested without ffmpeg. The loop never removes
  checkpoints; the job does, after the transcript is written.
- The checkpoint format and resume rules stay with the engine and do not change. A single checkpoint
  format with a version inside the file is not done; the key versions the set.
- The language goes into the key as saved (untrimmed); the launch and the provenance use the trimmed
  one. Kept so existing keys stay valid.
- After Stop, an HTTP reply that arrived before the stop was seen is saved. A request in flight at the
  stop is cut off and its reply is lost, even if the provider charged for it; this is how it already
  worked. A local whisper result that arrives after Stop is not saved.
- The HTTP engine goes through the chunk loop but not through transcript cleanup (ADR 0007). HTTP merge
  and quality keep their text rules; changing them changes HTTP and REST output and is the owner's call.
- The in-app (browser) engine is outside the plan and the loop.

## Consequences

- Checkpoint keys, files and paths are unchanged: an update in the middle of a job neither pays again
  nor decodes again.
- Known copy: the model readiness check in the UI (`deps.rs`) still reads the saved model and does not
  know about tinydiarize. Moving it to the plan changes what the UI shows; it is a separate card.
