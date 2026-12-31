# 223. Workflow CI на GitHub красный

Status: ready-for-human (ветка ci/223-green, ждёт приёмки и слияния)
Источник: run 52924432878 на main (0714c4b, v3.0.3).

## Причины
- Frontend: `node-version: lts/*` теперь даёт Node со своим глобальным `localStorage`; он закрывает `localStorage` из jsdom и без файла не работает.
- Rust на ubuntu: 12 тестов. Тесты писались под Windows и впервые идут на другой системе; один нашёл настоящий дефект Linux.

| Тесты | Причина | Решение |
|---|---|---|
| `probe_timeout_kills_the_whole_process_tree` | дефект на Linux: убивался только первый процесс, дочерние жили (отмена и таймаут тоже); macOS не затронута | исправлено в `process_kill.rs`: на всех unix убивается группа |
| `open_result_accepts_the_file_of_a_record_stored_as_written` | другой регистр и слеши называют тот же файл только в Windows | эта часть только для Windows |
| `system_programs_are_taken_from_the_system_directory` | системный каталог Windows | тест только для Windows |
| `the_results_folder_from_the_window_...` | UNC `\\host\share` — полный путь только в Windows | положительные проверки только для Windows, отказы везде |
| 7 тестов `provision_tests` | для Linux сборок компонентов нет, поэтому ничего не скачивается | на Linux помечены ignore |
| `a_source_not_probed_at_the_import_...` | на машине CI нет ffprobe | вместо него скрипт-заглушка |

## Приёмка
1. CI на PR зелёный: Frontend и Rust на windows-2022, macos-15, ubuntu-latest.
2. Ни одна проверка не удалена для платформ, где она имела смысл.

## Замечено, не менялось
- Unix: сохранённый путь записи, идущий через символическую ссылку, не сравнивается после разрешения ссылок (`hardening.rs`, `locate_openable_result`), и файл вне папки результатов не открывается. Отказ, а не утечка; правило безопасности (карточка 63), поэтому не трогал.
