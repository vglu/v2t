# v2t REST API

Current for v2t 3.0.4 (2027-01-02). [Русская версия](API.md) (longer, with the history of changes since 2.x).

A local HTTP server inside the running v2t app. Use it from a script, another service or an AI agent to turn a file or a link into text. When v2t is closed, the server is not there.

- Base address: `http://127.0.0.1:8788` (the port can be changed in Settings).
- Listens on `127.0.0.1` only, no TLS, no CORS.
- Swagger UI: `/v1/docs`. OpenAPI JSON: `/v1/openapi.json`. Both need no token.

## Enable it

1. In v2t open **Settings → Show advanced settings → For developers → REST API**.
2. Switch on **Enable REST API server**. The server starts at once.
3. Press **Copy** next to **Access token**. Send it as `Authorization: Bearer <token>`.

The token is kept in the operating-system credential store, not in `settings.json`.

**The token is a password.** A request may name any file and any results folder ([ADR 0015](adr/0015-rest-takes-the-named-path.md)): a program that has the token can get the text of any audio, video, image or document you can read, and can write results wherever you can write, network shares included.

## Quick start

PowerShell (Windows PowerShell 5.1 or PowerShell 7). The body is sent as UTF-8 bytes so that non-Latin paths survive 5.1.

```powershell
$base = "http://127.0.0.1:8788"
$h = @{ Authorization = "Bearer $env:V2T_TOKEN" }
$body = @{
  source  = "C:\media\talk.mp4"
  options = @{ outputDir = "C:\media\out"; language = "en" }
} | ConvertTo-Json

$job = Invoke-RestMethod "$base/v1/jobs" -Method Post -Headers $h `
  -ContentType "application/json; charset=utf-8" `
  -Body ([Text.Encoding]::UTF8.GetBytes($body))

do {
  Start-Sleep -Seconds 3
  $state = Invoke-RestMethod "$base/v1/jobs/$($job.jobId)" -Headers $h
  "$($state.status) $($state.progress.message)"
} while ($state.status -in "queued", "running")

if ($state.status -eq "done") {
  Invoke-RestMethod "$base/v1/jobs/$($job.jobId)/transcript" -Headers $h
} else {
  $state.error
}
```

curl (bash):

```bash
BASE=http://127.0.0.1:8788
AUTH="Authorization: Bearer $V2T_TOKEN"

curl $BASE/v1/health

curl -X POST $BASE/v1/jobs -H "$AUTH" -H "Content-Type: application/json" \
  -d '{"source":"https://www.youtube.com/watch?v=dQw4w9WgXcQ","options":{"outputDir":"/tmp/v2t-out"}}'

# use the jobId from the answer
curl -H "$AUTH" $BASE/v1/jobs/api-...
curl -H "$AUTH" $BASE/v1/jobs/api-.../transcript
curl -X POST -H "$AUTH" $BASE/v1/jobs/api-.../cancel
curl -N -H "$AUTH" $BASE/v1/jobs/api-.../events
```

## Endpoints

| Method | Path | Purpose |
|---|---|---|
| `GET` | `/v1/health` | `{"ok":true,"version":"3.0.4"}`, no token |
| `POST` | `/v1/jobs` | Submit a job, answers `202` |
| `GET` | `/v1/jobs/{id}` | State and progress |
| `GET` | `/v1/jobs/{id}/transcript` | The text, when `done` |
| `GET` | `/v1/jobs/{id}/events` | Live updates (Server-Sent Events) |
| `POST` | `/v1/jobs/{id}/cancel` | Cancel a queued or running job |
| `POST` | `/v1/batches` | Submit up to 1000 jobs |
| `GET` | `/v1/batches/{id}` | Counts for a batch |

At most **2 jobs run at the same time**; the others wait.

## POST /v1/jobs

```json
{
  "source": "https://example.com/talk.mp3",
  "sourceKind": "auto",
  "displayLabel": "My talk",
  "options": {
    "outputDir": "D:/work/transcripts",
    "language": "en",
    "transcriptionMode": "localWhisper",
    "whisperModel": "small"
  },
  "callback": { "url": "http://127.0.0.1:9000/v2t", "secret": "shared-secret" }
}
```

Only `source` is required. Everything left out follows the settings of the app.

| Field | Meaning |
|---|---|
| `source` | An `http(s)` link, or a path to a local or network file |
| `sourceKind` | `url`, `file` or `auto` (default: `url` if it starts like an `http(s)` link) |
| `displayLabel` | Label used in the output file name template; default is `source` |
| `options.outputDir` | Results folder. Required if the settings have none |
| `options.language` | Language code of the speech (`en`, `ru`, `uk`, …) |
| `options.transcriptionMode` | `localWhisper` or `httpApi`. `browserWhisper` is refused |
| `options.whisperModel` | Model id (`tiny`, `base`, `small`, `large-v3-turbo-q8_0`, …) |
| `options.exportWebVtt` | Also write a `.vtt` file |
| `options.labelSpeakers` | Old speaker markers (tinydiarize, English); kept until 4.0. `true` also switches WebVTT on |
| `callback` | Webhook, see below |

Paths: give a full path (a relative one is read from the working folder of the app). Refused with `400`: `..`, `file:` URLs, device paths, `name:stream`, names ending in a dot or a space (Windows). A link starting with `-` is refused.

Answer:

```json
{ "jobId": "api-9c1a...", "status": "queued", "location": "/v1/jobs/api-9c1a..." }
```

A `notes` array is added when the server has something to say about the request (for example that WebVTT is on because of `labelSpeakers`).

### The first job downloads what is missing

A job that lacks a component or a speech model downloads it first (pinned address, size and SHA-256) and then runs. There is no need to prepare anything.

- What it may fetch: `ffmpeg`; for a link `yt-dlp` and Deno; for local recognition `whisper-cli`, the Vulkan build if that acceleration is chosen, the chosen model and a small speech-finding model (Silero VAD). The first job can download more than 1 GB.
- Meanwhile `status` is `running` and `progress.phase` is `download`.
- Paths you set in the app are not replaced.
- If a required download fails, the job is `failed` with `Could not download <what>: <reason>`. Deno, the Vulkan build and Silero VAD are optional: the job goes on without them. `cancel` also stops a download.
- A damaged model file is not replaced on its own: the job fails with a checksum error.

On macOS these downloads were never tried.

### Sending data outside

A new installation recognises speech on this computer. If the saved settings (or `transcriptionMode`) use an online service, Gemini for pictures, or a summary after recognition, a REST job sends the data accordingly. The permission window of the app is **not** shown for REST jobs.

## GET /v1/jobs

Every job the app knows, oldest first, including those restored after a restart:

```json
{ "jobs": [ { "id": "api-9c1a...", "status": "queued", "displayLabel": "talk.mp3", "...": "..." } ] }
```

Each element is the object of `GET /v1/jobs/{id}`. There are no filters and no pages.

## Jobs in the app window

REST jobs stand in the list of records of the window, marked "API", also those submitted before the window was opened; a batch is one row with a common count. While some are not finished, a line above the list says how many are in work, waiting and done. A job can be stopped from the window (the client sees `cancelled`) and removed from the list (only from the window: `GET /v1/jobs` still returns it). It cannot be repeated, continued or summarised from the window. A job cancelled while it waits becomes `cancelled` at once.

## GET /v1/jobs/{id}

```json
{
  "id": "api-9c1a...",
  "status": "running",
  "createdAt": "2026-12-28T12:34:56Z",
  "updatedAt": "2026-12-28T12:35:02Z",
  "source": "https://example.com/talk.mp3",
  "sourceKind": "url",
  "displayLabel": "Monday call",
  "progress": { "phase": "transcribe", "message": "...", "subtaskPercent": 45 }
}
```

`status`: `queued`, `running`, `done`, `failed`, `cancelled`, `interrupted` (v2t stopped while the job was in work; submit it again). Jobs are kept across restarts.

`displayLabel` is the field of the request, or `source` when it was not given; jobs of an earlier version lack it.

Fields with no value are **left out**: `progress`, `transcriptPath`, `error`, `files`, `batchId`, `callback` (only its `url`, never the secret), `reasons` (settings the job does not follow as asked; also `{"field":"audio","requested":2373,"effective":82,"reasonCode":"audioShorterThanHeader"}`: the file holds less sound than its header states, by more than 2% and 30 s, usually an incomplete download; for a file with a video or several sound tracks, only when ffmpeg reports that the file breaks off. Both values are seconds; the job transcribes what there is).

`files` lists what was written so far: `[{"kind":"text","path":"..."}]`, with `kind` one of `text`, `subtitles`, `info`, `audio`, `video`, `brief`.

**Do not build the file name yourself; read `transcriptPath`.** A file of another source is never overwritten: the result gets `name (2).txt`. A repeated job for the same source can finish at once with the existing result, even if the language or model differ. To force a new run, use another `outputDir`. With several audio tracks, `transcriptPath` is the last one; all are in `files`.

## GET /v1/jobs/{id}/transcript

Answers `text/plain; charset=utf-8`. With `?format=json`: `{"transcriptPath":"...","text":"...","files":[...]}`.

## Events (SSE)

```
event: snapshot
data: {"kind":"snapshot","id":"api-...","status":"running",...}

event: terminal
data: {"kind":"terminal"}
```

The current state comes first, then each change; after `terminal` the stream closes. A comment line keeps it alive every 15 s.

## Batches

```json
{
  "items": [
    { "source": "https://example.com/a.mp3" },
    { "source": "https://example.com/b.mp3", "options": { "language": "ru" } }
  ],
  "defaults": { "options": { "outputDir": "D:/work/batch", "language": "en" } }
}
```

Each item has the shape of a single job; fields of an item win over `defaults` (`options`, `callback`). The answer is `{"batchId":"batch-...","jobIds":[...],"location":"/v1/batches/batch-..."}`. If any item is invalid, the whole batch is refused with `400`.

`GET /v1/batches/{id}` gives `id`, `createdAt`, `total`, `queued`, `running`, `done`, `failed`, `cancelled`, `jobIds`. `interrupted` jobs are counted in `failed`.

## Webhook

With `callback.url`, v2t sends one POST when the job ends.

- Allowed: `http` or `https` to `localhost`, `127.0.0.1` or `::1`; other hosts only if listed in **Settings → For developers → REST API** (exact names, one per line). Anything else is refused with `400` at submit time.
- Redirects are not followed and no system proxy is used. A listed name must not resolve to this computer or a link-local address.
- Headers: `X-V2T-Event` (`job.completed`, `job.failed`, `job.cancelled`), `X-V2T-Delivery-Id`, and, if `secret` is set, `X-V2T-Signature` (hex HMAC-SHA256 of the body).
- Up to 3 attempts (pauses about 0.5 s and 1 s); `4xx` is not retried. A final failure is only written to the session log. Poll the job if the result matters.

```json
{ "event": "job.completed", "jobId": "api-...", "data": { "status": "done", "transcriptPath": "...", "summary": "Saved: ..." } }
```

For `job.failed` and `job.cancelled`, `data` has `status` and `error`.

## Errors

Errors are JSON `{"error":"<text>"}`, except where noted.

| Code | When |
|---|---|
| `400` | Empty `source`, bad `sourceKind`, `browserWhisper`, no `outputDir` anywhere, refused path or `callback.url`, empty or too large batch |
| `401` | `Missing or invalid Authorization: Bearer <token>` |
| `404` | `Unknown job: <id>`, `Unknown batch: <id>`, or cancel of a job that is not active. An unknown address answers `404` with an empty body |
| `405` | Wrong method |
| `409` | Transcript asked for a job that is not `done` |
| `413` | Body over 2 MB |
| `415` / `422` / `400` | Body without `Content-Type: application/json`, with missing fields, or with broken JSON: plain text, checked before the token |
| `500` | Settings or the transcript file cannot be read |
| `503` | The server has no token, or has been stopped |

A successful cancel answers `202` `{"cancelled":true}`.
