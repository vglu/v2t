# Lite installer (Windows, NSIS, current user) — card 119

Lite is the program only. ffmpeg, ffprobe, yt-dlp, Deno, whisper and the speech models are fetched
later on the "Components" screen, when the user first needs them.

## Build it locally

```
npm run bundle:lite
```

That is `tauri build --config src-tauri/tauri.lite.conf.json`. No bundle step, no archives, no
`bundle-staging/` (that is Standard, see `installer-standard.md`). The build itself needs no network
beyond what an ordinary `tauri build` needs; the WebView2 bootstrapper is downloaded by the
installer on the user's machine, not at build time.

## What is in it (overlay `src-tauri/tauri.lite.conf.json`)

- NSIS only, `installMode: "currentUser"` (no admin rights, `%LOCALAPPDATA%\Programs`), as Standard.
- **No `resources` key.** Tauri merges the overlay into `tauri.conf.json` (JSON merge patch), so
  the resources stay those of the base config: only `assets/fonts/OFL.txt` (the font licence). No
  manifest component is carried.
- WebView2: `downloadBootstrapper`, the same as Standard (offline variant: card 134).
- Same uninstall hook as Standard (`windows/installer-hooks.nsh`, the "delete app data" text).
- No `identifier`, `version` or `productName`: both installers take them from `tauri.conf.json`
  (`com.v2t.app`, one version, checked by `scripts/version-sync.test.mjs`).

Tests (`src-tauri/src/components_lite_tests.rs`): the overlay carries no `bundle-staging` and no file
named in the manifest; installMode is `currentUser`; WebView2 is the same as in Standard; neither
overlay sets identifier, version or product name.

## Size

Guide: 10–20 MB.

**Not measured as an installer** (no installer build for this card → card 124). What there is:
`src-tauri/target/release/v2t.exe` = **30 729 728 B ≈ 29.3 MiB**, an older local release build
(2026-07-18, not of this branch). NSIS packs with LZMA; a Rust/WebView program of this kind usually
shrinks to roughly 35–45 %, so the installer is expected near **11–14 MB**, inside the guide. This is
an estimate, not a measurement.

Why the exe is large: `Cargo.toml` has no `[profile.release]`, so no `strip`, no `lto`,
`codegen-units` 16. If the measured installer is over 20 MB, `strip = true` and `lto = true` are the
first things to try (a build setting, not a dependency; not changed here).

## First run with an empty data folder and no network

The "Components" screen asks `components_statuses`, which reads only the embedded manifest and the
store on disk; it never fetches. With an empty data folder every manifest component is listed with
no source and its manifest `size`; the screen (`neededDownloads` in `src/lib/componentsView.ts`)
adds them up for "what to download". Test:
`with_an_empty_data_folder_and_no_network_every_component_is_named_with_its_size` (all components,
sizes equal to the manifest, total equal to the manifest sum, nothing written, no panic). On Windows
x64 the manifest lists 259 773 400 B ≈ 247.7 MiB (yt-dlp, Deno, ffmpeg+ffprobe, whisper-cli CPU
1 121 350 B, whisper-cli Vulkan 13 587 348 B). "Download what is needed" counts yt-dlp, Deno and
ffmpeg always, whisper-cli CPU and the chosen speech model when local whisper is selected, and the
Vulkan build only when the acceleration setting is Vulkan (ADR 0006).

## Lite → Standard (scenario for card 124)

Installing Standard over Lite keeps the components the user downloaded and the settings, because
none of them lives in the install folder:

| What | Where (code) | Folder on Windows |
|---|---|---|
| Settings | `settings.rs` `settings_path`: `app_config_dir()/…` | `%APPDATA%\com.v2t.app` |
| Downloaded components | `components_commands.rs` `sweep_on_start` → `start_in(root)` with `root` = parent of `tool_download::managed_bin_dir` = `app_data_dir()/v2t`; store `root/components` | `%APPDATA%\com.v2t.app\v2t\components` |
| Old loader files | `tool_download::managed_bin_dir` = `app_data_dir()/v2t/bin` | `%APPDATA%\com.v2t.app\v2t\bin` |
| Speech models | `whisper_local.rs`, `model_download.rs`: `app_data_dir()/models` | `%APPDATA%\com.v2t.app\models` |

Both folders are derived from `identifier`, which both installers share (test above). NSIS replaces
only the install folder (`%LOCALAPPDATA%\Programs\Video to Text`); the data folders are deleted only
by the uninstaller's "delete app data" checkbox, which an upgrade does not tick.

After the upgrade the Standard files lie beside the program. A component downloaded under Lite is in
the store and is still chosen when it is the newer one or when there is no `bundled_version` (ADR
0004, "Choosing the file to run"; `a_downloaded_version_still_wins_over_the_bundled_file`).

**Card 124 checks by hand:** install Lite, download one component, change one setting, install
Standard over it, see that the component (Components screen: "downloaded") and the setting are
still there.

## Not verified (→ card 124)

- The installer was not built; its size is the estimate above.
- The upgrade Lite → Standard by hand (the table above is from the code only).
- A manual first run of the installed Lite without network.
