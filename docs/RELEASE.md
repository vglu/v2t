# Выпуск версии (maintainers)

## 1. Синхронизировать версию

Одно и то же значение (например `1.0.1`) во всех файлах:

| Файл | Поле |
|------|------|
| `package.json` | `version` |
| `src-tauri/Cargo.toml` | `[package] version` |
| `src-tauri/tauri.conf.json` | `version` |

При необходимости обновите примеры имён установщиков в `README.md`.

Если в GitHub Actions падает шаг **`npm ci`** на Linux/macOS с сообщением вроде *Missing: @tauri-apps/cli-linux-x64-gnu from lock file*, значит в `package-lock.json` не хватает записей для optional-пакетов других ОС (часто после сборки lock-файла только на Windows). Пересоберите lock-файл: удалите `node_modules` и `package-lock.json`, выполните **`npm install`**, закоммитьте новый `package-lock.json` (в нём должны появиться секции `node_modules/@tauri-apps/cli-linux-*`, `node_modules/@esbuild/*` и т.д.).

## 2. Обновить `CHANGELOG.md`

Добавьте секцию с датой и списком изменений для пользователей.

## 3. Закоммитить и запушить

```bash
git add -A
git commit -m "chore: release v1.0.1"
git push origin main
```

(ветка может называться `master` — подставьте свою.)

## 4. Тег и GitHub Release

```bash
git tag v1.0.1
git push origin v1.0.1
```

Push и тег — только по команде владельца. Тег должен быть ровно `v<версия из package.json>`, иначе
задание Windows остановится на первом шаге.

### Что делает `.github/workflows/release.yml` (карточка 123)

Тег → сборки → **черновик** релиза → проверка владельцем → публикация вручную. Сам workflow
релиз не публикует.

| Задание | Что собирает |
|---------|--------------|
| `windows` | Standard (`prepare-bundle.mjs --download`: архивы по URL из `components.manifest.json`, размер и SHA-256 проверяет сам скрипт, режим только при `CI=true`), Portable ZIP (`make-portable.mjs`), Lite |
| `windows-msi` | MSI прежнего релиза (оставлен до решения, карточка 134) |
| `macos` | macOS Lite DMG: arm64 и x64 |
| `linux` | `.deb` и AppImage прежнего релиза (оставлены до решения, карточка 134) |
| `sources` | архив исходников (`source-archive.mjs`, docs/release-sources.md) и `licenses.zip` |
| `publish` | собирает файлы (`gh run download`), проверяет «каждый файл < 2 ГиБ», пишет `SHA256SUMS` (`scripts/make-sha256sums.mjs`) и проверяет его, создаёт черновик `gh release create --draft --verify-tag` с текстом из `.github/release-template.md` |

Правила workflow (их проверяют тесты `src-tauri/src/release_workflow_tests.rs`): запуск только по
тегам `v*`; права по умолчанию `contents: read`, `contents: write` (и `actions: read` для скачивания
артефактов) — только у `publish`; секретов нет, кроме `secrets.GITHUB_TOKEN` в `publish`; actions
закреплены по 40-символьным commit (те же, что в `whisper-build.yml`: checkout v7.0.1,
upload-artifact v7.0.2); вместо `tauri-action`, `rust-toolchain`, `rust-cache`, `setup-node` —
шаги `run` (rustup и Node из образа раннера, без кэша).

### Проверка черновика владельцем

1. Открыть черновик в Releases: список файлов совпадает с таблицей «что скачать».
2. Скачать `SHA256SUMS` и хотя бы Standard; `sha256sum -c SHA256SUMS` (или `Get-FileHash`).
3. Установить Standard на чистой Windows (карточка 124), открыть, получить первый текст.
4. Только после этого — **Publish release**.

### Pending

- **macOS Standard** — не собирается: в манифесте только компоненты Windows, whisper-cli для macOS
  не опубликован (карточки 114, 124, 125).
- **whisper-cli в Standard/Portable** — нет в манифесте (карточка 117, `PENDING.json`).
- **Подпись** Windows и macOS — нет (описано в шаблоне релиза: SmartScreen, Smart App Control).
- `actions/download-artifact` с проверенным commit — нет, артефакты скачиваются через `gh run download`.

### Не проверено

- Сам запуск workflow на GitHub (до разрешения владельца на push и тег): сборки, `gh run download`
  внутри идущего запуска, версия Node в образах раннеров (нужна ≥ 20.19 для Vite 7), имена файлов
  в `bundle/nsis` и `bundle/dmg`, `--bundles dmg` поверх `targets: ["nsis"]` из Lite-конфига.
- Скачивание компонентов по настоящим URL (локально проверено только с подменой `fetch`).

### Права `GITHUB_TOKEN`

Если релиз падает с **Resource not accessible by integration**: **Settings → Actions → General → Workflow permissions** → **Read and write permissions**.

## 5. Локальная сборка (без CI)

```bash
npm ci
npm run tauri build
```

**Windows:** перед сборкой закройте запущенное приложение **Video to Text**, иначе линкер не сможет перезаписать `v2t.exe` (ошибка *Access is denied*).

**Linux:** зависимости как в CI — см. шаг `Install Linux dependencies` в `.github/workflows/ci.yml`.

## 6. Опционально: подпись и нотаризация

Подписи нет (карточка 123 её не делает). Когда появятся сертификаты, шаги подписи добавляются в
`release.yml` отдельно, по [документации Tauri](https://v2.tauri.app/distribute/); секреты — только
через `secrets.` и только в задании, которое подписывает (тест прав придётся обновить осознанно).

## 7. Ссылка в CHANGELOG

Внизу `CHANGELOG.md` замените `OWNER/REPO` на реальный путь репозитория на GitHub.
