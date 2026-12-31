**v2t @VERSION@** — video, audio and links to text.

> The Windows **Standard** installer of 3.0.2 was installed and tried on one clean computer; this version's installer was not. **macOS was never checked**, and several things below are not verified. Please report what you find.

### New in 3.0.3

- **Much less speech is lost in recognition on this computer.** A launch setting of the speech program made it silently skip stretches of a recording and repeat one phrase for minutes. It is removed. In 34 damaged spots the share of words found rose from 44% to 90% (compared with another recogniser, not by ear). Old transcripts do not change: run the important ones again.
- **Speech is no longer doubled** where two parts of a long recording meet (with subtitle export on).
- **REST jobs are seen in the window,** and there is `GET /v1/jobs`.
- **A warning** when a file holds less sound than its header says (usually an incomplete download).
- The progress percentage of recognition on this computer is now real.

### What to download

| You have | File | What is inside |
|----------|------|----------------|
| Windows 10/11, the usual choice | `v2t-@VERSION@-standard-x64-setup.exe` | **Standard**: the program with yt-dlp, ffmpeg and Deno. Works without further downloads for links and files. |
| Windows, a small download | `v2t-@VERSION@-lite-x64-setup.exe` | **Lite**: the program only. yt-dlp, ffmpeg and Deno are downloaded on first use (internet needed). |
| Windows, no installation | `v2t-@VERSION@-portable-x64.zip` | **Portable**: unpack and run `v2t.exe`. Settings and data are still kept in `%APPDATA%\com.v2t.app`. |
| Mac with Apple Silicon (M1 and later) | `v2t-@VERSION@-lite-macos-arm64.dmg` | **macOS Lite**: the program only; components are downloaded on first use. **Never checked on a Mac.** |
| Mac with Intel | `v2t-@VERSION@-lite-macos-x64.dmg` | **macOS Lite** for Intel. **Never checked on a Mac.** |
| Windows MSI, Linux | `.msi`, `.deb`, `.AppImage` | **Experimental, not checked.** Kept from earlier releases; the project targets Windows and macOS. |
| Checking downloads | `SHA256SUMS` | Sums of every file: `sha256sum -c SHA256SUMS` (Windows: `Get-FileHash <file>`). |
| Sources and licenses | `v2t-@VERSION@-sources.zip`, `v2t-@VERSION@-licenses.zip` | Source code of this version and the license texts of the bundled programs (some texts are still placeholders). |

**macOS Standard** (with components inside) is not built yet.

### Speech recognition

Recognition on this computer needs the **whisper** program (`whisper-cli`) and a speech model.
**Standard** and **Portable** carry `whisper-cli` inside; only the model is downloaded, once, at
the first **Get text**. **Lite** and macOS download both.
You can also use an online service (Groq or OpenAI, with your own API key in Settings; the sound
then goes to that service). OpenAI turns off `whisper-1` on 26 February 2027; the app offers to
switch to Groq.

### What is new and what is not checked

New: a record screen with a player and editing, find and replace with a preview, versions of the
text, speaker names, merge and split, splitting one speaker into two by voice, key frames of the
video, record size and deleting. Not checked: the finished window on real recordings, splitting a
speaker on a real recording (the guard values are not tuned), a real Groq request, macOS, a video
card (CUDA, Vulkan), screen readers. The German, Spanish, French, Polish and Portuguese texts are
machine-translated, not checked by native speakers. The mode "Inside the app" is still here in the
beta (short clips; it can crash on large models) and is to be removed. Updating the
program from inside the app is not built: install a new version by hand.

### If the window does not open (WebView2)

v2t needs Microsoft WebView2 (Windows 11 and an updated Windows 10 have it). The installers fetch it
if it is missing (the first install then needs the internet). The Portable ZIP cannot: if the window
does not open, install WebView2 from Microsoft. This was not tried on a computer without WebView2.

### The files are not signed

v2t has no code signing certificate yet. What SmartScreen and Smart App Control really show was
**not observed** on a clean machine; the lines below are the expected behaviour.

- **Windows SmartScreen** may say "Windows protected your PC". Click **More info**, then **Run anyway**,
  only if the file came from this page and its sum matches `SHA256SUMS`.
- **Smart App Control** (Windows 11) may block an unsigned program completely, without a "Run anyway"
  button. Then v2t cannot be installed while Smart App Control is on.
- **macOS** may say the app "cannot be opened because the developer cannot be verified". Open it with
  right click, **Open**, or allow it in System Settings, Privacy & Security.

---
