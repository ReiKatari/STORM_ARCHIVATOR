use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use anyhow::{anyhow, Result};

use crate::engine::security::{normalize_archive_name, safe_join_extract};
use crate::models::{ArchiveEntry, ArchiveInfo};

pub fn list_xar(path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let mut f = File::open(path)?;
    let mut hdr = [0u8; 28];
    f.read_exact(&mut hdr)?;
    if &hdr[0..4] != b"xar!" {
        return Err(anyhow!("Invalid XAR magic"));
    }
    let hdr_sz = u16::from_be_bytes([hdr[4], hdr[5]]) as u64;
    let toc_comp = u64::from_be_bytes([hdr[8], hdr[9], hdr[10], hdr[11], hdr[12], hdr[13], hdr[14], hdr[15]]);
    f.seek(SeekFrom::Start(hdr_sz))?;
    let mut toc_buf = vec![0u8; toc_comp.min(16 * 1024 * 1024) as usize];
    f.read_exact(&mut toc_buf)?;
    let mut xml = String::new();
    flate2::read::ZlibDecoder::new(&toc_buf[..]).read_to_string(&mut xml)?;

    let mut entries = Vec::new();
    let re = regex::Regex::new(r#"<name>([^<]+)</name>"#).unwrap();
    for (idx, cap) in re.captures_iter(&xml).enumerate() {
        let name = cap[1].to_string();
        let norm = normalize_archive_name(&name);
        if norm.is_empty() { continue; }
        entries.push(ArchiveEntry {
            index: idx,
            path: norm.clone(),
            raw_name_b64: String::new(),
            name: norm,
            is_dir: false,
            size: 0,
            packed_size: 0,
            ratio: 0.0,
            method: "XAR".to_string(),
            modified: String::new(),
            crc32: 0,
            encrypted: false,
            comment: String::new(),
            attributes: 0,
        });
    }
    let count = entries.len();
    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: "xar".to_string(),
        format_display: "XAR / PKG".to_string(),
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
        encoding_used: "utf-8".to_string(),
        entries,
        load_ms: 0.0,
    })
}

pub fn extract_xar_raw_toc(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    fs::create_dir_all(dest)?;
    let mut f = File::open(path)?;
    let mut hdr = [0u8; 28];
    f.read_exact(&mut hdr)?;
    if &hdr[0..4] != b"xar!" {
        return Err(anyhow!("Invalid XAR magic"));
    }
    let hdr_sz = u16::from_be_bytes([hdr[4], hdr[5]]) as u64;
    let toc_comp = u64::from_be_bytes([hdr[8], hdr[9], hdr[10], hdr[11], hdr[12], hdr[13], hdr[14], hdr[15]]);
    f.seek(SeekFrom::Start(hdr_sz))?;
    let mut toc_buf = vec![0u8; toc_comp.min(16 * 1024 * 1024) as usize];
    f.read_exact(&mut toc_buf)?;
    let mut xml = String::new();
    flate2::read::ZlibDecoder::new(&toc_buf[..]).read_to_string(&mut xml)?;
    if let Some(t) = safe_join_extract(dest, "xar_toc.xml") {
        let mut out = File::create(t)?;
        out.write_all(xml.as_bytes())?;
        return Ok((1, xml.len() as u64));
    }
    Ok((0, 0))
}
