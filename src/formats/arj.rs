use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use anyhow::{anyhow, Result};

use crate::engine::security::{decode_filename_bytes, normalize_archive_name, safe_join_extract};
use crate::models::{ArchiveEntry, ArchiveInfo};

struct ArjEntryMeta {
    name: String,
    comp_size: u32,
    uncomp_size: u32,
    method: u8,
    crc32: u32,
    data_offset: u64,
}

fn parse_arj_headers(path: &Path) -> Result<(Vec<ArjEntryMeta>, String)> {
    let mut f = File::open(path)?;
    let file_len = f.metadata()?.len();
    let mut entries = Vec::new();
    let mut comment = String::new();
    let mut first = true;

    loop {
        let mut magic = [0u8; 2];
        if f.read_exact(&mut magic).is_err() { break; }
        if magic != [0x60, 0xEA] { break; }
        let mut sz_buf = [0u8; 2];
        f.read_exact(&mut sz_buf)?;
        let basic_sz = u16::from_le_bytes(sz_buf) as usize;
        if basic_sz == 0 { break; }

        let mut hdr = vec![0u8; basic_sz];
        f.read_exact(&mut hdr)?;
        let mut crc_buf = [0u8; 4];
        f.read_exact(&mut crc_buf)?;
        // Skip extended headers
        loop {
            let mut ext_sz = [0u8; 2];
            if f.read_exact(&mut ext_sz).is_err() { break; }
            let es = u16::from_le_bytes(ext_sz) as u64;
            if es == 0 { break; }
            f.seek(SeekFrom::Current((es + 4) as i64))?;
        }

        if first {
            first = false;
            if hdr.len() > 30 {
                let rest = &hdr[30..];
                if let Some(nul) = rest.iter().position(|&b| b == 0) {
                    let after = &rest[nul + 1..];
                    if let Some(c_nul) = after.iter().position(|&b| b == 0) {
                        comment = decode_filename_bytes(&after[..c_nul], false, None);
                    }
                }
            }
            continue;
        }

        if hdr.len() < 30 { break; }
        let first_hdr_sz = hdr[0] as usize;
        let method = hdr[5];
        let comp_size = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]);
        let uncomp_size = u32::from_le_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]);
        let crc32 = u32::from_le_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]);
        let name_start = first_hdr_sz.min(hdr.len());
        let name_bytes = &hdr[name_start..];
        let name_end = name_bytes.iter().position(|&b| b == 0).unwrap_or(name_bytes.len());
        let name = decode_filename_bytes(&name_bytes[..name_end], false, None);
        let data_offset = f.stream_position()?;
        if data_offset + comp_size as u64 > file_len { break; }

        entries.push(ArjEntryMeta { name, comp_size, uncomp_size, method, crc32, data_offset });
        f.seek(SeekFrom::Current(comp_size as i64))?;
    }

    Ok((entries, comment))
}

pub fn list_arj(path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let (meta, comment) = parse_arj_headers(path)?;
    let mut total_u = 0u64;
    let mut total_p = 0u64;
    let entries: Vec<ArchiveEntry> = meta
        .into_iter()
        .enumerate()
        .map(|(idx, e)| {
            total_u += e.uncomp_size as u64;
            total_p += e.comp_size as u64;
            let norm = normalize_archive_name(&e.name);
            let short = norm.rsplit('/').next().unwrap_or(&norm).to_string();
            ArchiveEntry {
                index: idx,
                path: norm,
                raw_name_b64: String::new(),
                name: short,
                is_dir: false,
                size: e.uncomp_size as u64,
                packed_size: e.comp_size as u64,
                ratio: if e.uncomp_size > 0 { e.comp_size as f64 / e.uncomp_size as f64 * 100.0 } else { 0.0 },
                method: match e.method {
                    0 => "Store".to_string(),
                    m => format!("ARJ M{m}"),
                },
                modified: String::new(),
                crc32: e.crc32,
                encrypted: false,
                comment: String::new(),
                attributes: 0,
            }
        })
        .collect();
    let count = entries.len();
    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: "arj".to_string(),
        format_display: "ARJ".to_string(),
        file_size,
        total_uncompressed: total_u,
        total_packed: total_p,
        ratio: if total_u > 0 { total_p as f64 / total_u as f64 * 100.0 } else { 0.0 },
        entry_count: count,
        file_count: count,
        dir_count: 0,
        comment,
        is_encrypted: false,
        is_split: false,
        volume_count: 1,
        supports_write: false,
        encoding_used: "auto".to_string(),
        entries,
        load_ms: 0.0,
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
    })
}

pub fn extract_arj(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    let (meta, _) = parse_arj_headers(path)?;
    fs::create_dir_all(dest)?;
    let mut f = File::open(path)?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    let mut had_compressed = false;

    for e in meta {
        if e.method == 0 {
            if let Some(target) = safe_join_extract(dest, &e.name) {
                if let Some(p) = target.parent() { fs::create_dir_all(p)?; }
                f.seek(SeekFrom::Start(e.data_offset))?;
                let mut hasher = crc32fast::Hasher::new();
                let mut out = BufWriter::with_capacity(1024 * 1024, File::create(&target)?);
                let mut remaining = e.comp_size as u64;
                let mut buf = [0u8; 65536];
                while remaining > 0 {
                    let take = (remaining as usize).min(buf.len());
                    f.read_exact(&mut buf[..take])?;
                    hasher.update(&buf[..take]);
                    out.write_all(&buf[..take])?;
                    remaining -= take as u64;
                }
                out.flush()?;
                let got_crc = hasher.finalize();
                if e.crc32 != 0 && got_crc != e.crc32 {
                    let _ = fs::remove_file(&target);
                    return Err(anyhow!("ARJ CRC32 mismatch for {}: {:08X} != {:08X}", e.name, got_crc, e.crc32));
                }
                files += 1;
                bytes += e.comp_size as u64;
            }
        } else {
            had_compressed = true;
        }
    }
    if had_compressed {
        return Err(anyhow!("Compressed ARJ stream requires external 7z fallback"));
    }
    Ok((files, bytes))
}
