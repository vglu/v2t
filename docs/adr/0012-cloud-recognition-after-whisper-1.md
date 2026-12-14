# 0012. Cloud recognition after whisper-1: an OpenAI-compatible provider with phrase times

Status: proposed (design `.scratch/v2t-3.0/research/design-records.md` §10, card 162). The owner left
the choice to the agent (2026-12-14).

## Context

OpenAI shuts down `whisper-1`, `gpt-4o-transcribe`, `gpt-4o-mini-transcribe` and
`gpt-4o-transcribe-diarize` on 2027-02-26. Its replacement `gpt-transcribe` returns text without
segments; `timestamp_granularities` works only with `whisper-1`. The app's cloud default is OpenAI
`whisper-1`, and phrase times are what the player, subtitles and speakers rest on.

## Decision

- The default cloud preset becomes Groq `whisper-large-v3-turbo` through the existing HTTP engine:
  the same `verbose_json` request with segment and word times and the same parser. No new engine.
- Saved settings that point at a deprecated OpenAI model get a notice with the date and a one-click
  switch; the switch clears the stored key in the same save, so the old key is never sent to the new
  host, and the user enters the new key.
- In the window the `.txt` of an HTTP job is written from the response `text` as today; segments and
  words go only into the record. A refused `verbose_json` (4xx) is asked once more as plain text; a 200
  without usable segments gives a record without times from the same response, never a second paid
  request.
- A provider or model that returns only text (for example `gpt-transcribe`) is allowed and gives a
  record without phrase times.
- Local whisper stays the default engine. REST keeps its behaviour; only new settings get the new
  default.

## Consequences

- A user of OpenAI cloud recognition needs a Groq key (or local recognition) to keep times.
- Russian and Ukrainian on Groq and its default retention of audio are not confirmed by a primary
  source; checked with one request before release.
