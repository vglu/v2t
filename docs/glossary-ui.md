# Words of the interface (en, ru, uk)

One thing, one word, in every text. The catalogs are `src/locales/{en,ru,uk}`. Checked by
`src/i18n/__tests__/noLiterals.test.ts` (no words in markup, same keys), `src/locales/latinWords.test.ts`
and `npm run check:latin` (no English words in ru and uk, rendered screens). Plain words: no jargon
where an everyday word exists.

| Thing | en | ru | uk | Not to be used |
|---|---|---|---|---|
| a source taken into the app | record | запись | запис | item, элемент (except «элемент очереди» in the glossary of code) |
| a video behind a link | video | ролик | ролик | видеоролик in new texts, clip |
| a file from the disk | file | файл | файл | — |
| speech to text (the action) | transcription, to transcribe | расшифровка, расшифровывать | розшифрування, розшифровувати | распознавание, транскрипция, транскрипт (ru); розпізнавання, транскрипція (uk) |
| the text that results | text | текст | текст | транскрипт, transcript |
| meeting summary (whole result) | summary | итоги | підсумки | Brief, краткое содержание as the name of the whole |
| the short part of the summary | short summary | краткое содержание | короткий зміст | стислий зміст |
| a company or program that does the work | service | сервис | сервіс | служба, provider, API (as a word for the service) |
| online service | online service | онлайн-сервис | онлайн-сервіс | облако, Cloud API, хмарний API |
| secret that lets the app use a service | key | ключ | ключ | токен, API key (for people) |
| access word for other programs (REST) | access token | токен доступа | токен доступу | bearer (only inside the header name) |
| the folder with results | results folder | папка результатов | тека результатів | папка вывода, output folder |
| a folder | folder | папка | тека | каталог, directory |
| the list of records | records | записи | записи | queue in new texts (the code keeps “queue”) |
| settings | settings | настройки | налаштування | preferences |

Kept as they are (names and tokens, not words to translate; the same list is in
`ui-shots/latinAllowed.ts`): names of services and programs (YouTube, Gemini, Whisper, ffmpeg,
yt-dlp …), file formats (PDF, TXT, SRT, VTT, JSON …), technical tokens (REST, API, URL, GPU …),
commands and paths as typed, the label “Person 1” (it is written into the text by the program),
the word “cookies”.

## Not unified yet (old windows, removed by card 110)

The old settings window (`SettingsPanel`, `OnboardingWizard`) still says «распознавание»,
«транскрипция» and «транскрипт» in a number of long texts (`settings.json`, `onboarding.json`:
about 60 values in ru and 80 in uk). The new screens, Help, readiness and the record feed use the
words of the table.
