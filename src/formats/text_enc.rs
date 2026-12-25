use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::Path;

use anyhow::{anyhow, Result};

use crate::engine::security::safe_join_extract;
use crate::models::{ArchiveEntry, ArchiveInfo};

/// Decode UUencoded / XXencoded / Base64-wrapped text archives (`.uu`, `.uue`, `.xxe`, `.b64`).
fn is_xx_encoded(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| s.eq_ignore_ascii_case("xxe"))
        .unwrap_or(false)
}

fn xx_val(b: u8) -> u8 {
    const TABLE: &[u8] = b"+-0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    TABLE.iter().position(|&c| c == b).unwrap_or(0) as u8
}

pub fn list_uue(path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let content = fs::read_to_string(path).unwrap_or_default();
    let is_xx = is_xx_encoded(path);
    let mut entries = Vec::new();
    let mut idx = 0usize;
    for line in content.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("begin ").or_else(|| t.strip_prefix("begin-base64 ")) {
            let parts: Vec<&str> = rest.splitn(2, ' ').collect();
            if parts.len() == 2 {
                let name = parts[1].trim().to_string();
                entries.push(ArchiveEntry {
                    index: idx,
                    path: name.clone(),
                    raw_name_b64: String::new(),
                    name,
                    is_dir: false,
                    size: file_size,
                    packed_size: file_size,
                    ratio: 100.0,
                    method: if t.starts_with("begin-base64") { "Base64" } else if is_xx { "XXencode" } else { "UUencode" }.to_string(),
                    modified: String::new(),
                    crc32: 0,
                    encrypted: false,
                    comment: String::new(),
                    attributes: 0,
                });
                idx += 1;
            }
        }
    }
    let count = entries.len();
    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: if is_xx { "xxe" } else { "uue" }.to_string(),
        format_display: "UU / XX / B64".to_string(),
        file_size,
        total_uncompressed: file_size,
        total_packed: file_size,
        ratio: 100.0,
        entry_count: count,
        file_count: count,
        dir_count: 0,
        comment: String::new(),
        is_encrypted: false,
        is_split: false,
        volume_count: 1,
        supports_write: false,
        encoding_used: "ascii".to_string(),
        entries,
        load_ms: 0.0,
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
    })
}

pub fn extract_uue(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    fs::create_dir_all(dest)?;
    let is_xx = is_xx_encoded(path);
    let mut raw = String::new();
    File::open(path)?.read_to_string(&mut raw)?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    let mut lines = raw.lines();

    while let Some(line) = lines.next() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("begin ") {
            let parts: Vec<&str> = rest.splitn(2, ' ').collect();
            if parts.len() != 2 { continue; }
            let name = parts[1].trim();
            let mut decoded = Vec::new();
            let map_ch = |c: u8| if is_xx { xx_val(c) } else { (c.wrapping_sub(32)) & 0x3F };
            for dl in lines.by_ref() {
                if dl.trim() == "end" { break; }
                let b = dl.as_bytes();
                if b.is_empty() { continue; }
                let count = map_ch(b[0]) as usize;
                if count == 0 { continue; }
                let mut i = 1usize;
                let mut produced = 0usize;
                while produced < count && i + 3 < b.len() {
                    let c0 = map_ch(b[i]);
                    let c1 = map_ch(b[i + 1]);
                    let c2 = map_ch(b[i + 2]);
                    let c3 = map_ch(b[i + 3]);
                    decoded.push((c0 << 2) | (c1 >> 4)); produced += 1;
                    if produced < count { decoded.push((c1 << 4) | (c2 >> 2)); produced += 1; }
                    if produced < count { decoded.push((c2 << 6) | c3); produced += 1; }
                    i += 4;
                }
            }
            if let Some(target) = safe_join_extract(dest, name) {
                if let Some(p) = target.parent() { fs::create_dir_all(p)?; }
                let mut out = BufWriter::with_capacity(256 * 1024, File::create(target)?);
                out.write_all(&decoded)?;
                out.flush()?;
                files += 1;
                bytes += decoded.len() as u64;
            }
        } else if let Some(rest) = t.strip_prefix("begin-base64 ") {
            use base64::Engine;
            let parts: Vec<&str> = rest.splitn(2, ' ').collect();
            if parts.len() != 2 { continue; }
            let name = parts[1].trim();
            let mut b64 = String::new();
            for dl in lines.by_ref() {
                if dl.trim() == "====" { break; }
                b64.push_str(dl.trim());
            }
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(b64.as_bytes())
                .map_err(|e| anyhow!("Base64 decode error: {e}"))?;
            if let Some(target) = safe_join_extract(dest, name) {
                if let Some(p) = target.parent() { fs::create_dir_all(p)?; }
                let mut out = BufWriter::with_capacity(256 * 1024, File::create(target)?);
                out.write_all(&decoded)?;
                out.flush()?;
                files += 1;
                bytes += decoded.len() as u64;
            }
        }
    }
    Ok((files, bytes))
}
