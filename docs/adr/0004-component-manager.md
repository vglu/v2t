# 0004. Component manager: one deep module, two seams

Status: accepted (card 111). The screen is card 115, the manifest contents card 112, models 113.
The old loaders (`tool_download.rs`, `deps.rs`) keep working; the manager sits beside them and is
joined through one place, `components::ComponentManager::resolve`. Removing the old ones is later.

## Interface (all that other code may use)

```
statuses(hints)            -> [ComponentStatus]       offline: manifest vs. what is stored
check(name, hints)         -> ComponentStatus
update(name, cancel)       -> ComponentStatus | error  download, verify, unpack, test-run, switch
update_all(cancel)         -> [(name, result)]         one after another; one failure stops nothing
rollback(name)             -> ComponentStatus | error  current <-> previous
resolve(name, hints)       -> Resolved?                the file to run, which source, which version
busy_guard(name)           -> BusyGuard                held by a running job; update/rollback say "busy"
```

Everything else is inside: manifest (`Manifest`, `ComponentEntry`), storage
(`components/<name>/<version>/` and `components/<name>/pointer.json` = current + previous),
download, SHA-256 check, unpack, test run, switch. No other module sees these.

The window passes only a component **name**. Paths and URLs come from the manifest embedded in the
app and from saved settings, read on the Rust side (card 63 trust boundaries).

## Update steps (any error before the last one leaves the current version and the pointer untouched)

1. New empty temp folder under `components/.tmp/` (removed on every exit).
2. Download with a size limit (the manifest size) and cancel. A short body is an error.
3. SHA-256 of the file **before** anything is unpacked or run.
4. Unpack into the temp folder. Every path is checked: no `..`, no absolute path, no drive or
   stream colon, no links. All files named in the manifest must exist.
5. Move the folder to `components/<name>/<version>/`.
6. Test run (`probe_args`, timeout, killed on timeout) of the new files, **before** the switch.
7. Cancel is checked; then the pointer is written to a temp file and renamed over `pointer.json`
   (atomic). Old versions beyond current + previous are removed only after this.

Rollback is the pointer swap. After it the former current is the "previous", so one is always kept.
A component that a running job holds (`BusyGuard`) is not switched or rolled back.

## Choosing the file to run

Manual path from settings, always, if the file exists > the newer of (downloaded, bundled with the
app; a tie goes to bundled) > an old file in `v2t/bin` (version unknown). Versions come from the
manifest (the stored version folder, `bundled_version`), never from `--version`.

## Seams

- `Fetch` (network): the real `HttpFetch` (reqwest; https, or http to loopback only). Tests run the
  real one against a local server on `127.0.0.1:0`; no external network.
- `Launch` (starting a process): the real one spawns with a timeout. Tests use a fake that also
  records the pointer content at the moment of the test run.
- The file system is a plain root directory; tests give it a temp folder.

## Manifest rules (a build error, not a runtime surprise)

Every entry: a non-empty 64-hex SHA-256, a fixed URL (no `latest`), size > 0, safe relative file
names, `entry` among `files`. A test parses `components.manifest.json` from the sources and fails
on any breach; the embedded manifest is parsed with the same rules at start.

## Considered

Free functions per step: rejected, each caller would have to know the order (check before unpack,
probe before switch). A trait per step: rejected, only the network and the process need a seam.
