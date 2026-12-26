use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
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
    let file_len = f.metadata()?.len();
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
        let dir_byte_off = (lba as u64).checked_mul(SECTOR).ok_or_else(|| anyhow!("ISO LBA overflow"))?;
        let capped_len = (len.min(8 * 1024 * 1024)) as u64;
        if dir_byte_off.checked_add(capped_len).map(|e| e > file_len).unwrap_or(true) {
            return Err(anyhow!("Corrupted ISO directory extent at LBA {lba}"));
        }
        let mut dir_data = vec![0u8; capped_len as usize];
        f.seek(SeekFrom::Start(dir_byte_off))?;
        f.read_exact(&mut dir_data)?;

        let mut off = 0usize;
        while off < dir_data.len() {
            let rec_len = dir_data[off] as usize;
            if rec_len == 0 {
                let next_sec = ((off / 2048) + 1) * 2048;
                if next_sec <= off { break; }
                off = next_sec;
                continue;
            }
            if off + rec_len > dir_data.len() || rec_len < 34 { break; }
            let rec = &dir_data[off..off + rec_len];
            let child_lba = u32::from_le_bytes([rec[2], rec[3], rec[4], rec[5]]);
            let child_len = u32::from_le_bytes([rec[10], rec[11], rec[12], rec[13]]);
            let flags = rec[25];
            let id_len = rec[32] as usize;
            if 33 + id_len <= rec.len() {
                let raw_id = &rec[33..33 + id_len];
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
                method: "ISO-9660/Joliet".to_string(),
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
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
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
            let mut out = BufWriter::with_capacity(2 * 1024 * 1024, File::create(&target)?);
            let n = std::io::copy(&mut limited, &mut out)?;
            out.flush()?;
            files += 1;
            bytes += n;
        }
    }
    Ok((files, bytes))
}

#[derive(Default)]
struct DirNode {
    subdirs: BTreeMap<String, usize>,
    files: Vec<(String, std::path::PathBuf, u64)>,
}

fn add_both_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
    buf.extend_from_slice(&v.to_be_bytes());
}
fn add_both_u16(buf: &mut Vec<u8>, v: u16) {
    buf.extend_from_slice(&v.to_le_bytes());
    buf.extend_from_slice(&v.to_be_bytes());
}
fn build_dir_rec(lba: u32, len: u32, is_dir: bool, id: &[u8]) -> Vec<u8> {
    let mut r = Vec::new();
    let pad = if id.len() % 2 == 0 { 1 } else { 0 };
    let total = 33 + id.len() + pad;
    r.push(total as u8);
    r.push(0);
    add_both_u32(&mut r, lba);
    add_both_u32(&mut r, len);
    r.extend_from_slice(&[126, 1, 1, 0, 0, 0, 0]);
    r.push(if is_dir { 2 } else { 0 });
    r.push(0);
    r.push(0);
    add_both_u16(&mut r, 1);
    r.push(id.len() as u8);
    r.extend_from_slice(id);
    if pad == 1 { r.push(0); }
    r
}
fn encode_utf16be(s: &str, max_bytes: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 2);
    for u in s.encode_utf16() {
        if out.len() + 2 > max_bytes { break; }
        out.extend_from_slice(&u.to_be_bytes());
    }
    out
}

/// Write a real hierarchical ISO-9660 image with BOTH Primary (ISO-9660) and
/// Joliet UCS-2BE Supplementary Volume Descriptor (preserving nested dirs & Unicode!).
pub fn pack_iso(sources: &[String], output: &Path, base_dir: &str, excludes: &[String]) -> Result<u64> {
    let (items, _) = collect_sources(sources, base_dir, excludes)?;
    let mut dirs: Vec<DirNode> = vec![DirNode::default()];
    let mut parents: Vec<usize> = vec![0];

    for it in items {
        let segs: Vec<&str> = it.archive_name.trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();
        if segs.is_empty() { continue; }
        let mut cur = 0usize;
        let last_idx = segs.len() - 1;
        for (i, seg) in segs.iter().enumerate() {
            if i < last_idx || it.is_dir {
                let next = if let Some(&id) = dirs[cur].subdirs.get(*seg) {
                    id
                } else {
                    let id = dirs.len();
                    dirs.push(DirNode::default());
                    parents.push(cur);
                    dirs[cur].subdirs.insert((*seg).to_string(), id);
                    id
                };
                cur = next;
            } else {
                dirs[cur].files.push(((*seg).to_string(), it.full_path.clone(), it.size));
            }
        }
    }

    // Build sector-padded directory record stream for either ASCII (PVD) or Joliet UCS-2BE (SVD)
    let est_dir_sectors = |is_joliet: bool| -> Vec<u32> {
        dirs.iter()
            .map(|node| {
                let mut bytes_used = 68usize; // `.` + `..`
                for name in node.subdirs.keys() {
                    let id_len = if is_joliet {
                        encode_utf16be(name, 128).len()
                    } else {
                        name.len().min(30).max(1)
                    };
                    let rec = 33 + id_len + (if id_len % 2 == 0 { 1 } else { 0 });
                    if (bytes_used % 2048) + rec > 2048 { bytes_used += 2048 - (bytes_used % 2048); }
                    bytes_used += rec;
                }
                for (i, (name, _, _)) in node.files.iter().enumerate() {
                    let _ = i;
                    let id_len = if is_joliet {
                        encode_utf16be(&format!("{name};1"), 128).len()
                    } else {
                        (name.len().min(28) + 2).max(3)
                    };
                    let rec = 33 + id_len + (if id_len % 2 == 0 { 1 } else { 0 });
                    if (bytes_used % 2048) + rec > 2048 { bytes_used += 2048 - (bytes_used % 2048); }
                    bytes_used += rec;
                }
                ((bytes_used + 2047) / 2048).max(1) as u32
            })
            .collect()
    };

    let pvd_dir_secs = est_dir_sectors(false);
    let svd_dir_secs = est_dir_sectors(true);

    // Sectors 0..16: zero area, 16: PVD, 17: SVD (Joliet), 18: Terminator
    let mut cur_lba = 19u32;
    let mut pvd_lbas = Vec::with_capacity(dirs.len());
    for &sc in &pvd_dir_secs {
        pvd_lbas.push(cur_lba);
        cur_lba += sc;
    }
    let mut svd_lbas = Vec::with_capacity(dirs.len());
    for &sc in &svd_dir_secs {
        svd_lbas.push(cur_lba);
        cur_lba += sc;
    }

    // Assign file LBAs (shared payload blocks between PVD and SVD!) with strict 4 GiB / LBA overflow checks
    let mut file_lbas: Vec<Vec<u32>> = Vec::with_capacity(dirs.len());
    let mut ordered_payloads: Vec<(std::path::PathBuf, u64)> = Vec::new();
    for node in &dirs {
        let mut v = Vec::with_capacity(node.files.len());
        for (fname, path, sz) in &node.files {
            if *sz > u32::MAX as u64 {
                return Err(anyhow!("ISO-9660 Level 1/Joliet single file limit (4 GiB) exceeded by {fname}"));
            }
            v.push(cur_lba);
            let secs = ((*sz + 2047) / 2048).max(1) as u32;
            cur_lba = cur_lba.checked_add(secs).ok_or_else(|| anyhow!("ISO image sector count overflow"))?;
            ordered_payloads.push((path.clone(), *sz));
        }
        file_lbas.push(v);
    }
    let total_sectors = cur_lba;

    let build_tree_bytes = |is_joliet: bool, dir_lbas: &[u32], dir_secs: &[u32]| -> Vec<u8> {
        let mut all = Vec::new();
        for (di, node) in dirs.iter().enumerate() {
            let mut db = Vec::new();
            let my_lba = dir_lbas[di];
            let my_len = dir_secs[di] * 2048;
            let par = parents[di];
            db.extend_from_slice(&build_dir_rec(my_lba, my_len, true, &[0]));
            db.extend_from_slice(&build_dir_rec(dir_lbas[par], dir_secs[par] * 2048, true, &[1]));

            for (sub_idx, (sname, &cid)) in node.subdirs.iter().enumerate() {
                let id_bytes = if is_joliet {
                    encode_utf16be(sname, 128)
                } else {
                    let clean: String = sname.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect();
                    let s = if clean.len() > 28 || clean.is_empty() { format!("D{di}_{sub_idx}") } else { clean };
                    s.into_bytes()
                };
                let rec = build_dir_rec(dir_lbas[cid], dir_secs[cid] * 2048, true, &id_bytes);
                if (db.len() % 2048) + rec.len() > 2048 {
                    let pad = 2048 - (db.len() % 2048);
                    db.resize(db.len() + pad, 0);
                }
                db.extend_from_slice(&rec);
            }
            for (fi, (fname, _, fsz)) in node.files.iter().enumerate() {
                let id_bytes = if is_joliet {
                    encode_utf16be(&format!("{fname};1"), 128)
                } else {
                    let clean: String = fname.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '_' { c.to_ascii_uppercase() } else { '_' }).collect();
                    let s = if clean.len() > 28 || clean.is_empty() { format!("F{di}_{fi}.DAT;1") } else { format!("{clean};1") };
                    s.into_bytes()
                };
                let rec = build_dir_rec(file_lbas[di][fi], *fsz as u32, false, &id_bytes);
                if (db.len() % 2048) + rec.len() > 2048 {
                    let pad = 2048 - (db.len() % 2048);
                    db.resize(db.len() + pad, 0);
                }
                db.extend_from_slice(&rec);
            }
            db.resize(my_len as usize, 0);
            all.extend_from_slice(&db);
        }
        all
    };

    let pvd_bytes = build_tree_bytes(false, &pvd_lbas, &pvd_dir_secs);
    let svd_bytes = build_tree_bytes(true, &svd_lbas, &svd_dir_secs);

    let mut out = BufWriter::with_capacity(4 * 1024 * 1024, File::create(output)?);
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
    let p_root = build_dir_rec(pvd_lbas[0], pvd_dir_secs[0] * 2048, true, &[0]);
    pvd[156..156 + p_root.len()].copy_from_slice(&p_root);
    pvd[881] = 1;
    out.write_all(&pvd)?;

    // SVD Joliet UCS-2BE (sector 17)
    let mut svd = vec![0u8; 2048];
    svd[0] = 2;
    svd[1..6].copy_from_slice(b"CD001");
    svd[6] = 1;
    let sys_u = encode_utf16be("STORM", 32);
    svd[8..8 + sys_u.len()].copy_from_slice(&sys_u);
    let vol_u = encode_utf16be("STORM ARCHIVATOR", 32);
    svd[40..40 + vol_u.len()].copy_from_slice(&vol_u);
    svd[80..84].copy_from_slice(&total_sectors.to_le_bytes());
    svd[84..88].copy_from_slice(&total_sectors.to_be_bytes());
    svd[88..91].copy_from_slice(b"%/E"); // Joliet Level 3 UCS-2BE
    svd[120..122].copy_from_slice(&1u16.to_le_bytes());
    svd[122..124].copy_from_slice(&1u16.to_be_bytes());
    svd[124..126].copy_from_slice(&1u16.to_le_bytes());
    svd[126..128].copy_from_slice(&1u16.to_be_bytes());
    svd[128..130].copy_from_slice(&2048u16.to_le_bytes());
    svd[130..132].copy_from_slice(&2048u16.to_be_bytes());
    let s_root = build_dir_rec(svd_lbas[0], svd_dir_secs[0] * 2048, true, &[0]);
    svd[156..156 + s_root.len()].copy_from_slice(&s_root);
    svd[881] = 1;
    out.write_all(&svd)?;

    // Terminator (sector 18)
    let mut term = vec![0u8; 2048];
    term[0] = 255;
    term[1..6].copy_from_slice(b"CD001");
    term[6] = 1;
    out.write_all(&term)?;

    out.write_all(&pvd_bytes)?;
    out.write_all(&svd_bytes)?;

    for (fp, _) in ordered_payloads {
        let mut src = BufReader::with_capacity(2 * 1024 * 1024, File::open(&fp)?);
        let written = std::io::copy(&mut src, &mut out)?;
        let rem = (2048 - (written % 2048)) % 2048;
        if rem > 0 { out.write_all(&vec![0u8; rem as usize])?; }
        if written == 0 { out.write_all(&vec![0u8; 2048])?; }
    }
    out.flush()?;
    Ok(fs::metadata(output).map(|m| m.len()).unwrap_or(0))
}
