use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use anyhow::{anyhow, Result};
use flate2::read::ZlibDecoder;
use serde_json::{json, Map, Value};

use crate::engine::security::{decode_filename_bytes, normalize_archive_name, safe_join_extract};
use crate::engine::zip_fast::collect_sources;
use crate::models::{ArchiveEntry, ArchiveInfo};

const BUF_SZ: usize = 2 * 1024 * 1024;

// =====================================================================
// Electron ASAR (.asar) - Native Read, Extract & Pack!
// =====================================================================
const MAX_ASAR_DEPTH: usize = 128;

fn collect_asar_nodes(
    obj: &Map<String, Value>,
    prefix: &str,
    depth: usize,
    out: &mut Vec<(String, bool, u64, u64)>,
) -> Result<()> {
    if depth > MAX_ASAR_DEPTH {
        return Err(anyhow!("ASAR directory nesting exceeds maximum depth ({MAX_ASAR_DEPTH})"));
    }
    let Some(files) = obj.get("files").and_then(|v| v.as_object()) else { return Ok(()) };
    for (name, val) in files {
        let full = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        if val.get("files").is_some() {
            out.push((full.clone(), true, 0, 0));
            if let Some(sub) = val.as_object() {
                collect_asar_nodes(sub, &full, depth + 1, out)?;
            }
        } else {
            let size = val.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
            let offset = val
                .get("offset")
                .and_then(|v| v.as_str().and_then(|s| s.parse::<u64>().ok()).or_else(|| v.as_u64()))
                .unwrap_or(0);
            out.push((full, false, offset, size));
        }
    }
    Ok(())
}

fn parse_asar_header(path: &Path) -> Result<(u64, Vec<(String, bool, u64, u64)>)> {
    let mut f = File::open(path)?;
    let mut hdr = [0u8; 16];
    f.read_exact(&mut hdr)?;
    let pickle_sz = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
    let hdr_sz = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as u64;
    let json_len = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]) as usize;
    if pickle_sz != 4 || json_len == 0 || json_len > 64 * 1024 * 1024 {
        return Err(anyhow!("Invalid ASAR header"));
    }
    let mut json_buf = vec![0u8; json_len];
    f.read_exact(&mut json_buf)?;
    let root: Value = serde_json::from_slice(&json_buf)?;
    let obj = root.as_object().ok_or_else(|| anyhow!("Invalid ASAR JSON root"))?;
    let mut nodes = Vec::new();
    collect_asar_nodes(obj, "", 0, &mut nodes)?;
    Ok((8u64.saturating_add(hdr_sz), nodes))
}

pub fn list_asar(path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let (_, nodes) = parse_asar_header(path)?;
    let mut total_u = 0u64;
    let mut fc = 0usize;
    let mut dc = 0usize;
    let entries: Vec<ArchiveEntry> = nodes
        .into_iter()
        .enumerate()
        .map(|(idx, (p, is_dir, _off, sz))| {
            let norm = normalize_archive_name(&p);
            let short = norm.rsplit('/').next().unwrap_or(&norm).to_string();
            if is_dir { dc += 1; } else { fc += 1; total_u += sz; }
            ArchiveEntry {
                index: idx,
                path: norm,
                raw_name_b64: String::new(),
                name: short,
                is_dir,
                size: sz,
                packed_size: sz,
                ratio: 100.0,
                method: "ASAR".to_string(),
                modified: String::new(),
                crc32: 0,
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
        format: "asar".to_string(),
        format_display: "Electron ASAR".to_string(),
        file_size,
        total_uncompressed: total_u,
        total_packed: total_u,
        ratio: 100.0,
        entry_count: count,
        file_count: fc,
        dir_count: dc,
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

pub fn extract_asar(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    let (data_base, nodes) = parse_asar_header(path)?;
    fs::create_dir_all(dest)?;
    let mut f = File::open(path)?;
    let file_len = f.metadata()?.len();
    let mut files = 0usize;
    let mut bytes = 0u64;
    for (p, is_dir, off, sz) in nodes {
        let Some(target) = safe_join_extract(dest, &p) else { continue };
        if is_dir {
            let _ = fs::create_dir_all(&target);
        } else {
            let start = data_base
                .checked_add(off)
                .ok_or_else(|| anyhow!("ASAR entry offset overflow for {p}"))?;
            let end = start
                .checked_add(sz)
                .ok_or_else(|| anyhow!("ASAR entry end overflow for {p}"))?;
            if end > file_len {
                return Err(anyhow!("ASAR entry {p} exceeds archive bounds"));
            }
            if let Some(parent) = target.parent() { fs::create_dir_all(parent)?; }
            f.seek(SeekFrom::Start(start))?;
            let mut limited = (&mut f).take(sz);
            let mut out = BufWriter::with_capacity(BUF_SZ, File::create(&target)?);
            bytes += std::io::copy(&mut limited, &mut out)?;
            out.flush()?;
            files += 1;
        }
    }
    Ok((files, bytes))
}

pub fn pack_asar(sources: &[String], output: &Path, base_dir: &str, excludes: &[String]) -> Result<u64> {
    let (items, _) = collect_sources(sources, base_dir, excludes)?;
    let mut root = Map::new();
    let mut offset = 0u64;
    let mut ordered_files = Vec::new();

    for it in items {
        let parts: Vec<&str> = it.archive_name.trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();
        if parts.is_empty() { continue; }
        let mut cur = &mut root;
        for (i, seg) in parts.iter().enumerate() {
            let is_last = i + 1 == parts.len();
            if !is_last || it.is_dir {
                let entry = cur.entry((*seg).to_string()).or_insert_with(|| json!({ "files": {} }));
                if entry.get("files").is_none() {
                    *entry = json!({ "files": {} });
                }
                cur = entry.get_mut("files").and_then(|v| v.as_object_mut()).unwrap();
            } else {
                cur.insert(
                    (*seg).to_string(),
                    json!({ "size": it.size, "offset": offset.to_string() }),
                );
                offset += it.size;
                ordered_files.push(it.full_path.clone());
            }
        }
    }

    let json_bytes = serde_json::to_vec(&json!({ "files": root }))?;
    let json_len = json_bytes.len() as u32;
    let padded_json = (json_len + 3) & !3;
    let header_payload = 4 + padded_json;
    let header_size = 4 + header_payload;

    let mut out = BufWriter::with_capacity(BUF_SZ, File::create(output)?);
    out.write_all(&4u32.to_le_bytes())?;
    out.write_all(&header_size.to_le_bytes())?;
    out.write_all(&header_payload.to_le_bytes())?;
    out.write_all(&json_len.to_le_bytes())?;
    out.write_all(&json_bytes)?;
    let pad = (padded_json - json_len) as usize;
    if pad > 0 { out.write_all(&vec![0u8; pad])?; }

    for fp in ordered_files {
        let mut src = BufReader::with_capacity(BUF_SZ, File::open(&fp)?);
        std::io::copy(&mut src, &mut out)?;
    }
    out.flush()?;
    Ok(fs::metadata(output).map(|m| m.len()).unwrap_or(0))
}

// =====================================================================
// Valve Source VPK (.vpk v1/v2) - Native List & Extract
// =====================================================================
struct VpkItem {
    path: String,
    crc32: u32,
    preload: Vec<u8>,
    archive_idx: u16,
    entry_offset: u32,
    entry_len: u32,
}

fn read_zstr(r: &mut impl Read) -> Result<String> {
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    loop {
        r.read_exact(&mut b)?;
        if b[0] == 0 { break; }
        buf.push(b[0]);
        if buf.len() > 4096 { break; }
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn parse_vpk(path: &Path) -> Result<(u64, Vec<VpkItem>)> {
    let mut r = BufReader::with_capacity(1024 * 1024, File::open(path)?);
    let mut sig = [0u8; 4];
    r.read_exact(&mut sig)?;
    let sig_val = u32::from_le_bytes(sig);
    if sig_val != 0x55AA_1234 {
        return Err(anyhow!("Invalid VPK signature"));
    }
    let mut vb = [0u8; 4];
    r.read_exact(&mut vb)?;
    let version = u32::from_le_bytes(vb);
    let mut tsb = [0u8; 4];
    r.read_exact(&mut tsb)?;
    let tree_size = u32::from_le_bytes(tsb) as u64;
    let hdr_len: u64 = if version == 2 {
        let mut rest = [0u8; 16];
        r.read_exact(&mut rest)?;
        28
    } else if version == 1 {
        12
    } else {
        return Err(anyhow!("Unsupported VPK version {version}"));
    };

    let mut items = Vec::new();
    loop {
        let ext = read_zstr(&mut r)?;
        if ext.is_empty() { break; }
        loop {
            let dir = read_zstr(&mut r)?;
            if dir.is_empty() { break; }
            loop {
                let name = read_zstr(&mut r)?;
                if name.is_empty() { break; }
                let mut rec = [0u8; 18];
                r.read_exact(&mut rec)?;
                let crc32 = u32::from_le_bytes([rec[0], rec[1], rec[2], rec[3]]);
                let preload_len = u16::from_le_bytes([rec[4], rec[5]]) as usize;
                let archive_idx = u16::from_le_bytes([rec[6], rec[7]]);
                let entry_offset = u32::from_le_bytes([rec[8], rec[9], rec[10], rec[11]]);
                let entry_len = u32::from_le_bytes([rec[12], rec[13], rec[14], rec[15]]);
                let mut preload = vec![0u8; preload_len];
                if preload_len > 0 { r.read_exact(&mut preload)?; }
                let fname = if ext == " " { name } else { format!("{name}.{ext}") };
                let full = if dir == " " { fname } else { format!("{dir}/{fname}") };
                items.push(VpkItem {
                    path: normalize_archive_name(&full),
                    crc32,
                    preload,
                    archive_idx,
                    entry_offset,
                    entry_len,
                });
            }
        }
    }
    Ok((hdr_len + tree_size, items))
}

pub fn list_vpk(path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let (_, items) = parse_vpk(path)?;
    let mut total_u = 0u64;
    let entries: Vec<ArchiveEntry> = items
        .into_iter()
        .enumerate()
        .map(|(idx, it)| {
            let sz = it.preload.len() as u64 + it.entry_len as u64;
            total_u += sz;
            let short = it.path.rsplit('/').next().unwrap_or(&it.path).to_string();
            ArchiveEntry {
                index: idx,
                path: it.path,
                raw_name_b64: String::new(),
                name: short,
                is_dir: false,
                size: sz,
                packed_size: sz,
                ratio: 100.0,
                method: "VPK".to_string(),
                modified: String::new(),
                crc32: it.crc32,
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
        format: "vpk".to_string(),
        format_display: "Valve VPK".to_string(),
        file_size,
        total_uncompressed: total_u,
        total_packed: total_u,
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
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
    })
}

pub fn extract_vpk(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    let (data_base, items) = parse_vpk(path)?;
    fs::create_dir_all(dest)?;
    let mut main_f = File::open(path)?;
    let stem = path.file_name().and_then(|n| n.to_str()).unwrap_or("").replace("_dir.vpk", "");
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let mut files = 0usize;
    let mut bytes = 0u64;

    for it in items {
        let Some(target) = safe_join_extract(dest, &it.path) else { continue };
        if let Some(p) = target.parent() { fs::create_dir_all(p)?; }
        let mut out = BufWriter::with_capacity(BUF_SZ, File::create(&target)?);
        if !it.preload.is_empty() {
            out.write_all(&it.preload)?;
            bytes += it.preload.len() as u64;
        }
        if it.entry_len > 0 {
            if it.archive_idx == 0x7FFF {
                main_f.seek(SeekFrom::Start(data_base + it.entry_offset as u64))?;
                let mut lim = (&mut main_f).take(it.entry_len as u64);
                bytes += std::io::copy(&mut lim, &mut out)?;
            } else {
                let vol_p = parent.join(format!("{stem}_{:03}.vpk", it.archive_idx));
                if let Ok(mut vf) = File::open(&vol_p) {
                    vf.seek(SeekFrom::Start(it.entry_offset as u64))?;
                    let mut lim = (&mut vf).take(it.entry_len as u64);
                    bytes += std::io::copy(&mut lim, &mut out)?;
                }
            }
        }
        out.flush()?;
        files += 1;
    }
    Ok((files, bytes))
}

// =====================================================================
// Quake / Half-Life PAK (.pak) - Native List, Extract & Pack!
// =====================================================================
fn parse_pak(path: &Path) -> Result<Vec<(String, u32, u32)>> {
    let mut f = File::open(path)?;
    let file_len = f.metadata()?.len();
    let mut hdr = [0u8; 12];
    f.read_exact(&mut hdr)?;
    if &hdr[0..4] != b"PACK" {
        return Err(anyhow!("Invalid PACK header"));
    }
    let dir_off = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as u64;
    let dir_len = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as u64;
    if dir_len > 64 * 1024 * 1024 || dir_off.checked_add(dir_len).map(|e| e > file_len).unwrap_or(true) {
        return Err(anyhow!("Corrupted PACK directory bounds"));
    }
    let count = (dir_len / 64) as usize;
    f.seek(SeekFrom::Start(dir_off))?;
    let mut dir = vec![0u8; count * 64];
    f.read_exact(&mut dir)?;
    let mut items = Vec::with_capacity(count);
    for rec in dir.chunks_exact(64) {
        let name_end = rec[0..56].iter().position(|&b| b == 0).unwrap_or(56);
        let name = decode_filename_bytes(&rec[0..name_end], false, None);
        let off = u32::from_le_bytes([rec[56], rec[57], rec[58], rec[59]]);
        let sz = u32::from_le_bytes([rec[60], rec[61], rec[62], rec[63]]);
        if (off as u64).saturating_add(sz as u64) > file_len {
            return Err(anyhow!("Corrupted PACK entry bounds for {name}"));
        }
        items.push((normalize_archive_name(&name), off, sz));
    }
    Ok(items)
}

pub fn list_pak(path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let items = parse_pak(path)?;
    let mut total_u = 0u64;
    let entries: Vec<ArchiveEntry> = items
        .into_iter()
        .enumerate()
        .map(|(idx, (p, _off, sz))| {
            total_u += sz as u64;
            let short = p.rsplit('/').next().unwrap_or(&p).to_string();
            ArchiveEntry {
                index: idx,
                path: p,
                raw_name_b64: String::new(),
                name: short,
                is_dir: false,
                size: sz as u64,
                packed_size: sz as u64,
                ratio: 100.0,
                method: "PACK".to_string(),
                modified: String::new(),
                crc32: 0,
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
        format: "pak".to_string(),
        format_display: "Quake PAK".to_string(),
        file_size,
        total_uncompressed: total_u,
        total_packed: total_u,
        ratio: 100.0,
        entry_count: count,
        file_count: count,
        dir_count: 0,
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

pub fn extract_pak(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    let items = parse_pak(path)?;
    fs::create_dir_all(dest)?;
    let mut f = File::open(path)?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    for (p, off, sz) in items {
        let Some(target) = safe_join_extract(dest, &p) else { continue };
        if let Some(parent) = target.parent() { fs::create_dir_all(parent)?; }
        f.seek(SeekFrom::Start(off as u64))?;
        let mut lim = (&mut f).take(sz as u64);
        let mut out = BufWriter::with_capacity(BUF_SZ, File::create(&target)?);
        bytes += std::io::copy(&mut lim, &mut out)?;
        out.flush()?;
        files += 1;
    }
    Ok((files, bytes))
}

pub fn pack_pak(sources: &[String], output: &Path, base_dir: &str, excludes: &[String]) -> Result<u64> {
    let (items, _) = collect_sources(sources, base_dir, excludes)?;
    let file_items: Vec<_> = items.into_iter().filter(|i| !i.is_dir).collect();
    let mut out = BufWriter::with_capacity(BUF_SZ, File::create(output)?);
    out.write_all(&[0u8; 12])?; // placeholder header
    let mut dir = Vec::with_capacity(file_items.len() * 64);
    let mut cur_off = 12u64;

    for it in &file_items {
        let mut src = BufReader::with_capacity(BUF_SZ, File::open(&it.full_path)?);
        let n = std::io::copy(&mut src, &mut out)?;
        if n > u32::MAX as u64 || cur_off.checked_add(n).map(|e| e > u32::MAX as u64).unwrap_or(true) {
            return Err(anyhow!("Quake PAK format cannot exceed 4 GiB total archive size"));
        }
        let mut name_slot = [0u8; 56];
        let nb = it.archive_name.as_bytes();
        let copy_len = nb.len().min(55);
        name_slot[..copy_len].copy_from_slice(&nb[..copy_len]);
        dir.extend_from_slice(&name_slot);
        dir.extend_from_slice(&(cur_off as u32).to_le_bytes());
        dir.extend_from_slice(&(n as u32).to_le_bytes());
        cur_off += n;
    }

    let dir_off = u32::try_from(cur_off).map_err(|_| anyhow!("PAK directory offset exceeds 4 GiB"))?;
    let dir_len = u32::try_from(dir.len()).map_err(|_| anyhow!("PAK directory size exceeds 4 GiB"))?;
    out.write_all(&dir)?;
    out.seek(SeekFrom::Start(0))?;
    out.write_all(b"PACK")?;
    out.write_all(&dir_off.to_le_bytes())?;
    out.write_all(&dir_len.to_le_bytes())?;
    out.flush()?;
    Ok(fs::metadata(output).map(|m| m.len()).unwrap_or(0))
}

// =====================================================================
// Doom / Build WAD (IWAD / PWAD) - Native List & Extract
// =====================================================================
fn parse_wad(path: &Path) -> Result<(String, Vec<(String, u32, u32)>)> {
    let mut f = File::open(path)?;
    let file_len = f.metadata()?.len();
    let mut hdr = [0u8; 12];
    f.read_exact(&mut hdr)?;
    let magic = String::from_utf8_lossy(&hdr[0..4]).into_owned();
    if magic != "IWAD" && magic != "PWAD" {
        return Err(anyhow!("Invalid WAD magic"));
    }
    let count = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
    let dir_off = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as u64;
    let dir_bytes = (count as u64).checked_mul(16).ok_or_else(|| anyhow!("WAD count overflow"))?;
    if count > 500_000 || dir_off.checked_add(dir_bytes).map(|e| e > file_len).unwrap_or(true) {
        return Err(anyhow!("Corrupted WAD directory bounds"));
    }
    f.seek(SeekFrom::Start(dir_off))?;
    let mut dir = vec![0u8; count * 16];
    f.read_exact(&mut dir)?;
    let mut lumps = Vec::with_capacity(count);
    for (idx, rec) in dir.chunks_exact(16).enumerate() {
        let off = u32::from_le_bytes([rec[0], rec[1], rec[2], rec[3]]);
        let sz = u32::from_le_bytes([rec[4], rec[5], rec[6], rec[7]]);
        let name_end = rec[8..16].iter().position(|&b| b == 0).unwrap_or(8);
        let raw_name = String::from_utf8_lossy(&rec[8..8 + name_end]).trim().to_string();
        let name = if raw_name.is_empty() { format!("LUMP_{idx:04}") } else { format!("{idx:04}_{raw_name}") };
        lumps.push((name, off, sz));
    }
    Ok((magic, lumps))
}

pub fn list_wad(path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let (magic, lumps) = parse_wad(path)?;
    let mut total_u = 0u64;
    let entries: Vec<ArchiveEntry> = lumps
        .into_iter()
        .enumerate()
        .map(|(idx, (name, _off, sz))| {
            total_u += sz as u64;
            ArchiveEntry {
                index: idx,
                path: name.clone(),
                raw_name_b64: String::new(),
                name,
                is_dir: false,
                size: sz as u64,
                packed_size: sz as u64,
                ratio: 100.0,
                method: magic.clone(),
                modified: String::new(),
                crc32: 0,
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
        format: "wad".to_string(),
        format_display: format!("Doom {magic}"),
        file_size,
        total_uncompressed: total_u,
        total_packed: total_u,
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

pub fn extract_wad(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    let (_magic, lumps) = parse_wad(path)?;
    fs::create_dir_all(dest)?;
    let mut f = File::open(path)?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    for (name, off, sz) in lumps {
        if sz == 0 { continue; }
        let Some(target) = safe_join_extract(dest, &name) else { continue };
        f.seek(SeekFrom::Start(off as u64))?;
        let mut lim = (&mut f).take(sz as u64);
        let mut out = BufWriter::with_capacity(256 * 1024, File::create(&target)?);
        bytes += std::io::copy(&mut lim, &mut out)?;
        out.flush()?;
        files += 1;
    }
    Ok((files, bytes))
}

// =====================================================================
// Bethesda BSA / BA2 (.bsa, .ba2) - List + Native Uncompressed/Zlib
// =====================================================================
pub fn list_bsa(path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let mut f = File::open(path)?;
    let mut hdr = [0u8; 36];
    f.read_exact(&mut hdr)?;
    let is_ba2 = &hdr[0..4] == b"BTDX";
    let is_bsa = &hdr[0..4] == b"BSA\0";
    if !is_bsa && !is_ba2 {
        return Err(anyhow!("Invalid BSA/BA2 signature"));
    }
    let version = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    let mut entries = Vec::new();
    let mut total_u = 0u64;

    if is_bsa {
        let off = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as u64;
        let archive_flags = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]);
        let folder_count = u32::from_le_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]) as usize;
        let file_count = u32::from_le_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]) as usize;
        let total_folder_names = u32::from_le_bytes([hdr[24], hdr[25], hdr[26], hdr[27]]) as usize;
        let total_file_names = u32::from_le_bytes([hdr[28], hdr[29], hdr[30], hdr[31]]) as usize;
        let compressed_default = (archive_flags & 0x04) != 0;
        let has_dir_names = (archive_flags & 0x01) != 0;
        let has_file_names = (archive_flags & 0x02) != 0;

        f.seek(SeekFrom::Start(off))?;
        let folder_rec_sz = if version >= 105 { 24 } else { 16 };
        if folder_count > 500_000
            || file_count > 2_000_000
            || off.saturating_add((folder_count as u64).saturating_mul(folder_rec_sz as u64)) > file_size
        {
            return Err(anyhow!("Corrupted BSA header counts"));
        }
        let mut fcounts = Vec::with_capacity(folder_count);
        for _ in 0..folder_count {
            let mut rec = vec![0u8; folder_rec_sz];
            if f.read_exact(&mut rec).is_err() { break; }
            let fc = u32::from_le_bytes([rec[8], rec[9], rec[10], rec[11]]) as usize;
            fcounts.push(fc);
        }

        let mut dir_names = Vec::with_capacity(folder_count);
        let mut file_recs: Vec<(String, u32, u32, bool)> = Vec::with_capacity(file_count);
        for fc in fcounts {
            let dname = if has_dir_names {
                let mut len_b = [0u8; 1];
                f.read_exact(&mut len_b)?;
                let mut nb = vec![0u8; len_b[0] as usize];
                f.read_exact(&mut nb)?;
                let e = nb.iter().position(|&b| b == 0).unwrap_or(nb.len());
                normalize_archive_name(&String::from_utf8_lossy(&nb[..e]))
            } else {
                String::new()
            };
            dir_names.push(dname.clone());
            for _ in 0..fc {
                let mut fr = [0u8; 16];
                if f.read_exact(&mut fr).is_err() { break; }
                let raw_sz = u32::from_le_bytes([fr[8], fr[9], fr[10], fr[11]]);
                let data_off = u32::from_le_bytes([fr[12], fr[13], fr[14], fr[15]]);
                let toggle = (raw_sz & (1 << 30)) != 0;
                let sz = raw_sz & !(1 << 30);
                let is_comp = compressed_default ^ toggle;
                file_recs.push((dname.clone(), sz, data_off, is_comp));
            }
        }
        let mut names_blob = vec![0u8; total_file_names.min(64 * 1024 * 1024)];
        if has_file_names && total_file_names > 0 {
            let _ = f.read_exact(&mut names_blob);
        }
        let name_list: Vec<&[u8]> = names_blob.split(|&b| b == 0).collect();
        let _ = total_folder_names;
        for (idx, (dname, sz, _off, is_comp)) in file_recs.into_iter().enumerate() {
            let fn_s = name_list
                .get(idx)
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("entry_{idx:05}.bin"));
            let full = if dname.is_empty() { fn_s.clone() } else { format!("{dname}/{fn_s}") };
            total_u += sz as u64;
            entries.push(ArchiveEntry {
                index: idx,
                path: full,
                raw_name_b64: String::new(),
                name: fn_s,
                is_dir: false,
                size: sz as u64,
                packed_size: sz as u64,
                ratio: 100.0,
                method: if is_comp { "BSA/Zlib" } else { "BSA/Store" }.to_string(),
                modified: String::new(),
                crc32: 0,
                encrypted: false,
                comment: String::new(),
                attributes: 0,
            });
        }
    } else {
        // BA2 header summary
        let kind = String::from_utf8_lossy(&hdr[8..12]).into_owned();
        let count = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]) as usize;
        let names_off = u64::from_le_bytes([hdr[16], hdr[17], hdr[18], hdr[19], hdr[20], hdr[21], hdr[22], hdr[23]]);
        if names_off > 0 && names_off < file_size && f.seek(SeekFrom::Start(names_off)).is_ok() {
            for idx in 0..count.min(50_000) {
                let mut lb = [0u8; 2];
                if f.read_exact(&mut lb).is_err() { break; }
                let len = u16::from_le_bytes(lb) as usize;
                let mut nb = vec![0u8; len];
                if f.read_exact(&mut nb).is_err() { break; }
                let full = normalize_archive_name(&String::from_utf8_lossy(&nb));
                let short = full.rsplit('/').next().unwrap_or(&full).to_string();
                entries.push(ArchiveEntry {
                    index: idx,
                    path: full,
                    raw_name_b64: String::new(),
                    name: short,
                    is_dir: false,
                    size: 0,
                    packed_size: 0,
                    ratio: 0.0,
                    method: format!("BA2/{kind}"),
                    modified: String::new(),
                    crc32: 0,
                    encrypted: false,
                    comment: String::new(),
                    attributes: 0,
                });
            }
        }
        total_u = file_size;
    }

    let count = entries.len();
    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: if is_ba2 { "ba2" } else { "bsa" }.to_string(),
        format_display: format!("Bethesda {} v{version}", if is_ba2 { "BA2" } else { "BSA" }),
        file_size,
        total_uncompressed: total_u,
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
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
    })
}

pub fn extract_bsa(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    let mut f = File::open(path)?;
    let mut hdr = [0u8; 36];
    f.read_exact(&mut hdr)?;
    if &hdr[0..4] != b"BSA\0" {
        return Err(anyhow!("Only BSA extraction is supported natively"));
    }
    let version = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    let off = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as u64;
    let archive_flags = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]);
    let folder_count = u32::from_le_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]) as usize;
    let total_file_names = u32::from_le_bytes([hdr[28], hdr[29], hdr[30], hdr[31]]) as usize;
    let compressed_default = (archive_flags & 0x04) != 0;
    let has_dir_names = (archive_flags & 0x01) != 0;
    let has_file_names = (archive_flags & 0x02) != 0;
    let embedded_names = (archive_flags & 0x100) != 0;

    let file_len = f.metadata()?.len();
    let folder_rec_sz = if version >= 105 { 24 } else { 16 };
    if folder_count > 500_000
        || (total_file_names as u64) > file_len.min(64 * 1024 * 1024)
        || off.saturating_add((folder_count as u64).saturating_mul(folder_rec_sz as u64)) > file_len
    {
        return Err(anyhow!("Corrupted BSA header bounds"));
    }
    f.seek(SeekFrom::Start(off))?;
    let mut fcounts = Vec::with_capacity(folder_count);
    for _ in 0..folder_count {
        let mut rec = vec![0u8; folder_rec_sz];
        f.read_exact(&mut rec)?;
        fcounts.push(u32::from_le_bytes([rec[8], rec[9], rec[10], rec[11]]) as usize);
    }
    let mut recs = Vec::new();
    for fc in fcounts {
        let dname = if has_dir_names {
            let mut lb = [0u8; 1];
            f.read_exact(&mut lb)?;
            let mut nb = vec![0u8; lb[0] as usize];
            f.read_exact(&mut nb)?;
            let e = nb.iter().position(|&b| b == 0).unwrap_or(nb.len());
            normalize_archive_name(&String::from_utf8_lossy(&nb[..e]))
        } else {
            String::new()
        };
        for _ in 0..fc {
            let mut fr = [0u8; 16];
            f.read_exact(&mut fr)?;
            let raw_sz = u32::from_le_bytes([fr[8], fr[9], fr[10], fr[11]]);
            let data_off = u32::from_le_bytes([fr[12], fr[13], fr[14], fr[15]]) as u64;
            let sz = (raw_sz & !(1 << 30)) as u64;
            let is_comp = compressed_default ^ ((raw_sz & (1 << 30)) != 0);
            recs.push((dname.clone(), sz, data_off, is_comp));
        }
    }
    let mut names_blob = vec![0u8; if has_file_names { total_file_names } else { 0 }];
    if !names_blob.is_empty() { f.read_exact(&mut names_blob)?; }
    let names: Vec<&[u8]> = names_blob.split(|&b| b == 0).collect();

    fs::create_dir_all(dest)?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    for (idx, (dname, sz, data_off, is_comp)) in recs.into_iter().enumerate() {
        let fn_s = names.get(idx).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_else(|| format!("entry_{idx:05}.bin"));
        let full = if dname.is_empty() { fn_s } else { format!("{dname}/{fn_s}") };
        let Some(target) = safe_join_extract(dest, &full) else { continue };
        if let Some(p) = target.parent() { fs::create_dir_all(p)?; }
        if data_off.checked_add(sz).map(|e| e > file_len).unwrap_or(true) {
            return Err(anyhow!("Corrupted BSA entry offset/size for {full}"));
        }
        f.seek(SeekFrom::Start(data_off))?;
        let mut to_read = sz;
        if embedded_names {
            let mut lb = [0u8; 1];
            f.read_exact(&mut lb)?;
            f.seek(SeekFrom::Current(lb[0] as i64))?;
            to_read = to_read.saturating_sub(1 + lb[0] as u64);
        }
        let mut out = BufWriter::with_capacity(BUF_SZ, File::create(&target)?);
        if is_comp && to_read >= 4 {
            let mut orig_sz_b = [0u8; 4];
            f.read_exact(&mut orig_sz_b)?;
            let comp_len = (to_read - 4) as usize;
            let mut raw = vec![0u8; comp_len];
            f.read_exact(&mut raw)?;
            if version >= 105 {
                let mut dec = lz4_flex::frame::FrameDecoder::new(&raw[..]);
                let n = std::io::copy(&mut dec, &mut out)
                    .map_err(|e| anyhow!("BSA LZ4 decompression failed for {full}: {e}"))?;
                bytes += n;
            } else {
                let mut dec = ZlibDecoder::new(&raw[..]);
                bytes += std::io::copy(&mut dec, &mut out)?;
            }
        } else {
            let mut lim = (&mut f).take(to_read);
            bytes += std::io::copy(&mut lim, &mut out)?;
        }
        out.flush()?;
        files += 1;
    }
    Ok((files, bytes))
}

// =====================================================================
// PHP PHAR (.phar) - Native Stub Skipper -> Manifest List & Extract
// =====================================================================
pub fn find_phar_offset(path: &Path) -> Option<usize> {
    let mut f = File::open(path).ok()?;
    let mut buf = vec![0u8; (1024 * 1024).min(f.metadata().ok()?.len() as usize)];
    let n = f.read(&mut buf).ok()?;
    let needle = b"__HALT_COMPILER();";
    let pos = buf[..n].windows(needle.len()).position(|w| w == needle)?;
    let mut off = pos + needle.len();
    // Skip optional ` ?>\r\n` sequence
    while off < n && matches!(buf[off], b' ' | b'?' | b'>' | b'\r' | b'\n') {
        off += 1;
    }
    Some(off)
}

pub fn list_phar(path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let Some(off) = find_phar_offset(path) else {
        return Err(anyhow!("PHAR manifest stub not found"));
    };
    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(off as u64))?;
    let mut m_hdr = [0u8; 10];
    f.read_exact(&mut m_hdr)?;
    let _manifest_len = u32::from_le_bytes([m_hdr[0], m_hdr[1], m_hdr[2], m_hdr[3]]);
    let num_files = u32::from_le_bytes([m_hdr[4], m_hdr[5], m_hdr[6], m_hdr[7]]) as usize;
    let mut alias_skip = [0u8; 6];
    f.read_exact(&mut alias_skip)?;
    let alias_len = u32::from_le_bytes([alias_skip[2], alias_skip[3], alias_skip[4], alias_skip[5]]) as i64;
    f.seek(SeekFrom::Current(alias_len))?;
    let mut meta_len_b = [0u8; 4];
    f.read_exact(&mut meta_len_b)?;
    let meta_len = u32::from_le_bytes(meta_len_b) as i64;
    f.seek(SeekFrom::Current(meta_len))?;

    let mut entries = Vec::with_capacity(num_files.min(50_000));
    let mut total_u = 0u64;
    for idx in 0..num_files.min(50_000) {
        let mut flen_b = [0u8; 4];
        if f.read_exact(&mut flen_b).is_err() { break; }
        let flen = u32::from_le_bytes(flen_b) as usize;
        let mut nb = vec![0u8; flen];
        if f.read_exact(&mut nb).is_err() { break; }
        let mut rec = [0u8; 24];
        if f.read_exact(&mut rec).is_err() { break; }
        let uncomp = u32::from_le_bytes([rec[0], rec[1], rec[2], rec[3]]) as u64;
        let comp = u32::from_le_bytes([rec[8], rec[9], rec[10], rec[11]]) as u64;
        let crc32 = u32::from_le_bytes([rec[12], rec[13], rec[14], rec[15]]);
        let e_meta = u32::from_le_bytes([rec[20], rec[21], rec[22], rec[23]]) as i64;
        if e_meta > 0 { f.seek(SeekFrom::Current(e_meta))?; }
        let full = normalize_archive_name(&String::from_utf8_lossy(&nb));
        let short = full.rsplit('/').next().unwrap_or(&full).to_string();
        total_u += uncomp;
        entries.push(ArchiveEntry {
            index: idx,
            path: full,
            raw_name_b64: String::new(),
            name: short,
            is_dir: false,
            size: uncomp,
            packed_size: comp,
            ratio: if uncomp > 0 { comp as f64 / uncomp as f64 * 100.0 } else { 100.0 },
            method: "PHAR".to_string(),
            modified: String::new(),
            crc32,
            encrypted: false,
            comment: String::new(),
            attributes: 0,
        });
    }
    let count = entries.len();
    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: "phar".to_string(),
        format_display: "PHP PHAR".to_string(),
        file_size,
        total_uncompressed: total_u,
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
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
    })
}

pub fn extract_phar(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    let Some(off) = find_phar_offset(path) else {
        return Err(anyhow!("PHAR manifest stub not found"));
    };
    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(off as u64))?;
    let mut m_hdr = [0u8; 4];
    f.read_exact(&mut m_hdr)?;
    let manifest_len = u32::from_le_bytes(m_hdr) as u64;
    let mut fcnt_b = [0u8; 4];
    f.read_exact(&mut fcnt_b)?;
    let num_files = u32::from_le_bytes(fcnt_b) as usize;
    let mut alias_skip = [0u8; 6];
    f.read_exact(&mut alias_skip)?;
    let alias_len = u32::from_le_bytes([alias_skip[2], alias_skip[3], alias_skip[4], alias_skip[5]]) as i64;
    f.seek(SeekFrom::Current(alias_len))?;
    let mut meta_len_b = [0u8; 4];
    f.read_exact(&mut meta_len_b)?;
    f.seek(SeekFrom::Current(u32::from_le_bytes(meta_len_b) as i64))?;

    let file_len = f.metadata()?.len();
    if num_files > 500_000 {
        return Err(anyhow!("PHAR file count exceeds safety limit"));
    }
    let mut recs = Vec::with_capacity(num_files.min(50_000));
    for _ in 0..num_files {
        let mut flen_b = [0u8; 4];
        f.read_exact(&mut flen_b)?;
        let flen = u32::from_le_bytes(flen_b) as usize;
        if flen > 65_536 {
            return Err(anyhow!("Corrupted PHAR filename length ({flen})"));
        }
        let mut nb = vec![0u8; flen];
        f.read_exact(&mut nb)?;
        let mut rec = [0u8; 24];
        f.read_exact(&mut rec)?;
        let comp = u32::from_le_bytes([rec[8], rec[9], rec[10], rec[11]]) as usize;
        if comp as u64 > file_len {
            return Err(anyhow!("Corrupted PHAR entry size ({comp}) exceeds file length"));
        }
        let flags = u32::from_le_bytes([rec[16], rec[17], rec[18], rec[19]]);
        let e_meta = u32::from_le_bytes([rec[20], rec[21], rec[22], rec[23]]) as i64;
        if e_meta > 0 { f.seek(SeekFrom::Current(e_meta))?; }
        recs.push((normalize_archive_name(&String::from_utf8_lossy(&nb)), comp, flags));
    }

    let data_start = off as u64 + 4 + manifest_len;
    f.seek(SeekFrom::Start(data_start))?;
    fs::create_dir_all(dest)?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    for (name, comp, flags) in recs {
        let mut raw = vec![0u8; comp];
        f.read_exact(&mut raw)?;
        let Some(target) = safe_join_extract(dest, &name) else { continue };
        if let Some(p) = target.parent() { fs::create_dir_all(p)?; }
        let mut out = BufWriter::with_capacity(256 * 1024, File::create(&target)?);
        if (flags & 0x1000) != 0 {
            let mut dec = flate2::read::DeflateDecoder::new(&raw[..]);
            bytes += std::io::copy(&mut dec, &mut out)?;
        } else if (flags & 0x2000) != 0 {
            let mut dec = bzip2::read::BzDecoder::new(&raw[..]);
            bytes += std::io::copy(&mut dec, &mut out)?;
        } else {
            out.write_all(&raw)?;
            bytes += raw.len() as u64;
        }
        out.flush()?;
        files += 1;
    }
    Ok((files, bytes))
}
