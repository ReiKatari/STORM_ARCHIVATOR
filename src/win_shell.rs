use anyhow::Result;

#[cfg(target_os = "windows")]
use std::ffi::OsStr;
#[cfg(target_os = "windows")]
use std::os::windows::ffi::OsStrExt;
#[cfg(target_os = "windows")]
use std::ptr;

#[cfg(target_os = "windows")]
fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(target_os = "windows")]
fn reg_set_sz(subkey: &str, name: Option<&str>, value: &str) -> Result<()> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
        REG_OPTION_NON_VOLATILE, REG_SZ,
    };
    let sk = to_wide(subkey);
    let mut hkey: HKEY = ptr::null_mut();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            sk.as_ptr(),
            0,
            ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            ptr::null(),
            &mut hkey,
            ptr::null_mut(),
        )
    };
    if status != 0 {
        anyhow::bail!("RegCreateKeyExW failed for {subkey}: {status}");
    }
    let val_name = name.map(to_wide);
    let val_data = to_wide(value);
    let st2 = unsafe {
        RegSetValueExW(
            hkey,
            val_name.as_ref().map(|v| v.as_ptr()).unwrap_or(ptr::null()),
            0,
            REG_SZ,
            val_data.as_ptr() as *const u8,
            (val_data.len() * 2) as u32,
        )
    };
    unsafe { RegCloseKey(hkey) };
    if st2 != 0 {
        anyhow::bail!("RegSetValueExW failed for {subkey}: {st2}");
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn reg_set_dword(subkey: &str, name: &str, value: u32) -> Result<()> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
        REG_DWORD, REG_OPTION_NON_VOLATILE,
    };
    let sk = to_wide(subkey);
    let mut hkey: HKEY = ptr::null_mut();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            sk.as_ptr(),
            0,
            ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            ptr::null(),
            &mut hkey,
            ptr::null_mut(),
        )
    };
    if status != 0 {
        anyhow::bail!("RegCreateKeyExW failed for {subkey}: {status}");
    }
    let val_name = to_wide(name);
    let bytes = value.to_le_bytes();
    let st2 = unsafe {
        RegSetValueExW(
            hkey,
            val_name.as_ptr(),
            0,
            REG_DWORD,
            bytes.as_ptr(),
            bytes.len() as u32,
        )
    };
    unsafe { RegCloseKey(hkey) };
    if st2 != 0 {
        anyhow::bail!("RegSetValueExW(REG_DWORD) failed for {subkey}: {st2}");
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn windows_build_number() -> u32 {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE,
        REG_SZ,
    };
    let subkey = to_wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let mut hkey: HKEY = ptr::null_mut();
    if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, subkey.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey) } != 0 {
        return 0;
    }
    let mut build = 0u32;
    for val in ["CurrentBuildNumber", "CurrentBuild"] {
        let vn = to_wide(val);
        let mut val_type: u32 = 0;
        let mut buf = vec![0u16; 64];
        let mut buf_bytes = (buf.len() * 2) as u32;
        let st = unsafe {
            RegQueryValueExW(
                hkey,
                vn.as_ptr(),
                ptr::null_mut(),
                &mut val_type,
                buf.as_mut_ptr() as *mut u8,
                &mut buf_bytes,
            )
        };
        if st == 0 && val_type == REG_SZ {
            let len = (buf_bytes as usize) / 2;
            let s = String::from_utf16_lossy(&buf[..len]);
            if let Ok(parsed) = s.trim_end_matches('\0').trim().parse::<u32>() {
                build = parsed;
                break;
            }
        }
    }
    unsafe { RegCloseKey(hkey) };
    build
}

#[cfg(target_os = "windows")]
fn reg_delete_tree(subkey: &str) {
    use windows_sys::Win32::System::Registry::{RegDeleteTreeW, HKEY_CURRENT_USER};
    let sk = to_wide(subkey);
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, sk.as_ptr());
    }
}

#[cfg(target_os = "windows")]
pub fn notify_shell_changed() {
    use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };
    let param = to_wide("ShellState");
    let mut res: usize = 0;
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, ptr::null(), ptr::null());
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            param.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            1000,
            &mut res,
        );
    }
}

#[cfg(not(target_os = "windows"))]
pub fn notify_shell_changed() {}

struct CtxLabels {
    open: &'static str,
    extract_here: &'static str,
    extract_smart: &'static str,
    extract_to_folder: &'static str,
    extract_each: &'static str,
    extract_prompt: &'static str,
    test: &'static str,
    pack_dialog: &'static str,
    pack_zip: &'static str,
    pack_rar: &'static str,
    pack_7z: &'static str,
    pack_zst: &'static str,
    progid_archive_name: &'static str,
    app_description: &'static str,
}

fn ctx_labels(lang: &str) -> CtxLabels {
    match lang {
        "ru" => CtxLabels {
            open: "Открыть в STORM ARCHIVATOR",
            extract_here: "Распаковать здесь",
            extract_smart: "Умная распаковка",
            extract_to_folder: "Распаковать в папку",
            extract_each: "Распаковать каждый архив в свою папку",
            extract_prompt: "Распаковать файлы...",
            test: "Проверить архив",
            pack_dialog: "Добавить в архив...",
            pack_zip: "Упаковать в .zip (Turbo)",
            pack_rar: "Упаковать в .rar",
            pack_7z: "Упаковать в .7z",
            pack_zst: "Упаковать в .tar.zst",
            progid_archive_name: "Архив STORM ARCHIVATOR",
            app_description: "Сверхбыстрый многопоточный архиватор",
        },
        "uk" => CtxLabels {
            open: "Відкрити в STORM ARCHIVATOR",
            extract_here: "Розпакувати тут",
            extract_smart: "Розумне розпакування",
            extract_to_folder: "Розпакувати в папку",
            extract_each: "Розпакувати кожен архів у власну папку",
            extract_prompt: "Розпакувати файли...",
            test: "Перевірити архів",
            pack_dialog: "Додати в архів...",
            pack_zip: "Упакувати в .zip (Turbo)",
            pack_rar: "Упакувати в .rar",
            pack_7z: "Упакувати в .7z",
            pack_zst: "Упакувати в .tar.zst",
            progid_archive_name: "Архів STORM ARCHIVATOR",
            app_description: "Надшвидкий багатопотоковий архіватор",
        },
        "be" => CtxLabels {
            open: "Адкрыць у STORM ARCHIVATOR",
            extract_here: "Распакаваць тут",
            extract_smart: "Разумная распакоўка",
            extract_to_folder: "Распакаваць у папку",
            extract_each: "Распакаваць кожны архіў у асобную папку",
            extract_prompt: "Распакаваць файлы...",
            test: "Праверыць архіў",
            pack_dialog: "Дадаць у архіў...",
            pack_zip: "Упакаваць у .zip (Turbo)",
            pack_rar: "Упакаваць у .rar",
            pack_7z: "Упакаваць у .7z",
            pack_zst: "Упакаваць у .tar.zst",
            progid_archive_name: "Архіў STORM ARCHIVATOR",
            app_description: "Звышхуткі шматпаточны архіватар",
        },
        "de" => CtxLabels {
            open: "In STORM ARCHIVATOR öffnen",
            extract_here: "Hier entpacken",
            extract_smart: "Smart entpacken",
            extract_to_folder: "In Ordner entpacken",
            extract_each: "Jedes Archiv in eigenen Ordner entpacken",
            extract_prompt: "Entpacken nach...",
            test: "Archiv testen",
            pack_dialog: "Zu Archiv hinzufügen...",
            pack_zip: "In .zip packen (Turbo)",
            pack_rar: "In .rar packen",
            pack_7z: "In .7z packen",
            pack_zst: "In .tar.zst packen",
            progid_archive_name: "STORM ARCHIVATOR-Archiv",
            app_description: "Ultraschneller Multithread-Archivierer",
        },
        "fr" => CtxLabels {
            open: "Ouvrir dans STORM ARCHIVATOR",
            extract_here: "Extraire ici",
            extract_smart: "Extraction intelligente",
            extract_to_folder: "Extraire dans un dossier",
            extract_each: "Extraire chaque archive dans son propre dossier",
            extract_prompt: "Extraire vers...",
            test: "Tester l'archive",
            pack_dialog: "Ajouter à l'archive...",
            pack_zip: "Compresser en .zip (Turbo)",
            pack_rar: "Compresser en .rar",
            pack_7z: "Compresser en .7z",
            pack_zst: "Compresser en .tar.zst",
            progid_archive_name: "Archive STORM ARCHIVATOR",
            app_description: "Archiveur multithread ultrarapide",
        },
        "es" => CtxLabels {
            open: "Abrir en STORM ARCHIVATOR",
            extract_here: "Extraer aquí",
            extract_smart: "Extracción inteligente",
            extract_to_folder: "Extraer en carpeta",
            extract_each: "Extraer cada archivo en su propia carpeta",
            extract_prompt: "Extraer ficheros...",
            test: "Comprobar archivo",
            pack_dialog: "Añadir al archivo...",
            pack_zip: "Comprimir en .zip (Turbo)",
            pack_rar: "Comprimir en .rar",
            pack_7z: "Comprimir en .7z",
            pack_zst: "Comprimir en .tar.zst",
            progid_archive_name: "Archivo de STORM ARCHIVATOR",
            app_description: "Archivador multihilo ultrarrápido",
        },
        "it" => CtxLabels {
            open: "Apri in STORM ARCHIVATOR",
            extract_here: "Estrai qui",
            extract_smart: "Estrazione intelligente",
            extract_to_folder: "Estrai in cartella",
            extract_each: "Estrai ogni archivio nella propria cartella",
            extract_prompt: "Estrai in...",
            test: "Verifica archivio",
            pack_dialog: "Aggiungi all'archivio...",
            pack_zip: "Comprimi in .zip (Turbo)",
            pack_rar: "Comprimi in .rar",
            pack_7z: "Comprimi in .7z",
            pack_zst: "Comprimi in .tar.zst",
            progid_archive_name: "Archivio STORM ARCHIVATOR",
            app_description: "Archiviatore multithread ultraveloce",
        },
        "pt-BR" => CtxLabels {
            open: "Abrir no STORM ARCHIVATOR",
            extract_here: "Extrair aqui",
            extract_smart: "Extração inteligente",
            extract_to_folder: "Extrair para pasta",
            extract_each: "Extrair cada arquivo em sua própria pasta",
            extract_prompt: "Extrair arquivos...",
            test: "Testar arquivo",
            pack_dialog: "Adicionar ao arquivo...",
            pack_zip: "Compactar em .zip (Turbo)",
            pack_rar: "Compactar em .rar",
            pack_7z: "Compactar em .7z",
            pack_zst: "Compactar em .tar.zst",
            progid_archive_name: "Arquivo STORM ARCHIVATOR",
            app_description: "Arquivador multithread ultrarrápido",
        },
        "vi" => CtxLabels {
            open: "Mở bằng STORM ARCHIVATOR",
            extract_here: "Giải nén tại đây",
            extract_smart: "Giải nén thông minh",
            extract_to_folder: "Giải nén vào thư mục",
            extract_each: "Giải nén mỗi tệp nén vào thư mục riêng",
            extract_prompt: "Giải nén tới...",
            test: "Kiểm tra tệp nén",
            pack_dialog: "Thêm vào tệp nén...",
            pack_zip: "Nén thành .zip (Turbo)",
            pack_rar: "Nén thành .rar",
            pack_7z: "Nén thành .7z",
            pack_zst: "Nén thành .tar.zst",
            progid_archive_name: "Tệp nén STORM ARCHIVATOR",
            app_description: "Trình nén đa luồng siêu tốc",
        },
        "ar" => CtxLabels {
            open: "فتح في STORM ARCHIVATOR",
            extract_here: "استخراج هنا",
            extract_smart: "استخراج ذكي",
            extract_to_folder: "استخراج إلى مجلد",
            extract_each: "استخراج كل أرشيف إلى مجلده الخاص",
            extract_prompt: "استخراج الملفات...",
            test: "فحص الأرشيف",
            pack_dialog: "إضافة إلى أرشيف...",
            pack_zip: "ضغط إلى .zip (Turbo)",
            pack_rar: "ضغط إلى .rar",
            pack_7z: "ضغط إلى .7z",
            pack_zst: "ضغط إلى .tar.zst",
            progid_archive_name: "أرشيف STORM ARCHIVATOR",
            app_description: "مؤرشف متعدد الخيوط فائق السرعة",
        },
        "ur" => CtxLabels {
            open: "STORM ARCHIVATOR میں کھولیں",
            extract_here: "یہاں نکالیں",
            extract_smart: "اسمارٹ ایکسٹریکٹ",
            extract_to_folder: "فولڈر میں نکالیں",
            extract_each: "ہر آرکائیو کو الگ فولڈر میں نکالیں",
            extract_prompt: "فائلیں نکالیں...",
            test: "آرکائیو جانچیں",
            pack_dialog: "آرکائیو میں شامل کریں...",
            pack_zip: ".zip میں پیک کریں (Turbo)",
            pack_rar: ".rar میں پیک کریں",
            pack_7z: ".7z میں پیک کریں",
            pack_zst: ".tar.zst میں پیک کریں",
            progid_archive_name: "STORM ARCHIVATOR آرکائیو",
            app_description: "انتہائی تیز ملٹی تھریڈڈ آرکائیور",
        },
        "hi" => CtxLabels {
            open: "STORM ARCHIVATOR में खोलें",
            extract_here: "यहाँ निकालें",
            extract_smart: "स्मार्ट एक्सट्रैक्ट",
            extract_to_folder: "फ़ोल्डर में निकालें",
            extract_each: "प्रत्येक आर्काइव को अलग फ़ोल्डर में निकालें",
            extract_prompt: "फ़ाइलें निकालें...",
            test: "आर्काइव जांचें",
            pack_dialog: "आर्काइव में जोड़ें...",
            pack_zip: ".zip में पैक करें (Turbo)",
            pack_rar: ".rar में पैक करें",
            pack_7z: ".7z में पैक करें",
            pack_zst: ".tar.zst में पैक करें",
            progid_archive_name: "STORM ARCHIVATOR आर्काइव",
            app_description: "अति-तेज़ मल्टी-थ्रेडेड आर्काइवर",
        },
        "bn" => CtxLabels {
            open: "STORM ARCHIVATOR-এ খুলুন",
            extract_here: "এখানে আনজিপ করুন",
            extract_smart: "স্মার্ট এক্সট্রাক্ট",
            extract_to_folder: "ফোল্ডারে আনজিপ করুন",
            extract_each: "প্রতিটি আর্কাইভ আলাদা ফোল্ডারে এক্সট্র্যাক্ট করুন",
            extract_prompt: "ফাইল আনজিপ...",
            test: "আর্কাইভ পরীক্ষা",
            pack_dialog: "আর্কাইভে যোগ করুন...",
            pack_zip: ".zip-এ প্যাক করুন (Turbo)",
            pack_rar: ".rar-এ প্যাক করুন",
            pack_7z: ".7z-এ প্যাক করুন",
            pack_zst: ".tar.zst-এ প্যাক করুন",
            progid_archive_name: "STORM ARCHIVATOR আর্কাইভ",
            app_description: "অতি-দ্রুত মাল্টি-থ্রেডেড আর্কাইভার",
        },
        "ja" => CtxLabels {
            open: "STORM ARCHIVATOR で開く",
            extract_here: "ここに展開",
            extract_smart: "スマート展開",
            extract_to_folder: "フォルダへ展開",
            extract_each: "各アーカイブを個別のフォルダに展開",
            extract_prompt: "場所を指定して展開...",
            test: "アーカイブをテスト",
            pack_dialog: "アーカイブに追加...",
            pack_zip: ".zip に圧縮 (Turbo)",
            pack_rar: ".rar に圧縮",
            pack_7z: ".7z に圧縮",
            pack_zst: ".tar.zst に圧縮",
            progid_archive_name: "STORM ARCHIVATOR アーカイブ",
            app_description: "超高速マルチスレッド アーカイバ",
        },
        "zh" => CtxLabels {
            open: "用 STORM ARCHIVATOR 打开",
            extract_here: "解压到当前文件夹",
            extract_smart: "智能解压",
            extract_to_folder: "解压到文件夹",
            extract_each: "将每个压缩包解压到单独文件夹",
            extract_prompt: "解压文件...",
            test: "测试压缩包",
            pack_dialog: "添加到压缩包...",
            pack_zip: "压缩为 .zip (Turbo)",
            pack_rar: "压缩为 .rar",
            pack_7z: "压缩为 .7z",
            pack_zst: "压缩为 .tar.zst",
            progid_archive_name: "STORM ARCHIVATOR 压缩包",
            app_description: "超高速多线程压缩工具",
        },
        _ => CtxLabels {
            open: "Open in STORM ARCHIVATOR",
            extract_here: "Extract here",
            extract_smart: "Smart Extract",
            extract_to_folder: "Extract to folder",
            extract_each: "Extract each archive to its own folder",
            extract_prompt: "Extract files...",
            test: "Test archive",
            pack_dialog: "Add to archive...",
            pack_zip: "Compress to .zip (Turbo)",
            pack_rar: "Compress to .rar",
            pack_7z: "Compress to .7z",
            pack_zst: "Compress to .tar.zst",
            progid_archive_name: "STORM ARCHIVATOR Archive",
            app_description: "Ultra-fast multi-threaded archiver",
        },
    }
}

#[cfg(target_os = "windows")]
fn run_hidden_powershell_capture(script: &str) -> (bool, String) {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    match Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", script])
        .creation_flags(0x0800_0000)
        .output()
    {
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            (out.status.success(), err)
        }
        Err(e) => (false, e.to_string()),
    }
}

#[cfg(target_os = "windows")]
const SHELL_EXT_CLSID_KEY: &str = r"Software\Classes\CLSID\{574F524D-4152-4348-8130-53544F524D31}";
#[cfg(target_os = "windows")]
const SHELL_EXT_CLSID_BRACED: &str = "{574F524D-4152-4348-8130-53544F524D31}";
#[cfg(target_os = "windows")]
const SHELL_EXT_VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), ".0");
#[cfg(target_os = "windows")]
const CLASSIC_MENU_ROOTS: [&str; 4] = [
    r"Software\Classes\*\shell\STORM_ARCHIVATOR",
    r"Software\Classes\Directory\shell\STORM_ARCHIVATOR",
    r"Software\Classes\Directory\Background\shell\STORM_ARCHIVATOR",
    r"Software\Classes\STORM.ARCHIVATOR.Archive\shell\STORM_ARCHIVATOR",
];

#[cfg(target_os = "windows")]
fn sync_win11_sparse_package(strict: bool) -> Result<bool> {
    if windows_build_number() < 22000 {
        return Ok(false);
    }
    let exe = std::env::current_exe()?;
    let Some(dir) = exe.parent() else {
        return Ok(false);
    };
    let msix = dir.join("storm_shell_ext.msix");
    if !msix.exists() {
        return Ok(false);
    }
    // Remove conflicting HKCU CLSID\InprocServer32 (Apartment) so Sparse MSIX SurrogateServer (STA) wins cleanly
    reg_delete_tree(SHELL_EXT_CLSID_KEY);
    let msix_esc = msix.to_string_lossy().replace('\'', "''");
    let dir_esc = dir.to_string_lossy().trim_end_matches('\\').replace('\'', "''");
    let err_act = if strict { "Stop" } else { "SilentlyContinue" };
    let script = format!(
        "[Windows.Management.Deployment.PackageManager, Windows.Management.Deployment, ContentType = WindowsRuntime] | Out-Null; \
         $pm = New-Object Windows.Management.Deployment.PackageManager; \
         $pkg = $pm.FindPackagesForUser('') | Where-Object {{ $_.Id.Name -eq 'STORM.Archivator.ShellExtension' }} | Select-Object -First 1; \
         $curVer = if ($pkg) {{ \"$($pkg.Id.Version.Major).$($pkg.Id.Version.Minor).$($pkg.Id.Version.Build).$($pkg.Id.Version.Revision)\" }} else {{ '' }}; \
         $curLoc = if ($pkg -and $pkg.EffectiveExternalLocation) {{ $pkg.EffectiveExternalLocation.Path.TrimEnd('\\') }} else {{ '' }}; \
         $statusOk = if ($pkg) {{ try {{ $pkg.Status.VerifyIsOK() }} catch {{ $false }} }} else {{ $false }}; \
         if ($pkg -and ($curLoc -ne '{dir_esc}' -or $curVer -ne '{SHELL_EXT_VERSION}' -or (-not $statusOk))) {{ \
           Get-CimInstance Win32_Process -Filter \"Name='dllhost.exe'\" -ErrorAction SilentlyContinue | \
             Where-Object {{ $_.CommandLine -like '*{SHELL_EXT_CLSID_BRACED}*' }} | \
             ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}; \
           Get-AppxPackage -Name 'STORM.Archivator.ShellExtension' -ErrorAction SilentlyContinue | Remove-AppxPackage -ErrorAction SilentlyContinue; \
           $pkg = $null; \
         }} \
         if (-not $pkg) {{ \
           Add-AppxPackage -Path '{msix_esc}' -ExternalLocation '{dir_esc}' -ForceUpdateFromAnyVersion -ErrorAction {err_act}; \
           $pkg = $pm.FindPackagesForUser('') | Where-Object {{ $_.Id.Name -eq 'STORM.Archivator.ShellExtension' }} | Select-Object -First 1; \
         }}; \
         if (-not $pkg) {{ exit 2 }}"
    );
    let (ok, stderr) = run_hidden_powershell_capture(&script);
    if !ok {
        if !stderr.is_empty() {
            crate::storage::append_log("WARN", &format!("Win11 sparse MSIX registration warning: {stderr}"));
        }
        if strict {
            return Err(anyhow::anyhow!("Sparse MSIX registration failed: {stderr}"));
        }
        return Ok(false);
    }
    Ok(true)
}

#[cfg(target_os = "windows")]
fn unregister_win11_sparse_package() {
    reg_delete_tree(SHELL_EXT_CLSID_KEY);
    let _ = run_hidden_powershell_capture(
        "Get-AppxPackage -Name 'STORM.Archivator.ShellExtension' -ErrorAction SilentlyContinue | Remove-AppxPackage -ErrorAction SilentlyContinue",
    );
}

#[cfg(target_os = "windows")]
fn system_file_assoc_menu_key(ext: &str) -> String {
    let clean = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    format!(r"Software\Classes\SystemFileAssociations\.{clean}\shell\STORM_ARCHIVATOR")
}

#[cfg(target_os = "windows")]
fn remove_system_file_assoc_menus() {
    for ext in crate::engine::entropy::ALL_ASSOCIATED_EXTENSIONS {
        reg_delete_tree(&system_file_assoc_menu_key(ext));
    }
}

#[cfg(target_os = "windows")]
fn remove_all_classic_menus() {
    for r in CLASSIC_MENU_ROOTS {
        reg_delete_tree(r);
    }
    remove_system_file_assoc_menus();
}

#[cfg(target_os = "windows")]
fn classic_shell_ext_dll_path() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let dll = exe.parent()?.join("storm_shell_ext.dll");
    if dll.exists() {
        Some(dll.to_string_lossy().to_string())
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
fn register_classic_com_menu_entry(base: &str, exe: &str) -> Result<()> {
    reg_delete_tree(base);
    reg_set_sz(base, Some("MUIVerb"), "STORM ARCHIVATOR")?;
    reg_set_sz(base, Some("Icon"), &format!("{exe},0"))?;
    reg_set_sz(base, Some("MultiSelectModel"), "Player")?;
    reg_set_sz(base, Some("ExplorerCommandHandler"), SHELL_EXT_CLSID_BRACED)?;
    Ok(())
}

/// Idempotently ensure the Windows 11 top-level modern context menu Sparse Package is registered.
pub fn ensure_win11_sparse_package(_lang: &str) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        if sync_win11_sparse_package(false)? {
            // Avoid duplicate STORM ARCHIVATOR submenus under Win11 "Show more options"
            reg_delete_tree(CLASSIC_MENU_ROOTS[0]);
            reg_delete_tree(CLASSIC_MENU_ROOTS[1]);
            reg_delete_tree(CLASSIC_MENU_ROOTS[3]);
            remove_system_file_assoc_menus();
            notify_shell_changed();
        }
        return Ok(());
    }
    #[cfg(not(target_os = "windows"))]
    Ok(())
}

/// Register cascading Windows Explorer context menu under HKCU + Windows 11 top-level Sparse MSIX.
pub fn set_context_menu(enabled: bool, lang: &str) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        if !enabled {
            remove_all_classic_menus();
            unregister_win11_sparse_package();
            notify_shell_changed();
            return Ok(());
        }

        let exe = std::env::current_exe()?.to_string_lossy().to_string();
        let lbl = ctx_labels(lang);

        let install_static_menu = |base: &str, arg_token: &str, include_archive_ops: bool| -> Result<()> {
            reg_delete_tree(base);
            reg_set_sz(base, Some("MUIVerb"), "STORM ARCHIVATOR")?;
            reg_set_sz(base, Some("Icon"), &format!("{exe},0"))?;
            reg_set_sz(base, Some("SubCommands"), "")?;
            reg_set_sz(base, Some("MultiSelectModel"), "Player")?;

            let mut idx = 0usize;
            let mut add = |label: &str, cmd_args: String, sep_before: bool, multi_model: &str, applies_to: Option<&str>| -> Result<()> {
                let k = format!(r"{base}\shell\{idx:02}_item");
                reg_set_sz(&k, Some("MUIVerb"), label)?;
                reg_set_sz(&k, Some("Icon"), &format!("{exe},0"))?;
                reg_set_sz(&k, Some("MultiSelectModel"), multi_model)?;
                if let Some(aqs) = applies_to {
                    reg_set_sz(&k, Some("AppliesTo"), aqs)?;
                }
                if sep_before {
                    reg_set_dword(&k, "CommandFlags", 0x08)?;
                }
                reg_set_sz(&format!(r"{k}\command"), None, &format!("\"{exe}\" {cmd_args}"))?;
                idx += 1;
                Ok(())
            };

            if include_archive_ops {
                const NON_DIR_AQS: &str = r#"System.ItemType:<>"Directory""#;
                add(lbl.open, format!("\"{arg_token}\""), false, "Player", Some(NON_DIR_AQS))?;
                add(lbl.extract_smart, format!("--extract-smart \"{arg_token}\""), false, "Player", Some(NON_DIR_AQS))?;
                add(lbl.extract_here, format!("--extract-here \"{arg_token}\""), false, "Player", Some(NON_DIR_AQS))?;
                // Single-vs-multi parity with Win11 COM: hide ExtractToFolder on multi-select, keep ExtractEach
                add(lbl.extract_to_folder, format!("--extract-to-folder \"{arg_token}\""), false, "Single", Some(NON_DIR_AQS))?;
                add(lbl.extract_each, format!("--extract-each \"{arg_token}\""), false, "Player", Some(NON_DIR_AQS))?;
                add(lbl.extract_prompt, format!("--extract-prompt \"{arg_token}\""), false, "Player", Some(NON_DIR_AQS))?;
                add(lbl.test, format!("--test \"{arg_token}\""), false, "Player", Some(NON_DIR_AQS))?;
            }
            add(lbl.pack_dialog, format!("--pack-dialog \"{arg_token}\""), include_archive_ops, "Player", None)?;
            add(lbl.pack_zip, format!("--pack-zip \"{arg_token}\""), false, "Player", None)?;
            add(lbl.pack_rar, format!("--pack-rar \"{arg_token}\""), false, "Player", None)?;
            add(lbl.pack_7z, format!("--pack-7z \"{arg_token}\""), false, "Player", None)?;
            add(lbl.pack_zst, format!("--pack-zst \"{arg_token}\""), false, "Player", None)?;
            Ok(())
        };

        let msix_active = sync_win11_sparse_package(false).unwrap_or(false);
        if msix_active {
            // Win11 Sparse MSIX provides top-level + "Show more options" IExplorerCommand; remove classic duplicates
            reg_delete_tree(CLASSIC_MENU_ROOTS[0]);
            reg_delete_tree(CLASSIC_MENU_ROOTS[1]);
            reg_delete_tree(CLASSIC_MENU_ROOTS[3]);
            remove_system_file_assoc_menus();
        } else if let Some(dll_path) = classic_shell_ext_dll_path() {
            // Win10 classic ExplorerCommandHandler using storm_shell_ext.dll (full dynamic labels & single/multi parity)
            reg_set_sz(SHELL_EXT_CLSID_KEY, None, "STORM ARCHIVATOR")?;
            let inproc = format!(r"{SHELL_EXT_CLSID_KEY}\InprocServer32");
            reg_set_sz(&inproc, None, &dll_path)?;
            reg_set_sz(&inproc, Some("ThreadingModel"), "Apartment")?;

            register_classic_com_menu_entry(CLASSIC_MENU_ROOTS[0], &exe)?;
            register_classic_com_menu_entry(CLASSIC_MENU_ROOTS[1], &exe)?;
            register_classic_com_menu_entry(CLASSIC_MENU_ROOTS[3], &exe)?;
            for ext in crate::engine::entropy::ALL_ASSOCIATED_EXTENSIONS {
                let key = system_file_assoc_menu_key(ext);
                register_classic_com_menu_entry(&key, &exe)?;
            }
        } else {
            // Static registry fallback when storm_shell_ext.dll is not present alongside the binary
            reg_delete_tree(SHELL_EXT_CLSID_KEY);
            install_static_menu(CLASSIC_MENU_ROOTS[0], "%1", false)?;
            install_static_menu(CLASSIC_MENU_ROOTS[1], "%1", false)?;
            install_static_menu(CLASSIC_MENU_ROOTS[3], "%1", true)?;
            for ext in crate::engine::entropy::ALL_ASSOCIATED_EXTENSIONS {
                let key = system_file_assoc_menu_key(ext);
                install_static_menu(&key, "%1", true)?;
            }
        }

        // Background menu only opens app
        reg_delete_tree(CLASSIC_MENU_ROOTS[2]);
        reg_set_sz(CLASSIC_MENU_ROOTS[2], Some("MUIVerb"), "STORM ARCHIVATOR")?;
        reg_set_sz(CLASSIC_MENU_ROOTS[2], Some("Icon"), &format!("{exe},0"))?;
        reg_set_sz(&format!(r"{}\command", CLASSIC_MENU_ROOTS[2]), None, &format!("\"{exe}\""))?;

        notify_shell_changed();
    }
    Ok(())
}

/// Associate selected archive extensions with `STORM.ARCHIVATOR.Archive` ProgID under HKCU.
pub fn apply_file_associations(extensions: &[String]) -> Result<usize> {
    #[cfg(target_os = "windows")]
    {
        let exe = std::env::current_exe()?.to_string_lossy().to_string();
        let lang = crate::storage::resolve_language(&crate::storage::load_settings().language);
        let lbl = ctx_labels(&lang);
        let prog_id = "STORM.ARCHIVATOR.Archive";
        let prog_root = format!(r"Software\Classes\{prog_id}");
        reg_set_sz(&prog_root, None, lbl.progid_archive_name)?;
        reg_set_sz(&format!(r"{prog_root}\DefaultIcon"), None, &format!("\"{exe}\",0"))?;
        reg_set_sz(
            &format!(r"{prog_root}\shell\open\command"),
            None,
            &format!("\"{exe}\" \"%1\""),
        )?;

        let app_caps = r"Software\STORM ARCHIVATOR\Capabilities";
        reg_set_sz(app_caps, Some("ApplicationName"), "STORM ARCHIVATOR")?;
        reg_set_sz(app_caps, Some("ApplicationDescription"), lbl.app_description)?;
        reg_set_sz(
            r"Software\RegisteredApplications",
            Some("STORM ARCHIVATOR"),
            app_caps,
        )?;

        let mut count = 0usize;
        for raw in extensions {
            let ext = raw.trim().trim_start_matches('.').to_ascii_lowercase();
            if ext.is_empty() { continue; }
            let dot_ext = format!(".{ext}");
            reg_set_sz(&format!(r"Software\Classes\{dot_ext}"), None, prog_id)?;
            reg_set_sz(&format!(r"Software\Classes\{dot_ext}\OpenWithProgids"), Some(prog_id), "")?;
            reg_set_sz(&format!(r"{app_caps}\FileAssociations"), Some(&dot_ext), prog_id)?;
            count += 1;
        }
        notify_shell_changed();
        return Ok(count);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = extensions;
        Ok(0)
    }
}

pub fn clear_file_associations(extensions: &[String]) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
            KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
        };
        let prog_id = "STORM.ARCHIVATOR.Archive";
        for raw in extensions {
            let ext = raw.trim().trim_start_matches('.').to_ascii_lowercase();
            if ext.is_empty() { continue; }
            let k = to_wide(&format!(r"Software\Classes\.{ext}\OpenWithProgids"));
            let vn = to_wide(prog_id);
            let mut hk: HKEY = ptr::null_mut();
            if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, k.as_ptr(), 0, KEY_SET_VALUE, &mut hk) } == 0 {
                unsafe {
                    let _ = RegDeleteValueW(hk, vn.as_ptr());
                    RegCloseKey(hk);
                }
            }
            let dk = to_wide(&format!(r"Software\Classes\.{ext}"));
            let mut dhk: HKEY = ptr::null_mut();
            if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, dk.as_ptr(), 0, KEY_QUERY_VALUE | KEY_SET_VALUE, &mut dhk) } == 0 {
                let mut val_type: u32 = 0;
                let mut buf = vec![0u16; 128];
                let mut buf_bytes = (buf.len() * 2) as u32;
                let q = unsafe {
                    RegQueryValueExW(dhk, ptr::null(), ptr::null_mut(), &mut val_type, buf.as_mut_ptr() as *mut u8, &mut buf_bytes)
                };
                if q == 0 && val_type == REG_SZ {
                    let len = (buf_bytes as usize / 2).saturating_sub(1);
                    let cur = String::from_utf16_lossy(&buf[..len]);
                    if cur.trim_end_matches('\0') == prog_id {
                        unsafe { let _ = RegDeleteValueW(dhk, ptr::null()); }
                    }
                }
                unsafe { RegCloseKey(dhk); }
            }
        }
        reg_delete_tree(r"Software\Classes\STORM.ARCHIVATOR.Archive");
        reg_delete_tree(r"Software\STORM ARCHIVATOR");
        reg_delete_tree(r"Software\Microsoft\Windows\CurrentVersion\App Paths\STORM ARCHIVATOR.exe");
        reg_delete_tree(r"Software\Microsoft\Windows\CurrentVersion\App Paths\storm_archivator.exe");
        let reg_apps = to_wide(r"Software\RegisteredApplications");
        let app_vn = to_wide("STORM ARCHIVATOR");
        let mut rahk: HKEY = ptr::null_mut();
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, reg_apps.as_ptr(), 0, KEY_SET_VALUE, &mut rahk) } == 0 {
            unsafe {
                let _ = RegDeleteValueW(rahk, app_vn.as_ptr());
                RegCloseKey(rahk);
            }
        }
        notify_shell_changed();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_LANGS: [&str; 16] = [
        "ru", "en", "de", "es", "fr", "it", "pt-BR", "vi",
        "be", "uk", "ur", "ar", "hi", "bn", "ja", "zh",
    ];

    #[test]
    fn test_ctx_labels_all_16_languages_and_parity() {
        for lang in ALL_LANGS {
            let l = ctx_labels(lang);
            let fields = [
                l.open,
                l.extract_here,
                l.extract_smart,
                l.extract_to_folder,
                l.extract_each,
                l.extract_prompt,
                l.test,
                l.pack_dialog,
                l.pack_zip,
                l.pack_rar,
                l.pack_7z,
                l.pack_zst,
                l.progid_archive_name,
                l.app_description,
            ];
            for val in fields {
                assert!(!val.trim().is_empty(), "empty label for {lang}");
                assert!(
                    !val.contains('\u{2013}') && !val.contains('\u{2014}'),
                    "em/en dash in {lang}: {val}"
                );
            }
        }
        assert_eq!(ctx_labels("de").pack_dialog, "Zu Archiv hinzufügen...");
        assert_eq!(ctx_labels("ur").extract_prompt, "فائلیں نکالیں...");
        assert_eq!(ctx_labels("ru").extract_each, "Распаковать каждый архив в свою папку");
        assert_eq!(ctx_labels("en").extract_each, "Extract each archive to its own folder");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_system_file_assoc_menu_keys_cover_all_archives() {
        let exts = crate::engine::entropy::ALL_ASSOCIATED_EXTENSIONS;
        for required in ["zip", "7z", "rar", "zst", "iso", "001", "r00", "z01", "tar", "gz", "xz", "bz2", "lz4"] {
            assert!(exts.contains(&required), "missing required ext {required}");
        }
        assert_eq!(
            system_file_assoc_menu_key(".ZIP"),
            r"Software\Classes\SystemFileAssociations\.zip\shell\STORM_ARCHIVATOR"
        );
        assert_eq!(
            system_file_assoc_menu_key("001"),
            r"Software\Classes\SystemFileAssociations\.001\shell\STORM_ARCHIVATOR"
        );
    }
}
