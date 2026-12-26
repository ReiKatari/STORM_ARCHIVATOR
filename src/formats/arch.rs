use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{anyhow, Result};
use flate2::read::ZlibDecoder;

use crate::engine::security::{decode_filename_bytes, normalize_archive_name, safe_join_extract};
use crate::models::{ArchiveEntry, ArchiveInfo};

const BUF_SZ: usize = 2 * 1024 * 1024;

#[cfg(target_os = "windows")]
fn hide_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000);
}
#[cfg(not(target_os = "windows"))]
fn hide_window(_cmd: &mut Command) {}

pub fn detect_external_freearc() -> Option<String> {
    let candidates = [
        r"C:\Program Files (x86)\FreeArc\bin\Arc.exe",
        r"C:\Program Files\FreeArc\bin\Arc.exe",
        r"C:\Program Files (x86)\FreeArc\bin\UnArc.exe",
        r"C:\Program Files\FreeArc\bin\UnArc.exe",
    ];
    for c in candidates {
        if Path::new(c).exists() {
            return Some(c.to_string());
        }
    }
    None
}

// =====================================================================
// Monolith / Lithtech LTAR (.arch, .arch00, .arch01, .arch05, .arch06)
// =====================================================================
struct LtarItem {
    path: String,
    offset: u64,
    comp_size: u64,
    uncomp_size: u64,
    flags: u32,
}

fn read_u32_le(r: &mut impl Read) -> Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn read_u64_le(r: &mut impl Read) -> Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

fn read_cstr(buf: &[u8], off: usize) -> String {
    if off >= buf.len() {
        return String::new();
    }
    let slice = &buf[off..];
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).into_owned()
}

fn parse_ltar(path: &Path) -> Result<(u32, Vec<LtarItem>)> {
    let f = File::open(path)?;
    let file_len = f.metadata()?.len();
    let mut r = BufReader::with_capacity(1024 * 1024, f);
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic)?;
    if &magic != b"LTAR" {
        return Err(anyhow!("Not an LTAR (.arch) container"));
    }
    let version = read_u32_le(&mut r)?;
    let str_table_size = read_u32_le(&mut r)? as usize;
    let folder_count = read_u32_le(&mut r)? as usize;
    let file_count = read_u32_le(&mut r)? as usize;
    // Skip reserved header fields (version 3/4/5/6 variations)
    // Standard LTAR v3/v4: 48-byte header (magic, ver, str_sz, dirs, files, unk1, unk2, unk3, 16-byte hash/padding)
    let header_size: u64 = match version {
        3 | 4 => 48,
        _ => 48,
    };
    let min_needed = header_size
        .saturating_add(str_table_size as u64)
        .saturating_add((file_count as u64).saturating_mul(32))
        .saturating_add((folder_count as u64).saturating_mul(16));
    if str_table_size > 64 * 1024 * 1024
        || folder_count > 500_000
        || file_count > 2_000_000
        || min_needed > file_len
    {
        return Err(anyhow!("Unsupported or corrupted LTAR header (v{version})"));
    }
    r.seek(SeekFrom::Start(header_size))?;
    let mut str_buf = vec![0u8; str_table_size];
    r.read_exact(&mut str_buf)?;

    // Read file records first or folder records depending on layout (standard Lithtech LTAR: files then folders)
    let mut raw_files: Vec<(usize, u64, u64, u64, u32)> = Vec::with_capacity(file_count);
    for _ in 0..file_count {
        let name_off = read_u32_le(&mut r)? as usize;
        let data_off = read_u64_le(&mut r)?;
        let comp_sz = read_u64_le(&mut r)?;
        let uncomp_sz = read_u64_le(&mut r)?;
        let flags = read_u32_le(&mut r)?;
        raw_files.push((name_off, data_off, comp_sz, uncomp_sz, flags));
    }

    // Folder records: (name_off, next_sib, first_child, file_count)
    let mut folder_paths = vec![String::new(); folder_count];
    let mut file_prefixes = vec![String::new(); file_count];
    let mut folder_meta: Vec<(usize, i32, i32, usize)> = Vec::with_capacity(folder_count);
    for _ in 0..folder_count {
        let name_off = read_u32_le(&mut r)? as usize;
        let first_child = read_u32_le(&mut r)? as i32;
        let next_sib = read_u32_le(&mut r)? as i32;
        let fcount = read_u32_le(&mut r)? as usize;
        folder_meta.push((name_off, first_child, next_sib, fcount));
    }

    // Walk folder tree safely with depth guard to assemble paths
    if folder_count > 0 {
        let mut stack = vec![(0usize, String::new(), 0usize)];
        let mut file_cursor = 0usize;
        let mut visited = vec![false; folder_count];
        while let Some((fi, parent, depth)) = stack.pop() {
            if fi >= folder_count || visited[fi] || depth > 64 {
                continue;
            }
            visited[fi] = true;
            let (name_off, first_child, next_sib, fcount) = folder_meta[fi];
            let seg = read_cstr(&str_buf, name_off);
            let full_dir = if seg.is_empty() || seg == "." {
                parent.clone()
            } else if parent.is_empty() {
                seg
            } else {
                format!("{parent}/{seg}")
            };
            folder_paths[fi] = full_dir.clone();
            for _ in 0..fcount {
                if file_cursor < file_count {
                    file_prefixes[file_cursor] = full_dir.clone();
                    file_cursor += 1;
                }
            }
            if next_sib >= 0 && (next_sib as usize) < folder_count {
                stack.push((next_sib as usize, parent, depth));
            }
            if first_child >= 0 && (first_child as usize) < folder_count {
                stack.push((first_child as usize, full_dir, depth + 1));
            }
        }
    }

    let mut items = Vec::with_capacity(file_count);
    for (i, (name_off, data_off, comp_sz, uncomp_sz, flags)) in raw_files.into_iter().enumerate() {
        let fname = read_cstr(&str_buf, name_off);
        if fname.is_empty() || data_off.saturating_add(comp_sz) > file_len {
            continue;
        }
        let pref = &file_prefixes[i];
        let full = if pref.is_empty() { fname } else { format!("{pref}/{fname}") };
        let norm = normalize_archive_name(&full);
        if norm.is_empty() {
            continue;
        }
        items.push(LtarItem {
            path: norm,
            offset: data_off,
            comp_size: comp_sz,
            uncomp_size: if uncomp_sz == 0 { comp_sz } else { uncomp_sz },
            flags,
        });
    }
    Ok((version, items))
}

pub fn list_ltar(path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let (ver, items) = parse_ltar(path)?;
    let mut total_u = 0u64;
    let mut total_p = 0u64;
    let entries: Vec<ArchiveEntry> = items
        .into_iter()
        .enumerate()
        .map(|(idx, it)| {
            total_u += it.uncomp_size;
            total_p += it.comp_size;
            let short = it.path.rsplit('/').next().unwrap_or(&it.path).to_string();
            let method = if (it.flags & 1) != 0 || it.comp_size != it.uncomp_size {
                format!("LTAR v{ver}/Zlib")
            } else {
                format!("LTAR v{ver}/Store")
            };
            ArchiveEntry {
                index: idx,
                path: it.path,
                raw_name_b64: String::new(),
                name: short,
                is_dir: false,
                size: it.uncomp_size,
                packed_size: it.comp_size,
                ratio: if it.uncomp_size > 0 { it.comp_size as f64 / it.uncomp_size as f64 * 100.0 } else { 100.0 },
                method,
                modified: String::new(),
                crc32: 0,
                encrypted: false,
                comment: String::new(),
                attributes: it.flags,
            }
        })
        .collect();
    let count = entries.len();
    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: "arch".to_string(),
        format_display: format!("ARCH (LTAR v{ver})"),
        file_size,
        total_uncompressed: total_u,
        total_packed: total_p,
        ratio: if total_u > 0 { total_p as f64 / total_u as f64 * 100.0 } else { 100.0 },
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

pub fn extract_ltar(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    let (_ver, items) = parse_ltar(path)?;
    fs::create_dir_all(dest)?;
    let mut f = File::open(path)?;
    let mut files = 0usize;
    let mut bytes = 0u64;

    for it in items {
        let Some(target) = safe_join_extract(dest, &it.path) else { continue };
        if let Some(p) = target.parent() {
            fs::create_dir_all(p)?;
        }
        f.seek(SeekFrom::Start(it.offset))?;
        let mut raw = vec![0u8; it.comp_size as usize];
        f.read_exact(&mut raw)?;
        let mut out = BufWriter::with_capacity(BUF_SZ, File::create(&target)?);
        if (it.flags & 1) != 0 && it.comp_size != it.uncomp_size {
            let mut dec = ZlibDecoder::new(&raw[..]).take(it.uncomp_size.saturating_add(1024 * 1024));
            let n = std::io::copy(&mut dec, &mut out)
                .map_err(|e| anyhow!("LTAR zlib decompression failed for {}: {e}", it.path))?;
            bytes += n;
        } else {
            out.write_all(&raw)?;
            bytes += raw.len() as u64;
        }
        out.flush()?;
        files += 1;
    }
    Ok((files, bytes))
}

// =====================================================================
// Classic SEA ARC (.arc) native list + extract (Store & RLE90)
// =====================================================================
struct SeaArcItem {
    name: String,
    method: u8,
    comp_size: u32,
    uncomp_size: u32,
    crc16: u16,
    data_offset: u64,
}

fn rle90_decode(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len().saturating_mul(2));
    let mut last = 0u8;
    let mut i = 0;
    while i < src.len() {
        let b = src[i];
        i += 1;
        if b == 0x90 {
            if i >= src.len() { break; }
            let count = src[i] as usize;
            i += 1;
            if count == 0 {
                out.push(0x90);
                last = 0x90;
            } else {
                for _ in 1..count {
                    out.push(last);
                }
            }
        } else {
            out.push(b);
            last = b;
        }
    }
    out
}

fn parse_sea_arc(path: &Path) -> Result<Vec<SeaArcItem>> {
    let mut f = File::open(path)?;
    let file_len = f.metadata()?.len();
    let mut out = Vec::new();
    loop {
        let mut marker = [0u8; 2];
        if f.read_exact(&mut marker).is_err() { break; }
        if marker[0] != 0x1A { break; }
        let method = marker[1];
        if method == 0 { break; } // end-of-archive marker
        if method > 127 { return Err(anyhow!("Extended SEA ARC method {method} not supported")); }

        let mut name_buf = [0u8; 13];
        f.read_exact(&mut name_buf)?;
        let name_end = name_buf.iter().position(|&b| b == 0).unwrap_or(name_buf.len());
        let name = decode_filename_bytes(&name_buf[..name_end], false, None);

        let mut meta = [0u8; 10];
        f.read_exact(&mut meta)?;
        let comp_size = u32::from_le_bytes([meta[0], meta[1], meta[2], meta[3]]);
        let crc16 = u16::from_le_bytes([meta[8], meta[9]]);
        let uncomp_size = if method == 1 {
            comp_size
        } else {
            let mut ub = [0u8; 4];
            f.read_exact(&mut ub)?;
            u32::from_le_bytes(ub)
        };
        let data_offset = f.stream_position()?;
        if data_offset + comp_size as u64 > file_len { break; }
        out.push(SeaArcItem {
            name: normalize_archive_name(&name),
            method,
            comp_size,
            uncomp_size,
            crc16,
            data_offset,
        });
        f.seek(SeekFrom::Current(comp_size as i64))?;
    }
    Ok(out)
}

pub fn list_sea_arc(path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let items = parse_sea_arc(path)?;
    let mut total_u = 0u64;
    let mut total_p = 0u64;
    let entries: Vec<ArchiveEntry> = items
        .into_iter()
        .enumerate()
        .map(|(idx, it)| {
            total_u += it.uncomp_size as u64;
            total_p += it.comp_size as u64;
            let short = it.name.rsplit('/').next().unwrap_or(&it.name).to_string();
            let method = match it.method {
                1 | 2 => "ARC Store".to_string(),
                3 => "ARC Packed (RLE)".to_string(),
                4 => "ARC Squeezed".to_string(),
                5..=8 => "ARC Crunched".to_string(),
                9 => "ARC Squashed".to_string(),
                m => format!("ARC M{m}"),
            };
            ArchiveEntry {
                index: idx,
                path: it.name,
                raw_name_b64: String::new(),
                name: short,
                is_dir: false,
                size: it.uncomp_size as u64,
                packed_size: it.comp_size as u64,
                ratio: if it.uncomp_size > 0 { it.comp_size as f64 / it.uncomp_size as f64 * 100.0 } else { 100.0 },
                method,
                modified: String::new(),
                crc32: it.crc16 as u32,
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
        format: "arc".to_string(),
        format_display: "SEA ARC".to_string(),
        file_size,
        total_uncompressed: total_u,
        total_packed: total_p,
        ratio: if total_u > 0 { total_p as f64 / total_u as f64 * 100.0 } else { 100.0 },
        entry_count: count,
        file_count: count,
        dir_count: 0,
        comment: String::new(),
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

pub fn extract_sea_arc(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    let items = parse_sea_arc(path)?;
    fs::create_dir_all(dest)?;
    let mut f = File::open(path)?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    let mut had_unsupported = false;

    for it in items {
        let Some(target) = safe_join_extract(dest, &it.name) else { continue };
        if matches!(it.method, 1..=3) {
            if let Some(p) = target.parent() { fs::create_dir_all(p)?; }
            f.seek(SeekFrom::Start(it.data_offset))?;
            let mut raw = vec![0u8; it.comp_size as usize];
            f.read_exact(&mut raw)?;
            let data = if it.method == 3 { rle90_decode(&raw) } else { raw };
            let mut out = BufWriter::with_capacity(BUF_SZ, File::create(&target)?);
            out.write_all(&data)?;
            out.flush()?;
            files += 1;
            bytes += data.len() as u64;
        } else {
            had_unsupported = true;
        }
    }
    if had_unsupported && files == 0 {
        return Err(anyhow!("Compressed SEA ARC entry requires external FreeArc/7z bridge"));
    }
    Ok((files, bytes))
}

// =====================================================================
// FreeArc (.arc / .arch / .wrc) external bridge
// =====================================================================
pub fn list_freearc(path: &Path) -> Result<ArchiveInfo> {
    let Some(exe) = detect_external_freearc() else {
        return Err(anyhow!("FreeArc (.arc/.arch) requires Arc.exe or UnArc.exe installed"));
    };
    let mut cmd = Command::new(exe);
    hide_window(&mut cmd);
    cmd.arg("l").arg(path);
    let out = cmd.output()?;
    if !out.status.success() {
        return Err(anyhow!("FreeArc list failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let file_size = fs::metadata(path)?.len();
    let mut entries = Vec::new();
    let mut in_table = false;
    let mut idx = 0usize;
    let mut total_u = 0u64;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("----") {
            in_table = !in_table;
            continue;
        }
        if !in_table || t.is_empty() { continue; }
        let cols: Vec<&str> = t.split_whitespace().collect();
        if cols.len() >= 4 {
            let name = normalize_archive_name(cols[cols.len() - 1]);
            let sz: u64 = cols.get(cols.len() - 2).and_then(|s| s.parse().ok()).unwrap_or(0);
            total_u += sz;
            let short = name.rsplit('/').next().unwrap_or(&name).to_string();
            entries.push(ArchiveEntry {
                index: idx,
                path: name,
                raw_name_b64: String::new(),
                name: short,
                is_dir: false,
                size: sz,
                packed_size: 0,
                ratio: 0.0,
                method: "FreeArc".to_string(),
                modified: String::new(),
                crc32: 0,
                encrypted: false,
                comment: String::new(),
                attributes: 0,
            });
            idx += 1;
        }
    }
    let count = entries.len();
    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: "arc".to_string(),
        format_display: "FreeArc".to_string(),
        file_size,
        total_uncompressed: total_u,
        total_packed: file_size,
        ratio: if total_u > 0 { file_size as f64 / total_u as f64 * 100.0 } else { 100.0 },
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

pub fn extract_freearc(path: &Path, dest: &Path, password: &str) -> Result<(usize, u64)> {
    let Some(exe) = detect_external_freearc() else {
        return Err(anyhow!("FreeArc (.arc/.arch) requires Arc.exe or UnArc.exe installed"));
    };
    fs::create_dir_all(dest)?;
    let mut cmd = Command::new(exe);
    hide_window(&mut cmd);
    cmd.arg("x").arg("-o+");
    if !password.is_empty() {
        cmd.arg(format!("-p{password}"));
    }
    cmd.arg(path).arg(format!("-dp{}", dest.display()));
    let out = cmd.stdout(Stdio::null()).stderr(Stdio::piped()).output()?;
    if !out.status.success() {
        return Err(anyhow!("FreeArc extract failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok((1, fs::metadata(path).map(|m| m.len()).unwrap_or(0)))
}
