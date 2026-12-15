# 0004. Component manager: one deep module, two seams

Status: accepted (card 111, hardened in round 2). The screen is card 115, the manifest contents
card 112, models 113. The old loaders (`tool_download.rs`, `deps.rs`) keep working; the manager sits
beside them and is joined through one place, `components::ComponentManager::resolve`. Removing the
old ones is later.

## Interface (all that other code may use)

```
statuses()                 -> [ComponentStatus]       offline: manifest vs. what is stored (async)
check(name)                -> ComponentStatus | error  a damaged pointer is an error (async)
update(name, cancel)       -> ComponentStatus | error  download, verify, unpack, test-run, switch
update_all(cancel)         -> [(name, result)]         one after another; one failure stops nothing
rollback(name)             -> ComponentStatus | error  current <-> previous (async)
remove(name)               -> ComponentStatus | error  delete the stored versions (card 156)
resolve(name)              -> Resolved?                the file to run, which source, which version
busy_guard(name)           -> BusyGuard | Busy         held by a running job
Operations::begin/cancel   one cancel token per operation, found by the component name
```

Everything else is inside: manifest (`Manifest`, `ComponentEntry`), storage
(`components/<name>/<version>/` and `components/<name>/pointer.json` = format version + current +
previous), download, SHA-256 check, unpack, test run, switch. No other module sees these.

The window passes only a component **name** (`components_update`, `components_update_all`,
`components_cancel`, `components_rollback`, `components_check`, `components_remove`). Paths and URLs come from the
manifest embedded in the app and from saved settings, read on the Rust side (card 63 trust
boundaries). Unreadable settings are an error the window sees ("settings unreadable"), not "no
manual paths". `check` does not tell whether a file exists at a manual path: the status only says
`manual` when a path is set; whether the file is there is judged inside `resolve`, for real use.

All heavy file work (unpack, rename, remove, pointer write with `sync_all`, prune) runs in
`spawn_blocking`; the commands are async.

## Update steps (any error before the last one leaves the current version and the pointer untouched)

0. Orphaned `components/.tmp/dl-*` of earlier runs are removed (see below).
1. New empty temp folder `components/.tmp/dl-<pid>-<n>`; removed on every exit of the update.
2. Download with a size limit (the manifest size, counted on the stream, so a body without
   `Content-Length` is stopped too) and cancel. A short body is an error. https only; a redirect to
   anything else is refused. Plain http to loopback exists only in tests (`HttpFetch::for_tests`).
3. SHA-256 of the file **before** anything is unpacked or run (a wrong sum is reported even for a
   hostile archive).
4. Unpack into the temp folder. Every path is checked: no `..`, no absolute or UNC path, no drive or
   stream colon, no Windows device names (`CON`, `COM1`, `COM¹`, `CONIN$` ...), no links. All files
   named in the manifest must exist. Unix modes: only files named in the manifest may be executable
   (the entry always is); all others 0o644.
5. Move the folder to `components/<name>/<version>/`. A folder of the same version is first set
   aside as `components/<name>/.displaced-<version>` and put back if anything below fails. If it
   cannot be put back, the error says where it is and it is not deleted.
6. Test run (`probe_args`, never empty; 20 s; the working directory is the version folder) of the
   new files, **before** the switch. On a timeout the whole process tree is killed.
7. Cancel is checked after every stage (download, unpack, place, test run) and again before the
   switch; the exclusive hold is re-checked; then the pointer is written to a temp file and renamed
   over `pointer.json` (atomic, `rename` is tried up to three times with 100/200 ms pauses). Old
   versions beyond current + previous are removed only after this, and not at all when the old
   pointer was damaged.

Reinstalling the current version (its file was gone) keeps the previous one.

Rollback is the pointer swap. After it the former current is the "previous", so one is always kept.

## Parts and tar.bz2 (card 156)

A component may consist of several downloads: the entry's own and `parts` (URL, size, SHA-256,
archive kind, files), all unpacked into one version folder. Every SHA-256 is checked before
anything is unpacked. `size` shown and the free-space estimate are totals. From a `tarbz2` only the
files named in the manifest are written, named from below the archive's top folder (that folder is
not kept: the path stays under the Windows limit; all files taken must lie in the same one); a named entry that is not a plain file refuses the
archive. The speakers component is the program from the sherpa-onnx release, the segmentation
model (tar.bz2) and the voice model (one file).

`remove` refuses a component that came with the installer; it takes the same exclusive hold as an update, deletes the pointer first, then the folder.
The screen offers it for components that are not in the installer (`optional`). Such a component
is never part of "download what is needed".

## Busy: one rule

**While an update or rollback runs, nobody can take the component** (`busy_guard` is refused with
"busy"), and **an update or rollback starts only when nobody holds it**. A second update or rollback
of the same component is "busy" too. So a switch never happens under a running job, and the check
is repeated right before the pointer is written (and before prune).

For a job: **first `busy_guard`, then `resolve`**, and keep the guard until the job ends.
Resolving first leaves a gap in which an update may switch the file away.

## Cancel

One token per operation, not the app-wide one. `Operations::begin(app_token, names)` makes a child
token of the app token (leaving the app cancels everything) and registers it under the names;
`components_cancel(name)` cancels the operation that holds the name. `update_all` registers one
token under every component of the manifest, so cancelling any of them stops the running component
and all after it. One operation per name at a time.

## Orphaned temp folders

A crash or a killed process leaves `components/.tmp/dl-<pid>-<n>`. It is removed "on exit of the
update, and at the next start" of the app and at the start of every update: a folder is removed when
it is `dl-*` and not of this process (a folder of this process may be an update of another component
that runs right now). The temp folder is not a `TempDir` that deletes in `Drop`: the update removes
it itself, in `spawn_blocking`.

## Choosing the file to run

Manual path from settings, always, if the file exists > the newer of (downloaded, bundled with the
app; a tie goes to bundled) > an old file in `v2t/bin` (version unknown). Versions come from the
manifest (the stored version folder, `bundled_version`), never from `--version`.

Card 115 joined the pipeline to the store in one place: after the manual path,
`deps::resolve_tool_path` asks `components::pipeline_tool`, which applies the same rule and the same
hints (`hints_for`) as the screen. A file next to the program counts as bundled only when the
manifest names its `bundled_version`; without it, it is an old file of unknown version, as are files
in `<program>/bin` and `v2t/bin`. yt-dlp is given the Deno chosen the same way when the setting names
no runtime. Jobs do **not** hold `busy_guard` yet:
the window refuses an update or a roll back while its own queue works, and the version a job runs
stays on disk as the previous one. A job started over REST is not seen by the window.

Free space is checked before a download (three times the archive size for a zip: an estimate).

## Seams

- `Fetch` (network): the real `HttpFetch` (reqwest; https only). Tests run the real one against a
  local server on `127.0.0.1:0`; for that only, `HttpFetch::for_tests()` also allows plain http to
  loopback (`#[cfg(test)]`, not in a release build). No external network in tests.
- `Launch` (starting a process): the real one spawns in the given folder with a timeout and kills
  the tree (`process_kill`). Tests use a fake that also records the pointer content and the folder
  at the moment of the test run.
- `with_checkpoint` (`#[cfg(test)]`): a test may step in after each stage, for example to cancel
  at exactly that point.
- The file system is a plain root directory; tests give it a temp folder.

## Manifest rules (a build error, not a runtime surprise)

Every entry: a non-empty 64-hex SHA-256, a fixed URL (no `latest`), https, size > 0, safe relative
file names, `entry` among `files`, **non-empty `probe_args`** (the test run needs arguments that make
the tool exit by itself; for yt-dlp card 112 uses `--ignore-config --version`). A test parses
`components.manifest.json` from the sources and fails on any breach; the embedded manifest is parsed
with the same rules at start.

The manifest holds the Windows x64 entries of card 112 (yt-dlp, Deno, ffmpeg LGPL); it has no
platform field, and macOS entries are added in card 124 (see ADR 0005). The test reads the real
file and checks every entry.

## Residual risks (known, accepted)

- **The manifest is not signed.** It is embedded in the binary; the SHA-256 sums pinned in it are
  the only trust anchor. Whoever can change the app can change the manifest; a compromised release
  host cannot, because the sum is checked before anything is unpacked or run.
- **A crash between setting a same-version folder aside and putting it back** leaves
  `.displaced-<version>`. The next update of that version puts it back when the version folder is
  missing, and stops with an error naming the folder when both exist. Nothing is deleted silently.
- The test run executes the new files before the switch; that is the point of the test, and the
  sum was checked first, but a tool that is wrong in a way `--version` does not show is not caught.
- On Linux the timeout kills the first process of a test run (the tree kill of `process_kill` is
  complete on Windows and macOS only); not exercised in tests here.

## Considered

Free functions per step: rejected, each caller would have to know the order (check before unpack,
probe before switch). A trait per step: rejected, only the network and the process need a seam.
