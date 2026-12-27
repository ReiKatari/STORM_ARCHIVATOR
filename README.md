<p align="center">
  <img src="assets/icon.png" alt="STORM ARCHIVATOR" width="128" height="128"/>
</p>

<h1 align="center">STORM ARCHIVATOR</h1>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-SIMD_%2B_Rayon-f97316?style=for-the-badge&logo=rust&logoColor=white" alt="Rust SIMD + Rayon"/>
  <img src="https://img.shields.io/badge/UI-STORM_HYPER_VELVET-8b5cf6?style=for-the-badge" alt="UI STORM HYPER VELVET"/>
  <img src="https://img.shields.io/badge/Formats-160%2B-06b6d4?style=for-the-badge" alt="Formats 160+"/>
  <img src="https://img.shields.io/badge/Engines-HyperZIP_%2F_7Z_%2F_RAR5-a855f7?style=for-the-badge" alt="Engines HyperZIP / 7Z / RAR5"/>
  <img src="https://img.shields.io/badge/Languages-16_%2B_RTL-10b981?style=for-the-badge" alt="Languages 16 + RTL"/>
  <img src="https://img.shields.io/badge/Platform-Windows_x64-3b82f6?style=for-the-badge" alt="Platform Windows x64"/>
</p>

## Описание

**STORM ARCHIVATOR** - сверхбыстрый многопоточный архиватор на языке Rust с фирменным интерфейсом **STORM HYPER VELVET** (**STORM AURORA FLUID NEXT**). Построен вокруг параллельного движка **HyperZIP** (формат `.zip` по умолчанию, `libdeflater` до уровня 12 и ZIP+Zstd), прямого параллельного **7Z** (`sevenz_fast` на базе `lzma-rust2` со словарями до 64 МБ Bt4 и автоматическим фильтром **BCJ x86** для `.exe`/`.dll`), собственного чисто-Rust компрессора **RAR5** (`rar5_compress`: LZ77 + канонический Хаффман `Method=1..5` вообще без установленного WinRAR и гибридный режим с `Rar.exe` при наличии), параллельного RFC-1952 **GZIP** (`.tar.gz`/`.gz`), **TAR.ZST** с многопоточным LDM-окном до 128 МБ, **TAR.XZ** Extreme, **TAR.BR** `q=11`, блоков **LZ4** 4 МБ и многопоточного **BZ2**. Поддерживает более 160 расширений (включая игровые контейнеры, образы дисков и прошивок), тихую фоновую упаковку из контекстного меню Windows 11 без открытия окна, запуск и просмотр файлов прямо из архива без распаковки в систему (Zero-Disk RAM Studio + HTTP Range-стриминг + эфемерная песочница с автоочисткой), нативные SFX `.exe`, хранилище ключей **DPAPI** с привязкой к сайтам (`:Zone.Identifier`) и интерактивную **Инструкцию** с нумерованными маркерами.

<details>
<summary><strong>Скриншоты интерфейса</strong></summary>

<p align="center">
  <img src="assets/screenshots/benchmark.png" alt="Встроенный бенчмарк скорости упаковки и распаковки форматов" width="900"/>
</p>
<p align="center">
  <img src="assets/screenshots/guide.png" alt="Интерактивная инструкция с нумерованными маркерами" width="900"/>
</p>
<p align="center">
  <img src="assets/screenshots/main_explorer.png" alt="Главное окно проводника архивов с древовидной структурой" width="900"/>
</p>
<p align="center">
  <img src="assets/screenshots/pack_tasks.png" alt="Настройка профилей упаковки и очередь активных задач" width="900"/>
</p>
<p align="center">
  <img src="assets/screenshots/settings.png" alt="Панель настроек, тем оформления и хранилища ключей DPAPI" width="900"/>
</p>

</details>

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

## Происхождение и форки

Создан как нативная высокопроизводительная замена классическим архиваторам на стеке Rust с бескомпромиссной многопоточностью, SIMD-ускорением, нулевыми простоями I/O, поддержкой современных форматов и бесшовной интеграцией в Windows 11.

## Описание технологического стека

- **Ядро и параллелизм**: Rust (edition 2021), `rayon`, `crossbeam-channel`, `memmap2` (zero-copy отображение архивов в память), `FILE_FLAG_SEQUENTIAL_SCAN`, фоновая телеметрия `sysinfo`, `tokio`.
- **Веб-рантайм и интерфейс**: встроенный HTTP/API сервер `axum` (с поддержкой multipart и Range `206 Partial Content`), фирменная дизайн-система **STORM HYPER VELVET** (**STORM AURORA FLUID NEXT**), 9 тем оформления и 16 языков с поддержкой RTL.
- **Встроенные движки сжатия**: `libdeflater` (SIMD/AVX2), `lzma-rust2`, чисто-Rust компрессор `rar5_compress`, `zstd` (с LDM до 128 МБ), `xz2`, `lz4_flex`, `brotli`, `bzip2`, `flate2`, `snap`.
- **Контейнеры и нативные парсеры**: `sevenz-rust2`, `unrar`, `tar`, `cab`, `ar`, `cfb`, `delharc`, `weezl`, нативные декодеры игровых архивов, ISO-9660/Joliet, XAR XML TOC, CPIO, RPM, ARJ, UU/XX/B64 и мост `7z.exe`.
- **Нативная интеграция Windows**: `storm_shell_ext.dll` (`IExplorerCommand` + `IEnumExplorerCommand`), Sparse MSIX, `StormInstaller` (C#), Windows DPAPI, `:Zone.Identifier`, `WinVerifyTrust`, `ReplaceFileW`, Windows Job Object и `storm_sfx.exe`.

## Ключевые возможности

- **Движок HyperZIP (ZIP и ZIP+Zstd)**: Path A для малых файлов с сортировкой по пути NTFS MFT, Path B1 для средних auto-store файлов без seek/flush и трехстадийный конвейер Path B2 с адаптивными блоками RFC-1951 (`BTYPE=00`) и объединением CRC32 через матрицу Галуа GF(2).
- **Smart Auto-Store и HyperUnpack**: трехточечный анализ энтропии Шеннона (15%, 50%, 85%) с пробным сжатием 16 КБ, адаптивный порог AVX2 `libdeflater` до 128 МБ, пропуск Base64 для чистых ASCII-имен и сохранение временных меток DOS.
- **Параллельный 7Z (`sevenz_fast`)**: прямой вызов `lzma-rust2` (от Fast/Hc4 256 КБ до Normal/Bt4 `nice=273` со словарем 64 МБ), автоматический фильтр BCJ x86 (`0x03030103`) для исполняемых файлов и библиотек, сбалансированные solid-блоки до 256 МБ и zero-copy распаковка.
- **Чисто-Rust компрессор RAR5 и гибридный режим**: нативный LZ77 + Package-Merge канонический Хаффман (`Method=1..5`, словари 256 КБ..16 МБ, `OldDist` LRU) без установленного WinRAR и полная совместимость с `unrar`/`7-Zip`, плюс гибридные LPT-шарды при наличии `Rar.exe`.
- **Потоковые форматы и 160+ расширений**: параллельные `TAR.ZST` (LDM-окно до 128 МБ), `TAR.XZ` Extreme, `TAR.BR` `q=11`, блоки `LZ4` 4 МБ, многопоточный `BZ2`, полосный RFC-1952 `GZIP`, а также игровые контейнеры (`.arch`, `.arch00..06`, `.arc`, `.asar`, `.pak`, `.vpk`, `.wad`, `.bsa`, `.ba2`, `.phar`), `ISO-9660`/Joliet, `XAR`, `CPIO`, `RPM`, `ARJ` и образы дисков/прошивок.
- **Запуск и просмотр без распаковки (`vrun.rs`)**: уровень Zero-Disk RAM Studio с потоковой отдачей медиа, PDF, HTML и кода по HTTP `206 Partial Content` (буквально 0 Б на диске) и встроенным лайтбоксом, плюс уровень эфемерной песочницы с `FILE_ATTRIBUTE_TEMPORARY`, подгрузкой соседних `.dll` и отслеживанием дерева процессов через Windows Job Object.
- **Тихая фоновая упаковка в Windows 11**: нативное расширение `storm_shell_ext.dll` (`IExplorerCommand` + `IEnumExplorerCommand`) в Sparse MSIX-пакете отображается в верхнем блоке меню Проводника рядом с WinRAR и выполняет упаковку в `.zip`/`.rar`/`.7z`/`.tar.zst` без открытия окна и перехвата фокуса.
- **Хранилище ключей DPAPI и безопасность**: автоопределение сайта-источника из NTFS `:Zone.Identifier` (`HostUrl`/`ReferrerUrl`), безошибочная проверка паролей `verify_archive_password`, однопроходный SIMD-расчет `CRC32`, `MD5`, `SHA-1`, `SHA-256`, `SHA-512`, `BLAKE3`, нативные SFX `.exe` (`storm_sfx.exe`), защита от Zip-Slip/Zip-Bomb, проверка Authenticode и Защитником Windows.
- **Аналитика, проводник и интерфейс**: древовидный проводник архивов с сортировкой и экспортом списков, полнотекстовый поиск, сравнение архивов, анализ дубликатов, пакетная распаковка, 9 канонических тем (`MIDNIGHT`..`STORM`), 16 языков (включая RTL) и интерактивная **Инструкция** с нумерованными маркерами.

## Поддерживаемые платформы и форматы

- **Windows 11 / Windows 10 (x64)**: основная настольная платформа с нативным оконным рантаймом, WebView2 и аппаратным ускорением интерфейса.
- **Интеграция в Проводник Windows 11**: подписанный Sparse MSIX-пакет `storm_shell_ext.msix` с модулем `storm_shell_ext.dll` (`IExplorerCommand` + `IEnumExplorerCommand`) для отображения пунктов в современном меню верхнего уровня.
- **Установщик и портативный режим**: полный пакет установки `Setup.exe` (`StormInstaller`) и автономный портативный комплект `Portable.zip`.

## Установка и запуск

- **Установщик Windows (`Setup.exe`)**: скачайте релизный пакет `Setup.exe` со страницы релизов GitHub и запустите мастер установки `StormInstaller` для автоматического развертывания приложения, регистрации расширения контекстного меню Windows 11 (`storm_shell_ext.msix`) и настройки ярлыков.
- **Портативная версия (`Portable.zip`)**: скачайте архив `Portable.zip`, распакуйте содержимое в любую удобную папку и запустите `storm_archivator.exe` без записи установочных параметров в систему.
- **Сборка из исходников (Rust)**: клонируйте репозиторий и выполните сборку в режиме release командой `cargo build --release` (дополнительно в проекте доступны бинарники `storm_archivator`, `storm_sfx` и расширение Проводника `shell_ext`).

## Благодарности

- **Программы и утилиты**: мост 7z.exe для расширенных образов дисков и прошивок, опциональный гибридный режим с Rar.exe, установщик StormInstaller на .NET.
- **Технологии и библиотеки**: Rust (edition 2021), Tokio, Axum, Rayon, Crossbeam-Channel, Memmap2, Sysinfo, Reqwest, Windows-rs (IExplorerCommand, DPAPI, WinVerifyTrust, Job Object), libdeflater, lzma-rust2, sevenz-rust2, unrar, zstd, xz2, lz4_flex, brotli, bzip2, snap, tar, cab, ar, cfb, delharc, weezl.
- **Форматы и сервисы**: ZIP/HyperZIP (Deflate, ZIP+Zstd), 7Z (LZMA2, BCJ x86), RAR5/RAR4, TAR.ZST (LDM), TAR.XZ, TAR.BR, TAR.GZ/GZIP, LZ4, BZ2, ISO-9660/Joliet, XAR, CPIO, RPM, ARJ, игровые контейнеры (.arch/.pak/.vpk/.wad/.bsa/.ba2/.asar/.phar).
- **Дизайн-система и экосистема**: фирменный интерфейс STORM HYPER VELVET (STORM AURORA FLUID NEXT), канонические 9 тем оформления, 16-язычная локализация с поддержкой RTL, единые стандарты и инструменты экосистемы STORM TEAM.

## Локализация и описание на 16 языках

<details>
<summary><strong>Deutsch</strong></summary>

<div>

****STORM ARCHIVATOR** - Ultraschneller Multi-Thread-Archivierer in Rust mit STORM HYPER VELVET Oberflaeche und ueber 160 Formaten.**

- Parallele HyperZIP-Engine fuer ZIP und ZIP+Zstd mit Smart Auto-Store Entropieanalyse und GF(2)-CRC32-Kombination.
- Reiner Rust-RAR5-Kompressor ohne WinRAR sowie paralleles 7Z mit BCJ-x86-Filter und Woerterbuechern bis 64 MB.
- Unterstuetzung fuer ueber 160 Formate inklusive TAR.ZST (LDM 128 MB), TAR.XZ, TAR.BR, LZ4, ISO und Spiel-Container.
- Zero-Disk RAM Studio mit HTTP-206-Streaming und temporaerer Sandbox fuer direktes Ausfuehren ohne Entpacken.
- Natives Windows-11-Kontextmenue fuer leise Hintergrund-Packvorgänge und site-gebundener DPAPI-Passworttresor.

Laden Sie Setup.exe fuer die vollstaendige Installation oder Portable.zip herunter, oder kompilieren Sie aus den Quellen mit cargo build --release.

</div>

</details>

<details>
<summary><strong>English</strong></summary>

<div>

****STORM ARCHIVATOR** - Ultra-fast multi-threaded Rust archiver featuring the STORM HYPER VELVET interface and 160+ supported formats.**

- Parallel HyperZIP engine for ZIP and ZIP+Zstd with 3-point Smart Auto-Store entropy detection and GF(2) CRC32 combine.
- Pure-Rust RAR5 compressor working without WinRAR installed, plus parallel 7Z with BCJ x86 filtering and 64 MB dictionaries.
- Supports 160+ formats including TAR.ZST (128 MB LDM), TAR.XZ, TAR.BR, LZ4, BZ2, ISO-9660, and game archive containers.
- Zero-Disk RAM Studio with HTTP 206 Range streaming and an auto-cleaning ephemeral sandbox for running files straight from archives.
- Native Windows 11 Explorer context menu for silent background packing and site-bound DPAPI password vault via Zone.Identifier.

Download Setup.exe for full Windows 11 Explorer integration or Portable.zip for instant use, or build from source with cargo build --release.

</div>

</details>

<details>
<summary><strong>Español</strong></summary>

<div>

****STORM ARCHIVATOR** - Archivador multihilo ultrarrapido en Rust con interfaz STORM HYPER VELVET y soporte para mas de 160 formatos.**

- Motor paralelo HyperZIP para ZIP y ZIP+Zstd con analisis de entropia Smart Auto-Store y combinacion CRC32 GF(2).
- Compresor RAR5 puro en Rust sin necesidad de WinRAR y motor 7Z paralelo con filtro BCJ x86 y diccionarios de 64 MB.
- Compatibilidad con mas de 160 formatos, incluidos TAR.ZST (LDM 128 MB), TAR.XZ, TAR.BR, LZ4, ISO y contenedores de juegos.
- Zero-Disk RAM Studio con streaming HTTP 206 y sandbox efimero con autolimpieza para ejecutar archivos sin extraerlos al disco.
- Menu contextual nativo de Windows 11 para empaquetado silencioso en segundo plano y boveda de claves DPAPI vinculada al sitio.

Descargue Setup.exe para la instalacion completa o Portable.zip para uso portatil, o compile el proyecto con cargo build --release.

</div>

</details>

<details>
<summary><strong>Français</strong></summary>

<div>

****STORM ARCHIVATOR** - Archiveur multithread ultrarapide en Rust avec interface STORM HYPER VELVET et plus de 160 formats pris en charge.**

- Moteur parallele HyperZIP pour ZIP et ZIP+Zstd avec detection d'entropie Smart Auto-Store et fusion CRC32 GF(2).
- Compresseur RAR5 pur Rust sans WinRAR requis et moteur 7Z parallele avec filtre BCJ x86 et dictionnaires jusqu'a 64 Mo.
- Prise en charge de plus de 160 formats dont TAR.ZST (LDM 128 Mo), TAR.XZ, TAR.BR, LZ4, ISO et archives de jeux.
- Zero-Disk RAM Studio avec streaming HTTP 206 et bac a sable ephemere autonettoyant pour executer sans extraire sur disque.
- Menu contextuel natif Windows 11 pour la compression silencieuse en arriere-plan et coffre DPAPI lie au site d'origine.

Telechargez Setup.exe pour une installation complete ou Portable.zip pour un usage nomade, ou compilez via cargo build --release.

</div>

</details>

<details>
<summary><strong>Italiano</strong></summary>

<div>

****STORM ARCHIVATOR** - Archiviatore multi-thread ultraveloce in Rust con interfaccia STORM HYPER VELVET e oltre 160 formati supportati.**

- Motore parallelo HyperZIP per ZIP e ZIP+Zstd con analisi entropica Smart Auto-Store e combinazione CRC32 GF(2).
- Compressore RAR5 puro in Rust senza necessita di WinRAR e 7Z parallelo con filtro BCJ x86 e dizionari fino a 64 MB.
- Supporto per oltre 160 formati tra cui TAR.ZST (LDM 128 MB), TAR.XZ, TAR.BR, LZ4, ISO e contenitori di gioco.
- Zero-Disk RAM Studio con streaming HTTP 206 e sandbox effimera autopulente per eseguire file senza estrarli su disco.
- Menu contestuale nativo di Windows 11 per compressione silenziosa in background e cassaforte DPAPI legata ai siti.

Scarica Setup.exe per l'installazione completa o Portable.zip per l'uso portatile, oppure compila dai sorgenti con cargo build --release.

</div>

</details>

<details>
<summary><strong>Português (Brasil)</strong></summary>

<div>

****STORM ARCHIVATOR** - Arquivador multithread ultrarrapido em Rust com interface STORM HYPER VELVET e mais de 160 formatos.**

- Motor paralelo HyperZIP para ZIP e ZIP+Zstd com analise de entropia Smart Auto-Store e combinacao CRC32 GF(2).
- Compressor RAR5 puro em Rust sem precisar do WinRAR e 7Z paralelo com filtro BCJ x86 e dicionarios de ate 64 MB.
- Suporte para mais de 160 formatos incluindo TAR.ZST (LDM 128 MB), TAR.XZ, TAR.BR, LZ4, ISO e arquivos de jogos.
- Zero-Disk RAM Studio com streaming HTTP 206 e sandbox efemera com limpeza automatica para executar sem extrair no disco.
- Menu de contexto nativo do Windows 11 para compactacao silenciosa em segundo plano e cofre DPAPI vinculado ao site.

Baixe Setup.exe para instalacao completa ou Portable.zip para uso portatil, ou compile a partir do codigo-fonte com cargo build --release.

</div>

</details>

<details>
<summary><strong>Tiếng Việt</strong></summary>

<div>

****STORM ARCHIVATOR** - Trinh nen da luong sieu toc bang Rust voi giao dien STORM HYPER VELVET va ho tro hon 160 dinh dang.**

- Dong co song song HyperZIP cho ZIP va ZIP+Zstd voi phan tich entropy Smart Auto-Store va gop CRC32 GF(2).
- Trinh nen RAR5 thuan Rust khong can WinRAR cung 7Z song song voi bo loc BCJ x86 va tu dien toi 64 MB.
- Ho tro hon 160 dinh dang gom TAR.ZST (LDM 128 MB), TAR.XZ, TAR.BR, LZ4, ISO va cac goi du lieu tro choi.
- Zero-Disk RAM Studio phat HTTP 206 va sandbox tu don dep de xem va chay tep truc tiep khong can giai nen ra o dia.
- Menu ngu canh Windows 11 goc giup nen ngam khong cua so va kho khoa DPAPI gan theo trang web nguon.

Tai Setup.exe de cai dat day du voi menu Windows 11 hoac Portable.zip de chay ngay, hay bien dich bang cargo build --release.

</div>

</details>

<details>
<summary><strong>Беларуская</strong></summary>

<div>

****STORM ARCHIVATOR** - звышхуткі шматпаточны архіватар на Rust з інтэрфейсам STORM HYPER VELVET і падтрымкай 160+ фарматаў.**

- Рухавік HyperZIP для шматпаточнай упакоўкі ZIP і ZIP+Zstd з трохкропкавым аналізам энтрапіі Smart Auto-Store.
- Уласны чыста-Rust кампрэсар RAR5 без патрэбы ў WinRAR і паралельны 7Z са слоўнікамі да 64 МБ і фільтрам BCJ x86.
- Падтрымка больш за 160 фарматаў: TAR.ZST (LDM 128 МБ), TAR.XZ, TAR.BR, LZ4, BZ2, ISO і гульнявыя кантэйнеры.
- Прагляд і запуск файлаў прама з архіва без распакоўкі на дыск (Zero-Disk RAM Studio + HTTP 206 + эфемерная пясочніца).
- Натыўнае кантэкстнае меню Windows 11 для ціхай фонавай упакоўкі і сховішча пароляў DPAPI з прывязкай да сайтаў.

Спампуйце Setup.exe для поўнай усталёўкі з інтэграцыяй у Правадыр Windows 11 або Portable.zip для запуску без усталёўкі, ці збярыце праз cargo build --release.

</div>

</details>

<details>
<summary><strong>Русский</strong></summary>

<div>

****STORM ARCHIVATOR** - сверхбыстрый многопоточный архиватор на Rust с интерфейсом STORM HYPER VELVET и поддержкой 160+ форматов.**

- Параллельный движок HyperZIP для ZIP и ZIP+Zstd с трехточечным анализом энтропии Smart Auto-Store и GF(2)-объединением CRC32.
- Чисто-Rust компрессор RAR5 без установленного WinRAR и параллельный 7Z со словарями до 64 МБ и фильтром BCJ x86.
- Поддержка более 160 расширений: TAR.ZST (LDM 128 МБ), TAR.XZ, TAR.BR, LZ4, BZ2, ISO-9660 и игровые контейнеры.
- Просмотр и запуск прямо из архива без распаковки (Zero-Disk RAM Studio с HTTP 206 и эфемерная песочница).
- Нативное меню Windows 11 для тихой фоновой упаковки и хранилище ключей DPAPI с привязкой к сайтам.

Скачайте Setup.exe для полной установки с интеграцией в Windows 11 или Portable.zip для портативного запуска, либо соберите через cargo build --release.

</div>

</details>

<details>
<summary><strong>Українська</strong></summary>

<div>

****STORM ARCHIVATOR** - надшвидкий багатопотоковий архіватор на Rust з інтерфейсом STORM HYPER VELVET та підтримкою 160+ форматів.**

- Паралельний рушій HyperZIP для ZIP і ZIP+Zstd з триточковим аналізом ентропії Smart Auto-Store і GF(2)-об'єднанням CRC32.
- Чисто-Rust компресор RAR5 без потреби у WinRAR і паралельний 7Z зі словниками до 64 МБ та фільтром BCJ x86.
- Підтримка понад 160 форматів: TAR.ZST (LDM 128 МБ), TAR.XZ, TAR.BR, LZ4, BZ2, ISO-9660 та ігрові контейнери.
- Перегляд і запуск напряму з архіву без розпакування (Zero-Disk RAM Studio з HTTP 206 та ефемерна пісочниця).
- Нативне меню Windows 11 для тихого фонового пакування та сховище паролів DPAPI із прив'язкою до сайтів.

Завантажте Setup.exe для повного встановлення з інтеграцією у Windows 11 або Portable.zip для портативного запуску, чи зберіть через cargo build --release.

</div>

</details>

<details>
<summary><strong>اردو</strong></summary>

<div dir="rtl">

****STORM ARCHIVATOR** - STORM HYPER VELVET انٹرفیس اور 160+ فارمیٹس کی سپورٹ کے ساتھ Rust میں تیار کردہ انتہائی تیز ملٹی تھریڈڈ آرکائیور۔**

- ZIP اور ZIP+Zstd کے لیے متوازی HyperZIP انجن، Smart Auto-Store اینٹروپی تجزیہ اور GF(2) CRC32 امتزاج۔
- WinRAR کے بغیر کام کرنے والا خالص Rust RAR5 کمپریسر اور BCJ x86 فلٹر و 64 MB ڈکشنری کے ساتھ متوازی 7Z انجن۔
- TAR.ZST، TAR.XZ، TAR.BR، LZ4، ISO اور گیم کنٹینرز سمیت 160 سے زائد فارمیٹس کی مکمل معاونت۔
- ڈسک پر ان پیک کیے بغیر HTTP 206 اسٹریمنگ کے ساتھ Zero-Disk RAM پیش نظارہ اور خودکار صفائی والا عارضی سینڈ باکس۔
- خاموش بیک گراؤنڈ پیکنگ کے ساتھ مقامی Windows 11 ایکسپلورر مینیو اور سائٹ سے منسلک DPAPI پاس ورڈ والٹ۔

مکمل انسٹالیشن کے لیے Setup.exe یا پورٹیبل استعمال کے لیے Portable.zip ڈاؤن لوڈ کریں، یا cargo build --release سے سورس سے بلڈ کریں۔

</div>

</details>

<details>
<summary><strong>العربية</strong></summary>

<div dir="rtl">

****STORM ARCHIVATOR** - أداة أرشفة متعددة الخيوط فائقة السرعة بلغة Rust مع واجهة STORM HYPER VELVET ودعم أكثر من 160 صيغة.**

- محرك HyperZIP المتوازي للضغط السريع بصيغتي ZIP وZIP+Zstd مع تحليل الإنتروبيا Smart Auto-Store.
- ضاغط RAR5 نقي بلغة Rust يعمل بدون WinRAR بالإضافة إلى 7Z المتوازي بمرشح BCJ x86 وقواميس 64 ميجابايت.
- دعم أكثر من 160 صيغة تشمل TAR.ZST وTAR.XZ وTAR.BR وLZ4 وحاويات الألعاب وصور الأقراص.
- معاينة وتشغيل الملفات مباشرة من الذاكرة بتقنية Zero-Disk مع بث HTTP 206 وصندوق رمل مؤقت ذاتي التنظيف.
- دمج أصلي في قائمة النقر بزر الفأرة الأيمن في Windows 11 مع خزنة كلمات مرور DPAPI مرتبطة بالمصدر.

قم بتنزيل Setup.exe للتثبيت الكامل مع قائمة Windows 11 أو استخدم Portable.zip للتشغيل الفوري، أو ابنِ المشروع عبر cargo build --release.

</div>

</details>

<details>
<summary><strong>हिन्दी</strong></summary>

<div>

****STORM ARCHIVATOR** - STORM HYPER VELVET इंटरफ़ेस और 160+ फ़ॉर्मेट सपोर्ट वाला Rust-आधारित अल्ट्रा-फास्ट मल्टी-थ्रेडेड आर्काइवर।**

- ZIP और ZIP+Zstd के लिए समानांतर HyperZIP इंजन, Smart Auto-Store एन्ट्रॉपी विश्लेषण और GF(2) CRC32 संयोजन।
- बिना WinRAR के काम करने वाला शुद्ध-Rust RAR5 कंप्रेसर तथा BCJ x86 फ़िल्टर और 64 MB डिक्शनरी वाला समानांतर 7Z इंजन।
- TAR.ZST, TAR.XZ, TAR.BR, LZ4, ISO और गेम आर्काइव सहित 160 से अधिक फ़ॉर्मेट का पूर्ण समर्थन।
- डिस्क पर अनपैक किए बिना HTTP 206 स्ट्रीमिंग के साथ Zero-Disk RAM प्रीव्यू और ऑटो-क्लीन सैंडबॉक्स निष्पादन।
- शांत बैकग्राउंड पैकिंग के साथ नेटिव Windows 11 एक्सप्लोरर मेनू और साइट-बाउंड DPAPI पासवर्ड वॉल्ट।

पूर्ण इंस्टॉलेशन के लिए Setup.exe या पोर्टेबल उपयोग के लिए Portable.zip डाउनलोड करें, अथवा cargo build --release से सोर्स से बिल्ड करें।

</div>

</details>

<details>
<summary><strong>বাংলা</strong></summary>

<div>

****STORM ARCHIVATOR** - STORM HYPER VELVET ইন্টারফেস এবং 160+ ফরম্যাট সমর্থনসহ Rust-এ নির্মিত অতি-দ্রুত মাল্টি-থ্রেডেড আর্কাইভার।**

- ZIP ও ZIP+Zstd-এর জন্য SIMD-ত্বরিত HyperZIP ইঞ্জিন এবং Smart Auto-Store এনট্রপি বিশ্লেষণ।
- WinRAR ছাড়াই পিওর-Rust RAR5 কম্প্রেসর এবং BCJ x86 ফিল্টার ও 64 MB ডিকশনারিসহ প্যারালাল 7Z।
- TAR.ZST, TAR.XZ, TAR.BR, LZ4, ISO এবং গেম কন্টেইনারসহ 160-টির বেশি ফরম্যাটের পূর্ণ সমর্থন।
- ডিস্কে আনপ্যাক না করেই Zero-Disk RAM প্রিভিউ (HTTP 206) ও স্বয়ংক্রিয়ভাবে পরিষ্কার হওয়া স্যান্ডবক্স রান।
- নীরব ব্যাকগ্রাউন্ড প্যাকিংসহ নেটিভ Windows 11 এক্সপ্লোরার মেনু এবং সাইট-ভিত্তিক DPAPI পাসওয়ার্ড ভল্ট।

সম্পূর্ণ সেটআপের জন্য Setup.exe অথবা পোর্টেবল ব্যবহারের জন্য Portable.zip ডাউনলোড করুন, কিংবা cargo build --release দিয়ে সোর্স থেকে বিল্ড করুন।

</div>

</details>

<details>
<summary><strong>日本語</strong></summary>

<div>

****STORM ARCHIVATOR** - STORM HYPER VELVETインターフェースと160以上の形式に対応したRust製超高速マルチスレッドアーカイバ。**

- Smart Auto-Storeエントロピー判定とGF(2) CRC32結合を備えたZIPおよびZIP+Zstd向け並列HyperZIPエンジン。
- WinRAR不要で動作する純Rust製RAR5コンプレッサーと、BCJ x86フィルタおよび最大64 MB辞書対応の並列7Zエンジン。
- TAR.ZST (LDM 128 MB)、TAR.XZ、TAR.BR、LZ4、ISO、各種ゲームアーカイブなど160以上の形式に対応。
- ディスクへ展開せずHTTP 206ストリーミングで閲覧・実行できるZero-Disk RAM Studioと自動削除サンドボックス。
- サイレント背景圧縮に対応したネイティブWindows 11エクスプローラーメニューとサイト紐付けDPAPI鍵保管庫。

完全インストールにはSetup.exe、ポータブル利用にはPortable.zipをダウンロードするか、cargo build --releaseでソースからビルドしてください。

</div>

</details>

<details>
<summary><strong>简体中文</strong></summary>

<div>

****STORM ARCHIVATOR** - 基于 Rust 构建的超高速多线程压缩工具，搭载 STORM HYPER VELVET 界面并支持 160+ 种格式。**

- 面向 ZIP 与 ZIP+Zstd 的并行 HyperZIP 引擎，具备三点 Smart Auto-Store 熵分析与 GF(2) CRC32 合并。
- 无需安装 WinRAR 即可运行的纯 Rust RAR5 压缩器，以及支持 BCJ x86 过滤和最高 64 MB 字典的并行 7Z 引擎。
- 支持 160 多种格式，涵盖 TAR.ZST (128 MB LDM)、TAR.XZ、TAR.BR、LZ4、ISO 及多种游戏资源容器。
- Zero-Disk RAM Studio 支持 HTTP 206 流式预览与自动清理的临时沙箱，无需解压到磁盘即可直接运行文件。
- 原生 Windows 11 资源管理器右键菜单支持静默后台打包，以及基于来源绑定的 DPAPI 密码保险库。

下载 Setup.exe 完成包含 Windows 11 菜单集成的安装，或使用 Portable.zip 即开即用，亦可通过 cargo build --release 从源码构建。

</div>

</details>
