# 0011. Speaker separation is one seam with three adapters; local is the default

Status: proposed (design `.scratch/v2t-3.0/research/design-records.md` §9, cards 156-164). The owner
accepts it. Removal of the old methods approved by the owner on 2026-12-14.

## Context

Two methods existed: whisper.cpp tinydiarize (English only, two alternating labels) and a pyannote
Python sidecar that needs a manual install, a Hugging Face token and is not in the installers. Labels
reached only the `.vtt`. The owner asked for local sherpa-onnx first, ElevenLabs and Gemini as options
(long recordings cut by the app), and for merging and splitting speakers.

## Decision

- `SpeakerSeparator` is the seam: audio of the record in, speaker turns on the track timeline out.
  Adapters: local sherpa-onnx (default, a component installed by button, run as a separate process),
  ElevenLabs Scribe, Gemini Transcribe 1 with our own cutting into pieces of at most 14 minutes.
- As built (card 156): `outgoing() -> Option<Outgoing>` says what an adapter sends; the local one
  returns `None`. `separate_record` stores the result and leaves the document alone; the window
  applies it with the record operation `applySeparation`, after it has saved what was typed, so it
  has undo and redo. Speakers of phrases set by hand stay; other speakers, names included, are
  replaced (carrying names over is card 157).
- One pure function assigns turns to phrases (largest overlap, by words when there are word times).
  The recognized text always stays ours; a cloud adapter contributes only speaker labels.
- A separation is stored as its own immutable result. Applying it keeps speakers the user set by hand
  and offers to carry names over by time overlap; a snapshot is taken before.
- Across Gemini pieces, one person is kept as one speaker by clustering temporary local voice vectors
  when the local component is installed; otherwise only by matching labels in a 30 s overlap, and the
  screen says that speakers may be split.
- Voice vectors are never stored and never leave the computer. Recognising a person across
  recordings is not built.
- An adapter that sends audio out goes through the same Rust consent gate as recognition and summaries
  (`send_consent`, kind and host) before the first send.
- Automatic assignment never splits a phrase the user edited or assigned by hand.
- Gemini pieces are matched by overlap only at first; clustering by voice vectors is a later step.
- tinydiarize and the pyannote Python sidecar leave the window once the local adapter works.

## Consequences

- Speaker quality on Russian and Ukrainian is unknown until the trial (card 144); the merge and
  "move to a new speaker" actions are required whatever the trial shows.
- The Gemini adapter is weaker without the local component, and the user is told so.
- The REST option `label_speakers` depends on tinydiarize; its fate is the owner's decision.
