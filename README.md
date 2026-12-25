<p align="center">
  <img src="assets/icon.png" width="128" height="128" alt="STORM ARCHIVATOR" />
</p>

<h1 align="center">STORM ARCHIVATOR</h1>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-SIMD%20%2B%20Rayon-orange?style=for-the-badge" alt="Rust" />
  <img src="https://img.shields.io/badge/UI-STORM%20AURORA%20FLUID-8B5CF6?style=for-the-badge" alt="UI" />
  <img src="https://img.shields.io/badge/Formats-160%2B-06B6D4?style=for-the-badge" alt="Formats" />
  <img src="https://img.shields.io/badge/Languages-16%20%2B%20RTL-10B981?style=for-the-badge" alt="Languages" />
  <img src="https://img.shields.io/badge/Platform-Windows%20x64-3B82F6?style=for-the-badge" alt="Platform" />
</p>

Сверхбыстрый многопоточный архиватор на языке Rust с фирменным интерфейсом **STORM AURORA FLUID**. Построен вокруг параллельного движка **HyperZIP** (формат `.zip` по умолчанию) с трехстадийным конвейером, 3-точечным **Smart Auto-Store**, многоблочным параллельным **7Z** (LZMA2 MT + `Mmap` + `BlockDecoder`), многопоточным **RAR5** (параллельная распаковка и оптимизированный `-ma5/-mt/-ms`), параллельным RFC-1952 **GZIP** (`.tar.gz`/`.gz`), блоками **LZ4** `4 МБ`, многофреймовым **ZSTD** и многопоточным **BZ2**. Поддерживает более 160 расширений (включая `.arch`, `.arch00..06`, `.arc`, `.asar`, `.pak`, `.vpk`, `.wad`, `.bsa`, `.ba2`, `.phar`, образы дисков и прошивок), нативные SFX `.exe`, хранилище ключей **DPAPI** с привязкой к сайтам (`:Zone.Identifier`), современное контекстное меню Windows 11 на верхнем уровне (в одном блоке с WinRAR), полнотекстовый поиск внутри архивов, пакетную распаковку, древовидный проводник с сортировкой и экспортом списков, сравнение архивов, анализ дубликатов, проверку Защитником Windows, интерактивную **Инструкцию** с нумерованными маркерами и 9 канонических английских тем `MIDNIGHT`..`STORM`.

---

## Результаты реальных тестов скорости (МБ/с)

Измерения выполнены в фоновом режиме на одном и том же оборудовании (Intel Core i9-9900KS, 16 потоков, 64 ГБ ОЗУ) с полной верификацией каждого распакованного файла (все 33 результата `OK=True`).

### Смешанный корпус проектов (147.2 МБ: код, JSON, лог 64 МБ, сжатые медиафайлы 24 МБ)

| Архиватор | Формат | Профиль | Коэфф. | Упаковка (МБ/с) | Распаковка (МБ/с) |
| :--- | :--- | :--- | :---: | :---: | :---: |
| **STORM ARCHIVATOR** | **TAR.LZ4** | **Turbo (lvl 1)** | 21.1% | **825.3** | **291.3** |
| **STORM ARCHIVATOR** | **ZIP** | **Turbo (lvl 2)** | 16.9% | **715.7** | **467.8** |
| **STORM ARCHIVATOR** | **ZIP** | **Balanced (lvl 3)** | 16.9% | **698.0** | **506.6** |
| **STORM ARCHIVATOR** | **TAR.GZ** | **Turbo (lvl 2)** | 20.8% | **633.0** | **512.5** |
| **STORM ARCHIVATOR** | **TAR.ZST** | **Turbo (lvl 2)** | 16.4% | **615.6** | **479.0** |
| **STORM ARCHIVATOR** | **7Z** | **Balanced (lvl 3)** | 16.3% | **318.8** | **472.2** |
| **STORM ARCHIVATOR** | **7Z** | **Turbo (lvl 1)** | 16.3% | **256.7** | **468.7** |
| **STORM ARCHIVATOR** | **RAR5** | **Turbo MT (-m3)** | 16.4% | **71.2** | **241.8** |
| 7-Zip | ZIP | Default -mx=5 | 16.8% | 55.6 | 118.4 |
| 7-Zip | 7Z | Default -mx=5 | 16.3% | 25.9 | 126.4 |
| WinRAR | RAR5 | Default -m3 | 16.4% | 43.1 | 151.2 |

### Одиночный крупный файл (128.0 МБ структурированных логов)

| Архиватор | Формат | Профиль | Коэфф. | Упаковка (МБ/с) | Распаковка (МБ/с) |
| :--- | :--- | :--- | :---: | :---: | :---: |
| **STORM ARCHIVATOR** | **ZIP** | **Turbo (lvl 2)** | 0.7% | **1101.6** | **508.9** |
| **STORM ARCHIVATOR** | **ZIP** | **Balanced (lvl 3)** | 0.7% | **903.7** | **518.8** |
| **STORM ARCHIVATOR** | **TAR.LZ4** | **Turbo (lvl 1)** | 0.4% | **692.3** | **516.7** |
| **STORM ARCHIVATOR** | **TAR.ZST** | **Turbo (lvl 2)** | 0.0% | **546.1** | **459.9** |
| **STORM ARCHIVATOR** | **TAR.GZ** | **Turbo (lvl 2)** | 0.7% | **530.9** | **512.5** |
| **STORM ARCHIVATOR** | **7Z** | **Balanced (lvl 3)** | 0.0% | **285.7** | **288.0** |
| **STORM ARCHIVATOR** | **7Z** | **Turbo (lvl 1)** | 0.0% | **273.3** | **293.1** |
| **STORM ARCHIVATOR** | **RAR5** | **Turbo MT (-m3)** | 0.0% | **66.0** | **692.6** |
| 7-Zip | ZIP | Default -mx=5 | 0.4% | 17.4 | 207.5 |
| 7-Zip | 7Z | Default -mx=5 | 0.0% | 63.0 | 186.8 |
| WinRAR | RAR5 | Default -m3 | 0.0% | 58.1 | 362.8 |

### Игровые ассеты (160.0 МБ: 16 бандлов `.pak` по 10 МБ с несжатым XML-заголовком и сжатым телом)

| Архиватор | Формат | Профиль | Коэфф. | Упаковка (МБ/с) | Распаковка (МБ/с) |
| :--- | :--- | :--- | :---: | :---: | :---: |
| **STORM ARCHIVATOR** | **ZIP** | **Turbo (lvl 2)** | 100.0% | **687.2** | **1598.8** |
| **STORM ARCHIVATOR** | **ZIP** | **Balanced (lvl 3)** | 100.0% | **661.3** | **1123.7** |
| **STORM ARCHIVATOR** | **TAR.LZ4** | **Turbo (lvl 1)** | 100.0% | **350.7** | **304.4** |
| **STORM ARCHIVATOR** | **7Z** | **Turbo (lvl 1)** | 100.0% | **309.7** | **575.3** |
| **STORM ARCHIVATOR** | **TAR.ZST** | **Turbo (lvl 2)** | 99.9% | **254.3** | **298.4** |
| **STORM ARCHIVATOR** | **TAR.GZ** | **Turbo (lvl 2)** | 100.0% | **229.8** | **262.8** |
| **STORM ARCHIVATOR** | **RAR5** | **Turbo MT (-m3)** | 100.0% | **134.7** | **286.6** |
| **STORM ARCHIVATOR** | **7Z** | **Balanced (lvl 3)** | 100.0% | **117.2** | **474.8** |
| 7-Zip | ZIP | Default -mx=5 | 100.0% | 33.2 | 175.4 |
| 7-Zip | 7Z | Default -mx=5 | 99.9% | 1.3 | 25.8 |
| WinRAR | RAR5 | Default -m3 | 100.0% | 2.6 | 56.7 |

- На смешанном корпусе **STORM ARCHIVATOR (.tar.lz4 Turbo)** достиг **825.3 МБ/с**, **ZIP Turbo** - **715.7 МБ/с** (`12.9x` быстрее 7-Zip ZIP), **TAR.GZ Turbo** - **633.0 МБ/с** (`11.4x` быстрее 7-Zip ZIP), **7Z Balanced** - **318.8 / 472.2 МБ/с** (`12.3x` быстрее упаковка и `3.7x` быстрее распаковка, чем у 7-Zip 7Z), а **RAR5 Turbo MT** - **71.2 / 241.8 МБ/с** (`1.65x` / `1.60x` быстрее WinRAR Default).
- На крупном файле **STORM ARCHIVATOR (.zip Turbo)** достиг **1101.6 МБ/с** (`63.3x` быстрее 7-Zip ZIP), **7Z Balanced** - **285.7 МБ/с** (`4.5x` быстрее 7-Zip 7Z), а **RAR5 Turbo MT** показал **692.6 МБ/с** распаковки (`1.91x` быстрее WinRAR Default).
- На игровых бандлах **STORM ARCHIVATOR (.zip Turbo)** показал **687.2 / 1598.8 МБ/с** (`20.7x` быстрее 7-Zip ZIP), **7Z Turbo** - **309.7 / 575.3 МБ/с** (`238x` быстрее 7-Zip 7Z), а **RAR5 Turbo MT** - **134.7 / 286.6 МБ/с** (`51.8x` быстрее WinRAR Default).

---

## Технологический стек и архитектура

- **Ядро и производительность**: Rust (edition 2021), `rayon`, `crossbeam-channel`, `memmap2` (zero-copy отображение архивов в память), `FILE_FLAG_SEQUENTIAL_SCAN`, фоновый поток телеметрии `sysinfo`, `tokio`.
- **Движок HyperZIP**:
  - **Path A (малые файлы < 4 МБ)**: сортировка по пути для локальности NTFS MFT, параллельная упаковка через `libdeflater` (SIMD/AVX2) и нативный параллельный Zstd-in-ZIP (`METHOD_ZSTD = 93`).
  - **Path B1 (средние auto-store файлы 4..32 МБ)**: параллельное чтение и расчет CRC32 с последовательной записью без `seek`/`flush`.
  - **Path B2 (крупные файлы > 32 МБ и сжимаемые >= 4 МБ)**: трехстадийный перекрывающийся конвейер `Reader -> выделенные воркеры Rayon -> упорядоченный Writer (BTreeMap)` с адаптивными блоками RFC-1951 (`BTYPE=00`) и объединением CRC32 через матрицу Галуа GF(2) (`crc32_combine`).
  - **Smart Auto-Store (3 точки + пробное сжатие)**: анализ энтропии Шеннона на отметках 15%, 50%, 85% плюс пробное сжатие 16 КБ на уровне 1.
  - **HyperUnpack и проверка CRC**: адаптивный порог AVX2 `libdeflater` до `128 МБ` (в зависимости от лимита ОЗУ), буферы копирования 1 МБ, пропуск Base64 для чистых ASCII-имен при листинге и сохранение временных меток DOS.
- **Параллельные 7Z, RAR5, LZ4, ZSTD, BZ2 и GZIP**:
  - **Многоблочный параллельный 7Z**: предварительная параллельная классификация **Smart Auto-Store** и непрерывный `COPY`-проход без фрагментации solid-блоков, сортировка `(расширение, размер)`, разбиение на сбалансированные multi-solid блоки LZMA2 MT, параллельное предчтение файлов `<= 4 МБ`, `BufWriter 4 МБ`, zero-copy `Mmap` + многопоточный `BlockDecoder` при распаковке и проверке в памяти.
  - **Оптимизированный RAR5**: упаковка через `-ma5 -mt<N> -ep1` с автовыборкой несжимаемых расширений (`-ms`) через Smart Auto-Store; параллельная распаковка non-solid архивов через несколько дескрипторов UnRAR и отвязанный пул записи `crossbeam_channel`.
  - **`ParallelLz4Writer`/`Reader`**: стандартные независимые блоки LZ4 `4 МБ` (`memmap2` + Rayon + обход несжимаемых блоков по энтропии `> 7.75`).
  - **`ParallelZstdWriter`/`Reader`**: конкатенированные фреймы RFC 8878 по `2 МБ` с многопоточной упаковкой и распаковкой.
  - **`ParallelBz2Writer`**: многопоточная упаковка независимых потоков `.bz2` по `900 КБ`.
  - **`ParallelGzipWriter` / `MultiGzDecoder`**: стандартный однопоточный поток RFC-1952 (`.tar.gz` и `.gz`) с полосным сжатием RFC-1951 и `crc32_combine`, полностью совместимый с `7z t` и `gzip`.
- **Хранилище ключей DPAPI с привязкой к сайтам**: автоматическое определение источника архива из NTFS `:Zone.Identifier` (`HostUrl`/`ReferrerUrl`) и доменных подсказок в имени файла, криптографическая проверка каждого ключа без ложных срабатываний (`verify_archive_password`), автоподстановка при открытии/распаковке/просмотре/поиске/пакетной обработке, быстрое сохранение и выбор ключа из Проводника и формы упаковки.
- **Интеграция в Windows 11 (современное меню верхнего уровня)**: нативное расширение `storm_shell_ext.dll` (`IExplorerCommand` + `IEnumExplorerCommand`) в подписанном Sparse MSIX-пакете `storm_shell_ext.msix` - отображается прямо в основном блоке рядом с **WinRAR** (без перехода в "Показать дополнительные параметры") с 16-язычной локализацией, динамическими именами и множественным выбором файлов.
- **Прочие кодеки и контейнеры**: `sevenz-rust2`, `unrar` (RAR4/RAR5), `zstd`, `xz2`, `lz4_flex`, `brotli`, `bzip2`, `snap`, `tar`, `cab`, `ar`, `cfb`, `delharc`, `weezl`, нативные парсеры `.arch`/`.arch00..06`, `.arc`, `.asar`, `.pak`, `.vpk`, `.wad`, `.bsa`/`.ba2`, `.phar`, ISO-9660/Joliet, XAR XML TOC, CPIO, RPM, ARJ, UU/XX/B64 и мост `7z.exe` для VM/дисковых/прошивочных образов.
- **Нативные SFX `.exe` и безопасность**: компактный стаб `storm_sfx.exe` (проверен `--silent -o` и `7z t`); однопроходный SIMD-расчет `CRC32`, `MD5`, `SHA-1`, `SHA-256`, `SHA-512`, `BLAKE3` с автосверкой эталонного хэша; защита от Zip-Slip; проверка Защитником Windows; сейф паролей DPAPI с автоподбором.
- **Интерфейс**: `tao` + `wry` (WebView2) + локальный `axum` API с токеном, CSP и SSE-телеметрией.

---

## Ключевые возможности

- **Формат по умолчанию `.zip` (HyperZIP)** + нативная упаковка `.tar.gz`, `.tar.lz4`, `.tar.zst`, `.7z`, `.asar`, `.pak`, `.iso` и SFX `.exe`.
- **Продвинутый проводник архивов**: переключение **Дерево / Список** (без дублей каталогов), хлебные крошки, переход `..`, сортировка по всем 7 колонкам, множественный выбор, переименование (`F2`), редактор комментариев, мгновенный предпросмотр текста/кода/изображений/hex из памяти.
- **Полнотекстовый поиск внутри архива (`Ctrl+F`)**: однопроходный `mmap` + параллельный `libdeflater` для поиска по именам и тексту файлов внутри ZIP (и потоковый поиск для остальных форматов) с фильтром по расширению, учетом регистра и переходом к найденной строке.
- **Пакетные инструменты**: пакетный конвертер, пакетная распаковка нескольких архивов сразу (с умной распаковкой, автоподбором из сейфа DPAPI и удалением исходников после успеха), сравнение архивов (Diff), анализатор объема и дубликатов, ремонт поврежденных `.zip`, разбивка/склейка томов `.001`, калькулятор и верификатор 6 хэшей.
- **Интеграция в Windows**: каскадное контекстное меню Проводника на 16 языках, ассоциация 160+ расширений, прогресс на панели задач (`ITaskbarList3`), темный системный трей без иконок, автообновление и Drag-and-Drop (с обходом UIPI).
- **Единый интерфейс STORM AURORA FLUID**: кнопка-бутерброд сворачивания сайдбара (`Ctrl+B`), единый 3-зонный футер, интерактивная **Инструкция** (`.guide-shell`, 4 главы с подсветкой зон `.guide-box`, круглыми маркерами `.guide-pin` `1..N`, переходом в раздел и `F1`), 9 канонических непереводимых английских тем (`MIDNIGHT`, `NIGHT`, `DARK`, `DAY`, `FANTASY`, `CYBERPUNK`, `WARHAMMER 40K`, `ELEMENTAL`, `STORM`), 13 круглых акцентов, 11 встроенных шрифтов с `Century Gothic` по умолчанию, живое превью оформления при наведении, центрированные выпадающие списки `.ss-portal`, 16 языков с 100% покрытием и RTL (`ar`, `ur`), региональное форматирование дат (`dd.MM.yyyy HH:mm` для `ru`/`be`/`uk`/`de` и `Intl.DateTimeFormat` для остальных локалей), структурированная форма упаковки в 3 секциях и адаптивные `ResizeObserver`-графики без обрезки на высоких DPI.

---

## Поддерживаемые форматы (160+ расширений)

| Категория | Упаковка + распаковка + просмотр | Распаковка + просмотр |
| :--- | :--- | :--- |
| Основные и игровые | `.zip`, `.7z`, `.tar`, `.cab`, `.ar`, `.cpio`, `.iso`, `.asar`, `.pak`, `.exe` (SFX) | `.rar`, `.cbr`, `.r00`, `.arch`, `.arch00..06`, `.arc`, `.vpk`, `.wad`, `.bsa`, `.ba2`, `.phar`, `.lha`, `.lzh`, `.arj`, `.xar`, `.pkg` |
| Сжатые потоки | `.tar.zst`, `.tzst`, `.tar.gz`, `.tgz`, `.tar.xz`, `.txz`, `.tar.bz2`, `.tbz2`, `.tbz`, `.tar.lz4`, `.tlz4`, `.tar.br`, `.tbr`, `.zst`, `.zstd`, `.gz`, `.gzip`, `.xz`, `.bz2`, `.bzip2`, `.lz4`, `.br`, `.sz` | `.tar.lzma`, `.tlz`, `.tar.lz`, `.tar.z`, `.taz`, `.lzma`, `.lz`, `.z`, `.uue`, `.uu`, `.xxe`, `.b64` |
| Пакеты и приложения | `.jar`, `.war`, `.ear`, `.apk`, `.aab`, `.xpi`, `.crx`, `.whl`, `.nupkg`, `.vsix`, `.epub`, `.cbz`, `.cbt`, `.cb7`, `.docx`, `.xlsx`, `.pptx`, `.odt`, `.ods`, `.odp`, `.kmz`, `.fbz` | `.deb`, `.rpm`, `.msi`, `.msp`, `.wim`, `.esd`, `.swm`, `.chm`, `.dmg`, `.squashfs`, `.cramfs`, `.zpaq`, `.001`, `.appx`, `.msix`, `.ipk`, `.snupkg` |
| Образы дисков и VM (мост 7-Zip) | - | `.vhd`, `.vhdx`, `.vmdk`, `.vdi`, `.qcow`, `.qcow2`, `.img`, `.udf`, `.fat`, `.ntfs`, `.ext`, `.ext2`, `.ext3`, `.ext4`, `.gpt`, `.mbr`, `.hfs`, `.hfsx`, `.apfs`, `.elf`, `.pe`, `.macho`, `.uefi`, `.nsis` |

---

## Скриншоты

<details>
<summary><b>Открыть галерею скриншотов</b></summary>

| Обзор архива (дерево, сортировка, поиск, экспорт) | Многозадачная очередь и график скорости |
| :---: | :---: |
| ![Archive Explorer](assets/screenshots/main_explorer.png) | ![Tasks and Speed](assets/screenshots/pack_tasks.png) |

| Встроенный тест скорости против WinRAR и 7-Zip | Настройки и канонические английские темы |
| :---: | :---: |
| ![Speed Benchmark](assets/screenshots/benchmark.png) | ![Settings](assets/screenshots/settings.png) |

| Интерактивная инструкция с маркерами |
| :---: |
| ![Interactive Guide](assets/screenshots/guide.png) |

</details>

---

## Установка и сборка

### Готовые сборки
- **Установщик Windows**: скачайте `*_Setup.exe` со страницы релизов и запустите мастер установки (доступны стандартный режим в `C:\Program Files\STORM ARCHIVATOR` и портативный режим, создание ярлыков, регистрация контекстного меню и ассоциаций).
- **Портативная версия**: распакуйте `*_Portable.zip` в любую папку (рядом с исполняемым файлом уже создан маркер `.portable`, `storm_sfx.exe` и каталог `data/`, без записей в реестр).

### Сборка из исходников
```powershell
cargo test -j 4
cargo build --release -j 4
```

### Командная строка
```powershell
storm_archivator.exe --cli-pack zip turbo 2 output.zip C:\source_folder
storm_archivator.exe --cli-pack tar.gz turbo 2 output.tar.gz C:\source_folder
storm_archivator.exe --cli-pack sfx turbo 3 setup_out.exe C:\source_folder
storm_archivator.exe --cli-extract turbo output.zip C:\extract_dir
storm_archivator.exe --cli-test output.zip
storm_archivator.exe --cli-list output.zip
storm_archivator.exe --cli-bench
```

---

## Локализация (16 языков)

<details><summary>Deutsch</summary>Ultraschneller Multithread-Archivierer in Rust mit HyperZIP, parallelem GZIP (`.tar.gz`/`.gz`), 4-MB-LZ4, 160+ Formaten, Volltextsuche, Stapel-Entpacker, Baumansicht, kanonischen englischen Themennamen und interaktiver Anleitung.</details>
<details><summary>English</summary>Ultra-fast multi-threaded Rust archiver with HyperZIP, parallel RFC-1952 GZIP (`.tar.gz`/`.gz`), 4 MB LZ4 frames, 160+ formats, full-text archive search, batch multi-archive extractor, tree/flat Explorer with sorting and CSV/JSON/TXT export, canonical English theme names (`MIDNIGHT`..`STORM`), and interactive numbered walkthrough guide.</details>
<details><summary>Español</summary>Archivador multihilo ultrarrápido en Rust con HyperZIP, GZIP paralelo (`.tar.gz`/`.gz`), LZ4 de 4 MB, 160+ formatos, búsqueda de contenido, extracción múltiple por lotes, vista en árbol, temas en inglés canónicos y guía interactiva numerada.</details>
<details><summary>Français</summary>Archiveur multithread ultra-rapide en Rust avec HyperZIP, GZIP parallèle (`.tar.gz`/`.gz`), LZ4 4 Mo, 160+ formats, recherche plein texte, extraction multiple, arborescence triable, thèmes anglais canoniques et guide interactif numéroté.</details>
<details><summary>Italiano</summary>Archiviatore multithread ultra-veloce in Rust con HyperZIP, GZIP parallelo (`.tar.gz`/`.gz`), LZ4 4 MB, 160+ formati, ricerca nel contenuto, estrazione multipla batch, vista ad albero, temi inglesi canonici e guida interattiva numerata.</details>
<details><summary>Português (Brasil)</summary>Compactador multithread ultrarrápido em Rust com HyperZIP, GZIP paralelo (`.tar.gz`/`.gz`), LZ4 4 MB, 160+ formatos, busca de conteúdo, extração múltipla em lote, visão em árvore, temas canônicos em inglês e guia interativo numerado.</details>
<details><summary>Tiếng Việt</summary>Trình nén đa luồng siêu tốc bằng Rust với HyperZIP, GZIP song song (`.tar.gz`/`.gz`), LZ4 4 MB, 160+ định dạng, tìm toàn văn, giải nén hàng loạt, chế độ cây, tên chủ đề tiếng Anh chuẩn và hướng dẫn tương tác có đánh số.</details>
<details><summary>Беларуская</summary>Звышхуткі шматпаточны архіватар на Rust з HyperZIP, паралельным GZIP (`.tar.gz`/`.gz`), LZ4 4 МБ, 160+ фарматамі, поўнатэкставым пошукам, пакетнай распакоўкай, дрэвам папак, кананічнымі англійскімі назвамі тэм і інтэрактыўнай інструкцыяй.</details>
<details><summary>Русский</summary>Сверхбыстрый многопоточный архиватор на Rust с движком HyperZIP, параллельным GZIP (`.tar.gz`/`.gz`), блоками LZ4 4 МБ, 160+ форматами, полнотекстовым поиском внутри архивов, пакетной распаковкой, древовидным проводником с сортировкой и экспортом списков, каноническими английскими темами (`MIDNIGHT`..`STORM`) и интерактивной Инструкцией с маркерами.</details>
<details><summary>Українська</summary>Надшвидкий багатопотоковий архіватор на Rust з HyperZIP, паралельним GZIP (`.tar.gz`/`.gz`), LZ4 4 МБ, 160+ форматами, повнотекстовим пошуком, пакетним розпакуванням, деревом папок, канонічними англійськими назвами тем та інтерактивною інструкцією.</details>
<details><summary>اردو</summary>Rust پر مبنی انتہائی تیز آرکائیور، HyperZIP، متوازی GZIP (`.tar.gz`/`.gz`)، 4 MB LZ4، 160+ فارمیٹس، مکمل متن تلاش، بیچ ایکسٹریکشن، ٹری ویو، معیاری انگریزی تھیم نام اور انٹرایکٹو رہنمائی کے ساتھ۔</details>
<details><summary>العربية</summary>أداة أرشفة متعددة الخيوط فائقة السرعة بلغة Rust مع HyperZIP وGZIP المتوازي (`.tar.gz`/`.gz`) وLZ4 بحجم 4 ميجابايت وأكثر من 160 صيغة وبحث في المحتوى واستخراج دفعي وعرض شجري وأسماء سمات إنجليزية قياسية ودليل تفاعلي مرقم.</details>
<details><summary>हिन्दी</summary>HyperZIP, समानांतर GZIP (`.tar.gz`/`.gz`), 4 MB LZ4, 160+ फ़ॉर्मेट, पूर्ण-टेक्स्ट खोज, बैच एक्सट्रैक्शन, ट्री व्यू, मानक अंग्रेज़ी थीम नाम और इंटरैक्टिव गाइड के साथ Rust में बना अति-तीव्र आर्काइवर।</details>
<details><summary>বাংলা</summary>HyperZIP, সমান্তরাল GZIP (`.tar.gz`/`.gz`), 4 MB LZ4, 160+ ফরম্যাট, পূর্ণ-টেক্সট অনুসন্ধান, ব্যাচ এক্সট্রাকশন, ট্রি ভিউ, প্রমিত ইংরেজি থিম নাম এবং ইন্টারঅ্যাক্টিভ গাইড সহ Rust-এ তৈরি অতি-দ্রুত আর্কাইভার।</details>
<details><summary>日本語</summary>HyperZIP、並列GZIP（`.tar.gz`/`.gz`）、4MB LZ4、160以上の形式、アーカイブ内全文検索、一括展開、ツリー表示・ソート・出力、英語大文字の正規テーマ名、番号付きインタラクティブガイドを備えたRust製超高速アーカイバー。</details>
<details><summary>简体中文</summary>基于 Rust 的极速多线程压缩工具，搭载 HyperZIP、并行 GZIP（`.tar.gz`/`.gz`）、4 MB LZ4、支持 160+ 格式、压缩包内全文搜索、批量解压、树形浏览与导出、统一英文大写主题名及带编号标注的交互式使用指南。</details>

---

## Благодарности

- Сообществам и авторам открытых библиотек экосистемы Rust: `libdeflater`, `zlib-rs` / `flate2`, `sevenz-rust2`, `unrar`, `zstd`, `xz2`, `lz4_flex`, `brotli`, `bzip2`, `snap`, `tar`, `cab`, `ar`, `cfb`, `delharc`, `weezl`, `rayon`, `blake3`, `tao`, `wry`, `axum`, `tokio`.
