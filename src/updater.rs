use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use chrono::Utc;
use futures_util::StreamExt;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::models::UpdateInfo;

const SGW_LATEST_URL: &str =
    "https://stormgamesworld.ru/api/programs/releases?repo=STORM_ARCHIVATOR&latest=1";
const GITHUB_LATEST_URL: &str =
    "https://api.github.com/repos/ReiKatari/STORM_ARCHIVATOR/releases/latest";

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn normalize_semver(raw: &str) -> Option<(u32, u32, u32)> {
    let cleaned = raw.trim().trim_start_matches('v').trim_start_matches('V');
    let core = cleaned.split(['-', '+', ' ']).next().unwrap_or(cleaned).trim();
    let mut parts = core.split('.').filter(|s| !s.is_empty());
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    Some((major, minor, patch))
}

pub fn is_newer_version(remote: &str, current: &str) -> bool {
    match (normalize_semver(remote), normalize_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

fn find_setup_asset(assets: &[Value]) -> (String, String, u64) {
    let mut fallback = (String::new(), String::new(), 0u64);
    for a in assets {
        let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let url = a
            .get("browser_download_url")
            .or_else(|| a.get("download_url"))
            .or_else(|| a.get("url"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let size = a
            .get("size")
            .or_else(|| a.get("sizeBytes"))
            .or_else(|| a.get("size_bytes"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        if url.is_empty() || name.is_empty() {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if lower.ends_with("_setup.exe") || lower.ends_with("setup.exe") {
            return (name, url, size);
        }
        if fallback.0.is_empty() && lower.ends_with(".exe") {
            fallback = (name, url, size);
        }
    }
    fallback
}

fn parse_release_json(json: &Value, source: &str) -> Option<UpdateInfo> {
    let rel = json.get("release").unwrap_or(json);
    let tag = rel
        .get("tag_name")
        .or_else(|| rel.get("version"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V')
        .to_string();
    if tag.is_empty() {
        return None;
    }
    let current = current_version().to_string();
    let has_update = is_newer_version(&tag, &current);
    let title = rel
        .get("name")
        .or_else(|| rel.get("title"))
        .and_then(|v| v.as_str())
        .unwrap_or(&format!("STORM ARCHIVATOR {tag}"))
        .to_string();
    let notes = rel
        .get("body")
        .or_else(|| rel.get("notes"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let published_at = rel
        .get("published_at")
        .or_else(|| rel.get("createdAt"))
        .or_else(|| rel.get("created_at"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let default_url = if source == "github" {
        format!("https://github.com/ReiKatari/STORM_ARCHIVATOR/releases/tag/{tag}")
    } else {
        "https://stormgamesworld.ru/programs?repo=STORM_ARCHIVATOR".to_string()
    };
    let release_url = rel
        .get("html_url")
        .and_then(|v| v.as_str())
        .filter(|s| s.starts_with("https://"))
        .map(|s| if s.contains("0.0.0.0") { default_url.clone() } else { s.to_string() })
        .unwrap_or(default_url);
    let assets = rel.get("assets").and_then(|v| v.as_array()).map(|v| v.as_slice()).unwrap_or(&[]);
    let (asset_name, download_url, asset_size) = find_setup_asset(assets);

    let (sgw_download_url, sgw_asset_name, sgw_asset_size, sgw_release_url) = if source == "stormgamesworld" {
        (download_url.clone(), asset_name.clone(), asset_size, release_url.clone())
    } else {
        (String::new(), String::new(), 0, String::new())
    };
    let (github_download_url, github_asset_name, github_asset_size, github_release_url) = if source == "github" {
        (download_url.clone(), asset_name.clone(), asset_size, release_url.clone())
    } else {
        (String::new(), String::new(), 0, String::new())
    };

    Some(UpdateInfo {
        current_version: current,
        latest_version: tag,
        has_update,
        title,
        notes,
        download_url,
        source: source.to_string(),
        asset_name,
        checked_at: Utc::now().to_rfc3339(),
        published_at,
        asset_size,
        release_url,
        sgw_download_url,
        sgw_asset_name,
        sgw_asset_size,
        sgw_release_url,
        github_download_url,
        github_asset_name,
        github_asset_size,
        github_release_url,
        error: String::new(),
    })
}

async fn fetch_mirror(client: &reqwest::Client, url: &str, source: &str) -> Option<UpdateInfo> {
    let mut req = client
        .get(url)
        .timeout(Duration::from_secs(7))
        .header("User-Agent", format!("STORM-ARCHIVATOR/{}", current_version()));
    if source == "github" {
        req = req.header("Accept", "application/vnd.github+json");
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json = resp.json::<Value>().await.ok()?;
    parse_release_json(&json, source)
}

pub async fn check_for_updates(client: &reqwest::Client) -> UpdateInfo {
    let cur = current_version().to_string();
    let (sgw_opt, gh_opt) = tokio::join!(
        fetch_mirror(client, SGW_LATEST_URL, "stormgamesworld"),
        fetch_mirror(client, GITHUB_LATEST_URL, "github")
    );

    let mut chosen = match (sgw_opt.as_ref(), gh_opt.as_ref()) {
        (Some(s), Some(g)) => {
            let sv = normalize_semver(&s.latest_version).unwrap_or((0, 0, 0));
            let gv = normalize_semver(&g.latest_version).unwrap_or((0, 0, 0));
            if gv > sv { g.clone() } else { s.clone() }
        }
        (Some(s), None) => s.clone(),
        (None, Some(g)) => g.clone(),
        (None, None) => {
            return UpdateInfo {
                current_version: cur.clone(),
                latest_version: cur,
                has_update: false,
                title: String::new(),
                notes: String::new(),
                download_url: String::new(),
                source: "offline".to_string(),
                asset_name: String::new(),
                checked_at: Utc::now().to_rfc3339(),
                published_at: String::new(),
                asset_size: 0,
                release_url: String::new(),
                sgw_download_url: String::new(),
                sgw_asset_name: String::new(),
                sgw_asset_size: 0,
                sgw_release_url: String::new(),
                github_download_url: String::new(),
                github_asset_name: String::new(),
                github_asset_size: 0,
                github_release_url: String::new(),
                error: "ERR_OFFLINE".to_string(),
            };
        }
    };

    if let Some(s) = sgw_opt {
        chosen.sgw_download_url = s.download_url;
        chosen.sgw_asset_name = s.asset_name;
        chosen.sgw_asset_size = s.asset_size;
        chosen.sgw_release_url = s.release_url;
    }
    if let Some(g) = gh_opt {
        chosen.github_download_url = g.download_url;
        chosen.github_asset_name = g.asset_name;
        chosen.github_asset_size = g.asset_size;
        chosen.github_release_url = g.release_url;
    }
    chosen
}

pub fn is_allowed_download_url(raw_url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw_url.trim()) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str().map(|h| h.to_ascii_lowercase()) else {
        return false;
    };
    matches!(
        host.as_str(),
        "stormgamesworld.ru"
            | "github.com"
            | "api.github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
    )
}

pub fn extract_expected_sha256(notes: &str, asset_name: &str) -> Option<String> {
    let target = asset_name.to_ascii_lowercase();
    for line in notes.lines() {
        let lower = line.to_ascii_lowercase();
        if !target.is_empty() && !lower.contains(&target) {
            continue;
        }
        for tok in line.split(|c: char| !c.is_ascii_hexdigit()) {
            if tok.len() == 64 {
                return Some(tok.to_ascii_lowercase());
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
pub fn verify_authenticode_signature(path: &std::path::Path) -> anyhow::Result<()> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    #[allow(non_snake_case)]
    struct WinTrustFileInfo {
        cbStruct: u32,
        pcwszFilePath: *const u16,
        hFile: *mut core::ffi::c_void,
        pgKnownSubject: *const Guid,
    }

    #[repr(C)]
    #[allow(non_snake_case)]
    struct WinTrustData {
        cbStruct: u32,
        pPolicyCallbackData: *mut core::ffi::c_void,
        pSIPClientData: *mut core::ffi::c_void,
        dwUIChoice: u32,
        fdwRevocationChecks: u32,
        dwUnionChoice: u32,
        pFile: *mut WinTrustFileInfo,
        dwStateAction: u32,
        hWVTStateData: *mut core::ffi::c_void,
        pwszURLReference: *const u16,
        dwProvFlags: u32,
        dwUIContext: u32,
        pSignatureSettings: *mut core::ffi::c_void,
    }

    #[link(name = "wintrust")]
    extern "system" {
        fn WinVerifyTrust(
            hwnd: *mut core::ffi::c_void,
            pgActionID: *mut Guid,
            pWVTData: *mut core::ffi::c_void,
        ) -> i32;
    }

    const WTD_UI_NONE: u32 = 2;
    const WTD_REVOKE_NONE: u32 = 0;
    const WTD_CHOICE_FILE: u32 = 1;
    const WTD_STATEACTION_VERIFY: u32 = 1;
    const WTD_STATEACTION_CLOSE: u32 = 2;
    const WTD_REVOCATION_CHECK_NONE: u32 = 0x10;

    let mut action_id = Guid {
        data1: 0x00AA_C56B,
        data2: 0xCD44,
        data3: 0x11D0,
        data4: [0x8C, 0xC2, 0x00, 0xC0, 0x4F, 0xC2, 0x95, 0xEE],
    };

    let wide: Vec<u16> = OsStr::new(path).encode_wide().chain(std::iter::once(0)).collect();
    let mut file_info = WinTrustFileInfo {
        cbStruct: std::mem::size_of::<WinTrustFileInfo>() as u32,
        pcwszFilePath: wide.as_ptr(),
        hFile: ptr::null_mut(),
        pgKnownSubject: ptr::null(),
    };
    let mut data = WinTrustData {
        cbStruct: std::mem::size_of::<WinTrustData>() as u32,
        pPolicyCallbackData: ptr::null_mut(),
        pSIPClientData: ptr::null_mut(),
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        pFile: &mut file_info,
        dwStateAction: WTD_STATEACTION_VERIFY,
        hWVTStateData: ptr::null_mut(),
        pwszURLReference: ptr::null(),
        dwProvFlags: WTD_REVOCATION_CHECK_NONE,
        dwUIContext: 0,
        pSignatureSettings: ptr::null_mut(),
    };

    let status = unsafe { WinVerifyTrust((-1isize) as *mut core::ffi::c_void, &mut action_id, &mut data as *mut _ as *mut _) };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    unsafe {
        let _ = WinVerifyTrust((-1isize) as *mut core::ffi::c_void, &mut action_id, &mut data as *mut _ as *mut _);
    }
    if status != 0 {
        anyhow::bail!("Authenticode WinVerifyTrust verification failed (status=0x{:08X})", status as u32);
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
pub fn verify_authenticode_signature(_path: &Path) -> anyhow::Result<()> {
    Ok(())
}

pub async fn download_and_verify_installer(
    client: &reqwest::Client,
    url: &str,
    asset_name: &str,
    expected_sha256: Option<String>,
) -> anyhow::Result<PathBuf> {
    if !is_allowed_download_url(url) {
        anyhow::bail!("Disallowed update download host");
    }
    let exp_hash = expected_sha256
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| anyhow::anyhow!("Update verification failed: missing server SHA-256 checksum"))?;

    let safe_name: String = asset_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-' || *c == '.')
        .collect();
    let fname = if safe_name.is_empty() {
        "STORM_ARCHIVATOR_Update_Setup.exe".to_string()
    } else {
        safe_name
    };
    let dest = std::env::temp_dir().join(fname);
    let resp = client.get(url).send().await?;
    if !resp.status().is_success() {
        anyhow::bail!("Update download failed: HTTP {}", resp.status());
    }
    let mut stream = resp.bytes_stream();
    let mut out = std::fs::File::create(&dest)?;
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    let mut mz_head = [0u8; 2];
    let mut mz_len = 0usize;
    while let Some(chunk) = stream.next().await {
        let b = chunk?;
        if mz_len < 2 {
            let take = (2 - mz_len).min(b.len());
            mz_head[mz_len..mz_len + take].copy_from_slice(&b[..take]);
            mz_len += take;
        }
        hasher.update(&b);
        out.write_all(&b)?;
        total += b.len() as u64;
    }
    out.flush()?;
    drop(out);

    if total < 64 || mz_len < 2 || &mz_head != b"MZ" {
        let _ = std::fs::remove_file(&dest);
        anyhow::bail!("Downloaded file is not a valid Windows executable");
    }
    let actual = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>();
    if !actual.eq_ignore_ascii_case(&exp_hash) {
        let _ = std::fs::remove_file(&dest);
        anyhow::bail!("SHA-256 verification failed");
    }
    if let Err(e) = verify_authenticode_signature(&dest) {
        let _ = std::fs::remove_file(&dest);
        return Err(e);
    }
    Ok(dest)
}
