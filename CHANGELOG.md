# Changelog

Формат основан на [Keep a Changelog](https://keepachangelog.com/ru/1.1.0/).

## [3.0.4] - 2027-01-02

### Fixed

- **Videos and sound behind a linked folder play.** An original in a folder reached through a junction, a symbolic link or a short Windows name (such as `RUNNER~1`) is now played, and key frames can be taken from it; so is the kept video of a link while its folder is the results folder. A text made by version 2 becomes a record also when its path is spelled through such a link to the results folder. A link that leads out of the results folder, a file that is a link itself and network folders are refused as before.
- **A kept video survives a change of a linked results folder.** When the results folder was a junction or a symbolic link, the video kept there from a link stopped playing and gave no key frames once another results folder was chosen. This holds for new records; earlier ones play while their folder is chosen again.
- **Local speech recognition: some blocks of text written twice in place of other speech.** With subtitle (WebVTT) export and the voice detector on, some sentences could stand twice while what was said near them was missing. A five-minute piece that holds the same 15 words twice within a minute is now recognized once more. The new text is taken only when the repeat is gone, it has words near the repeat that the first one lacked, and not much of the rest is lost; otherwise the first one stays. So not every such repeat is removed, and the wording elsewhere in the piece can change. An unfinished local transcription started in an older version starts from the beginning, only when subtitle export and the voice detector are on.
- **Linux: stopping a job stops everything it started.** Cancelling, or running out of time, ended only the first program; the programs it had started went on working in the background.
- **Linux and macOS: a job no longer hangs when v2t was started from a terminal.** ffmpeg could be stopped by the system for trying to read the keyboard; the programs v2t runs now get no keyboard input.

### Known limits of the repeat check

- In rare cases a passage really said twice can be reduced to once.
- Third and fourth copies of a repeated block, like the second, are not counted as lost text.
- With two separate repeats in one piece, "near the repeat" covers the whole span between them, and a minute on each side.
- Text that only changed its place can be taken for recovered text.
- One Chinese, Japanese or Thai character (or Lao, Khmer, Burmese, Tibetan) turns the check off for that whole five-minute piece.

## [3.0.3] - 2026-12-31

### Added

- **REST jobs are seen in the window.** Single jobs and batches stand in the list of records, marked "API", with their stage and progress; the line above the list counts those in work, waiting and done. A finished one opens like any record; a job can be stopped or removed from the list. Jobs submitted before the window opened are shown too.
- **A warning about missing sound.** When a file holds less sound than its header states (more than 2% and 30 seconds short, usually an incomplete download), the record, the `.info.json` (`asrProvenance.audioShortfall`) and the REST job (`reasons`, `audioShorterThanHeader`) say so. The stated length is that of the longest stream, so a file with a video or a second sound track gets the warning only when ffmpeg itself reports that the file breaks off.
- `GET /v1/jobs` lists the jobs ([API](docs/API.md)). A job record now carries `displayLabel`.

### Changed

- A REST job cancelled while it waits for its turn becomes `cancelled` at once, not when a slot frees up.
- When a span of local speech recognition looks wrong, its repeats are decoded without the text before as a hint (`whisper-cli -mc 0`).

### Fixed

- **Local speech recognition misses far less of what is said.** v2t ran `whisper-cli` with a switch (`-nt`) that made it jump to the next half minute as soon as the model stopped, and the speech left in between was lost without a trace; most repeated-word loops came from it too. The switch is gone, with and without subtitles. A missed phrase is still possible. Recognition takes a little longer (about a tenth). A local transcription stopped in an older version starts from the beginning.
- **Speech at the joins of a long recording is written once.** With subtitle export on, a long recording is recognized in five-minute pieces that overlap by 45 seconds, and the shared part often stood in the text twice. This is fixed for local recognition.
- **Minutes of speech replaced by one repeated word.** With subtitle (WebVTT) export on, spans that look wrong (a cue of 10 seconds or more with almost no text; 2 to 7 equal cues over half a minute or more; 20 seconds or more of cues with a word or two each) are decoded again, up to twice. Text outside a sure loop is replaced only by words both retries heard, and a line whose words they did not say stays (except three or more equal lines over 30 seconds or more, which may be replaced by what both retries heard there). A word repeated by a speaker ("No, no, no!") is not taken for a sure loop. A sure loop that cannot be repaired keeps the first copy of the phrase and a mark. The job log shows the old and the new text of every replacement, and the suspect spans left as they were. Some such spans stay unrepaired.
- Without WebVTT export no span is decoded again.
- The second attempt at a lost span runs without the voice detector, so it is not the first one again.
- A repair never puts new text inside a sentence that is kept: it goes before or after it, and where the place is not clear the original stays.
- The percentage of local speech recognition is now real. Before, it was read from the voice detector's report and jumped between 0 and 9%.
- A REST record without phrase times no longer advises "Make again", a button it does not have.

## [3.0.2] - 2026-12-28

### Changed

- **Nothing to set up first.** "Get text" downloads what the run lacks (sound and video, links, speech recognition, the speech pack), says the size before, can be cancelled, and then starts the work by itself. A REST job does the same ([API](docs/API.md)). A path you set yourself is left alone.

## [3.0.1] - 2026-12-28

A GitHub pre-release, like 3.0.0: the live checks are still not done. The layout checks of the Settings, Components and record list screens still report failures (a low window, a narrow window, heading levels); they are not fixed in this version.

### Changed

- **REST API takes the path you name.** `source` and `options.outputDir` may be any path; the list of allowed folders and its field in Settings are gone ([ADR 0015](docs/adr/0015-rest-takes-the-named-path.md)). The token is what guards the server: keep it as a password.
- **Components: what is needed stands apart from what is extra.** The top of the screen holds only what a text cannot be made without, marked "Required"; everything else is in the closed "Extra (optional)", marked "Optional". Versions, paths, the check for updates and going back are under "Details" of each row.

### Fixed

- The "⋯" of a record in the list fell under its row in a wide window, left gaps, and its menu opened under the next record.
- In a wide window the header of Settings and Components stood to the right of the list and ran over it.

## [3.0.0] - 2026-12-22

**Correction (2026-12-28):** `whisper-cli` **is** in the components list (Windows and macOS builds). Where this section says it is not, that was wrong: the Windows Standard and Portable builds carry it inside; Lite and macOS download it.

Version 3.0 is a new interface written from scratch, a components manager, a local speech engine as the default, a record screen with a player and editing, and a safer REST API. It is published **first as a GitHub pre-release** (tag `v3.0.0`, marked pre-release) so the live checks below can be done on it; the pre-release label is removed once they pass. The version files say `3.0.0`. "Not checked" below means nobody ran it on a real computer for this release.

### Added

- **New interface.** The first screen has two scenarios, **Get text** and **Summary**, with one queue and one list of records. Every record has its own scenario. A finished record shows its text with **Copy text** (plain text, no timestamps; a setting copies it with timestamps), says whether the speech was transcribed here, by an online service, or taken from the video's own subtitles, and can make a summary later. You can remove one record, continue a stopped one, or make a finished one again.
- **Look.** Light, dark and system themes, and two looks (Paper, Studio). The window works from 360 to 1600 px wide and at 800×600.
- **No setup wizard needed.** A new installation starts with local recognition (model `large-v3-turbo-q8_0`, the compressed turbo: smaller, faster on a weak computer, a small loss of accuracy; it is also the "recommended" mark in Components and the pick of the memory hint) and the results folder `Documents\v2t`. No summary service is chosen for you.
- **Help in plain words** (English, Russian, Ukrainian), with links into the settings: what goes to the internet, what is saved where, YouTube sign-in, limits, what to do when something fails.
- **Components** (its own screen, opened from the left column): what the program needs besides itself, with versions and sizes. One button downloads what a first text lacks. Update, update all, **go back to the previous version**, delete, or set your own path. Every download is pinned by address, size and SHA-256; a file that fails the check is thrown away; a new version is installed aside and switched in only after it passes a test run. When a job fails because a component is missing, the error offers the button that fixes it. The list now holds yt-dlp, Deno and ffmpeg (LGPL build).
- **Record screen** (a list of records, then one record with text, player and editing): the text beside a player; click a phrase to play it; edit a phrase by hand with Save / Cancel and Undo / Redo; hide the side panel or the video; hints on the buttons. Phrase times are kept for every new record. Export of the corrected text. A file or link that cannot be played is explained in words.
- **Separate speakers (who speaks when)** on a record that keeps its audio: a button beside the text tells who said what, on this computer, in any language. It needs a one-time download of about 63 MB (the sherpa-onnx program with voice models, pinned and removable in Settings → Components). The run can be stopped; speakers set by hand are kept and the text as it was is saved as a version. Built for Windows; the macOS files are pinned but **not run on a Mac**.
- **Split one speaker into two.** When the program heard one voice but there are two, it compares a voice vector of every phrase (the `embedding.onnx` model run through the `ort` crate on the speakers component's own runtime) and offers two speakers, or says there is no second voice. It acts only above guards (the second voice has at least 15% of the speech and 3 turns, the two centres are different enough, phrases of at least 1 s). **The thresholds were not tuned on live recordings** and the split was **not tried on a real recording of two voices** (see "Not checked"). Design: [ADR 0013](docs/adr/0013-voice-embeddings-for-speaker-split.md).
- **Speaker names, merge and split.** Give a speaker a name (it goes into every export and the clipboard), merge two speakers into one, give a phrase to another speaker, and keys **1–9** to assign the chosen phrase to a speaker.
- **Find and replace with a preview** in the text of a record: shows what will change before anything changes; one step, one Undo. Matching rules are the same in the window and in the core (shared test cases).
- **Versions of a record and compare.** Every big change keeps a version (the last 20 automatic ones and every one you save by hand; the original is always there). Restore any version, or compare the current text with one word by word (before / after).
- **A hand-corrected `.txt` is never overwritten.** If you changed the text file outside the app, a new run writes a new name `name (2).txt` and says so in the journal.
- **Online recognition after `whisper-1`:** a choice of Groq or OpenAI (see Changed).
- **Disk size of a record and deleting.** Settings show how much records take; delete one record (the exact text can be exported first), delete all kept sound at once, or delete what is no longer in the list. The queue never deletes files. A setting decides whether sound is kept. For a link record the sound can be downloaded again.
- **Key frames of the video beside the text.** A button takes one frame where the picture changes (at most one per 10 s, up to 120, small JPEG) with ffmpeg; a frame stands by its paragraph, a click plays that place. Frames count in the record size and are deleted with the record.
- **Speech models** with a catalog: pinned SHA-256, resumable downloads, a check for free disk space before the download, a hint to pick a smaller model for a weak computer, a warning to set the language explicitly for Ukrainian, and Silero VAD (finds where speech is, so subtitle times are more exact). A damaged file is reported and replaced only on request.
- **Graphics card acceleration** choice (Auto, CUDA, Vulkan, processor). If an accelerated run fails, the app repeats once on the processor and says it will be slower. Built into the code and tested with fakes; **not tried on a real video card**.
- **whisper-cli build workflow** (whisper.cpp 1.9.6): builds for Windows (processor, Vulkan) and macOS. It ran once on GitHub and all four builds passed. The files are **not in the components list and not in the installers yet**.
- **Summaries** (Brief): besides Gemini, **any OpenAI-compatible address**, a local one such as Ollama included; a recording without video gives a text-only summary; long texts are summarised in parts and merged, nothing is cut off; a summary can be made from any ready `.txt`, `.srt` or `.vtt` with no recording; the result is also saved as `.brief.json`, and the screen shows it from that file. A warning appears when a key would go unencrypted over `http://` to another computer.
- **Permission before sending.** Before sound, text, pictures or the file name go to an outside service, a window says what, to whom and why, and asks (once per service and kind of send). It can be taken back in Settings, under **Where your text goes**. A paid-service warning replaces the old price estimate.
- **YouTube sign-in** block in Settings: off until chosen; pick the browser and, if needed, the profile; **Check** tells in words whether it works. Errors name the reason: `[botCheck]`, `[rateLimited]`.
- **Installers and the release process** (Windows Standard and Lite, Portable ZIP, macOS Lite, `SHA256SUMS`, source archive, license folder, a **Licenses** section in Settings, a draft-only release workflow). The scripts and their parts are tested; **no installer was built or run, and the workflow was not run on GitHub**.
- The **MIT** license file; license fields in the package files.
- Only **one copy** of the app can run at a time.
- A setting to let yt-dlp read its own config files (off by default, so a stray config cannot change what the app does).
- A screenshot harness with automatic layout and accessibility checks (axe, contrast of text in four looks, keyboard-only walk-through, reduced motion).

### Changed

- **Online recognition now points at Groq by default** (model `whisper-large-v3-turbo`), with a choice of Groq, OpenAI or another address in Settings. OpenAI turns off `whisper-1` on 26 February 2027 and its replacement gives no phrase times; until then a notice in Settings and on a finished record offers **Switch to Groq** (the old key is cleared in the same save; permission to send is asked again for the new address). Saved settings are not rewritten. **Not tried with a real Groq key.**
- **The default model is `large-v3-turbo-q8_0`**, not the full `large-v3-turbo` (owner decision, 2026-12-19). It is the default of a new installation, the "recommended" mark and the **Take recommended** button in Components, and the first choice of the memory hint (the full turbo no longer shows as "best by memory" but can still be chosen by hand). Saved settings of an existing installation are not rewritten. The Standard installer is meant to carry this model, but **it is not in the installer yet** (see Known problems).
- **Separate speakers: the old methods are gone from the window.** The tinydiarize switch and the pyannote method (Python, Hugging Face token, script path) were removed; only the local **Separate speakers** and the split above remain. The REST option `labelSpeakers` stays until 4.0.
- **Settings save each field as you change it.** There is no Save button and no draft window; a field that could not be saved says so at the field. A settings file that cannot be read no longer wipes the settings or the keys.
- **Browser cookies only by explicit choice.** The old default read Firefox without asking. Now "Auto" means "not chosen" and the app tells you once. Cookie paths are cut out of yt-dlp messages.
- **A file of another recording is never overwritten**, in the window and over REST: the result gets `name (2).txt`. Audio and video follow the same rule. A failed write of the text-and-subtitles pair keeps the old pair or the new text, not half.
- **Downloads are checked.** Every tool download needs a size and a SHA-256; archives are unpacked with path checks; redirects must stay on `https`; models come only from the pinned address. A link starting with a dash is refused and every source is passed to yt-dlp after `--`.
- **The program window is hardened:** narrower permissions and content policy, only the results folder for opening saved files, program paths from the window must be full local paths (no network shares, no `..`). The Gemini key goes in a header and stays out of error texts.
- **Queue rebuilt around one lifecycle.** Stop, retry, resume, restart and clear behave the same way everywhere; a queue that cannot be read is no longer wiped; temporary folders are cleaned after errors and cancels; files of a stopped job are kept.
- **Speech output hygiene:** timestamps of a lost-marker move with their cue; `-->` never lands in WebVTT text; subtitle tags and a byte-order mark no longer leak into the text; a partly written result is not taken as finished.
- **Faster start.** The first JavaScript download is 491 kB instead of 1234 kB: other languages, the settings screen and the help load when needed.
- **Languages.** English, Russian and Ukrainian are complete and free of mixed languages. German, Spanish, French, Polish and Portuguese now have every text of English, in plain words, but are **machine-translated and not checked by native speakers**.
- **Ukrainian** interface cleaned of Russian words and broken strings. 190 texts that no screen reads were removed from all languages.
- The README, Help and release documents were rewritten for 3.0.

### Removed, and what replaces it

Nothing was removed without a working replacement.

| Removed | Replaced by |
|---|---|
| The setup wizard and its button in Help | Start with no wizard; local recognition by default for new installs; the wizard's actions are in Settings and Components |
| Profiles Simple / Quality / Power | Two scenarios plus quick switches for the result; the separate settings stay; saved settings are not changed |
| The old settings window with a Save button | The settings screen with a simple and an advanced level; each field is saved at once |
| The "TXT" plaque in the queue | The line "The text is always saved as a .txt file." |
| The checkbox "delete temporary files" (it did nothing) | The note that temporary files are deleted automatically, and the cleanup after cancels and errors was fixed first |
| The price estimate for pictures and documents | The warning about a paid send before the start |
| The "Kind" column | A link / file / folder mark with a spoken label on each record |
| The field for the path of `broken_links.txt` | The file lies in the results folder; a button saves it, shows where, and opens the folder |
| The checkbox for percent lines in the log | The percent is on the job itself; the log has no percent lines (the log file does not change) |
| The Deno / Node buttons | What yt-dlp needs is installed in Components; the field for JavaScript runtimes stays in advanced settings |
| The "Gemini free tier" checkbox | A clear error and the next step when the limit is exceeded |
| The old speaker settings: the tinydiarize switch and **Separate speakers (pyannote)** with its Hugging Face token, Python path, script path and failure choice; the `tools/diarize` folder; the `small.en-tdrz` model in the list of models | **Separate speakers** on a record (local, no token, no Python; the pyannote method itself is gone, the sherpa-onnx licence line stays only as attribution for the local separation). The REST option `labelSpeakers` stays until 4.0 and still uses `small.en-tdrz` if the file is in the models folder. A settings file that still has the old fields opens without an error; the fields are dropped at the next save, and a Hugging Face token left in the credential store or in a copy of the settings file is deleted |
| Unused code and texts nobody sees | Nothing is needed: a person cannot see them; functions REST uses were kept |

**Kept on purpose:** the recognition mode **Inside the app** is still there. The beta ships with it. It is to be removed before the final 3.0.0, only after local recognition ships inside the installers and has been checked on a clean computer; that is not yet true.

### Fixed

- **A hand-corrected text file was overwritten** by a later run. Now the window compares the file with the sum noted when it was written; if it changed outside, the new text goes to `name (2).txt` and the journal says so. REST and already finished records are unchanged.
- **Subtitles (`.vtt`) lost words of zero length** (in one test 153 of 159 words came out) and glued the next word to the previous one ("braveld"). Such words are now kept in both the plain and the speaker-marked modes. Side effect that is expected: a `.vtt` written again can differ from an old one, and so can the sum used by the check above. **Not checked on a live recording** (`.vtt` against `.txt`, word by word).
- **An online service lost phrase times** after a cut-off and retry (the saved chunks came back with no times), and one refusal of phrase times was forgotten on the next track of the same job. Times of saved chunks are now kept in a small file beside each chunk (an old chunk without one is read as before), and a refusal is remembered for the whole job. Accepted side effect (owner, 2026-12-19): three server errors in a row on the first track also turn phrase times off for the rest of that job; the text is not affected. **Not tried against a real provider** (cut and resume, a refusal on a multi-track job).

### REST API

The API keeps its behaviour. Security holes were closed, and a few things became visible. The complete list, with examples, is in [docs/API.md](docs/API.md), section "What changed since 2.x".

### Known problems

- **Local recognition needs whisper, which is not in the installers or the components list.** A clean install cannot make its first text locally until it is added (or an own `whisper-cli` is set, or an online service is used). The speech model `large-v3-turbo-q8_0` is also **not yet in the installer** (it is downloaded on first use); that the installer then uses the carried model and does not download the full turbo is **not checked**.
- **Splitting one speaker into two** may split wrongly or find no second voice: guard values are not tuned on live recordings, and the test voices in Russian and Ukrainian are synthetic (English voice reading transliterated text). It uses a release-candidate version of the `ort` crate (2.0.0-rc.15).
- A speaker renamed by hand on a record where the separation made the speaker can lose the name if the separation is run again.
- **The MSI installer and the Linux builds** are kept but are experimental and not checked.
- **Ukrainian speech can be detected as Russian** with automatic language, on some recordings. Setting the language to Ukrainian fixes the one recording that showed it.
- **Long subtitle cues:** with the voice-activity filter and the `small` model, one cue can cover up to about 77 seconds of mostly silence. Seen with the bare speech program; **not checked inside the app**, which builds cues from words in a different way.
- Silent recordings give an empty text; what the app shows for it was **not checked**.
- The "Inside the app" mode crashes on large models; use "On this computer".

### Not checked

- Installers, Portable ZIP, the release workflow, a clean Windows computer, upgrade from 2.x, uninstall, SmartScreen and Smart App Control behaviour.
- macOS: any build or run.
- CUDA and Vulkan on a real video card.
- **The live window as a whole** for the record screen cards (player, editing, find and replace, versions, speakers, key frames, deleting): tests and screenshots of a stand were run, a try copy was used by the owner, but a full pass of the finished window on real recordings was not done. In particular: real paste from the clipboard into the edit field; key frames through the asset protocol in `tauri dev`; the player at 800×600 with the new Undo / Redo labels (the toolbar may wrap in ru, uk, de, fr, pl); screenshots of all eight languages in light and dark.
- **Splitting one speaker into two on a real recording**, and the guard values on live records; the test voices in ru and uk are synthetic.
- A real **Groq** request (needs a key) and the OpenAI notice after 26 February 2027 (its wording is open).
- A real provider run for the saved phrase times after a cut-off, and a refusal on a multi-track job.
- A `.vtt` against the `.txt` word by word on a live recording (plain and speaker-marked).
- Screen readers (NVDA, VoiceOver).
- Summaries by a local model and of very long recordings.
- People using it without help; the translations by native speakers.
- Updating the program from inside the app: **not built**. Install a new version by hand. Components update inside the app.

## [2.0.26] - 2026-11-26

### Added

- **Queue persistence:** the workbench queue is saved to SQLite (`v2t-queue.db`) and restored on next launch. In-flight stages become pending; missing temp WAV artifacts are demoted for re-download. Temp cleanup skips work dirs still referenced by the saved queue.
- **ASR quality metadata (L3–L7):** `.info.json` now includes VAD speech ratio, cue quality (logprob / compression / no-speech), decode provenance, and content hashes; duplicate sources with the same media hash can skip re-ASR.
- **ASR acceptance tests** for loop collapse, determinism, retry RTF budget, and ±2s round-trip helpers.
- Output hygiene: `&amp;` only in HTML; zip names UTF-8; `.txt` derived from VTT cues when WebVTT is on.

### Fixed

- Span retry after loop collapse (±60s) remains the recovery path; full-file “luck” re-runs are not used.

## [2.0.25] - 2026-11-23

### Fixed

- **Whisper hallucination loops:** suppress non-speech tokens; if a chunk still repeats the same cue many times, retry once with temperature + VAD; always collapse remaining loops and insert a `[lost ~N min — ASR loop collapsed]` marker instead of leaving duplicate walls of text.

## [2.0.24] - 2026-11-21

### Fixed

- **Folder scan for transcription** only enqueues audio/video (mp4, wav, …). Images, PDF and DOCX no longer land in the Whisper queue.
- **Queue table layout:** open/reveal/Brief actions stay on one row; long labels ellipsize instead of breaking the grid.

## [2.0.23] - 2026-11-21

### Fixed

- **Drag-and-drop folders:** dropping a folder now scans for video/audio (and other media) and enqueues each file, instead of treating the folder path as a single broken `file` job.

## [2.0.22] - 2026-11-20

### Added

- **Brief / FDD design docs** in the desktop app: Gemini multimodal pipeline → Markdown + PDF, with scene/LLM anchors, caption-gate, and Preferences controls (document type + model quality profile). Default document type is **Brief**; FDD is optional.
- FDD PDF polish: inline screenshots under Business Rules, Work Items / ADO id harvest, Noto Sans fonts.
- Frame extraction: Teams/Meet strip crop plus content-window refine to drop desktop wallpaper around the active UI.

### Changed

- Accurate model profile uses a stronger Gemini Flash model when **FDD** mode is selected.

## [2.0.21] - 2026-11-14

### Fixed

- **Local Whisper + WebVTT:** word cue rebuild no longer fails the whole job when whisper.cpp token clocks step backward (`end_ms must be greater than start_ms`). Word timings are made monotonic before grouping; cue bounds use min/max across the group.
- If timed cues still cannot be built, fall back to segment-level cues, then keep `.txt` with a stub `.vtt` (`VTT skipped` note) instead of discarding the transcript. Pipeline logs a warning; resume treats the stub as complete.
- Chunk merge clamps inverted cue ends after overlap handling so long-file splits cannot abort on the same class of error.

## [2.0.20] - 2026-09-30

### Added

- **In-app Help** (header → Help / Справка): overview, common cases, speaker labels (Person 1/2 + why tags may be missing), transcription modes, outputs, YouTube/TikTok cookies, Preferences map, and limits. Full **en / ru / uk**; other UI locales fall back to English help text.
- Shortcuts from Help to open **Preferences** or the **Setup guide**.
- README user reference: common cases and “what each control does” (aligned with the in-app Help).

## [2.0.19] - 2026-08-08

### Added

- **Castbox channel expand:** paste a Castbox podcast channel URL in Links → Add URLs — expands into one queue job per episode (titles + direct media URLs), similar in spirit to feeding a YouTube playlist.

## [2.0.18] - 2026-07-31

### Fixed

- TikTok **IP blocked** is no longer treated like a soft 429: no download retries after subtitle probe already got the ban; job fails immediately with a clear hint.

## [2.0.17] - 2026-07-31

### Changed

- **Download min interval** default raised to **20 s** (+ 5 s jitter) to reduce TikTok IP blocks on bulk queues (was 1.5 s).
- Preferences → Media tools: editable **Download min interval** and **jitter** (seconds). Existing installs still on ≤1.5 s are migrated on load.

## [2.0.16] - 2026-07-31

### Added

- **Dual queues:** separate Download and Transcription panels with independent Stop, concurrency limits, and backpressure so temp WAVs do not fill the disk unbounded.
- **yt-dlp pacing / retry:** min interval, jitter, backoff on 403/429/503, TikTok IP-block classified as rate-limit with a clear hint.
- TikTok `/photo/` and bare profile URLs marked **unsupported** (no wasted yt-dlp calls).
- Queue progress: after download, show **Waiting for transcription…** instead of a stuck yt-dlp 100% bar; indeterminate bar when percent is unknown.
- Stage errors (`acquire` / `transcribe`) are written to the session log.

### Fixed

- TikTok + “keep downloaded video”: reuse the already-downloaded file instead of a second yt-dlp pass (request amplification 3→1 for single-item URLs).
- Local Whisper: read JSON/txt with **lossy UTF-8** so non-UTF-8 whisper-cli output no longer fails the job (and forces a full re-download on retry).
- **Temp leak:** always delete `v2t-work-*` after a successful job; discard artifacts on Stop / retry acquire; startup sweep of orphans older than **2 hours** (also `v2t-subs-*`).
- yt-dlp failure text prefers real `ERROR:` / HTTP lines over the trailing “version older than 90 days” WARNING.

### Changed

- Quality / Power profiles set **Delete temp after success** on (kept media still uses Keep downloaded audio/video).

## [2.0.15] - 2026-07-29

### Added
- Queue: retry failed URL jobs directly from the error row.
- Queue: “Save broken links” helper — rewrites the links file to keep only URLs that are still missing after the batch (and saves a copy into the output folder).
- Queue/Exports: optional media info sidecar next to the transcript (`*.info.json`) controlled by the “Info” chip / “Save media info”.

## [2.0.14] - 2026-07-25

### Added

- **Post-ASR pyannote diarize (opt-in):** after Whisper, assign Person 1 / Person 2 on the same timestamps for **any language** (including Russian). Preferences → Advanced → Speakers (pyannote): HF token (keychain), Python path, fail policy. CLI: `tools/diarize/`.
- When pyannote diarize is enabled, **tinydiarize is skipped** so ASR language is not forced to English.

### Fixed

- **Label speakers safety:** tinydiarize / `-l en` only when Default video language is explicitly **English**. Auto / ru / uk keep WebVTT timings without Person tags (and without ruining the transcript).
- **Preferences Save** also applies REST API server start/stop (no longer need a separate “Apply / restart” only path).

## [2.0.13] - 2026-07-22

### Fixed

- **Save downloaded video + playlists:** the second yt-dlp pass no longer writes every playlist entry to one fixed `.mp4` path (only the last file survived). Playlist / `list=` URLs now use a unique output template per entry.
- Playlist videos are saved under **`output/<playlist title>/`**, not flat in the output root.

### Changed

- Kept videos prefer **≤720p** (`bv*[height<=720]+ba/…`) instead of unrestricted best quality.

## [2.0.12] - 2026-07-18

### Fixed

- **yt-dlp Chrome/Edge cookies on Windows:** if cookie DB copy/decrypt fails, retry the download **without** browser cookies (public videos often work). Clearer error text points to Firefox or Disabled in Preferences.
- **Auto cookies on Windows** now prefer **Firefox** (not Edge). Chrome/Edge app-bound encryption remains unreliable for yt-dlp.
- **In-app Whisper (WASM):** `large-v3` / `large-v3-turbo` are no longer offered for browser mode (clamp to **medium**). OrtRun crashes get an actionable message — use local whisper-cli for large-v3 quality.

## [2.0.11] - 2026-07-18

### Changed

- **Setup guide (onboarding) redesign.** Light theme aligned with Preferences; profile chips (Simple / Quality / Power) instead of dark radios.
- **Profile-gated setup paths.** Simple = short path (5 steps, in-app Whisper by default, no Deno/cookies). Quality / Power = full tools + transcription + engine (7 steps). Power keeps Deno / cookies advanced tools.
- Documents folder is auto-filled on the Output step when empty; Escape closes the wizard (does not mark setup complete); “Finish later” completes onboarding.

### Fixed

- **Preferences layout:** profile bar no longer overlaps General / Transcription / Tools tabs (grid row collision at 800×600).
- Preferences content area gets usable height again — scrolling the settings pane actually moves content (profile card no longer ate the viewport via `flex-basis` height).

## [2.0.10] - 2026-07-18

### Added

- **Usage profiles (Simple / Quality / Power).** Intent presets for TikTok/YouTube vs meeting-grade WebVTT vs power-user tooling. Chosen in onboarding; switchable in Preferences (shows **Custom** when you diverge). API keys, output folder, and tool paths are preserved on switch.
- Simple profile keeps a Tools tab (ffmpeg / yt-dlp / cookies) but hides Vision, speakers, REST API, and recursive scan.

### Notes

- **Quality** ≈ high-quality WebVTT defaults from v2.0.9 recommendations (`exportWebVtt`, `large-v3` / `whisper-1`, keep audio).
- **Power** adds keep video, SRT, recursive folder scan, and full advanced surface.
- Existing installs without `profileId` load as **Custom** (no silent rewrite).

## [2.0.9] - 2026-07-18

### Added

- **Local Whisper model `large-v3`** in the catalog (~2.9 GiB ggml). Selectable in Preferences alongside `medium` and `large-v3-turbo` (browser/WASM maps to `Xenova/whisper-large-v3`).
- **Workbench UX polish:** clearer batch-first flow, Preferences sheet with dirty/save/discard, compact readiness when healthy, format badges (TXT / VTT / SRT), batch + per-item language overrides.

### Changed

- **Single source of truth for `.txt` and `.vtt`.** Plain text is built from the same timed segments as WebVTT (no divergent chunk-merge paths).
- **Smarter WebVTT cue wrapping:** longer cue budget, avoid orphan weak tails (`a` / `to` / `of`…), break on speaker change when labels are enabled.
- **Speaker-aware cues:** with *Label speakers*, word rebuild prefers Person labels from tokens (or interpolated spans) instead of segment-only fallback.

### Notes — transcription quality (benchmark)

Side-by-side check on a ~22.6 min English meeting (same media), compared to Microsoft Teams captions and YouTube auto-captions. Overlap = Jaccard on unique word tokens (case-insensitive); higher is closer to the reference.

| Engine | vs Teams | vs YouTube | Notes |
|--------|----------|------------|-------|
| OpenAI `whisper-1` (HTTP) | **0.90** | **0.90** | ~50 s cloud; ~$0.14 for this call (`$0.006`/min) |
| Local **`large-v3`** (CUDA) | **0.90** | **0.92** | ~1.6 min on RTX 3060 Ti; $0 |
| YouTube auto-captions | 0.89 | — | External reference |
| Local `medium` | 0.83 | 0.85 | Solid default when disk/VRAM is limited |
| Local `large-v3-turbo` | 0.64 | 0.65 | Faster, but more hallucinations / loops on this file |

Domain spot-check (opening phrase “bulk upload”): Teams / OpenAI / `large-v3` got **bulk**; local `medium` often said **Bork**. Speaker *names* (Teams) are not available from generic Whisper; tinydiarize only yields Person 1 / Person 2.

**OpenAI `gpt-4o-transcribe` / `gpt-4o-mini-transcribe`:** not recommended for long meetings as a drop-in — they hit output-token caps and return truncated text unless you chunk audio yourself. Prefer `whisper-1` (or another provider that returns full `verbose_json` with segments) for WebVTT.

### Recommendations — high-quality WebVTT

1. **Turn on** *Export timed transcript as WebVTT* (and keep language set, e.g. `en`, when known).
2. **Best local quality:** Whisper model **`large-v3`** + GPU whisper-cli (CUDA/Vulkan when available). Expect ~3 GB download once.
3. **Best cloud quality / least setup:** transcription mode **HTTP API** → `https://api.openai.com/v1`, model **`whisper-1`**, API key in Preferences (OS keychain). Requires `verbose_json` with segment (or word) timestamps.
4. **Balanced local:** `medium` if disk/VRAM is tight; verify **`large-v3-turbo`** on your own audio before relying on it for long meetings (we saw OK-loops / missing content with aggressive VAD on this sample).
5. **Speakers:** enable *Label speakers* only when you need turn markers; use `small.en-tdrz` (English). Do not expect Teams-style real names.
6. **Do not** post-process with a general LLM as the primary STT step — use a stronger ASR model first; optional LLM polish is separate and can drift from timed cues.
7. **Validate** that `.txt` and `.vtt` wording match after export (they should, by design, in this release).

## [2.0.8] - 2026-07-18

### Added

- **Timed WebVTT export.** Optional setting *Export timed transcript as WebVTT* writes a `.vtt` file next to each `.txt` (segment timestamps, millisecond precision). Plain text is still always saved.
- **All transcription modes.** WebVTT works for Local Whisper (whisper.cpp), HTTP API (`verbose_json`), Browser/WASM (Transformers.js), and YouTube subtitle fast-path when timings exist.
- **Speaker roles (experimental).** *Label speakers (Person 1 / Person 2)* via whisper.cpp tinydiarize (`small.en-tdrz`). Role labels only — not real names. Local Whisper + WebVTT required.
- **REST API overrides.** `POST /v1/jobs` and batches accept `options.exportWebVtt` and `options.labelSpeakers` (camelCase). `labelSpeakers: true` also enables WebVTT for that job.
- **Quality pipeline for local timed export:** Silero VAD (auto-downloaded with models), DTW token timestamps, word/token cue builder, chunk overlap + dedupe, fail-closed when timestamps are missing.

### Fixed

- Long sparse-speech cues and timestamps past media duration on local Whisper WebVTT export.
- Crash-safe atomic publish of `.txt` + `.vtt` pairs; resume checks both files when WebVTT is enabled.

### Notes

- Speaker labeling uses the English tinydiarize model and is best for English meetings.
- HTTP providers must return usable segment/word timestamps when WebVTT is on; otherwise the job fails with a clear message (no synthetic times).

## [2.0.7] - 2026-07-03

### Исправлено

- **Плейлисты: отдельный файл на каждый ролик.** При шаблоне без `{track}` (например `{title}_{date}.txt`) все треки плейлиста перезаписывали один и тот же `.txt`/`.m4a`; resume пропускал треки 2…N как «уже готово». Если в шаблоне нет `{track}`, а в задаче несколько роликов, к имени автоматически добавляется `_t1`, `_t2`, …

## [2.0.6] - 2026-07-03

### Изменено

- **YouTube: `watch?v=…&list=…` скачивает весь плейлист.** Раньше для ссылок из браузера принудительно ставился `--no-playlist` и обрабатывалось только одно видео из `v=`, хотя UI показывал полный список. Теперь поведение совпадает с `playlist?list=…` — все ролики в очереди и в выводе.

### Исправлено

- **Чеклист после «Загрузить ffmpeg и yt-dlp».** Список готовности обновляется сразу после установки медиа-инструментов, без перезапуска приложения.

## [2.0.5] - 2026-06-17

### Исправлено

- **TikTok: корневая причина video-only.** yt-dlp по умолчанию брал HEVC (`bytevc1_1080p`, ~8.35 MiB) — в скачанном MP4 нет воспроизводимой аудиодорожки, хотя в списке форматов `acodec=aac`. Для TikTok-URL теперь сразу используется селектор H.264 + AAC (`b[vcodec^=avc1]/…/download/b`). Локально проверено на `https://vt.tiktok.com/ZSQXqHkn8` — WAV ~4.3 MB / ~134 s.

## [2.0.4] - 2026-06-17

### Исправлено

- **TikTok / DASH: merge-retry теперь срабатывает без ffprobe.** Если рядом с `ffmpeg` нет `ffprobe.exe`, проверка аудиодорожки идёт через `ffmpeg -i` (разбор stderr). При video-only файле после `ba/b` автоматически запускается повторная загрузка `bv*+ba/b`.

## [2.0.3] - 2026-06-17

### Исправлено

- **TikTok / DASH: video-only fallback больше не ломает нормализацию.** Если `yt-dlp -x` упал на постпроцессинге, повторная загрузка теперь идёт как **best audio** (`-f ba/b`). Если источник отдаёт раздельные потоки и получается файл без аудиодорожки — выполняется второй retry с **merge video+audio** (`-f bv*+ba/b --merge-output-format mp4`). Дополнительно ffmpeg-нормализация теперь явно маппит аудио (`-vn -map 0:a:0`) и даёт понятную ошибку, если аудио отсутствует.

## [2.0.2] - 2026-05-26

### Исправлено

- **TikTok URL больше не падают на шаге `yt-dlp -x`, если постпроцессор не может определить аудиокодек через `ffprobe`.** При ошибке `unable to obtain file audio codec with ffprobe` pipeline теперь автоматически повторяет загрузку без `-x` и извлекает аудио уже своим `ffmpeg`, поэтому транскрибация продолжается вместо фатального `yt-dlp failed (exit 1)`.
- **Сохранение скачанного аудио после fallback.** Когда URL пришлось догружать как исходное медиа без `-x`, шаг сохранения аудио теперь корректно различает уже-готовый аудиофайл и сырой video/media input, чтобы не ломать экспорт рядом с успешной транскрипцией.

## [2.0.1] - 2026-05-22

### Исправлено

- **API-ключи не сохранялись после перезапуска.** Crate `keyring` подключался без платформенного бэкенда (`keyring = "3"`), из-за чего в 3.x использовалось mock-хранилище в памяти: запись «успешна», но в никуда. После рестарта ключ читался как пустой. Включены нативные бэкенды (`features = ["windows-native", "apple-native"]`) → ключи теперь реально пишутся в Windows Credential Manager и macOS Keychain. Чинит сразу оба ключа: транскрипционный (`api_key`) и Vision/OCR Gemini (`gemini_api_key`).

> После обновления ключ нужно ввести заново один раз — ранее «потерянные» ключи физически нигде не сохранялись.

## [1.9.0] - 2026-05-21

### Добавлено

- **UI-панель управления REST API** (Settings → секция «REST API»): тумблер вкл/выкл, поле порта, показ/скрытие и копирование bearer-токена (моноширинный), кнопка регенерации токена, статус-пип (running/stopped) со ссылкой на Swagger UI, кнопка «Apply / restart server». Больше не нужно править `settings.json` руками. Новая Tauri-команда `api_server_regenerate_token`.
- **M4 — SQLite-персистентность API** (`app_data/v2t-api.db`, WAL): джобы и батчи пишутся через write-through и переживают рестарт v2t. При следующем старте история восстанавливается; задачи, бывшие в работе на момент остановки, помечаются новым статусом **`interrupted`**. До открытия БД (и в тестах) реестр работает чисто в памяти — деградация безопасная.

### Изменено

- `ApiJobStatus` получил вариант `interrupted` (в агрегате батча считается вместе с `failed`, чтобы суммы сходились).

## [1.8.2] - 2026-05-21

### Изменено — UI polish pass

Косметический проход без изменения функциональности: добавлены микровзаимодействия и наведён порядок в шапке. Линза — design-critique + принципы Эмиля Ковальски (Sonner/Vaul) + базовый WCAG-контраст.

- **Motion**: нажатие кнопок даёт отклик (`:active` scale 0.97) + плавные ховеры; клавиатурные фокус-кольца (`:focus-visible`) на всех контролах; мягкое появление модалки онбординга (scale-in + fade) и затемнения фона; въезд тоста; подсветка drop-zone на наведении; плавное подчёркивание вкладок. Всё уважает `prefers-reduced-motion`.
- **Readiness-панель сворачивается** в одну зелёную строку, когда все проверки пройдены (клик — развернуть). Освобождает ~половину окна 800×600, поднимая очередь/`Start queue` ближе к верху.
- **Бейдж версии/API** переехал в один ряд с кнопками шапки (раньше занимал отдельную строку); статус API — цветной пип, читаемый контраст.
- **Контраст**: подняты слишком тёмные серые тексты (`#6b7080` → `#8b8fa3`) до WCAG AA.

## [1.8.1] - 2026-05-19

### Добавлено

- **Бейдж версии в header** — внизу шапки показывается `v<версия>` (читается из бандла через `getVersion()`, рантайм-источник правды о запущенной сборке) и статус REST API: `API :8788 ●` зелёным, когда сервер слушает, либо `API off`. Тултип на активном бейдже ведёт на `/v1/docs`. Способ глазами убедиться, какая именно сборка запущена и поднялся ли API.

### Изменено / исправлено

- **Честный статус API-сервера**: bind сокета теперь синхронный в `apply_settings` — занятый порт (или любая ошибка bind) сразу возвращается в `api_server_apply` и виден в UI/логе, а флаг «running» выставляется только после успешного bind. Раньше при занятом порте бейдж/статус мог соврать «running», пока сервер на деле не слушал.
- TS-тип `AppSettings` дополнен секцией `apiServer` — round-trip сохранения настроек из UI больше гарантированно не теряет конфиг сервера.

## [1.8.0] - 2026-05-19

### Добавлено

- **Локальный REST API** — пока v2t запущен, поднимается HTTP-сервер на `127.0.0.1:<port>` (по умолчанию `8788`). Внешний сервис ставит задачи по URL или локальному файлу, опрашивает статус, забирает текст транскрипта, получает webhook на завершение. Подробная инструкция и примеры (curl, Python, sseclient, Flask-приёмник вебхуков): [`docs/API.md`](docs/API.md). Включается в `settings.json` секцией `apiServer: { enabled: true }` (или через Tauri-команду `api_server_apply`) — bearer-токен (32 байта hex) генерируется автоматически при первом enable.
- **Эндпоинты v1**: `GET /v1/health`, `POST /v1/jobs`, `GET /v1/jobs/{id}`, `GET /v1/jobs/{id}/transcript`, `POST /v1/jobs/{id}/cancel`, `GET /v1/jobs/{id}/events` (SSE), `POST /v1/batches` (до 1000 items), `GET /v1/batches/{id}` (агрегированный статус). Атомарная валидация батча: ошибка в N-м item откатывает уже зарегистрированные. Глобальный лимит конкуррентных запусков — 2 (хардкод M3, далее настраивается).
- **Webhook delivery** — POST на `callback.url` при достижении терминального статуса. Идемпотентный `X-V2T-Delivery-Id` (UUID), HMAC-SHA256 в `X-V2T-Signature` по `callback.secret`. 3 попытки с экспоненциальной задержкой, 4xx не ретраится.
- **Swagger UI и OpenAPI 3.1** — без auth по `/v1/docs` и `/v1/openapi.json`. Кнопка Authorize в UI принимает bearer-токен; спека пригодна для client-codegen через `openapi-generator`.
- **`ProgressSink` trait** — все события прогресса теперь идут через абстракцию (`progress.rs`). Реализации: `TauriSink` (webview + session log, прежнее поведение), `ApiJobSink` (REST registry + broadcast канал для SSE). Открыл возможность подключать произвольные приёмники без правки бизнес-кода.

### Изменено

- `job::run_process_queue_item` принимает `sink: SinkHandle` параметром (раньше внутри строил `TauriSink` из `AppHandle`).
- Tauri-команды `process_queue_item`, `download_whisper_model`, `download_media_tools`, `download_whisper_cli`, `install_deno`, `browser_queue_job_finish` теперь конструируют `TauriSink` в `lib.rs` и пробрасывают вниз — wire-формат событий в JS остаётся прежним.
- `AppSettings` получил секцию `apiServer: { enabled, port, bearerToken }` (всё с serde defaults — старые `settings.json` подгрузятся без правок).

### Известные ограничения / scope M2-M3.5

- **In-memory state** — батчи и история джобов живут только пока v2t запущен; рестарт = очистка. SQLite-персистентность запланирована на M4.
- **Только localhost** — bind строго на `127.0.0.1`, без LAN-доступа и без CORS. Для удалённого потребителя нужен ваш собственный backend в качестве прокси.
- **Hardcoded concurrency = 2** — больше нагружать локальную машину параллельным yt-dlp / ffmpeg / whisper рискованно. Настройка появится в M4.
- **`browserWhisper` режим** недоступен через REST (нужен webview).

## [1.7.0] - 2026-04-30

### Добавлено

- **Локализация UI на 8 языках** (Wave 6 / M1-M7). Полный i18n-стек на `react-i18next` с типизированными ключами (`t("typo")` падает в TS), Vite glob-loader для авто-подхвата новых каталогов, custom detector завязанный на Tauri-backed `settings.json` (один источник правды). Каталоги — per-component: `src/locales/{en,uk,ru,de,es,fr,pl,pt}/{common,onboarding,settings,queue,readiness}.json` (8 локалей × 5 namespaces = 40 файлов, **344 ключа** на локаль = **2752 переведённых строк**).
- **Двойной переключатель языка**: компактный `<select>` в header (~80px, флаг + ISO 2-буквы) и полный в Settings → секция «Language» (Українська, Polski, Português, …). Auto-режим (default) читает `navigator.language` и подбирает локаль; на непокрытом языке — fallback на EN. Поле `uiLanguage: UiLanguage` в `AppSettings` (Rust enum + TS union, 9 вариантов с auto), persist мгновенный без Save.
- **Translation-bot, переиспользованный из NumbersM** (`scripts/translation-bot/`). Local Ollama (Qwen2.5-Coder:7b на RTX 3060 Ti, ~1.7s/строка) с adaptированным под v2t prompt'ом (Tauri desktop transcriber, technical audience, formal-you), v2t-glossary (yt-dlp, ffmpeg, Whisper, CUDA, mp3, …), валидация PLACEHOLDER_DRIFT / GLOSSARY_LOST / LENGTH_OUT_OF_BAND / CHECK_REQUESTED. Bot за 1ч13м (на 8GB VRAM RTX 3060 Ti) перевёл все 7 целевых локалей одной overnight-сессией; merge-script (`scripts/merge-i18n-drafts.mjs`) расфасовал flat-keys драфты в per-namespace catalogs. Драфты остаются в `output/drafts/` (gitignored) для повторного merge после правок.
- **CI-gate `npm run check:i18n`** (`scripts/check-i18n-keys.mjs`) — проверяет, что каждый ключ из `en/*.json` присутствует и непуст в каждой целевой локали. Default — advisory; `CHECK_I18N_STRICT=1` блокирует build при пропусках.
- Все 8 UI-компонентов (`OnboardingWizard` 1071 LOC, `SettingsPanel` 1055 LOC, `QueuePanel` 857 LOC, плюс `App.tsx`, `ReadinessPanel`, `DependencyBar`, `SubtaskRow`, `JobProgressBar`) переведены на `t("key")` / `<Trans i18nKey="..." components={{strong, code, a}}>`. Inline JSX-литералов длиннее двух слов в коде нет.

### Изменено

- Vitest setup (`src/test/setup.ts`) импортирует `./i18n` до component render — без этого `useTranslation()` возвращал raw keys и text-matchers ломались.
- Все vitest-тесты переведены на `data-testid` / `data-attr` matchers — language-independent. Новые testid: `cloud-credential-store-hint`, `readiness-open-settings`, `queue-panel`, `data-queue-running` атрибут на queue-panel.
- Header — табы получили `data-testid="tab-queue"` / `tab-settings` для устойчивых e2e-проверок.

### Известные ограничения

- Bot оставил ~428 advisory warnings в драфтах (CHECK_REQUESTED 25-29% в UA/PL — модель самопометила context-poor короткие ключи). UA + RU прошли human review; **DE/ES/FR/PL/PT** ждут bug-репортов от пользователей, которые там работают (MIT-проект, ограниченный bandwidth ревьюеров).
- Backend (Rust) error messages и log-строки `[yt-dlp] X% …` / `[ffmpeg] …` намеренно остаются английскими — это технический поток, идёт в support-тикеты.

## [1.6.0] - 2026-04-29

### Добавлено

- **Subtitles fast-path для YouTube** (Wave 5 / K). Новые настройки `useSubtitlesWhenAvailable` (default `false`), `subtitlePriorityLangs` (default `["uk", "ru", "en"]`), `keepSrt` (default `false`). Когда настройка включена и у одиночного видео есть **ручные** субтитры в одном из приоритетных языков, pipeline пропускает скачивание + Whisper и сразу забирает `.srt` через `yt-dlp --write-subs --skip-download --convert-subs srt --no-write-auto-subs`, конвертирует в plain text и сохраняет как обычный транскрипт. Auto-generated captions намеренно игнорируются (на UA/RU они стабильно хуже Whisper-medium). Plain-playlist URL'ы (`youtube.com/playlist?list=...`) пропускают fast-path и идут обычным маршрутом — пер-видео probe для 100-элементного плейлиста не оправдан.
- Новый модуль `subs.rs`: `probe_subs` (`yt-dlp --skip-download --dump-json`), `pick_priority_lang` (exact + regional prefix matching), `download_srt`, `srt_to_plain_text` (вырезает индексы, тайминги, inline `<i>`/`{\an8}` теги; склеивает многострочные cue'ы пробелом, разделяет cue'ы переводом строки). Любая ошибка fast-path логируется в фазе `subs` и pipeline продолжается обычным путём — для пользователя это просто медленнее, не fatal.
- В UI: секция Settings → "Subtitles fast-path" с тогглом, инпутом приоритетных языков и опцией keep-srt. В `SubtaskRow` для статуса `done` с reason `from subs (<lang>)` иконка ✓ заменяется на 📝 — видно, какие ролики транскрибированы из субтитров без Whisper.
- Тесты: 16 новых rust-кейсов в `subs::tests` (probe parser, выбор языка с приоритетами и regional prefix, srt parser с CRLF / Unicode / inline-тегами / пустыми cue'ами, `is_pure_playlist_url` детектор), 1 новый settings-test (default langs при отсутствии поля), 1 новый vitest для секции Settings.

## [1.5.0] - 2026-04-29

### Добавлено

- **Имена плейлиста и список subtasks под джобой** (Wave 4 / J2). Перед скачиванием запускается pre-resolve `yt-dlp --flat-playlist --dump-single-json --encoding utf-8 -- <url>` (новый модуль `yt_dlp_metadata`); полученные `title` / `entries` уходят в UI новым событием `playlist-resolved`. В заголовке джобы отображается `<playlist title> (N videos)`, под прогресс-баром — список роликов с реальными именами вместо id. Pre-resolve полностью best-effort: ошибка (приватный плейлист, single video, нет интернета, yt-dlp version mismatch) логируется в фазе `yt-dlp-meta` и не прерывает основной pipeline.
- **Per-subtask статус-иконки** (J3): `⏸ pending` / `▶ running` / `✓ done` / `⏭ skipped` / `✗ error`. Бэкенд эмитит новое событие `subtask-status` (поля `subtaskIndex`, `status`, `reason`) на старте/успехе/ошибке транскрипции каждого ролика, плюс отдельно при resume (`skipped`, reason `already done` — серым, не как ошибка). Активный по `queue-job-progress.subtaskIndex` ролик подсвечивается ▶ даже если бэк ещё не прислал явный `running`.
- **Кликабельные ссылки на ролики**: заголовок subtask открывается в системном браузере через `tauri-plugin-opener::openUrl`.
- **Retry per-item**: на упавшем ролике появляется кнопка `↻ retry`, которая ставит в очередь новую URL-джобу с очищенным от `list=` / `index=` / `start_radio=` watch-URL — текущий плейлист не тревожится. Хелпер `stripPlaylistParams` повторяет защиту, которую `youtube_watch_url_should_use_no_playlist` уже даёт на бэкенде (defense in depth).
- Новые компоненты `SubtaskList.tsx`, `SubtaskRow.tsx`, CSS-блок `.subtask-list` / `.subtask-row*` (collapsible-ready под ≥132 ролика, max-height со скроллом).
- Тесты: 6 новых rust-кейсов для `yt_dlp_metadata` (playlist с entries, single-video shape, fallback на watch-URL и id, авто-индекс по позиции, broken JSON).

## [1.5.0-rc3] - 2026-04-29

### Добавлено

- **Структурный per-item progress в Queue** (Wave 3 / J1). Под карточкой работающей джобы — компактная строка `<phase> N/M  PERCENT%  <speed/ETA>` и линейный прогресс-бар, обновляются в реальном времени по `queue-job-progress`. Парсер yt-dlp теперь возвращает структурированный enum `YtDlpEvent` (`Item { n, total }`, `Progress { percent_bucket, tail }`, `ExtractAudio`, `Merger`); payload `queue-job-progress` расширен полями `subtaskIndex` / `subtaskTotal` / `subtaskPercent`. Stdout- и stderr-readers yt-dlp используют общий `SubtaskState`, поэтому индекс и общее число роликов корректно подтягиваются к каждому % события.
- **Collapsible log + фильтр шума.** Лог-блок свёрнут по умолчанию (Show log ▾ / Hide log ▴). Чекбокс «Show download %» (default off) скрывает шумные `[yt-dlp] N% …` строки из видимой части лога — сами строки остаются в state и попадают в Open log file / Copy. Полный лог + sr-only-копия сохраняются для скрин-ридеров.
- **Локальные файлы — basename без расширения** (J4). Drop, Add files, Add folder и folder-scan теперь показывают только имя файла без родительских каталогов и расширения; полный путь — в `title`. Новый хелпер `fileBasenameNoExt` обрабатывает Windows- и Unix-разделители, сохраняет dot-файлы (`.env`).
- Новый компонент `JobProgressBar.tsx` (HTML `<progress>` со стилями), новый CSS-блок `.job-progress*` / `.queue-progress-row`.
- Тесты: 5 новых vitest-кейсов для `fileBasenameNoExt`, 2 новых rust-теста для `YtDlpEvent::short_message` и обновлённые ассерты под новый shape парсера.

## [1.5.0-rc2] - 2026-04-29

### Добавлено

- **GPU acceleration для local Whisper** (Windows): новая настройка `whisperAcceleration` (`Auto` / `CUDA` / `Vulkan` / `CPU`). На NVIDIA RTX-class GPU `large-v3-turbo` работает ~10-20× быстрее CPU. Расширен `tools.manifest.json` (whisper.cpp v1.8.4 cuBLAS и Vulkan-сборки), скачивание выбирает нужный zip по выбранному backend и распаковывает в per-variant директорию (`whisper-cpp-cublas`, `whisper-cpp-vulkan`, `whisper-cpp-cpu`) — варианты могут сосуществовать.
- **Авто-детект GPU** (`gpu_detect.rs`): WMI-запрос `Win32_VideoController` через PowerShell, классификация Nvidia/Amd/Intel/None, новая Tauri-команда `detect_gpu`. На macOS / Linux команда возвращает `None` (фолбэк на CPU). Хинт показывается в Settings и в шаге Local Whisper мастера первого запуска.
- **CPU fallback** в `whisper_local.rs`: если `whisper-cli` падает с типичной ошибкой инициализации GPU (`cudaGetDeviceCount`, `cuBLAS`, `failed to initialize Vulkan`, …) и установлен CPU-вариант — текущий трек автоматически перезапускается на CPU-build, в лог уходит сообщение `[whisper] GPU init failed, falling back to CPU`.
- В мастере первого запуска при найденной NVIDIA — ненавязчивая отметка «Enable CUDA acceleration (recommended)» в шаге Local Whisper.

### Изменено

- В манифесте `whisper_zip` → `whisper_zip_cpu` (плюс новые `whisper_zip_cublas` / `whisper_zip_vulkan`); `schema_version` поднят до `2`. Для CPU-bundle хэш SHA-256 проверяется как раньше; для cuBLAS / Vulkan upstream-zip пока без хэша (можно вписать позже как для FFmpeg-BtbN).

## [1.5.0-rc1] - 2026-04-29

### Добавлено

- **Heartbeat-watchdog для yt-dlp** (120 сек) вместо wall-clock-таймаута 900 сек: длинные плейлисты докачиваются произвольное время, реально зависший yt-dlp убивается за ~2 мин. Реализация — `pipeline::run_yt_dlp_streaming` с per-line streaming stdout+stderr.
- **Streaming-парсер прогресса yt-dlp** (`yt_dlp_progress.rs`): распознаёт `Downloading item N of M`, `[download] X% of …`, `[ExtractAudio]`, `[Merger]`; эмитит `queue-job-progress` с фазой `yt-dlp` / `yt-dlp-video` (5%-bucket для уменьшения шума).
- **Сборка мусора во временной папке**: модуль `temp_cleanup` сканирует `%TEMP%` на старте приложения и удаляет осиротевшие `v2t-work-*` старше 24 часов (после kill -9 / panic / `delete_audio_after=false`).
- Флаг `--newline` в обоих yt-dlp-вызовах (audio-pass + video-pass) — даёт построчные progress-updates вместо `\r`-перезаписи одной линии.

### Исправлено

- **Windows / video-pass: `OSError: [Errno 22]` на UA/RU заголовках** (`I+ encoding-fix`). Под `Stdio::piped()` Windows назначает stdout кодовую страницу `cp1252`, и Python внутри yt-dlp падает при flush кириллических metadata-строк с exit 120. Теперь у дочернего процесса `PYTHONIOENCODING=utf-8` + флаг yt-dlp `--encoding utf-8` (двойной пояс).
- Cleanup `work_dir` на error-path первого прохода yt-dlp — больше не оставляет недокачанные части в `%TEMP%`.

## [1.4.0] - 2026-04-15

### Добавлено

- Настройка **Save downloaded audio**: сохранение извлечённого аудио в папку вывода — симметрично опции «Save downloaded video». Работает для URL-джоб (копия из первого прохода yt-dlp, без повторной закачки) и локальных видеофайлов (извлечение через ffmpeg). Локальные аудиофайлы пропускаются.
- Селектор **Audio format**: `Original` (без перекодирования — bestaudio / `-c:a copy`; контейнер определяется ffprobe: aac→m4a, opus→.opus, vorbis→.ogg, flac→.flac, fallback AAC/m4a), `m4a` (AAC) и `mp3`.
- Новый модуль `audio_save` с `copy_downloaded_audio` и `extract_audio_from_local_video`. Ошибки сохранения аудио не прерывают транскрипцию, а уходят в лог канала `audio-save`.

### Изменено

- `PrepareAudioResult` теперь отдаёт `source_media_files`, index-aligned с `wav_paths` — джоба использует это, чтобы забрать исходное аудио до нормализации в 16 kHz WAV.
- `output_template::format_output_filename` обобщён: для legacy-шаблонов без `{ext}` суффикс `.txt` переписывается в любой целевой extension (не только `.mp4`).

## [1.3.0] - 2026-04-01

### Добавлено

- Настройка **Browser cookies source** для yt-dlp: прямое чтение cookies из Chrome, Brave, Edge или Firefox через `--cookies-from-browser` для YouTube и TikTok.
- Быстрые чипы для **yt-dlp JS runtimes** (`deno`, `nodejs`, `node`) в настройках и в мастере первого запуска.
- Кнопка **Download & install Deno for me**: приложение скачивает Deno в managed tools и автоматически выставляет `ytDlpJsRuntimes=deno`.

### Изменено

- В pipeline yt-dlp добавлена передача browser cookies и поиск sibling-бинарников через PATH, чтобы yt-dlp видел установленный рядом `deno`.
- README и подсказки UI обновлены с объяснением ограничений Chromium cookies на Windows и рекомендацией использовать Firefox.

## [1.2.0] - 2026-04-01

### Изменено

- **README** переведён на английский язык; добавлены разделы: поддерживаемые URL-источники (YouTube, TikTok, …), таблица Whisper-моделей, пошаговый workflow, рекомендации по использованию очереди.
- TikTok-ссылки поддерживаются «из коробки» через yt-dlp (публичные видео и короткие ссылки `vm.tiktok.com`).

## [1.1.3] - 2026-03-29

### Исправлено

- **macOS (CI):** оставался один литерал `ToolDownloadProgress { … }` в `whisper_bottle_macos.rs` (GHCR token) → снова **E0451**; заменён на `ToolDownloadProgress::new`.

## [1.1.2] - 2026-03-29

### Исправлено

- **Сборка Rust (macOS / кросс-CI):** `whisper_bottle_macos` создавал `ToolDownloadProgress` литералом из другого модуля при приватных полях структуры → **E0451**. Добавлен конструктор `ToolDownloadProgress::new`; убраны лишние предупреждения компилятора (`apply_win_no_window`, `process_kill`, импорты `tool_download` на Linux).
- **GitHub Actions (Release, macOS):** у `Swatinem/rust-cache` для матрицы был один и тот же ключ для двух job на `macos-latest` (aarch64 и x86_64), из‑за чего кэш `target/` смешивал разные triple и `tauri build` мог падать. Для каждой строки матрицы задан свой `rust_cache_key`.

## [1.1.1] - 2026-03-29

### Исправлено

- **GitHub Actions:** пересобран `package-lock.json` с записями optional-пакетов для Linux/macOS/Windows (`@tauri-apps/cli-*`, `@esbuild/*`, `@rollup/*` и др.), чтобы шаг **`npm ci`** проходил на всех раннерах; релиз **v1.1.0** из-за старого lock-файла не собирался.

### Изменено

- В `docs/RELEASE.md` добавлена памятка на случай ошибки *Missing … from lock file* при `npm ci` в CI.

## [1.1.0] - 2026-03-28

### Добавлено

- Вкладки **Queue** / **Settings** вместо выпадающей панели настроек.
- Режим транскрипции **Browser Whisper** (Transformers.js / ONNX в webview) без внешнего whisper-cli.
- Настройка **yt-dlp JS runtimes** (`--js-runtimes`) для сценариев YouTube с EJS (при установленном Deno/Node и т.п.).
- Быстрый выбор ISO-кода языка в настройках: примеры **ru**, **uk**, **en** и подсказка про другие коды ISO 639-1.

### Изменено

- Улучшения UI настроек, подсказок и логирования для браузерного режима; синхронизация зависимостей и CI с upstream.

## [1.0.0] - 2026-03-22

### Первый публичный релиз (дистрибуция)

- Сборки **GitHub Actions** для **Windows** (NSIS + MSI), **macOS** (отдельно Apple Silicon `aarch64` и Intel `x86_64`), **Linux** (.deb + AppImage на Ubuntu 22.04).
- Метаданные пакета для установщиков: издатель, краткое и полное описание, категория.
- Версия приложения унифицирована в `package.json`, `src-tauri/Cargo.toml` и `src-tauri/tauri.conf.json`.

Функциональность соответствует накопленным возможностям до релиза: очередь файлов/URL, ffmpeg / yt-dlp, облачный API и локальный whisper.cpp, загрузка инструментов из настроек (где поддерживается).

[1.3.0]: https://github.com/vglu/v2t/releases/tag/v1.3.0
[1.2.0]: https://github.com/vglu/v2t/releases/tag/v1.2.0
[1.1.3]: https://github.com/vglu/v2t/releases/tag/v1.1.3
[1.1.2]: https://github.com/vglu/v2t/releases/tag/v1.1.2
[1.1.1]: https://github.com/vglu/v2t/releases/tag/v1.1.1
[1.1.0]: https://github.com/vglu/v2t/releases/tag/v1.1.0
[1.0.0]: https://github.com/vglu/v2t/releases/tag/v1.0.0
[3.0.4]: https://github.com/vglu/v2t/releases/tag/v3.0.4
[3.0.0]: https://github.com/vglu/v2t/releases/tag/v3.0.0
[2.0.26]: https://github.com/vglu/v2t/releases/tag/v2.0.26
[2.0.25]: https://github.com/vglu/v2t/releases/tag/v2.0.25
[2.0.24]: https://github.com/vglu/v2t/releases/tag/v2.0.24
[2.0.23]: https://github.com/vglu/v2t/releases/tag/v2.0.23
[2.0.22]: https://github.com/vglu/v2t/releases/tag/v2.0.22
[2.0.21]: https://github.com/vglu/v2t/releases/tag/v2.0.21
[2.0.20]: https://github.com/vglu/v2t/releases/tag/v2.0.20
[2.0.19]: https://github.com/vglu/v2t/releases/tag/v2.0.19
[2.0.18]: https://github.com/vglu/v2t/releases/tag/v2.0.18
[2.0.17]: https://github.com/vglu/v2t/releases/tag/v2.0.17
[2.0.16]: https://github.com/vglu/v2t/releases/tag/v2.0.16
[2.0.15]: https://github.com/vglu/v2t/releases/tag/v2.0.15
[2.0.14]: https://github.com/vglu/v2t/releases/tag/v2.0.14
[2.0.13]: https://github.com/vglu/v2t/releases/tag/v2.0.13
[2.0.12]: https://github.com/vglu/v2t/releases/tag/v2.0.12
[2.0.11]: https://github.com/vglu/v2t/releases/tag/v2.0.11
[2.0.10]: https://github.com/vglu/v2t/releases/tag/v2.0.10
[2.0.9]: https://github.com/vglu/v2t/releases/tag/v2.0.9
[2.0.8]: https://github.com/vglu/v2t/releases/tag/v2.0.8
[2.0.7]: https://github.com/vglu/v2t/releases/tag/v2.0.7
