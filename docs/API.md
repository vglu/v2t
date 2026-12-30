# v2t REST API

[English version](API.en.md)

Локальный HTTP-сервер для интеграции с внешними сервисами. Запускается **внутри запущенного приложения v2t**, слушает только на `127.0.0.1`. Когда v2t закрыт — сервер недоступен.

> **Назначение:** один внутренний потребитель (другой ваш сервис) ставит задачи на транскрибацию по URL или локальному файлу, опрашивает статус и/или получает webhook по завершении.

## Безопасность

- **Bind:** строго `127.0.0.1` (loopback). Никакого `0.0.0.0`, никакого LAN-доступа.
- **Auth:** один статический Bearer-токен в заголовке `Authorization: Bearer <token>`.
- **Хранение токена:** в хранилище секретов ОС (Windows Credential Manager, macOS Keychain), не в `settings.json`.
- **Webhook:** только на этот компьютер или на хосты из списка в настройках (см. «Webhook»).
- **Файлы и папки:** любой путь (см. «Пути в запросе»).
- **Секрет webhook** хранится только в памяти и в базу задач не пишется. Секреты, записанные прежними версиями, стираются из базы при её открытии.
- **Без TLS:** loopback не нуждается; внешним сервисам ходить через ваш собственный backend, не напрямую.

---

## Что изменилось с 2.x

Поведение API сохранено: пути, методы, формы тел и коды остались теми же. Исключения — закрытие дыр безопасности и перечисленное ниже. Каждый пункт подробнее описан в своём разделе.

**Закрытие дыр безопасности (недопустимые запросы отклоняются):**

1. **Токен** хранится в хранилище секретов ОС, а не в `settings.json` (см. «Включение сервера»). Клиент, читавший токен из файла, берёт его из окна приложения.
2. **Пути:** принимается любой путь без `..` (см. «Пути в запросе»).
3. **Webhook** уходит только на этот компьютер или на хосты из списка; секрет webhook не пишется в базу и не возвращается в записи задачи (`callback` содержит только `url`) (см. «Webhook»).
4. **Источник, похожий на параметр:** при `sourceKind` `url` ссылка, начинающаяся с `-`, отклоняется: `400`, `source is not a URL: a link must not start with '-'`. Любой источник передаётся yt-dlp после `--`.
5. Ключ Gemini не попадает в тексты ошибок.

**Согласованные видимые изменения:**

6. **Имена результатов:** REST не перезаписывает файл другого источника, а берёт следующее свободное имя (`meeting (2).txt`). Берите имя из ответа (`transcriptPath`) (см. «Имена результатов»).
7. **Новая установка** (если `settings.json` на компьютере не было) начинается с локального распознавания. Запрос без `options.transcriptionMode` идёт в локальный whisper, а не в онлайн-сервис (см. «Включение сервера»). Чего не хватает (`whisper-cli`, модель, `ffmpeg`, `yt-dlp`), первая задача скачивает сама (см. «Скачивание недостающего»).
8. **Cookies браузера** читаются только при явном выборе в настройках; прежнее «авто» теперь «не выбрано» (см. «Включение сервера»).
9. **Новые необязательные поля** (старые клиенты их могут игнорировать): `notes` в ответе приёма, `files` и `reasons` в записи задачи, `?format=json` у `/transcript` (см. соответствующие разделы).

**Жизненный цикл задач (проверено эталонными тестами):**

10. Поток событий (SSE) завершённой или прерванной задачи отдаёт `snapshot`, затем `terminal` и закрывается; он не «висит».
11. Webhook приходит и для задачи, отменённой в очереди, и для задач пакета, который был отклонён целиком (они помечены `cancelled`).
12. Доставка webhook не занимает место из двух параллельных запусков.

**Прочее:**

13. **Swagger UI поставляется вместе с программой** (раньше сборка скачивала его из интернета). Адреса `/v1/docs` и `/v1/openapi.json` не изменились.
14. yt-dlp по умолчанию не читает свои файлы настроек (config), если это не включено в настройках; это действует и для задач REST.

**Не изменилось:** режим распознавания `browserWhisper` по-прежнему отклоняется для явного запроса (`400`), значение в перечислении осталось. Режим «Внутри приложения» в 3.0 ещё есть в окне; когда его уберут, сохранённые настройки с ним будут переводиться на локальный, и запрос без `transcriptionMode` при такой настройке начнёт приниматься — это будет записано здесь.

---

## Включение сервера

1. Откройте `settings.json` (см. путь ниже) или используйте UI.

2. Добавьте/измените секцию:
   ```json
   "apiServer": {
     "enabled": true,
     "port": 8788,
     "bearerToken": "",
     "webhookAllowedHosts": []
   }
   ```
   Оставьте `bearerToken` пустым — токен сгенерируется автоматически при первом запуске (32 байта в hex) и попадёт в хранилище секретов ОС.

3. Перезапустите v2t **или** из фронта вызовите команду `api_server_apply` — она перечитает настройки и поднимет/перезапустит сервер.

4. Узнайте токен в окне приложения: Настройки → **Показать расширенные настройки** → группа **Для разработчиков** (en: *For developers*) → **REST API** → **Show** / **Copy** (команда `get_api_server_info` вернёт `{ enabled, running, port, bearerToken, baseUrl }`). Там же токен перегенерируется. В session log сам токен не пишется.

> **Изменение поведения.** Раньше токен лежал открытым текстом в `settings.json`, и его можно было читать оттуда. Теперь он хранится в хранилище секретов ОС: при первом запуске новой версии прежний токен переносится туда и удаляется из файла (только после того, как запись подтверждена чтением; иначе остаётся в файле). Значение токена не меняется. Клиенты, читавшие его из `settings.json`, должны получить его из окна приложения. Токен, вписанный в `settings.json` руками, принимается, только если в хранилище токена ещё нет; иначе действует токен из хранилища, а вписанный стирается из файла. То же после отката на старую версию и повторного обновления: токен, созданный старой версией, заменяется сохранённым в хранилище. Если хранилище не отвечает и токена нет в файле, сервер не запускается и новый токен не создаётся.

Путь к `settings.json`:
- **Windows:** `%APPDATA%\com.v2t.app\settings.json` (точное имя bundle id см. в `src-tauri/tauri.conf.json`)
- **macOS:** `~/Library/Application Support/com.v2t.app/settings.json`

> **Изменение поведения для новой установки (3.0).** Если `settings.json` на этом компьютере не было, настройки начинаются с локального распознавания (`localWhisper`, модель `large-v3-turbo`) и папки результатов `Документы/v2t`. Запрос без `options.transcriptionMode` идёт в локальный whisper, а не в онлайн-сервис. Всё, чего не хватает для локального распознавания, скачивает первая задача (см. «Скачивание недостающего»). Существующий файл настроек 2.x читается как раньше, его значения не меняются.
>
> Перед первой записью в новом формате (поле `schemaVersion`) прежний файл копируется в `settings.json.pre-3.0` рядом с ним; копия не перезаписывается, ключи из неё убираются так же, как из самого файла.

> **Изменение поведения: cookies браузера (3.0).** Cookies читаются, только когда браузер выбран в настройках явно (`cookiesFromBrowser`, при необходимости `cookiesProfile`). Раньше по умолчанию (`auto`, в том числе в файле без этого поля) на Windows без вопроса читался Firefox — это касалось и задач REST. Теперь `auto` считается «не выбрано» и становится `none`; ссылкам, которым нужен вход, потребуется выбрать браузер. Причина отказа стоит в тексте ошибки задачи в квадратных скобках: `[botCheck]` (YouTube просит подтвердить, что это не бот), `[rateLimited]` (429). Пути к cookies из вывода yt-dlp вырезаются.

---

## Пути в запросе

Названный в запросе путь разрешён ([ADR 0015](adr/0015-rest-takes-the-named-path.md)): `source` может быть любым файлом на этом компьютере или в сети, `options.outputDir` — любой папкой. Списка разрешённых папок нет.

- Лучше передавать полный путь: относительный считается от рабочей папки приложения. Отклоняются (`400`): `..`, `file:`-ссылки, пути устройств (`\\.\`, `\\?\GLOBALROOT\…`), потоки `имя:поток`, имена с точкой или пробелом на конце (Windows).
- Сервер слушает только `127.0.0.1` и требует токен. **Токен — это пароль:** программа с ним получит текст любого файла, который можете прочитать вы, и запишет результат туда, куда можете писать вы.

## Swagger UI

Откройте в браузере: **http://127.0.0.1:8788/v1/docs** (без косой черты в конце сервер отвечает `303` на `/v1/docs/`). Swagger UI **поставляется вместе с программой**: сборка берёт его из закреплённого пакета с контрольной суммой, а не скачивает из интернета.

Кликните **Authorize** в правом верхнем углу, вставьте Bearer-токен — после этого "Try it out" будет дёргать реальные эндпоинты. OpenAPI 3.1 JSON отдаётся отдельно по `/v1/openapi.json` (удобно для генерации клиентов через `openapi-generator-cli`, `openapi-typescript`, и т.п.).

И UI, и JSON-спека отдаются **без auth** — это discovery; ничего секретного в схеме нет. Auth требуется для самих вызовов через UI.

## Эндпоинты

Все ответы — JSON, если не указано иное. Кроме `/v1/health`, `/v1/docs` и `/v1/openapi.json`, все требуют `Authorization: Bearer <token>`.

| Метод | Путь | Назначение |
|---|---|---|
| `GET` | `/v1/health` | Liveness check (без auth) |
| `GET` | `/v1/docs` | **Swagger UI** (без auth) |
| `GET` | `/v1/openapi.json` | OpenAPI 3.1 спецификация (без auth) |
| `POST` | `/v1/jobs` | Поставить одиночную задачу |
| `GET` | `/v1/jobs` | Список всех задач |
| `GET` | `/v1/jobs/{id}` | Статус и прогресс задачи |
| `GET` | `/v1/jobs/{id}/transcript` | Текст транскрипта (когда `done`) |
| `GET` | `/v1/jobs/{id}/events` | SSE-стрим прогресса (`text/event-stream`) |
| `POST` | `/v1/jobs/{id}/cancel` | Отменить выполняющуюся задачу |
| `POST` | `/v1/batches` | Поставить пачку задач (до 1000) |
| `GET` | `/v1/batches/{id}` | Агрегированный статус батча |

### Общие правила ответов

Проверено эталонными тестами (`src-tauri/src/api_baseline_tests.rs`).

- **Ошибки** — JSON `{ "error": "<текст>" }`. Исключения: разбор тела до проверки токена (ниже) и пустой `404` для неизвестного пути.
- **`401`:** `Missing or invalid Authorization: Bearer <token>`. Нужен именно заголовок `Authorization: Bearer <token>`; `Basic` и токен без слова `Bearer` не принимаются.
- **`503`:** `API server token is not set (configure in Settings)` — у сервера нет токена; так отвечают все защищённые пути.
- **Тело разбирается до проверки токена** (`POST /v1/jobs`, `POST /v1/batches`): без `Content-Type: application/json` — `415`; неверный JSON — `400`; JSON без нужных полей — `422`. Эти ответы — простой текст, не `{ "error": … }`, и приходят одинаково с токеном и без него.
- **`413`:** тело больше 2 МиБ.
- **`404` с пустым телом** — неизвестный путь; **`405`** — неверный метод (в том числе `OPTIONS`).
- **CORS нет**, заголовок `Host` не проверяется: защита — loopback и токен, не браузерные правила.
- **`500`**, если `settings.json` не читается: `Invalid settings JSON: …` (путь к файлу в ответ не попадает).
- Тело `400` при отсутствии папки результатов: `outputDir not set in settings; pass options.outputDir in the request body`. Если в настройках `browserWhisper`, а в запросе режима нет: `Current settings use browserWhisper. Set transcriptionMode in the request body (e.g. 'localWhisper' or 'httpApi').` Явный `browserWhisper`: `browserWhisper requires the webview UI and is not available over REST`.
- **Статусы и коды чтения:** неизвестная задача — `404` `Unknown job: <id>`; неизвестный пакет — `404` `Unknown batch: <id>`; `/transcript` не готовой задачи — `409` `Job <id> is not done (status: Queued|Running|Failed|Interrupted…)`.
- Отмена: `202` `{ "cancelled": true }`; задачи нет среди активных (в том числе уже завершённой и `interrupted`) — `404` `No active job with id: <id>`.
- **Итог `cancelled`:** итог задачи `cancelled` только если ошибка конвейера в точности `Job cancelled`; любой другой текст — `failed`.
- В пакете `interrupted`-задачи считаются в `failed`.

### `GET /v1/health`

```json
{ "ok": true, "version": "<версия приложения>" }
```

Версия приложения видна без токена (так проверено эталонным тестом).

### `POST /v1/jobs`

**Тело запроса:**

```json
{
  "source": "https://www.youtube.com/watch?v=...",
  "sourceKind": "auto",
  "displayLabel": "My talk",
  "options": {
    "language": "ru",
    "outputDir": "D:/work/transcripts",
    "transcriptionMode": "localWhisper",
    "whisperModel": "small"
  },
  "callback": {
    "url": "http://127.0.0.1:9000/webhooks/v2t",
    "secret": "shared-secret-for-hmac"
  }
}
```

| Поле | Тип | Обязат. | Описание |
|---|---|---|---|
| `source` | string | да | URL **или** абсолютный путь к локальному файлу |
| `sourceKind` | `"url"\|"file"\|"auto"` | нет | По умолчанию `auto` — определяется по `http(s)://` |
| `displayLabel` | string | нет | Метка для шаблона имени файла (`{title}`). По умолчанию = `source` |
| `options.language` | string | нет | ISO-код языка для Whisper (`ru`, `en`, …) |
| `options.outputDir` | string | нет | Куда писать транскрипт (любой путь). По умолчанию — `outputDir` из настроек |
| `options.exportWebVtt` | bool | нет | Переопределяет настройку «Export WebVTT» |
| `options.labelSpeakers` | bool | нет | Метки спикеров. `true` включает и WebVTT, даже при `exportWebVtt: false` (см. `notes` в ответе) |
| `options.transcriptionMode` | `"httpApi"\|"localWhisper"` | нет | `browserWhisper` отклоняется (нужен webview) |
| `options.whisperModel` | string | нет | id из каталога (`tiny`, `base`, `small`, …) |
| `callback` | object | нет | См. раздел Webhook ниже |

**Ответ 202 Accepted:**

```json
{
  "jobId": "api-9c1a...",
  "status": "queued",
  "location": "/v1/jobs/api-9c1a..."
}
```

Если сервер что-то изменил в запросе, добавляется поле `notes` (массив строк; иначе поля нет):

```json
"notes": ["WebVTT export is on because speaker labels are on (labelSpeakers=true)."]
```

**Ошибки:**
- `400` — пустой `source`, неверный `sourceKind`, `browserWhisper`, отсутствует `outputDir`, путь с `..` или путь устройства (см. «Пути в запросе»), недопустимый `callback.url` (см. «Webhook»)
- `401` — нет/неверный Bearer-токен
- `503` — токен не сконфигурирован

### Имена результатов

> **Изменение поведения.** Раньше REST всегда писал под именем из шаблона и мог перезаписать чужой файл с тем же именем. Теперь REST и окно приложения следуют одному порядку: файл другого источника не перезаписывается. Не вычисляйте имя результата по шаблону — берите его из ответа: `transcriptPath` в `GET /v1/jobs/{id}`, в событиях SSE и в webhook `job.completed`. `GET /v1/jobs/{id}/transcript` читает тот же файл.

- Если имя из шаблона свободно или занято результатом того же источника, оно не меняется.
- Если занято, результат получает следующее свободное имя: `meeting (2).txt`, затем `(3)` и далее. Новое имя всегда кончается на `.txt`.
- Имя занято, если существует и не принадлежит этому источнику хотя бы один файл, который задача может записать или удалить: `.txt`, соседний `.vtt`, а также `.srt` и `.info.json`, когда они включены в настройках. Занято и имя, которое сейчас держит выполняющаяся задача другого источника (REST или окно). Отменённая или упавшая задача имя освобождает.
- **Одновременные задачи.** Разные файлы гарантированы только задачам **разных** источников (исключение — совпавший звук, см. ниже). Две одновременные задачи одного источника с одинаковым именем из шаблона (например, с разными языками) получают одно имя: остаётся то, что записано последним, и обе возвращают этот файл.
- **«Уже готово».** Задача не распознаёт заново и возвращает `done` с путём к существующему файлу, если готовый результат принадлежит тому же источнику (под любым из имён `(2)`, `(3)`, …); исключения — старые результаты и совпавший звук, см. ниже. Это относится и к субтитрам: повторная задача больше не перезаписывает готовый текст, в том числе исправленный вручную. Текст из изображений и документов (OCR) извлекается каждый раз заново: свой файл перезаписывается, чужой нет.
- **Совпавший звук.** Если в самой папке вывода есть `.info.json` с тем же `sourceContentHash` (хэш звука дорожки) и одноимённый `.txt`, распознавание пропускается, а `transcriptPath` может указывать на этот файл — даже если это результат **другого** источника, сделанный с другим языком или моделью. Хэш попадает в `.info.json`, когда задача, создавшая результат, работала с включённым сохранением информации о медиа (`keepMediaInfo`); настройка новой задачи на пропуск не влияет. Транскрипт при этом не пишется и не перезаписывается.
- **`summary`.** `Already done: …` или `Already done (subs <язык>): …` бывает только на пути субтитров. Повтор после распознавания, в том числе пропуск по совпавшему звуку, отвечает так же, как новая запись: `Saved: <путь>`, а для нескольких дорожек — `Saved N transcript file(s); last: <путь>`. По `summary` отличить пропуск от новой записи нельзя.
- «Тот же источник» — та же ссылка без меток отслеживания (`utm_*`, `fbclid`; для YouTube сравниваются id ролика и плейлиста) или тот же путь к локальному файлу, с тем же номером дорожки. Язык, модель и другие опции не учитываются.
- Старые результаты без записи о владельце (созданные прежними версиями или вручную): полный результат распознавания под именем из шаблона по-прежнему считается готовым, если рядом нет `.info.json` с другим источником. Поверх такого файла задача никогда не пишет.
- Сохранение звука и видео (настройки приложения) следует тому же правилу: чужой файл не перезаписывается, используется имя `(2)`.
- **Несколько видео по одной ссылке вне YouTube** (канал, профиль) при включённом сохранении видео: делается второй запрос yt-dlp, ролики скачиваются заново, каждый отдельным файлом в подпапке с названием плейлиста. Раньше все они получали один общий путь.
- **TikTok:** если для сохранения видео нужен второй запрос yt-dlp, он идёт в формате H.264 (как первая загрузка), а не в прежнем общем формате до 720p.

`transcriptPath` — это транскрипт **последней** дорожки. Все файлы результата перечислены в `files` (см. ниже). Звук и видео нумеруются независимо от транскрипта (рядом с `Talk (2).txt` может лежать `Talk.m4a`).

### Файлы результата (`files`)

Поле в статусе задачи (`GET /v1/jobs/{id}`, снимки SSE) и в `GET /v1/jobs/{id}/transcript?format=json`:

```json
"files": [
  { "kind": "audio", "path": "D:/work/Talk.m4a" },
  { "kind": "text", "path": "D:/work/Talk.txt" },
  { "kind": "subtitles", "path": "D:/work/Talk.vtt" }
]
```

| `kind` | Что это |
|---|---|
| `text` | транскрипт или распознанный текст всех дорожек |
| `subtitles` | `.vtt`, `.srt` |
| `info` | `.info.json` |
| `audio` | сохранённый звук |
| `video` | сохранённое видео |
| `brief` | Brief / FDD: `.md`, `.pdf`, снимки экрана |

- Пока файлов нет, поля нет. У выполняющейся, упавшей или отменённой задачи в списке то, что успело записаться. Список пополняется по ходу работы; отдельные события SSE ради него не посылаются.
- Готовые файлы, пропущенные при повторе («уже готово»), тоже перечисляются. Порядок не гарантирован.
- Видео по ссылке с несколькими записями ищется в подпапке плейлиста по номеру и id записи; если yt-dlp назвал файл иначе, его в списке не будет.
- У задач, выполненных прежней версией, поля `files` нет.
- В тело webhook список не входит.

### Что задача не сделает (`reasons`)

Необязательное поле статуса задачи: настройка или параметр запроса, которые не будут выполнены так, как заданы.

```json
"reasons": [
  { "field": "exportWebVtt", "requested": false, "effective": true, "reasonCode": "restSpeakerLabelsNeedWebvtt" }
]
```

- `restSpeakerLabelsNeedWebvtt`: `labelSpeakers: true` включил WebVTT.
- `visionInput`: из изображения или документа извлекается только текст, Brief (`generateBrief`) и `.info.json` (`keepMediaInfo`) не создаются.
- `audioShorterThanHeader`: поле `audio`, в файле меньше звука, чем обещает его заголовок (не хватает больше 2% и больше 30 с; обычно файл недокачан; у файла с видео или с несколькими дорожками звука — только если ffmpeg сообщил, что файл обрывается). `requested` — длительность по заголовку, `effective` — сколько звука есть, обе в секундах. Задача выполняется по тому, что есть.
- Если таких нет, поля нет. В тело webhook поле не входит.

### `GET /v1/jobs`

Все задачи, которые знает приложение, от старых к новым, включая восстановленные после перезапуска:

```json
{ "jobs": [ { "id": "api-9c1a...", "status": "queued", "displayLabel": "talk.mp3", "...": "..." } ] }
```

Каждый элемент — тот же объект, что отдаёт `GET /v1/jobs/{id}`. Фильтров и постраничного вывода нет.

### Задачи в окне программы

Задачи API видны в списке записей окна с пометкой «API», в том числе поставленные до открытия окна; пачка (`/v1/batches`) — одна строка с общим счётом. Над списком, пока есть незаконченные, показано, сколько в работе, сколько ждут и сколько готово. Из окна задачу можно остановить (клиент увидит `cancelled`) и убрать из списка; убрать — только из окна, `GET /v1/jobs` её по-прежнему отдаёт. Поставить заново, продолжить или сделать выжимку из окна нельзя.

### `GET /v1/jobs/{id}`

```json
{
  "id": "api-9c1a...",
  "status": "running",
  "createdAt": "2026-05-19T12:34:56Z",
  "updatedAt": "2026-05-19T12:35:02Z",
  "source": "https://...",
  "sourceKind": "url",
  "displayLabel": "Monday call",
  "progress": {
    "phase": "transcribe",
    "message": "Transcribing track 1/1 (splitting if file is large)…",
    "subtaskIndex": 1,
    "subtaskTotal": 1,
    "subtaskPercent": 45
  },
  "transcriptPath": null,
  "error": null
}
```

`status` ∈ `queued | running | done | failed | cancelled | interrupted`.
`displayLabel` — одноимённое поле запроса; если его не передали, то `source`. У задач, выполненных прежней версией, поля нет.
`interrupted` — задача была в работе, когда v2t остановился; после перезапуска восстановлена из БД, но уже не выполняется (нужно поставить заново).

#### Скачивание недостающего

Если задаче не хватает компонента или модели распознавания, она сначала скачивает это теми же средствами, что и окно программы (проверка по зафиксированной SHA-256), и затем выполняется. Задача всё это время в статусе `running`, в `progress` стоит `"phase": "download"` и что именно скачивается.

- Что скачивается: `ffmpeg`; для ссылки `yt-dlp` и Deno; для локального распознавания `whisper-cli` (и сборка Vulkan, если выбрано это ускорение), выбранная модель и модель поиска речи Silero VAD (она докачивается и отдельно, если её нет). Объём первой задачи может превышать 1 ГиБ.
- Пути, заданные в настройках (`ffmpegPath`, `ytDlpPath`, `whisperCliPath`, `ytDlpJsRuntimes`), ничем не заменяются.
- Одновременные задачи не скачивают одно и то же дважды: вторая ждёт первую.
- Не скачалось: задача получает `failed`, в `error` стоит `Could not download <что>: <причина>`. Без Deno, без сборки Vulkan и без Silero VAD задача идёт дальше. Следующая задача пробует скачать снова.
- `POST /v1/jobs/{id}/cancel` прерывает и скачивание.
- Повреждённый файл модели сам не заменяется: задача заканчивается ошибкой о контрольной сумме.

### `GET /v1/jobs/{id}/transcript`

Возвращает `text/plain; charset=utf-8` — содержимое транскрипта из файла `transcriptPath` (имя может отличаться от шаблонного, см. «Имена результатов»).

С `?format=json` — JSON с тем же текстом и списком файлов (ответ без параметра не изменился):

```json
{ "transcriptPath": "D:/work/Talk.txt", "text": "…", "files": [{ "kind": "text", "path": "D:/work/Talk.txt" }] }
```

- `409 Conflict`, если `status != done`
- `404`, если задача неизвестна

### `POST /v1/jobs/{id}/cancel`

Задача, ждущая своей очереди, становится `cancelled` сразу.

```json
{ "cancelled": true }
```
- `404`, если активной задачи с таким id нет.

### `GET /v1/jobs/{id}/events` — SSE

Возвращает `text/event-stream` с live-обновлениями состояния задачи. Первым отдаёт текущий snapshot, затем — все последующие изменения до терминального статуса.

Формат события:
```
event: snapshot
data: {"kind":"snapshot","id":"api-...","status":"running","progress":{...},...}

event: terminal
data: {"kind":"terminal"}
```

`event: snapshot` — полный JSON ApiJob (как от `GET /v1/jobs/{id}`).
`event: terminal` — закрывающее событие; сервер закроет поток сразу после.

Keep-alive: каждые 15 с шлётся `:` (ping-комментарий по SSE-конвенции).

### `POST /v1/batches`

Постановка пачки задач за один запрос. Лимит — **1000 items**. Каждый item — такой же объект, как тело `POST /v1/jobs`. Опционально — `defaults` (опции/callback), применяются ко всем items; item-level поля имеют приоритет.

```json
{
  "items": [
    { "source": "https://example.com/a.mp3" },
    { "source": "https://example.com/b.mp3", "displayLabel": "Item B",
      "options": { "language": "en" } }
  ],
  "defaults": {
    "options": {
      "outputDir": "D:/work/batch-2026-05-19",
      "language": "ru",
      "transcriptionMode": "localWhisper",
      "whisperModel": "small"
    },
    "callback": {
      "url": "http://127.0.0.1:9000/webhooks/v2t",
      "secret": "shared-secret"
    }
  }
}
```

**Ответ 202:**

```json
{
  "batchId": "batch-2f8a...",
  "jobIds": ["api-...", "api-..."],
  "location": "/v1/batches/batch-2f8a..."
}
```

Пометки (`notes`) пакета называют элемент по номеру с единицы: `Item 2: WebVTT export is on…`.

**Атомарность:** если *любой* item не валиден (нет `source`, выключенный `outputDir`, `browserWhisper`, и т.п.), весь батч отклоняется с `400`; в ответе ошибка первого неверного элемента. Уже зарегистрированные на этот батч джобы помечаются `cancelled`.

**Конкурентность:** глобальный лимит на сервере — **2 параллельных запуска** (M3 хардкод). Остальные ждут своей очереди в семафоре. Cancel на ожидающую задачу работает мгновенно — она не запустится.

### `GET /v1/batches/{id}`

```json
{
  "id": "batch-2f8a...",
  "createdAt": "2026-05-19T12:00:00Z",
  "total": 2,
  "queued": 0,
  "running": 1,
  "done": 0,
  "failed": 0,
  "cancelled": 0,
  "jobIds": ["api-...", "api-..."]
}
```

Опросом этого эндпоинта можно следить за прогрессом батча целиком. Для пер-job детализации — `GET /v1/jobs/{jobId}` или SSE на каждую отдельно.

---

## Webhook

Если в `POST /v1/jobs` передан `callback.url`, v2t отправит POST на этот URL при достижении терминального статуса.

### Куда можно отправлять

> **Изменение поведения.** Раньше принимался любой адрес. Теперь без настройки — только этот компьютер.

- Схема — только `http` или `https`.
- Всегда разрешены `localhost`, `127.0.0.1`, `::1` (любой порт).
- Прочие хосты — только из списка: Настройки → Для разработчиков → REST API → поле «Адреса, на которые v2t может слать уведомления (webhook)» (en: *Addresses v2t may send notifications to (webhook)*; `apiServer.webhookAllowedHosts`), по одному хосту в строке, без схемы, порта и пути. Совпадение точное: поддомены перечисляются отдельно, шаблонов `*` нет.
- Иначе `POST /v1/jobs` и `POST /v1/batches` отвечают `400`, например: `callback.url host "hooks.example.com" is not allowed. Add "hooks.example.com" to Settings → REST API → Webhook allowed hosts (without that list only localhost, 127.0.0.1 and ::1 are allowed)`. Задача при этом не создаётся; пакет отклоняется целиком.
- Список берётся на момент приёма задачи.
- При каждой попытке доставки имя разрешается заново, и соединение идёт только на проверенные адреса. `localhost` обязан давать только loopback. Имя из списка не может указывать на этот компьютер (loopback), link-local (в том числе `169.254.169.254`), `0.0.0.0`/`::` или multicast; адреса локальной сети разрешены — поэтому вносите в список только хосты, которым доверяете. Чтобы слать на этот компьютер, используйте `localhost` или `127.0.0.1`. Адрес, записанный числом и внесённый в список, используется как есть.
- Перенаправления (3xx) не выполняются и не повторяются: доставка считается неудачной.
- Системный прокси и `HTTP_PROXY`/`HTTPS_PROXY` для webhook не используются.
- Отказ на этапе доставки виден только в session log.

**Заголовки:**
- `Content-Type: application/json`
- `X-V2T-Event: job.completed | job.failed | job.cancelled`
- `X-V2T-Delivery-Id: <uuid>` — идемпотентный токен доставки
- `X-V2T-Signature: <hex>` — HMAC-SHA256 от тела по `callback.secret` (если секрет задан)

**Тело:**

```json
{
  "event": "job.completed",
  "jobId": "api-9c1a...",
  "data": {
    "status": "done",
    "transcriptPath": "D:/work/transcripts/My talk_2026-05-19.txt",
    "summary": "Saved: D:/work/transcripts/..."
  }
}
```

`transcriptPath` — фактический файл результата (см. «Имена результатов»).

Для `job.failed` / `job.cancelled` в `data` будут `status` и `error`.

**Что именно приходит.** По одному событию на итог:

| Итог | `X-V2T-Event` | `data` |
|---|---|---|
| готово | `job.completed` | `status`, `transcriptPath`, `summary` |
| ошибка | `job.failed` | `status`, `error` |
| отмена | `job.cancelled` | `status`, `error` (`Job cancelled`) |

При повторах доставки `X-V2T-Delivery-Id` и тело те же. Паузы между попытками не короче 0,5 с и 1 с. Обрыв соединения тоже повторяется (три попытки). Без секрета подписи нет.

**Retry:** до 3 попыток с экспоненциальной задержкой (≈0.5 с, 1 с). 4xx не ретраится. Окончательная неудача только логируется в session log.

**Проверка подписи (Python):**

```python
import hmac, hashlib
sig = request.headers["X-V2T-Signature"]
body = request.get_data()
expected = hmac.new(secret.encode(), body, hashlib.sha256).hexdigest()
if not hmac.compare_digest(sig, expected):
    abort(401)
```

---

## Примеры

### curl

```bash
TOKEN=...   # Настройки → Для разработчиков → REST API → Copy
BASE=http://127.0.0.1:8788

# Health
curl $BASE/v1/health

# Submit (URL)
curl -X POST $BASE/v1/jobs \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "source": "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
    "options": { "language": "en", "outputDir": "/tmp/v2t-out" }
  }'

# Submit (local file)
curl -X POST $BASE/v1/jobs \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "source": "/Users/me/talk.mp4",
    "options": { "outputDir": "/Users/me/transcripts" }
  }'

# Status
curl -H "Authorization: Bearer $TOKEN" $BASE/v1/jobs/api-9c1a...

# Transcript
curl -H "Authorization: Bearer $TOKEN" $BASE/v1/jobs/api-9c1a.../transcript

# Cancel
curl -X POST -H "Authorization: Bearer $TOKEN" $BASE/v1/jobs/api-9c1a.../cancel

# SSE — live progress (curl -N = --no-buffer)
curl -N -H "Authorization: Bearer $TOKEN" $BASE/v1/jobs/api-9c1a.../events

# Batch
curl -X POST $BASE/v1/batches \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "items": [
      { "source": "https://example.com/a.mp3" },
      { "source": "https://example.com/b.mp3" }
    ],
    "defaults": {
      "options": { "outputDir": "/tmp/v2t-batch", "language": "ru" }
    }
  }'

# Batch status
curl -H "Authorization: Bearer $TOKEN" $BASE/v1/batches/batch-2f8a...
```

### Python (минимальный клиент)

```python
import requests, time

BASE = "http://127.0.0.1:8788"
TOKEN = "..."
H = {"Authorization": f"Bearer {TOKEN}"}

# Submit
r = requests.post(f"{BASE}/v1/jobs", json={
    "source": "https://example.com/talk.mp3",
    "options": {"language": "ru", "outputDir": "/tmp/out"}
}, headers=H)
r.raise_for_status()
job_id = r.json()["jobId"]

# Poll
while True:
    job = requests.get(f"{BASE}/v1/jobs/{job_id}", headers=H).json()
    if job["status"] in ("done", "failed", "cancelled"):
        break
    print(job.get("progress", {}).get("message", job["status"]))
    time.sleep(2)

# Result
if job["status"] == "done":
    txt = requests.get(f"{BASE}/v1/jobs/{job_id}/transcript", headers=H).text
    print(txt[:200])
else:
    print("Failed:", job.get("error"))
```

### Python: SSE-клиент (sseclient-py)

```python
import requests, json
from sseclient import SSEClient

TOKEN = "..."
job_id = "api-..."
url = f"http://127.0.0.1:8788/v1/jobs/{job_id}/events"
resp = requests.get(url, headers={"Authorization": f"Bearer {TOKEN}"}, stream=True)
for ev in SSEClient(resp).events():
    if ev.event == "terminal":
        print("done streaming")
        break
    snapshot = json.loads(ev.data)
    print(snapshot["status"], snapshot.get("progress", {}).get("message", ""))
```

### Python: батч с ожиданием

```python
import requests, time

BASE = "http://127.0.0.1:8788"
H = {"Authorization": "Bearer ..."}

r = requests.post(f"{BASE}/v1/batches", json={
    "items": [{"source": u} for u in ["https://a", "https://b", "https://c"]],
    "defaults": {"options": {"outputDir": "/tmp/v2t-batch", "language": "ru"}},
}, headers=H).json()

batch_id = r["batchId"]
while True:
    s = requests.get(f"{BASE}/v1/batches/{batch_id}", headers=H).json()
    print(f"done={s['done']} failed={s['failed']} running={s['running']} queued={s['queued']}")
    if s["done"] + s["failed"] + s["cancelled"] == s["total"]:
        break
    time.sleep(3)
```

### Webhook-приёмник (Flask)

```python
from flask import Flask, request, abort
import hmac, hashlib

SECRET = b"shared-secret-for-hmac"
app = Flask(__name__)

@app.post("/webhooks/v2t")
def hook():
    sig = request.headers.get("X-V2T-Signature", "")
    expected = hmac.new(SECRET, request.get_data(), hashlib.sha256).hexdigest()
    if not hmac.compare_digest(sig, expected):
        abort(401)
    payload = request.get_json()
    print(payload["event"], payload["jobId"], payload["data"])
    return ""
```

---

## Что работает / что в плане

| Волна | Состояние | Что внутри |
|---|---|---|
| M1 | ✅ done | Рефакторинг прогресса на `ProgressSink` |
| M2 | ✅ done | REST + bearer + webhook (HMAC) |
| M3 | ✅ done | Батчи до 1000 + SSE-стрим прогресса |
| M3.5 | ✅ done | OpenAPI 3.1 + Swagger UI (`/v1/docs`, `/v1/openapi.json`) |
| M4 | ✅ done | SQLite-персистентность + UI-панель управления (Настройки → Для разработчиков → REST API) |
| M5 | план | Метрики, S3/MinIO выгрузка, авторестарт interrupted-задач |

> **Персистентность (M4):** джобы и батчи пишутся в `app_data/v2t-api.db` (SQLite, WAL). История переживает рестарт v2t. Задачи, бывшие в работе на момент остановки, при следующем старте помечаются `interrupted`. Сам REST-сервер живёт только пока запущено приложение.
>
> **Управление из UI:** Настройки → Показать расширенные настройки → **Для разработчиков** → **REST API** — тумблер вкл/выкл, порт, показ/копирование токена, регенерация, ссылка на Swagger. Можно не править `settings.json` руками.
