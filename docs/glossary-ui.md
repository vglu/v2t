# Words of the interface (en, ru, uk)

One thing, one word, in every text. The catalogs are `src/locales/{en,ru,uk}`. Checked by
`src/i18n/__tests__/noLiterals.test.ts` (no words in markup, same keys), `src/locales/latinWords.test.ts`
and `npm run check:latin` (no English words in ru and uk, rendered screens), and
`src/locales/glossaryWords.test.ts` (no forbidden word in a text of the new screens: the list is the
block «Forbidden words» below, the same for the test and for people). Plain words: no jargon
where an everyday word exists.

| Thing | en | ru | uk | Not to be used |
|---|---|---|---|---|
| a source taken into the app | record | запись | запис | item, элемент (except «элемент очереди» in the glossary of code) |
| a video behind a link | video | ролик | ролик | видеоролик in new texts, clip |
| a file from the disk | file | файл | файл | — |
| speech to text (the action) | transcription, to transcribe | расшифровка, расшифровывать | розшифровка, розшифровувати | распознавание, транскрипция, транскрипт (ru); розпізнавання, розшифрування, транскрипція, транскрибувати (uk) |
| the model that does it | transcription model | модель расшифровки | модель розшифровки | модель распознавания, модель розпізнавання |
| the model, as a component name (setup line, screen of components) | speech pack | речевой набор | мовний набір | модель, Speech model (in component names); пакет (reads as batch) |
| the text that results | text | текст | текст | транскрипт, transcript |
| meeting summary (whole result, and the request for it) | summary | итоги | підсумки | Brief, дизайн-документ as a name of the request (FDD stays a document type: «функциональный дизайн-документ») , краткое содержание as the name of the whole |
| the short part of the summary | short summary | краткое содержание | короткий зміст | стислий зміст |
| a company or program that does the work | service | сервис | сервіс | служба, provider, API (as a word for the service) |
| online service | online service | онлайн-сервис | онлайн-сервіс | облако, Cloud API, хмарний API |
| secret that lets the app use a service | key | ключ | ключ | токен, API key (for people) |
| access word for other programs (REST) | access token | токен доступа | токен доступу | bearer (only inside the header name) |
| the folder with results | results folder | папка результатов | папка результатів | папка вывода, output folder; тека (uk) |
| a folder | folder | папка | папка | каталог, directory; тека (uk) |
| the list of records | records | записи | записи | queue in new texts (the code keeps “queue”) |
| settings | settings | настройки | налаштування | preferences |
| the program itself | program | программа | програма | приложение, приложения (ru); застосунок (uk); app |
| take records out of the list (card 208: «Очистить готовые», «Очистить весь список…»; one record: «Удалить…») | clear (the list), delete (a record) | очистить, удалить | очистити, видалити | убрать, прибрати (ambiguous), стереть |
| put the text on the clipboard | copy text | скопировать текст | скопіювати текст | копировать, копіювати (as the name of a button) |
| the language of the speech in a video | video language | язык видео | мова відео | язык речи в видео, мова мовлення у відео |
| the text file that the program saves | text file | текстовый файл | текстовий файл | — |
| the file the record was taken from | source file | исходный файл | вихідний файл | — |

Kept as they are (names and tokens, not words to translate; the same list is in
`ui-shots/latinAllowed.ts`): names of services and programs (YouTube, Gemini, Whisper, ffmpeg,
yt-dlp …), file formats (PDF, TXT, SRT, VTT, JSON …), technical tokens (REST, API, URL, GPU …),
commands and paths as typed, the label “Person 1” (it is written into the text by the program),
the word “cookies”. The list there is narrow: ordinary English words (install, main, settings,
text, audio, English, Auto …) are never allowed in general, only for one key with a reason, and
technical tokens (names of models, files, addresses) are listed exactly, one by one.

## Forbidden words

Read by `src/locales/glossaryWords.test.ts`. One line per language: regular expressions (flags `iu`),
separated by ` | `, each must start at the beginning of a word. «except» lists phrases that are cut
out of a text before the search.

```forbidden
ru: распознава\p{L}* | транскрип\p{L}* | транскриб\p{L}* | приложени\p{L}* | дизайн-документ\p{L}* | видеоролик\p{L}*
uk: розпізнава\p{L}* | транскрип\p{L}* | транскриб\p{L}* | розшифрув\p{L}* | застосунк\p{L}* | тек(а|и|у|ою)(?![\p{L}]) | теці(?![\p{L}]) | стислий зміст | хмарн\p{L}*
except-ru: функциональный дизайн-документ | функциональный дизайн-документ (FDD)
except-uk: функціональний дизайн-документ
```

## Not unified yet (old windows, removed by card 110)

The old settings window (`SettingsPanel`, `OnboardingWizard`, and what only they use:
`PreferencesSheet`, `DependencyBar`, `BriefServiceFields`, `SettingsNotices`) still says «распознавание»,
«транскрипция» and «транскрипт» in a number of long texts (`settings.json`, `onboarding.json`).
The test lists these files in `OLD_WINDOWS` («убирается в 110»); the texts of the new screens, Help,
readiness and the record feed use the words of the table.
