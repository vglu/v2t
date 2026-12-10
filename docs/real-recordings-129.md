# Card 129: run on real recordings (2026-12-10, second attempt)

Result: **partly run.** whisper-cli could run. ffprobe and ffmpeg on the recordings folder got
"requires approval", and nobody gave it. So no new recording could be measured or cut. One existing
5-minute fragment from 2026-11-29 (already in `media-work`) was transcribed instead.

## Source folder listing

- Before and after listings (`ls -lR`, sizes and times to 100 ns) are in `media-work/listing-before.txt`
  and `listing-after.txt`. **They are byte-for-byte the same** (`cmp`: no difference).
- The folder has changed since `test-materials.md` (26.11). The root now holds 3 mkv files
  (31–48 MB, about 11–13 min each, judging by the name and modification time). The screen-recorder
  subfolder holds 135 mp4 files, from 0.6 MB to 3.2 GB. The 164 root files described on 26.11 are no
  longer there; they were gone before this session started.

## Table

| File | Duration | Lang | Model | Time | RTF | Gaps > 30 s | Repeats ≥ 3 (lines) | End covered | Result |
|---|---|---|---|---|---|---|---|---|---|
| F1 (29.11 fragment, wav, 5 min, 9.6 MB, uk by earlier label) | 300 s | detected **ru** (p 0.64) | small, CPU, `-t 4`, Silero VAD | 82 s | 0.27 | 0 (71 cues, the longest is 12 s) | 0 | yes (last cue ends at 297.9 s of 300 s) | success; wrong language → card 135 |
| F2–F6 (new short, medium, long, noisy, ru) | — | — | — | — | — | — | — | — | not run: ffprobe and ffmpeg refused |

Other counts for F1:
- VAD found 75 speech segments, 274.7 s of speech, and cut 6% of the audio.
- Hallucination phrases (subtitle credits, "thanks for watching"): 0.
- Repeated identical lines in a row: 0. **But** the last cue repeats one two-word phrase 8 times
  inside one line, which is a classic whisper loop. The app's `find_ngram_loop_spans`
  (`timed_transcript.rs`) works at the word level, so it should collapse this. That is a hypothesis:
  the fragment was not run through the app.
- Accuracy: no reference text. The text reads as distorted (hypothesis, see card 135).

## Defects

- **135**: Ukrainian speech is detected as Russian with `-l auto` (p 0.64). The text then comes out in
  Russian spelling. The app's default path passes the same `-l auto`.

## Not checked

- Durations, codecs and audio streams of the recordings (ffprobe refused).
- Choosing and cutting F2–F6: 2 short, 1 medium, 1 long (> 1 h), 1 noisy, ru and uk (ffmpeg refused).
- The large-v3-turbo vs small comparison. It was skipped to stay within the budget and to keep the
  one sample comparable.
- End coverage of the summary for a long recording. Local summaries need an OpenAI-compatible LLM
  server on localhost (`brief_openai.rs`). There is none, so this is "not checked: needs a local LLM
  or Gemini".
- Whether the app's loop collapse removes the loop seen in F1.

## Refused actions

| Command | Why it was needed | Result |
|---|---|---|
| `ffprobe -v error -show_entries format=duration:stream=... <recording>` (6 files) | Duration, codecs, audio stream; choose F2–F6 | "Requires approval", not given |
| `ffmpeg -nostdin -n -i <recording> -vn -ac 1 -ar 16000 <media-work/wav/F3.wav>` | 16 kHz mono WAV for whisper, written only to `media-work` | "Requires approval", not given |

These were not tried another way: no other shell, no script, no other form of the command.

## To finish

Allow `C:/ProgramData/chocolatey/bin/ffprobe.exe` and `ffmpeg.exe` with input from the recordings
folder and output only to `D:\Projects\v2t-exam\media-work\`. Then run steps 2–4 of card 129 for F2–F6.
