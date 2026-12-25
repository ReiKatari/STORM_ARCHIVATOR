<p align="center">
  <img src="assets/icon.png" width="128" height="128" alt="STORM ARCHIVATOR" />
</p>

<h1 align="center">STORM ARCHIVATOR</h1>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-SIMD%20%2B%20Rayon-orange?style=for-the-badge" alt="Rust" />
  <img src="https://img.shields.io/badge/UI-STORM%20AURORA%20FLUID-8B5CF6?style=for-the-badge" alt="UI" />
  <img src="https://img.shields.io/badge/Formats-60%2B-06B6D4?style=for-the-badge" alt="Formats" />
  <img src="https://img.shields.io/badge/Languages-16%20%2B%20RTL-10B981?style=for-the-badge" alt="Languages" />
  <img src="https://img.shields.io/badge/Platform-Windows%20x64-3B82F6?style=for-the-badge" alt="Platform" />
</p>

Сверхбыстрый многопоточный архиватор на языке Rust с фирменным интерфейсом **STORM AURORA FLUID**. Построен вокруг собственного параллельного движка **HyperZIP** (формат `.zip` по умолчанию), обеспечивающего прорывную скорость упаковки и распаковки при минимальной нагрузке на процессор и память, полную совместимость со стандартом PKWARE/RFC-1951, поддержку более 60 расширений, многозадачную очередь с живыми графиками, интеграцию в контекстное меню Проводника Windows и ассоциации форматов.

---

## Результаты реальных тестов скорости (MB/s)

Измерения выполнены в фоновом режиме на одном и том же оборудовании (Intel Core i9-9900KS, 16 потоков, 64 ГБ ОЗУ) с полной верификацией каждого распакованного файла.

### Смешанный корпус проектов (147.2 МБ: код, JSON, лог 64 МБ, сжатые медиафайлы 24 МБ)

| Архиватор | Формат | Профиль | Размер (МБ) | Коэфф. | Упаковка (МБ/с) | Распаковка (МБ/с) |
| :--- | :--- | :--- | :---: | :---: | :---: | :---: |
| **STORM ARCHIVATOR** | **ZIP** | **Turbo** | 24.9 | 16.9% | **793.1** | **599.7** |
| **STORM ARCHIVATOR** | **ZIP** | **Balanced** | 24.9 | 16.9% | **475.8** | **656.0** |
| **STORM ARCHIVATOR** | **TAR.LZ4** | **Turbo** | 24.8 | 16.9% | **665.7** | 123.4 |
| **STORM ARCHIVATOR** | **TAR.ZST** | **Turbo** | 24.1 | 16.3% | **296.7** | 73.1 |
| WinRAR | RAR5 | Default | 24.2 | 16.4% | 73.8 | 187.8 |
| 7-Zip | ZIP | Default | 24.7 | 16.8% | 73.0 | 159.0 |
| 7-Zip | 7Z | Default | 24.0 | 16.3% | 37.3 | 163.3 |

### Одиночный крупный файл (128.0 МБ структурированных логов)

| Архиватор | Формат | Профиль | Размер (МБ) | Коэфф. | Упаковка (МБ/с) | Распаковка (МБ/с) |
| :--- | :--- | :--- | :---: | :---: | :---: | :---: |
| **STORM ARCHIVATOR** | **ZIP** | **Balanced** | 0.94 | 0.7% | **1133.7** | **1402.1** |
| **STORM ARCHIVATOR** | **ZIP** | **Turbo** | 0.94 | 0.7% | **1010.9** | **1176.3** |
| **STORM ARCHIVATOR** | **TAR.LZ4** | **Turbo** | 0.80 | 0.6% | **1020.2** | **1483.5** |
| **STORM ARCHIVATOR** | **TAR.ZST** | **Turbo** | 0.01 | 0.01% | **826.8** | **1255.8** |
| **STORM ARCHIVATOR** | **7Z** | **Balanced** | 0.02 | 0.02% | **309.7** | **528.1** |
| 7-Zip | 7Z | Default | 0.02 | 0.01% | 128.4 | 469.5 |
| WinRAR | RAR5 | Default | 0.01 | 0.0% | 116.5 | 526.3 |
| 7-Zip | ZIP | Default | 0.52 | 0.4% | 34.2 | 593.6 |

- На смешанном корпусе **STORM ARCHIVATOR (.zip Turbo)** быстрее WinRAR и 7-Zip **более чем в 10 раз** при упаковке и **в 3.5 раза** при распаковке.
- На крупном одиночном файле **STORM ARCHIVATOR (.zip Balanced)** быстрее 7-Zip ZIP **в 33 раза** при упаковке и **в 2.6 раза** быстрее WinRAR при распаковке.

---

## Технологический стек и архитектура

- **Ядро и производительность**: Rust (edition 2021), `rayon`, `crossbeam-channel`, `memmap2` (zero-copy отображение архивов в память), `tokio`, `sysinfo`.
- **Движок HyperZIP**:
  - **Path A (малые и средние файлы < 4 МБ)**: параллельная упаковка через переиспользуемые потоковые инстансы `libdeflater` (SIMD/AVX2) с ограниченной по ОЗУ очередью (`backpressure`).
  - **Path B (крупные файлы >= 4 МБ)**: параллельный полосный **Striped RFC-1951 DEFLATE** (`zlib-rs` SIMD) по блокам 2 МБ с объединением контрольных сумм через матрицу Галуа GF(2) (`crc32_combine`) и прямой записью заголовков Local File Header по спецификации PKWARE APPNOTE.
  - **Path C (спецрежимы)**: AES-256 шифрование, Zstd-in-ZIP, BZip2, LZMA, XZ, многотомная разбивка `.001`/`.002`, комментарии к архиву.
  - **Smart Auto-Store**: анализ расширения и энтропии Шеннона первых 4 КБ - уже сжатые медиафайлы (JPEG, PNG, MP4, MKV, PDF, ZIP, 7Z и др.) сохраняются без лишней нагрузки на ЦП.
- **Прочие кодеки и контейнеры**: `sevenz-rust2` (LZMA2 MT, Zstd, Deflate, BZip2, Brotli, LZ4, PPMd, AES-256), `unrar` (официальный движок RARLAB для RAR4/RAR5), `zstd` (`zstdmt`), `xz2` (`MtStreamBuilder`), `lz4_flex`, `brotli`, `bzip2`, `snap`, `tar`, `cab`, `ar`, `cfb`, `delharc`, `weezl`, собственные парсеры ISO-9660/Joliet, CPIO, RPM, ARJ, XAR, UU/B64 и виртуальный сквозной ридер многотомных архивов.
- **Контрольные суммы и безопасность**: однопроходный SIMD-расчёт `CRC32`, `MD5`, `SHA-1`, `SHA-256`, `SHA-512`, `BLAKE3`; защита от Zip-Slip и зарезервированных имён Windows; шифрование сейфа паролей через Windows DPAPI.
- **Интерфейс**: `tao` + `wry` (WebView2) + локальный `axum` API с токеном, CSP и SSE-телеметрией.

---

## Ключевые возможности

- **Формат по умолчанию `.zip` (HyperZIP)** с максимальной совместимостью со стандартным Проводником Windows, 7-Zip, WinRAR, macOS и Linux.
- **Адаптивный планировщик нагрузки**: 4 профиля (`Turbo`, `Balanced`, `Eco` с фоновым приоритетом I/O и лимитом ОЗУ, `Custom`).
- **Многозадачность**: одновременное выполнение нескольких задач упаковки, распаковки и проверки CRC с паузой, возобновлением, отменой и графиком скорости в реальном времени.
- **Мгновенный предпросмотр**: текстовые файлы, исходный код, изображения и hex-дамп без распаковки всего архива.
- **Исправление кодировок имён**: автоматическое и ручное восстановление кириллицы (`CP866`, `Windows-1251`), `Shift-JIS`, `GBK`, `EUC-KR` и `UTF-8`.
- **Инструменты**: пакетный конвертер архивов, ремонт повреждённых `.zip`, разбивка/склейка томов `.001`, мульти-хэш калькулятор, встроенный живой бенчмарк, сейф паролей DPAPI.
- **Интеграция в Windows**: каскадное контекстное меню Проводника (`Открыть`, `Умная распаковка`, `Распаковать здесь`, `Тест CRC`, `Упаковать в .zip/.7z/.tar.zst`), ассоциация 60+ расширений, прогресс на панели задач (`ITaskbarList3`), тёмный тематический системный трей без иконок, автообновление и Drag-and-Drop (с обходом UIPI).
- **Интерфейс STORM AURORA FLUID**: 9 динамических тем (включая OLED Night, скошенный Cyberpunk и анимированный Storm Canvas), 13 акцентов, 10 шрифтов, 16 языков с автоопределением языка ОС и RTL (`ar`, `ur`), масштабирование, изменяемое по размеру окно настроек.

---

## Поддерживаемые форматы (60+ расширений)

| Категория | Упаковка + распаковка + просмотр | Распаковка + просмотр |
| :--- | :--- | :--- |
| Основные архивы | `.zip`, `.7z`, `.tar`, `.cab`, `.ar`, `.cpio`, `.iso` | `.rar`, `.cbr`, `.r00`, `.lha`, `.lzh`, `.arj`, `.xar`, `.pkg` |
| Сжатые потоки | `.tar.zst`, `.tzst`, `.tar.gz`, `.tgz`, `.tar.xz`, `.txz`, `.tar.bz2`, `.tbz2`, `.tbz`, `.tar.lz4`, `.tlz4`, `.tar.br`, `.tbr`, `.zst`, `.zstd`, `.gz`, `.gzip`, `.xz`, `.bz2`, `.bzip2`, `.lz4`, `.br`, `.sz` | `.tar.lzma`, `.tlz`, `.tar.lz`, `.tar.z`, `.taz`, `.lzma`, `.lz`, `.z`, `.uue`, `.uu`, `.xxe`, `.b64` |
| Пакеты и контейнеры | `.jar`, `.war`, `.ear`, `.apk`, `.xpi`, `.crx`, `.whl`, `.nupkg`, `.vsix`, `.epub`, `.cbz`, `.cbt`, `.cb7` | `.deb`, `.rpm`, `.msi`, `.msp`, `.wim`, `.esd`, `.swm`, `.chm`, `.dmg`, `.squashfs`, `.zpaq`, `.001` |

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
- **Портативная версия**: распакуйте `*_Portable.zip` в любую папку (рядом с исполняемым файлом уже создан маркер `.portable` и каталог `data/`, без записей в реестр).

### Сборка из исходников
```powershell
cargo test -j 4
cargo build --release -j 4
```

### Командная строка
```powershell
storm_archivator.exe --cli-pack zip turbo 2 output.zip C:\source_folder
storm_archivator.exe --cli-extract turbo output.zip C:\extract_dir
storm_archivator.exe --cli-test output.zip
storm_archivator.exe --cli-list output.zip
storm_archivator.exe --cli-bench
```

---

## Локализация (16 языков)

<details><summary>Deutsch</summary>Ultraschneller Multithread-Archivierer in Rust mit HyperZIP-Engine, über 60 Formaten, Explorer-Kontextmenü, Live-Geschwindigkeitsdiagrammen und STORM AURORA FLUID Oberfläche.</details>
<details><summary>English</summary>Ultra-fast multi-threaded Rust archiver powered by the HyperZIP parallel SIMD engine, 60+ archive formats, Windows Explorer cascading context menu, format associations, live throughput charts, and STORM AURORA FLUID UI.</details>
<details><summary>Español</summary>Archivador multihilo ultrarrápido en Rust con motor HyperZIP paralelo, soporte para más de 60 formatos, menú contextual del Explorador de Windows e interfaz STORM AURORA FLUID.</details>
<details><summary>Français</summary>Archiveur multithread ultra-rapide en Rust avec moteur parallèle HyperZIP, plus de 60 formats pris en charge, menu contextuel Windows et interface STORM AURORA FLUID.</details>
<details><summary>Italiano</summary>Archiviatore multithread ultra-veloce in Rust con motore HyperZIP parallelo, oltre 60 formati supportati, menu contestuale Windows e interfaccia STORM AURORA FLUID.</details>
<details><summary>Português (Brasil)</summary>Compactador multithread ultrarrápido em Rust com motor paralelo HyperZIP, suporte a mais de 60 formatos, menu de contexto do Explorer e interface STORM AURORA FLUID.</details>
<details><summary>Tiếng Việt</summary>Trình nén đa luồng siêu tốc bằng Rust với lõi song song HyperZIP, hỗ trợ hơn 60 định dạng, menu ngữ cảnh Explorer và giao diện STORM AURORA FLUID.</details>
<details><summary>Беларуская</summary>Звышхуткі шматпаточны архіватар на Rust з рухавічком HyperZIP, падтрымкай 60+ фарматаў, меню Правадніка Windows і інтэрфейсам STORM AURORA FLUID.</details>
<details><summary>Русский</summary>Сверхбыстрый многопоточный архиватор на Rust с движком HyperZIP, поддержкой более 60 форматов, контекстным меню Проводника Windows, живыми графиками скорости и интерфейсом STORM AURORA FLUID.</details>
<details><summary>Українська</summary>Надшвидкий багатопотоковий архіватор на Rust з рушієм HyperZIP, підтримкою понад 60 форматів, меню Провідника Windows та інтерфейсом STORM AURORA FLUID.</details>
<details><summary>اردو</summary>Rust پر مبنی انتہائی تیز ملٹی تھریڈ آرکائیور، HyperZIP انجن، 60 سے زائد فارمیٹس، ونڈوز ایکسپلورر مینیو اور STORM AURORA FLUID انٹرفیس کے ساتھ۔</details>
<details><summary>العربية</summary>أداة أرشفة متعددة الخيوط فائقة السرعة بلغة Rust مع محرك HyperZIP المتوازي، ودعم أكثر من 60 صيغة، وقائمة مستكشف Windows وواجهة STORM AURORA FLUID.</details>
<details><summary>हिन्दी</summary>HyperZIP समानांतर इंजन, 60+ फ़ॉर्मेट समर्थन, Windows Explorer मेनू और STORM AURORA FLUID इंटरफ़ेस के साथ Rust में बना अति-तीव्र मल्टी-थ्रेडेड आर्काइवर।</details>
<details><summary>বাংলা</summary>HyperZIP সমান্তরাল ইঞ্জিন, 60+ ফরম্যাট সমর্থন, Windows Explorer মেনু এবং STORM AURORA FLUID ইন্টারফেস সহ Rust-এ তৈরি অতি-দ্রুত মাল্টি-থ্রেডেড আর্কাইভার।</details>
<details><summary>日本語</summary>HyperZIP並列SIMDエンジン、60以上の対応形式、Windowsエクスプローラー連携、リアルタイム速度グラフ、STORM AURORA FLUID UIを備えたRust製超高速アーカイバー。</details>
<details><summary>简体中文</summary>基于 Rust 构建的极速多线程压缩工具，搭载 HyperZIP 并行 SIMD 引擎，支持 60+ 格式、Windows 资源管理器右键菜单、实时吞吐率图表与 STORM AURORA FLUID 界面。</details>

---

## Благодарности

- Сообществам и авторам открытых библиотек экосистемы Rust: `libdeflater`, `zlib-rs` / `flate2`, `sevenz-rust2`, `unrar`, `zstd`, `xz2`, `lz4_flex`, `brotli`, `bzip2`, `snap`, `tar`, `cab`, `ar`, `cfb`, `delharc`, `weezl`, `rayon`, `blake3`, `tao`, `wry`, `axum`, `tokio`.
