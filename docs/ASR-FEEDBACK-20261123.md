# Feedback for the transcription program (video-to-text, "v2t"), from the first real production batch

Date: 2026-11-23. Source: one batch of 26 long training recordings (60–125 min each, ~2600 min total) plus 5 meetings, transcribed twice, then 8 problem spans transcribed a third time. No client content is quoted here, only tool behaviour.

> Captured into the v2t repo for agents. Two causal claims below remain **hypotheses** (not proven on our decoder logs): (H1) loops often start after quiet/noisy stretches; (H2) previous-text conditioning contributes to runaway repetition.

## 1. What worked

- **Cue-level VTT** (a cue every ~4–5 s, 900–2200 cues per session). It lets a reader cite an exact moment ("S10 81:20"). The first run's text file had one stamp per paragraph (2–4.5 min apart, worst gap 22 min), which made citation impossible. Keep cue-level VTT as the primary artefact.
- **Per-file `.info.json`** (schema `v2t.mediaInfo.v1`: title, source, transcribedAt, jobId, track/trackTotal, transcript file names). Good provenance. Keep it.
- **Short-chunk re-runs.** A full re-run of the same recordings reproduced the same output (token diff ratio 0.93–1.00). Re-running only the bad spans, with 1 minute of margin on each side, recovered about 43 of 65 lost minutes. This is the single most valuable finding: **chunking changes the result, repetition does not**.

## 2. Main defect: decoder loops (hallucinated repetition)

- **Symptom:** one short phrase (or a single word) repeated dozens to hundreds of times, for 1–8 minutes, replacing real speech. Typical spans: 5–6 min in the middle of a session, plus the first ~8 min of two sessions where only greetings/noise exist (no content lost there).
- **Totals:** ~109 min of 2600 (≈4%) in the first run, the same places again in the second run.
- **Detection rule used:** an n-gram (n = 1..40) repeated at least **8 times in a row**. Cheap, deterministic, found them all. Please build it in.
- The first run's cleaner collapsed loops and wrote a "[transcription glitch … about N s lost]" marker (good: honest). The second run left raw loops inline and no marker (bad: it pollutes search and embedding indexes and hides the loss). **Rule:** never leave a loop in the final text, never silently drop it either; collapse it and mark with **start/end timestamps**.
- Not every loop recovers: one 8-minute span still returned only looped "you"/"I'm" even in the short run. The tool must be able to say **"unrecoverable"** instead of emitting filler.

## 3. Requested features, in priority order

1. **Automatic loop detection + automatic retry.** After a file finishes, scan the text for loops. For each span re-run only that span (±60 s margin, ideally 5–8 min chunks) with the decoder's conditioning on previous text turned OFF (H2). Merge back by timestamp. Cap at 2 retries, then mark unrecoverable.
2. **Do not condition on previous text across long silences or noise.** Reset decoder context after any VAD gap > ~10 s (H1).
3. **VAD gating.** Skip non-speech instead of decoding it (several sessions have 25–50% of their duration as >60 s silent gaps, one has 45%). Report speech-minutes vs total-minutes in `.info.json`.
4. **Quality metadata per segment.** Emit confidence/avg log-prob, compression ratio and no-speech probability per cue, flag low-quality cues. Put a per-file summary in `.info.json` (loop spans found, minutes retried, minutes unrecoverable).
5. **Optional noise suppression / loudness normalisation** before decoding for weak or uneven audio. Make it a switch and record in `.info.json` which pre-processing was used.
6. **Speaker labels.** Keep diarisation stable across runs and record it in VTT (`<v Speaker>`).
7. **Deterministic, comparable runs.** Record model name/version, decoding parameters (temperature, beam, condition-on-previous-text, VAD settings) and seed in `.info.json`.

## 4. Output-format defects to fix

- HTML artefacts in text (`&amp;` instead of `&`). Escape only in HTML output, never in `.txt`/`.vtt`.
- Archive file names with Cyrillic/non-ASCII characters come out garbled (mojibake) when zipped. Use the UTF-8 flag or ASCII-safe slugs plus the original title in `.info.json`.
- The same recording exported on different days gives byte-identical copies. Add a content hash to `.info.json` and skip duplicates.
- Output quality is not reproducible across re-decodes. See feature 7.
- Provide ONE canonical file per recording (`.vtt` plus a `.txt` derived from it), with paragraph stamps in `.txt` derived from the VTT (every 30–60 s), not independent.

## 5. How to verify the tool (acceptance checks)

- **Loop test:** loops left in the final text = 0; unrecoverable spans explicitly marked; retried minutes reported.
- **Regression:** same parameters → ≥ 0.99 token similarity; different parameters visible in `.info.json`.
- **Throughput/cost:** retries add < 10% wall time on a file with ~4% loops.
- **Round trip:** from any sentence in the text, the VTT timestamp must locate the audio within ±2 s.

## 6. Do NOT do

- Do not silently drop or smooth over bad spans. Do not fill gaps with plausible text. A marked gap is useful; invented text is harmful for a knowledge base.
- Do not re-run whole files hoping for a different result: it reproduced the same defects.
