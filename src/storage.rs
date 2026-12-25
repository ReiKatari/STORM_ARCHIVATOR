use std::fs;
use std::path::{Path, PathBuf};

use crate::models::AppSettings;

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

pub fn load_settings() -> AppSettings {
    let p = settings_path();
    if let Ok(raw) = fs::read_to_string(&p) {
        if let Ok(mut s) = serde_json::from_str::<AppSettings>(&raw) {
            if s.settings_modal_w < 720 {
                s.settings_modal_w = 900;
            }
            if s.settings_modal_h < 500 {
                s.settings_modal_h = 640;
            }
            return s;
        }
    }
    AppSettings::default()
}

pub fn save_settings(settings: &AppSettings) -> std::io::Result<()> {
    let p = settings_path();
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(settings).unwrap_or_default();
    let tmp = p.with_extension("json.tmp");
    fs::write(&tmp, json.as_bytes())?;
    let _ = fs::rename(&tmp, &p);
    Ok(())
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
        use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
        let lang_id = unsafe { GetUserDefaultUILanguage() };
        let primary = lang_id & 0x03FF;
        let code = match primary {
            0x07 => "de",
            0x09 => "en",
            0x0A => "es",
            0x0C => "fr",
            0x10 => "it",
            0x16 => "pt-BR",
            0x2A => "vi",
            0x23 => "be",
            0x19 => "ru",
            0x22 => "uk",
            0x20 => "ur",
            0x01 => "ar",
            0x39 => "hi",
            0x45 => "bn",
            0x11 => "ja",
            0x04 => "zh",
            _ => "en",
        };
        return code.to_string();
    }
    #[cfg(not(target_os = "windows"))]
    {
        "en".to_string()
    }
}

pub fn resolve_language(pref: &str) -> String {
    let p = pref.trim();
    if p.is_empty() || p.eq_ignore_ascii_case("auto") {
        detect_os_language()
    } else {
        p.to_string()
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
                0,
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
                0,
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
    ];
    for c in candidates {
        if Path::new(c).exists() {
            return Some(c.to_string());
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
