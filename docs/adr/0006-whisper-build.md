# 0006. Own whisper-cli builds, and one repeat on the processor

Status: accepted (card 114). The workflow has **not been run yet**.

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

`components.manifest.json` has **no whisper-cli entry**: there are no files and no sums yet, and the
manifest refuses an entry without them (ADR 0004).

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
in `System32` means Vulkan. This `auto` rule only judges a failed run. Which build is **downloaded**
for `auto` is unchanged (NVIDIA: CUDA, else CPU) until a Vulkan build can be downloaded.

A cancel does not wait for the question about the video card, and PowerShell is stopped after 10 s
without an answer (then no card is known).

## Residual risks

- The artifacts carry no proof of origin: `SHA256SUMS` comes from the same run as the zip.
  **Proposed to the owner:** artifact attestation; it needs `id-token: write` and
  `attestations: write`, so it is an owner/CI decision (cards 118, 123).
- The macOS binaries are not signed or notarized (card 124).
- The Vulkan SDK parts are downloaded and built by `humbletim/setup-vulkan-sdk` during the run;
  no checksum of what it downloads is checked. The action is pinned, its downloads are not. The
  SDK cache is off.
- Any failure of a CUDA or Vulkan run costs one repeat on the processor, also a failure that has
  nothing to do with the video card (a broken input file, a wrong model).
