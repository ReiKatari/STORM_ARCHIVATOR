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

Сверхбыстрый многопоточный архиватор на языке Rust с фирменным интерфейсом **STORM AURORA FLUID**. Построен вокруг параллельного движка **HyperZIP** (формат `.zip` по умолчанию) с трехстадийным конвейером, трехточечным **Smart Auto-Store**, адаптивными RFC-1951 блоками, нативным параллельным Zstd-in-ZIP и solid-батчингом 7Z. Поддерживает более 160 расширений (включая `.arch`, `.arch00..06`, `.arc`, `.asar`, `.pak`, `.vpk`, `.wad`, `.bsa`, `.ba2`, `.phar`, образы дисков и прошивок), нативные самораспаковывающиеся SFX `.exe`, сравнение архивов, анализ места и дубликатов, проверку Защитником Windows, многозадачную очередь с живыми графиками, полную 16-язычную локализацию, интеграцию в Проводник Windows и ассоциации форматов.

---

## Результаты реальных тестов скорости (МБ/с)

Измерения выполнены в фоновом режиме на одном и том же оборудовании (Intel Core i9-9900KS, 16 потоков, 64 ГБ ОЗУ) с полной верификацией каждого распакованного файла (все результаты `OK=True`). Замер выполнен одновременно при фоновой нагрузке на ЦП; абсолютные скорости конкурентов также пропорционально снижались, а относительное преимущество **STORM ARCHIVATOR** сохранялось многократным на всех трех корпусах.

### Смешанный корпус проектов (147.2 МБ: код, JSON, лог 64 МБ, сжатые медиафайлы 24 МБ)

| Архиватор | Формат | Профиль | Размер (МБ) | Коэфф. | Упаковка (МБ/с) | Распаковка (МБ/с) |
| :--- | :--- | :--- | :---: | :---: | :---: | :---: |
| **STORM ARCHIVATOR** | **ZIP** | **Turbo** | 24.9 | 16.9% | **541.6** | **419.8** |
| **STORM ARCHIVATOR** | **ZIP** | **Balanced** | 24.9 | 16.9% | **527.8** | **234.1** |
| **STORM ARCHIVATOR** | **TAR.LZ4** | **Turbo** | 24.8 | 16.9% | **284.6** | **243.9** |
| **STORM ARCHIVATOR** | **TAR.ZST** | **Turbo** | 24.1 | 16.3% | **263.5** | **222.8** |
| **STORM ARCHIVATOR** | **7Z** | **Balanced** | 24.0 | 16.3% | **39.9** | **43.6** |
| 7-Zip | ZIP | Default | 24.7 | 16.8% | 23.3 | 96.6 |
| WinRAR | RAR5 | Default | 24.2 | 16.4% | 17.1 | 94.6 |
| 7-Zip | 7Z | Default | 24.0 | 16.3% | 15.8 | 57.3 |

### Одиночный крупный файл (128.0 МБ структурированных логов)

| Архиватор | Формат | Профиль | Размер (МБ) | Коэфф. | Упаковка (МБ/с) | Распаковка (МБ/с) |
| :--- | :--- | :--- | :---: | :---: | :---: | :---: |
| **STORM ARCHIVATOR** | **ZIP** | **Turbo** | 0.94 | 0.7% | **881.1** | **671.8** |
| **STORM ARCHIVATOR** | **ZIP** | **Balanced** | 0.94 | 0.7% | **668.1** | **360.8** |
| **STORM ARCHIVATOR** | **TAR.LZ4** | **Turbo** | 0.80 | 0.6% | **349.0** | **623.8** |
| **STORM ARCHIVATOR** | **TAR.ZST** | **Turbo** | 0.01 | 0.01% | **314.1** | **423.5** |
| **STORM ARCHIVATOR** | **7Z** | **Balanced** | 0.03 | 0.02% | **149.9** | **229.1** |
| WinRAR | RAR5 | Default | 0.01 | 0.0% | 26.7 | 202.1 |
| 7-Zip | 7Z | Default | 0.02 | 0.01% | 16.8 | 168.9 |
| 7-Zip | ZIP | Default | 0.52 | 0.4% | 10.7 | 77.1 |

### Игровые ассеты (160.0 МБ: 16 бандлов `.pak` по 10 МБ с несжатым XML-заголовком и сжатым телом)

| Архиватор | Формат | Профиль | Размер (МБ) | Коэфф. | Упаковка (МБ/с) | Распаковка (МБ/с) |
| :--- | :--- | :--- | :---: | :---: | :---: | :---: |
| **STORM ARCHIVATOR** | **ZIP** | **Balanced** | 160.0 | 100.0% | **419.3** | **238.4** |
| **STORM ARCHIVATOR** | **ZIP** | **Turbo** | 160.0 | 100.0% | **360.9** | **129.9** |
| **STORM ARCHIVATOR** | **TAR.ZST** | **Turbo** | 159.9 | 99.9% | **49.1** | **93.9** |
| **STORM ARCHIVATOR** | **TAR.LZ4** | **Turbo** | 159.9 | 99.9% | **36.8** | **243.9** |
| **STORM ARCHIVATOR** | **7Z** | **Balanced** | 160.0 | 100.0% | **36.1** | **118.0** |
| 7-Zip | ZIP | Default | 160.0 | 100.0% | 37.3 | 145.4 |
| WinRAR | RAR5 | Default | 160.0 | 100.0% | 8.9 | 329.8 |
| 7-Zip | 7Z | Default | 159.9 | 99.9% | 2.9 | 58.0 |

- На смешанном корпусе **STORM ARCHIVATOR (.zip Turbo)** быстрее 7-Zip ZIP в **23.2 раза** и WinRAR в **31.7 раза** при упаковке, а **7Z Balanced** быстрее 7-Zip 7Z в **2.5 раза**.
- На крупном файле **STORM ARCHIVATOR (.zip Turbo)** быстрее 7-Zip ZIP в **82.3 раза** и WinRAR в **33 раза** при упаковке, а **7Z Balanced** быстрее 7-Zip 7Z в **8.9 раза**.
- На игровых бандлах со смешанным заголовком **STORM ARCHIVATOR (.zip Balanced)** быстрее 7-Zip ZIP в **11.2 раза** и WinRAR в **47.1 раза**, а **7Z Balanced** быстрее 7-Zip 7Z в **12.4 раза**.

---

## Технологический стек и архитектура

- **Ядро и производительность**: Rust (edition 2021), `rayon`, `crossbeam-channel`, `memmap2` (zero-copy отображение архивов в память), `FILE_FLAG_SEQUENTIAL_SCAN`, фоновый поток телеметрии `sysinfo` (без блокировок горячих циклов), `tokio`.
- **Движок HyperZIP нового поколения**:
  - **Path A (малые файлы < 4 МБ)**: сортировка по пути для локальности NTFS MFT, параллельная упаковка через переиспользуемые `libdeflater` (SIMD/AVX2) и нативный параллельный Zstd-in-ZIP (`METHOD_ZSTD = 93`).
  - **Path B1 (средние auto-store файлы 4..32 МБ)**: параллельное чтение и расчет CRC32 с ограниченным каналом и последовательной записью без `seek`/`flush`.
  - **Path B2 (крупные файлы > 32 МБ и сжимаемые >= 4 МБ)**: трехстадийный перекрывающийся конвейер `Reader -> выделенные воркеры Rayon (без par_bridge и реаллокаций) -> упорядоченный Writer (BTreeMap)` с адаптивными блоками RFC-1951 (`BTYPE=00`) для несжимаемых полос и объединением CRC32 через матрицу Галуа GF(2) (`crc32_combine`).
  - **Path C (спецрежимы)**: AES-256 шифрование, BZip2, LZMA, XZ, многотомная разбивка `.001`/`.002`, комментарии к архиву.
  - **Smart Auto-Store (3 точки + пробное сжатие)**: анализ энтропии Шеннона на отметках 15%, 50%, 85% плюс пробное сжатие 16 КБ на уровне 1 для пограничных файлов - обходит несжатые XML/JSON-заголовки игровых `.pak`/`.arch` бандлов и пишет несжимаемые данные на скорости диска.
  - **HyperUnpack**: переиспользуемый потоковый буфер, копирование потоков блоками 1 МБ, сохранение временных меток DOS, без тормозящего `SetEndOfFile`/`set_len`.
- **Оптимизированный 7Z и потоковые TAR**:
  - Solid-батчинг сжимаемых файлов (`LazyFileReader` с 1 открытым дескриптором ОС), `chunk_size = 4 МБ` для реальной многопоточности LZMA2 и переключение на `COPY` через Smart Auto-Store для несжимаемых файлов.
  - Параллельная распаковка потоков `tar.*` с предварительным созданием каталогов и пулом потоков записи.
  - Проверка целостности `test_archive` (`7z`, `tar.*`, одиночные потоки) строго в памяти через `std::io::sink()` без записи на диск.
- **Прочие кодеки и контейнеры**: `sevenz-rust2` (LZMA2 MT, Zstd, Deflate, BZip2, Brotli, LZ4, PPMd, AES-256), `unrar` (официальный движок RARLAB для RAR4/RAR5), `zstd` (`zstdmt`), `xz2` (`MtStreamBuilder`), `lz4_flex`, `brotli`, `bzip2`, `snap`, `tar`, `cab`, `ar`, `cfb`, `delharc`, `weezl`, нативные парсеры `.arch`/`.arch00..06` (Lithtech/Monolith `LTAR`), `.arc` (SEA + мост FreeArc), `.asar` (чтение/распаковка/упаковка), `.pak` (чтение/распаковка/упаковка), `.vpk`, `.wad`, `.bsa`/`.ba2`, `.phar`, ISO-9660/Joliet с вложенным деревом каталогов, XAR с разбором XML TOC, CPIO, RPM, ARJ, UU/XX/B64 и мост `7z.exe` для VM/дисковых/прошивочных образов.
- **Нативные SFX `.exe`**: отдельный компактный стаб `storm_sfx.exe` (`[storm_sfx.exe] + [HyperZIP с пересчитанными смещениями]`), совместимый с самостоятельной распаковкой (`--silent -o <dir>`) и стандартным `7z t`.
- **Контрольные суммы и безопасность**: однопроходный SIMD-расчет `CRC32`, `MD5`, `SHA-1`, `SHA-256`, `SHA-512`, `BLAKE3`; защита от Zip-Slip и зарезервированных имен Windows; проверка архивов через Защитник Windows; шифрование сейфа паролей через Windows DPAPI с автоподбором.
- **Интерфейс**: `tao` + `wry` (WebView2) + локальный `axum` API с токеном, CSP и SSE-телеметрией.

---

## Ключевые возможности

- **Формат по умолчанию `.zip` (HyperZIP)** с максимальной совместимостью со стандартным Проводником Windows, 7-Zip, WinRAR, macOS и Linux.
- **Адаптивный планировщик нагрузки**: 4 профиля (`Turbo`, `Balanced`, `Eco` с фоновым приоритетом I/O и лимитом ОЗУ, `Custom`) + пресеты сжатия + ограничение одновременных задач и действие после завершения очереди.
- **Многозадачность**: одновременное выполнение нескольких задач упаковки, распаковки и проверки CRC с паузой, возобновлением, отменой и полностью локализованным графиком скорости в реальном времени.
- **Мгновенный предпросмотр**: текстовые файлы, исходный код, изображения и hex-дамп прямо из памяти без распаковки всего архива.
- **Работа с содержимым**: добавление и удаление файлов, переименование записей (`F2`), редактор комментариев архива, раздельная упаковка каждого элемента в свой архив, удаление исходников или автопроверка после упаковки.
- **Исправление кодировок имен**: автоматическое и ручное восстановление кириллицы (`CP866`, `Windows-1251`), `Shift-JIS`, `GBK`, `EUC-KR` и `UTF-8`.
- **Расширенные инструменты**: сравнение двух архивов (Archive Diff), анализатор объема и дубликатов, проверка Защитником Windows, матрица всех 160+ форматов, пакетный конвертер, ремонт поврежденных `.zip`, разбивка/склейка томов `.001`, мульти-хэш калькулятор, генератор паролей, живой бенчмарк, сейф паролей DPAPI с автоподбором.
- **Интеграция в Windows**: каскадное контекстное меню Проводника на всех 16 языках (`Открыть`, `Умная распаковка`, `Распаковать здесь`, `Тест CRC`, `Упаковать в .zip/.7z/.tar.zst`), ассоциация 160+ расширений, прогресс на панели задач (`ITaskbarList3`), темный системный трей без иконок, автообновление и Drag-and-Drop (с обходом UIPI).
- **Унифицированный интерфейс STORM AURORA FLUID**: кнопка-бутерброд для сворачивания левого сайдбара (`Ctrl+B`), единый 3-зонный футер, эталонное изменяемое по размеру окно настроек без лишнего `X` с центрированной кнопкой закрытия, 9 динамических тем с цветовыми образцами, 13 круглых акцентов, 10 живых шрифтов, 16 языков с 100% покрытием и RTL (`ar`, `ur`), унифицированные окна обновлений и О программе.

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

| Обзор архива и быстрый просмотр | Многозадачная очередь и график скорости |
| :---: | :---: |
| ![Archive Explorer](assets/screenshots/main_explorer.png) | ![Tasks and Speed](assets/screenshots/pack_tasks.png) |

| Встроенный тест скорости против WinRAR и 7-Zip | Настройки, темы, акценты и интеграция Windows |
| :---: | :---: |
| ![Speed Benchmark](assets/screenshots/benchmark.png) | ![Settings](assets/screenshots/settings.png) |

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
storm_archivator.exe --cli-pack sfx turbo 3 setup_out.exe C:\source_folder
storm_archivator.exe --cli-extract turbo output.zip C:\extract_dir
storm_archivator.exe --cli-test output.zip
storm_archivator.exe --cli-list output.zip
storm_archivator.exe --cli-bench
```

---

## Локализация (16 языков)

<details><summary>Deutsch</summary>Ultraschneller Multithread-Archivierer in Rust mit HyperZIP-Engine (3-stufige Pipeline, 3-Punkt-Smart-Auto-Store), über 160 Formaten inkl. `.arch`/`.asar`/`.pak`/`.vpk`/`.wad`, nativen SFX-`.exe`, Archiv-Vergleich, Duplikat-Analyse, Explorer-Menü und einheitlicher STORM AURORA FLUID Oberfläche.</details>
<details><summary>English</summary>Ultra-fast multi-threaded Rust archiver powered by the HyperZIP 3-stage pipeline engine, 3-point Smart Auto-Store, 7Z solid batching, 160+ archive formats (incl. `.arch`, `.arch00..06`, `.arc`, `.asar`, `.pak`, `.vpk`, `.wad`, `.bsa`, `.phar`, VM/disk images), native SFX `.exe`, Archive Diff, Space & Duplicate Analyzer, Windows Defender scan, 100% 16-language UI, and unified STORM AURORA FLUID interface.</details>
<details><summary>Español</summary>Archivador multihilo ultrarrápido en Rust con motor HyperZIP de 3 etapas, Smart Auto-Store de 3 puntos, más de 160 formatos (`.arch`, `.asar`, `.pak`, `.vpk`, `.wad`), SFX `.exe` nativo, comparación de archivos, menú del Explorador e interfaz STORM AURORA FLUID unificada.</details>
<details><summary>Français</summary>Archiveur multithread ultra-rapide en Rust avec moteur HyperZIP en 3 étapes, Smart Auto-Store 3 points, plus de 160 formats (`.arch`, `.asar`, `.pak`, `.vpk`, `.wad`), SFX `.exe` natif, comparateur d'archives, menu Explorateur et interface STORM AURORA FLUID unifiée.</details>
<details><summary>Italiano</summary>Archiviatore multithread ultra-veloce in Rust con motore HyperZIP a 3 stadi, Smart Auto-Store a 3 punti, oltre 160 formati (`.arch`, `.asar`, `.pak`, `.vpk`, `.wad`), SFX `.exe` nativo, confronto archivi, menu Explorer e interfaccia STORM AURORA FLUID unificata.</details>
<details><summary>Português (Brasil)</summary>Compactador multithread ultrarrápido em Rust com motor HyperZIP de 3 estágios, Smart Auto-Store de 3 pontos, mais de 160 formatos (`.arch`, `.asar`, `.pak`, `.vpk`, `.wad`), SFX `.exe` nativo, comparação de arquivos, menu Explorer e interface STORM AURORA FLUID unificada.</details>
<details><summary>Tiếng Việt</summary>Trình nén đa luồng siêu tốc bằng Rust với lõi HyperZIP 3 tầng, Smart Auto-Store 3 điểm, hơn 160 định dạng (`.arch`, `.asar`, `.pak`, `.vpk`, `.wad`), SFX `.exe` gốc, so sánh tệp nén, menu Explorer và giao diện STORM AURORA FLUID thống nhất.</details>
<details><summary>Беларуская</summary>Звышхуткі шматпаточны архіватар на Rust з рухавічком HyperZIP, 3-кропкавым Smart Auto-Store, 160+ фарматамі (`.arch`, `.asar`, `.pak`, `.vpk`, `.wad`), натыўным SFX `.exe`, параўнаннем архіваў, меню Правадніка і адзіным інтэрфейсам STORM AURORA FLUID.</details>
<details><summary>Русский</summary>Сверхбыстрый многопоточный архиватор на Rust с трехстадийным движком HyperZIP, 3-точечным Smart Auto-Store, solid-батчингом 7Z, поддержкой 160+ форматов (включая `.arch`, `.arch00..06`, `.arc`, `.asar`, `.pak`, `.vpk`, `.wad`, `.bsa`, `.phar`), нативными SFX `.exe`, сравнением архивов, анализом дубликатов, проверкой Защитником Windows, 100% локализацией на 16 языков и единым интерфейсом STORM AURORA FLUID.</details>
<details><summary>Українська</summary>Надшвидкий багатопотоковий архіватор на Rust з тристадійним рушієм HyperZIP, 3-точковим Smart Auto-Store, понад 160 форматами (`.arch`, `.asar`, `.pak`, `.vpk`, `.wad`), нативним SFX `.exe`, порівнянням архівів, меню Провідника та єдиним інтерфейсом STORM AURORA FLUID.</details>
<details><summary>اردو</summary>Rust پر مبنی انتہائی تیز ملٹی تھریڈ آرکائیور، HyperZIP تھری اسٹیج انجن، 3-پوائنٹ Smart Auto-Store، 160 سے زائد فارمیٹس (`.arch`, `.asar`, `.pak`, `.vpk`, `.wad`)، نیٹیو SFX `.exe`، آرکائیو موازنہ اور یکساں STORM AURORA FLUID انٹرفیس کے ساتھ۔</details>
<details><summary>العربية</summary>أداة أرشفة متعددة الخيوط فائقة السرعة بلغة Rust مع محرك HyperZIP ثلاثي المراحل، وميزة Smart Auto-Store ثلاثية النقاط، ودعم أكثر من 160 صيغة (`.arch`, `.asar`, `.pak`, `.vpk`, `.wad`)، وملفات SFX `.exe` أصلية، ومقارنة الأرشيفات وواجهة STORM AURORA FLUID الموحدة.</details>
<details><summary>हिन्दी</summary>HyperZIP 3-स्टेज इंजन, 3-पॉइंट Smart Auto-Store, 160+ फ़ॉर्मेट (`.arch`, `.asar`, `.pak`, `.vpk`, `.wad`), नेटिव SFX `.exe`, आर्काइव तुलना, Explorer मेनू और एकीकृत STORM AURORA FLUID इंटरफ़ेस के साथ Rust में बना अति-तीव्र आर्काइवर।</details>
<details><summary>বাংলা</summary>HyperZIP 3-স্টেজ ইঞ্জিন, 3-পয়েন্ট Smart Auto-Store, 160+ ফরম্যাট (`.arch`, `.asar`, `.pak`, `.vpk`, `.wad`), নেটিভ SFX `.exe`, আর্কাইভ তুলনা, Explorer মেনু এবং একীভূত STORM AURORA FLUID ইন্টারফেস সহ Rust-এ তৈরি অতি-দ্রুত আর্কাইভার।</details>
<details><summary>日本語</summary>HyperZIP 3段階パイプライン、3点Smart Auto-Store、7Zソリッドバッチ、160以上の形式（`.arch`, `.asar`, `.pak`, `.vpk`, `.wad`など）、ネイティブSFX `.exe`、アーカイブ比較、Defenderスキャン、統一STORM AURORA FLUID UIを備えたRust製超高速アーカイバー。</details>
<details><summary>简体中文</summary>基于 Rust 构建的极速多线程压缩工具，搭载 HyperZIP 三级流水线、三点 Smart Auto-Store、7Z 固实批处理、支持 160+ 格式（含 `.arch`、`.asar`、`.pak`、`.vpk`、`.wad` 等）、原生 SFX `.exe`、压缩包对比、Defender 扫描与统一 STORM AURORA FLUID 界面。</details>

---

## Благодарности

- Сообществам и авторам открытых библиотек экосистемы Rust: `libdeflater`, `zlib-rs` / `flate2`, `sevenz-rust2`, `unrar`, `zstd`, `xz2`, `lz4_flex`, `brotli`, `bzip2`, `snap`, `tar`, `cab`, `ar`, `cfb`, `delharc`, `weezl`, `rayon`, `blake3`, `tao`, `wry`, `axum`, `tokio`.
