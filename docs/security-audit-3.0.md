# Security audit of dependencies, 3.0

Date: 2026-12-11. Branch `feat/p9-small` (from `release/3.0`).
Facts only: nothing was updated, no `audit fix` was run.

## Rust: `cargo audit`

**Not checked.** `cargo audit` is not installed on this machine
(`cargo audit --version` → `error: no such command: audit`). Installing it
(`cargo install cargo-audit`) needs a network install, which was out of scope.

## JavaScript: `npm audit --omit=dev`

Run with npm 10.9.9 from the repository root. Summary line of the report:
**7 vulnerabilities (2 moderate, 4 high, 1 critical)**.

| Package | Affected range | Severity | Advisories | Fix npm offers |
|---|---|---|---|---|
| `@protobufjs/utf8` | `<=1.1.0` | moderate | GHSA-q6x5-8v7m-xcrf | `npm audit fix` |
| `i18next` | `<26.3.4` | moderate | GHSA-6jcc-5g8w-32mx | `npm audit fix` |
| `protobufjs` | `<=7.6.5` | critical | GHSA-66ff-xgx4-vchm, GHSA-2pr8-phx7-x9h3, GHSA-fx83-v9x8-x52w, GHSA-75px-5xx7-5xc7, GHSA-jvwf-75h9-cwgg, GHSA-685m-2w69-288q, GHSA-q6x5-8v7m-xcrf, GHSA-jggg-4jg4-v7c6, GHSA-wcpc-wj8m-hjx6, GHSA-f38q-mgvj-vph7, GHSA-xq3m-2v4x-88gg, GHSA-vr58-973w-rrxh, GHSA-85hq-9rm8-3w8q | `npm audit fix --force` (installs `@xenova/transformers@1.4.2`, breaking) |
| `onnx-proto` | `*` | (via `protobufjs`) | — | same as `protobufjs` |
| `onnxruntime-web` | `<=1.16.0-dev.20230910-24f0893d3c` | (via `onnx-proto`) | — | same as `protobufjs` |
| `@xenova/transformers` | `>=1.4.3` | (via `onnxruntime-web`, `sharp`) | — | same as `protobufjs` |
| `sharp` | `<=0.35.5-rc.1` | high | GHSA-f88m-g3jw-g9cj (libvips: CVE-2026-33327, CVE-2026-33328, CVE-2026-35590, CVE-2026-35591), GHSA-rgj7-g3m4-5g8c (libheif), GHSA-wq5f-xc86-pv6w (librsvg: CVE-2026-96889) | `npm audit fix --force` (installs `@xenova/transformers@1.4.2`, breaking) |

Dependency chain as npm reports it:
`@xenova/transformers` → `onnxruntime-web` → `onnx-proto` → `protobufjs`;
`@xenova/transformers` → `sharp`.

Not assessed here: whether the vulnerable code paths are reachable in the app.
