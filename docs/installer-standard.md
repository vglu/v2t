# Standard installer (Windows, NSIS, current user) — card 117

## What is in it

Everything comes from `src-tauri/components.manifest.json` (ADR 0004). `npm run bundle:list` prints
the list without any file on disk:

| Component | Version | Installed as (beside `Video to Text.exe`) | Download (manifest `size`) |
|---|---|---|---|
| yt-dlp | 2026.12.06 | `yt-dlp.exe` | 23 634 477 B |
| Deno | 2.9.8 | `deno.exe` | 42 917 472 B (zip) |
| ffmpeg LGPL | n9.1-10-g918444b930 | `ffmpeg.exe`, `ffprobe.exe` | 178 512 753 B (zip) |
| whisper-cli (CPU) | 1.9.6 | `whisper-cli.exe` | 1 121 350 B (zip) |
| **Total** | | 5 files | **246 186 052 B ≈ 234.8 MiB** |

Not counted: the program itself, the VAD model and the speech model. Only entries for every
platform or for `windows-x64` are taken, and none with `"bundle": false` (ADR 0006).

**On disk:** the manifest gives only the archive sizes. The unpacked size is printed by
`npm run bundle:prepare` (`staged 4 files …: N bytes on disk`); it was not measured for this card
(no archives on this machine, see "Not verified").

### Pending

- **whisper-cli Vulkan** (`whisper-cli-vulkan`, 13 587 348 B zip) is in the manifest with
  `"bundle": false`: not in the installer, downloaded from the "Components" screen (its own row, and
  in "download what is needed" when the acceleration setting is Vulkan). Nothing detects an AMD or
  Intel card and downloads it by itself. `bundle-staging/PENDING.json` is now `{"pending":[]}`.
- **VAD and one speech model** (`large-v3-turbo-q8_0`, card 113): they live in the model catalog, not
  in the components manifest; joining them to the installer is left for after the whisper decision.

## How the app finds the bundled files

`tauri.bundle.conf.json` maps every staged file to a bare name, so NSIS puts it in the install
folder next to the program (on Windows the resource folder is the program folder). The component
manager already looks there (ADR 0004, "Choosing the file to run"): manual path > the newer of
(downloaded, bundled) > a file beside the program. The manifest has no `bundled_version` yet, so
these files count as "old file, version unknown": they are used with an empty store and no
network, and any download replaces them. Tests: `components_bundle_tests.rs`.

Follow-up for the owner: setting `bundled_version` in the manifest makes the screen show "bundled
2026.12.06" instead of "old file", but it would also label files that users of 2.x put next to the
program by hand. Not done here.

## Build it locally

1. Put the four downloads (the last part of each manifest URL: `yt-dlp.exe`,
   `deno-x86_64-pc-windows-msvc.zip`, `ffmpeg-n9.1-10-g918444b930-win64-lgpl-9.1.zip`,
   `whisper-cli-v1.9.6-windows-x64-cpu.zip`) into
   `src-tauri/bundle-cache/`, or pass another folder with `--from`. The script never downloads.
2. `npm run bundle:prepare` (or `node scripts/prepare-bundle.mjs --from <folder>`). Size and SHA-256
   are checked against the manifest before anything is unpacked; a mismatch stops with the component
   name. From a zip only the files named in the manifest are taken, with the path rules of the Rust
   manager (no `..`, absolute, drive, stream or device names). Output: `src-tauri/bundle-staging/`.
3. `npm run tauri build -- --config src-tauri/tauri.bundle.conf.json`

`bundle-cache/` and `bundle-staging/` are in `.gitignore`. The plain `tauri.conf.json` does not
name them, so `cargo test`, `npm run tauri dev` and ordinary builds need no bundle.

## Installer settings (overlay)

- NSIS only, `installMode: "currentUser"` (no admin rights, `%LOCALAPPDATA%\Programs`).
- `identifier` stays `com.v2t.app`; version comes from `tauri.conf.json` only
  (`scripts/version-sync.test.mjs` fails when `package.json` or `Cargo.toml` differ; the overlay sets
  no version).
- Not signed (owner decision).
- **WebView2: `downloadBootstrapper`.** If WebView2 is missing (rare on Windows 10/11), the installer
  downloads Microsoft's bootstrapper, so that first install needs the internet. The offline
  installer variant (+127 MB) is card 134. JSON has no comments, hence this note.
- **Uninstall:** Tauri's checkbox deletes `%APPDATA%\com.v2t.app` and `%LOCALAPPDATA%\com.v2t.app`
  (settings, downloaded components, speech models). Tauri 2 has no setting for that one text; the
  alternative, `customLanguageFiles`, replaces the whole language file. So `windows/installer-hooks.nsh`
  sets only `deleteAppData` to "Delete app data: settings, downloaded components and speech models".

## Not verified (→ card 124)

- The installer was not built: no archives here, and the build is long. So: the real installer size
  (must be < 2 GiB), the unpacked size, that the files land beside the program, and that the
  uninstaller shows the new checkbox text (if makensis includes the hook before Tauri's English
  strings, the old text stays; makensis only warns about a string set twice).
- A manual run of the installed app without network.
