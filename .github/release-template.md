**v2t @VERSION@** — video, audio and links to text. Draft: checked by the owner before it is published.

### What to download

| You have | File | What is inside |
|----------|------|----------------|
| Windows 10/11, the usual choice | `v2t-@VERSION@-standard-x64-setup.exe` | **Standard**: the program with yt-dlp, ffmpeg and Deno. Works without further downloads for links and files. |
| Windows, a small download | `v2t-@VERSION@-lite-x64-setup.exe` | **Lite**: the program only. yt-dlp, ffmpeg and Deno are downloaded on first use (internet needed). |
| Windows, no installation | `v2t-@VERSION@-portable-x64.zip` | **Portable**: unpack and run `v2t.exe`. Settings and data are still kept in `%APPDATA%\com.v2t.app`. |
| Mac with Apple Silicon (M1 and later) | `v2t-@VERSION@-lite-macos-arm64.dmg` | **macOS Lite**: the program only; components are downloaded on first use. |
| Mac with Intel | `v2t-@VERSION@-lite-macos-x64.dmg` | **macOS Lite** for Intel. |
| Windows MSI, Linux | `.msi`, `.deb`, `.AppImage` | Kept from earlier releases; may be dropped later. |
| Checking downloads | `SHA256SUMS` | Sums of every file: `sha256sum -c SHA256SUMS` (Windows: `Get-FileHash <file>`). |
| Sources and licenses | `v2t-@VERSION@-sources.zip`, `v2t-@VERSION@-licenses.zip` | Source code of this version and the license texts of the bundled programs. |

**macOS Standard** (with components inside) is not built yet: the components list holds Windows
programs only.

### Speech recognition

Text from speech is made either by an online service you set up (an API key in Settings) or locally
on your computer. Local recognition needs the **whisper** component and a speech model; whisper is
not inside the installers of this version and is downloaded separately in Settings when it is
available for your system. Without it, use an online service.

### The files are not signed

v2t has no code signing certificate yet.

- **Windows SmartScreen** may say "Windows protected your PC". Click **More info**, then **Run anyway**,
  only if the file came from this page and its sum matches `SHA256SUMS`.
- **Smart App Control** (Windows 11) may block an unsigned program completely, without a "Run anyway"
  button. Then v2t cannot be installed while Smart App Control is on.
- **macOS** may say the app "cannot be opened because the developer cannot be verified". Open it with
  right click, **Open**, or allow it in System Settings, Privacy & Security.

---
