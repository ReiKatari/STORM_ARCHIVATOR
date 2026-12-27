<p align="center">
  <img src="assets/icon.png" width="128" height="128" alt="STORM ARCHIVATOR" />
</p>

<h1 align="center">STORM ARCHIVATOR</h1>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-SIMD%20%2B%20Rayon-orange?style=for-the-badge" alt="Rust" />
  <img src="https://img.shields.io/badge/UI-STORM%20HYPER%20VELVET-8B5CF6?style=for-the-badge" alt="UI" />
  <img src="https://img.shields.io/badge/Formats-160%2B-06B6D4?style=for-the-badge" alt="Formats" />
  <img src="https://img.shields.io/badge/Languages-16%20%2B%20RTL-10B981?style=for-the-badge" alt="Languages" />
  <img src="https://img.shields.io/badge/Platform-Windows%20x64-3B82F6?style=for-the-badge" alt="Platform" />
</p>

Сверхбыстрый многопоточный архиватор на языке Rust с фирменным интерфейсом **STORM HYPER VELVET** (**STORM AURORA FLUID NEXT**). Построен вокруг параллельного движка **HyperZIP** (формат `.zip` по умолчанию, `libdeflater` до уровня 12 и ZIP+Zstd), прямого параллельного **7Z** (`sevenz_fast` на базе `lzma-rust2` со словарями до `64 МБ` Bt4 и автоматическим фильтром **BCJ x86** для `.exe`/`.dll`), собственного чисто-Rust компрессора **RAR5 v50** (`rar5_compress`: LZ77 + канонический Хаффман `Method=1..5` вообще без установленного WinRAR + гибридный режим с `Rar.exe` при наличии), параллельного RFC-1952 **GZIP** (`.tar.gz`/`.gz`), **TAR.ZST** с многопоточным LDM-окном до `128 МБ`, **TAR.XZ** Extreme, **TAR.BR** `q=11`, блоков **LZ4** `4 МБ` и многопоточного **BZ2**. Поддерживает более 160 расширений (включая `.arch`, `.arch00..06`, `.arc`, `.asar`, `.pak`, `.vpk`, `.wad`, `.bsa`, `.ba2`, `.phar`, образы дисков и прошивок), тихую фоновую упаковку из контекстного меню Windows 11 без открытия окна (включая `.rar`, `.zip`, `.7z`, `.tar.zst`), запуск и просмотр файлов прямо из архива без распаковки в систему (Zero-Disk RAM Studio + HTTP Range-стриминг + эфемерная песочница `FILE_ATTRIBUTE_TEMPORARY` с автоочисткой), нативные SFX `.exe`, хранилище ключей **DPAPI** с привязкой к сайтам (`:Zone.Identifier`), полнотекстовый поиск внутри архивов, пакетную распаковку, древовидный проводник с сортировкой и экспортом списков, сравнение архивов, анализ дубликатов, проверку Защитником Windows, интерактивную **Инструкцию** с нумерованными маркерами и 9 канонических английских тем `MIDNIGHT`..`STORM`.

---

## Результаты реальных тестов скорости (МБ/с)

Измерения выполнены в фоновом режиме на одном и том же оборудовании (Intel Core i9-9900KS, 16 потоков, 64 ГБ ОЗУ) с полной верификацией каждого распакованного файла (все результаты `OK=True`; **RAR5** измерен на встроенном чисто-Rust компрессоре v50 без установленного WinRAR).

### Смешанный корпус проектов (147.2 МБ: код, JSON, лог 64 МБ, сжатые медиафайлы 24 МБ)

| Архиватор | Формат | Профиль | Коэфф. | Упаковка (МБ/с) | Распаковка (МБ/с) |
| :--- | :--- | :--- | :---: | :---: | :---: |
| **STORM ARCHIVATOR** | **TAR.LZ4** | **Turbo (lvl 1)** | 24.8% | **1345.0** | **791.1** |
| **STORM ARCHIVATOR** | **TAR.ZST** | **Turbo (lvl 2)** | 16.5% | **1297.3** | **739.3** |
| **STORM ARCHIVATOR** | **ZIP** | **Balanced (lvl 3)** | 16.9% | **1206.8** | **807.7** |
| **STORM ARCHIVATOR** | **TAR.GZ** | **Turbo (lvl 2)** | 21.4% | **1106.7** | **194.4** |
| **STORM ARCHIVATOR** | **ZIP** | **Turbo (lvl 2)** | 16.9% | **1085.0** | **624.0** |
| **STORM ARCHIVATOR** | **RAR5** | **Turbo (lvl 1, Rust v50)** | 16.4% | **847.7** | **512.3** |
| **STORM ARCHIVATOR** | **7Z** | **Turbo (lvl 1)** | 16.3% | **713.3** | **838.7** |
| **STORM ARCHIVATOR** | **RAR5** | **Balanced (lvl 3, Rust v50)** | 16.4% | **669.8** | **717.5** |
| **STORM ARCHIVATOR** | **7Z** | **Balanced (lvl 3)** | 16.3% | **528.5** | **909.7** |
| 7-Zip | ZIP | Default -mx=5 | 16.8% | 95.7 | 189.9 |
| 7-Zip | 7Z | Default -mx=5 | 16.3% | 41.7 | 188.9 |

### Одиночный крупный файл (128.0 МБ структурированных логов)

| Архиватор | Формат | Профиль | Коэфф. | Упаковка (МБ/с) | Распаковка (МБ/с) |
| :--- | :--- | :--- | :---: | :---: | :---: |
| **STORM ARCHIVATOR** | **ZIP** | **Balanced (lvl 3)** | 0.7% | **1444.6** | **753.3** |
| **STORM ARCHIVATOR** | **ZIP** | **Turbo (lvl 2)** | 0.7% | **1336.3** | **793.4** |
| **STORM ARCHIVATOR** | **RAR5** | **Balanced (lvl 3, Rust v50)** | 0.0% | **1111.3** | **985.8** |
| **STORM ARCHIVATOR** | **TAR.GZ** | **Turbo (lvl 2)** | 0.7% | **933.6** | **956.5** |
| **STORM ARCHIVATOR** | **TAR.LZ4** | **Turbo (lvl 1)** | 0.4% | **755.5** | **803.1** |
| **STORM ARCHIVATOR** | **RAR5** | **Turbo (lvl 1, Rust v50)** | 0.0% | **712.5** | **918.3** |
| **STORM ARCHIVATOR** | **TAR.ZST** | **Turbo (lvl 2)** | 0.0% | **702.9** | **852.2** |
| **STORM ARCHIVATOR** | **7Z** | **Balanced (lvl 3)** | 0.0% | **500.4** | **618.9** |
| **STORM ARCHIVATOR** | **7Z** | **Turbo (lvl 1)** | 0.0% | **495.0** | **769.6** |
| 7-Zip | ZIP | Default -mx=5 | 0.4% | 42.4 | 654.4 |
| 7-Zip | 7Z | Default -mx=5 | 0.0% | 165.3 | 659.9 |

### Игровые ассеты (160.0 МБ: 16 бандлов `.pak` по 10 МБ с несжатым XML-заголовком и сжатым телом)

| Архиватор | Формат | Профиль | Коэфф. | Упаковка (МБ/с) | Распаковка (МБ/с) |
| :--- | :--- | :--- | :---: | :---: | :---: |
| **STORM ARCHIVATOR** | **ZIP** | **Balanced (lvl 3)** | 100.0% | **1415.8** | **2565.1** |
| **STORM ARCHIVATOR** | **ZIP** | **Turbo (lvl 2)** | 100.0% | **1219.9** | **2031.7** |
| **STORM ARCHIVATOR** | **7Z** | **Balanced (lvl 3)** | 100.0% | **1192.6** | **1726.8** |
| **STORM ARCHIVATOR** | **7Z** | **Turbo (lvl 1)** | 100.0% | **1130.7** | **1739.7** |
| **STORM ARCHIVATOR** | **TAR.LZ4** | **Turbo (lvl 1)** | 100.0% | **955.8** | **811.5** |
| **STORM ARCHIVATOR** | **RAR5** | **Turbo (lvl 1, Rust v50)** | 100.0% | **871.6** | **2366.6** |
| **STORM ARCHIVATOR** | **RAR5** | **Balanced (lvl 3, Rust v50)** | 100.0% | **779.5** | **1914.6** |
| **STORM ARCHIVATOR** | **TAR.GZ** | **Turbo (lvl 2)** | 100.0% | **691.4** | **757.9** |
| **STORM ARCHIVATOR** | **TAR.ZST** | **Turbo (lvl 2)** | 99.9% | **631.9** | **725.6** |
| 7-Zip | ZIP | Default -mx=5 | 100.0% | 175.9 | 1048.3 |
| 7-Zip | 7Z | Default -mx=5 | 99.9% | 9.3 | 691.2 |

### Максимальное сжатие Ultra на реальном проекте (исходный код Rust + UI + исполняемые PE-файлы x64, 2.17 МБ)

| Архиватор | Формат и параметры | Размер | Коэфф. | Время (мс) | Проверка `7z t` |
| :--- | :--- | :---: | :---: | :---: | :---: |
| **STORM ARCHIVATOR** | **7Z Ultra (lvl 6, BCJ x86 + 64 МБ Bt4)** | **583.4 КБ** | **26.30%** | 1183 | OK |
| **STORM ARCHIVATOR** | **7Z Max (lvl 5, BCJ x86 + 32 МБ Bt4)** | **585.0 КБ** | **26.37%** | 942 | OK |
| **STORM ARCHIVATOR** | **TAR.XZ Ultra (lvl 6, Extreme)** | **585.9 КБ** | **26.41%** | 1525 | OK |
| **STORM ARCHIVATOR** | **TAR.BR Ultra (lvl 6, q=11, lgwin=24)** | **589.4 КБ** | **26.57%** | 6165 | OK |
| **STORM ARCHIVATOR** | **TAR.ZST Ultra (lvl 6, LDM 128 МБ)** | **613.3 КБ** | **27.64%** | 1258 | OK |
| **STORM ARCHIVATOR** | **ZIP Ultra (lvl 6, libdeflater 12)** | **719.0 КБ** | **32.41%** | **175** | OK |
| **STORM ARCHIVATOR** | **RAR5 Ultra (lvl 6, чистый Rust v50)** | **736.7 КБ** | **33.21%** | **189** | OK |
| 7-Zip | 7Z -mx=5 | 588.7 КБ | 26.53% | 609 | OK |
| 7-Zip | 7Z -mx=9 Ultra | 577.4 КБ | 26.02% | 651 | OK |
| 7-Zip | ZIP -mx=9 | 722.6 КБ | 32.57% | 740 | OK |

- На смешанном корпусе **STORM ARCHIVATOR (.zip Balanced)** достиг **1206.8 / 807.7 МБ/с** (`12.6x` быстрее 7-Zip ZIP по упаковке), **7Z Turbo** - **713.3 / 838.7 МБ/с** (`17.1x` быстрее 7-Zip 7Z), а нативный чисто-Rust **RAR5 v50 Turbo / Balanced** показал **847.7 / 512.3** и **669.8 / 717.5 МБ/с** при идентичной степени сжатия **16.4%**.
- На крупном файле **STORM ARCHIVATOR (.zip Balanced)** достиг **1444.6 МБ/с** (`34.1x` быстрее 7-Zip ZIP), **RAR5 Balanced (Rust v50)** - **1111.3 / 985.8 МБ/с**, **7Z Balanced** - **500.4 МБ/с** (`3.0x` быстрее 7-Zip 7Z).
- На реальном наборе с кодом и PE-бинарниками **STORM 7Z Ultra (BCJ x86 + 64 МБ)** обошел `7-Zip -mx=5` (**583.4 КБ** против **588.7 КБ**), а **STORM ZIP Ultra (libdeflater 12)** превзошел `7-Zip ZIP -mx=9` по сжатию (**719.0 КБ** против **722.6 КБ**) и оказался в **`4.2x` быстрее** (**175 мс** против **740 мс**).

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
  - **Параллельный движок 7Z (`sevenz_fast`)**: прямой вызов `lzma-rust2` (от `Fast/Hc4` 256 КБ на Turbo до `Normal/Bt4` `nice=273` со словарем `64 МБ` на Ultra, буфер 256 КБ, AVX2 `crc32fast`) + автоматический фильтр **BCJ x86 (`0x03030103`)** для `.exe`/`.dll`/`.sys`/`.ocx`/`.pyd`/`.so`; одновременное сжатие сбалансированных solid-блоков на Rayon (до `256 МБ` на Ultra), `Lzma2WriterMt` для крупных файлов, потоковый проход `COPY`, zero-copy `Mmap` + многопоточный `BlockDecoder` при распаковке и проверке.
  - **Нативный RAR5 v50 и гибридный режим (`rar5_compress` + `rar5_fast`)**: собственный чисто-Rust компрессор **RAR5 v50** (LZ77 + Package-Merge канонический Хаффман `Method=1..5`, словари `256 КБ..16 МБ`, `OldDist` LRU, ленивый поиск совпадений, параллельная упаковка файлов на Rayon - работает вообще без WinRAR и на 100% совместим с официальным `unrar` и `7-Zip`), а при наличии установленного `Rar.exe` - гибридные LPT-шарды и solid-словари до `-md128m`; гибридная распаковка `Mmap` + параллельный `unrar`.
  - **`ParallelLz4Writer`/`Reader`**: стандартные независимые блоки LZ4 `4 МБ` (`memmap2` + Rayon + обход несжимаемых блоков по энтропии `> 7.75`).
  - **`ParallelZstdWriter`/`Reader` + LDM Ultra**: конкатенированные фреймы RFC 8878 по `2 МБ` на быстрых профилях и многопоточный LDM (`window_log` 26/27 до `128 МБ`, уровни до `19`) на режимах `4..6`.
  - **`ParallelBz2Writer`**: многопоточная упаковка независимых потоков `.bz2` по `900 КБ` (уровни `1..9`).
  - **`ParallelGzipWriter` / `MultiGzDecoder`**: стандартный поток RFC-1952 (`.tar.gz` и `.gz`, уровни `0..9`) с полосным сжатием RFC-1951 и `crc32_combine`, полностью совместимый с `7z t` и `gzip`.
- **Запуск и просмотр из архива без распаковки в систему (`vrun.rs`)**:
  - **Уровень 1 (Zero-Disk RAM Studio)**: потоковая отдача изображений, видео, аудио, PDF, HTML и кода напрямую из ОЗУ по `GET /api/archive/stream` с поддержкой HTTP `206 Partial Content` (перемотка без записи на диск - буквально `0 Б` на диске) и встроенный полноэкранный лайтбокс с масштабом и поворотом.
  - **Уровень 2 (Эфемерная песочница)**: запуск `.exe`, скриптов, офисных и других внешних файлов через временную песочницу с флагом Windows `FILE_ATTRIBUTE_TEMPORARY` (приоритет RAM-кэша NTFS), автоматической подгрузкой соседних `.dll`/ресурсов для портативных приложений, отслеживанием всего дерева процессов через Windows Job Object и мгновенным удалением следов сразу после закрытия программы.
- **Тихая фоновая упаковка из контекстного меню Windows 11**: выбор пунктов "Упаковать в `.zip` / `.rar` / `.7z` / `.tar.zst`" в Проводнике выполняется полностью в фоне без открытия окна приложения и без перехвата фокуса, с отображением прогресса в подсказке трея, обновлением папки (`SHChangeNotify`) и тихим уведомлением по завершении.
- **Хранилище ключей DPAPI с привязкой к сайтам**: автоматическое определение источника архива из NTFS `:Zone.Identifier` (`HostUrl`/`ReferrerUrl`) и доменных подсказок в имени файла, криптографическая проверка каждого ключа без ложных срабатываний (`verify_archive_password`), автоподстановка при открытии/распаковке/просмотре/поиске/пакетной обработке, быстрое сохранение и выбор ключа из Проводника и формы упаковки.
- **Интеграция в Windows 11 (современное меню верхнего уровня)**: нативное расширение `storm_shell_ext.dll` (`IExplorerCommand` + `IEnumExplorerCommand`) в подписанном Sparse MSIX-пакете `storm_shell_ext.msix` - отображается прямо в основном блоке рядом с **WinRAR** (без перехода в "Показать дополнительные параметры") с 16-язычной локализацией, динамическими именами и множественным выбором файлов.
- **Прочие кодеки и контейнеры**: `sevenz-rust2`, `unrar` (RAR4/RAR5), `zstd`, `xz2`, `lz4_flex`, `brotli`, `bzip2`, `snap`, `tar`, `cab`, `ar`, `cfb`, `delharc`, `weezl`, нативные парсеры `.arch`/`.arch00..06`, `.arc`, `.asar`, `.pak`, `.vpk`, `.wad`, `.bsa`/`.ba2`, `.phar`, ISO-9660/Joliet, XAR XML TOC, CPIO, RPM, ARJ, UU/XX/B64 и мост `7z.exe` для VM/дисковых/прошивочных образов.
- **Нативные SFX `.exe`, диагностика и безопасность**: компактный стаб `storm_sfx.exe` с zero-copy `Mmap`, защитой от Zip-Bomb и полной проверкой `CRC-32` (проверен `--silent -o` и `7z t`); однопроходный SIMD-расчет `CRC32`, `MD5`, `SHA-1`, `SHA-256`, `SHA-512`, `BLAKE3` с автосверкой эталонного хэша; защита от Zip-Slip, анти-OOM границы для контейнеров и RAR-бомб, проверка подписи Authenticode (`WinVerifyTrust`) и обязательная сверка SHA-256 при автообновлении; атомарное сохранение настроек (`ReplaceFileW`), ротация логов с маскированием секретов и экспорт пакета диагностики (`--diag-export` / кнопка в настройках); проверка Защитником Windows; сейф паролей DPAPI с обнулением буферов памяти.
- **Интерфейс**: `tao` + `wry` (WebView2) + локальный `axum` API с токеном, CSP и SSE-телеметрией.

---

## Ключевые возможности

- **Формат по умолчанию `.zip` (HyperZIP)** + нативная упаковка `.tar.gz`, `.tar.lz4`, `.tar.zst`, `.7z`, `.asar`, `.pak`, `.iso` и SFX `.exe`.
- **Продвинутый проводник архивов**: виртуализированный список записей (мгновенный рендер архивов на десятки и сотни тысяч файлов без обрезки), переключение **Дерево / Список** (без дублей каталогов), хлебные крошки, переход `..`, сортировка по всем 7 колонкам, множественный выбор, переименование (`F2`), редактор комментариев, мгновенный предпросмотр текста/кода/изображений/hex из памяти и память геометрии окна между запусками.
- **Полнотекстовый поиск внутри архива (`Ctrl+F`)**: однопроходный `mmap` + параллельный `libdeflater` для поиска по именам и тексту файлов внутри ZIP (и потоковый поиск для остальных форматов) с фильтром по расширению, учетом регистра и переходом к найденной строке.
- **Пакетные инструменты**: пакетный конвертер, пакетная распаковка нескольких архивов сразу (с умной распаковкой, автоподбором из сейфа DPAPI и удалением исходников после успеха), сравнение архивов (Diff), анализатор объема и дубликатов, ремонт поврежденных `.zip`, разбивка/склейка томов `.001`, калькулятор и верификатор 6 хэшей.
- **Интеграция в Windows**: каскадное контекстное меню Проводника на 16 языках, ассоциация 160+ расширений, прогресс на панели задач (`ITaskbarList3`), темный системный трей без иконок, автообновление и Drag-and-Drop (с обходом UIPI).
- **Единый интерфейс STORM HYPER VELVET (STORM AURORA FLUID NEXT)**: компактная сетка `HYPER COMPACT PRO` (`30px` контролы, `7px` радиус, `28px` 3-зонный статусбар, `204px` сворачиваемый сайдбар `Ctrl+B`), бархатное выделение `VELVET NEUMORPH`, тонкая `1px` видимая огранка полей без засветов, жирные названия полей и столбцов, гармоничные цвета кнопок с единым белым текстом `#ffffff` (WCAG AA `>= 4.5:1`), 0 сокращений, 3-строчные плитки иконок по полным словам с единым авторазмером, синхронизация оформления экосистемы (`ecosystem_profile.json`), уважение `prefers-reduced-motion`, интерактивная **Инструкция** (`.guide-shell`, 4 главы с `.guide-box`/`.guide-pin` и `F1`), 9 канонических английских тем (`MIDNIGHT`..`STORM`), 13 круглых акцентов, 11 встроенных шрифтов с `Century Gothic` по умолчанию, живое превью оформления при наведении, центрированные выпадающие списки `.ss-portal`, 16 языков с 100% покрытием и RTL (`ar`, `ur`), региональное форматирование дат и адаптивные `ResizeObserver`-графики.

---

## Поддерживаемые форматы (160+ расширений)

| Категория | Упаковка + распаковка + просмотр | Распаковка + просмотр |
| :--- | :--- | :--- |
| Основные и игровые | `.zip`, `.rar` (чистый Rust v50), `.7z`, `.tar`, `.cab`, `.ar`, `.cpio`, `.iso`, `.asar`, `.pak`, `.exe` (SFX) | `.cbr`, `.r00`, `.arch`, `.arch00..06`, `.arc`, `.vpk`, `.wad`, `.bsa`, `.ba2`, `.phar`, `.lha`, `.lzh`, `.arj`, `.xar`, `.pkg` |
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
storm_archivator.exe --diag-export diagnostics.zip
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
