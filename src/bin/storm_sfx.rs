#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};

const MAX_ENTRIES: usize = 250_000;
const MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024 * 1024;
const MAX_SINGLE_FILE: u64 = 16 * 1024 * 1024 * 1024;
const MAX_RATIO: u64 = 200;

const CP437_HIGH: [char; 128] = [
    '\u{00C7}', '\u{00FC}', '\u{00E9}', '\u{00E2}', '\u{00E4}', '\u{00E0}', '\u{00E5}', '\u{00E7}',
    '\u{00EA}', '\u{00EB}', '\u{00E8}', '\u{00EF}', '\u{00EE}', '\u{00EC}', '\u{00C4}', '\u{00C5}',
    '\u{00C9}', '\u{00E6}', '\u{00C6}', '\u{00F4}', '\u{00F6}', '\u{00F2}', '\u{00FB}', '\u{00F9}',
    '\u{00FF}', '\u{00D6}', '\u{00DC}', '\u{00A2}', '\u{00A3}', '\u{00A5}', '\u{20A7}', '\u{0192}',
    '\u{00E1}', '\u{00ED}', '\u{00F3}', '\u{00FA}', '\u{00F1}', '\u{00D1}', '\u{00AA}', '\u{00BA}',
    '\u{00BF}', '\u{2310}', '\u{00AC}', '\u{00BD}', '\u{00BC}', '\u{00A1}', '\u{00AB}', '\u{00BB}',
    '\u{2591}', '\u{2592}', '\u{2593}', '\u{2502}', '\u{2524}', '\u{2561}', '\u{2562}', '\u{2556}',
    '\u{2555}', '\u{2563}', '\u{2551}', '\u{2557}', '\u{255D}', '\u{255C}', '\u{255B}', '\u{2510}',
    '\u{2514}', '\u{2534}', '\u{252C}', '\u{251C}', '\u{2500}', '\u{253C}', '\u{255E}', '\u{255F}',
    '\u{255A}', '\u{2554}', '\u{2569}', '\u{2566}', '\u{2560}', '\u{2550}', '\u{256C}', '\u{2567}',
    '\u{2568}', '\u{2564}', '\u{2565}', '\u{2559}', '\u{2558}', '\u{2552}', '\u{2553}', '\u{256B}',
    '\u{256A}', '\u{2518}', '\u{250C}', '\u{2588}', '\u{2584}', '\u{258C}', '\u{2590}', '\u{2580}',
    '\u{03B1}', '\u{00DF}', '\u{0393}', '\u{03C0}', '\u{03A3}', '\u{03C3}', '\u{00B5}', '\u{03C4}',
    '\u{03A6}', '\u{0398}', '\u{03A9}', '\u{03B4}', '\u{221E}', '\u{03C6}', '\u{03B5}', '\u{2229}',
    '\u{2261}', '\u{00B1}', '\u{2265}', '\u{2264}', '\u{2320}', '\u{2321}', '\u{00F7}', '\u{2248}',
    '\u{00B0}', '\u{2219}', '\u{00B7}', '\u{221A}', '\u{207F}', '\u{00B2}', '\u{25A0}', '\u{00A0}',
];

fn read_u16_le(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
fn read_u32_le(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}
fn read_u64_le(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        b[off], b[off + 1], b[off + 2], b[off + 3],
        b[off + 4], b[off + 5], b[off + 6], b[off + 7],
    ])
}

fn decode_cp437(raw: &[u8]) -> String {
    raw.iter()
        .map(|&b| if b < 0x80 { b as char } else { CP437_HIGH[(b - 0x80) as usize] })
        .collect()
}

fn decode_sfx_filename(raw: &[u8], utf8_flag: bool) -> String {
    if utf8_flag || raw.is_ascii() {
        return String::from_utf8_lossy(raw).into_owned();
    }
    if let Ok(s) = std::str::from_utf8(raw) {
        return s.to_string();
    }
    let (cp866_str, _, _) = encoding_rs::IBM866.decode(raw);
    let mut non_ascii = 0usize;
    let mut cyr_bytes = 0usize;
    for &b in raw {
        if b >= 0x80 {
            non_ascii += 1;
            if (0x80..=0xAF).contains(&b) || (0xE0..=0xF1).contains(&b) {
                cyr_bytes += 1;
            }
        }
    }
    let has_box = cp866_str.chars().any(|c| ('\u{2500}'..='\u{259F}').contains(&c));
    if !has_box && non_ascii > 0 && cyr_bytes * 4 >= non_ascii * 3 {
        cp866_str.into_owned()
    } else {
        decode_cp437(raw)
    }
}

fn is_os_junk_entry(raw: &str) -> bool {
    let norm = raw.replace('\\', "/");
    let trimmed = norm.trim_matches('/');
    if trimmed.is_empty() {
        return false;
    }
    if trimmed
        .split('/')
        .any(|seg| seg.eq_ignore_ascii_case("__MACOSX"))
    {
        return true;
    }
    let base = trimmed.rsplit('/').next().unwrap_or("");
    base.eq_ignore_ascii_case(".DS_Store")
        || base.eq_ignore_ascii_case("Thumbs.db")
        || base.eq_ignore_ascii_case("desktop.ini")
        || base.starts_with("._")
}

fn is_windows_reserved_name(seg: &str) -> bool {
    let trimmed = seg.trim_end_matches(|c| c == '.' || c == ' ');
    let stem = trimmed.split('.').next().unwrap_or("").to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
            | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
            | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
    )
}

#[cfg(target_os = "windows")]
fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

#[cfg(not(target_os = "windows"))]
fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

fn validate_rel_path(raw: &str) -> Result<PathBuf, String> {
    let cleaned = raw.replace('\\', "/");
    let trimmed = cleaned.trim_end_matches('/');
    if trimmed.is_empty() || cleaned.starts_with('/') {
        return Err(format!("Unsafe empty or rooted SFX path rejected: {raw}"));
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(format!("Drive prefix rejected in SFX path: {raw}"));
    }
    for ch in trimmed.chars() {
        if matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\0'..='\x1f') {
            return Err(format!("Forbidden character rejected in SFX path: {raw}"));
        }
    }

    let mut out = PathBuf::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                let sanitized = s.trim_end_matches(|c| c == '.' || c == ' ');
                if sanitized.is_empty()
                    || sanitized == "."
                    || sanitized == ".."
                    || s == "."
                    || s == ".."
                    || is_windows_reserved_name(sanitized)
                {
                    return Err(format!("Unsafe SFX path segment rejected: {raw}"));
                }
                out.push(sanitized);
            }
            _ => return Err(format!("Unsafe SFX path component rejected: {raw}")),
        }
    }
    if out.as_os_str().is_empty() {
        return Err(format!("Empty SFX path rejected: {raw}"));
    }
    Ok(out)
}

fn safe_join_contained(dest_canon: &Path, raw: &str) -> Result<PathBuf, String> {
    let rel = validate_rel_path(raw)?;
    let mut cur = dest_canon.to_path_buf();
    for comp in rel.components() {
        cur.push(comp);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if is_reparse_or_symlink(&meta) {
                    return Err(format!("Symlink/reparse point rejected at: {}", cur.display()));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Metadata error at {}: {e}", cur.display())),
        }
    }
    let mut probe = cur.as_path();
    while let Some(parent) = probe.parent() {
        if parent.exists() {
            let parent_canon = fs::canonicalize(parent)
                .map_err(|e| format!("Failed canonicalizing {}: {e}", parent.display()))?;
            if !parent_canon.starts_with(dest_canon) {
                return Err(format!("SFX path escapes extraction directory: {raw}"));
            }
            break;
        }
        probe = parent;
    }
    Ok(cur)
}

fn unique_collision_safe_path(path: &Path) -> PathBuf {
    if fs::symlink_metadata(path).is_err() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("extracted");
    for idx in 2..=100_000usize {
        let cand = parent.join(format!("{name} ({idx})"));
        if fs::symlink_metadata(&cand).is_err() {
            return cand;
        }
    }
    path.to_path_buf()
}

fn strip_collision_suffix(leaf: &str) -> &str {
    if let Some(open) = leaf.rfind(" (") {
        if leaf.ends_with(')') {
            let digits = &leaf[open + 2..leaf.len() - 1];
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                return &leaf[..open];
            }
        }
    }
    leaf
}

fn strip_root_prefix<'a>(entry: &'a str, prefix: Option<&str>) -> &'a str {
    let trimmed = entry.trim_start_matches(['/', '\\']);
    let Some(pref) = prefix else {
        return trimmed;
    };
    if let Some(idx) = trimmed.find(['/', '\\']) {
        let first = &trimmed[..idx];
        if first.eq_ignore_ascii_case(pref) || first.to_lowercase() == pref.to_lowercase() {
            return trimmed[idx + 1..].trim_start_matches(['/', '\\']);
        }
    } else if trimmed.eq_ignore_ascii_case(pref) || trimmed.to_lowercase() == pref.to_lowercase() {
        return "";
    }
    trimmed
}

struct SfxCdEntry {
    name: String,
    is_dir: bool,
    method: u16,
    expected_crc: u32,
    comp_sz: u64,
    uncomp_sz: u64,
    local_off: u64,
}

fn extract_self_zip(data: &[u8], dest: &Path) -> Result<(usize, u64), String> {
    if data.len() < 22 {
        return Err("Archive trailer missing".to_string());
    }
    let search_start = data.len().saturating_sub(65557);
    let mut eocd_pos = None;
    for i in (search_start..=data.len() - 22).rev() {
        if &data[i..i + 4] == b"PK\x05\x06" {
            let clen = read_u16_le(data, i + 20) as usize;
            if i + 22 + clen <= data.len() {
                eocd_pos = Some(i);
                break;
            }
        }
    }
    let eocd = eocd_pos.ok_or_else(|| "No embedded ZIP archive found".to_string())?;
    let mut cd_total_entries = read_u16_le(data, eocd + 10) as u64;
    let mut cd_size = read_u32_le(data, eocd + 12) as u64;
    let mut cd_offset = read_u32_le(data, eocd + 16) as u64;

    if eocd >= 20 && &data[eocd - 20..eocd - 16] == b"PK\x06\x07" {
        if let Ok(e64) = usize::try_from(read_u64_le(data, eocd - 12)) {
            if e64.checked_add(56).map(|end| end <= data.len()).unwrap_or(false)
                && &data[e64..e64 + 4] == b"PK\x06\x06"
            {
                cd_total_entries = read_u64_le(data, e64 + 32);
                cd_size = read_u64_le(data, e64 + 40);
                cd_offset = read_u64_le(data, e64 + 48);
            }
        }
    }

    if cd_total_entries > MAX_ENTRIES as u64 {
        return Err(format!(
            "SFX archive exceeds maximum entry limit ({cd_total_entries} > {MAX_ENTRIES})"
        ));
    }
    let cd_start = usize::try_from(cd_offset).map_err(|_| "SFX Central Directory offset overflow".to_string())?;
    let cd_sz_usize = usize::try_from(cd_size).map_err(|_| "SFX Central Directory size overflow".to_string())?;
    let end = cd_start
        .checked_add(cd_sz_usize)
        .ok_or_else(|| "SFX Central Directory bounds overflow".to_string())?;
    if end > data.len() || end > eocd {
        return Err("Truncated SFX Central Directory".to_string());
    }

    let mut pos = cd_start;
    let mut parsed: Vec<SfxCdEntry> = Vec::with_capacity((cd_total_entries as usize).min(4096));
    let mut planned_total_bytes = 0u64;

    while pos < end {
        if pos.checked_add(46).map(|e| e > end).unwrap_or(true) || &data[pos..pos + 4] != b"PK\x01\x02" {
            return Err("Corrupt or truncated SFX Central Directory entry".to_string());
        }
        if parsed.len() >= MAX_ENTRIES {
            return Err(format!("SFX archive exceeds {MAX_ENTRIES} entries"));
        }
        let gpbf = read_u16_le(data, pos + 8);
        let method = read_u16_le(data, pos + 10);
        let expected_crc = read_u32_le(data, pos + 16);
        let mut comp_sz = read_u32_le(data, pos + 20) as u64;
        let mut uncomp_sz = read_u32_le(data, pos + 24) as u64;
        let nlen = read_u16_le(data, pos + 28) as usize;
        let elen = read_u16_le(data, pos + 30) as usize;
        let clen = read_u16_le(data, pos + 32) as usize;
        let ext_attr = read_u32_le(data, pos + 38);
        let mut local_off = read_u32_le(data, pos + 42) as u64;

        let name_s = pos + 46;
        let name_e = name_s.checked_add(nlen).ok_or_else(|| "Corrupt SFX name length".to_string())?;
        let ex_e = name_e.checked_add(elen).ok_or_else(|| "Corrupt SFX extra length".to_string())?;
        let rec_end = ex_e.checked_add(clen).ok_or_else(|| "Corrupt SFX comment length".to_string())?;
        if rec_end > end {
            return Err("Truncated SFX Central Directory entry".to_string());
        }

        let name = decode_sfx_filename(&data[name_s..name_e], (gpbf & 0x0800) != 0);
        if (gpbf & 1) != 0 || method == 99 {
            return Err(format!("Encrypted SFX entries are not supported: {name}"));
        }
        if ((ext_attr >> 16) & 0o170000) == 0o120000 {
            return Err(format!("Symlink entry rejected in SFX archive: {name}"));
        }

        let mut ex = name_e;
        while ex.checked_add(4).map(|x| x <= ex_e).unwrap_or(false) {
            let tag = read_u16_le(data, ex);
            let sz = read_u16_le(data, ex + 2) as usize;
            let body_e = ex.saturating_add(4).saturating_add(sz).min(ex_e);
            if tag == 0x0001 {
                let mut fp = ex + 4;
                if uncomp_sz == 0xFFFF_FFFF && fp + 8 <= body_e { uncomp_sz = read_u64_le(data, fp); fp += 8; }
                if comp_sz == 0xFFFF_FFFF && fp + 8 <= body_e { comp_sz = read_u64_le(data, fp); fp += 8; }
                if local_off == 0xFFFF_FFFF && fp + 8 <= body_e { local_off = read_u64_le(data, fp); }
            }
            ex = body_e;
        }
        pos = rec_end;

        if uncomp_sz > MAX_SINGLE_FILE {
            return Err(format!("Entry exceeds 16 GiB SFX single-file limit: {name}"));
        }
        if uncomp_sz > 10 * 1024 * 1024 && (comp_sz == 0 || uncomp_sz / comp_sz > MAX_RATIO) {
            return Err(format!("Zip-bomb compression ratio rejected for {name}"));
        }
        planned_total_bytes = planned_total_bytes
            .checked_add(uncomp_sz)
            .ok_or_else(|| "Total SFX uncompressed size overflow".to_string())?;
        if planned_total_bytes > MAX_TOTAL_BYTES {
            return Err("SFX archive exceeds 64 GiB total uncompressed limit".to_string());
        }

        let is_dir = name.ends_with('/') || name.ends_with('\\');
        parsed.push(SfxCdEntry {
            name,
            is_dir,
            method,
            expected_crc,
            comp_sz,
            uncomp_sz,
            local_off,
        });
    }

    if parsed.len() as u64 != cd_total_entries {
        return Err(format!(
            "Truncated SFX Central Directory: expected {cd_total_entries} entries, got {}",
            parsed.len()
        ));
    }

    // Pre-scan non-junk entries to unwrap matching single root dir (avoid <stem>/<stem>/)
    let mut roots: HashMap<String, String> = HashMap::new();
    let mut any_nested = false;
    for entry in &parsed {
        if is_os_junk_entry(&entry.name) {
            continue;
        }
        let norm = entry.name.replace('\\', "/");
        let trimmed = norm.trim_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        if entry.is_dir || trimmed.contains('/') {
            any_nested = true;
        }
        if let Some(first) = trimmed.split('/').next() {
            if !first.is_empty() {
                roots.entry(first.to_lowercase()).or_insert_with(|| first.to_string());
            }
        }
    }

    let strip_prefix: Option<String> = if any_nested && roots.len() == 1 {
        let (root_lower, root_orig) = roots.into_iter().next().unwrap();
        let dest_leaf = dest
            .file_name()
            .and_then(|n| n.to_str())
            .map(strip_collision_suffix)
            .unwrap_or("");
        if !dest_leaf.is_empty() && dest_leaf.to_lowercase() == root_lower {
            Some(root_orig)
        } else {
            None
        }
    } else {
        None
    };

    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let dest_canon = fs::canonicalize(dest).map_err(|e| format!("Invalid destination {}: {e}", dest.display()))?;
    if let Ok(meta) = fs::symlink_metadata(&dest_canon) {
        if is_reparse_or_symlink(&meta) {
            return Err("Extraction destination cannot be a symlink/reparse point".to_string());
        }
    }

    let mut files = 0usize;
    let mut total_bytes = 0u64;

    for entry in &parsed {
        if is_os_junk_entry(&entry.name) {
            continue;
        }
        let rel_str = strip_root_prefix(&entry.name, strip_prefix.as_deref());
        if rel_str.is_empty() && strip_prefix.is_some() {
            continue;
        }
        let target = safe_join_contained(&dest_canon, rel_str)?;

        if entry.is_dir {
            fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            continue;
        }

        let lo = usize::try_from(entry.local_off)
            .map_err(|_| format!("Invalid local offset for {}", entry.name))?;
        let lo_hdr_end = lo
            .checked_add(30)
            .ok_or_else(|| format!("Local header overflow for {}", entry.name))?;
        if lo_hdr_end > data.len() || &data[lo..lo + 4] != b"PK\x03\x04" {
            return Err(format!("Corrupt local header for {}", entry.name));
        }
        let ln = read_u16_le(data, lo + 26) as usize;
        let le = read_u16_le(data, lo + 28) as usize;
        let pay_s = lo_hdr_end
            .checked_add(ln)
            .and_then(|v| v.checked_add(le))
            .ok_or_else(|| format!("Payload start overflow for {}", entry.name))?;
        let csz = usize::try_from(entry.comp_sz)
            .map_err(|_| format!("Invalid packed size for {}", entry.name))?;
        let pay_e = pay_s
            .checked_add(csz)
            .ok_or_else(|| format!("Payload end overflow for {}", entry.name))?;
        if pay_e > data.len() {
            return Err(format!("Truncated payload for {}", entry.name));
        }
        let payload = &data[pay_s..pay_e];

        if let Some(p) = target.parent() {
            fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let write_res: Result<(u64, u32), String> = (|| {
            let mut out = BufWriter::with_capacity(1024 * 1024, File::create(&target).map_err(|e| e.to_string())?);
            let mut hasher = crc32fast::Hasher::new();
            let mut written = 0u64;
            let mut copy_checked = |reader: &mut dyn Read| -> Result<(), String> {
                let mut buf = [0u8; 65536];
                loop {
                    let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
                    if n == 0 {
                        break;
                    }
                    written = written.saturating_add(n as u64);
                    if written > entry.uncomp_sz || written > MAX_SINGLE_FILE {
                        return Err(format!("Decompressed size exceeds limit for {}", entry.name));
                    }
                    hasher.update(&buf[..n]);
                    out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                }
                Ok(())
            };
            match entry.method {
                0 => {
                    if payload.len() as u64 != entry.uncomp_sz {
                        return Err(format!("Stored size mismatch for {}", entry.name));
                    }
                    hasher.update(payload);
                    out.write_all(payload).map_err(|e| e.to_string())?;
                    written = payload.len() as u64;
                }
                8 => {
                    let mut dec = flate2::read::DeflateDecoder::new(payload).take(entry.uncomp_sz.saturating_add(1));
                    copy_checked(&mut dec)?;
                }
                93 => {
                    let mut dec = zstd::stream::read::Decoder::new(payload)
                        .map_err(|e| e.to_string())?
                        .take(entry.uncomp_sz.saturating_add(1));
                    copy_checked(&mut dec)?;
                }
                other => return Err(format!("Unsupported SFX codec {other} for {}", entry.name)),
            }
            out.flush().map_err(|e| e.to_string())?;
            if written != entry.uncomp_sz {
                return Err(format!(
                    "Size mismatch for {}: expected {}, got {written}",
                    entry.name, entry.uncomp_sz
                ));
            }
            let got_crc = hasher.finalize();
            if got_crc != entry.expected_crc {
                return Err(format!(
                    "CRC32 mismatch for {}: {got_crc:08X} != {:08X}",
                    entry.name, entry.expected_crc
                ));
            }
            Ok((written, got_crc))
        })();
        match write_res {
            Ok((written, _)) => {
                total_bytes = total_bytes
                    .checked_add(written)
                    .ok_or_else(|| "Total extracted size overflow".to_string())?;
                if total_bytes > MAX_TOTAL_BYTES {
                    let _ = fs::remove_file(&target);
                    return Err("Extracted data exceeds 64 GiB SFX limit".to_string());
                }
                files += 1;
            }
            Err(e) => {
                let _ = fs::remove_file(&target);
                return Err(e);
            }
        }
    }
    Ok((files, total_bytes))
}

#[cfg(target_os = "windows")]
fn show_msg(title: &str, text: &str, is_err: bool) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK};
    let t: Vec<u16> = OsStr::new(title).encode_wide().chain(std::iter::once(0)).collect();
    let m: Vec<u16> = OsStr::new(text).encode_wide().chain(std::iter::once(0)).collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            m.as_ptr(),
            t.as_ptr(),
            MB_OK | if is_err { MB_ICONERROR } else { MB_ICONINFORMATION },
        );
    }
}

#[cfg(not(target_os = "windows"))]
fn show_msg(_title: &str, _text: &str, _is_err: bool) {}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let silent = args.iter().any(|a| a == "--silent" || a == "-y");
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            if !silent { show_msg("STORM ARCHIVATOR SFX", &e.to_string(), true); }
            std::process::exit(1);
        }
    };
    let stem = exe.file_stem().and_then(|s| s.to_str()).unwrap_or("extracted");
    let dest = if let Some(pos) = args.iter().position(|a| a == "-o" || a == "--out") {
        args.get(pos + 1)
            .map(PathBuf::from)
            .unwrap_or_else(|| unique_collision_safe_path(&exe.parent().unwrap_or(Path::new(".")).join(stem)))
    } else {
        unique_collision_safe_path(&exe.parent().unwrap_or(Path::new(".")).join(stem))
    };

    let file = match File::open(&exe) {
        Ok(f) => f,
        Err(e) => {
            if !silent { show_msg("STORM ARCHIVATOR SFX", &e.to_string(), true); }
            std::process::exit(1);
        }
    };
    let mmap = match unsafe { memmap2::Mmap::map(&file) } {
        Ok(m) => m,
        Err(e) => {
            if !silent { show_msg("STORM ARCHIVATOR SFX", &e.to_string(), true); }
            std::process::exit(1);
        }
    };

    match extract_self_zip(&mmap, &dest) {
        Ok((files, bytes)) => {
            if !silent {
                let mb = bytes as f64 / (1024.0 * 1024.0);
                show_msg(
                    "STORM ARCHIVATOR SFX",
                    &format!("Extracted {files} files ({mb:.2} MB) to:\n{}", dest.display()),
                    false,
                );
            }
        }
        Err(e) => {
            if !silent { show_msg("STORM ARCHIVATOR SFX", &e, true); }
            std::process::exit(1);
        }
    }
}
