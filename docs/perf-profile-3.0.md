# v2t 3.0 — performance, memory and size profile (card 127)

Date: 2026-12-10. Branch `feat/p8-a` (from `release/3.0`), HEAD `2c0abb1`. No application code changed.
Only headless measurements and static numbers: the app window (`tauri dev`, `v2t.exe`) was **not** started,
because the owner works on the same machine.

Baseline for "vs 2.x": `.scratch/v2t-3.0/research/27-measurements.md` (phase 1, 2026-11-26, HEAD `2766bd6`,
the 2.x code base before the 3.0 work). That file is local only; the numbers are quoted here.

Labels: **measured** = run here; **forecast** = quoted from a doc, not recomputed; **not measured** = says why.

## Machine

| What | Value |
|---|---|
| OS | Windows 11 Pro 10.0.26300 (session environment; not checked by a command) |
| CPU, RAM, disk, GPU | **not measured**: the CPU query (`powershell -NoProfile -Command "Get-CimInstance Win32_Processor ..."`) needed approval that was not given; not retried in another form |
| Load | the owner was working on the same machine; background load was not controlled. Disk cache warm |
| Tools | Vite 7.3.1, Vitest 4.1.7, Playwright Chromium headless (version not recorded), Git Bash `time` (`real`) |

All numbers below come from this one machine and are only comparable with a rerun on it.

## Summary table

| Metric | Command | 3 runs | Median | Machine | vs 2.x (research/27) |
|---|---|---|---|---|---|
| `npm run build`, total, s | `time npm run build --prefix D:/Projects/v2t` | 40.93 / 34.58 / 43.39 | **40.93** | above | 22.42 (+83 %; machine load not controlled) |
| — of it `vite build`, s | same (Vite output) | 4.98 / 2.47 / 2.66 | **2.66** | above | 1.95 |
| Modules transformed | same | 226 ×3 | 226 | — | 176 |
| Vite file list, kB (gzip) | same | identical ×3 | **2139.36 (589.47)** | — | 1657.72 (448.37), +29 % (+31 %) |
| `dist` on disk, bytes | `du -ab D:/Projects/v2t/dist` (after run 3) | 1 run (deterministic output) | **2 143 468** | — | not measured in 2.x |
| Main JS chunk `index-*.js`, kB (gzip) | build output | identical ×3 | **1234.51 (371.53)** | — | 761.46 (231.01), **+62 %** |
| `v2t.exe` (release), bytes | `ls -l src-tauri/target/release/v2t.exe` | 1 | **30 729 728**, built **2026-07-18** (stale, pre-3.0) | — | same file as in `installer-lite.md`; a 3.0 exe was not built → 124 |
| Frontend `domContentLoaded`, ms, empty queue | headless spec, see "Frontend" | 175.0 / 83.7 / 77.2 | **83.7** | above | 52 (7 runs) |
| First contentful paint, ms, empty queue | same | 324 / 176 / 164 | **176** | above | 120, 136 (FCP recorded in 2 of 7 runs only) |
| Header visible ("ready"), ms, empty queue | same | 352.4 / 187.4 / 176.0 | **187** | above | 131 (heading `h1`, client clock; not the same marker) |
| JS heap used after GC, MB, empty queue | CDP `Performance.getMetrics` after `HeapProfiler.collectGarbage` | 4.518 / 4.520 / 4.517 | **4.52** | above | not measured in 2.x |
| DOM nodes, empty queue | same (`Nodes`) | 435 ×3 | 435 | — | not measured |
| Long tasks during load, empty queue | `PerformanceObserver` `longtask` | 1×87 / 1×59 / 1×53 ms | **1 task, 59 ms** | above | not measured |
| `domContentLoaded`, ms, 500 records | same spec | 107.8 / 88.9 / 82.6 | **88.9** | above | not measured |
| FCP, ms, 500 records | same | 292 / 244 / 172 | **244** | above | not measured |
| Ready, ms, 500 records | same | 328.6 / 271.8 / 264.6 | **272** | above | not measured |
| Rows stable (500 rows, no change for 500 ms), ms | same, rAF poll of `[data-testid=queue-row]` | 334.5 / 277.2 / 269.0 | **277** | above | not measured |
| JS heap used after GC, MB, 500 records | same | 9.301 / 9.301 / 9.270 | **9.30** (×2.06 of empty) | above | not measured |
| DOM nodes, 500 records | same | 10 543 ×3 | **10 543** (≈20 per row; all 500 rows in the DOM) | — | not measured |
| Long tasks during load, 500 records | same | 2 (126 total, max 68) / 1×57 / 1×56 ms | **1 task, 57 ms** (max 57) | above | not measured |
| Rust lib tests, *reference only* | `time cargo test --manifest-path D:/Projects/v2t/src-tauri/Cargo.toml --lib -j 2 -- --quiet --skip detect_gpu_is_callable_on_all_platforms` | 1 run: 40.05 s real, tests 38.06 s; 1180 passed, 8 ignored, 1 filtered | — | above | 1.32 s, 320 tests (no rebuild in either) |
| Vitest, *reference only* | `time npm run test:run --prefix D:/Projects/v2t --silent` | 1 run: **failed**, 55 tests (53 in `QueuePanel.persist.test.tsx`, 1 in `settingsDeveloper.test.tsx`, 1 in `components.test.tsx`); first failure is a 5000 ms timeout, then empty `<body>`; total time cut from the output | — | above | 11.91 s, 93/93 |

## Sizes

### Frontend — top 10 files in `dist` (bytes on disk, gzip from Vite)

| # | File | Bytes | Vite kB | gzip kB |
|---|---|---|---|---|
| 1 | `assets/index-Cmeswfw_.js` (main) | 1 234 512 | 1234.51 | 371.53 |
| 2 | `assets/transformers-C1PO_1rW.js` (browser Whisper) | 823 761 | 823.76 | 200.11 |
| 3 | `assets/index-M7ib-6JD.css` | 60 505 | 60.51 | 12.07 |
| 4 | `assets/webview-3Li5-spP.js` | 15 685 | 15.69 | 3.37 |
| 5 | `tauri.svg` | 2 605 | — | — |
| 6 | `vite.svg` | 1 497 | — | — |
| 7 | `assets/event-DqRcCGIv.js` | 1 382 | 1.38 | 0.67 |
| 8 | `assets/app-BmFMXOFE.js` | 1 352 | 1.35 | 0.55 |
| 9 | `index.html` | 1 221 | 1.22 | 0.62 |
| 10 | `assets/image-BYN-bqTD.js` | 614 | 0.61 | 0.33 |
| | `assets/index-GThqJ74f.js` (11th) | 334 | 0.33 | 0.22 |
| | **`dist` total** | **2 143 468** | | |

Vite warnings unchanged from 2.x: chunks over 500 kB; `eval` in `onnxruntime-web`; dynamic imports of
`@tauri-apps/api/core.js` and `@tauri-apps/plugin-dialog` do not split, because the same modules are also
imported statically.

### Installers — forecasts, not recomputed

- Standard: components 245 064 702 B ≈ 233.7 MiB (`docs/installer-standard.md`, table "Total") plus the
  exe; real installer size **not measured → 124**.
- Lite: ≈ 11–14 MB after LZMA, guide 10–20 MB (`docs/installer-lite.md`, lines 34–43).
- Portable ZIP: ≲ 260 MB (`docs/portable.md`, lines 77–79).

### Rust binary composition

**Not measured**: `cargo bloat` is not installed (`cargo bloat --version` → "no such command"); installing
it is a new dependency and network, both out of scope.

## Frontend (headless) — method

Temporary files (not committed): `.scratch/perf127/perf.config.ts`, `.scratch/perf127/perf.spec.ts`,
raw rows in `.scratch/perf127/results.jsonl`.

```
npx --prefix D:/Projects/v2t playwright test --config D:/Projects/v2t/.scratch/perf127/perf.config.ts
```

- Server: `npx vite preview --host localhost --port 4173 --strictPort` started by Playwright on the `dist`
  of build run 3; stopped by Playwright at the end.
- Client: Desktop Chrome profile (1280×720), headless, `workers: 1`, a new page per run; every request not to
  `http://localhost:4173/` aborted.
- Backend: the ui-shots mock (`ui-shots/tauriMock.ts`). Empty queue = screen `home`. 500 records = screen
  `records` with `load_ui_queue_state.items` replaced by 500 generated URL rows (every third done with a
  transcript path, the rest pending). Fixture code was not changed.
- Markers: navigation timing (`domContentLoadedEventEnd`), paint entry `first-contentful-paint`, "ready" =
  page `performance.now()` once `open-preferences-header` is visible, "rows stable" = the row count has not
  changed for 500 ms (rAF poll), then 2 s idle, then GC and CDP `Performance.getMetrics`.
- Run 1 of each scenario is slower (cold browser/HTTP cache); median taken over all three.

This is **not** app start-up time: no Tauri, Rust, WebView2 or real settings.

## Not measured (needs the window or models on the owner's machine → 124)

- App start-up time (process start to usable window), native memory of the window at idle and during
  recognition, WebView2 process memory.
- Recognition speed on CPU and GPU on a fixed fragment; memory while recognising.
- Real installer sizes (Standard, Lite, Portable) and a 3.0 release `v2t.exe`.
- CPU, RAM, disk, GPU of this machine (query not approved).
- 2.x numbers for these do not exist either (research/27 §0: "not verified"), so: **nothing to compare with**.

By reading code only (not measured): the research/27 §8.4 risk — `check_dependencies` hashing the whole
model at start-up — is changed in 3.0: the command is `async` (`src-tauri/src/lib.rs:162`) and uses
`file_matches_entry_cached` (`src-tauri/src/deps.rs:202`).

## Three places a user notices most

1. **Start-up bundle grew 62 %.** The main chunk is 1234.5 kB (371.5 kB gzip) against 761.5 kB in 2.x, and
   it is parsed on every start. In headless Chromium the first paint is 176 ms (median) and the header is
   ready at 187 ms, with one 53–87 ms long task on every load. In 2.x, FCP was 120 and 136 ms (two values
   only). WebView2 on a slower PC will multiply this; the window itself was not measured.
2. **The record list renders every row.** With 500 records the page holds 10 543 DOM nodes (×24), the heap
   doubles (4.5 → 9.3 MB), and "ready" moves from 187 to 272 ms (+85 ms). It grows with the list: at a few
   thousand records this becomes seconds and tens of MB (extrapolation, not measured).
3. **Download size of Standard.** About 234 MiB of components plus the exe (forecast) against ≈ 11–14 MB for
   Lite (forecast). For a first-time user this is the largest wait. Real numbers → 124.

## Proposals for card 128 (max three)

1. Split the main chunk: `React.lazy` for screens not needed at first paint (settings, help, summary/brief
   views) and remove the static imports that block the dynamic `@tauri-apps/api/core.js` /
   `plugin-dialog` split. Target: main chunk < 500 kB; re-measure with the spec above.
2. Bound the record list: virtualise (or page) the feed above ~100 rows; a cheap first step is
   `content-visibility: auto` on rows. Target: DOM nodes and heap at 500 records within +20 % of empty.
3. After 124 measures the real Lite/Standard size: if the exe dominates, try `strip = true` and `lto = true`
   in the release profile (already named as the first lever in `docs/installer-lite.md`).

## After card 128

Date: 2026-12-10. Branch `feat/p8-b` (from `release/3.0` after 127). Same machine, same commands: `npm run
build`, then the 127 spec copied to `.scratch/perf128/` (only the output file differs; not committed), 3 runs,
median, headless, `workers: 1`. "Before" was rerun on `9f0850b` (the code measured in 127) on the same day,
not copied from the table above. The window was not started.

### What changed (place 1 of 3: the start-up bundle)

What the main chunk held: ≈ 2/3 of it were the locale catalogs of all 8 languages (`import.meta.glob(..., {
eager: true })`), then the settings screen. Browser Whisper (`transformers-*.js`, 823.76 kB) was **already**
a separate chunk and is not fetched at start-up (checked: not in `index.html`, and the new e2e asserts no
request for it).

- `src/i18n/resources.ts`, `src/i18n/index.ts`: English stays in the main chunk (fallback, first paint);
  the other 7 languages are one chunk per namespace, read by a small i18next backend (no new dependency).
  `changeLanguage` resolves after the catalog is in, so there is no English-then-switched frame. The `help`
  namespace (all languages, English included) loads with the help screen. `main.tsx` renders after
  `i18nReady` (the detected language is loaded first; for English nothing is fetched).
- `src/lazyScreens.tsx`: the settings screen and the help sheet are `React.lazy` chunks behind `Suspense`
  with an announced fallback (`role="status"`, `aria-live="polite"`, not focusable, text
  `common:screen_loading` in 8 languages). Both chunks are fetched right after the first paint, and once in
  they render synchronously, so a click does not wait and focus/headings behave as before.
- Tests: `scripts/check-bundle-size.mjs` (`npm run check:bundle-size`, limit 500 kB, red first),
  `src/lazyScreens.test.tsx`, `e2e/lazy-screens.spec.ts`. In vitest `./lazyScreens` is aliased to static
  imports (`src/test/eagerScreens.ts`) and all catalogs are loaded in `src/test/setup.ts`, so existing tests
  and their `vi.mock` keep their meaning.

### Numbers

| Metric | Before (3 runs) | Before median | After (3 runs) | After median |
|---|---|---|---|---|
| Main JS chunk `index-*.js`, kB (gzip) | identical | 1234.51 (371.53) | identical | **491.41 (155.31)**, −60 % (−58 %) |
| Settings screen chunk, kB (gzip) | — | in main | — | 54.07 (17.67), fetched after first paint |
| Help sheet chunk + its catalog, kB | — | in main | — | 5.86 + 9.37 (en `help`) |
| Modules transformed | | 226 | | 227 |
| `domContentLoaded`, ms, empty queue | 150.5 / 91.5 / 85.9 | 91.5 | 240.0 / 51.4 / 75.7 | **75.7** |
| FCP, ms, empty queue | 292 / 184 / 192 | 192 | 548 / 168 / 188 | **188** |
| Ready, ms, empty queue | 323.5 / 192.8 / 191.3 | 192.8 | 632.0 / 170.2 / 213.0 | **213.0** (+20, see note) |
| JS heap after GC, MB, empty queue | 4.517 / 4.521 / 4.517 | 4.52 | 3.599 / 3.598 / 3.597 | **3.60** (−20 %) |
| DOM nodes, empty queue | 435 ×3 | 435 | 438 ×3 | 438 (+3 `modulepreload` links Vite adds for the lazy chunks) |
| Long tasks, empty queue | 1×83 / 1×57 / 1×62 | 1 task, 62 ms | 3 (305, max 170) / 1×61 / 1×73 | 1 task, 73 ms |
| `domContentLoaded`, ms, 500 records | 98.3 / 96.3 / 86.3 | 96.3 | 54.3 / 51.8 / 52.0 | **52.0** |
| FCP, ms, 500 records | 192 / 252 / 280 | 252 | 156 / 196 / 140 | **156** |
| Ready, ms, 500 records | 303.3 / 477.1 / 313.3 | 313.3 | 304.0 / 229.5 / 234.0 | **234.0** |
| Rows stable, ms, 500 records | 307.3 / 492.2 / 319.7 | 319.7 | 310.7 / 232.8 / 238.9 | **238.9** |
| JS heap after GC, MB, 500 records | 9.270 / 9.272 / 9.302 | 9.27 | 8.352 / 8.475 / 8.352 | **8.35** |
| DOM nodes, 500 records | 10 543 ×3 | 10 543 | 10 546 ×3 | 10 546 |
| Long tasks, 500 records | 2 (120) / 2 (227, max 129) / 2 (136) | 2 tasks, 136 ms | 2 (144) / 1×55 / 1×56 | 1 task, 56 ms |

Note: the first "after" run with an empty queue (632 ms ready, 548 ms FCP, three long tasks) is an outlier;
the owner was working on the machine and load was not controlled. Without it, ready is 170 / 213 against
191 / 193. FCP, the first-paint marker, did not regress (median 188 against 192). The window (WebView2) was
not measured.

Screens (light-paper, 800×600, en): `home`, `records`, `settings-simple`, `settings-licenses`, `help` taken
with the ui-shots harness after the change; compared by eye with the shots of 2026-12-09/10 (before 128):
`home`, `settings-simple`, `help` look identical (the `home` PNG differs in bytes only). Narrow
`check:a11y` (`axe--` and `structure--` of the same five screens): 10/10 passed.

### Not changed (place 2 of 3: the record list)

`content-visibility: auto` with `contain-intrinsic-size: auto 62px` is **already** on `.feed-row`
(`src/App.css:1966`, card 95, commit `9d9ef13`), so the 127 numbers include it. There is nothing smaller
and safe left to add here; it does not reduce DOM nodes (10 543) by design. Bounding the nodes needs
virtualisation or paging, which changes keyboard, focus, find-in-page and a11y behaviour: out of 128's
scope → a separate card if wanted.

### Not code (place 3 of 3: installer size)

Unchanged: waits for real sizes from 124.
