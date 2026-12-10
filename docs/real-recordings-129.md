# Card 129: run on real recordings (2026-12-10, third session)

Result: **run for F1–F6 with whisper-cli.** Summaries of the long recording were not checked: there
is no local LLM, and Gemini and the network were not allowed. The app itself was not run. These are
bare `whisper-cli` runs with settings close to the app's.

Setup: whisper.cpp v1.9.6 on CPU, `-t 4`, Silero VAD 6.2.0, `-osrt -otxt`. Audio was converted to
16 kHz mono WAV with ffmpeg, written only to `media-work/wav/`. The outputs, logs and the probe
table are in `media-work/run129/` (not in git).

## Source folder listing

- `media-work/listing-before-2.txt` (taken at the start), `listing-after-2.txt` (at the end) and
  `listing-before.txt` (from the earlier session) are **byte-for-byte the same** (`cmp`).
- Recordings were only read. ffmpeg wrote only to `media-work/wav/`.

## Choosing the files

ffprobe was run on 15 candidates from the root and the screen-recorder folder, one file at a time
(a loop over all 138 files was refused, see below). All have an audio track. In the screen-recorder
folder, file size does not predict duration: 1–20 MB files last 3–100 s.

| Id | Kind | Duration | What it is |
|---|---|---|---|
| F1 | uk fragment (from 29.11) | 300 s | conversational, uk with ru words |
| F2 | short | 100 s | screen recording, **no sound** (RMS −99 dB) |
| F3 | short, uk | 339 s | screen demo with voice-over; the first short pick (67 s) was also silent (RMS −107 dB), so this 5.6-min file replaced it |
| F4 | medium | 807 s | meeting, 2+ speakers, ru with some uk |
| F5 | long | 3732 s (62 min) | the largest file; call in English. **Only the first 20 min (F5a) and the last 5 min (F5b) were run** (`-t 1200` and `-ss 3431.8`) |
| F6 | quiet / noisy | 662 s | call, ru; low level (RMS −48 dB); the last 3 min are typing only |

"Longest" means the longest of the 15 probed files. About 120 files were not probed.
No truly noisy file was identified; F6 is the hardest-sounding one found (quiet, keyboard noise).

## Table

RTF = processing time / audio duration. "Gaps > 30 s" = time between cues, and from the last cue to
the end, longer than 30 s while there is speech. Hallucination lines = lines matching a list of
typical whisper phrases (subtitle credits, "thanks for watching", music marks).

| File | Lang (detected) | Model | Time | RTF | Gaps > 30 s | Repeats ≥ 3 (lines) | Hallucination lines | End covered | Result |
|---|---|---|---|---|---|---|---|---|---|
| F1, `-l auto` (earlier session) | ru p 0.64 (wrong) | small | 82 s | 0.27 | 0 | 0 (one 8× loop inside a line) | 0 | yes | wrong language → 135 |
| F1, `-l uk` | uk (set) | small | 89 s* | 0.30 | 0 | 0 (no loop) | 0 | yes (300.0 / 300 s) | success; 135 supported |
| F2 | — | small | 1.5 s | 0.01 | — | — | 0 | — | empty output, correct (no speech) |
| F3 | uk p 0.69 | small | 24 s | 0.07 | 0, but cues of 66, 53 and 38 s → 136 | 0 | 0 | yes (tail 19 s silent) | success |
| F3 | uk p 0.94 | large-v3-turbo | 74 s | 0.22 | 0 (two silences of 57 and 30 s, no speech per VAD) | 0 | 0 | yes | success |
| F4 | ru p 0.98 | small | 145 s | 0.18 | 0 | 0 | 0 | yes (806.0 / 807 s) | success; uk phrases come out in ru spelling (hypothesis) |
| F5a (0–20 min) | en p 0.94 | small | 121 s | 0.10 | 0, but 6 cues of 30–77 s → 136 | 0 | 0 | yes (1200 / 1200 s) | success |
| F5b (last 5 min) | en p 0.92 | small | 31 s | 0.10 | 0, but cues of 48 and 55 s → 136 | 0 | 0 | yes (299.6 / 299.8 s) | success |
| F6 | ru p 0.96 | small | 86 s | 0.13 | 0 (last cue 488 s; 174 s tail is typing) | 0 | 0 | yes (see note) | success |

\* The `-l uk` run overlapped with a 3-min run, so its time is a little high.

Notes:
- F6 tail: VAD found no speech after 488 s. A check without VAD on that tail gave only 12 lines of a
  non-speech mark ("sound of …"), no words. So the end is covered, and VAD prevents 12 junk lines.
  The app also passes `--suppress-nst`, which should drop such marks (hypothesis).
- F2 and F3-silent: whisper wrote empty `.txt` and `.srt` files with no error. What the app shows to
  the user for an empty result was not checked.
- Inline repeats: F4 has one line with a 3× repeated word; it reads like real speech.
- small vs large-v3-turbo on F3: the same word count (159 vs 158), turbo is 3× slower, more sure of
  the language (0.94 vs 0.69), and its cues follow the pauses. Which is more accurate is a
  hypothesis: no reference text.
- Accuracy: no reference text and no human check, so any accuracy remark is a hypothesis.

## Defects

- **135** (updated): Ukrainian speech detected as Russian with `-l auto`. With `-l uk` the same
  fragment comes out in Ukrainian with no loop at the end. Another uk recording was detected
  correctly, so it depends on the recording.
- **136** (new): with VAD and the small model, cues can span up to 77 s of mostly silence. Not
  checked in the app, which passes extra arguments (`-ml`, `-sow`, `-dtw`, `-vsd 300`).

## Not checked

- Summaries and whether a summary of a long recording covers its end: no local LLM, and Gemini and
  the network were not allowed.
- The app itself: all runs are bare `whisper-cli`, not the app's pipeline (loop collapse, cue
  building, `--suppress-nst`, `-ml`, `-sow`, `-dtw`).
- The middle 37 minutes of F5, by design.
- A truly noisy recording; durations of the ~120 files that were not probed.
- large-v3-turbo on the 29.11 uk fragment.
- Automatic counting by script (refused, see below). Counts were taken by reading the SRT and TXT
  files with Read/Grep and with `uniq -c -d`; on long files this is by eye and may miss a case.

## Refused actions

| Command | Why it was needed | Result |
|---|---|---|
| A bash loop running ffprobe over all 138 recordings into one table | Durations of every file, to pick F2–F6 | Refused by the tool ("IFS assignment … cannot model statically"). Then ffprobe was run on 15 candidates, one file per command, as the task allows. |
| `python -I media-work/run129/metrics.py <srt> <duration>` | Count cues, gaps, repeats and hallucination lines automatically | "Requires approval", not given. Counts were taken by reading the files instead (see "Not checked"). |

## Earlier sessions

- First session: blocked (no access to the recordings folder, whisper-cli not allowed).
- Second session: only F1 was run; ffprobe and ffmpeg were refused.
