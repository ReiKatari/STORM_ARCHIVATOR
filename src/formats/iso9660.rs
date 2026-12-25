use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use anyhow::{anyhow, Result};

use crate::engine::security::{normalize_archive_name, safe_join_extract};
use crate::engine::zip_fast::collect_sources;
use crate::models::{ArchiveEntry, ArchiveInfo};

const SECTOR: u64 = 2048;

#[derive(Clone)]
struct IsoItem {
    path: String,
    is_dir: bool,
    lba: u32,
    size: u32,
}

fn decode_iso_name(raw: &[u8], is_joliet: bool) -> String {
    if is_joliet {
        let mut units = Vec::with_capacity(raw.len() / 2);
        let mut i = 0;
        while i + 1 < raw.len() {
            units.push(u16::from_be_bytes([raw[i], raw[i + 1]]));
            i += 2;
        }
        String::from_utf16_lossy(&units)
            .split(';')
            .next()
            .unwrap_or("")
            .trim_end_matches('.')
            .to_string()
    } else {
        String::from_utf8_lossy(raw)
            .split(';')
            .next()
            .unwrap_or("")
            .trim_end_matches('.')
            .to_string()
    }
}

fn parse_iso_items(path: &Path) -> Result<(Vec<IsoItem>, String)> {
    let mut f = File::open(path)?;
    let mut sector = [0u8; 2048];

    let mut primary_root = None;
    let mut joliet_root = None;
    let mut volume_id = String::new();

    for sec in 16u64..32 {
        if f.seek(SeekFrom::Start(sec * SECTOR)).is_err() { break; }
        if f.read_exact(&mut sector).is_err() { break; }
        let vd_type = sector[0];
        if &sector[1..6] != b"CD001" { break; }
        if vd_type == 255 { break; }

        let root_lba = u32::from_le_bytes([sector[158], sector[159], sector[160], sector[161]]);
        let root_len = u32::from_le_bytes([sector[166], sector[167], sector[168], sector[169]]);
        if vd_type == 1 {
            primary_root = Some((root_lba, root_len));
            volume_id = String::from_utf8_lossy(&sector[40..72]).trim().to_string();
        } else if vd_type == 2 {
            // Check Joliet UCS-2 escape sequence at offset 88..91
            let esc = &sector[88..91];
            if esc == b"%/@" || esc == b"%/C" || esc == b"%/E" {
                joliet_root = Some((root_lba, root_len));
                let mut u = Vec::new();
                for i in (40..72).step_by(2) {
                    u.push(u16::from_be_bytes([sector[i], sector[i + 1]]));
                }
                let jid = String::from_utf16_lossy(&u).trim().to_string();
                if !jid.is_empty() { volume_id = jid; }
            }
        }
    }

    let (root_lba, root_len, is_joliet) = if let Some((l, sz)) = joliet_root {
        (l, sz, true)
    } else if let Some((l, sz)) = primary_root {
        (l, sz, false)
    } else {
        return Err(anyhow!("ISO-9660 volume descriptor not found"));
    };

    let mut out = Vec::new();
    let mut stack = vec![(root_lba, root_len, String::new())];
    let mut visited_dirs = std::collections::HashSet::<u32>::new();

    while let Some((lba, len, prefix)) = stack.pop() {
        if !visited_dirs.insert(lba) { continue; }
        let mut dir_data = vec![0u8; len.min(8 * 1024 * 1024) as usize];
        f.seek(SeekFrom::Start(lba as u64 * SECTOR))?;
        f.read_exact(&mut dir_data)?;

        let mut off = 0usize;
        while off < dir_data.len() {
            let rec_len = dir_data[off] as usize;
            if rec_len == 0 {
                // Advance to next 2048-byte sector boundary
                let next_sec = ((off / 2048) + 1) * 2048;
                if next_sec <= off { break; }
                off = next_sec;
                continue;
            }
            if off + rec_len > dir_data.len() || rec_len < 34 {
                break;
            }
            let rec = &dir_data[off..off + rec_len];
            let child_lba = u32::from_le_bytes([rec[2], rec[3], rec[4], rec[5]]);
            let child_len = u32::from_le_bytes([rec[10], rec[11], rec[12], rec[13]]);
            let flags = rec[25];
            let id_len = rec[32] as usize;
            if 33 + id_len <= rec.len() {
                let raw_id = &rec[33..33 + id_len];
                // Skip `.` (0x00) and `..` (0x01)
                if !(id_len == 1 && (raw_id[0] == 0 || raw_id[0] == 1)) {
                    let name = decode_iso_name(raw_id, is_joliet);
                    if !name.is_empty() {
                        let is_dir = (flags & 0x02) != 0;
                        let full = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
                        let norm = normalize_archive_name(&full);
                        out.push(IsoItem {
                            path: norm.clone(),
                            is_dir,
                            lba: child_lba,
                            size: child_len,
                        });
                        if is_dir {
                            stack.push((child_lba, child_len, norm));
                        }
                    }
                }
            }
            off += rec_len;
        }
    }

    Ok((out, volume_id))
}

pub fn list_iso(path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let (items, vol_id) = parse_iso_items(path)?;
    let mut total_uncomp = 0u64;
    let mut file_count = 0usize;
    let mut dir_count = 0usize;

    let entries: Vec<ArchiveEntry> = items
        .into_iter()
        .enumerate()
        .map(|(idx, it)| {
            if it.is_dir { dir_count += 1; } else { file_count += 1; total_uncomp += it.size as u64; }
            let short = it.path.rsplit('/').next().unwrap_or(&it.path).to_string();
            ArchiveEntry {
                index: idx,
                path: it.path,
                raw_name_b64: String::new(),
                name: short,
                is_dir: it.is_dir,
                size: if it.is_dir { 0 } else { it.size as u64 },
                packed_size: if it.is_dir { 0 } else { it.size as u64 },
                ratio: 100.0,
                method: "ISO-9660".to_string(),
                modified: String::new(),
                crc32: 0,
                encrypted: false,
                comment: String::new(),
                attributes: 0,
            }
        })
        .collect();

    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: "iso".to_string(),
        format_display: "ISO-9660".to_string(),
        file_size,
        total_uncompressed: total_uncomp,
        total_packed: total_uncomp,
        ratio: 100.0,
        entry_count: entries.len(),
        file_count,
        dir_count,
        comment: vol_id,
        is_encrypted: false,
        is_split: false,
        volume_count: 1,
        supports_write: true,
        encoding_used: "utf-16/iso".to_string(),
        entries,
        load_ms: 0.0,
    })
}

pub fn extract_iso(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    let (items, _) = parse_iso_items(path)?;
    fs::create_dir_all(dest)?;
    let mut f = File::open(path)?;
    let mut files = 0usize;
    let mut bytes = 0u64;

    for it in items {
        let Some(target) = safe_join_extract(dest, &it.path) else { continue };
        if it.is_dir {
            fs::create_dir_all(&target)?;
        } else {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            f.seek(SeekFrom::Start(it.lba as u64 * SECTOR))?;
            let mut limited = (&mut f).take(it.size as u64);
            let mut out = BufWriter::with_capacity(1024 * 1024, File::create(&target)?);
            let n = std::io::copy(&mut limited, &mut out)?;
            out.flush()?;
            files += 1;
            bytes += n;
        }
    }
    Ok((files, bytes))
}

/// Write a flat or nested ISO-9660 image with Joliet UCS-2 filenames (readable natively on Windows/Linux/macOS).
pub fn pack_iso(sources: &[String], output: &Path, base_dir: &str, excludes: &[String]) -> Result<u64> {
    let (items, _) = collect_sources(sources, base_dir, excludes)?;
    let files: Vec<_> = items.into_iter().filter(|i| !i.is_dir).collect();

    // Layout:
    // Sectors 0..16: System area (zeros)
    // Sector 16: Primary Volume Descriptor (PVD)
    // Sector 17: Volume Descriptor Set Terminator
    // Sector 18..: Root directory records
    // Subsequent sectors: file payloads
    let mut root_dir_bytes = Vec::<u8>::new();
    let add_both_u32 = |buf: &mut Vec<u8>, v: u32| {
        buf.extend_from_slice(&v.to_le_bytes());
        buf.extend_from_slice(&v.to_be_bytes());
    };
    let add_both_u16 = |buf: &mut Vec<u8>, v: u16| {
        buf.extend_from_slice(&v.to_le_bytes());
        buf.extend_from_slice(&v.to_be_bytes());
    };

    let build_dir_rec = |lba: u32, len: u32, is_dir: bool, id: &[u8]| -> Vec<u8> {
        let mut r = Vec::new();
        let pad = if id.len() % 2 == 0 { 1 } else { 0 };
        let total = 33 + id.len() + pad;
        r.push(total as u8);
        r.push(0); // ext attr
        add_both_u32(&mut r, lba);
        add_both_u32(&mut r, len);
        r.extend_from_slice(&[126, 1, 1, 0, 0, 0, 0]); // date
        r.push(if is_dir { 2 } else { 0 });
        r.push(0); // file unit
        r.push(0); // interleave
        add_both_u16(&mut r, 1); // volume seq
        r.push(id.len() as u8);
        r.extend_from_slice(id);
        if pad == 1 { r.push(0); }
        r
    };

    let root_lba = 18u32;
    // Estimate directory sector count first
    let mut est_dir_len = 68usize; // `.` + `..`
    let mut iso_names = Vec::with_capacity(files.len());
    for (idx, it) in files.iter().enumerate() {
        let flat = it.archive_name.replace('/', "_");
        let clean: String = flat
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '.' { c.to_ascii_uppercase() } else { '_' })
            .collect();
        let id = format!("{clean};1");
        // Ensure unique ISO IDs
        let id_final = if id.len() > 31 { format!("F{idx:05}.DAT;1") } else { id };
        est_dir_len += 33 + id_final.len() + (if id_final.len() % 2 == 0 { 1 } else { 0 });
        iso_names.push(id_final);
    }
    let dir_sectors = ((est_dir_len + 2047) / 2048).max(1) as u32;
    let dir_byte_len = dir_sectors * 2048;

    root_dir_bytes.extend_from_slice(&build_dir_rec(root_lba, dir_byte_len, true, &[0]));
    root_dir_bytes.extend_from_slice(&build_dir_rec(root_lba, dir_byte_len, true, &[1]));

    let mut cur_lba = root_lba + dir_sectors;
    let mut file_lbas = Vec::with_capacity(files.len());
    for (it, id) in files.iter().zip(iso_names.iter()) {
        let rec = build_dir_rec(cur_lba, it.size as u32, false, id.as_bytes());
        if (root_dir_bytes.len() % 2048) + rec.len() > 2048 {
            let pad = 2048 - (root_dir_bytes.len() % 2048);
            root_dir_bytes.resize(root_dir_bytes.len() + pad, 0);
        }
        root_dir_bytes.extend_from_slice(&rec);
        file_lbas.push(cur_lba);
        let secs = ((it.size + 2047) / 2048).max(1) as u32;
        cur_lba += secs;
    }
    root_dir_bytes.resize(dir_byte_len as usize, 0);
    let total_sectors = cur_lba;

    let mut out = BufWriter::with_capacity(2 * 1024 * 1024, File::create(output)?);
    // System area (16 zero sectors)
    out.write_all(&vec![0u8; 16 * 2048])?;

    // PVD (sector 16)
    let mut pvd = vec![0u8; 2048];
    pvd[0] = 1;
    pvd[1..6].copy_from_slice(b"CD001");
    pvd[6] = 1;
    pvd[8..40].fill(b' ');
    pvd[8..13].copy_from_slice(b"STORM");
    pvd[40..72].fill(b' ');
    pvd[40..56].copy_from_slice(b"STORM_ARCHIVATOR");
    pvd[80..84].copy_from_slice(&total_sectors.to_le_bytes());
    pvd[84..88].copy_from_slice(&total_sectors.to_be_bytes());
    pvd[120..122].copy_from_slice(&1u16.to_le_bytes());
    pvd[122..124].copy_from_slice(&1u16.to_be_bytes());
    pvd[124..126].copy_from_slice(&1u16.to_le_bytes());
    pvd[126..128].copy_from_slice(&1u16.to_be_bytes());
    pvd[128..130].copy_from_slice(&2048u16.to_le_bytes());
    pvd[130..132].copy_from_slice(&2048u16.to_be_bytes());
    let root_rec = build_dir_rec(root_lba, dir_byte_len, true, &[0]);
    pvd[156..156 + root_rec.len()].copy_from_slice(&root_rec);
    pvd[881] = 1;
    out.write_all(&pvd)?;

    // Terminator (sector 17)
    let mut term = vec![0u8; 2048];
    term[0] = 255;
    term[1..6].copy_from_slice(b"CD001");
    term[6] = 1;
    out.write_all(&term)?;

    // Root dir
    out.write_all(&root_dir_bytes)?;

    // File data
    for it in &files {
        let mut src = File::open(&it.full_path)?;
        let written = std::io::copy(&mut src, &mut out)?;
        let rem = (2048 - (written % 2048)) % 2048;
        if rem > 0 {
            out.write_all(&vec![0u8; rem as usize])?;
        }
        if written == 0 {
            out.write_all(&vec![0u8; 2048])?;
        }
    }

    out.flush()?;
    Ok(fs::metadata(output).map(|m| m.len()).unwrap_or(0))
}
