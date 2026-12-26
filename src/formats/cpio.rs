use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use anyhow::{anyhow, Result};

use crate::engine::security::{normalize_archive_name, safe_join_extract};
use crate::engine::zip_fast::collect_sources;
use crate::models::{ArchiveEntry, ArchiveInfo};

fn parse_hex(s: &[u8]) -> u64 {
    std::str::from_utf8(s)
        .ok()
        .and_then(|t| u64::from_str_radix(t.trim(), 16).ok())
        .unwrap_or(0)
}

fn parse_oct(s: &[u8]) -> u64 {
    std::str::from_utf8(s)
        .ok()
        .and_then(|t| u64::from_str_radix(t.trim(), 8).ok())
        .unwrap_or(0)
}

fn pad4(n: u64) -> u64 {
    (4 - (n % 4)) % 4
}

/// Read CPIO `newc` (070701), `crc` (070702), or `odc` (070707) entries.
pub fn list_cpio(path: &Path) -> Result<ArchiveInfo> {
    let f = File::open(path)?;
    let file_size = f.metadata()?.len();
    let mut r = BufReader::new(f);
    let entries = read_cpio_entries_meta(&mut r)?;
    let total_uncomp: u64 = entries.iter().map(|e| e.size).sum();
    let file_count = entries.iter().filter(|e| !e.is_dir).count();
    let dir_count = entries.iter().filter(|e| e.is_dir).count();

    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: "cpio".to_string(),
        format_display: "CPIO".to_string(),
        file_size,
        total_uncompressed: total_uncomp,
        total_packed: file_size,
        ratio: if total_uncomp > 0 { file_size as f64 / total_uncomp as f64 * 100.0 } else { 0.0 },
        entry_count: entries.len(),
        file_count,
        dir_count,
        comment: String::new(),
        is_encrypted: false,
        is_split: false,
        volume_count: 1,
        supports_write: true,
        encoding_used: "utf-8".to_string(),
        entries,
        load_ms: 0.0,
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
    })
}

const MAX_CPIO_NAME: u64 = 65_536;
const MAX_CPIO_ENTRIES: usize = 2_000_000;

pub fn read_cpio_entries_meta<R: Read + Seek>(r: &mut R) -> Result<Vec<ArchiveEntry>> {
    let mut out = Vec::new();
    let mut magic = [0u8; 6];
    let mut idx = 0usize;

    loop {
        if idx >= MAX_CPIO_ENTRIES {
            return Err(anyhow!("CPIO entry count exceeds safety limit"));
        }
        if r.read_exact(&mut magic).is_err() {
            break;
        }
        let (mode, size, namesize, is_newc) = if &magic == b"070701" || &magic == b"070702" {
            let mut hdr = [0u8; 104];
            if r.read_exact(&mut hdr).is_err() { break; }
            let mode = parse_hex(&hdr[8..16]) as u32;
            let fsize = parse_hex(&hdr[48..56]);
            let nsize = parse_hex(&hdr[88..96]);
            (mode, fsize, nsize, true)
        } else if &magic == b"070707" {
            let mut hdr = [0u8; 70];
            if r.read_exact(&mut hdr).is_err() { break; }
            let mode = parse_oct(&hdr[12..18]) as u32;
            let nsize = parse_oct(&hdr[53..59]);
            let fsize = parse_oct(&hdr[59..70]);
            (mode, fsize, nsize, false)
        } else {
            break;
        };

        if namesize == 0 || namesize > MAX_CPIO_NAME {
            return Err(anyhow!("Invalid CPIO filename length ({namesize})"));
        }
        let mut name_buf = vec![0u8; namesize as usize];
        if r.read_exact(&mut name_buf).is_err() { break; }
        let name = String::from_utf8_lossy(&name_buf)
            .trim_end_matches('\0')
            .to_string();
        if is_newc {
            let p = pad4(110 + namesize);
            if p > 0 { let _ = r.seek(SeekFrom::Current(p as i64)); }
        }
        if name == "TRAILER!!!" {
            break;
        }
        let is_dir = (mode & 0o170000) == 0o040000;
        let norm = normalize_archive_name(&name);
        let short = norm.rsplit('/').next().unwrap_or(&norm).to_string();
        out.push(ArchiveEntry {
            index: idx,
            path: norm,
            raw_name_b64: String::new(),
            name: short,
            is_dir,
            size,
            packed_size: size,
            ratio: 100.0,
            method: "CPIO".to_string(),
            modified: String::new(),
            crc32: 0,
            encrypted: false,
            comment: String::new(),
            attributes: mode,
        });
        idx += 1;

        let skip = size.saturating_add(if is_newc { pad4(size) } else { 0 });
        if r.seek(SeekFrom::Current(skip as i64)).is_err() { break; }
    }
    Ok(out)
}

/// Streaming CPIO metadata reader (no `Seek`, zero full-archive RAM buffering -> immune to RPM Zip-Bomb OOM!).
pub fn read_cpio_entries_meta_stream<R: Read>(r: &mut R) -> Result<Vec<ArchiveEntry>> {
    let mut out = Vec::new();
    let mut magic = [0u8; 6];
    let mut idx = 0usize;

    loop {
        if idx >= MAX_CPIO_ENTRIES {
            return Err(anyhow!("CPIO entry count exceeds safety limit"));
        }
        if r.read_exact(&mut magic).is_err() {
            break;
        }
        let (mode, size, namesize, is_newc) = if &magic == b"070701" || &magic == b"070702" {
            let mut hdr = [0u8; 104];
            if r.read_exact(&mut hdr).is_err() { break; }
            (
                parse_hex(&hdr[8..16]) as u32,
                parse_hex(&hdr[48..56]),
                parse_hex(&hdr[88..96]),
                true,
            )
        } else if &magic == b"070707" {
            let mut hdr = [0u8; 70];
            if r.read_exact(&mut hdr).is_err() { break; }
            (
                parse_oct(&hdr[12..18]) as u32,
                parse_oct(&hdr[59..70]),
                parse_oct(&hdr[53..59]),
                false,
            )
        } else {
            break;
        };

        if namesize == 0 || namesize > MAX_CPIO_NAME {
            return Err(anyhow!("Invalid CPIO filename length ({namesize})"));
        }
        let mut name_buf = vec![0u8; namesize as usize];
        if r.read_exact(&mut name_buf).is_err() { break; }
        let name = String::from_utf8_lossy(&name_buf).trim_end_matches('\0').to_string();
        if is_newc {
            let p = pad4(110 + namesize) as usize;
            if p > 0 {
                let mut pad = [0u8; 4];
                if r.read_exact(&mut pad[..p]).is_err() { break; }
            }
        }
        if name == "TRAILER!!!" {
            break;
        }
        let is_dir = (mode & 0o170000) == 0o040000;
        let norm = normalize_archive_name(&name);
        let short = norm.rsplit('/').next().unwrap_or(&norm).to_string();
        out.push(ArchiveEntry {
            index: idx,
            path: norm,
            raw_name_b64: String::new(),
            name: short,
            is_dir,
            size,
            packed_size: size,
            ratio: 100.0,
            method: "CPIO".to_string(),
            modified: String::new(),
            crc32: 0,
            encrypted: false,
            comment: String::new(),
            attributes: mode,
        });
        idx += 1;

        let skip = size.saturating_add(if is_newc { pad4(size) } else { 0 });
        if skip > 0 {
            let skipped = std::io::copy(&mut r.take(skip), &mut std::io::sink())?;
            if skipped < skip {
                break;
            }
        }
    }
    Ok(out)
}

pub fn extract_cpio_stream<R: Read>(r: &mut R, dest: &Path) -> Result<(usize, u64)> {
    fs::create_dir_all(dest)?;
    let mut magic = [0u8; 6];
    let mut files = 0usize;
    let mut bytes = 0u64;

    loop {
        if files >= MAX_CPIO_ENTRIES {
            return Err(anyhow!("CPIO entry count exceeds safety limit"));
        }
        if r.read_exact(&mut magic).is_err() { break; }
        let (mode, size, namesize, is_newc) = if &magic == b"070701" || &magic == b"070702" {
            let mut hdr = [0u8; 104];
            if r.read_exact(&mut hdr).is_err() { break; }
            (
                parse_hex(&hdr[8..16]) as u32,
                parse_hex(&hdr[48..56]),
                parse_hex(&hdr[88..96]),
                true,
            )
        } else if &magic == b"070707" {
            let mut hdr = [0u8; 70];
            if r.read_exact(&mut hdr).is_err() { break; }
            (
                parse_oct(&hdr[12..18]) as u32,
                parse_oct(&hdr[59..70]),
                parse_oct(&hdr[53..59]),
                false,
            )
        } else {
            break;
        };

        if namesize == 0 || namesize > MAX_CPIO_NAME {
            return Err(anyhow!("Invalid CPIO filename length ({namesize})"));
        }
        let mut name_buf = vec![0u8; namesize as usize];
        r.read_exact(&mut name_buf)?;
        let name = String::from_utf8_lossy(&name_buf).trim_end_matches('\0').to_string();
        if is_newc {
            let p = pad4(110 + namesize) as usize;
            if p > 0 { let mut pad = [0u8; 4]; r.read_exact(&mut pad[..p])?; }
        }
        if name == "TRAILER!!!" { break; }

        let is_dir = (mode & 0o170000) == 0o040000;
        if let Some(target) = safe_join_extract(dest, &name) {
            if is_dir {
                let _ = fs::create_dir_all(&target);
                if size > 0 {
                    let _ = std::io::copy(&mut r.take(size), &mut std::io::sink())?;
                }
            } else {
                if let Some(parent) = target.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let mut out = BufWriter::with_capacity(1024 * 1024, File::create(&target)?);
                if size > 0 {
                    std::io::copy(&mut r.take(size), &mut out)?;
                }
                out.flush()?;
                files += 1;
                bytes += size;
            }
        } else if size > 0 {
            let _ = std::io::copy(&mut r.take(size), &mut std::io::sink())?;
        }
        if is_newc {
            let p = pad4(size) as usize;
            if p > 0 { let mut pad = [0u8; 4]; r.read_exact(&mut pad[..p])?; }
        }
    }
    Ok((files, bytes))
}

pub fn extract_cpio(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    let mut r = BufReader::with_capacity(1024 * 1024, File::open(path)?);
    extract_cpio_stream(&mut r, dest)
}

/// Write a standard SVR4 `newc` (070701) CPIO archive.
pub fn pack_cpio(sources: &[String], output: &Path, base_dir: &str, excludes: &[String]) -> Result<u64> {
    let (items, _) = collect_sources(sources, base_dir, excludes)?;
    let mut out = BufWriter::with_capacity(2 * 1024 * 1024, File::create(output)?);
    let mut ino = 1u32;

    for item in items {
        let name = format!("{}\0", item.archive_name.trim_end_matches('/'));
        let name_bytes = name.as_bytes();
        let mode: u32 = if item.is_dir { 0o040755 } else { 0o100644 };
        let data = if item.is_dir { Vec::new() } else { fs::read(&item.full_path)? };
        let hdr = format!(
            "070701{ino:08X}{mode:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}",
            0u32, 0u32, 1u32, 0u32, data.len() as u32, 0u32, 0u32, 0u32, 0u32, name_bytes.len() as u32, 0u32
        );
        out.write_all(hdr.as_bytes())?;
        out.write_all(name_bytes)?;
        let hp = pad4(110 + name_bytes.len() as u64) as usize;
        if hp > 0 { out.write_all(&vec![0u8; hp])?; }
        if !data.is_empty() {
            out.write_all(&data)?;
            let dp = pad4(data.len() as u64) as usize;
            if dp > 0 { out.write_all(&vec![0u8; dp])?; }
        }
        ino += 1;
    }

    // Write TRAILER!!!
    let tname = b"TRAILER!!!\0";
    let thdr = format!(
        "070701{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}",
        0u32, 0u32, 0u32, 0u32, 1u32, 0u32, 0u32, 0u32, 0u32, 0u32, 0u32, tname.len() as u32, 0u32
    );
    out.write_all(thdr.as_bytes())?;
    out.write_all(tname)?;
    let tp = pad4(110 + tname.len() as u64) as usize;
    if tp > 0 { out.write_all(&vec![0u8; tp])?; }
    out.flush()?;
    Ok(fs::metadata(output).map(|m| m.len()).unwrap_or(0))
}

#[allow(dead_code)]
fn _err_unused() -> Result<()> {
    Err(anyhow!("unused"))
}
