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

Сверхбыстрый многопоточный архиватор на языке Rust с фирменным интерфейсом **STORM AURORA FLUID**. Построен вокруг параллельного движка **HyperZIP** (формат `.zip` по умолчанию) с трехстадийным конвейером, 3-точечным **Smart Auto-Store**, параллельным однопоточным RFC-1952 **GZIP** (`.tar.gz`/`.gz`), блоками LZ4 `4 МБ`, параллельным чтением и распаковкой TAR и solid-батчингом 7Z. Поддерживает более 160 расширений (включая `.arch`, `.arch00..06`, `.arc`, `.asar`, `.pak`, `.vpk`, `.wad`, `.bsa`, `.ba2`, `.phar`, образы дисков и прошивок), нативные SFX `.exe`, полнотекстовый поиск внутри архивов, пакетную распаковку, древовидный проводник с сортировкой и экспортом списков, сравнение архивов, анализ дубликатов, проверку Защитником Windows, интерактивную **Инструкцию** с нумерованными маркерами и канонические английские темы `MIDNIGHT`..`STORM`.

---

## Результаты реальных тестов скорости (МБ/с)

Измерения выполнены в фоновом режиме на одном и том же оборудовании (Intel Core i9-9900KS, 16 потоков, 64 ГБ ОЗУ) с полной верификацией каждого распакованного файла (все 27 результатов `OK=True`). Замер выполнен одновременно при фоновой нагрузке на ЦП; абсолютные скорости конкурентов также снижались пропорционально, а относительное преимущество **STORM ARCHIVATOR** оставалось многократным на всех трех корпусах.

### Смешанный корпус проектов (147.2 МБ: код, JSON, лог 64 МБ, сжатые медиафайлы 24 МБ)

| Архиватор | Формат | Профиль | Размер (МБ) | Коэфф. | Упаковка (МБ/с) | Распаковка (МБ/с) |
| :--- | :--- | :--- | :---: | :---: | :---: | :---: |
| **STORM ARCHIVATOR** | **TAR.LZ4** | **Turbo** | 24.7 | 16.8% | **599.4** | **384.1** |
| **STORM ARCHIVATOR** | **TAR.GZ** | **Turbo** | 28.5 | 19.3% | **327.7** | **288.9** |
| **STORM ARCHIVATOR** | **ZIP** | **Balanced** | 24.9 | 16.9% | **327.6** | **262.1** |
| **STORM ARCHIVATOR** | **ZIP** | **Turbo** | 24.9 | 16.9% | **316.9** | **259.8** |
| **STORM ARCHIVATOR** | **TAR.ZST** | **Turbo** | 24.2 | 16.4% | **183.8** | **321.3** |
| **STORM ARCHIVATOR** | **7Z** | **Balanced** | 24.0 | 16.3% | **74.5** | **49.0** |
| WinRAR | RAR5 | Default | 24.2 | 16.4% | 45.1 | 143.3 |
| 7-Zip | ZIP | Default | 24.7 | 16.8% | 34.3 | 66.7 |
| 7-Zip | 7Z | Default | 24.0 | 16.3% | 21.3 | 106.0 |

### Одиночный крупный файл (128.0 МБ структурированных логов)

| Архиватор | Формат | Профиль | Размер (МБ) | Коэфф. | Упаковка (МБ/с) | Распаковка (МБ/с) |
| :--- | :--- | :--- | :---: | :---: | :---: | :---: |
| **STORM ARCHIVATOR** | **ZIP** | **Turbo** | 0.94 | 0.7% | **993.9** | **456.2** |
| **STORM ARCHIVATOR** | **TAR.LZ4** | **Turbo** | 0.49 | 0.4% | **742.0** | **658.6** |
| **STORM ARCHIVATOR** | **ZIP** | **Balanced** | 0.94 | 0.7% | **528.0** | **290.1** |
| **STORM ARCHIVATOR** | **TAR.ZST** | **Turbo** | 0.01 | 0.01% | **485.0** | **405.4** |
| **STORM ARCHIVATOR** | **TAR.GZ** | **Turbo** | 0.95 | 0.7% | **453.1** | **629.3** |
| **STORM ARCHIVATOR** | **7Z** | **Balanced** | 0.03 | 0.02% | **254.3** | **434.4** |
| WinRAR | RAR5 | Default | 0.01 | 0.0% | 50.3 | 334.3 |
| 7-Zip | 7Z | Default | 0.02 | 0.01% | 36.2 | 173.2 |
| 7-Zip | ZIP | Default | 0.52 | 0.4% | 15.5 | 366.7 |

### Игровые ассеты (160.0 МБ: 16 бандлов `.pak` по 10 МБ с несжатым XML-заголовком и сжатым телом)

| Архиватор | Формат | Профиль | Размер (МБ) | Коэфф. | Упаковка (МБ/с) | Распаковка (МБ/с) |
| :--- | :--- | :--- | :---: | :---: | :---: | :---: |
| **STORM ARCHIVATOR** | **ZIP** | **Balanced** | 160.0 | 100.0% | **607.0** | **837.1** |
| **STORM ARCHIVATOR** | **ZIP** | **Turbo** | 160.0 | 100.0% | **390.3** | **801.0** |
| **STORM ARCHIVATOR** | **TAR.ZST** | **Turbo** | 159.9 | 99.9% | **246.3** | **224.0** |
| **STORM ARCHIVATOR** | **TAR.GZ** | **Turbo** | 160.0 | 100.0% | **217.9** | **82.4** |
| **STORM ARCHIVATOR** | **TAR.LZ4** | **Turbo** | 159.9 | 99.9% | **82.0** | **166.5** |
| **STORM ARCHIVATOR** | **7Z** | **Balanced** | 160.0 | 100.0% | **64.5** | **201.9** |
| 7-Zip | ZIP | Default | 160.0 | 100.0% | 69.9 | 513.7 |
| WinRAR | RAR5 | Default | 160.0 | 100.0% | 3.0 | 120.4 |
| 7-Zip | 7Z | Default | 159.9 | 99.9% | 1.0 | 84.0 |

- На смешанном корпусе **STORM ARCHIVATOR (.tar.lz4 Turbo)** достиг **599.4 МБ/с**, параллельный **.tar.gz Turbo** - **327.7 МБ/с** (`9.6x` быстрее 7-Zip ZIP), **ZIP Balanced** - **327.6 МБ/с** (`9.5x` быстрее 7-Zip ZIP, `7.3x` быстрее WinRAR), а **7Z Balanced** - **74.5 МБ/с** (`3.5x` быстрее 7-Zip 7Z).
- На крупном файле **STORM ARCHIVATOR (.zip Turbo)** достиг **993.9 МБ/с** (`64.1x` быстрее 7-Zip ZIP, `19.8x` быстрее WinRAR), а **7Z Balanced** - **254.3 МБ/с** (`7.0x` быстрее 7-Zip 7Z).
- На игровых бандлах **STORM ARCHIVATOR (.zip Balanced)** показал **607.0 МБ/с** упаковки и **837.1 МБ/с** распаковки (`8.7x` быстрее 7-Zip ZIP, `202x` быстрее WinRAR), а **7Z Balanced** - **64.5 МБ/с** (`64.5x` быстрее 7-Zip 7Z).

---

## Технологический стек и архитектура

- **Ядро и производительность**: Rust (edition 2021), `rayon`, `crossbeam-channel`, `memmap2` (zero-copy отображение архивов в память), `FILE_FLAG_SEQUENTIAL_SCAN`, фоновый поток телеметрии `sysinfo`, `tokio`.
- **Движок HyperZIP**:
  - **Path A (малые файлы < 4 МБ)**: сортировка по пути для локальности NTFS MFT, параллельная упаковка через `libdeflater` (SIMD/AVX2) и нативный параллельный Zstd-in-ZIP (`METHOD_ZSTD = 93`).
  - **Path B1 (средние auto-store файлы 4..32 МБ)**: параллельное чтение и расчет CRC32 с последовательной записью без `seek`/`flush`.
  - **Path B2 (крупные файлы > 32 МБ и сжимаемые >= 4 МБ)**: трехстадийный перекрывающийся конвейер `Reader -> выделенные воркеры Rayon -> упорядоченный Writer (BTreeMap)` с адаптивными блоками RFC-1951 (`BTYPE=00`) и объединением CRC32 через матрицу Галуа GF(2) (`crc32_combine`).
  - **Smart Auto-Store (3 точки + пробное сжатие)**: анализ энтропии Шеннона на отметках 15%, 50%, 85% плюс пробное сжатие 16 КБ на уровне 1.
  - **HyperUnpack и проверка CRC**: адаптивный порог AVX2 `libdeflater` до `128 МБ` (в зависимости от лимита ОЗУ), буферы копирования 1 МБ, пропуск Base64 для чистых ASCII-имен при листинге и сохранение временных меток DOS.
- **Параллельный GZIP, ускоренный TAR, LZ4 и 7Z**:
  - **`ParallelGzipWriter`**: стандартный однопоточный поток RFC-1952 (`.tar.gz` и `.gz`) с полосным сжатием RFC-1951, адаптивными stored-блоками и `crc32_combine`, полностью совместимый с `7z t` и `gzip`.
  - **LZ4 с блоками `4 МБ`**: выше скорость и лучше степень сжатия для `.tar.lz4` и `.lz4`.
  - **Параллельный конвейер TAR**: предварительная сортировка и параллельное чтение файлов `<= 4 МБ` при упаковке + выделенные воркеры Rayon, `BufReader 4 МБ` и буфер копирования `1 МБ` (без `set_len`) при распаковке.
  - **Solid-батчинг 7Z**: `LazyFileReader` (1 дескриптор ОС), `chunk_size = 4 МБ`, переключение на `COPY` через Smart Auto-Store; проверка целостности строго в памяти через `std::io::sink()`.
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
- **Единый интерфейс STORM AURORA FLUID**: кнопка-бутерброд сворачивания сайдбара (`Ctrl+B`), единый 3-зонный футер, интерактивная **Инструкция** (`.guide-shell`, 4 главы с подсветкой зон `.guide-box`, круглыми маркерами `.guide-pin` `1..N`, переходом в раздел и `F1`), 9 канонических непереводимых английских тем (`MIDNIGHT`, `NIGHT`, `DARK`, `DAY`, `FANTASY`, `CYBERPUNK`, `WARHAMMER 40K`, `ELEMENTAL`, `STORM`), 13 круглых акцентов, 10 живых шрифтов, 16 языков с 100% покрытием и RTL (`ar`, `ur`), региональное форматирование дат (`dd.MM.yyyy HH:mm` для `ru`/`be`/`uk`/`de` и `Intl.DateTimeFormat` для остальных локалей), структурированная форма упаковки в 3 секциях и адаптивные `ResizeObserver`-графики без обрезки на высоких DPI.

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
