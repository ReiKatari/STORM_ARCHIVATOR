#![allow(non_snake_case)]

use core::ffi::c_void;
use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_NOINTERFACE, E_NOTIMPL, E_OUTOFMEMORY,
    E_POINTER, HMODULE, S_FALSE, S_OK,
};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::System::Com::{
    CoTaskMemAlloc, CoTaskMemFree, IBindCtx, IClassFactory, IClassFactory_Impl,
};
use windows::Win32::System::Ole::{IObjectWithSite, IObjectWithSite_Impl};
use windows::Win32::System::LibraryLoader::{DisableThreadLibraryCalls, GetModuleFileNameW};
use windows::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows::Win32::System::Threading::{
    CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW,
};
use windows::Win32::UI::Shell::{
    IEnumExplorerCommand, IEnumExplorerCommand_Impl, IExplorerCommand, IExplorerCommand_Impl,
    IShellItemArray, ECF_DEFAULT, ECF_HASSUBCOMMANDS,
    ECF_ISSEPARATOR, ECS_ENABLED, ECS_HIDDEN, SIGDN_FILESYSPATH,
};
use windows_core::{implement, BOOL, GUID, HRESULT, IUnknown, Interface, PWSTR, Ref, Result};

// CLSID: {574f524d-4152-4348-8130-53544f524d31}
const CLSID_STORM_ROOT: GUID = GUID::from_u128(0x574f524d_4152_4348_8130_53544f524d31);

static DLL_HMODULE: AtomicIsize = AtomicIsize::new(0);
static LIVE_OBJECTS: AtomicIsize = AtomicIsize::new(0);
static LANG_CACHE: Mutex<Option<(Instant, &'static str)>> = Mutex::new(None);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CmdKind {
    Open,
    ExtractSmart,
    ExtractHere,
    ExtractToFolder,
    ExtractEach,
    ExtractPrompt,
    Test,
    Separator,
    PackDialog,
    PackZip,
    PackRar,
    Pack7z,
    PackZst,
}

const ALL_CMD_KINDS: [CmdKind; 13] = [
    CmdKind::Open,
    CmdKind::ExtractSmart,
    CmdKind::ExtractHere,
    CmdKind::ExtractToFolder,
    CmdKind::ExtractEach,
    CmdKind::ExtractPrompt,
    CmdKind::Test,
    CmdKind::Separator,
    CmdKind::PackDialog,
    CmdKind::PackZip,
    CmdKind::PackRar,
    CmdKind::Pack7z,
    CmdKind::PackZst,
];

impl CmdKind {
    fn canonical_guid(self) -> GUID {
        let low: u128 = match self {
            CmdKind::Open => 0x01,
            CmdKind::ExtractSmart => 0x02,
            CmdKind::ExtractHere => 0x03,
            CmdKind::ExtractToFolder => 0x04,
            CmdKind::ExtractPrompt => 0x05,
            CmdKind::Test => 0x06,
            CmdKind::Separator => 0x07,
            CmdKind::PackDialog => 0x08,
            CmdKind::PackZip => 0x09,
            CmdKind::Pack7z => 0x0A,
            CmdKind::PackZst => 0x0B,
            CmdKind::PackRar => 0x0C,
            CmdKind::ExtractEach => 0x0D,
        };
        GUID::from_u128(0x574f524d_4152_4348_8130_53544f524e00 | low)
    }

    fn archive_only(self) -> bool {
        matches!(
            self,
            CmdKind::Open
                | CmdKind::ExtractSmart
                | CmdKind::ExtractHere
                | CmdKind::ExtractToFolder
                | CmdKind::ExtractEach
                | CmdKind::ExtractPrompt
                | CmdKind::Test
                | CmdKind::Separator
        )
    }
}

struct Labels {
    open: &'static str,
    extract_smart: &'static str,
    extract_here: &'static str,
    extract_to_folder: &'static str,
    extract_each: &'static str,
    extract_prompt: &'static str,
    test: &'static str,
    pack_dialog: &'static str,
    pack_zip: &'static str,
    pack_rar: &'static str,
    pack_7z: &'static str,
    pack_zst: &'static str,
    pack_to_prefix: &'static str,
    extract_to_prefix: &'static str,
}

fn labels_for_lang(lang: &str) -> Labels {
    match lang {
        "ru" => Labels {
            open: "Открыть в STORM ARCHIVATOR",
            extract_smart: "Умная распаковка",
            extract_here: "Распаковать здесь",
            extract_to_folder: "Распаковать в папку",
            extract_each: "Распаковать каждый архив в свою папку",
            extract_prompt: "Распаковать файлы...",
            test: "Проверить архив",
            pack_dialog: "Добавить в архив...",
            pack_zip: "Упаковать в .zip (Turbo)",
            pack_rar: "Упаковать в .rar",
            pack_7z: "Упаковать в .7z",
            pack_zst: "Упаковать в .tar.zst",
            pack_to_prefix: "Упаковать в",
            extract_to_prefix: "Распаковать в",
        },
        "uk" => Labels {
            open: "Відкрити в STORM ARCHIVATOR",
            extract_smart: "Розумне розпакування",
            extract_here: "Розпакувати тут",
            extract_to_folder: "Розпакувати в папку",
            extract_each: "Розпакувати кожен архів у власну папку",
            extract_prompt: "Розпакувати файли...",
            test: "Перевірити архів",
            pack_dialog: "Додати в архів...",
            pack_zip: "Упакувати в .zip (Turbo)",
            pack_rar: "Упакувати в .rar",
            pack_7z: "Упакувати в .7z",
            pack_zst: "Упакувати в .tar.zst",
            pack_to_prefix: "Упакувати в",
            extract_to_prefix: "Розпакувати в",
        },
        "be" => Labels {
            open: "Адкрыць у STORM ARCHIVATOR",
            extract_smart: "Разумная распакоўка",
            extract_here: "Распакаваць тут",
            extract_to_folder: "Распакаваць у папку",
            extract_each: "Распакаваць кожны архіў у асобную папку",
            extract_prompt: "Распакаваць файлы...",
            test: "Праверыць архіў",
            pack_dialog: "Дадаць у архіў...",
            pack_zip: "Упакаваць у .zip (Turbo)",
            pack_rar: "Упакаваць у .rar",
            pack_7z: "Упакаваць у .7z",
            pack_zst: "Упакаваць у .tar.zst",
            pack_to_prefix: "Упакаваць у",
            extract_to_prefix: "Распакаваць у",
        },
        "de" => Labels {
            open: "In STORM ARCHIVATOR öffnen",
            extract_smart: "Smart entpacken",
            extract_here: "Hier entpacken",
            extract_to_folder: "In Ordner entpacken",
            extract_each: "Jedes Archiv in eigenen Ordner entpacken",
            extract_prompt: "Entpacken nach...",
            test: "Archiv testen",
            pack_dialog: "Zu Archiv hinzufügen...",
            pack_zip: "In .zip packen (Turbo)",
            pack_rar: "In .rar packen",
            pack_7z: "In .7z packen",
            pack_zst: "In .tar.zst packen",
            pack_to_prefix: "Packen in",
            extract_to_prefix: "Entpacken nach",
        },
        "fr" => Labels {
            open: "Ouvrir dans STORM ARCHIVATOR",
            extract_smart: "Extraction intelligente",
            extract_here: "Extraire ici",
            extract_to_folder: "Extraire dans un dossier",
            extract_each: "Extraire chaque archive dans son propre dossier",
            extract_prompt: "Extraire vers...",
            test: "Tester l'archive",
            pack_dialog: "Ajouter à l'archive...",
            pack_zip: "Compresser en .zip (Turbo)",
            pack_rar: "Compresser en .rar",
            pack_7z: "Compresser en .7z",
            pack_zst: "Compresser en .tar.zst",
            pack_to_prefix: "Compresser en",
            extract_to_prefix: "Extraire vers",
        },
        "es" => Labels {
            open: "Abrir en STORM ARCHIVATOR",
            extract_smart: "Extracción inteligente",
            extract_here: "Extraer aquí",
            extract_to_folder: "Extraer en carpeta",
            extract_each: "Extraer cada archivo en su propia carpeta",
            extract_prompt: "Extraer ficheros...",
            test: "Comprobar archivo",
            pack_dialog: "Añadir al archivo...",
            pack_zip: "Comprimir en .zip (Turbo)",
            pack_rar: "Comprimir en .rar",
            pack_7z: "Comprimir en .7z",
            pack_zst: "Comprimir en .tar.zst",
            pack_to_prefix: "Comprimir en",
            extract_to_prefix: "Extraer en",
        },
        "it" => Labels {
            open: "Apri in STORM ARCHIVATOR",
            extract_smart: "Estrazione intelligente",
            extract_here: "Estrai qui",
            extract_to_folder: "Estrai in cartella",
            extract_each: "Estrai ogni archivio nella propria cartella",
            extract_prompt: "Estrai in...",
            test: "Verifica archivio",
            pack_dialog: "Aggiungi all'archivio...",
            pack_zip: "Comprimi in .zip (Turbo)",
            pack_rar: "Comprimi in .rar",
            pack_7z: "Comprimi in .7z",
            pack_zst: "Comprimi in .tar.zst",
            pack_to_prefix: "Comprimi in",
            extract_to_prefix: "Estrai in",
        },
        "pt-BR" => Labels {
            open: "Abrir no STORM ARCHIVATOR",
            extract_smart: "Extração inteligente",
            extract_here: "Extrair aqui",
            extract_to_folder: "Extrair para pasta",
            extract_each: "Extrair cada arquivo em sua própria pasta",
            extract_prompt: "Extrair arquivos...",
            test: "Testar arquivo",
            pack_dialog: "Adicionar ao arquivo...",
            pack_zip: "Compactar em .zip (Turbo)",
            pack_rar: "Compactar em .rar",
            pack_7z: "Compactar em .7z",
            pack_zst: "Compactar em .tar.zst",
            pack_to_prefix: "Compactar em",
            extract_to_prefix: "Extrair para",
        },
        "vi" => Labels {
            open: "Mở bằng STORM ARCHIVATOR",
            extract_smart: "Giải nén thông minh",
            extract_here: "Giải nén tại đây",
            extract_to_folder: "Giải nén vào thư mục",
            extract_each: "Giải nén mỗi tệp nén vào thư mục riêng",
            extract_prompt: "Giải nén tới...",
            test: "Kiểm tra tệp nén",
            pack_dialog: "Thêm vào tệp nén...",
            pack_zip: "Nén thành .zip (Turbo)",
            pack_rar: "Nén thành .rar",
            pack_7z: "Nén thành .7z",
            pack_zst: "Nén thành .tar.zst",
            pack_to_prefix: "Nén thành",
            extract_to_prefix: "Giải nén vào",
        },
        "ar" => Labels {
            open: "فتح في STORM ARCHIVATOR",
            extract_smart: "استخراج ذكي",
            extract_here: "استخراج هنا",
            extract_to_folder: "استخراج إلى مجلد",
            extract_each: "استخراج كل أرشيف إلى مجلده الخاص",
            extract_prompt: "استخراج الملفات...",
            test: "فحص الأرشيف",
            pack_dialog: "إضافة إلى أرشيف...",
            pack_zip: "ضغط إلى .zip (Turbo)",
            pack_rar: "ضغط إلى .rar",
            pack_7z: "ضغط إلى .7z",
            pack_zst: "ضغط إلى .tar.zst",
            pack_to_prefix: "ضغط إلى",
            extract_to_prefix: "استخراج إلى",
        },
        "ur" => Labels {
            open: "STORM ARCHIVATOR میں کھولیں",
            extract_smart: "اسمارٹ ایکسٹریکٹ",
            extract_here: "یہاں نکالیں",
            extract_to_folder: "فولڈر میں نکالیں",
            extract_each: "ہر آرکائیو کو الگ فولڈر میں نکالیں",
            extract_prompt: "فائلیں نکالیں...",
            test: "آرکائیو جانچیں",
            pack_dialog: "آرکائیو میں شامل کریں...",
            pack_zip: ".zip میں پیک کریں (Turbo)",
            pack_rar: ".rar میں پیک کریں",
            pack_7z: ".7z میں پیک کریں",
            pack_zst: ".tar.zst میں پیک کریں",
            pack_to_prefix: "پیک کریں",
            extract_to_prefix: "نکالیں",
        },
        "hi" => Labels {
            open: "STORM ARCHIVATOR में खोलें",
            extract_smart: "स्मार्ट एक्सट्रैक्ट",
            extract_here: "यहाँ निकालें",
            extract_to_folder: "फ़ोल्डर में निकालें",
            extract_each: "प्रत्येक आर्काइव को अलग फ़ोल्डर में निकालें",
            extract_prompt: "फ़ाइलें निकालें...",
            test: "आर्काइव जांचें",
            pack_dialog: "आर्काइव में जोड़ें...",
            pack_zip: ".zip में पैक करें (Turbo)",
            pack_rar: ".rar में पैक करें",
            pack_7z: ".7z में पैक करें",
            pack_zst: ".tar.zst में पैक करें",
            pack_to_prefix: "पैक करें",
            extract_to_prefix: "निकालें",
        },
        "bn" => Labels {
            open: "STORM ARCHIVATOR-এ খুলুন",
            extract_smart: "স্মার্ট এক্সট্রাক্ট",
            extract_here: "এখানে আনজিপ করুন",
            extract_to_folder: "ফোল্ডারে আনজিপ করুন",
            extract_each: "প্রতিটি আর্কাইভ আলাদা ফোল্ডারে এক্সট্র্যাক্ট করুন",
            extract_prompt: "ফাইল আনজিপ...",
            test: "আর্কাইভ পরীক্ষা",
            pack_dialog: "আর্কাইভে যোগ করুন...",
            pack_zip: ".zip-এ প্যাক করুন (Turbo)",
            pack_rar: ".rar-এ প্যাক করুন",
            pack_7z: ".7z-এ প্যাক করুন",
            pack_zst: ".tar.zst-এ প্যাক করুন",
            pack_to_prefix: "প্যাক করুন",
            extract_to_prefix: "আনজিপ করুন",
        },
        "ja" => Labels {
            open: "STORM ARCHIVATOR で開く",
            extract_smart: "スマート展開",
            extract_here: "ここに展開",
            extract_to_folder: "フォルダへ展開",
            extract_each: "各アーカイブを個別のフォルダに展開",
            extract_prompt: "場所を指定して展開...",
            test: "アーカイブをテスト",
            pack_dialog: "アーカイブに追加...",
            pack_zip: ".zip に圧縮 (Turbo)",
            pack_rar: ".rar に圧縮",
            pack_7z: ".7z に圧縮",
            pack_zst: ".tar.zst に圧縮",
            pack_to_prefix: "圧縮先",
            extract_to_prefix: "展開先",
        },
        "zh" => Labels {
            open: "用 STORM ARCHIVATOR 打开",
            extract_smart: "智能解压",
            extract_here: "解压到当前文件夹",
            extract_to_folder: "解压到文件夹",
            extract_each: "将每个压缩包解压到单独文件夹",
            extract_prompt: "解压文件...",
            test: "测试压缩包",
            pack_dialog: "添加到压缩包...",
            pack_zip: "压缩为 .zip (Turbo)",
            pack_rar: "压缩为 .rar",
            pack_7z: "压缩为 .7z",
            pack_zst: "压缩为 .tar.zst",
            pack_to_prefix: "压缩为",
            extract_to_prefix: "解压到",
        },
        _ => Labels {
            open: "Open in STORM ARCHIVATOR",
            extract_smart: "Smart Extract",
            extract_here: "Extract here",
            extract_to_folder: "Extract to folder",
            extract_each: "Extract each archive to its own folder",
            extract_prompt: "Extract files...",
            test: "Test archive",
            pack_dialog: "Add to archive...",
            pack_zip: "Compress to .zip (Turbo)",
            pack_rar: "Compress to .rar",
            pack_7z: "Compress to .7z",
            pack_zst: "Compress to .tar.zst",
            pack_to_prefix: "Add to",
            extract_to_prefix: "Extract to",
        },
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(core::iter::once(0)).collect()
}

fn alloc_co_wstr(s: &str) -> Result<PWSTR> {
    let wide = to_wide(s);
    let byte_len = wide.len() * 2;
    let ptr = unsafe { CoTaskMemAlloc(byte_len) } as *mut u16;
    if ptr.is_null() {
        return Err(E_OUTOFMEMORY.into());
    }
    unsafe {
        core::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
    }
    Ok(PWSTR(ptr))
}

fn dll_path() -> Option<PathBuf> {
    let h = DLL_HMODULE.load(Ordering::Relaxed);
    if h == 0 {
        return None;
    }
    let mut buf = vec![0u16; 1024];
    let len = unsafe { GetModuleFileNameW(Some(HMODULE(h as *mut c_void)), &mut buf) } as usize;
    if len == 0 {
        return None;
    }
    let s = String::from_utf16_lossy(&buf[..len]);
    Some(PathBuf::from(s))
}

fn dll_dir() -> Option<PathBuf> {
    dll_path().and_then(|p| p.parent().map(|d| d.to_path_buf()))
}

fn icon_location_string() -> Result<PWSTR> {
    let path = dll_path()
        .or_else(resolve_exe_path)
        .ok_or_else(|| HRESULT(0x80070002u32 as i32))?;
    alloc_co_wstr(&format!("{},0", path.to_string_lossy()))
}

fn resolve_exe_path() -> Option<PathBuf> {
    let dir = dll_dir()?;
    let primary = dir.join("STORM ARCHIVATOR.exe");
    if primary.exists() {
        return Some(primary);
    }
    let fallback = dir.join("storm_archivator.exe");
    if fallback.exists() {
        return Some(fallback);
    }
    None
}

fn map_langid(lang_id: u16) -> &'static str {
    let primary = lang_id & 0x03FF;
    match primary {
        0x19 => "ru",
        0x22 => "uk",
        0x23 => "be",
        0x07 => "de",
        0x0C => "fr",
        0x0A => "es",
        0x10 => "it",
        0x16 => "pt-BR",
        0x2A => "vi",
        0x01 => "ar",
        0x20 => "ur",
        0x39 => "hi",
        0x45 => "bn",
        0x11 => "ja",
        0x04 => "zh",
        _ => "en",
    }
}

fn normalize_lang(raw: &str) -> Option<&'static str> {
    let l = raw.trim().to_ascii_lowercase();
    if l.is_empty() || l == "auto" {
        return None;
    }
    if l.starts_with("pt") {
        return Some("pt-BR");
    }
    if l.starts_with("zh") {
        return Some("zh");
    }
    let two: String = l.chars().take(2).collect();
    match two.as_str() {
        "de" => Some("de"),
        "en" => Some("en"),
        "es" => Some("es"),
        "fr" => Some("fr"),
        "it" => Some("it"),
        "vi" => Some("vi"),
        "be" => Some("be"),
        "ru" => Some("ru"),
        "uk" => Some("uk"),
        "ur" => Some("ur"),
        "ar" => Some("ar"),
        "hi" => Some("hi"),
        "bn" => Some("bn"),
        "ja" => Some("ja"),
        _ => None,
    }
}

fn parse_lang_from_settings(path: &Path) -> Option<&'static str> {
    let raw = fs::read_to_string(path).ok()?;
    let idx = raw.find("\"language\"")?;
    let rest = &raw[idx + "\"language\"".len()..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    let after = after.strip_prefix('"')?;
    let end = after.find('"')?;
    normalize_lang(&after[..end])
}

fn resolve_lang() -> &'static str {
    if let Ok(guard) = LANG_CACHE.lock() {
        if let Some((ts, code)) = *guard {
            if ts.elapsed() < Duration::from_secs(5) {
                return code;
            }
        }
    }
    let resolved = resolve_lang_uncached();
    if let Ok(mut guard) = LANG_CACHE.lock() {
        *guard = Some((Instant::now(), resolved));
    }
    resolved
}

fn resolve_lang_from_roots(
    dll_dir: Option<&Path>,
    local_appdata: Option<&Path>,
    roaming_appdata: Option<&Path>,
) -> Option<&'static str> {
    if let Some(dir) = dll_dir {
        if dir.join(".portable").exists() || dir.join("portable.flag").exists() {
            for cfg in [dir.join("data").join("settings.json"), dir.join("settings.json")] {
                if cfg.exists() {
                    if let Some(code) = parse_lang_from_settings(&cfg) {
                        return Some(code);
                    }
                    return None;
                }
            }
        }
    }
    if let Some(local) = local_appdata {
        let local_cfg = local.join("STORM ARCHIVATOR").join("settings.json");
        if local_cfg.exists() {
            return parse_lang_from_settings(&local_cfg);
        }
    }
    if let Some(roaming) = roaming_appdata {
        let roaming_cfg = roaming.join("STORM ARCHIVATOR").join("settings.json");
        if roaming_cfg.exists() {
            return parse_lang_from_settings(&roaming_cfg);
        }
    }
    None
}

fn resolve_lang_uncached() -> &'static str {
    let ddir = dll_dir();
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
    if let Some(code) = resolve_lang_from_roots(ddir.as_deref(), local.as_deref(), roaming.as_deref()) {
        return code;
    }
    let lid = unsafe { GetUserDefaultUILanguage() };
    map_langid(lid)
}

fn match_part_rar_suffix(lower: &str) -> Option<usize> {
    let base = lower.strip_suffix(".rar")?;
    let idx = base.rfind(".part")?;
    let digits = &base[idx + 5..];
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        Some(lower.len() - idx)
    } else {
        None
    }
}

fn is_split_volume_ext(ext: &str) -> bool {
    if ext.len() == 3 && ext.bytes().all(|b| b.is_ascii_digit()) && ext != "000" {
        return true;
    }
    if ext.len() >= 3
        && (ext.starts_with('r') || ext.starts_with('z'))
        && ext[1..].bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    false
}

fn is_archive_path(p: &str) -> bool {
    let lower = p.to_ascii_lowercase();
    if match_part_rar_suffix(&lower).is_some() {
        return true;
    }
    const COMPOUNDS: &[&str] = &[
        ".tar.zst", ".tar.zstd", ".tar.gz", ".tar.gzip", ".tar.xz", ".tar.bz2",
        ".tar.bzip2", ".tar.lz4", ".tar.br", ".tar.lzma", ".tar.lz", ".tar.sz",
        ".tar.z",
    ];
    if COMPOUNDS.iter().any(|c| lower.ends_with(c)) {
        return true;
    }
    let ext = Path::new(&lower)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    if is_split_volume_ext(ext) {
        return true;
    }
    matches!(
        ext,
        "zip" | "7z" | "rar" | "cbr" | "tar" | "tgz" | "tzst" | "txz" | "tbz2" | "tbz"
            | "tlz4" | "tbr" | "tlz" | "taz" | "zst" | "zstd" | "gz" | "gzip" | "xz" | "bz2"
            | "bzip2" | "lz4" | "br" | "sz" | "snappy" | "lzma" | "lz" | "z" | "cab" | "ar"
            | "cpio" | "iso" | "udf" | "asar" | "pak" | "vpk" | "wad" | "bsa" | "ba2" | "phar"
            | "arch" | "arch00" | "arch01" | "arch02" | "arch03" | "arch04" | "arch05" | "arch06"
            | "arc" | "lha" | "lzh" | "arj" | "xar" | "pkg" | "deb" | "rpm" | "msi" | "msp"
            | "wim" | "esd" | "swm" | "chm" | "dmg" | "squashfs" | "cramfs" | "zpaq"
            | "jar" | "war" | "ear" | "apk" | "aab" | "xpi" | "crx" | "whl" | "nupkg" | "vsix"
            | "epub" | "cbz" | "cbt" | "cb7" | "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp"
            | "vhd" | "vhdx" | "vmdk" | "vdi" | "qcow" | "qcow2" | "img" | "appx" | "msix"
            | "ipk" | "snupkg" | "fbz" | "kmz" | "uue" | "uu" | "xxe" | "b64"
    )
}

fn strip_archive_stem(file_name: &str) -> String {
    let lower = file_name.to_ascii_lowercase();
    if let Some(suf_len) = match_part_rar_suffix(&lower) {
        let keep = file_name.len().saturating_sub(suf_len);
        let s = file_name[..keep].trim();
        return if s.is_empty() { "archive".to_string() } else { s.to_string() };
    }
    const COMPOUNDS: &[&str] = &[
        ".tar.zst", ".tar.zstd", ".tar.gz", ".tar.gzip", ".tar.xz", ".tar.bz2",
        ".tar.bzip2", ".tar.lz4", ".tar.br", ".tar.lzma", ".tar.lz", ".tar.sz",
        ".tar.z",
    ];
    for c in COMPOUNDS {
        if lower.ends_with(c) {
            let keep = file_name.len().saturating_sub(c.len());
            let s = file_name[..keep].trim();
            return if s.is_empty() { "archive".to_string() } else { s.to_string() };
        }
    }
    if let Some(dot) = file_name.rfind('.') {
        if dot > 0 {
            let ext = &lower[dot + 1..];
            let mut base = file_name[..dot].trim();
            // Strip inner container extension for split volumes such as .zip.001 / .7z.002 / .tar.003 / .rar.001
            if ext.len() == 3 && ext.bytes().all(|b| b.is_ascii_digit()) && ext != "000" {
                let base_lower = base.to_ascii_lowercase();
                for inner in [".zip", ".7z", ".tar", ".rar"] {
                    if base_lower.ends_with(inner) {
                        base = base[..base.len() - inner.len()].trim();
                        break;
                    }
                }
            }
            return if base.is_empty() { "archive".to_string() } else { base.to_string() };
        }
    }
    file_name.to_string()
}

fn stem_for_pack(path: &str) -> String {
    let p = Path::new(path);
    if p.is_dir() {
        return p.file_name().and_then(|n| n.to_str()).unwrap_or("archive").to_string();
    }
    strip_archive_stem(p.file_name().and_then(|n| n.to_str()).unwrap_or("archive"))
}

fn stem_for_multi_pack(paths: &[String]) -> Option<String> {
    if paths.is_empty() {
        return None;
    }
    if paths.len() == 1 {
        return Some(truncate_label(&stem_for_pack(&paths[0]), 28));
    }
    let trimmed = paths[0].trim_end_matches(|c| c == '\\' || c == '/');
    let p = if trimmed.ends_with(':') { Path::new(&paths[0]) } else { Path::new(trimmed) };
    let parent_name = p
        .parent()
        .and_then(|d| d.file_name())
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    parent_name.map(|n| truncate_label(n, 28))
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    let prefix: String = s.chars().take(max_chars.saturating_sub(3)).collect();
    format!("{prefix}...")
}

fn extract_paths(psiitemarray: Ref<IShellItemArray>) -> Vec<String> {
    let mut out = Vec::new();
    let Some(arr) = psiitemarray.as_ref() else {
        return out;
    };
    let count = unsafe { arr.GetCount() }.unwrap_or(0);
    for i in 0..count {
        if let Ok(item) = unsafe { arr.GetItemAt(i) } {
            if let Ok(pwstr) = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) } {
                if !pwstr.is_null() {
                    let s = unsafe { pwstr.to_string() }.unwrap_or_default();
                    unsafe { CoTaskMemFree(Some(pwstr.0 as *const c_void)) };
                    if !s.is_empty() {
                        out.push(s);
                    }
                }
            }
        }
    }
    out
}

fn quote_win_arg(arg: &str) -> String {
    if !arg.contains(' ') && !arg.contains('\t') && !arg.contains('"') {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            for _ in 0..(backslashes * 2 + 1) {
                out.push('\\');
            }
            out.push('"');
            backslashes = 0;
        } else {
            for _ in 0..backslashes {
                out.push('\\');
            }
            backslashes = 0;
            out.push(ch);
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

fn should_spill_paths_file(cmd_prefix_len: usize, paths: &[String]) -> bool {
    let estimated_len: usize = paths.iter().map(|p| p.len() + 4).sum();
    paths.len() > 8 || cmd_prefix_len + estimated_len > 4000
}

fn launch_storm(flag: Option<&str>, paths: &[String]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let Some(exe) = resolve_exe_path() else {
        return Err(HRESULT(0x80070002u32 as i32).into()); // ERROR_FILE_NOT_FOUND
    };
    let exe_str = exe.to_string_lossy().to_string();
    let mut cmd_line = quote_win_arg(&exe_str);
    if let Some(f) = flag {
        cmd_line.push(' ');
        cmd_line.push_str(f);
    }
    if should_spill_paths_file(cmd_line.len(), paths) {
        static SEQ: AtomicU32 = AtomicU32::new(1);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let list_path = std::env::temp_dir().join(format!("storm_shell_paths_{}__{}.txt", std::process::id(), seq));
        let payload = paths.join("\r\n") + "\r\n";
        if fs::write(&list_path, payload.as_bytes()).is_ok() {
            cmd_line.push_str(" --paths-file ");
            cmd_line.push_str(&quote_win_arg(&list_path.to_string_lossy()));
        } else {
            for p in paths {
                cmd_line.push(' ');
                cmd_line.push_str(&quote_win_arg(p));
            }
        }
    } else {
        for p in paths {
            cmd_line.push(' ');
            cmd_line.push_str(&quote_win_arg(p));
        }
    }
    let exe_w = to_wide(&exe_str);
    let mut cmd_w = to_wide(&cmd_line);
    let si = STARTUPINFOW {
        cb: core::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();
    unsafe {
        CreateProcessW(
            PWSTR(exe_w.as_ptr() as *mut u16),
            Some(PWSTR(cmd_w.as_mut_ptr())),
            None,
            None,
            false,
            Default::default(),
            None,
            None,
            &si,
            &mut pi,
        )?;
        let _ = windows::Win32::Foundation::CloseHandle(pi.hThread);
        let _ = windows::Win32::Foundation::CloseHandle(pi.hProcess);
    }
    Ok(())
}

#[implement(IExplorerCommand)]
struct StormChildCommand {
    kind: CmdKind,
}

impl StormChildCommand {
    fn new(kind: CmdKind) -> Self {
        LIVE_OBJECTS.fetch_add(1, Ordering::Relaxed);
        Self { kind }
    }
}

impl Drop for StormChildCommand {
    fn drop(&mut self) {
        LIVE_OBJECTS.fetch_sub(1, Ordering::Relaxed);
    }
}

impl IExplorerCommand_Impl for StormChildCommand_Impl {
    fn GetTitle(&self, psiitemarray: Ref<IShellItemArray>) -> Result<PWSTR> {
        if self.kind == CmdKind::Separator {
            return Ok(PWSTR::null());
        }
        let lbl = labels_for_lang(resolve_lang());
        let paths = extract_paths(psiitemarray);
        let single_stem = if paths.len() == 1 {
            Some(truncate_label(&stem_for_pack(&paths[0]), 28))
        } else {
            None
        };
        let pack_stem = stem_for_multi_pack(&paths);
        let title = match self.kind {
            CmdKind::Open => lbl.open.to_string(),
            CmdKind::ExtractSmart => lbl.extract_smart.to_string(),
            CmdKind::ExtractHere => lbl.extract_here.to_string(),
            CmdKind::ExtractToFolder => {
                if let Some(stem) = single_stem {
                    format!("{} \"{}\\\"", lbl.extract_to_prefix, stem)
                } else {
                    lbl.extract_to_folder.to_string()
                }
            }
            CmdKind::ExtractEach => lbl.extract_each.to_string(),
            CmdKind::ExtractPrompt => lbl.extract_prompt.to_string(),
            CmdKind::Test => lbl.test.to_string(),
            CmdKind::PackDialog => lbl.pack_dialog.to_string(),
            CmdKind::PackZip => {
                if let Some(stem) = pack_stem {
                    format!("{} \"{}.zip\"", lbl.pack_to_prefix, stem)
                } else {
                    lbl.pack_zip.to_string()
                }
            }
            CmdKind::PackRar => {
                if let Some(stem) = pack_stem {
                    format!("{} \"{}.rar\"", lbl.pack_to_prefix, stem)
                } else {
                    lbl.pack_rar.to_string()
                }
            }
            CmdKind::Pack7z => {
                if let Some(stem) = pack_stem {
                    format!("{} \"{}.7z\"", lbl.pack_to_prefix, stem)
                } else {
                    lbl.pack_7z.to_string()
                }
            }
            CmdKind::PackZst => {
                if let Some(stem) = pack_stem {
                    format!("{} \"{}.tar.zst\"", lbl.pack_to_prefix, stem)
                } else {
                    lbl.pack_zst.to_string()
                }
            }
            CmdKind::Separator => String::new(),
        };
        alloc_co_wstr(&title)
    }

    fn GetIcon(&self, _psiitemarray: Ref<IShellItemArray>) -> Result<PWSTR> {
        if self.kind == CmdKind::Separator {
            return Err(E_NOTIMPL.into());
        }
        icon_location_string()
    }

    fn GetToolTip(&self, _psiitemarray: Ref<IShellItemArray>) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }

    fn GetCanonicalName(&self) -> Result<GUID> {
        Ok(self.kind.canonical_guid())
    }

    fn GetState(&self, psiitemarray: Ref<IShellItemArray>, _foktobeslow: BOOL) -> Result<u32> {
        if psiitemarray.is_none() {
            return Ok(ECS_ENABLED.0 as u32);
        }
        let paths = extract_paths(psiitemarray);
        if paths.is_empty() {
            return Ok(ECS_HIDDEN.0 as u32);
        }
        let archive_count = paths.iter().filter(|p| is_archive_path(p)).count();
        match self.kind {
            CmdKind::ExtractToFolder => {
                Ok(if archive_count == 1 { ECS_ENABLED.0 as u32 } else { ECS_HIDDEN.0 as u32 })
            }
            CmdKind::ExtractEach => {
                Ok(if archive_count >= 1 { ECS_ENABLED.0 as u32 } else { ECS_HIDDEN.0 as u32 })
            }
            _ if self.kind.archive_only() => {
                Ok(if archive_count >= 1 { ECS_ENABLED.0 as u32 } else { ECS_HIDDEN.0 as u32 })
            }
            _ => Ok(ECS_ENABLED.0 as u32),
        }
    }

    fn Invoke(&self, psiitemarray: Ref<IShellItemArray>, _pbc: Ref<IBindCtx>) -> Result<()> {
        let paths = extract_paths(psiitemarray);
        let flag = match self.kind {
            CmdKind::Open => None,
            CmdKind::ExtractSmart => Some("--extract-smart"),
            CmdKind::ExtractHere => Some("--extract-here"),
            CmdKind::ExtractToFolder => Some("--extract-to-folder"),
            CmdKind::ExtractEach => Some("--extract-each"),
            CmdKind::ExtractPrompt => Some("--extract-prompt"),
            CmdKind::Test => Some("--test"),
            CmdKind::PackDialog => Some("--pack-dialog"),
            CmdKind::PackZip => Some("--pack-zip"),
            CmdKind::PackRar => Some("--pack-rar"),
            CmdKind::Pack7z => Some("--pack-7z"),
            CmdKind::PackZst => Some("--pack-zst"),
            CmdKind::Separator => return Ok(()),
        };
        launch_storm(flag, &paths)
    }

    fn GetFlags(&self) -> Result<u32> {
        if self.kind == CmdKind::Separator {
            Ok(ECF_ISSEPARATOR.0 as u32)
        } else {
            Ok(ECF_DEFAULT.0 as u32)
        }
    }

    fn EnumSubCommands(&self) -> Result<IEnumExplorerCommand> {
        Err(E_NOINTERFACE.into())
    }
}

#[implement(IEnumExplorerCommand)]
struct StormEnumCommands {
    items: Vec<IExplorerCommand>,
    cursor: AtomicU32,
}

impl StormEnumCommands {
    fn new(start: u32) -> Self {
        LIVE_OBJECTS.fetch_add(1, Ordering::Relaxed);
        let items = ALL_CMD_KINDS
            .into_iter()
            .map(|k| StormChildCommand::new(k).into())
            .collect();
        Self { items, cursor: AtomicU32::new(start) }
    }
}

impl Drop for StormEnumCommands {
    fn drop(&mut self) {
        LIVE_OBJECTS.fetch_sub(1, Ordering::Relaxed);
    }
}

impl IEnumExplorerCommand_Impl for StormEnumCommands_Impl {
    fn Next(
        &self,
        celt: u32,
        puicommand: *mut Option<IExplorerCommand>,
        pceltfetched: *mut u32,
    ) -> HRESULT {
        if puicommand.is_null() {
            return E_POINTER;
        }
        let mut fetched = 0u32;
        let mut idx = self.cursor.load(Ordering::Relaxed) as usize;
        while fetched < celt && idx < self.items.len() {
            unsafe {
                puicommand.add(fetched as usize).write(Some(self.items[idx].clone()));
            }
            fetched += 1;
            idx += 1;
        }
        self.cursor.store(idx as u32, Ordering::Relaxed);
        if !pceltfetched.is_null() {
            unsafe { *pceltfetched = fetched };
        }
        if fetched == celt { S_OK } else { S_FALSE }
    }

    fn Skip(&self, celt: u32) -> Result<()> {
        let cur = self.cursor.load(Ordering::Relaxed) as usize;
        let next = cur.saturating_add(celt as usize).min(self.items.len());
        self.cursor.store(next as u32, Ordering::Relaxed);
        if cur + (celt as usize) <= self.items.len() {
            Ok(())
        } else {
            Err(S_FALSE.into())
        }
    }

    fn Reset(&self) -> Result<()> {
        self.cursor.store(0, Ordering::Relaxed);
        Ok(())
    }

    fn Clone(&self) -> Result<IEnumExplorerCommand> {
        let pos = self.cursor.load(Ordering::Relaxed);
        Ok(StormEnumCommands::new(pos).into())
    }
}

#[implement(IExplorerCommand, IObjectWithSite)]
struct StormRootCommand {
    site: Mutex<Option<IUnknown>>,
}

impl StormRootCommand {
    fn new() -> Self {
        LIVE_OBJECTS.fetch_add(1, Ordering::Relaxed);
        Self {
            site: Mutex::new(None),
        }
    }
}

impl Drop for StormRootCommand {
    fn drop(&mut self) {
        LIVE_OBJECTS.fetch_sub(1, Ordering::Relaxed);
    }
}

impl IObjectWithSite_Impl for StormRootCommand_Impl {
    fn SetSite(&self, punksite: Ref<IUnknown>) -> Result<()> {
        if let Ok(mut g) = self.site.lock() {
            *g = punksite.cloned();
        }
        Ok(())
    }

    fn GetSite(&self, riid: *const GUID, ppvsite: *mut *mut c_void) -> Result<()> {
        if ppvsite.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *ppvsite = core::ptr::null_mut() };
        let site = self.site.lock().ok().and_then(|g| g.clone());
        match site {
            Some(unk) => unsafe { unk.query(riid, ppvsite).ok() },
            None => Err(E_NOINTERFACE.into()),
        }
    }
}

impl IExplorerCommand_Impl for StormRootCommand_Impl {
    fn GetTitle(&self, psiitemarray: Ref<IShellItemArray>) -> Result<PWSTR> {
        if extract_paths(psiitemarray).is_empty() {
            return alloc_co_wstr("");
        }
        alloc_co_wstr("STORM ARCHIVATOR")
    }

    fn GetIcon(&self, _psiitemarray: Ref<IShellItemArray>) -> Result<PWSTR> {
        icon_location_string()
    }

    fn GetToolTip(&self, _psiitemarray: Ref<IShellItemArray>) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }

    fn GetCanonicalName(&self) -> Result<GUID> {
        Ok(CLSID_STORM_ROOT)
    }

    fn GetState(&self, psiitemarray: Ref<IShellItemArray>, _foktobeslow: BOOL) -> Result<u32> {
        if extract_paths(psiitemarray).is_empty() {
            return Ok(ECS_HIDDEN.0 as u32);
        }
        Ok(ECS_ENABLED.0 as u32)
    }

    fn Invoke(&self, psiitemarray: Ref<IShellItemArray>, _pbc: Ref<IBindCtx>) -> Result<()> {
        let paths = extract_paths(psiitemarray);
        launch_storm(None, &paths)
    }

    fn GetFlags(&self) -> Result<u32> {
        Ok(ECF_HASSUBCOMMANDS.0 as u32)
    }

    fn EnumSubCommands(&self) -> Result<IEnumExplorerCommand> {
        Ok(StormEnumCommands::new(0).into())
    }
}

#[implement(IClassFactory)]
struct StormClassFactory;

impl StormClassFactory {
    fn new() -> Self {
        LIVE_OBJECTS.fetch_add(1, Ordering::Relaxed);
        Self
    }
}

impl Drop for StormClassFactory {
    fn drop(&mut self) {
        LIVE_OBJECTS.fetch_sub(1, Ordering::Relaxed);
    }
}

impl IClassFactory_Impl for StormClassFactory_Impl {
    fn CreateInstance(
        &self,
        punkouter: Ref<windows_core::IUnknown>,
        riid: *const GUID,
        ppvobject: *mut *mut c_void,
    ) -> Result<()> {
        if ppvobject.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *ppvobject = core::ptr::null_mut() };
        if punkouter.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let cmd: IExplorerCommand = StormRootCommand::new().into();
        unsafe { cmd.query(riid, ppvobject).ok() }
    }

    fn LockServer(&self, flock: BOOL) -> Result<()> {
        if flock.as_bool() {
            LIVE_OBJECTS.fetch_add(1, Ordering::Relaxed);
        } else {
            LIVE_OBJECTS.fetch_sub(1, Ordering::Relaxed);
        }
        Ok(())
    }
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(
    hinst: HMODULE,
    reason: u32,
    _reserved: *mut c_void,
) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        DLL_HMODULE.store(hinst.0 as isize, Ordering::Relaxed);
        let _ = DisableThreadLibraryCalls(hinst);
    }
    BOOL(1)
}

#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || rclsid.is_null() || riid.is_null() {
        return E_POINTER;
    }
    *ppv = core::ptr::null_mut();
    if *rclsid != CLSID_STORM_ROOT {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let factory: IClassFactory = StormClassFactory::new().into();
    factory.query(riid, ppv)
}

#[no_mangle]
pub unsafe extern "system" fn DllCanUnloadNow() -> HRESULT {
    if LIVE_OBJECTS.load(Ordering::Relaxed) <= 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const ALL_LANGS: [&str; 16] = [
        "ru", "en", "de", "es", "fr", "it", "pt-BR", "vi",
        "be", "uk", "ur", "ar", "hi", "bn", "ja", "zh",
    ];

    #[test]
    fn test_quote_win_arg() {
        assert_eq!(quote_win_arg("simple.zip"), "simple.zip");
        assert_eq!(quote_win_arg("C:\\My Files\\a.zip"), "\"C:\\My Files\\a.zip\"");
        assert_eq!(quote_win_arg("C:\\Dir With Space\\"), "\"C:\\Dir With Space\\\\\"");
        assert_eq!(quote_win_arg("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(quote_win_arg("C:\\a\\\"b"), "\"C:\\a\\\\\\\"b\"");
    }

    #[test]
    fn test_is_archive_path_and_volumes() {
        for ok in [
            "a.zip",
            "B.7Z",
            "C:\\dir\\pack.rar",
            "backup.part1.rar",
            "backup.part12.rar",
            "backup.PART003.RAR",
            "vol.r00",
            "vol.r25",
            "vol.z01",
            "vol.z14",
            "split.001",
            "split.099",
            "split.999",
            "split.7z.002",
            "split.zip.010",
            "src.tgz",
            "src.tbz2",
            "src.txz",
            "src.tzst",
            "src.tar.lz4",
        ] {
            assert!(is_archive_path(ok), "expected archive: {ok}");
        }
        for no in ["notes.txt", "app.exe", "photo.png", "split.000", "file.part.txt", "readme"] {
            assert!(!is_archive_path(no), "expected non-archive: {no}");
        }
    }

    #[test]
    fn test_strip_archive_stem() {
        assert_eq!(strip_archive_stem("backup.part1.rar"), "backup");
        assert_eq!(strip_archive_stem("backup.part12.rar"), "backup");
        assert_eq!(strip_archive_stem("vol.r05"), "vol");
        assert_eq!(strip_archive_stem("vol.z01"), "vol");
        assert_eq!(strip_archive_stem("split.001"), "split");
        assert_eq!(strip_archive_stem("split.999"), "split");
        assert_eq!(strip_archive_stem("split.7z.002"), "split");
        assert_eq!(strip_archive_stem("split.zip.015"), "split");
        assert_eq!(strip_archive_stem("split.tar.003"), "split");
        assert_eq!(strip_archive_stem("src.tgz"), "src");
        assert_eq!(strip_archive_stem("src.tbz2"), "src");
        assert_eq!(strip_archive_stem("src.txz"), "src");
        assert_eq!(strip_archive_stem("src.tzst"), "src");
        assert_eq!(strip_archive_stem("src.tar.lz4"), "src");
        assert_eq!(strip_archive_stem(".part1.rar"), "archive");
    }

    #[test]
    fn test_resolve_lang_and_all_16_labels() {
        let resolved = resolve_lang();
        assert!(ALL_LANGS.contains(&resolved), "unexpected resolved lang: {resolved}");
        assert_eq!(normalize_lang("pt_PT"), Some("pt-BR"));
        assert_eq!(normalize_lang("zh-CN"), Some("zh"));
        assert_eq!(normalize_lang("auto"), None);
        assert_eq!(map_langid(0x0419), "ru");
        assert_eq!(map_langid(0x0407), "de");

        for lang in ALL_LANGS {
            let l = labels_for_lang(lang);
            let fields = [
                l.open,
                l.extract_smart,
                l.extract_here,
                l.extract_to_folder,
                l.extract_each,
                l.extract_prompt,
                l.test,
                l.pack_dialog,
                l.pack_zip,
                l.pack_rar,
                l.pack_7z,
                l.pack_zst,
                l.pack_to_prefix,
                l.extract_to_prefix,
            ];
            for val in fields {
                assert!(!val.trim().is_empty(), "empty label in {lang}");
                assert!(!val.contains('\u{2013}') && !val.contains('\u{2014}'), "em/en dash in {lang}: {val}");
            }
        }

        let de = labels_for_lang("de");
        assert!(de.open.contains("öffnen"));
        assert!(de.pack_dialog.contains("hinzufügen"));

        let es = labels_for_lang("es");
        assert!(es.extract_here.contains("aquí"));
        assert!(es.extract_smart.contains("Extracción"));
        assert!(es.pack_dialog.contains("Añadir"));

        let fr = labels_for_lang("fr");
        assert!(fr.pack_dialog.contains("à l'archive"));

        let vi = labels_for_lang("vi");
        assert!(vi.open.contains("Mở"));
        assert!(vi.extract_each.contains("Giải nén mỗi"));
        assert!(vi.pack_dialog.contains("Thêm"));

        let ur = labels_for_lang("ur");
        assert_eq!(ur.extract_prompt, "فائلیں نکالیں...");
    }

    #[test]
    fn test_cmd_kind_canonical_guids_unique() {
        assert_eq!(ALL_CMD_KINDS.len(), 13);
        let mut seen = HashSet::new();
        for k in ALL_CMD_KINDS {
            let g = k.canonical_guid();
            assert_ne!(g, CLSID_STORM_ROOT);
            assert!(seen.insert(g.to_u128()), "duplicate guid for {:?}", k);
        }
        assert_eq!(seen.len(), 13);
        assert!(CmdKind::ExtractEach.archive_only());
        assert!(!CmdKind::PackZip.archive_only());
    }

    #[test]
    fn test_paths_file_spill_threshold() {
        let short_8: Vec<String> = (0..8).map(|i| format!("C:\\tmp\\f{i}.zip")).collect();
        assert!(!should_spill_paths_file(64, &short_8));

        let short_9: Vec<String> = (0..9).map(|i| format!("C:\\tmp\\f{i}.zip")).collect();
        assert!(should_spill_paths_file(64, &short_9));

        let long_1 = vec!["C:\\".to_string() + &"a".repeat(3950) + ".zip"];
        assert!(should_spill_paths_file(64, &long_1));
    }

    #[test]
    fn test_resolve_lang_from_roots_precedence_and_portable_flag() {
        let tmp = std::env::temp_dir().join(format!("storm_shell_ext_lang_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let portable_dir = tmp.join("portable_app");
        let local_dir = tmp.join("local");
        let roaming_dir = tmp.join("roaming");
        fs::create_dir_all(portable_dir.join("data")).unwrap();
        fs::create_dir_all(local_dir.join("STORM ARCHIVATOR")).unwrap();
        fs::create_dir_all(roaming_dir.join("STORM ARCHIVATOR")).unwrap();

        // 1. portable.flag -> sibling settings.json takes precedence
        fs::write(portable_dir.join("portable.flag"), b"portable=true\n").unwrap();
        fs::write(portable_dir.join("settings.json"), br#"{"language":"de"}"#).unwrap();
        fs::write(local_dir.join("STORM ARCHIVATOR").join("settings.json"), br#"{"language":"fr"}"#).unwrap();
        fs::write(roaming_dir.join("STORM ARCHIVATOR").join("settings.json"), br#"{"language":"es"}"#).unwrap();
        assert_eq!(
            resolve_lang_from_roots(Some(&portable_dir), Some(&local_dir), Some(&roaming_dir)),
            Some("de")
        );

        // 2. portable data/settings.json wins over sibling settings.json
        fs::write(portable_dir.join("data").join("settings.json"), br#"{"language":"ja"}"#).unwrap();
        assert_eq!(
            resolve_lang_from_roots(Some(&portable_dir), Some(&local_dir), Some(&roaming_dir)),
            Some("ja")
        );

        // 3. Non-portable: LOCALAPPDATA takes precedence over APPDATA
        let non_portable_dir = tmp.join("std_app");
        fs::create_dir_all(&non_portable_dir).unwrap();
        assert_eq!(
            resolve_lang_from_roots(Some(&non_portable_dir), Some(&local_dir), Some(&roaming_dir)),
            Some("fr")
        );

        // 4. Non-portable: LOCALAPPDATA with "auto" does not read stale APPDATA
        fs::write(local_dir.join("STORM ARCHIVATOR").join("settings.json"), br#"{"language":"auto"}"#).unwrap();
        assert_eq!(
            resolve_lang_from_roots(Some(&non_portable_dir), Some(&local_dir), Some(&roaming_dir)),
            None
        );

        // 5. Non-portable: APPDATA fallback only when LOCALAPPDATA settings.json does not exist
        fs::remove_file(local_dir.join("STORM ARCHIVATOR").join("settings.json")).unwrap();
        assert_eq!(
            resolve_lang_from_roots(Some(&non_portable_dir), Some(&local_dir), Some(&roaming_dir)),
            Some("es")
        );

        let _ = fs::remove_dir_all(&tmp);
    }
}
