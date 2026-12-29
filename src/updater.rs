use std::cmp::Ordering;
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
const MAX_UPDATE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_UPDATE_REDIRECTS: usize = 5;

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PreId {
    Num(u64),
    Str(String),
}

impl Ord for PreId {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (PreId::Num(a), PreId::Num(b)) => a.cmp(b),
            (PreId::Num(_), PreId::Str(_)) => Ordering::Less,
            (PreId::Str(_), PreId::Num(_)) => Ordering::Greater,
            (PreId::Str(a), PreId::Str(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
    pre: Vec<PreId>,
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch)) {
            Ordering::Equal => match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (a, b) in self.pre.iter().zip(other.pre.iter()) {
                        let c = a.cmp(b);
                        if c != Ordering::Equal {
                            return c;
                        }
                    }
                    self.pre.len().cmp(&other.pre.len())
                }
            },
            ord => ord,
        }
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub fn parse_semver(raw: &str) -> Option<SemVer> {
    let cleaned = raw.trim().trim_start_matches('v').trim_start_matches('V');
    let without_build = cleaned.split('+').next().unwrap_or(cleaned).trim();
    let (core, pre_raw) = match without_build.split_once('-') {
        Some((c, p)) => (c.trim(), Some(p.trim())),
        None => (without_build, None),
    };
    let mut parts = core.split('.').filter(|s| !s.is_empty());
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let mut pre = Vec::new();
    if let Some(pr) = pre_raw {
        if !pr.is_empty() {
            for seg in pr.split('.').filter(|s| !s.is_empty()) {
                if seg.bytes().all(|b| b.is_ascii_digit()) {
                    if let Ok(n) = seg.parse::<u64>() {
                        pre.push(PreId::Num(n));
                        continue;
                    }
                }
                pre.push(PreId::Str(seg.to_ascii_lowercase()));
            }
        }
    }
    Some(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

pub fn normalize_semver(raw: &str) -> Option<(u32, u32, u32)> {
    parse_semver(raw).map(|v| (v.major, v.minor, v.patch))
}

pub fn is_newer_version(remote: &str, current: &str) -> bool {
    match (parse_semver(remote), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

pub fn build_updater_http_client() -> reqwest::Client {
    let redirect_policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= MAX_UPDATE_REDIRECTS {
            return attempt.stop();
        }
        if is_allowed_download_url(attempt.url().as_str()) {
            attempt.follow()
        } else {
            attempt.error("Disallowed update redirect host")
        }
    });
    reqwest::Client::builder()
        .https_only(true)
        .min_tls_version(reqwest::tls::Version::TLS_1_2)
        .redirect(redirect_policy)
        .timeout(Duration::from_secs(15))
        .build()
        .expect("Failed to build updater HTTPS client")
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
            let sv = parse_semver(&s.latest_version);
            let gv = parse_semver(&g.latest_version);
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
            | "www.stormgamesworld.ru"
            | "github.com"
            | "api.github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
    )
}

fn is_hex_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn file_basename_ci(raw: &str, target_lower: &str) -> bool {
    let cleaned = raw
        .trim()
        .trim_start_matches('*')
        .trim_matches(|c| c == '"' || c == '\'' || c == '`');
    let base = cleaned.rsplit(['/', '\\']).next().unwrap_or(cleaned);
    base.eq_ignore_ascii_case(target_lower)
}

pub fn extract_expected_sha256(notes: &str, asset_name: &str) -> Option<String> {
    let target = asset_name.trim().to_ascii_lowercase();
    if target.is_empty() {
        return None;
    }
    for line in notes.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Standard sha256sum format: `<64-hex>  [*]<asset_name>`
        let mut ws = trimmed.split_whitespace();
        if let (Some(first), Some(second), None) = (ws.next(), ws.next(), ws.next()) {
            if is_hex_sha256(first) && file_basename_ci(second, &target) {
                return Some(first.to_ascii_lowercase());
            }
        }
        // Structured key-value formats: `<asset_name>: <64-hex>` or `SHA256(<asset_name>)= <64-hex>`
        if let Some((lhs, rhs)) = trimmed.split_once(':').or_else(|| trimmed.split_once('=')) {
            let lhs_clean = lhs
                .trim()
                .strip_prefix("SHA256(")
                .or_else(|| lhs.trim().strip_prefix("sha256("))
                .and_then(|s| s.strip_suffix(')'))
                .unwrap_or(lhs);
            let hash_tok = rhs.trim().trim_matches(|c| c == '"' || c == '\'' || c == '`');
            if is_hex_sha256(hash_tok) && file_basename_ci(lhs_clean, &target) {
                return Some(hash_tok.to_ascii_lowercase());
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn run_wintrust_verify(wide: &[u16], rev_checks: u32, prov_flags: u32) -> i32 {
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
    const WTD_CHOICE_FILE: u32 = 1;
    const WTD_STATEACTION_VERIFY: u32 = 1;
    const WTD_STATEACTION_CLOSE: u32 = 2;

    let mut action_id = Guid {
        data1: 0x00AA_C56B,
        data2: 0xCD44,
        data3: 0x11D0,
        data4: [0x8C, 0xC2, 0x00, 0xC0, 0x4F, 0xC2, 0x95, 0xEE],
    };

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
        fdwRevocationChecks: rev_checks,
        dwUnionChoice: WTD_CHOICE_FILE,
        pFile: &mut file_info,
        dwStateAction: WTD_STATEACTION_VERIFY,
        hWVTStateData: ptr::null_mut(),
        pwszURLReference: ptr::null(),
        dwProvFlags: prov_flags,
        dwUIContext: 0,
        pSignatureSettings: ptr::null_mut(),
    };

    let status = unsafe { WinVerifyTrust((-1isize) as *mut core::ffi::c_void, &mut action_id, &mut data as *mut _ as *mut _) };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    unsafe {
        let _ = WinVerifyTrust((-1isize) as *mut core::ffi::c_void, &mut action_id, &mut data as *mut _ as *mut _);
    }
    status
}

#[cfg(target_os = "windows")]
fn extract_authenticode_signer_rdn(wide: &[u16]) -> Option<String> {
    use std::ptr;
    use windows_sys::Win32::Security::Cryptography::{
        CertCloseStore, CertFreeCertificateContext, CertGetNameStringW,
        CertGetSubjectCertificateFromStore, CryptMsgClose, CryptMsgGetParam, CryptQueryObject,
        CERT_INFO, CERT_NAME_RDN_TYPE, CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
        CERT_QUERY_FORMAT_FLAG_BINARY, CERT_QUERY_OBJECT_FILE, CMSG_SIGNER_CERT_INFO_PARAM,
        HCERTSTORE, PKCS_7_ASN_ENCODING, X509_ASN_ENCODING,
    };

    let mut h_store: HCERTSTORE = ptr::null_mut();
    let mut h_msg: *mut core::ffi::c_void = ptr::null_mut();
    let ok = unsafe {
        CryptQueryObject(
            CERT_QUERY_OBJECT_FILE,
            wide.as_ptr() as *const _,
            CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
            CERT_QUERY_FORMAT_FLAG_BINARY,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut h_store,
            &mut h_msg,
            ptr::null_mut(),
        )
    };
    if ok == 0 || h_store.is_null() || h_msg.is_null() {
        if !h_msg.is_null() {
            unsafe { CryptMsgClose(h_msg) };
        }
        if !h_store.is_null() {
            unsafe { CertCloseStore(h_store, 0) };
        }
        return None;
    }

    let mut subject = None;
    let mut cb_data: u32 = 0;
    let got_len = unsafe {
        CryptMsgGetParam(
            h_msg,
            CMSG_SIGNER_CERT_INFO_PARAM,
            0,
            ptr::null_mut(),
            &mut cb_data,
        )
    };
    if got_len != 0 && cb_data as usize >= std::mem::size_of::<CERT_INFO>() {
        let mut buf = vec![0u8; cb_data as usize];
        let got_info = unsafe {
            CryptMsgGetParam(
                h_msg,
                CMSG_SIGNER_CERT_INFO_PARAM,
                0,
                buf.as_mut_ptr() as *mut _,
                &mut cb_data,
            )
        };
        if got_info != 0 {
            let p_cert_info = buf.as_ptr() as *const CERT_INFO;
            let p_cert = unsafe {
                CertGetSubjectCertificateFromStore(
                    h_store,
                    X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
                    p_cert_info,
                )
            };
            if !p_cert.is_null() {
                let mut name_buf = [0u16; 512];
                let chars = unsafe {
                    CertGetNameStringW(
                        p_cert,
                        CERT_NAME_RDN_TYPE,
                        0,
                        ptr::null(),
                        name_buf.as_mut_ptr(),
                        name_buf.len() as u32,
                    )
                };
                if chars > 1 {
                    subject = Some(String::from_utf16_lossy(&name_buf[..(chars as usize - 1)]));
                }
                unsafe { CertFreeCertificateContext(p_cert) };
            }
        }
    }

    unsafe {
        CryptMsgClose(h_msg);
        CertCloseStore(h_store, 0);
    }
    subject
}

/// Verify Windows Authenticode trust chain with strict certificate revocation check
/// (fail-closed) and return the signer RDN subject when present.
#[cfg(target_os = "windows")]
pub fn verify_authenticode_trust(path: &std::path::Path) -> anyhow::Result<Option<String>> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Security::WinTrust::{
        WTD_REVOCATION_CHECK_CHAIN, WTD_REVOKE_WHOLECHAIN,
    };

    let wide: Vec<u16> = OsStr::new(path).encode_wide().chain(std::iter::once(0)).collect();
    let status = run_wintrust_verify(&wide, WTD_REVOKE_WHOLECHAIN, WTD_REVOCATION_CHECK_CHAIN);
    if status != 0 {
        anyhow::bail!("Authenticode WinVerifyTrust verification failed (status=0x{:08X})", status as u32);
    }
    Ok(extract_authenticode_signer_rdn(&wide))
}

#[cfg(not(target_os = "windows"))]
pub fn verify_authenticode_trust(_path: &std::path::Path) -> anyhow::Result<Option<String>> {
    anyhow::bail!("Authenticode trust verification is unavailable on non-Windows platforms")
}

pub fn is_exact_storm_team_cn(rdn_subject: &str) -> bool {
    rdn_subject.split(',').any(|part| {
        if let Some((k, v)) = part.trim().split_once('=') {
            k.trim().eq_ignore_ascii_case("CN")
                && v.trim().trim_matches('"').eq_ignore_ascii_case("STORM TEAM")
        } else {
            false
        }
    })
}

#[cfg(target_os = "windows")]
pub fn verify_authenticode_signature(path: &std::path::Path) -> anyhow::Result<()> {
    let subject = verify_authenticode_trust(path)?
        .ok_or_else(|| anyhow::anyhow!("Authenticode signer certificate subject missing"))?;
    if !is_exact_storm_team_cn(&subject) {
        anyhow::bail!("Authenticode signer '{}' does not match CN=STORM TEAM", subject);
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
pub fn verify_authenticode_signature(_path: &std::path::Path) -> anyhow::Result<()> {
    anyhow::bail!("Authenticode signature verification is unavailable on non-Windows platforms")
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
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let upd_dir = std::env::temp_dir().join(format!("storm_upd_{}_{}", std::process::id(), nanos));
    std::fs::create_dir_all(&upd_dir)?;
    let dest = upd_dir.join(&fname);
    let resp = client.get(url).send().await?;
    if !is_allowed_download_url(resp.url().as_str()) {
        let _ = std::fs::remove_dir_all(&upd_dir);
        anyhow::bail!("Disallowed update redirect destination");
    }
    if !resp.status().is_success() {
        let _ = std::fs::remove_dir_all(&upd_dir);
        anyhow::bail!("Update download failed: HTTP {}", resp.status());
    }
    if let Some(cl) = resp.content_length() {
        if cl > MAX_UPDATE_BYTES {
            let _ = std::fs::remove_dir_all(&upd_dir);
            anyhow::bail!("Update installer exceeds maximum size limit (256 MB)");
        }
    }
    let mut stream = resp.bytes_stream();
    let mut out = match std::fs::OpenOptions::new().write(true).create_new(true).open(&dest) {
        Ok(f) => f,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&upd_dir);
            return Err(e.into());
        }
    };
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    let mut mz_head = [0u8; 2];
    let mut mz_len = 0usize;
    while let Some(chunk) = stream.next().await {
        let b = match chunk {
            Ok(bytes) => bytes,
            Err(e) => {
                drop(out);
                let _ = std::fs::remove_dir_all(&upd_dir);
                return Err(e.into());
            }
        };
        if total.saturating_add(b.len() as u64) > MAX_UPDATE_BYTES {
            drop(out);
            let _ = std::fs::remove_dir_all(&upd_dir);
            anyhow::bail!("Update installer exceeds maximum size limit (256 MB)");
        }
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
        let _ = std::fs::remove_dir_all(&upd_dir);
        anyhow::bail!("Downloaded file is not a valid Windows executable");
    }
    let actual = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>();
    if !actual.eq_ignore_ascii_case(&exp_hash) {
        let _ = std::fs::remove_dir_all(&upd_dir);
        anyhow::bail!("SHA-256 verification failed");
    }
    if let Err(e) = verify_authenticode_signature(&dest) {
        let _ = std::fs::remove_dir_all(&upd_dir);
        return Err(e);
    }
    Ok(dest)
}
