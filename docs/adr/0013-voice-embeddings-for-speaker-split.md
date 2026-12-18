# 0013. The application makes the voice vectors of phrases itself, for splitting one speaker

Status: proposed (card 158). The owner accepts it. The owner chose this mechanism ("b") on
2026-12-18, after the first path was rejected.

## Context

Card 158 offers "Try to split this speaker in two": the phrases of one speaker are put in two groups
and the smaller one is offered as another voice. The installed sherpa-onnx program
(`sherpa-onnx-offline-speaker-diarization`, ADR 0011) only separates a whole file. It does not hand out
the voice vector of one turn.

Rejected: join the phrases of the speaker into one sound and run the program on it again with two
speakers. It has no guard. On one voice the trial of card 144 gave a split of 99 / 1 turns.

## Decision

1. The application computes one voice vector per phrase. Features: kaldi-style filter banks (pure Rust,
   crate `kaldi-native-fbank`, MIT) with the settings that sherpa-onnx reads from the model: 16 kHz,
   80 banks 20-7600 Hz, 25 ms window every 10 ms, povey, pre-emphasis 0.97, DC offset removed, no
   dither, samples in the 16-bit scale, frames centred (`snip_edges` off), the log taken here with the
   floor of kaldi (the machine epsilon), then the mean of each bank over the phrase is taken off.
2. The vector is the output of the `embedding.onnx` that the `speakers` component already ships
   (WeSpeaker ResNet34-LM, 256 numbers), made to length 1. It runs in the crate `ort` (MIT OR Apache-2.0)
   in `load-dynamic` mode, pointed at the `onnxruntime` of the same component. There is no second
   runtime in the installer. The telemetry of onnxruntime is switched off.
3. The seam is `EmbeddingExtractor` (sound + spans of phrases in, one vector per phrase out). The
   split talks to it; a test talks to a stand-in.
4. The clustering is `voice_cluster::cluster_in_two` (k-means, k = 2, cosine, deterministic). The
   answer goes through a guard (`minority_of`). No split is offered when:
   - the smaller group has less than 15 % of the talk time of the speaker, or
   - it has fewer than 3 turns (a turn is a run of phrases one after the other), or
   - the cosine between the centres of the two groups is 0.7 or more (halves of one voice).

   Phrases shorter than 1 s are left out of the clustering and never offered: their vectors are not
   reliable. A phrase of exactly 1 s is kept. These numbers are a first guess and are set on live records. They are not checked yet.
5. Vectors live only in memory for one call. They are not stored in the database, not written to the
   journal, not sent anywhere. A test reads the schema, the database files and the journal line.
6. The diarization of card 156 is not touched. The window, the command, the progress and
   `AssignSpeaker { to: New }` of card 157 stay as they were.

## Correctness gate

The features are the risk: a wrong setting gives a vector that is still a vector. Reference vectors are
made once by the Python package `sherpa-onnx` (`SpeakerEmbeddingExtractor`) on fixed WAV files in
`src-tauri/test-data/voice` (a short one, a quiet one, a clipped one, English and transliterated
Russian and Ukrainian, a long one) by `make_golden.py`. The Rust test `golden_embeddings_match_sherpa`
needs the model and the runtime, which are not in git, so it is `#[ignore]` and takes
`V2T_EMBEDDING_MODEL` and `V2T_ONNXRUNTIME` (or the installed component). It requires cosine 0.9999.

The gate already found two errors: with `snip_edges` on (as the first draft had) the cosine was 0.97, and
the crate floors the energy at 1e-20, which makes a frame of digital silence 30 nepers off.

## Consequences

- Two new direct dependencies (`ort`, `kaldi-native-fbank`) and their small tree; all MIT, Apache-2.0 or
  ISC. `ort` 2.0.0-rc.15 is a release candidate and is pinned exactly; it asks for Rust 1.92.
- The runtime of the component must be the one the model was checked with (1.28.2 now). A component
  update changes it: run the golden test again.
- The runtime is loaded once per process and held in a `OnceLock`. If the component is reinstalled or
  updated while the application is running, the old runtime stays in memory until the application is
  restarted.
- The speakers component must be installed for the split, as for card 156.
- Calibration of the guard on live records, and a Russian and Ukrainian golden set with native speech,
  are open.
