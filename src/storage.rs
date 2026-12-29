use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::engine::scheduler::ResourceProfile;
use crate::models::{
    canonical_font_name, normalize_icon_pack, normalize_layout_view, normalize_nav_structure,
    AppSettings,
};

static SETTINGS_WRITE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static LOG_WRITE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

const MAX_LOG_FILE_BYTES: u64 = 512 * 1024;
const MAX_LOG_ROTATIONS: usize = 3;
const MAX_ECOSYSTEM_PROFILE_BYTES: u64 = 64 * 1024;

pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn is_portable() -> bool {
    let dir = exe_dir();
    dir.join(".portable").exists() || dir.join("portable.flag").exists()
}

pub fn is_portable_mode() -> bool {
    is_portable()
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
    crate::models::normalize_font_name(raw)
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
    if !s.close_default_v2_migrated {
        s.close_to_tray = false;
        s.close_default_v2_migrated = true;
        dirty = true;
    }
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
    if let Some(nt) = normalize_ecosystem_theme(&s.theme) {
        if s.theme != nt {
            s.theme = nt.to_string();
            dirty = true;
        }
    }
    let ns = normalize_nav_structure(&s.nav_structure);
    if ns != s.nav_structure {
        s.nav_structure = ns;
        dirty = true;
    }
    let ip = normalize_icon_pack(&s.icon_pack);
    if ip != s.icon_pack {
        s.icon_pack = ip;
        dirty = true;
    }
    let lv = normalize_layout_view(&s.layout_view);
    if lv != s.layout_view {
        s.layout_view = lv;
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
    let _guard = SETTINGS_WRITE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    fs::create_dir_all(dir)?;
    let p = dir.join("settings.json");
    let bak = dir.join("settings.json.bak");
    let unique = format!("settings.{}.{}.tmp", std::process::id(), rand::random::<u32>());
    let tmp = dir.join(unique);
    let json = serde_json::to_string_pretty(settings)
        .map_err(|e| std::io::Error::other(format!("Failed to serialize settings: {e}")))?;
    if json.trim().is_empty() {
        return Err(std::io::Error::other("Serialized settings payload is empty"));
    }
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(json.as_bytes())?;
        f.sync_all()?;
    }
    if p.exists() {
        let _ = fs::copy(&p, &bak);
    }
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{ReplaceFileW, REPLACEFILE_IGNORE_MERGE_ERRORS};
        if p.exists() {
            let p_w: Vec<u16> = OsStr::new(&p).encode_wide().chain(std::iter::once(0)).collect();
            let tmp_w: Vec<u16> = OsStr::new(&tmp).encode_wide().chain(std::iter::once(0)).collect();
            let ok = unsafe {
                ReplaceFileW(
                    p_w.as_ptr(),
                    tmp_w.as_ptr(),
                    std::ptr::null(),
                    REPLACEFILE_IGNORE_MERGE_ERRORS,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if ok != 0 {
                return Ok(());
            }
        }
    }
    if fs::rename(&tmp, &p).is_err() {
        fs::copy(&tmp, &p)?;
        let _ = fs::remove_file(&tmp);
    }
    Ok(())
}

pub fn ecosystem_profile_path() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("STORM").join("ecosystem_profile.json");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config").join("STORM").join("ecosystem_profile.json");
    }
    data_dir().join("ecosystem_profile.json")
}

fn read_bounded_utf8(path: &Path, max_bytes: u64) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > max_bytes {
        return None;
    }
    let f = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    f.take(max_bytes + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > max_bytes {
        return None;
    }
    String::from_utf8(buf).ok()
}

pub fn read_ecosystem_profile_at(path: &Path) -> Option<crate::models::EcosystemProfile> {
    let raw = read_bounded_utf8(path, MAX_ECOSYSTEM_PROFILE_BYTES)?;
    serde_json::from_str::<crate::models::EcosystemProfile>(&raw).ok()
}

pub fn normalize_ecosystem_theme(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "day" | "storm day" | "storm_day" | "storm-day" => Some("day"),
        "night" | "storm night" | "storm_night" | "storm-night" | "dark" => Some("night"),
        "midnight" | "storm midnight" | "storm_midnight" | "storm-midnight" => Some("midnight"),
        "dream" | "storm dream" | "storm_dream" | "storm-dream" => Some("dream"),
        "elements" | "storm elements" | "storm_elements" | "storm-elements" | "elemental" => {
            Some("elements")
        }
        "gothic" | "storm gothic" | "storm_gothic" | "storm-gothic" => Some("gothic"),
        "energy" | "storm energy" | "storm_energy" | "storm-energy" | "storm" => Some("energy"),
        "blade" | "storm blade" | "storm_blade" | "storm-blade" => Some("blade"),
        "electro" | "storm electro" | "storm_electro" | "storm-electro" => Some("electro"),
        "fantasy" | "storm fantasy" | "storm_fantasy" | "storm-fantasy" => Some("fantasy"),
        "cyberpunk_2077"
        | "storm cyberpunk 2077"
        | "storm_cyberpunk_2077"
        | "storm-cyberpunk-2077"
        | "cyberpunk" => Some("cyberpunk_2077"),
        "warhammer_40k"
        | "storm warhammer 40k"
        | "storm_warhammer_40k"
        | "storm-warhammer-40k"
        | "warhammer" => Some("warhammer_40k"),
        "city" | "storm city" | "storm_city" | "storm-city" => Some("city"),
        _ => None,
    }
}

pub fn write_ecosystem_profile_at(path: &Path, settings: &AppSettings) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // Merge with existing JSON (capped at 64 KB) so extra fields from sibling STORM apps are preserved!
    let mut obj = read_bounded_utf8(path, MAX_ECOSYSTEM_PROFILE_BYTES)
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let prev_rev = obj
        .get("appearance_rev")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let next_rev = settings.ecosystem_appearance_rev.max(prev_rev.saturating_add(1));
    let canonical_theme = normalize_ecosystem_theme(&settings.theme).unwrap_or("day");
    let now_iso = chrono::Utc::now().to_rfc3339();
    obj.insert("theme".to_string(), serde_json::json!(canonical_theme));
    obj.insert("accent".to_string(), serde_json::json!(settings.accent));
    obj.insert("font".to_string(), serde_json::json!(normalize_font_name(&settings.font)));
    obj.insert("language".to_string(), serde_json::json!(normalize_language_code(&settings.language).unwrap_or("auto")));
    obj.insert("scale".to_string(), serde_json::json!(settings.scale));
    obj.insert("ui_scale".to_string(), serde_json::json!(settings.ui_scale));
    obj.insert("nav_structure".to_string(), serde_json::json!(normalize_nav_structure(&settings.nav_structure)));
    obj.insert("icon_pack".to_string(), serde_json::json!(normalize_icon_pack(&settings.icon_pack)));
    obj.insert("layout_view".to_string(), serde_json::json!(normalize_layout_view(&settings.layout_view)));
    obj.insert("icon_only_nav".to_string(), serde_json::json!(settings.icon_only_nav));
    obj.insert("reduced_motion".to_string(), serde_json::json!(settings.reduced_motion));
    obj.insert("change_source".to_string(), serde_json::json!("user_appearance"));
    obj.insert("appearance_rev".to_string(), serde_json::json!(next_rev));
    obj.insert("appearance_changed_at".to_string(), serde_json::json!(now_iso));
    obj.insert("source_app".to_string(), serde_json::json!("STORM_ARCHIVATOR"));
    obj.insert("updated_by".to_string(), serde_json::json!("STORM ARCHIVATOR"));
    obj.insert("updated_at".to_string(), serde_json::json!(now_iso));

    let json = serde_json::to_string_pretty(&serde_json::Value::Object(obj))
        .map_err(|e| std::io::Error::other(format!("Failed to serialize ecosystem profile: {e}")))?;
    let tmp = path.with_extension(format!("{}.{}.tmp", std::process::id(), rand::random::<u32>()));
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(json.as_bytes())?;
        f.sync_all()?;
    }
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{ReplaceFileW, REPLACEFILE_IGNORE_MERGE_ERRORS};
        if path.exists() {
            let p_w: Vec<u16> = OsStr::new(path).encode_wide().chain(std::iter::once(0)).collect();
            let tmp_w: Vec<u16> = OsStr::new(&tmp).encode_wide().chain(std::iter::once(0)).collect();
            let ok = unsafe {
                ReplaceFileW(
                    p_w.as_ptr(),
                    tmp_w.as_ptr(),
                    std::ptr::null(),
                    REPLACEFILE_IGNORE_MERGE_ERRORS,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if ok != 0 {
                return Ok(());
            }
        }
    }
    if fs::rename(&tmp, path).is_err() {
        fs::copy(&tmp, path)?;
        let _ = fs::remove_file(&tmp);
    }
    Ok(())
}

fn parse_validated_scale(profile: &crate::models::EcosystemProfile) -> Option<(String, f64)> {
    let raw = profile.scale.as_ref().or(profile.ui_scale.as_ref())?;
    match raw {
        serde_json::Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.eq_ignore_ascii_case("auto") {
                return Some(("auto".to_string(), 1.0));
            }
            if let Ok(pct) = trimmed.trim_end_matches('%').parse::<u32>() {
                if (75..=200).contains(&pct) {
                    return Some((pct.to_string(), pct as f64 / 100.0));
                }
            }
            if let Ok(f) = trimmed.parse::<f64>() {
                if (0.75..=2.0).contains(&f) {
                    let pct = (f * 100.0).round() as u32;
                    return Some((pct.to_string(), pct as f64 / 100.0));
                }
            }
            None
        }
        serde_json::Value::Number(n) => {
            let f = n.as_f64()?;
            if (0.75..=2.0).contains(&f) {
                let pct = (f * 100.0).round() as u32;
                let s = if pct == 100 { "auto".to_string() } else { pct.to_string() };
                return Some((s, pct as f64 / 100.0));
            }
            if (75.0..=200.0).contains(&f) {
                let pct = f.round() as u32;
                return Some((pct.to_string(), pct as f64 / 100.0));
            }
            None
        }
        _ => None,
    }
}

pub fn apply_ecosystem_profile(settings: &mut AppSettings, profile: &crate::models::EcosystemProfile) -> bool {
    if !profile.is_explicit_user_appearance() {
        return false;
    }
    let mut changed = false;
    if let Some(th) = profile.theme.as_deref().and_then(normalize_ecosystem_theme) {
        if settings.theme != th {
            settings.theme = th.to_string();
            changed = true;
        }
    }
    if let Some(acc) = profile.accent.as_deref().map(str::trim) {
        if acc.len() == 7 && acc.starts_with('#') && acc[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
            let norm = acc.to_ascii_uppercase();
            if settings.accent.to_ascii_uppercase() != norm {
                settings.accent = norm;
                changed = true;
            }
        }
    }
    if let Some(f) = profile.font.as_deref().and_then(canonical_font_name) {
        if settings.font != f {
            settings.font = f.to_string();
            settings.font_default_v2_migrated = true;
            changed = true;
        }
    }
    if let Some(lang) = profile.language.as_deref().and_then(normalize_language_code) {
        if settings.language != lang {
            settings.language = lang.to_string();
            changed = true;
        }
    }
    if let Some((norm_scale, factor)) = parse_validated_scale(profile) {
        if settings.scale != norm_scale || (settings.ui_scale - factor).abs() > 0.001 {
            settings.scale = norm_scale;
            settings.ui_scale = factor;
            changed = true;
        }
    }
    if let Some(ns) = profile.nav_structure.as_deref().map(str::trim) {
        let lower = ns.to_ascii_lowercase();
        if matches!(lower.as_str(), "s1" | "s2" | "s3" | "s4" | "s5") && settings.nav_structure != lower {
            settings.nav_structure = lower;
            changed = true;
        }
    }
    if let Some(ip) = profile.icon_pack.as_deref().map(str::trim) {
        let lower = ip.to_ascii_lowercase();
        if matches!(lower.as_str(), "minimal" | "studio_3d" | "neon_prism" | "jewel_craft" | "aurora_glass")
            && settings.icon_pack != lower
        {
            settings.icon_pack = lower;
            changed = true;
        }
    }
    if let Some(lv) = profile.layout_view.as_deref().map(str::trim) {
        let lower = lv.to_ascii_lowercase();
        if matches!(lower.as_str(), "flagship" | "compact" | "minimal" | "cybergrid")
            && settings.layout_view != lower
        {
            settings.layout_view = lower;
            changed = true;
        }
    }
    if let Some(io) = profile.icon_only_nav {
        if settings.icon_only_nav != io {
            settings.icon_only_nav = io;
            changed = true;
        }
    }
    if let Some(rm) = profile.reduced_motion {
        if settings.reduced_motion != rm {
            settings.reduced_motion = rm;
            changed = true;
        }
    }
    changed
}

pub fn load_settings() -> AppSettings {
    let mut s = load_settings_in_dir(&data_dir());
    if !is_portable() && s.sync_ecosystem_profile {
        if let Some(prof) = read_ecosystem_profile_at(&ecosystem_profile_path()) {
            let prof_rev = prof.appearance_rev.unwrap_or(0);
            if prof.is_explicit_user_appearance()
                && (prof_rev > s.ecosystem_appearance_rev || s.ecosystem_appearance_rev == 0)
            {
                let applied = apply_ecosystem_profile(&mut s, &prof);
                if prof_rev > s.ecosystem_appearance_rev {
                    s.ecosystem_appearance_rev = prof_rev;
                }
                if applied || prof_rev > 0 {
                    let _ = save_settings_in_dir(&data_dir(), &s);
                }
            }
        }
    }
    s
}

/// Save local settings only. Never writes `%APPDATA%\STORM\ecosystem_profile.json` (DEF-013).
pub fn save_settings(settings: &AppSettings) -> std::io::Result<()> {
    save_settings_in_dir(&data_dir(), settings)
}

/// Explicit user appearance save: persists local settings AND pushes stamped
/// `change_source: "user_appearance"` to `%APPDATA%\STORM\ecosystem_profile.json`
/// when not in Portable mode and `sync_ecosystem_profile` is enabled (DEF-013).
pub fn save_user_appearance_settings(settings: &mut AppSettings) -> Result<(), String> {
    settings.ecosystem_appearance_rev = settings.ecosystem_appearance_rev.saturating_add(1);
    save_settings_in_dir(&data_dir(), settings).map_err(|e| e.to_string())?;
    if !is_portable() && settings.sync_ecosystem_profile {
        write_ecosystem_profile_at(&ecosystem_profile_path(), settings)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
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
            "nav_structure": settings.nav_structure,
            "icon_pack": settings.icon_pack,
            "layout_view": settings.layout_view,
            "sidebar_width": settings.sidebar_width,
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
    if let Some(v) = s_obj.get("nav_structure").and_then(|x| x.as_str()) {
        if !v.trim().is_empty() {
            next.nav_structure = v.trim().to_string();
        }
    }
    if let Some(v) = s_obj.get("icon_pack").and_then(|x| x.as_str()) {
        if !v.trim().is_empty() {
            next.icon_pack = v.trim().to_string();
        }
    }
    if let Some(v) = s_obj.get("layout_view").and_then(|x| x.as_str()) {
        if !v.trim().is_empty() {
            next.layout_view = v.trim().to_string();
        }
    }
    if let Some(v) = s_obj.get("sidebar_width").and_then(|x| x.as_u64()) {
        next.sidebar_width = (v as u32).clamp(220, 520);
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
    write_runtime_endpoint_with_hwnd(port, token, 0);
}

pub fn write_runtime_endpoint_with_hwnd(port: u16, token: &str, hwnd: isize) {
    let p = runtime_endpoint_path();
    let body = serde_json::json!({
        "port": port,
        "token": token,
        "hwnd": hwnd,
        "pid": std::process::id(),
    });
    let _ = fs::write(p, body.to_string());
}

pub fn read_runtime_endpoint() -> Option<(u16, String)> {
    read_runtime_endpoint_full().map(|(port, token, _)| (port, token))
}

pub fn read_runtime_endpoint_full() -> Option<(u16, String, isize)> {
    let raw = fs::read_to_string(runtime_endpoint_path()).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let port = val.get("port")?.as_u64()? as u16;
    let token = val.get("token")?.as_str()?.to_string();
    let hwnd = val.get("hwnd").and_then(|v| v.as_i64()).unwrap_or(0) as isize;
    Some((port, token, hwnd))
}

pub fn clear_runtime_endpoint() {
    let _ = fs::remove_file(runtime_endpoint_path());
}

pub fn logs_dir() -> PathBuf {
    let d = data_dir().join("logs");
    let _ = fs::create_dir_all(&d);
    d
}

fn sanitize_log_line(raw: &str) -> String {
    crate::security::sanitize_log_line(raw)
}

/// Append a timestamped line to rotating log `data_dir()/logs/storm_archivator.log` (max 3 x 512 KB).
pub fn append_log(level: &str, msg: &str) {
    let _g = LOG_WRITE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = logs_dir();
    let cur = dir.join("storm_archivator.log");
    if let Ok(meta) = fs::metadata(&cur) {
        if meta.len() >= MAX_LOG_FILE_BYTES {
            for i in (1..MAX_LOG_ROTATIONS).rev() {
                let src = dir.join(format!("storm_archivator.{i}.log"));
                let dst = dir.join(format!("storm_archivator.{}.log", i + 1));
                if src.exists() {
                    let _ = fs::rename(&src, &dst);
                }
            }
            let _ = fs::rename(&cur, dir.join("storm_archivator.1.log"));
        }
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&cur) {
        let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
        let clean = sanitize_log_line(msg);
        let _ = writeln!(f, "[{ts}] [{level}] [pid={}] {clean}", std::process::id());
    }
}

/// Install a global panic hook recording crash diagnostics into rotating logs.
pub fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_string());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        append_log("PANIC", &format!("Panic at {loc}: {payload}"));
        prev(info);
    }));
}

/// Export a sanitized RMA diagnostics ZIP bundle (logs, sanitized settings without DPAPI secrets,
/// system info, shell extension presence, and orphaned temp entries).
pub fn export_diagnostics_bundle(out_path: &Path) -> anyhow::Result<PathBuf> {
    let settings = load_settings();
    let safe_cfg = export_safe_backup_json(&settings);
    let dll_exists = exe_dir().join("storm_shell_ext.dll").exists();
    let msix_exists = exe_dir().join("storm_shell_ext.msix").exists();
    let mut temp_orphans = Vec::new();
    if let Ok(rd) = fs::read_dir(std::env::temp_dir()) {
        for item in rd.filter_map(|e| e.ok()) {
            let n = item.file_name().to_string_lossy().to_string();
            if n.starts_with("storm_vrun_") || n.starts_with("storm_conv_") || n.starts_with("storm_prev_") {
                temp_orphans.push(n);
            }
        }
    }
    let summary = serde_json::json!({
        "app": "STORM ARCHIVATOR",
        "version": env!("CARGO_PKG_VERSION"),
        "portable": is_portable(),
        "os_language": detect_os_language(),
        "shell_ext_dll_present": dll_exists,
        "shell_ext_msix_present": msix_exists,
        "detected_winrar": detect_external_winrar().is_some(),
        "detected_7zip": detect_external_7zip().is_some(),
        "temp_orphans_count": temp_orphans.len(),
        "temp_orphans": temp_orphans,
        "generated_at": chrono::Utc::now().to_rfc3339(),
    });

    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let f = fs::File::create(out_path)?;
    let mut zw = zip::ZipWriter::new(f);
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    zw.start_file("diagnostics_summary.json", opts)?;
    zw.write_all(serde_json::to_string_pretty(&summary)?.as_bytes())?;
    zw.start_file("settings_sanitized.json", opts)?;
    zw.write_all(serde_json::to_string_pretty(&safe_cfg)?.as_bytes())?;

    let ldir = logs_dir();
    if let Ok(rd) = fs::read_dir(&ldir) {
        for item in rd.filter_map(|e| e.ok()) {
            let p = item.path();
            if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("log") {
                if let Ok(bytes) = fs::read(&p) {
                    let name = format!("logs/{}", item.file_name().to_string_lossy());
                    zw.start_file(name, opts)?;
                    zw.write_all(&bytes)?;
                }
            }
        }
    }
    zw.finish()?;
    Ok(out_path.to_path_buf())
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
    crate::security::dpapi_protect(plaintext)
}

pub fn dpapi_unprotect(b64: &str) -> Option<String> {
    crate::security::dpapi_unprotect(b64)
}

pub fn push_recent(settings: &mut AppSettings, path: &Path) {
    let s = path.to_string_lossy().to_string();
    settings.recent_archives.retain(|x| !x.eq_ignore_ascii_case(&s));
    settings.recent_archives.insert(0, s);
    if settings.recent_archives.len() > 25 {
        settings.recent_archives.truncate(25);
    }
}

fn verify_trusted_external_tool(path: &Path) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    if crate::updater::verify_authenticode_trust(path).is_ok() {
        Some(path.to_string_lossy().to_string())
    } else {
        None
    }
}

fn program_files_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(v) = std::env::var_os(var) {
            let p = PathBuf::from(v);
            if !roots.contains(&p) {
                roots.push(p);
            }
        }
    }
    for fallback in [r"C:\Program Files", r"C:\Program Files (x86)"] {
        let p = PathBuf::from(fallback);
        if !roots.contains(&p) {
            roots.push(p);
        }
    }
    roots
}

pub fn detect_external_winrar() -> Option<String> {
    for root in program_files_roots() {
        let cand = root.join("WinRAR").join("Rar.exe");
        if let Some(ok) = verify_trusted_external_tool(&cand) {
            return Some(ok);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(p) = detect_hklm_tool_path(
            &[
                (r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\WinRAR.exe", Some("Path")),
                (r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\WinRAR.exe", None),
                (r"SOFTWARE\WinRAR", Some("exe64")),
                (r"SOFTWARE\WinRAR", Some("exe32")),
            ],
            "Rar.exe",
        ) {
            if let Some(ok) = verify_trusted_external_tool(Path::new(&p)) {
                return Some(ok);
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn detect_hklm_tool_path(keys: &[(&str, Option<&str>)], exe_name: &str) -> Option<String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ,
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

    for &(key, val) in keys {
        if let Some(raw) = read_reg_sz(HKEY_LOCAL_MACHINE, key, val) {
            let trimmed = raw.trim().trim_matches('"');
            let p = Path::new(trimmed);
            let cand = if p.is_dir() {
                p.join(exe_name)
            } else if let Some(parent) = p.parent() {
                parent.join(exe_name)
            } else {
                continue;
            };
            if cand.exists() {
                return Some(cand.to_string_lossy().to_string());
            }
        }
    }
    None
}

pub fn detect_external_7zip() -> Option<String> {
    for root in program_files_roots() {
        let cand = root.join("7-Zip").join("7z.exe");
        if let Some(ok) = verify_trusted_external_tool(&cand) {
            return Some(ok);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(p) = detect_hklm_tool_path(
            &[
                (r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\7zFM.exe", Some("Path")),
                (r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\7zFM.exe", None),
                (r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\7z.exe", None),
                (r"SOFTWARE\7-Zip", Some("Path")),
            ],
            "7z.exe",
        ) {
            if let Some(ok) = verify_trusted_external_tool(Path::new(&p)) {
                return Some(ok);
            }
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
        assert_eq!(recovered.theme, "night");
        assert_eq!(recovered.font, "Century Gothic");

        let _ = fs::remove_dir_all(&dir);
    }
}
