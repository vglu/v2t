# 0014. Interface model: one record, summary is an optional part of it

Status: accepted (card 200, redesign 3.x). The owner approved the eight forks on 2026-12-21
(`.scratch/v2t-3.0/owner-decisions.md`, block "2026-12-21 — редизайн интерфейса 3.x"). Supersedes the
informal interface vocabulary; does not change the queue model of ADR 0001 or the record store of
ADR 0010.

## Context

The owner found the 3.0 interface confusing ("херня какая-то с интерфейсом"). A deep design pass
(2026-12-21) found the confusion is conceptual, not cosmetic:

- One decision — "do I want a summary?" — is made by two different controls: a radio on the add
  screen and a "Краткое содержание" chip in the "Format" row. The chip changes the radio, the radio
  does not change the chip.
- One function has four names: «Итоги» (radio), «Краткое содержание» (chip), «Сделать итоги»,
  «Brief»/«FDD».
- The word «запись» means both the media the user brings and the row in the list.
- There are three different "delete/remove" verbs for three different objects.
- Controls are placed against their frequency of use: rare actions (interface language, storage
  chips, bulk clear) sit in the most visible places, while frequent ones (returning to a record,
  speakers for the meeting user, remembering the mode) are hard to reach.

The approved layout is prototype **C** (left feed of records + a radio inside the add screen), chosen
by the owner on 2026-12-03. The rejected variant was **A-tabs** (scenario tabs in a top bar + a
"Queue" strip). The shipped 3.0.0 code implements C; the release/README screenshots were drawn from
the rejected A-tabs and will be reshot (card 218), not the code changed to match them.

## Decision

### Entities and vocabulary

- **Source** — what the user brings: "видео или звук" / "ссылка" / "файл" / "папка". The word
  «запись» is **not** used for the source.
- **Record** (запись) — a row in the feed: one source and everything produced from it. It holds a
  **Text**, optional **Summary**, a **Player sound**, and **Key frames** (on request).
- **Text** (текст) — always present on a finished record; the single source of truth (timed phrases,
  speakers, edits, versions — ADR 0010). The words «расшифровка»/«транскрипт» are not shown to the
  user.
- **Summary** (итоги) — an **optional derived result** of a record: short points, tasks, decisions,
  open questions. It is a super-set of Text: the pipeline makes Text first, then Summary; Summary can
  be made later from a finished Text. It is **not** a separate kind of record. The words «Краткое
  содержание», «Brief» are not used on primary surfaces; FDD is a document type that lives in Settings.
- **Player sound** (звук для плеера) — the audio kept for the player and speakers.
- **Key frames** (ключевые кадры) — video frames, on request.
- **Result files** (файлы результата) — what the program wrote to the result folder: `.txt` always,
  the rest per the "what to save" setting. A copy as of the moment; later edits do not reach the file
  until the user presses "Обновить файл".
- **Service** (сервис) — where processing happens: "на этом компьютере" or "в интернете: <name>".
  Two roles: recognition service and summary service.
- **Component** (компонент) — an installable part (ffmpeg, yt-dlp, model, speakers module). On the
  main screen the words ffmpeg / yt-dlp / model are not shown; the user is told "нужно установить
  компонент".

### Summary is chosen by one remembered radio (owner decision 1)

"Do I want a summary?" is one control: a radio «Получить текст» / «Итоги созвано» on the add screen.
The choice is **remembered between runs** (a person is almost always in one mode). The
"Краткое содержание" chip leaves the "Format" row; the radio replaces it. This is a feature
replacement allowed by the owner's "replacement works before removal" rule.

### State model and verbs

A record's life: **Подготовлено** → **В очереди** → **В работе** (stages Скачивание /
Распознавание / Итоги) → **Готово**; plus **Нужно внимание** (error or stopped) and **Нет речи**.
Summary is an orthogonal flag of a finished record: none / in progress / ready / incomplete / failed
(with reason) / awaiting consent.

Verbs (fixed):

| Verb | Meaning |
|---|---|
| Получить текст | start a prepared record |
| Повторить | the same step again after an error |
| Продолжить | after a stop, from where it stopped |
| Расшифровать заново | a finished Text from scratch (old file stays) |
| Сделать итоги / Сделать итоги заново | make / remake the summary |

Not used: «Сделать заново» (ambiguous), «Убрать» (one verb «Удалить» for a record).

### Frame

Left column: app name, "Новая запись", the feed, then "Компоненты" / "Настройки" / "Справка" at the
bottom. **No top bar.** Interface language moves to Settings → Appearance; the log ("Подробности")
moves to Help → Diagnostics. The global readiness banner is replaced by a state line in the add
screen's footer plus a mark on the "Компоненты" item.

Width: ≥1100 px feed 240 px always; 760–1099 px feed 200 px and the record in one column (owner
decision 8); <760 px the feed is a slide-over sheet.

## Owner decisions that shape this model

1. Summary — one remembered radio; chip removed. 2. "Только добавить" button **kept**. 3. «запись»
split from «видео или звук». 4. Three stop buttons **kept**. 5. Feed search by name, plainly
labelled (the D365 quick-filter ban does not apply to v2t's own UI). 6. Speakers in "Итоги" mode
detected automatically, with rename. 7. "Открыть текстовый файл" **kept** as its own button. 8.
Medium window narrows the feed, does not collapse it.

## Consequences

- One control, one word, one verb per concept; `GLOSSARY.md` carries the vocabulary and the 8 locales
  follow it (card 203).
- Summary as an optional part of one record (not a separate record kind) confirms layout C over
  A-tabs: there is one record, its summary is an optional tab/section, so a left feed that is always
  visible beats a bottom "Queue" strip for returning to records.
- The add-screen radio only lives on the add screen; a person who wants a summary for an already
  finished record reaches it through the record's "⋯" or an "Итоги" tab (cards 206, 212).
- Remembering the mode needs one preferences source (card 202), not the current split between the
  chip (`localStorage`) and the radio (`generateBrief`).
- This ADR is the reference for the whole 200+ redesign block; screen layouts are in
  `.scratch/v2t-3.0/redesign-3x.md` and the individual cards.

## Not decided here

- Whether the summary pipeline uses speaker names (card 214 verifies before wiring owner decision 6).
- Consolidating the three send-consent surfaces (card 207 reads the consent modules first).
- Whether `copyWithTimestamps` is read anywhere in Rust beyond storage (card 202).
