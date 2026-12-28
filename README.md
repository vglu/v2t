# v2t — Video to Text

**v2t turns video, audio and links into text on your own computer**, using [Whisper](https://github.com/ggml-org/whisper.cpp). It is a desktop app for **Windows and macOS**, **free and open source** ([MIT](LICENSE)). Scripts and AI agents can drive it through a **local REST API** ([reference](docs/API.en.md)).

- Recognition on this computer needs no account and no API key, and the sound is not sent anywhere. Online services (Groq, OpenAI, a compatible address) are an option, not a requirement.
- Sources: video and audio files, folders, and links (YouTube, TikTok and other sites that yt-dlp supports, playlists included).
- Results: a `.txt` file; `.vtt` / `.srt` subtitles if you switch them on; optionally a summary of a call (decisions, tasks, open questions).

**Download: [v3.0.2](https://github.com/vglu/v2t/releases/tag/v3.0.2)**. It is a **pre-release** (a test version): the files are **not signed**, they were **not started on a clean computer**, and **macOS was never checked**. Use this link: GitHub's "latest release" link skips pre-releases and gives the old 2.0.25.

[Demo video](https://youtu.be/cInVpU3ErlQ) · [Changelog](CHANGELOG.md) · [All releases](https://github.com/vglu/v2t/releases) · [REST API](docs/API.en.md) · [llms.txt](llms.txt)

---

## Install

Take one file from the [v3.0.2 release page](https://github.com/vglu/v2t/releases/tag/v3.0.2):

| You have | File | Inside |
|---|---|---|
| Windows 10 or 11, the usual choice | `v2t-3.0.2-standard-x64-setup.exe` | The program with yt-dlp, ffmpeg, Deno and the speech program `whisper-cli`. Only the speech data is downloaded later. |
| Windows, a small download | `v2t-3.0.2-lite-x64-setup.exe` | The program only. What it needs is downloaded on first use. |
| Windows, no installation | `v2t-3.0.2-portable-x64.zip` | Same contents as Standard. Unpack and run `v2t.exe`. |
| Mac, Apple Silicon (M1 and later) | `v2t-3.0.2-lite-macos-arm64.dmg` | The program only. **Never run on a Mac.** |
| Mac, Intel | `v2t-3.0.2-lite-macos-x64.dmg` | The program only. **Never run on a Mac.** |

No speech model is inside any of these files. There is no macOS Standard build yet. The release also has an MSI, `.deb` and `.AppImage`, kept from earlier versions: **experimental and not checked**.

The Windows installers install for the current user; they are set to need no administrator rights (not tried on a clean computer).

**Silent install (Windows).** The setup files are NSIS installers, and NSIS installers accept `/S`:

```powershell
.\v2t-3.0.2-standard-x64-setup.exe /S
```

**We have not tested the silent install.**

**Check the download.** `SHA256SUMS` on the release page lists every file (`sha256sum -c SHA256SUMS`; on Windows `Get-FileHash <file>`).

### What Windows and macOS will show: the files are not signed

v2t has no code-signing certificate. The publisher is a private person and the project has no budget for a paid certificate. Expect this (it was **not observed** on a clean machine):

- **Windows SmartScreen** may say "Windows protected your PC". Click **More info**, then **Run anyway**, but only if the file came from the Releases page of this repository and its sum matches `SHA256SUMS`.
- **Smart App Control** (Windows 11) may block an unsigned program completely, with no "Run anyway" button. Then v2t cannot be installed while Smart App Control is on. Turning it off is a decision about your whole computer; v2t does not ask you to make it.
- **macOS** may say the app "cannot be opened because the developer cannot be verified". Open it with right click, **Open**, or allow it in System Settings, Privacy & Security.

### If WebView2 is missing

The app window needs Microsoft WebView2, which Windows 11 and an updated Windows 10 already have. The installers download it if it is missing (the first install then needs the internet). The Portable ZIP cannot: if the window does not open, v2t shows a message with the download link. Not tried on a computer without WebView2.

---

## First use

1. Open v2t.
2. Paste a link or drop a file.
3. Under **What you need** keep **Get text** and press the button.

Nothing has to be set up first. If something is missing, the screen says how many MB will be downloaded and what, downloads it once (you can cancel), and then starts the work by itself. A path you set yourself is left alone.

Roughly what the first run downloads with the default model (`large-v3-turbo-q8_0`):

| File you installed | First run |
|---|---|
| Standard or Portable | The speech model, about 830 MB, and a small pack that finds speech |
| Lite or macOS | The same, plus ffmpeg (about 170 MB) and `whisper-cli` (a few MB); for links also yt-dlp and Deno (about 65 MB) |

The button shows the exact number. When the text is ready, press **Copy text**, or take the `.txt` file from the results folder (`Documents\v2t` by default on a new installation).

Choose the language of the recording if you know it: with automatic detection, **Ukrainian can be taken for Russian** on some recordings.

---

## Use from a script or an AI agent

v2t has an HTTP API on `127.0.0.1` only. It works while the app is running, and it is off by default.

1. In v2t open **Settings → Show advanced settings → For developers → REST API** and switch on **Enable REST API server**.
2. Copy the **Access token**. Treat it as a password: a program that has it can read any media or document file you can read, and write results wherever you can write.
3. Send a job, poll it, read the text. PowerShell:

```powershell
$base = "http://127.0.0.1:8788"
$h = @{ Authorization = "Bearer $env:V2T_TOKEN" }   # put the token in V2T_TOKEN
$body = @{
  source  = "C:\media\talk.mp4"                     # a file path or an http(s) link
  options = @{ outputDir = "C:\media\out" }
} | ConvertTo-Json

$job = Invoke-RestMethod "$base/v1/jobs" -Method Post -Headers $h `
  -ContentType "application/json; charset=utf-8" `
  -Body ([Text.Encoding]::UTF8.GetBytes($body))

do {
  Start-Sleep -Seconds 3
  $state = Invoke-RestMethod "$base/v1/jobs/$($job.jobId)" -Headers $h
} while ($state.status -in "queued", "running")

if ($state.status -eq "done") {
  Invoke-RestMethod "$base/v1/jobs/$($job.jobId)/transcript" -Headers $h
} else {
  $state.error
}
```

The first job downloads what it lacks (this can exceed 1 GB); during that time its `progress.phase` is `download`. Curl examples, all endpoints, batches, events and webhooks: **[docs/API.en.md](docs/API.en.md)** ([Russian](docs/API.md)). A running app also serves Swagger UI at `http://127.0.0.1:8788/v1/docs`.

---

## Screenshots

![Start screen: left feed of records, Get text / Summary, drop a link or a file](docs/screenshots/start.png)

| Finished text | Call summary |
|---|---|
| ![Finished record, Text tab: Copy text, Open text file, the transcript](docs/screenshots/record-text-light.png) | ![Call summary: in short, tasks, decisions, open questions](docs/screenshots/summary-light.png) |
| ![The same record in the dark theme](docs/screenshots/record-text-dark.png) | ![The same summary in the dark theme](docs/screenshots/summary-dark.png) |

<sub>Captures of the real 3.0 interface (themes Paper, light; Studio, dark). Demo content.</sub>

---

## What it does

Two things, both start from the same place: paste a link or drop a file.

| You are | You want | What you do |
|---|---|---|
| A blogger or an author, not a technical person | The words of your own or someone else's video, to edit them instead of retyping | Keep **Get text**, press the button, then **Copy text**. |
| A programmer or a team member after a call | The decisions, the tasks and the open questions from a recording | Choose **Summary**, add the recording, start. Copy the summary or the tasks, or open the PDF. |

Both go through one queue and one list of records. Details are in the in-app **Help** (the question mark in the header).

What you get in the results folder:

- `.txt`: the text. Always saved.
- `.vtt` / `.srt`: subtitles, only if you switch that on (`.srt` also appears when the app took the video's own subtitles).
- `.brief.md`, `.brief.pdf`, `.brief.json`: the summary, only when you ask for one.
- Video, sound and details about the video: only if you switch that on.

A file of another recording is never overwritten: a number is added to the name (`meeting (2).txt`).

A summary needs a service that writes it: Gemini, or any OpenAI-compatible address, a local one (for example Ollama) included. Nothing is chosen for you.

---

## Privacy: what goes where

v2t works on your computer.

- **Settings and the list of records** stay on your computer.
- **Keys** (the recognition service, the summary service, Gemini, the REST token) are kept in the operating-system credential store (Windows Credential Manager, macOS Keychain), not in `settings.json`.
- **A link:** the app contacts the site the video is on, to download it.
- **Speech recognition:** on this computer the sound is not sent anywhere. With an online service, the sound goes to that service.
- **A summary:** the service you chose gets the text of the recording, screenshots from the video and the file name. The sound is not sent to it. A service on this computer keeps everything here.
- **Pictures and PDF** (if you switch that on): the images and pages go to Google Gemini.
- **Before the first send from the app window** to an outside service, a window says what goes, to whom and why, and asks. You can take the permission back in Settings, under **Where your text goes**. **REST API jobs do not show this window:** they follow your saved settings and send accordingly.
- **Components and models** are downloaded from the internet, each from a pinned address with a checked size and SHA-256. Nothing is downloaded until you press a button or start a job that needs it.
- **YouTube sign-in** is off. If you switch it on, the app takes only the sign-in data (cookies) of the browser you choose, for downloading, not passwords.
- **REST API** is off by default and listens on `127.0.0.1` only.
- Uninstalling with the checkbox "Delete app data" removes the settings, downloaded components and speech models. Without it they stay.

v2t has no account and no server of its own: it contacts only the sites, services and download addresses named above.

---

## What changed since 2.x, in short

3.0 is a new interface written from scratch. Full list: [CHANGELOG.md](CHANGELOG.md).

- Two scenarios on the first screen: **Get text** and **Summary**. The setup wizard and the profiles Simple / Quality / Power are gone; everything the wizard did is in **Settings** and **Components**.
- Local recognition is the default for new installations; a cloud service is a choice in Settings. **Groq** replaces OpenAI `whisper-1`, which is turned off on 26 February 2027.
- A **record screen**: the text beside a player, edit a phrase by hand, find and replace with a preview, versions of the text and a before / after compare, speaker names (merge, split, keys 1-9), key frames of the video beside the text, the size of a record on disk and deleting it. A text file you corrected by hand is never overwritten.
- **Separate speakers** works on a record on this computer; it can also split one speaker into two by the voice of each phrase (the guard values are **not tuned on live recordings**). The old methods (tinydiarize, pyannote) are gone from the window.
- A **Components** screen: what is required stands on top, the rest is under "Extra (optional)"; versions, update, go back to the previous version, check sums.
- Summaries through Gemini or any OpenAI-compatible address; long recordings are summarised in parts. A summary can be made from any ready `.txt`, `.srt` or `.vtt`, without the video.
- Eight interface languages. English, Russian and Ukrainian are the reference; German, Spanish, French, Polish and Portuguese are **machine-translated and not yet checked by native speakers**.
- Light, dark and system themes, two looks (Paper, Studio).

Not done in 3.0, so do not look for it: updating the program with one button (new versions are installed by hand from Releases; components do update inside the app), a CUDA "install" button for NVIDIA cards, and code signing.

---

## What was checked and what was not

Checked by automated tests and tools in the repository (unit tests, browser tests of the interface, accessibility and layout checks of the screens, contrast of text). The layout checks of the Settings, Components and record list screens still reported failures at 3.0.1 (a low window, a narrow window, heading levels). The speech program (`whisper-cli`, run by itself, not through the app) was tried on real recordings in Russian, Ukrainian and English; it produced text, with the problems listed in the changelog. No reference text exists, so accuracy was **not measured**. The release files are built by GitHub Actions; a successful build is not a test of the installed program.

**Not checked** (do not read the app as verified for these):

- A clean Windows computer: install without administrator rights, silent install, first run, upgrade from 2.x, uninstall.
- macOS: the `.dmg` files are built but were never run.
- The speech program with a real video card (CUDA, Vulkan) and the automatic fall-back to the processor.
- The finished window on real recordings: the record screen (player, editing, versions, speakers, key frames) was covered by tests and screenshots, not by a full live pass. Splitting one speaker into two was not tried on a real recording; a real Groq request was not made.
- Screen readers (NVDA, VoiceOver).
- Summaries by a local model; summaries of a very long recording.
- Whether people who are not technical can use it without help.
- The translations into German, Spanish, French, Polish and Portuguese by native speakers.

---

## Common cases

| You want | Do this |
|----------|---------|
| A TikTok or YouTube link as text | Paste the link, keep **Get text**, press the button. If the video has its own subtitles, the app may take them instead of transcribing; the result then says so (such text may have mistakes and no punctuation). |
| A call summary | Choose **Summary**, add the recording, start. The first time you choose a summary service and allow the send. Check the summary against the text: it can miss or invent things. |
| A summary from a text you already have | Open the finished record or use **From ready text or subtitles…**, then **Make summary**. No recording is needed. |
| Subtitles with timing | **Settings → Show advanced settings → Results → Save text with timestamps**. A `.vtt` file appears beside the `.txt`. |
| Who spoke when | Open a finished record that keeps its audio and press **Separate speakers**. It works in any language, on this computer, after a one-time download; you can rename, merge and split the voices. Real names are not found. |
| Replace a word everywhere | In the record, find and replace: see the preview, then apply; one Undo returns it. |
| A picture from the video next to the text | In the record, the key frames button (needs the video file and ffmpeg). |
| A whole playlist or a Castbox show | Paste the link. One text per video or episode. |
| A folder of recordings | Drop the folder or use **Folder…**. Only video and audio are taken from a folder; the screen says what was left out. |
| Text from pictures, scans or PDF | Switch on **Pictures and documents** in Settings and give a Google key. The pictures go to Gemini. |
| Another program on this PC should send jobs | See [Use from a script or an AI agent](#use-from-a-script-or-an-ai-agent). |

The language of a record already in the list does not follow the language chosen later. Change it on the record before you start it.

---

## Settings in short

Settings save each field as you change it. The simple level shows the main choices; **Show advanced settings** opens the rest.

| Group | What is there |
|---|---|
| Results | Results folder (default `Documents\v2t`), file names, timestamps, saving video and sound |
| Speech recognition | On this computer, an online service, or inside the app (short clips only) |
| Summaries | Who writes the summaries: this computer, Gemini or your own address |
| Links and YouTube | YouTube sign-in, pauses between downloads |
| Pictures and documents | Gemini text from images and PDF |
| For developers | REST API, notification addresses, log |
| Look and language | Theme, look, language |

**Components** is its own screen: yt-dlp, Deno, ffmpeg, whisper and models.

---

## YouTube and TikTok sign-in (cookies)

Some videos need a signed-in session (age limit, "confirm you are not a bot"). In 3.0 this is **off** until you choose it. The old "Auto" choice no longer exists: a settings file that still had it starts as "not chosen", and v2t tells you so once.

1. Sign in on youtube.com in **Firefox** (a separate account is optional; the settings explain how to make one).
2. In **Settings → Links and YouTube** switch on **Use the sign-in from my browser** and choose Firefox.
3. Press **Check**.

Why Firefox: on Windows, Chrome, Edge and Brave often keep their cookies in a form other programs cannot read, or lock the file while the browser is open. If the browser cookies fail, v2t retries the download once without them, and public videos usually succeed. A video that needs a sign-in then fails with a clear message.

If no link downloads, update yt-dlp on the **Components** screen.

Why a link failed is written on the record: `[botCheck]` means YouTube asks to confirm you are a person (switch on the sign-in and retry); `[rateLimited]` means too many requests (wait about an hour and do not start many links in a row).

---

## Recognition modes

- **On this computer** (whisper.cpp). The default for new installations. No key, no cost, the recording does not leave the computer. Needs the speech program and a model (see [First use](#first-use)). Models are downloaded on request with a checked sum; larger ones are more exact and slower. `large-v3-turbo-q8_0` (the compressed turbo) is the default and the "recommended" mark; the full `large-v3-turbo` (about 1.5 GB) can still be chosen. Accuracy of the models was **not measured against a reference text**.
  - Graphics card acceleration (Windows): Auto, CUDA (NVIDIA), Vulkan (NVIDIA, AMD, Intel) or processor only. If an accelerated run fails, the app repeats once on the processor and says so. **Not tried on a real video card**.
- **An online service** (an OpenAI-compatible `…/audio/transcriptions` address). In Settings you pick **Groq** (the default for new settings; model `whisper-large-v3-turbo`), **OpenAI** or another address. Each service has its own key, kept in the credential store; choosing another service removes the saved key. Large files are split when the service has a size limit. OpenAI turns off `whisper-1` on 26 February 2027 and its replacement gives no phrase times, so the app shows a notice with a **Switch to Groq** button; saved settings are never changed on their own.
- **Inside the app** (in the program window, short clips only). Not for large models: the window may crash on them. It is planned to be removed before the release without the pre-release label. Not available over REST.

---

## Supported links

One link per line. Downloading uses **[yt-dlp](https://github.com/yt-dlp/yt-dlp)** (more than a thousand sites):

- YouTube: videos, Shorts, playlists
- TikTok: public videos and short links (photo posts cannot be downloaded)
- Twitter/X, Instagram, Facebook, Vimeo, Twitch recordings, and others
- Direct links to media files
- Castbox channel: one record per episode

A playlist gives one text per video. A private or removed video cannot be downloaded.

---

## Limitations

- The app does not record calls or the screen: it takes ready files and links. It works only while it is open.
- A transcribed text has mistakes, especially in names, numbers and with noise. Speaker names are not found; **Separate speakers** only marks the voices "Speaker 1", "Speaker 2", and you name them yourself.
- A summary is written by a neural network and can miss or invent things; check it.
- With some models, a subtitle can span a long stretch of silence (a known problem, see the changelog).
- Windows is the main platform. macOS builds are produced from the same code but were never run.
- Graphics card choice exists on Windows only.

---

## Development

### Prerequisites

- [Node.js](https://nodejs.org/) LTS (20.19 or newer for Vite 7)
- [Rust](https://rustup.rs/) stable
- Windows: [MSVC Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)

```bash
npm install
npm run tauri dev
```

Place `ffmpeg` / `yt-dlp` under `src-tauri/target/debug/` for link tests in dev, or download them on the **Components** screen.

```bash
npm run tauri build
```

| Output | Path |
|--------|------|
| EXE | `src-tauri/target/release/v2t.exe` |
| NSIS / MSI | `src-tauri/target/release/bundle/nsis/` · `bundle/msi/` |
| macOS DMG | `src-tauri/target/release/bundle/dmg/` |

Installer variants: [Standard](docs/installer-standard.md), [Lite](docs/installer-lite.md), [Portable ZIP](docs/portable.md). Sources and licenses beside a release: [docs/release-sources.md](docs/release-sources.md). Design decisions: [docs/adr](docs/adr).

### Tests

```bash
npm run test:run
cd src-tauri && cargo test
npm run e2e
npm run check:i18n
```

---

## Releases and CI

| Workflow | Trigger | Role |
|----------|---------|------|
| **CI** | push / PR to `main` | Build, Vitest, cargo test |
| **Release** | tag `v*` | Builds every variant and makes a **draft** release; the owner checks and publishes by hand |
| **Whisper build** | by hand | Builds `whisper-cli` for Windows and macOS |

Steps, checks, sums and rollback: [docs/RELEASE.md](docs/RELEASE.md).

## License

[MIT](LICENSE). The bundled programs have their own licenses: see the `licenses/` folder (some texts there are still placeholders).
