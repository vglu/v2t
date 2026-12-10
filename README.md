# v2t — Video to Text

A desktop app (**Tauri 2**) that turns **video, audio and links** into text. It can also write a short **summary of a call**: what was decided, who does what, what is still open.

**Latest published release: [v2.0.26](https://github.com/vglu/v2t/releases/tag/v2.0.26)** (2026-11-26). Version **3.0 is not published yet**: this page describes the 3.0 code. What was and was not checked is stated honestly below.

[Demo video](https://youtu.be/cInVpU3ErlQ) · [Changelog](CHANGELOG.md) · [Releases](https://github.com/vglu/v2t/releases)

<!-- Screenshots: not inserted. The pictures of the screens are kept outside git (.scratch/screens).
     Add the chosen ones here before the release, with no personal data in them. -->

---

## What it does

Two things, both start from the same place: paste a link or drop a file.

| You are | You want | What you do |
|---|---|---|
| A blogger or an author, not a technical person | The words of your own or someone else's video, to edit them instead of retyping | Paste the link or drop the file. Under **What you need** keep **Get text**. Press the button. When it is done, press **Copy text**, or take the `.txt` file from the results folder. |
| A programmer or a team member after a call | The decisions, the tasks and the open questions from a recording | Under **What you need** choose **Summary**, add the recording, start. Copy the summary or the tasks, or open the PDF. |

Both go through one queue and one list of records. Details are in the in-app **Help** (the question mark in the header).

What you get in the results folder:

- `.txt`: the text. Always saved.
- `.vtt` / `.srt`: subtitles, only if you switch that on (`.srt` also appears when the app took the video's own subtitles).
- `.brief.md`, `.brief.pdf`, `.brief.json`: the summary, only when you ask for one.
- Video, sound and details about the video: only if you switch that on.

A file of another recording is never overwritten: a number is added to the name (`meeting (2).txt`).

---

## What to download

> **Status of the 3.0 files.** The build and release scripts exist and their parts are tested one by one, but **no installer of this version has been built or started on a clean computer yet**, and the release workflow has **not been run on GitHub**. Until that is done, the table says "not built" and nothing in it is promised.

| You have | Take | Contents | Status |
|---|---|---|---|
| Windows 10 or 11, the usual choice | **Standard** installer (`v2t-<version>-standard-x64-setup.exe`) | The program, with yt-dlp, ffmpeg and Deno inside (about 234 MB of components). Links and files work without further downloads. **Local speech recognition is not inside** (see below). | Not built, not run on a clean computer |
| Windows, a small download | **Lite** installer (`v2t-<version>-lite-x64-setup.exe`) | The program only (the target is 10–20 MB; the real size is **not measured**). The rest is downloaded in Settings → Components, when it is first needed. | Not built |
| Windows, no installation | **Portable** ZIP (`v2t-<version>-portable-x64.zip`) | Same contents as Standard. Unpack to any folder and run `v2t.exe`. No self-update. Settings and data still live in `%APPDATA%\com.v2t.app`, shared with an installed copy. | Not built |
| Mac with Apple Silicon or Intel | **macOS Lite** (`.dmg`) | The program only. | Not built, **macOS has never been checked** (no compile check, no run) |
| Mac, with components inside | macOS Standard | | **Does not exist yet**: the components list holds Windows programs only |
| Windows MSI, Linux `.deb` / AppImage | as in earlier releases | | Kept for now, may be dropped; not checked for 3.0 |

Every file of a release is listed in `SHA256SUMS` (check with `sha256sum -c SHA256SUMS`, on Windows `Get-FileHash <file>`). The source of that version and the license texts are beside it. Install is for the current user and needs no administrator rights (this is set in the installer settings; it was not tried on a clean computer).

### Speech recognition on this computer: what is missing

New installations start with recognition **on this computer** (model `large-v3-turbo`, about 1.5 GB, downloaded on first use). For that the app needs the **whisper** program (`whisper-cli`). **It is not inside any installer of this version and is not in the list of components yet**: the builds exist (they ran once on GitHub, not on a real computer or a video card), but they are not published at an address the app can download from. Until then:

- point the app to your own `whisper-cli` in Settings, **or**
- choose an online recognition service in Settings (it needs your key, and the sound then goes to that service, see Privacy).

This means that a first text on a clean computer **does not yet work out of the box**. This is a known gap, not a hidden one.

### What Windows will show: the files are not signed

v2t has no code-signing certificate. The publisher is a private person and the project is open source with no budget for a paid certificate, so 3.0 comes out unsigned. Expect this:

- **Windows SmartScreen** may say "Windows protected your PC". Click **More info**, then **Run anyway**, but only if the file came from the Releases page of this repository and its sum matches `SHA256SUMS`.
- **Smart App Control** (Windows 11) may block an unsigned program completely, with no "Run anyway" button. Then v2t cannot be installed while Smart App Control is on. Turning it off is a decision about your whole computer; v2t does not ask you to make it.
- **macOS** may say the app "cannot be opened because the developer cannot be verified". Open it with right click, **Open**, or allow it in System Settings, Privacy & Security. Not checked on a real Mac.

What SmartScreen and Smart App Control really show on a clean machine has **not been checked yet**; the text above is the expected behaviour for unsigned programs.

### If WebView2 is missing

The app window needs Microsoft WebView2, which Windows 11 and an updated Windows 10 already have. The installers download it if it is missing (the first install then needs the internet). The Portable ZIP cannot: if the window does not open, v2t shows a message with the download link. Both paths were written and tested in parts, not tried on a computer without WebView2.

---

## Privacy: what goes where

v2t works on your computer. Nothing is sent without your key and your permission.

- **Settings and the list of records** stay on your computer.
- **Keys** (the recognition service, the summary service, Gemini, Hugging Face, the REST token) are kept in the operating-system credential store (Windows Credential Manager, macOS Keychain), not in `settings.json`. The Gemini key is also kept out of error texts. 
- **A link:** the app contacts the site the video is on, to download it.
- **Speech recognition:** on this computer the sound is not sent anywhere. With an online service, the sound goes to that service.
- **A summary:** the service you chose gets the text of the recording, screenshots from the video and the file name. The sound is not sent to the summary service. A service on this computer (for example Ollama) keeps everything here. Nothing is chosen for you.
- **Pictures and PDF** (if you switch that on): the images and pages go to Google Gemini.
- **Before the first send** to an outside service the app opens a window that says what goes, to whom and why, and asks. You can take the permission back in Settings, under **Where your text goes**. What the service does with the data is set by its terms; v2t does not control that.
- **Components and models** are downloaded from the internet, each from a pinned address with a checked size and SHA-256. Nothing is downloaded until you press a button (or start a job that needs it).
- **YouTube sign-in** is off. If you switch it on, the app takes only the sign-in data (cookies) of the browser you choose, for downloading, not passwords.
- **REST API** is off by default and listens on `127.0.0.1` only.
- Uninstalling with the checkbox "Delete app data" removes the settings, downloaded components and speech models. Without it they stay.

v2t has no account and no server of its own: it contacts only the sites, services and download addresses named above.

---

## What changed since 2.x, in short

3.0 is a new interface written from scratch. Full list: [CHANGELOG.md](CHANGELOG.md).

- Two scenarios on the first screen: **Get text** and **Summary**. The setup wizard and the profiles Simple / Quality / Power are gone: you start with no wizard, and everything the wizard did is in **Settings** and **Components**.
- Local recognition is the default for new installations; a cloud service is a choice in Settings.
- A **Components** screen: versions, update, go back to the previous version, check sums.
- Summaries through Gemini or **any OpenAI-compatible address, a local one included**; long recordings are summarised in parts, nothing is cut off. A summary can be made from any ready `.txt`, `.srt` or `.vtt`, without the video.
- Eight interface languages. English, Russian and Ukrainian are the reference; German, Spanish, French, Polish and Portuguese are **machine-translated and not yet checked by native speakers**.
- Light, dark and system themes, two looks (Paper, Studio).

Not done in 3.0, so do not look for it: **updating the program with one button** (new versions are installed by hand from Releases; components do update inside the app), a CUDA "install" button for NVIDIA cards, and code signing.

---

## What was checked and what was not

Checked by automated tests and tools in the repository (unit tests, browser tests of the interface, accessibility and layout checks of the screens in 360–1600 px, contrast of text in four looks). The speech program (`whisper-cli`, bare, not through the app) was run on real recordings in Russian, Ukrainian and English with the `small` model, and `large-v3-turbo` on one of them; it produced text, with the problems listed in the changelog under "Known problems". No reference text exists, so accuracy was **not measured**.

**Not checked** (do not read the app as verified for these):

- Installers, Portable ZIP and the release workflow: not built or run (see the table above).
- A clean Windows computer: install without administrator rights, first run without a network, upgrade from 2.x (NSIS and MSI), uninstall.
- macOS: any build or run.
- The speech program with a real video card (CUDA, Vulkan) and the automatic fall-back to the processor.
- Screen readers (NVDA, VoiceOver). Keyboard use and contrast were checked by tools.
- Summaries by a local model; summaries of a very long recording.
- Whether people who are not technical can use it without help (planned, not done; the two persona walk-throughs were made by agents, not by people).
- The translations into German, Spanish, French, Polish and Portuguese by native speakers.

---

## Common cases

| You want | Do this |
|----------|---------|
| A TikTok or YouTube link as text | Paste the link, keep **Get text**, press the button. If the video has its own subtitles, the app may take them instead of transcribing; the result then says so (such text may have mistakes and no punctuation). |
| A call summary | Choose **Summary**, add the recording, start. The first time you choose a summary service and allow the send. Check the summary against the text: it can miss or invent things. |
| A summary from a text you already have | Open the finished record or use **From ready text or subtitles…**, then **Make summary**. No recording is needed. |
| Subtitles with timing | **Settings → Show advanced settings → Results → Save text with timestamps**. A `.vtt` file appears beside the `.txt`. |
| Who spoke when, English | Switch on the speaker labels (needs timestamps and the language set to English): the cues say Person 1, Person 2. Real names are not found. |
| Who spoke when, another language | **Separate speakers** (pyannote): see the Hugging Face section below. Needs a one-time setup. |
| A whole playlist or a Castbox show | Paste the link. One text per video or episode. |
| A folder of recordings | Drop the folder or use **Folder…**. Only video and audio are taken from a folder; the screen says what was left out. |
| Text from pictures, scans or PDF | Switch on **Pictures and documents** in Settings and give a Google key. The pictures go to Gemini. |
| Another program on this PC should send jobs | Settings → Show advanced settings → **For developers** → REST API. Reference: [docs/API.md](docs/API.md). |

The language of a record already in the list does not follow the language chosen later. Change it on the record before you start it.

---

## Settings in short

Settings save each field as you change it. The simple level shows the main choices; **Show advanced settings** opens the rest.

| Group | What is there |
|---|---|
| Results | Results folder (default `Documents\v2t`), file names, timestamps, saving video and sound |
| Speech recognition | On this computer, an online service, or inside the app (short clips only; kept in 3.0, see Limitations) |
| Summaries | Who writes the summaries: this computer, Gemini or your own address |
| Links and YouTube | YouTube sign-in, pauses between downloads |
| Speakers | Person 1 / Person 2 labels, pyannote |
| Pictures and documents | Gemini text from images and PDF |
| For developers | REST API, allowed folders, notification addresses, log |
| Look and language | Theme, look, language |
| Components | yt-dlp, Deno, ffmpeg, whisper and models: versions, update, go back, own path |

---

## Hugging Face setup for pyannote speaker labels

[Hugging Face](https://huggingface.co/) hosts machine-learning models. v2t uses its token only for the optional **pyannote** step that marks who spoke when, after transcription. You do not need a token for ordinary transcription or for downloading speech models. English speaker labels (tinydiarize) are a separate option that needs no token.

1. Create an account at [Hugging Face Sign Up](https://huggingface.co/join) and sign in.
2. Open **both** model pages: [pyannote/segmentation-3.0](https://huggingface.co/pyannote/segmentation-3.0) and [pyannote/speaker-diarization-3.1](https://huggingface.co/pyannote/speaker-diarization-3.1). On each page, review and accept the conditions and request access as prompted. These are separate restricted models; access to one does not grant access to the other. The pages say you need to agree to share your Hugging Face information with the model authors.
3. Open [Access Tokens](https://huggingface.co/settings/tokens), choose **New token**, give it a name, and choose the **read** role. Create and copy the token. See [Hugging Face token documentation](https://huggingface.co/docs/hub/security-tokens).
4. Set up Python and pyannote using [the diarize setup instructions](tools/diarize/README.md#setup-windows--cuda). The example is for Windows with CUDA: replace the example project path with the folder where you have v2t.
5. In v2t open **Settings → Show advanced settings**. Under **Results** switch on **Save text with timestamps**. Under **Speakers** switch on **Separate speakers**, paste the token and enter the path to the Python of your virtual environment (on Windows its `.venv\Scripts\python.exe`). If the script is not found automatically, enter the path to `tools/diarize/run_diarize.py`.

Treat the token like a password: never commit it or share it. If it leaks, delete or refresh it under **Manage** on the Access Tokens page, then put the replacement in v2t. v2t stores it in the operating system's credential store.

**Connection and privacy:** pyannote uses the token to load the models from Hugging Face. v2t passes a local WAV file path to the Python script, which runs the pipeline on that file; v2t does not send the audio or the transcript anywhere for it. This does not establish what every installed Python dependency may send.

**Problems?**

- **Access denied or model cannot load:** sign in to the same account the token was made on, check access to **both** model pages, check that the token can read, and save the token again in v2t.
- **The switch is unavailable:** switch on timestamps and fill in the token and the Python path first.
- **Transcript has no Person tags:** the settings let you choose whether a failed separation keeps the transcript without tags or fails the job. With the first choice the warning is in the queue log.

---

## YouTube and TikTok sign-in (cookies)

Some videos need a signed-in session (age limit, "confirm you are not a bot"). In 3.0 this is **off** until you choose it. The old "Auto" choice no longer exists: a settings file that still had it starts as "not chosen", and v2t tells you so once.

1. Sign in on youtube.com in **Firefox** (a separate account is optional; the settings explain how to make one).
2. In **Settings → Links and YouTube** switch on **Use the sign-in from my browser** and choose Firefox.
3. Press **Check**.

Why Firefox: on Windows, Chrome, Edge and Brave often keep their cookies in a form other programs cannot read, or lock the file while the browser is open. Firefox is more reliable. If the browser cookies fail, v2t retries the download once without them, and public videos usually succeed. A video that needs a sign-in then fails with a clear message.

If no link downloads, update yt-dlp in **Settings → Components**.

Why a link failed is written on the record: `[botCheck]` means YouTube asks to confirm you are a person (switch on the sign-in and retry); `[rateLimited]` means too many requests (wait about an hour and do not start many links in a row).

---

## Recognition modes

- **On this computer** (whisper.cpp). The default for new installs. No key, no cost, the recording does not leave the computer. Needs the whisper program and a model (see "What to download"). Models are downloaded on request with a checked sum; larger ones are more exact and slower. `large-v3-turbo` (about 1.5 GB) is the default; it was chosen from the catalog as the default; on one recording it took about three times longer than `small` and was surer of the language, and accuracy was **not measured against a reference text**.
  - Graphics card acceleration (Windows): Auto, CUDA (NVIDIA), Vulkan (NVIDIA, AMD, Intel) or processor only. If an accelerated run fails, the app repeats once on the processor and says so. This path was **not tried on a real video card**.
  - **Ukrainian with automatic language detection can be taken for Russian** on some recordings. Choose the language of the recording instead of Auto; the Components screen warns about this.
- **An online service** (an OpenAI-compatible `…/audio/transcriptions` address, for example `https://api.openai.com/v1`, model `whisper-1`). The key is kept in the credential store. Large files are split when the service has a size limit.
- **Inside the app** (in the program window, short clips only). Not for large models: the window may crash on them. This mode is **still in 3.0** and is planned to go once local recognition ships inside the installers; saved settings will then move to "on this computer".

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
- A transcribed text has mistakes, especially in names, numbers and with noise. Speaker names are not found; only "Person 1", "Person 2" can be marked, and that needs setup.
- A summary is written by a neural network and can miss or invent things; check it.
- Very long cues: with some models, a subtitle can span a long stretch of silence (a known problem, see the changelog).
- Windows is the main checked platform. macOS builds are produced from the same code but were never checked.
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

Place `ffmpeg` / `yt-dlp` under `src-tauri/target/debug/` for link tests in dev, or install them in **Settings → Components**.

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

[MIT](LICENSE). Licenses of the bundled programs: the `licenses/` folder (some texts there are still placeholders, to be filled from upstream before a release).
