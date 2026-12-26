use std::fs;
use std::path::{Path, PathBuf};

use crate::engine::scheduler::ResourceProfile;
use crate::models::AppSettings;

const CRYPTPROTECT_UI_FORBIDDEN_FLAG: u32 = 0x1;

pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn is_portable() -> bool {
    let dir = exe_dir();
    dir.join(".portable").exists()
}

pub fn data_dir() -> PathBuf {
    let dir = if is_portable() {
        exe_dir().join("data")
    } else if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        PathBuf::from(local).join("STORM ARCHIVATOR")
    } else {
        exe_dir().join("data")
    };
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn runtime_endpoint_path() -> PathBuf {
    data_dir().join("runtime_endpoint.json")
}

pub fn normalize_language_code(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return Some("auto");
    }
    let lower = trimmed.to_ascii_lowercase().replace('_', "-");
    match lower.as_str() {
        "de" | "de-de" | "de-at" | "de-ch" => Some("de"),
        "en" | "en-us" | "en-gb" | "en-au" | "en-ca" => Some("en"),
        "es" | "es-es" | "es-mx" | "es-419" => Some("es"),
        "fr" | "fr-fr" | "fr-ca" | "fr-be" | "fr-ch" => Some("fr"),
        "it" | "it-it" | "it-ch" => Some("it"),
        "pt" | "pt-br" | "pt-pt" => Some("pt-BR"),
        "vi" | "vi-vn" => Some("vi"),
        "be" | "be-by" => Some("be"),
        "ru" | "ru-ru" => Some("ru"),
        "uk" | "uk-ua" => Some("uk"),
        "ur" | "ur-pk" | "ur-in" => Some("ur"),
        "ar" | "ar-sa" | "ar-eg" | "ar-ae" => Some("ar"),
        "hi" | "hi-in" => Some("hi"),
        "bn" | "bn-bd" | "bn-in" => Some("bn"),
        "ja" | "ja-jp" => Some("ja"),
        "zh" | "zh-cn" | "zh-sg" | "zh-hans" | "zh-tw" | "zh-hk" | "zh-hant" => Some("zh"),
        _ => None,
    }
}

pub fn map_win32_lang_id(lang_id: u16) -> Option<&'static str> {
    let primary = lang_id & 0x03FF;
    match primary {
        0x07 => Some("de"),
        0x09 => Some("en"),
        0x0A => Some("es"),
        0x0C => Some("fr"),
        0x10 => Some("it"),
        0x16 => Some("pt-BR"),
        0x2A => Some("vi"),
        0x23 => Some("be"),
        0x19 => Some("ru"),
        0x22 => Some("uk"),
        0x20 => Some("ur"),
        0x01 => Some("ar"),
        0x39 => Some("hi"),
        0x45 => Some("bn"),
        0x11 => Some("ja"),
        0x04 => Some("zh"),
        _ => None,
    }
}

pub fn normalize_font_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "Century Gothic".to_string()
    } else if trimmed == "Orbitron" {
        "Rajdhani".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn scale_str_to_factor(scale: &str) -> f64 {
    let t = scale.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("auto") {
        return 1.0;
    }
    if let Ok(pct) = t.trim_end_matches('%').parse::<f64>() {
        return (pct / 100.0).clamp(0.75, 2.0);
    }
    1.0
}

fn migrate_loaded_settings(s: &mut AppSettings) -> bool {
    let mut dirty = false;
    if !s.font_default_v2_migrated {
        if s.font.trim().is_empty() || s.font.trim() == "Inter" {
            s.font = "Century Gothic".to_string();
        }
        s.font_default_v2_migrated = true;
        dirty = true;
    }
    let nf = normalize_font_name(&s.font);
    if nf != s.font {
        s.font = nf;
        dirty = true;
    }
    if s.scale.trim().is_empty() || (s.scale.eq_ignore_ascii_case("auto") && (s.ui_scale - 1.0).abs() > 0.01) {
        if (s.ui_scale - 1.0).abs() > 0.01 {
            s.scale = format!("{}", (s.ui_scale * 100.0).round() as u32);
        } else {
            s.scale = "auto".to_string();
        }
        dirty = true;
    }
    let synced_factor = scale_str_to_factor(&s.scale);
    if (s.ui_scale - synced_factor).abs() > 0.001 {
        s.ui_scale = synced_factor;
        dirty = true;
    }
    if s.language.trim().is_empty() {
        s.language = "auto".to_string();
        dirty = true;
    }
    if s.settings_modal_w < 540 {
        s.settings_modal_w = 980;
        dirty = true;
    }
    if s.settings_modal_h < 420 {
        s.settings_modal_h = 760;
        dirty = true;
    }
    dirty
}

pub fn load_settings_in_dir(dir: &Path) -> AppSettings {
    let p = dir.join("settings.json");
    let bak = dir.join("settings.json.bak");
    for candidate in [&p, &bak] {
        if let Ok(raw) = fs::read_to_string(candidate) {
            if let Ok(mut s) = serde_json::from_str::<AppSettings>(&raw) {
                let migrated = migrate_loaded_settings(&mut s);
                if candidate == &bak || migrated {
                    let _ = save_settings_in_dir(dir, &s);
                }
                return s;
            }
        }
    }
    AppSettings::default()
}

pub fn save_settings_in_dir(dir: &Path, settings: &AppSettings) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let p = dir.join("settings.json");
    let bak = dir.join("settings.json.bak");
    let tmp = dir.join("settings.json.tmp");
    let json = serde_json::to_string_pretty(settings).unwrap_or_default();
    fs::write(&tmp, json.as_bytes())?;
    if p.exists() {
        let _ = fs::copy(&p, &bak);
    }
    if let Err(_) = fs::rename(&tmp, &p) {
        let _ = fs::copy(&tmp, &p);
        let _ = fs::remove_file(&tmp);
    }
    Ok(())
}

pub fn load_settings() -> AppSettings {
    load_settings_in_dir(&data_dir())
}

pub fn save_settings(settings: &AppSettings) -> std::io::Result<()> {
    save_settings_in_dir(&data_dir(), settings)
}

pub fn export_safe_backup_json(settings: &AppSettings) -> serde_json::Value {
    let vault_meta: Vec<serde_json::Value> = settings
        .password_vault
        .iter()
        .map(|v| {
            serde_json::json!({
                "id": v.id,
                "label": v.label,
                "created_at": v.created_at,
                "sites": v.sites,
                "auto_apply": v.auto_apply,
                "use_count": v.use_count,
                "last_used_at": v.last_used_at,
            })
        })
        .collect();
    serde_json::json!({
        "schema": "storm_archivator_backup_v1",
        "app": "STORM ARCHIVATOR",
        "version": env!("CARGO_PKG_VERSION"),
        "exported_at": chrono::Utc::now().to_rfc3339(),
        "settings": {
            "theme": settings.theme,
            "accent": settings.accent,
            "font": settings.font,
            "language": settings.language,
            "scale": settings.scale,
            "ui_scale": settings.ui_scale,
            "close_to_tray": settings.close_to_tray,
            "auto_check_updates": settings.auto_check_updates,
            "default_format": settings.default_format,
            "default_level": settings.default_level,
            "resource_profile": settings.resource_profile,
            "custom_threads": settings.custom_threads,
            "ram_limit_mb": settings.ram_limit_mb,
            "smart_auto_store": settings.smart_auto_store,
            "smart_extract": settings.smart_extract,
            "max_concurrent_jobs": settings.max_concurrent_jobs,
            "aes256_default": settings.aes256_default,
            "verify_after_pack": settings.verify_after_pack,
            "associated_extensions": settings.associated_extensions,
            "post_queue_action": settings.post_queue_action,
            "sidebar_collapsed": settings.sidebar_collapsed,
            "settings_modal_w": settings.settings_modal_w,
            "settings_modal_h": settings.settings_modal_h,
        },
        "vault_labels": vault_meta,
    })
}

pub fn import_safe_backup_json(current: &AppSettings, raw: &str) -> anyhow::Result<AppSettings> {
    let val: serde_json::Value = serde_json::from_str(raw)?;
    let obj = val
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("Backup root must be a JSON object"))?;
    let s_obj = obj
        .get("settings")
        .and_then(|v| v.as_object())
        .ok_or_else(|| anyhow::anyhow!("Backup JSON missing 'settings' object"))?;

    let mut next = current.clone();
    if let Some(v) = s_obj.get("theme").and_then(|x| x.as_str()) {
        if !v.trim().is_empty() {
            next.theme = v.trim().to_ascii_lowercase();
        }
    }
    if let Some(v) = s_obj.get("accent").and_then(|x| x.as_str()) {
        let up = v.trim().to_ascii_uppercase();
        if up.starts_with('#') && up.len() == 7 {
            next.accent = up;
        }
    }
    if let Some(v) = s_obj.get("font").and_then(|x| x.as_str()) {
        next.font = normalize_font_name(v);
        next.font_default_v2_migrated = true;
    }
    if let Some(v) = s_obj.get("language").and_then(|x| x.as_str()) {
        next.language = normalize_language_code(v).unwrap_or("en").to_string();
    }
    if let Some(v) = s_obj.get("scale").and_then(|x| x.as_str()) {
        let trimmed = v.trim();
        if trimmed.eq_ignore_ascii_case("auto") {
            next.scale = "auto".to_string();
            next.ui_scale = 1.0;
        } else if let Ok(pct) = trimmed.trim_end_matches('%').parse::<u32>() {
            let clamped = pct.clamp(75, 200);
            next.scale = clamped.to_string();
            next.ui_scale = clamped as f64 / 100.0;
        }
    } else if let Some(v) = s_obj.get("ui_scale").and_then(|x| x.as_f64()) {
        let clamped = v.clamp(0.75, 2.0);
        next.ui_scale = clamped;
        next.scale = if (clamped - 1.0).abs() < 0.01 {
            "auto".to_string()
        } else {
            format!("{}", (clamped * 100.0).round() as u32)
        };
    }
    if let Some(v) = s_obj.get("close_to_tray").and_then(|x| x.as_bool()) {
        next.close_to_tray = v;
    }
    if let Some(v) = s_obj.get("auto_check_updates").and_then(|x| x.as_bool()) {
        next.auto_check_updates = v;
    }
    if let Some(v) = s_obj.get("default_format").and_then(|x| x.as_str()) {
        if !v.trim().is_empty() {
            next.default_format = v.trim().to_ascii_lowercase();
        }
    }
    if let Some(v) = s_obj.get("default_level").and_then(|x| x.as_u64()) {
        next.default_level = (v as u32).min(9);
    }
    if let Some(v) = s_obj.get("resource_profile") {
        if let Ok(p) = serde_json::from_value::<ResourceProfile>(v.clone()) {
            next.resource_profile = p;
        }
    }
    if let Some(v) = s_obj.get("custom_threads").and_then(|x| x.as_u64()) {
        next.custom_threads = (v as usize).clamp(1, 128);
    }
    if let Some(v) = s_obj.get("ram_limit_mb").and_then(|x| x.as_u64()) {
        next.ram_limit_mb = (v as usize).clamp(32, 8192);
    }
    if let Some(v) = s_obj.get("smart_auto_store").and_then(|x| x.as_bool()) {
        next.smart_auto_store = v;
    }
    if let Some(v) = s_obj.get("smart_extract").and_then(|x| x.as_bool()) {
        next.smart_extract = v;
    }
    if let Some(v) = s_obj.get("max_concurrent_jobs").and_then(|x| x.as_u64()) {
        next.max_concurrent_jobs = (v as usize).clamp(1, 8);
    }
    if let Some(v) = s_obj.get("aes256_default").and_then(|x| x.as_bool()) {
        next.aes256_default = v;
    }
    if let Some(v) = s_obj.get("verify_after_pack").and_then(|x| x.as_bool()) {
        next.verify_after_pack = v;
    }
    if let Some(arr) = s_obj.get("associated_extensions").and_then(|x| x.as_array()) {
        next.associated_extensions = arr
            .iter()
            .filter_map(|item| item.as_str().map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase()))
            .filter(|s| !s.is_empty())
            .collect();
    }
    if let Some(v) = s_obj.get("post_queue_action").and_then(|x| x.as_str()) {
        next.post_queue_action = v.trim().to_string();
    }
    if let Some(v) = s_obj.get("sidebar_collapsed").and_then(|x| x.as_bool()) {
        next.sidebar_collapsed = v;
    }
    if let Some(v) = s_obj.get("settings_modal_w").and_then(|x| x.as_u64()) {
        next.settings_modal_w = (v as u32).clamp(540, 1800);
    }
    if let Some(v) = s_obj.get("settings_modal_h").and_then(|x| x.as_u64()) {
        next.settings_modal_h = (v as u32).clamp(420, 1200);
    }
    // Always preserve DPAPI-encrypted password vault entries untouched.
    next.password_vault = current.password_vault.clone();
    Ok(next)
}

pub fn write_runtime_endpoint(port: u16, token: &str) {
    let p = runtime_endpoint_path();
    let body = serde_json::json!({
        "port": port,
        "token": token,
    });
    let _ = fs::write(p, body.to_string());
}

pub fn read_runtime_endpoint() -> Option<(u16, String)> {
    let raw = fs::read_to_string(runtime_endpoint_path()).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let port = val.get("port")?.as_u64()? as u16;
    let token = val.get("token")?.as_str()?.to_string();
    Some((port, token))
}

pub fn clear_runtime_endpoint() {
    let _ = fs::remove_file(runtime_endpoint_path());
}

pub fn detect_os_language() -> String {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Globalization::{GetSystemDefaultUILanguage, GetUserDefaultUILanguage};
        let user_lang = unsafe { GetUserDefaultUILanguage() };
        let lang_id = if user_lang != 0 {
            user_lang
        } else {
            unsafe { GetSystemDefaultUILanguage() }
        };
        return map_win32_lang_id(lang_id).unwrap_or("en").to_string();
    }
    #[cfg(not(target_os = "windows"))]
    {
        "en".to_string()
    }
}

pub fn resolve_language(pref: &str) -> String {
    match normalize_language_code(pref) {
        Some("auto") => detect_os_language(),
        Some(code) => code.to_string(),
        None => "en".to_string(),
    }
}

pub fn dpapi_protect(plaintext: &str) -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        use base64::Engine;
        use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};
        let bytes = plaintext.as_bytes();
        let mut in_blob = CRYPT_INTEGER_BLOB {
            cbData: bytes.len() as u32,
            pbData: bytes.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &mut in_blob,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN_FLAG,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pbData.is_null() {
            return None;
        }
        let slice = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
        let b64 = base64::engine::general_purpose::STANDARD.encode(slice);
        unsafe {
            windows_sys::Win32::Foundation::LocalFree(out_blob.pbData as _);
        }
        return Some(b64);
    }
    #[cfg(not(target_os = "windows"))]
    {
        use base64::Engine;
        Some(base64::engine::general_purpose::STANDARD.encode(plaintext.as_bytes()))
    }
}

pub fn dpapi_unprotect(b64: &str) -> Option<String> {
    use base64::Engine;
    let raw = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
        let mut in_blob = CRYPT_INTEGER_BLOB {
            cbData: raw.len() as u32,
            pbData: raw.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &mut in_blob,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN_FLAG,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pbData.is_null() {
            return None;
        }
        let slice = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
        let res = String::from_utf8(slice.to_vec()).ok();
        unsafe {
            windows_sys::Win32::Foundation::LocalFree(out_blob.pbData as _);
        }
        return res;
    }
    #[cfg(not(target_os = "windows"))]
    {
        String::from_utf8(raw).ok()
    }
}

pub fn push_recent(settings: &mut AppSettings, path: &Path) {
    let s = path.to_string_lossy().to_string();
    settings.recent_archives.retain(|x| !x.eq_ignore_ascii_case(&s));
    settings.recent_archives.insert(0, s);
    if settings.recent_archives.len() > 25 {
        settings.recent_archives.truncate(25);
    }
}

pub fn detect_external_winrar() -> Option<String> {
    let candidates = [
        r"C:\Program Files\WinRAR\Rar.exe",
        r"C:\Program Files (x86)\WinRAR\Rar.exe",
        r"D:\WinRAR\Rar.exe",
        r"D:\Program Files\WinRAR\Rar.exe",
        r"D:\SOFT\WinRAR\Rar.exe",
    ];
    for c in candidates {
        if Path::new(c).exists() {
            return Some(c.to_string());
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(p) = detect_winrar_from_registry() {
            return Some(p);
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join("Rar.exe");
            if cand.exists() {
                return Some(cand.to_string_lossy().to_string());
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn detect_winrar_from_registry() -> Option<String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        KEY_READ, REG_SZ,
    };

    fn read_reg_sz(root: HKEY, subkey: &str, value_name: Option<&str>) -> Option<String> {
        let sk: Vec<u16> = OsStr::new(subkey).encode_wide().chain(std::iter::once(0)).collect();
        let mut hkey: HKEY = std::ptr::null_mut();
        let rc = unsafe { RegOpenKeyExW(root, sk.as_ptr(), 0, KEY_READ, &mut hkey) };
        if rc != 0 {
            return None;
        }
        let vn: Option<Vec<u16>> = value_name
            .map(|v| OsStr::new(v).encode_wide().chain(std::iter::once(0)).collect());
        let mut typ: u32 = 0;
        let mut size: u32 = 0;
        let rc2 = unsafe {
            RegQueryValueExW(
                hkey,
                vn.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null()),
                std::ptr::null_mut(),
                &mut typ,
                std::ptr::null_mut(),
                &mut size,
            )
        };
        if rc2 != 0 || typ != REG_SZ || size < 2 {
            unsafe { RegCloseKey(hkey) };
            return None;
        }
        let mut buf = vec![0u16; (size as usize / 2) + 1];
        let mut size2 = size;
        let rc3 = unsafe {
            RegQueryValueExW(
                hkey,
                vn.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null()),
                std::ptr::null_mut(),
                &mut typ,
                buf.as_mut_ptr() as *mut u8,
                &mut size2,
            )
        };
        unsafe { RegCloseKey(hkey) };
        if rc3 != 0 {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }

    for (root, key, val) in [
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\WinRAR.exe", Some("Path")),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\WinRAR.exe", None),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WinRAR", Some("exe64")),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WinRAR", Some("exe32")),
        (HKEY_CURRENT_USER, r"Software\WinRAR", Some("exe64")),
    ] {
        if let Some(raw) = read_reg_sz(root, key, val) {
            let trimmed = raw.trim().trim_matches('"');
            let p = Path::new(trimmed);
            let rar_cand = if p.is_dir() {
                p.join("Rar.exe")
            } else if let Some(parent) = p.parent() {
                parent.join("Rar.exe")
            } else {
                continue;
            };
            if rar_cand.exists() {
                return Some(rar_cand.to_string_lossy().to_string());
            }
        }
    }
    None
}

pub fn detect_external_7zip() -> Option<String> {
    let candidates = [
        r"C:\Program Files\7-Zip\7z.exe",
        r"C:\Program Files (x86)\7-Zip\7z.exe",
        r"F:\STORM ALL PROJECTS\tools\7z.exe",
    ];
    for c in candidates {
        if Path::new(c).exists() {
            return Some(c.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::VaultEntry;

    #[test]
    fn map_win32_lang_id_covers_all_16_languages() {
        assert_eq!(map_win32_lang_id(0x0407), Some("de"));
        assert_eq!(map_win32_lang_id(0x0409), Some("en"));
        assert_eq!(map_win32_lang_id(0x040A), Some("es"));
        assert_eq!(map_win32_lang_id(0x040C), Some("fr"));
        assert_eq!(map_win32_lang_id(0x0410), Some("it"));
        assert_eq!(map_win32_lang_id(0x0416), Some("pt-BR"));
        assert_eq!(map_win32_lang_id(0x042A), Some("vi"));
        assert_eq!(map_win32_lang_id(0x0423), Some("be"));
        assert_eq!(map_win32_lang_id(0x0419), Some("ru"));
        assert_eq!(map_win32_lang_id(0x0422), Some("uk"));
        assert_eq!(map_win32_lang_id(0x0420), Some("ur"));
        assert_eq!(map_win32_lang_id(0x0401), Some("ar"));
        assert_eq!(map_win32_lang_id(0x0439), Some("hi"));
        assert_eq!(map_win32_lang_id(0x0445), Some("bn"));
        assert_eq!(map_win32_lang_id(0x0411), Some("ja"));
        assert_eq!(map_win32_lang_id(0x0804), Some("zh"));
        assert_eq!(map_win32_lang_id(0x0415), None);
    }

    #[test]
    fn normalize_language_code_handles_variants() {
        assert_eq!(normalize_language_code(""), Some("auto"));
        assert_eq!(normalize_language_code("auto"), Some("auto"));
        assert_eq!(normalize_language_code("pt"), Some("pt-BR"));
        assert_eq!(normalize_language_code("pt_BR"), Some("pt-BR"));
        assert_eq!(normalize_language_code("RU-RU"), Some("ru"));
        assert_eq!(normalize_language_code("xx"), None);
    }

    #[test]
    fn backup_export_excludes_vault_secrets_and_import_preserves_vault() {
        let mut s = AppSettings::default();
        s.theme = "storm".to_string();
        s.accent = "#06B6D4".to_string();
        s.font = "Montserrat".to_string();
        s.password_vault.push(VaultEntry {
            id: "pw_1".to_string(),
            label: "Work Archive".to_string(),
            secret_b64: "SUPER_SECRET_CIPHERTEXT_123".to_string(),
            created_at: "2026-12-25T12:00:00Z".to_string(),
            sites: vec!["example.org".to_string()],
            auto_apply: true,
            use_count: 0,
            last_used_at: String::new(),
        });

        let exported = export_safe_backup_json(&s);
        let raw = serde_json::to_string_pretty(&exported).unwrap();
        assert!(!raw.contains("SUPER_SECRET_CIPHERTEXT_123"));
        assert!(!raw.contains("secret_b64"));
        assert_eq!(exported["schema"], "storm_archivator_backup_v1");
        assert!(raw.contains("Work Archive"));

        let mut modified = exported.clone();
        modified["settings"]["theme"] = serde_json::json!("cyberpunk");
        modified["settings"]["font"] = serde_json::json!("Orbitron");
        modified["settings"]["scale"] = serde_json::json!("125");
        modified["settings"]["language"] = serde_json::json!("pt_BR");
        modified["settings"]["auto_check_updates"] = serde_json::json!(false);
        modified["settings"]["max_concurrent_jobs"] = serde_json::json!(99);

        let imported = import_safe_backup_json(&s, &modified.to_string()).unwrap();
        assert_eq!(imported.theme, "cyberpunk");
        assert_eq!(imported.font, "Rajdhani");
        assert_eq!(imported.scale, "125");
        assert!((imported.ui_scale - 1.25).abs() < 0.001);
        assert_eq!(imported.language, "pt-BR");
        assert!(!imported.auto_check_updates);
        assert_eq!(imported.max_concurrent_jobs, 8);
        assert_eq!(imported.password_vault.len(), 1);
        assert_eq!(imported.password_vault[0].secret_b64, "SUPER_SECRET_CIPHERTEXT_123");
    }

    #[test]
    fn load_settings_migrates_legacy_inter_font_and_recovers_bak() {
        let dir = std::env::temp_dir().join(format!("storm_arc_cfg_test_{}", rand::random::<u32>()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let legacy = serde_json::json!({
            "theme": "dark",
            "font": "Inter",
            "ui_scale": 1.25,
            "language": "auto"
        });
        fs::write(dir.join("settings.json"), legacy.to_string()).unwrap();
        let loaded = load_settings_in_dir(&dir);
        assert_eq!(loaded.font, "Century Gothic");
        assert!(loaded.font_default_v2_migrated);
        assert_eq!(loaded.scale, "125");
        assert_eq!(loaded.language, "auto");

        // Write valid backup, corrupt main file, verify recovery
        fs::copy(dir.join("settings.json"), dir.join("settings.json.bak")).unwrap();
        fs::write(dir.join("settings.json"), "{broken json").unwrap();
        let recovered = load_settings_in_dir(&dir);
        assert_eq!(recovered.theme, "dark");
        assert_eq!(recovered.font, "Century Gothic");

        let _ = fs::remove_dir_all(&dir);
    }
}
