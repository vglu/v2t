# 0009. One output law for every source; of the settings only the language is part of a result

Status: proposed (card 16). The owner accepts it.

## Context

Speech recognition (HTTP, local, in-app), subtitles and OCR each used to decide names, resume and
overwrites on their own. Cards 55 and 73 moved the decision into one module, `output_names::OutputLaw`.
Card 16 checked the rest: writing is one function for timed results (`publish_pair`), OCR writes text
only, and the next step (Brief) is one queue step (card 85). The suspicion that the subtitle fast path
overwrites a file without the resume check of speech recognition did not hold after 55 and 73: both
call the same `find_finished` / `plan_transcript`.

## Decision

- Every result name goes through `OutputLaw`; no source writes a transcript name on its own. A new
  "publishing" module on top of `OutputLaw` and `publish_pair` is not made: it would only forward calls.
- The differences between sources are data: which old files count as finished, whether a rerun is
  skipped, which files the source writes. One contract suite (`publish_contract_tests.rs`, scenarios
  P1-P9) runs the same cases for all four sources.
  - speech recognition and in-app: an old complete result without an owner record counts as done;
  - subtitles: only a result of their own counts; an unknown file is bypassed with a new name;
  - OCR: never "done"; a rerun writes the same name again; only `.txt` is written, a neighbouring
    `.vtt` is checked and never touched.
- A finished result is "nonempty `.txt` (+ `.vtt` when WebVTT is on)". Model and engine are not part
  of it. After they change, the finished result is reused and the job log says "using existing
  transcript (resume)" or "already done"; it does not say that the settings differ (P5). To get a new
  text the user asks to make it again (window) or deletes the file (REST).
- The speech language is part of it (owner's bug report: a text made with "en" for Russian speech was
  reported as done for "ru"). A recognition asked in another language, automatic included, is not
  finished: the new one takes the next name and the old files stay (P5). The owner registry records
  the language asked for; a result without that record is judged by its `.info.json`, and without
  either it is reused as before. Subtitles follow their own priority list, so the speech language does
  not hold their rerun back.
- Turning WebVTT off keeps the finished result as it is, `.txt` with time stamps and its `.vtt` (P6).
- Turning WebVTT on makes an own result without `.vtt` unfinished: it is made again under the same
  name and replaces the `.txt`, a hand edit included (P7). Owner decision (11.12.2026): keep this.
  For the window this is changed by ADR 0010 (owner decision 14.12.2026): a `.txt` changed outside the
  app is not replaced, and the new result takes a free name. REST stays as written here.
- The duplicate by audio hash (card 76) is asked from `job.rs` and follows the same language rule.
- Time stamps in the `.txt` with WebVTT on are kept for speech recognition, in-app and subtitles
  (P4); OCR has no times.
- The speaker label on a marker line (`merge_diarize_turns`) is not changed here; card 89.

## Consequences

- Changing the model does not cost a new paid recognition by accident.
- A user who changed the model to get a better text must use "make again" (window) or delete the
  file (REST). Nothing tells them so in the log. A journal line about the difference was offered
  (variant B of the design) and not chosen.
- An edited `.txt` is replaced when WebVTT is turned on afterwards (REST; for the window see ADR 0010).
- The rule is held by tests: a later change of P5-P7 shows as a change of expectations, not as a
  side effect.
