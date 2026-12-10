# Card 129: run on real recordings (2026-12-10)

Result: **not run. The environment blocked it.** No transcription was done in this session.

## What was blocked

| Step | Command | Why it was needed | Result |
|---|---|---|---|
| 1. Listing of the source folder | `ls -lR` of the recordings folder into `media-work/listing-before.txt` | Check that the originals are the same before and after | Blocked: the session may list files only in `D:\Projects\v2t` and `D:\Projects\v2t-exam` |
| 3. Recognition with VAD | `whisper-cli -m ggml-small.bin -f <fragment> -t 4 -l auto --vad -vm <silero model> -otxt -ovtt -osrt` | Text and subtitles with timestamps, plus timing | "Requires approval". No approval was given |
| 3. Recognition without VAD | The same command without `--vad` | Fallback the task allows when VAD cannot be used | "Requires approval". No approval was given |

These steps were not tried another way: no ffprobe or ffmpeg on the source folder, no PowerShell, no script, no other agent. The project rules forbid a workaround after a refusal.

## What was checked without running anything

- **Earlier results in `media-work` (2026-11-29).** Six 5-minute WAV fragments are there (3 ru, 2 uk, 1 mixed). There are also transcripts from the tiny, base, small, medium, large-v3 and large-v3-turbo models. They are text only, without timestamps, so gaps and repeated cues cannot be counted from them.
- **Hallucination markers in those transcripts.** One line with a typical subtitle-credit phrase was found, in large-v3-turbo on one uk fragment. That is 1 of 60+ outputs. The app already has code that handles such lines (`whisper_local.rs`, `timed_transcript.rs`). Whether that code filters this exact line was not checked; that is a hypothesis.
- **Local summary mode.** `brief_openai.rs` has an OpenAI-compatible provider that sends requests only to `127.0.0.1`, `localhost` or `::1`. So a local summary is possible in principle, but it needs a local LLM server. No such server was running, so this was not checked.

## Table

| File | Duration | Lang | Model | Time | RTF | Gaps > 30 s | Repeats ≥ 3 | End covered | Result |
|---|---|---|---|---|---|---|---|---|---|
| F1–F6 | — | — | — | — | — | — | — | — | not run (blocked) |

## Not checked

- The before and after listings of the source folder. There is no listing at all.
- Every acceptance criterion of card 129: success or failure for each file, time and RTF, gaps, repeats, language, and end coverage of the long recording.
- Summaries with a local model, which need a local LLM server.
- Accuracy. There is no reference text, so any accuracy claim stays a hypothesis.

## Defects

None filed. No run happened, so nothing could be confirmed.

## To rerun

1. Allow read-only access to the recordings folder for the session (`ls`, `ffprobe`, `ffmpeg -i`).
2. Allow `whisper-cli.exe` from `media-work/tools`.
3. Allow read access to the Silero VAD model.
4. Then follow the plan of card 129 as written.
