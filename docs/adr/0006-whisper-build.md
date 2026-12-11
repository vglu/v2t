# 0006. Own whisper-cli builds, and one repeat on the processor

Status: accepted (card 114). The workflow ran on 2026-12-10 (run 48420250885, see "First run"); the
four builds are published and in the component manifest since 2026-12-11.

## Why

whisper.cpp release `v1.9.6` has no assets at all, and no earlier release had a Vulkan build or a
macOS command line tool (research/28). So v2t builds whisper-cli itself.

## Build

`.github/workflows/whisper-build.yml`, started by hand only, `contents: read`, no secrets. It checks
out `ggml-org/whisper.cpp` at `96ec4d9823e9d0211944172da35f9f29134af990` (the commit of the
annotated tag `v1.9.6`) and compares `git rev-parse HEAD`. Actions are pinned by full SHA. A test
(`whisper_build_workflow_tests.rs`) holds these rules.

Four artifacts: Windows x64 CPU, Windows x64 Vulkan, macOS arm64, macOS x64. Each has a zip (flat:
the binary, `LICENSES.txt`), `SHA256SUMS`, `LICENSES.txt` and `DEPENDENCIES.txt`.

Build choices: static libraries and static MSVC runtime, no OpenMP (it would need `vcomp140.dll`),
`GGML_NATIVE=OFF` (not tied to the build machine; the x64 builds still use the ggml defaults, so a
processor without AVX2 is expected not to run them — **check on the build result**).

## Licenses of what goes in (for card 118)

| Part | License | Where | Certainty |
|---|---|---|---|
| whisper.cpp | MIT | all builds | known (research/28) |
| ggml (vendored) | MIT | all builds | check the file headers in the pinned sources |
| MSVC runtime (static) | Visual Studio license terms | Windows | known that it is linked in |
| Vulkan-Headers | Apache-2.0 OR MIT | Vulkan build | check on the build result |
| Vulkan loader `vulkan-1.dll` | Apache-2.0 | not packed: comes with the video driver | check on the build result |
| SPIRV-Headers, shaderc/glslang | Apache-2.0 / mixed | build tools; shaders compiled by them are in the Vulkan binary | check on the build result |
| audio readers of `examples/` (miniaudio, stb_vorbis) | public domain or MIT | probably in whisper-cli | check on the build result |

Which DLLs the binaries really need: **check on the build result** (`DEPENDENCIES.txt`).

## How the artifacts get into the component manifest

Done for v1.9.6 (see "In the component manifest" below). The steps, for the next version:

1. The owner pushes. `workflow_dispatch` is offered only for a workflow that is on the default
   branch.
2. The owner starts the workflow and checks all four jobs.
3. Workflow artifacts expire and need a sign-in to download, so they are not a manifest URL. The
   owner uploads the four zips to a release of the v2t repository.
4. The developer of the manifest change takes each sum from `SHA256SUMS`, checks it against the
   uploaded file, and adds the entry: version `1.9.6`, the fixed release URL, size, SHA-256, `files`,
   `entry`, `probe_args` = `["--help"]`. The manifest has no platform field: macOS entries wait for
   card 124. CPU and Vulkan are two components; which one `resolve` takes for which setting is part
   of that change, as is dropping the "no Vulkan build" error of `tool_download.rs`.
5. `LICENSES.txt` and `DEPENDENCIES.txt` of that run go to card 118.

## Falling back to the processor

`whisper_accel.rs`. A run on CUDA or Vulkan that ends with an error (or does not start) is repeated
once, on the installed CPU build or else the same file, with `-ng`. The rest of the job (other
chunks and tracks) stays there. Not repeated: a cancel, a timeout (two hours; the processor would be
slower still), a processor run, the repeat itself. The job keeps the reason
`whisperAcceleration` / `accelerationFailed` (window and REST), the log keeps the error text.

Whether a run was accelerated: the folder of an installed variant; else a graphics error in its
output; else the saved setting; for `auto`, NVIDIA means CUDA, and AMD or Intel with `vulkan-1.dll`
in `System32` means Vulkan. This `auto` rule only judges a failed run. The old downloader of 2.x
still picks CUDA for NVIDIA, else CPU; the component manager offers the Vulkan build as its own
component (see "In the component manifest").

A cancel does not wait for the question about the video card, and PowerShell is stopped after 10 s
without an answer (then no card is known).

## Residual risks

- The artifacts carry no proof of origin: `SHA256SUMS` comes from the same run as the zip.
  **Proposed to the owner:** artifact attestation; it needs `id-token: write` and
  `attestations: write`, so it is an owner/CI decision (cards 118, 123).
- The macOS binaries are not signed or notarized (card 124).
- The Vulkan SDK installer is downloaded from LunarG during the run and compared with the sum
  LunarG publishes (`VULKAN_SDK_SHA256`, taken on 2026-12-10 from the same host, so it proves the
  file was not damaged, not who made it). No third-party action, no cache.
- Any failure of a CUDA or Vulkan run costs one repeat on the processor, also a failure that has
  nothing to do with the video card (a broken input file, a wrong model).

## First run (2026-12-10, whisper.cpp v1.9.6)

Run 48420250885 on a temporary branch (a workflow file must be on `main` to be started by hand, so a
copy with a push trigger on one branch was used; the branch was deleted afterwards). All four
builds passed after three fixes found by the first runs: `unzip` missing on the runner (the action
is gone now), the `macos-14` label (now `macos-15`, also arm64), and the Vulkan SDK source.

| Artifact | SHA-256 of the zip | Zip size |
|---|---|---|
| whisper-cli-v1.9.6-windows-x64-cpu.zip | 3e3a3b8fc28f41bc7e7f4d4b1244709dd16ef1329f85e352c0a4a33a6639addc | 1121350 |
| whisper-cli-v1.9.6-windows-x64-vulkan.zip | 45637b3399fb41a7b2fe1e31fbebf4165ffde788e865ca5d14a0d869aad5ab21 | 13587348 |
| whisper-cli-v1.9.6-macos-arm64.zip | d1d1c21cc50a55e544775ea70dc940f10a91fc54d784bdfa0c98a1504f80c8ef | 2133499 |
| whisper-cli-v1.9.6-macos-x64.zip | ecd4167ed61ef516374590b2e9b2992fdaf85b107a8d9a86ed5c115851c73f92 | 2320145 |

Windows zips hold `whisper-cli.exe` and `LICENSES.txt`; the Vulkan exe imports only
`vulkan-1.dll` (comes with the video driver), `KERNEL32.dll` and `ADVAPI32.dll`. The macOS zips
hold `whisper-cli` and `LICENSES.txt`. Not yet run on a real computer or with a video card.

## Published (2026-12-11)

The owner uploaded the four zips and `SHA256SUMS-whisper-cli.txt` to the release
[`whisper-cli-v1.9.6`](https://github.com/vglu/v2t/releases/tag/whisper-cli-v1.9.6) of this
repository. The tag does not start `release.yml`. `SHA256SUMS-whisper-cli.txt` of the release holds
the four sums of the table above, unchanged.

## In the component manifest (2026-12-11)

`components.manifest.json` has four whisper-cli entries, version `1.9.6`, URL
`https://github.com/vglu/v2t/releases/download/whisper-cli-v1.9.6/<zip>`, size and SHA-256 of the
table, `probe_args` `["--help"]`, `source_url` = whisper.cpp at commit `96ec4d98…`:

| Component | `platform` | Zip | `files` | In Standard |
|---|---|---|---|---|
| `whisper-cli` | `windows-x64` | `…-windows-x64-cpu.zip` | `whisper-cli.exe` | yes |
| `whisper-cli-vulkan` | `windows-x64` | `…-windows-x64-vulkan.zip` | `whisper-cli.exe` | no (`"bundle": false`) |
| `whisper-cli` | `macos-arm64` | `…-macos-arm64.zip` | `whisper-cli` | (no macOS installer of this kind) |
| `whisper-cli` | `macos-x64` | `…-macos-x64.zip` | `whisper-cli` | — |

Two new optional fields of an entry (ADR 0004 manifest, schema still 1):

- `platform`: one of `windows-x64`, `macos-arm64`, `macos-x64`; no field = every platform (yt-dlp,
  Deno and ffmpeg keep that meaning). A name may appear once per platform. The app keeps only the
  entries of its own platform (`Manifest::embedded` → `for_platform(current_platform())`); the
  window learns which ones are builds for it (`platformBuild`) and offers those on macOS too.
- `bundle: false`: not put into the Standard installer (`scripts/prepare-bundle.mjs` and
  `ComponentEntry::in_standard` read the same field). Such an entry also never takes a file beside
  the program as its copy: `whisper-cli.exe` there is the processor build, never the Vulkan one.

Which build a job runs (`components::whisper_cli_in`, `deps::resolve_whisper_cli_path_for`): a path
in the settings first; else for `vulkan` and `auto` the Vulkan component when it is installed, then
the processor build; for `cpu` and `cuda` the processor build only (CUDA stays a path of one's own,
card 121); then the old places (beside the program, macOS PATH/Homebrew). A failed run of the Vulkan
component is a Vulkan run whatever the setting (`whisper_accel::run_accelerator` reads
`components/whisper-cli-vulkan/<version>/`) and is repeated once on the processor build of the
component manager (`locate_installed_cpu_whisper_cli`, Windows). The old downloader of 2.x
(`tool_download.rs`, `tools.manifest.json`) is unchanged, including its "no Vulkan build" error.

Not automatic: for `auto` on an AMD or Intel card nothing downloads the Vulkan build by itself; the
screen counts it into "download what is needed" only when Vulkan is chosen, and offers it as a row
of its own otherwise.

Licenses: `licenses/whisper.cpp-MIT.txt` (CPU and macOS) and `licenses/whisper-cli-vulkan-LICENSES.txt`
hold the `LICENSES.txt` of the archives with the MIT text of whisper.cpp; the Vulkan entry is
`MIT AND (Apache-2.0 OR MIT)` (Vulkan-Headers compiled in). The notice `whisper.cpp` in
`licenses/notices.json` points to the same text and the pinned commit.
