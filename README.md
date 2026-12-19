# CAT-Rust — современная CAT-альтернатива Trados

Ядро на Rust, UI планируется на Tauri (WebView). Все рабочие файлы — на D:\cat-rust.

## Состав

- `analysis/ANALYSIS.md` — результаты изучения Trados Studio 15 (2019):
  архитектура, формат .sdltm (SQLite), .sdlxliff, .sdlproj, модель скоринга.
- `analysis/samples/` — копии реальных ТМ пользователя (только для чтения, тесты).
- `tools/mingw/` — портативный MinGW-w64 13.2 (gcc для rusqlite, без установки в систему).
- `engine/` — Cargo workspace:
  - `cat-core` — модель сегмента (текст + инлайн-теги), токенизация, языки;
  - `cat-tm` — память переводов: SQLite-хранилище, словарный нечёткий индекс
    (аналог fuzzy_data fi1/fi2/fi4/fi8 из .sdltm), параллельный поиск (rayon),
    пеняй-модель скоринга как у Trados;
  - `cat-sdltm` — чтение родных .sdltm Trados (только чтение);
  - `cat-formats` — TMX 1.4b reader/writer + .sdlxliff reader/writer (mrk/seg-defs,
    bpt/ept/ph, статусы сегментов) + PO (gettext) + Markdown + DOCX (Word) +
    TBX (терминология), все с roundtrip-тестами;
  - `cat-mt` — машинный перевод: провайдер OpenAI-compatible (chat/completions,
    совместим с OpenAI/OpenRouter/локальными серверами), конфигурация в UI;
  - `cat-qa` — проверки качества: пустые/отсутствующие переводы, расхождение
    чисел и тегов, пунктуация (с нормализацией кавычек/тире), перевод = оригинал;
  - `cat-cli` — утилита `cattool`: import-sdltm / import-tmx / export-tmx /
    read-sdlxliff / read-po / read-md / read-docx / read-tbx / qa-check / search;
    read-docx/read-md/read-po поддерживают `--sentences` — сегментация по предложениям
    (аббревиатуры ru+en, инициалы, числа).
- `app/` — Tauri 2 (виртуализированная сетка сегментов, панель совпадений ТМ).

## Сборка на Linux и macOS

- **Ubuntu** (проверено на Ubuntu 26.04 в WSL2): `./scripts/build-linux.sh` — ставит зависимости (apt),
  собирает движок + приложение, пакует `.deb`.
  **Готовый пакет уже собран**: `dist/cat-rust_0.1.0_amd64.deb` (5.4 МБ) —
  `sudo apt install ./cat-rust_0.1.0_amd64.deb`, удаление `sudo apt remove cat-rust`.
  Голые бинарники: `dist/linux-x86_64/` (cat-app 16.6 МБ, cattool 3.4 МБ).
  Все 32 теста пройдены нативно на Linux; импорт реальной .sdltm и нечёткий поиск
  дают идентичные с Windows результаты (83.9% на том же запросе). GUI проверен
  запуском через WSLg (для VM без GPU: LIBGL_ALWAYS_SOFTWARE=1).
- **macOS**: `./scripts/build-macos.sh` — собирает и пакует `Grumpy CAT.app` (ad-hoc подпись);
  `--universal` даёт универсальный бинарник (Apple Silicon + Intel).
- **Docker**: `docker build -t cat-rust-builder . && docker run --rm -v "$PWD":/src -v "$PWD/out":/out cat-rust-builder`
- **CI**: `.github/workflows/build.yml` — матрица ubuntu-22.04 / macos-14 (aarch64) / macos-13 (x86_64) / windows.
- **Готовые CLI-бинарники** (кросс-сборка с Windows через cargo-zigbuild, актуальны для 0.1.0 с
  полным набором функций): `dist/cross/` — `cattool-linux-x86_64` и `cattool-linux-aarch64`
  (musl, статические), `cattool-macos-aarch64` и `cattool-macos-x86_64`. На Unix: `chmod +x cattool-*`.
  GUI-сборка для macOS: `./scripts/build-macos.sh` или CI (`.github/workflows/build.yml`).
  GUI-приложение требует нативной сборки (GTK/WebKitGTK, WKWebView) — скрипты выше или CI.
- Движок проверен кросс-компиляцией: `cargo check --target x86_64-unknown-linux-gnu` и
  `--target aarch64-apple-darwin` — чисто (cat-core, cat-formats); остальные крейты используют
  bundled sqlite/ring через cc и собираются нативно на целевой платформе.
- `.cargo/config.toml` настроен только для таргета windows-gnu и не влияет на Linux/macOS.

## Быстрый старт

```
cd D:\cat-rust\engine
cargo test
cargo run -q -p cat-cli -- read-sdlxliff C:\Users\dolme\Documents\Studio 2022\Projects\27113\en-US\Бумигорс(en-ru).xliff.sdlxliff
cattool import-sdltm <in.sdltm> <out.catdb>
cattool search <db.catdb> "запрос"
```

Сборка не требует ничего ставить в систему — `.cargo/config.toml` указывает на портативный gcc.
UI: `cd D:\cat-rust\app && tauri-dev.cmd` (подставляет PATH на портативный MinGW; собранный exe уже лежит в src-tauri\target\debug\cat-app.exe).

## Проверено (2026-12-18)

- Чтение реального .sdltm (en-ru_common, 565 ТУ) ✔
- Импорт → индексация → точный и нечёткий поиск ✔ ("ZADRUZNA 31" → находит ТУ с "30" на 83.9%, штраф за число)
- Чтение реального .sdlxliff из проекта Studio 2022 (550 ТУ, статусы, теги) ✔
- Pipeline: .sdltm → catdb → TMX → catdb (языки сохраняются) ✔
- TMX и sdlxliff roundtrip-тесты ✔ (15 unit-тестов)
- Tauri-оболочка собрана на windows-gnu ✔: exe в `app\src-tauri\target\debug\cat-app.exe`
  (для сборки нужен портативный MinGW на PATH — `tauri-dev.cmd`/`tauri-build.cmd` делают это сами)
- Команды: tm_open/tm_search/tm_import_sdltm/tm_import_tmx/tm_count/read_bilingual/write_bilingual

## Дорожная карта

1. ✅ Реверс Trados + ядро TM
2. ✅ Форматы: TMX, .sdlxliff (reader/writer), CLI
3. ✅ Tauri-приложение: сетка сегментов, панель совпадений, конкорданс, сохранение документа
4. ✅ Руководство по эксплуатации с иллюстрациями: `docs\manual.html`
5. ✅ Инсталлятор/деинсталлятор: `dist\CATRust-0.1.0-setup.exe` (NSIS, per-user, тихий режим /S)
6. ✅ QA-проверки (cat-qa + кнопка в UI) и фильтры PO/Markdown
7. ✅ Фильтр DOCX + терминология TBX (панель терминов в UI, клик вставляет перевод)
8. ✅ Сегментация по предложениям (--sentences) + MT-подключение (OpenAI-compatible, MT→сегмент в UI)
9. ✅ WYSIWYG-чипы тегов в сетке, батч-MT («MT→все пустые»), термины глоссария в MT-промпте
10. ✅ Контекст соседей в MT, предперевод, сегментация с тегами, XLIFF 1.2/2.0 (чтение/запись), пакеты .sdlppx/.mqxlz + возврат, TM maintenance (правка/удаление/дедуп/TMX), режим ревью, словари LibreOffice/загрузка, статусы Trados, фильтры, поиск/замена, статистика, AutoSuggest, CM 102%, multi-TM, светлая тема
11. ✅ Второй эшелон: real-time QA + QA-профили + отчёты в файл, лимиты длины, MT-коннекторы DeepL/Google/Microsoft, RegEx в поиске/замене
12. ✅ Третий эшелон: drag&drop + ассоциации расширений, батч-предперевод по папке, alignment документов в ТМ, предпросмотр документа, нечёткое автопропускание (min% < 100)
13. Дальше по фидбеку: полноценный Track Changes с SDL-разметкой, ICU-plurals, мультифайловый project manager
