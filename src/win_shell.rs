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

fn ctx_labels(lang: &str) -> (&'static str, &'static str, &'static str, &'static str, &'static str, &'static str, &'static str, &'static str, &'static str, &'static str, &'static str) {
    match lang {
        "ru" => (
            "Открыть в STORM ARCHIVATOR", "Распаковать здесь", "Умная распаковка",
            "Распаковать в папку...", "Упаковать в .zip (Turbo)", "Упаковать в .rar", "Упаковать в .7z",
            "Упаковать в .tar.zst", "Проверить целостность", "Распаковать в подпапку",
            "Добавить в архив...",
        ),
        "uk" => (
            "Відкрити в STORM ARCHIVATOR", "Розпакувати тут", "Розумне розпакування",
            "Розпакувати в папку...", "Упакувати в .zip (Turbo)", "Упакувати в .rar", "Упакувати в .7z",
            "Упакувати в .tar.zst", "Перевірити цілісність", "Розпакувати в підпапку",
            "Додати в архів...",
        ),
        "be" => (
            "Адкрыць у STORM ARCHIVATOR", "Распакаваць тут", "Разумная распакоўка",
            "Распакаваць у папку...", "Упакаваць у .zip (Turbo)", "Упакаваць у .rar", "Упакаваць у .7z",
            "Упакаваць у .tar.zst", "Праверыць цэласнасць", "Распакаваць у падпапку",
            "Дадаць у архіў...",
        ),
        "de" => (
            "In STORM ARCHIVATOR öffnen", "Hier entpacken", "Smart entpacken",
            "Entpacken nach...", "In .zip packen (Turbo)", "In .rar packen", "In .7z packen",
            "In .tar.zst packen", "Integrität testen", "In Ordner entpacken",
            "Zu Archiv hinzufuegen...",
        ),
        "fr" => (
            "Ouvrir dans STORM ARCHIVATOR", "Extraire ici", "Extraction intelligente",
            "Extraire vers...", "Compresser en .zip (Turbo)", "Compresser en .rar", "Compresser en .7z",
            "Compresser en .tar.zst", "Tester l'intégrité", "Extraire dans un dossier",
            "Ajouter à l'archive...",
        ),
        "es" => (
            "Abrir en STORM ARCHIVATOR", "Extraer aquí", "Extracción inteligente",
            "Extraer en...", "Comprimir en .zip (Turbo)", "Comprimir en .rar", "Comprimir en .7z",
            "Comprimir en .tar.zst", "Probar integridad", "Extraer en carpeta",
            "Añadir al archivo...",
        ),
        "it" => (
            "Apri in STORM ARCHIVATOR", "Estrai qui", "Estrazione intelligente",
            "Estrai in...", "Comprimi in .zip (Turbo)", "Comprimi in .rar", "Comprimi in .7z",
            "Comprimi in .tar.zst", "Verifica integrità", "Estrai in cartella",
            "Aggiungi all'archivio...",
        ),
        "pt-BR" => (
            "Abrir no STORM ARCHIVATOR", "Extrair aqui", "Extração inteligente",
            "Extrair para...", "Compactar em .zip (Turbo)", "Compactar em .rar", "Compactar em .7z",
            "Compactar em .tar.zst", "Testar integridade", "Extrair para pasta",
            "Adicionar ao arquivo...",
        ),
        "vi" => (
            "Mở bằng STORM ARCHIVATOR", "Giải nén tại đây", "Giải nén thông minh",
            "Giải nén tới...", "Nén thành .zip (Turbo)", "Nén thành .rar", "Nén thành .7z",
            "Nén thành .tar.zst", "Kiểm tra toàn vẹn", "Giải nén vào thư mục",
            "Thêm vào tệp nén...",
        ),
        "ar" => (
            "فتح في STORM ARCHIVATOR", "استخراج هنا", "استخراج ذكي",
            "استخراج إلى...", "ضغط إلى .zip (Turbo)", "ضغط إلى .rar", "ضغط إلى .7z",
            "ضغط إلى .tar.zst", "فحص السلامة", "استخراج إلى مجلد",
            "إضافة إلى أرشيف...",
        ),
        "ur" => (
            "STORM ARCHIVATOR میں کھولیں", "یہاں نکالیں", "اسمارٹ ایکسٹریکٹ",
            "یہاں منتقل کریں...", ".zip میں پیک کریں (Turbo)", ".rar میں پیک کریں", ".7z میں پیک کریں",
            ".tar.zst میں پیک کریں", "سالمیت کی جانچ", "فولڈر میں نکالیں",
            "آرکائیو میں شامل کریں...",
        ),
        "hi" => (
            "STORM ARCHIVATOR में खोलें", "यहाँ निकालें", "स्मार्ट एक्सट्रैक्ट",
            "फ़ोल्डर में निकालें...", ".zip में पैक करें (Turbo)", ".rar में पैक करें", ".7z में पैक करें",
            ".tar.zst में पैक करें", "अखंडता जांचें", "फ़ोल्डर में निकालें",
            "आर्काइव में जोड़ें...",
        ),
        "bn" => (
            "STORM ARCHIVATOR-এ খুলুন", "এখানে আনজিপ করুন", "স্মার্ট এক্সট্রাক্ট",
            "ফোল্ডারে আনজিপ...", ".zip-এ প্যাক করুন (Turbo)", ".rar-এ প্যাক করুন", ".7z-এ প্যাক করুন",
            ".tar.zst-এ প্যাক করুন", "অখণ্ডতা পরীক্ষা", "ফোল্ডারে আনজিপ করুন",
            "আর্কাইভে যোগ করুন...",
        ),
        "ja" => (
            "STORM ARCHIVATOR で開く", "ここに展開", "スマート展開",
            "フォルダを指定して展開...", ".zip に圧縮 (Turbo)", ".rar に圧縮", ".7z に圧縮",
            ".tar.zst に圧縮", "整合性をテスト", "フォルダへ展開",
            "アーカイブに追加...",
        ),
        "zh" => (
            "用 STORM ARCHIVATOR 打开", "解压到当前文件夹", "智能解压",
            "解压到指定文件夹...", "压缩为 .zip (Turbo)", "压缩为 .rar", "压缩为 .7z",
            "压缩为 .tar.zst", "测试完整性", "解压到文件夹",
            "添加到压缩包...",
        ),
        _ => (
            "Open in STORM ARCHIVATOR", "Extract here", "Smart Extract",
            "Extract to...", "Compress to .zip (Turbo)", "Compress to .rar", "Compress to .7z",
            "Compress to .tar.zst", "Test archive integrity", "Extract to folder",
            "Add to archive...",
        ),
    }
}

#[cfg(target_os = "windows")]
fn run_hidden_powershell(script: &str) -> bool {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", script])
        .creation_flags(0x0800_0000)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(target_os = "windows")]
const SHELL_EXT_CLSID_KEY: &str = r"Software\Classes\CLSID\{574F524D-4152-4348-8130-53544F524D31}";

#[cfg(target_os = "windows")]
fn register_com_inproc_server() {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let dll = dir.join("storm_shell_ext.dll");
            if dll.exists() {
                let inproc = format!(r"{SHELL_EXT_CLSID_KEY}\InprocServer32");
                let _ = reg_set_sz(SHELL_EXT_CLSID_KEY, None, "STORM ARCHIVATOR");
                let _ = reg_set_sz(&inproc, None, &dll.to_string_lossy());
                let _ = reg_set_sz(&inproc, Some("ThreadingModel"), "Apartment");
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn register_win11_sparse_package() -> Result<()> {
    let exe = std::env::current_exe()?;
    let Some(dir) = exe.parent() else {
        return Ok(());
    };
    let msix = dir.join("storm_shell_ext.msix");
    if !msix.exists() {
        return Ok(());
    }
    register_com_inproc_server();
    let msix_esc = msix.to_string_lossy().replace('\'', "''");
    let dir_esc = dir.to_string_lossy().trim_end_matches('\\').replace('\'', "''");
    let script = format!(
        "[Windows.Management.Deployment.PackageManager, Windows.Management.Deployment, ContentType = WindowsRuntime] | Out-Null; \
         $pm = New-Object Windows.Management.Deployment.PackageManager; \
         $pkg = $pm.FindPackagesForUser('') | Where-Object {{ $_.Id.Name -eq 'STORM.Archivator.ShellExtension' }} | Select-Object -First 1; \
         $curVer = if ($pkg) {{ \"$($pkg.Id.Version.Major).$($pkg.Id.Version.Minor).$($pkg.Id.Version.Build).$($pkg.Id.Version.Revision)\" }} else {{ '' }}; \
         $curLoc = if ($pkg -and $pkg.EffectiveExternalLocation) {{ $pkg.EffectiveExternalLocation.Path.TrimEnd('\\') }} else {{ '' }}; \
         if ($pkg -and ($curLoc -ne '{dir_esc}' -or $curVer -ne '1.3.2.0')) {{ \
           Get-AppxPackage -Name 'STORM.Archivator.ShellExtension' -ErrorAction SilentlyContinue | Remove-AppxPackage -ErrorAction SilentlyContinue; \
           $pkg = $null; \
         }} \
         if (-not $pkg) {{ \
           Add-AppxPackage -Path '{msix_esc}' -ExternalLocation '{dir_esc}' -ForceUpdateFromAnyVersion -ErrorAction Stop \
         }}"
    );
    let _ = run_hidden_powershell(&script);
    Ok(())
}

#[cfg(target_os = "windows")]
fn unregister_win11_sparse_package() {
    reg_delete_tree(SHELL_EXT_CLSID_KEY);
    let _ = run_hidden_powershell(
        "Get-AppxPackage -Name 'STORM.Archivator.ShellExtension' -ErrorAction SilentlyContinue | Remove-AppxPackage -ErrorAction SilentlyContinue",
    );
}

/// Idempotently ensure the Windows 11 top-level modern context menu Sparse Package is registered.
pub fn ensure_win11_sparse_package(_lang: &str) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        let exe = std::env::current_exe()?;
        let Some(dir) = exe.parent() else {
            return Ok(());
        };
        let msix = dir.join("storm_shell_ext.msix");
        if !msix.exists() {
            return Ok(());
        }
        register_com_inproc_server();
        let dir_esc = dir.to_string_lossy().trim_end_matches('\\').replace('\'', "''");
        let msix_esc = msix.to_string_lossy().replace('\'', "''");
        let script = format!(
            "[Windows.Management.Deployment.PackageManager, Windows.Management.Deployment, ContentType = WindowsRuntime] | Out-Null; \
             $pm = New-Object Windows.Management.Deployment.PackageManager; \
             $pkg = $pm.FindPackagesForUser('') | Where-Object {{ $_.Id.Name -eq 'STORM.Archivator.ShellExtension' }} | Select-Object -First 1; \
             $curVer = if ($pkg) {{ \"$($pkg.Id.Version.Major).$($pkg.Id.Version.Minor).$($pkg.Id.Version.Build).$($pkg.Id.Version.Revision)\" }} else {{ '' }}; \
             $curLoc = if ($pkg -and $pkg.EffectiveExternalLocation) {{ $pkg.EffectiveExternalLocation.Path.TrimEnd('\\') }} else {{ '' }}; \
             if ($pkg -and ($curLoc -ne '{dir_esc}' -or $curVer -ne '1.3.2.0')) {{ \
               Get-AppxPackage -Name 'STORM.Archivator.ShellExtension' -ErrorAction SilentlyContinue | Remove-AppxPackage -ErrorAction SilentlyContinue; \
               $pkg = $null; \
             }} \
             if (-not $pkg) {{ \
               Add-AppxPackage -Path '{msix_esc}' -ExternalLocation '{dir_esc}' -ForceUpdateFromAnyVersion -ErrorAction SilentlyContinue \
             }}"
        );
        let _ = run_hidden_powershell(&script);
    }
    Ok(())
}

/// Register cascading Windows Explorer context menu under HKCU + Windows 11 top-level Sparse MSIX.
pub fn set_context_menu(enabled: bool, lang: &str) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        let roots = [
            r"Software\Classes\*\shell\STORM_ARCHIVATOR",
            r"Software\Classes\Directory\shell\STORM_ARCHIVATOR",
            r"Software\Classes\Directory\Background\shell\STORM_ARCHIVATOR",
            r"Software\Classes\STORM.ARCHIVATOR.Archive\shell\STORM_ARCHIVATOR",
        ];
        if !enabled {
            for r in roots {
                reg_delete_tree(r);
            }
            unregister_win11_sparse_package();
            notify_shell_changed();
            return Ok(());
        }

        let exe = std::env::current_exe()?.to_string_lossy().to_string();
        let (lbl_open, lbl_here, lbl_smart, lbl_to, lbl_zip, lbl_rar, lbl_7z, lbl_zst, lbl_test, lbl_folder, lbl_pack_dlg) = ctx_labels(lang);

        let install_menu = |base: &str, arg_token: &str, include_archive_ops: bool| -> Result<()> {
            reg_delete_tree(base);
            reg_set_sz(base, Some("MUIVerb"), "STORM ARCHIVATOR")?;
            reg_set_sz(base, Some("Icon"), &format!("{exe},0"))?;
            reg_set_sz(base, Some("SubCommands"), "")?;

            let mut idx = 0usize;
            let mut add = |label: &str, cmd_args: String| -> Result<()> {
                let k = format!(r"{base}\shell\{idx:02}_item");
                reg_set_sz(&k, Some("MUIVerb"), label)?;
                reg_set_sz(&k, Some("Icon"), &format!("{exe},0"))?;
                reg_set_sz(&format!(r"{k}\command"), None, &format!("\"{exe}\" {cmd_args}"))?;
                idx += 1;
                Ok(())
            };

            if include_archive_ops {
                add(lbl_open, format!("\"{arg_token}\""))?;
                add(lbl_smart, format!("--extract-smart \"{arg_token}\""))?;
                add(lbl_here, format!("--extract-here \"{arg_token}\""))?;
                add(lbl_folder, format!("--extract-to-folder \"{arg_token}\""))?;
                add(lbl_to, format!("--extract-prompt \"{arg_token}\""))?;
                add(lbl_test, format!("--test \"{arg_token}\""))?;
            }
            add(lbl_pack_dlg, format!("--pack-dialog \"{arg_token}\""))?;
            add(lbl_zip, format!("--pack-zip \"{arg_token}\""))?;
            add(lbl_rar, format!("--pack-rar \"{arg_token}\""))?;
            add(lbl_7z, format!("--pack-7z \"{arg_token}\""))?;
            add(lbl_zst, format!("--pack-zst \"{arg_token}\""))?;
            Ok(())
        };

        install_menu(roots[0], "%1", true)?;
        install_menu(roots[1], "%1", false)?;
        install_menu(roots[3], "%1", true)?;

        // Background menu only opens app
        reg_delete_tree(roots[2]);
        reg_set_sz(roots[2], Some("MUIVerb"), "STORM ARCHIVATOR")?;
        reg_set_sz(roots[2], Some("Icon"), &format!("{exe},0"))?;
        reg_set_sz(&format!(r"{}\command", roots[2]), None, &format!("\"{exe}\""))?;

        let _ = register_win11_sparse_package();
        notify_shell_changed();
    }
    Ok(())
}

/// Associate selected archive extensions with `STORM.ARCHIVATOR.Archive` ProgID under HKCU.
pub fn apply_file_associations(extensions: &[String]) -> Result<usize> {
    #[cfg(target_os = "windows")]
    {
        let exe = std::env::current_exe()?.to_string_lossy().to_string();
        let prog_id = "STORM.ARCHIVATOR.Archive";
        let prog_root = format!(r"Software\Classes\{prog_id}");
        reg_set_sz(&prog_root, None, "STORM ARCHIVATOR Archive")?;
        reg_set_sz(&format!(r"{prog_root}\DefaultIcon"), None, &format!("\"{exe}\",0"))?;
        reg_set_sz(
            &format!(r"{prog_root}\shell\open\command"),
            None,
            &format!("\"{exe}\" \"%1\""),
        )?;

        let app_caps = r"Software\STORM ARCHIVATOR\Capabilities";
        reg_set_sz(app_caps, Some("ApplicationName"), "STORM ARCHIVATOR")?;
        reg_set_sz(app_caps, Some("ApplicationDescription"), "Ultra-fast multi-threaded archiver")?;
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
        reg_delete_tree(r"Software\STORM ARCHIVATOR\Capabilities");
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
