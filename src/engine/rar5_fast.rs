use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Result};
use crc32fast::Hasher;
use memmap2::Mmap;
use rayon::prelude::*;

use crate::engine::entropy::{should_auto_store_file, should_auto_store_for_level};
use crate::engine::rar5_compress::compress_rar5_v50;
use crate::engine::scheduler::SchedulerConfig;
use crate::engine::security::{
    detect_redundant_root_prefix, ensure_safe_extract_path, is_os_junk_entry,
    normalize_archive_name, plan_smart_extract, strip_entry_root_prefix,
    unique_collision_safe_path, SmartExtractPlan,
};
use crate::engine::zip_fast::{collect_sources, open_seq_read, DiskItem, ProgressSink};
use crate::models::{ExtractOptions, PackOptions};
use crate::storage::detect_external_winrar;

const RAR5_MAGIC: &[u8; 8] = b"Rar!\x1A\x07\x01\x00";
const LARGE_FILE_THRESHOLD: u64 = 4 * 1024 * 1024;
const STREAM_BUF_SIZE: usize = 4 * 1024 * 1024;

#[cfg(target_os = "windows")]
fn hide_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000);
}
#[cfg(not(target_os = "windows"))]
fn hide_window(_cmd: &mut Command) {}

#[inline]
fn encode_vint(mut val: u64, out: &mut Vec<u8>) {
    loop {
        let mut b = (val & 0x7F) as u8;
        val >>= 7;
        if val != 0 {
            b |= 0x80;
        }
        out.push(b);
        if val == 0 {
            break;
        }
    }
}

#[inline]
fn read_vint(data: &[u8], pos: &mut usize) -> Option<u64> {
    let mut val = 0u64;
    let mut shift = 0u32;
    loop {
        if *pos >= data.len() || shift > 63 {
            return None;
        }
        let b = data[*pos];
        *pos += 1;
        val |= ((b & 0x7F) as u64) << shift;
        if (b & 0x80) == 0 {
            return Some(val);
        }
        shift += 7;
    }
}

fn finalize_rar5_header(body: &[u8], out: &mut Vec<u8>) {
    let mut size_vint = Vec::with_capacity(10);
    encode_vint(body.len() as u64, &mut size_vint);
    let mut hasher = Hasher::new();
    hasher.update(&size_vint);
    hasher.update(body);
    let crc = hasher.finalize();
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&size_vint);
    out.extend_from_slice(body);
}

fn build_rar5_main_header() -> Vec<u8> {
    let mut body = Vec::with_capacity(8);
    encode_vint(1, &mut body); // Header type: Main archive header
    encode_vint(0, &mut body); // Header flags
    encode_vint(0, &mut body); // Archive flags
    let mut out = Vec::with_capacity(16);
    finalize_rar5_header(&body, &mut out);
    out
}

fn build_rar5_end_header() -> Vec<u8> {
    let mut body = Vec::with_capacity(8);
    encode_vint(5, &mut body); // Header type: End of archive
    encode_vint(0, &mut body); // Header flags
    encode_vint(0, &mut body); // End flags (0 = last volume)
    let mut out = Vec::with_capacity(16);
    finalize_rar5_header(&body, &mut out);
    out
}

fn write_rar5_dir_block<W: Write>(writer: &mut W, name: &str) -> Result<()> {
    let clean = name.trim_matches('/');
    if clean.is_empty() {
        return Ok(());
    }
    let name_bytes = clean.as_bytes();
    let mut body = Vec::with_capacity(32 + name_bytes.len());
    encode_vint(2, &mut body); // File header
    encode_vint(0, &mut body); // Header flags (no extra, no data)
    encode_vint(0x01, &mut body); // File flags: Directory
    encode_vint(0, &mut body); // Unpacked size
    encode_vint(0x10, &mut body); // Windows FILE_ATTRIBUTE_DIRECTORY
    encode_vint(0, &mut body); // Compression info (v50, store)
    encode_vint(0, &mut body); // Host OS: Windows
    encode_vint(name_bytes.len() as u64, &mut body);
    body.extend_from_slice(name_bytes);

    let mut hdr = Vec::with_capacity(body.len() + 14);
    finalize_rar5_header(&body, &mut hdr);
    writer.write_all(&hdr)?;
    Ok(())
}

fn write_rar5_store_block<W: Write>(writer: &mut W, item: &DiskItem) -> Result<()> {
    let clean = item.archive_name.trim_start_matches('/');
    let name_bytes = clean.as_bytes();

    // Compute AVX2 CRC32 + keep bytes in memory for small/medium files (zero double-read!)
    let mut cached: Option<Vec<u8>> = None;
    let (size, crc) = if item.size == 0 {
        (0u64, 0u32)
    } else if item.size <= 8 * 1024 * 1024 {
        let data = fs::read(&item.full_path)?;
        let crc = crc32fast::hash(&data);
        let sz = data.len() as u64;
        cached = Some(data);
        (sz, crc)
    } else {
        let mut f = open_seq_read(&item.full_path)?;
        let mut buf = vec![0u8; 1024 * 1024];
        let mut hasher = Hasher::new();
        let mut sz = 0u64;
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            sz += n as u64;
        }
        (sz, hasher.finalize())
    };

    let mut body = Vec::with_capacity(48 + name_bytes.len());
    encode_vint(2, &mut body); // File header
    encode_vint(0x02, &mut body); // Header flags: data area present
    encode_vint(size, &mut body); // Data size == unpacked size (Store)
    encode_vint(0x04, &mut body); // File flags: CRC32 present
    encode_vint(size, &mut body); // Unpacked size
    encode_vint(0x20, &mut body); // Windows FILE_ATTRIBUTE_ARCHIVE
    body.extend_from_slice(&crc.to_le_bytes());
    encode_vint(0, &mut body); // Compression info: v50, method=0 (Store), 128 KB dict
    encode_vint(0, &mut body); // Host OS: Windows
    encode_vint(name_bytes.len() as u64, &mut body);
    body.extend_from_slice(name_bytes);

    let mut hdr = Vec::with_capacity(body.len() + 14);
    finalize_rar5_header(&body, &mut hdr);
    writer.write_all(&hdr)?;

    if let Some(data) = cached {
        writer.write_all(&data)?;
    } else if size > 0 {
        let mut f = open_seq_read(&item.full_path)?;
        let mut buf = vec![0u8; 1024 * 1024];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n])?;
        }
    }
    Ok(())
}

#[derive(Debug)]
struct Rar5BlockSpan {
    htype: u64,
    block_start: usize,
    block_end: usize,
    data_start: usize,
    is_dir: bool,
    is_solid: bool,
    is_encrypted: bool,
    is_multipart: bool,
    method: u8,
    unpacked_size: u64,
    data_size: u64,
    crc32: Option<u32>,
    name: String,
}

fn extra_has_encryption(extra: &[u8]) -> bool {
    let mut p = 0usize;
    while p < extra.len() {
        let Some(rec_size) = read_vint(extra, &mut p) else {
            return false;
        };
        let rec_start = p;
        let rec_end = rec_start.saturating_add(rec_size as usize).min(extra.len());
        if let Some(rec_type) = read_vint(extra, &mut p) {
            if rec_type == 0x01 {
                return true;
            }
        }
        if rec_end <= rec_start {
            break;
        }
        p = rec_end;
    }
    false
}

fn parse_rar5_blocks(data: &[u8]) -> Option<Vec<Rar5BlockSpan>> {
    if data.len() < 8 || &data[..8] != RAR5_MAGIC {
        return None;
    }
    let mut pos = 8usize;
    let mut blocks = Vec::new();
    while pos + 5 <= data.len() {
        let block_start = pos;
        pos += 4; // skip header CRC32
        let hsize = read_vint(data, &mut pos)? as usize;
        let body_start = pos;
        let header_end = body_start.checked_add(hsize)?;
        if header_end > data.len() {
            return None;
        }

        let mut p = body_start;
        let htype = read_vint(data, &mut p)?;
        let hflags = read_vint(data, &mut p)?;
        let extra_size = if (hflags & 0x01) != 0 {
            read_vint(data, &mut p)? as usize
        } else {
            0
        };
        let data_size = if (hflags & 0x02) != 0 {
            read_vint(data, &mut p)?
        } else {
            0
        };
        let is_multipart = (hflags & 0x08) != 0 || (hflags & 0x10) != 0;
        let data_start = header_end;
        let block_end = data_start.checked_add(usize::try_from(data_size).ok()?)?;
        if block_end > data.len() {
            return None;
        }

        let mut span = Rar5BlockSpan {
            htype,
            block_start,
            block_end,
            data_start,
            is_dir: false,
            is_solid: false,
            is_encrypted: htype == 4,
            is_multipart,
            method: 0,
            unpacked_size: 0,
            data_size,
            crc32: None,
            name: String::new(),
        };

        if htype == 2 {
            let file_flags = read_vint(data, &mut p)?;
            span.is_dir = (file_flags & 0x01) != 0;
            span.unpacked_size = read_vint(data, &mut p)?;
            let _attrs = read_vint(data, &mut p)?;
            if (file_flags & 0x02) != 0 {
                p = p.checked_add(4)?;
            }
            if (file_flags & 0x04) != 0 {
                if p + 4 > header_end {
                    return None;
                }
                span.crc32 = Some(u32::from_le_bytes([data[p], data[p + 1], data[p + 2], data[p + 3]]));
                p += 4;
            }
            let comp_info = read_vint(data, &mut p)?;
            span.is_solid = (comp_info & 0x40) != 0;
            span.method = ((comp_info >> 7) & 0x07) as u8;
            let _host_os = read_vint(data, &mut p)?;
            let name_len = read_vint(data, &mut p)? as usize;
            if p + name_len > header_end {
                return None;
            }
            span.name = String::from_utf8_lossy(&data[p..p + name_len]).replace('\\', "/");
            p += name_len;
            if extra_size > 0 && extra_size <= header_end.saturating_sub(p) {
                let extra_start = header_end - extra_size;
                if extra_has_encryption(&data[extra_start..header_end]) {
                    span.is_encrypted = true;
                }
            }
        }

        let is_end = htype == 5;
        blocks.push(span);
        pos = block_end;
        if is_end {
            break;
        }
    }
    Some(blocks)
}

fn rar5_level_args(level: u32) -> (&'static str, &'static str) {
    match level {
        0 => ("-m0", "-md128k"),
        1 => ("-m1", "-md256k"),
        2 => ("-m2", "-md512k"),
        3 => ("-m3", "-md2m"),
        4 => ("-m4", "-md8m"),
        5 => ("-m5", "-md64m"),
        _ => ("-m5", "-md128m"),
    }
}

fn write_utf8_bom_listfile(path: &Path, rel_paths: &[String]) -> Result<()> {
    let mut f = BufWriter::with_capacity(256 * 1024, File::create(path)?);
    f.write_all(&[0xEF, 0xBB, 0xBF])?; // UTF-8 BOM required by Rar.exe -scfl
    for rel in rel_paths {
        let win_rel = rel.replace('/', "\\");
        f.write_all(win_rel.as_bytes())?;
        f.write_all(b"\r\n")?;
    }
    f.flush()?;
    Ok(())
}

fn pack_rar5_single_fallback(rar_exe: &Path, opts: &PackOptions, sched: &SchedulerConfig) -> Result<u64> {
    let abs_out = if Path::new(&opts.output_path).is_absolute() {
        PathBuf::from(&opts.output_path)
    } else {
        std::env::current_dir()?.join(&opts.output_path)
    };
    let (mflag, mdflag) = rar5_level_args(opts.level);
    let mut cmd = Command::new(rar_exe);
    hide_window(&mut cmd);
    cmd.arg("a")
        .arg("-r")
        .arg("-ma5")
        .arg(format!("-mt{}", sched.threads.clamp(1, 64)))
        .arg("-ep1")
        .arg("-o+")
        .arg("-inul")
        .arg(mflag)
        .arg(mdflag);
    if opts.solid {
        cmd.arg("-s");
    }
    if opts.smart_auto_store {
        let mut store_exts: Vec<String> = vec![
            "mp4", "mkv", "avi", "mov", "webm", "jpg", "jpeg", "png", "webp", "gif",
            "mp3", "ogg", "flac", "aac", "m4a", "zip", "7z", "rar", "gz", "zst",
            "xz", "bz2", "lz4", "woff2", "br", "cab", "apk",
        ]
        .into_iter()
        .map(|s| s.to_string())
        .collect();
        let mut seen_ext: HashSet<String> = store_exts.iter().cloned().collect();
        let mut sampled = 0usize;
        for src in &opts.sources {
            let sp = Path::new(src);
            if !sp.exists() {
                continue;
            }
            for entry in walkdir::WalkDir::new(sp).into_iter().filter_map(|e| e.ok()) {
                if !entry.file_type().is_file() {
                    continue;
                }
                let ep = entry.path();
                let Some(ext) = ep.extension().and_then(|x| x.to_str()).map(|s| s.to_ascii_lowercase()) else {
                    continue;
                };
                if ext.is_empty() || seen_ext.contains(&ext) {
                    continue;
                }
                sampled += 1;
                if sampled > 64 {
                    break;
                }
                if let Ok(mut f) = File::open(ep) {
                    let sz = f.metadata().map(|m| m.len()).unwrap_or(0);
                    if sz >= 4096 && should_auto_store_file(ep, &mut f, sz) {
                        seen_ext.insert(ext.clone());
                        store_exts.push(ext);
                    }
                }
            }
            if sampled > 64 {
                break;
            }
        }
        cmd.arg(format!("-ms{}", store_exts.join(";")));
    }
    if !opts.password.is_empty() {
        if opts.encrypt_headers {
            cmd.arg(format!("-hp{}", opts.password));
        } else {
            cmd.arg(format!("-p{}", opts.password));
        }
    }
    if opts.split_mb > 0 {
        cmd.arg(format!("-v{}m", opts.split_mb));
    }
    for ex in &opts.excludes {
        let trimmed = ex.trim();
        if !trimmed.is_empty() {
            cmd.arg(format!("-x{trimmed}"));
        }
    }
    cmd.arg(&abs_out);
    if !opts.base_dir.is_empty()
        && Path::new(&opts.base_dir).is_dir()
        && opts.sources.len() == 1
        && Path::new(&opts.sources[0]) == Path::new(&opts.base_dir)
    {
        cmd.current_dir(&opts.base_dir);
        cmd.arg("*");
    } else {
        for s in &opts.sources {
            cmd.arg(s);
        }
    }
    let out = cmd.stdout(Stdio::null()).stderr(Stdio::piped()).output()?;
    if !out.status.success() {
        return Err(anyhow!("WinRAR failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(fs::metadata(&abs_out).map(|m| m.len()).unwrap_or(0))
}

fn determine_common_anchor(opts: &PackOptions) -> Option<PathBuf> {
    if !opts.base_dir.trim().is_empty() {
        let bp = PathBuf::from(&opts.base_dir);
        if bp.is_dir() {
            return Some(bp);
        }
    }
    if opts.sources.len() == 1 {
        let p = Path::new(&opts.sources[0]);
        return p.parent().map(|d| d.to_path_buf());
    }
    None
}

fn write_rar5_compressed_block<W: Write>(
    writer: &mut W,
    archive_name: &str,
    unpacked_size: u64,
    crc: u32,
    comp_info: u64,
    packed: &[u8],
) -> Result<()> {
    let clean = archive_name.trim_start_matches('/');
    let name_bytes = clean.as_bytes();
    let mut body = Vec::with_capacity(48 + name_bytes.len());
    encode_vint(2, &mut body); // File header
    encode_vint(0x02, &mut body); // Header flags: data area present
    encode_vint(packed.len() as u64, &mut body); // Packed data size
    encode_vint(0x04, &mut body); // File flags: CRC32 present
    encode_vint(unpacked_size, &mut body); // Unpacked size
    encode_vint(0x20, &mut body); // Windows FILE_ATTRIBUTE_ARCHIVE
    body.extend_from_slice(&crc.to_le_bytes());
    encode_vint(comp_info, &mut body); // Compression info (v50 + method + dict_power)
    encode_vint(0, &mut body); // Host OS: Windows
    encode_vint(name_bytes.len() as u64, &mut body);
    body.extend_from_slice(name_bytes);

    let mut hdr = Vec::with_capacity(body.len() + 14);
    finalize_rar5_header(&body, &mut hdr);
    writer.write_all(&hdr)?;
    writer.write_all(packed)?;
    Ok(())
}

/// Pure-Rust parallel RAR5 v50 compressor (NO WinRAR dependency!).
/// Compresses all compressible files across CPU cores using LZ77 + Canonical Huffman (`Method=1..5`),
/// and automatically stores incompressible files (`Method=0`) with AVX2 CRC32.
fn pack_rar5_native_compressed(opts: &PackOptions, progress: Arc<dyn ProgressSink>) -> Result<u64> {
    if !opts.password.is_empty() || opts.split_mb > 0 {
        return Err(anyhow!(
            "Encrypted or split .rar creation requires WinRAR (Rar.exe) installed on the system."
        ));
    }
    let (items, total_bytes) = collect_sources(&opts.sources, &opts.base_dir, &opts.excludes)?;
    let files_total = items.iter().filter(|i| !i.is_dir).count();
    let abs_out = if Path::new(&opts.output_path).is_absolute() {
        PathBuf::from(&opts.output_path)
    } else {
        std::env::current_dir()?.join(&opts.output_path)
    };
    if let Some(parent) = abs_out.parent() {
        fs::create_dir_all(parent)?;
    }

    let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
    let pool = sched.build_pool()?;
    let level = opts.level;
    let smart_store = opts.smart_auto_store;

    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for item in items {
        if item.is_dir {
            dirs.push(item);
        } else {
            files.push(item);
        }
    }

    enum PreparedRarItem {
        StoreDisk(DiskItem),
        Ready {
            name: String,
            unpacked_size: u64,
            crc: u32,
            comp_info: u64, // 0 = Store, non-zero = RAR5 v50 compressed
            data: Vec<u8>,
        },
    }

    let max_inmem_compress: u64 = if sched.ram_limit_mb >= 512 {
        96 * 1024 * 1024
    } else {
        48 * 1024 * 1024
    };

    let (small_files, huge_files): (Vec<DiskItem>, Vec<DiskItem>) =
        files.into_iter().partition(|i| i.size <= max_inmem_compress);

    let mut bw = BufWriter::with_capacity(STREAM_BUF_SIZE, File::create(&abs_out)?);
    bw.write_all(RAR5_MAGIC)?;
    bw.write_all(&build_rar5_main_header())?;
    for d in &dirs {
        write_rar5_dir_block(&mut bw, &d.archive_name)?;
    }

    let done_files = AtomicUsize::new(0);
    let done_bytes = AtomicU64::new(0);
    let first_err: Mutex<Option<anyhow::Error>> = Mutex::new(None);

    // Parallel Rayon compression pipeline for all files <= max_inmem_compress
    if !small_files.is_empty() {
        let cap = (sched.threads * 2).clamp(4, 32);
        let (tx, rx) = crossbeam_channel::bounded::<PreparedRarItem>(cap);
        let prog_p = progress.clone();
        let err_ref = &first_err;

        let pipe_res = std::thread::scope(|scope| -> Result<()> {
            let prod = scope.spawn(move || {
                pool.install(|| {
                    small_files.into_par_iter().for_each(|item| {
                        if err_ref.lock().map(|g| g.is_some()).unwrap_or(false) {
                            return;
                        }
                        if !prog_p.check_control() {
                            if let Ok(mut g) = err_ref.lock() {
                                if g.is_none() {
                                    *g = Some(anyhow!("Cancelled"));
                                }
                            }
                            return;
                        }
                        if item.size == 0 || level == 0 {
                            let _ = tx.send(PreparedRarItem::StoreDisk(item));
                            return;
                        }
                        if smart_store {
                            let is_store = open_seq_read(&item.full_path)
                                .map(|mut f| should_auto_store_for_level(&item.full_path, &mut f, item.size, level, true))
                                .unwrap_or(false);
                            if is_store {
                                let _ = tx.send(PreparedRarItem::StoreDisk(item));
                                return;
                            }
                        }
                        let raw = match fs::read(&item.full_path) {
                            Ok(b) => b,
                            Err(e) => {
                                if let Ok(mut g) = err_ref.lock() {
                                    if g.is_none() {
                                        *g = Some(anyhow!("RAR5 read error {}: {e}", item.full_path.display()));
                                    }
                                }
                                return;
                            }
                        };
                        let crc = crc32fast::hash(&raw);
                        let unpacked_size = raw.len() as u64;
                        if let Some((packed, comp_info)) = compress_rar5_v50(&raw, level) {
                            let _ = tx.send(PreparedRarItem::Ready {
                                name: item.archive_name,
                                unpacked_size,
                                crc,
                                comp_info,
                                data: packed,
                            });
                        } else {
                            let _ = tx.send(PreparedRarItem::Ready {
                                name: item.archive_name,
                                unpacked_size,
                                crc,
                                comp_info: 0,
                                data: raw,
                            });
                        }
                    });
                });
                drop(tx);
            });

            for prep in rx.iter() {
                match prep {
                    PreparedRarItem::StoreDisk(item) => {
                        write_rar5_store_block(&mut bw, &item)?;
                        let df = done_files.fetch_add(1, Ordering::Relaxed) + 1;
                        let db = done_bytes.fetch_add(item.size, Ordering::Relaxed) + item.size;
                        progress.on_progress(db, total_bytes, df, files_total, &item.archive_name);
                    }
                    PreparedRarItem::Ready {
                        name,
                        unpacked_size,
                        crc,
                        comp_info,
                        data,
                    } => {
                        write_rar5_compressed_block(&mut bw, &name, unpacked_size, crc, comp_info, &data)?;
                        let df = done_files.fetch_add(1, Ordering::Relaxed) + 1;
                        let db = done_bytes.fetch_add(unpacked_size, Ordering::Relaxed) + unpacked_size;
                        progress.on_progress(db, total_bytes, df, files_total, &name);
                    }
                }
            }
            let _ = prod.join();
            Ok(())
        });
        pipe_res?;
        if let Some(e) = first_err.into_inner().ok().flatten() {
            return Err(e);
        }
    }

    // Huge files (> 48/96 MB): compress sequentially if compressible or stream Store
    for item in huge_files {
        if !progress.check_control() {
            return Err(anyhow!("Cancelled"));
        }
        let is_store = level == 0
            || (smart_store
                && open_seq_read(&item.full_path)
                    .map(|mut f| should_auto_store_for_level(&item.full_path, &mut f, item.size, level, true))
                    .unwrap_or(false));
        if is_store || item.size > 256 * 1024 * 1024 {
            write_rar5_store_block(&mut bw, &item)?;
        } else {
            let raw = fs::read(&item.full_path)?;
            let crc = crc32fast::hash(&raw);
            if let Some((packed, comp_info)) = compress_rar5_v50(&raw, level) {
                write_rar5_compressed_block(&mut bw, &item.archive_name, raw.len() as u64, crc, comp_info, &packed)?;
            } else {
                write_rar5_compressed_block(&mut bw, &item.archive_name, raw.len() as u64, crc, 0, &raw)?;
            }
        }
        let df = done_files.fetch_add(1, Ordering::Relaxed) + 1;
        let db = done_bytes.fetch_add(item.size, Ordering::Relaxed) + item.size;
        progress.on_progress(db, total_bytes, df, files_total, &item.archive_name);
    }

    bw.write_all(&build_rar5_end_header())?;
    bw.flush()?;
    drop(bw);
    let sz = fs::metadata(&abs_out).map(|m| m.len()).unwrap_or(0);
    progress.on_output_bytes(sz);
    Ok(sz)
}

/// High-speed parallel RAR5 packer:
/// - When WinRAR (Rar.exe) is installed: parallel Rayon Smart Auto-Store + LPT byte-balanced Rar.exe shards + native Rust RAR5 block merger (or solid `-s -md64m/128m` on Maximum/Ultra)
/// - When WinRAR is absent: pure-Rust parallel RAR5 v50 LZ77 + Canonical Huffman compressor (`Method=1..5`, 100% compliant with WinRAR/UnRAR/7-Zip)
pub fn pack_rar5_fast(opts: &PackOptions, progress: Arc<dyn ProgressSink>) -> Result<u64> {
    let Some(rar_exe_str) = detect_external_winrar() else {
        return pack_rar5_native_compressed(opts, progress);
    };
    let rar_exe = PathBuf::from(rar_exe_str);
    let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);

    // Fallback to tuned single Rar.exe for solid, Maximum/Ultra solid, encrypted, split-volume, or ambiguous roots
    if opts.solid || opts.level >= 5 || !opts.password.is_empty() || opts.split_mb > 0 {
        let mut eff = opts.clone();
        if eff.level >= 5 {
            eff.solid = true;
        }
        return pack_rar5_single_fallback(&rar_exe, &eff, &sched);
    }
    let Some(anchor) = determine_common_anchor(opts) else {
        return pack_rar5_single_fallback(&rar_exe, opts, &sched);
    };

    let (items, total_bytes) = collect_sources(&opts.sources, &opts.base_dir, &opts.excludes)?;
    let files_total = items.iter().filter(|i| !i.is_dir).count();
    if items.is_empty() {
        return pack_rar5_single_fallback(&rar_exe, opts, &sched);
    }

    // Verify all non-empty paths sit cleanly under anchor with matching relative path
    let anchor_ok = items.iter().all(|item| {
        if item.is_dir {
            return true;
        }
        item.full_path
            .strip_prefix(&anchor)
            .ok()
            .map(|rel| normalize_archive_name(&rel.to_string_lossy()) == item.archive_name)
            .unwrap_or(false)
    });
    if !anchor_ok {
        return pack_rar5_single_fallback(&rar_exe, opts, &sched);
    }

    let pool = sched.build_pool()?;
    let mut dirs = Vec::new();
    let mut non_empty = Vec::new();
    let mut empty_files = Vec::new();
    for item in items {
        if item.is_dir {
            dirs.push(item);
        } else if item.size == 0 {
            empty_files.push(item);
        } else {
            non_empty.push(item);
        }
    }

    let mut store_files = empty_files;
    let mut comp_files = Vec::new();
    if opts.level == 0 {
        store_files.extend(non_empty);
    } else if opts.smart_auto_store {
        let classified: Vec<(bool, DiskItem)> = pool.install(|| {
            non_empty
                .into_par_iter()
                .map(|item| {
                    let is_store = open_seq_read(&item.full_path)
                        .map(|mut f| should_auto_store_for_level(&item.full_path, &mut f, item.size, opts.level, true))
                        .unwrap_or(false);
                    (is_store, item)
                })
                .collect()
        });
        for (is_store, item) in classified {
            if is_store {
                store_files.push(item);
            } else {
                comp_files.push(item);
            }
        }
    } else {
        comp_files = non_empty;
    }

    let abs_out = if Path::new(&opts.output_path).is_absolute() {
        PathBuf::from(&opts.output_path)
    } else {
        std::env::current_dir()?.join(&opts.output_path)
    };
    if let Some(parent) = abs_out.parent() {
        fs::create_dir_all(parent)?;
    }

    // Build shards before writing output so compression overlaps with nothing wasteful
    let mut shard_files: Vec<(Vec<String>, usize)> = Vec::new(); // (rel_paths, mt_threads)
    let tmp_dir = if !comp_files.is_empty() {
        let d = std::env::temp_dir().join(format!("storm_rar5_shards_{}", rand::random::<u32>()));
        fs::create_dir_all(&d)?;
        Some(d)
    } else {
        None
    };

    if !comp_files.is_empty() {
        let mut large = Vec::new();
        let mut small = Vec::new();
        for item in comp_files {
            if item.size >= LARGE_FILE_THRESHOLD {
                large.push(item);
            } else {
                small.push(item);
            }
        }

        // Dedicated workers for large files first so they never become stragglers
        let large_mt = (sched.threads / 2).clamp(4, 12);
        large.sort_unstable_by(|a, b| b.size.cmp(&a.size));
        for lf in large {
            shard_files.push((vec![lf.archive_name], large_mt));
        }

        if !small.is_empty() {
            let k_small = (sched.threads / 2).clamp(2, 6).min(small.len());
            small.sort_unstable_by(|a, b| b.size.cmp(&a.size));
            let mut buckets: Vec<(u64, Vec<String>)> = (0..k_small).map(|_| (0u64, Vec::new())).collect();
            for sf in small {
                let min_idx = buckets
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, (sz, _))| *sz)
                    .map(|(i, _)| i)
                    .unwrap_or(0);
                buckets[min_idx].0 += sf.size;
                buckets[min_idx].1.push(sf.archive_name);
            }
            let small_mt = if k_small <= 2 {
                (sched.threads / k_small).clamp(2, 4)
            } else {
                2
            };
            for (_, paths) in buckets {
                if !paths.is_empty() {
                    shard_files.push((paths, small_mt));
                }
            }
        }
    }

    // Launch all Rar.exe shards in parallel
    let (mflag, mdflag) = rar5_level_args(opts.level);
    let mut shard_paths = Vec::with_capacity(shard_files.len());
    if let Some(ref td) = tmp_dir {
        for i in 0..shard_files.len() {
            shard_paths.push(td.join(format!("shard_{i:02}.rar")));
        }

        let max_concurrent = shard_files.len().min(sched.threads.clamp(2, 8));
        let shard_pool = rayon::ThreadPoolBuilder::new()
            .num_threads(max_concurrent)
            .build()
            .map_err(|e| anyhow!("RAR5 shard pool error: {e}"))?;
        let first_err: Mutex<Option<anyhow::Error>> = Mutex::new(None);
        let done_files = AtomicUsize::new(0);
        let done_bytes = AtomicU64::new(0);

        shard_pool.install(|| {
            shard_files
                .par_iter()
                .enumerate()
                .for_each(|(idx, (rel_list, mt_threads))| {
                    if first_err.lock().map(|g| g.is_some()).unwrap_or(false) {
                        return;
                    }
                    if !progress.check_control() {
                        if let Ok(mut g) = first_err.lock() {
                            if g.is_none() {
                                *g = Some(anyhow!("Cancelled"));
                            }
                        }
                        return;
                    }
                    let lst_path = td.join(format!("shard_{idx:02}.lst"));
                    if let Err(e) = write_utf8_bom_listfile(&lst_path, rel_list) {
                        if let Ok(mut g) = first_err.lock() {
                            if g.is_none() {
                                *g = Some(e);
                            }
                        }
                        return;
                    }
                    let shard_rar = &shard_paths[idx];
                    let mut cmd = Command::new(&rar_exe);
                    hide_window(&mut cmd);
                    cmd.current_dir(&anchor)
                        .arg("a")
                        .arg("-r-")
                        .arg("-ma5")
                        .arg(format!("-mt{mt_threads}"))
                        .arg("-o+")
                        .arg("-inul")
                        .arg("-scfl")
                        .arg(mflag)
                        .arg(mdflag)
                        .arg(shard_rar)
                        .arg(format!("@{}", lst_path.display()));
                    let out = cmd.stdout(Stdio::null()).stderr(Stdio::piped()).output();
                    let _ = fs::remove_file(&lst_path);
                    match out {
                        Ok(o) if o.status.success() => {
                            let df = done_files.fetch_add(rel_list.len(), Ordering::Relaxed) + rel_list.len();
                            let db = done_bytes.load(Ordering::Relaxed);
                            progress.on_progress(db, total_bytes, df.min(files_total), files_total, &rel_list[0]);
                        }
                        Ok(o) => {
                            let msg = String::from_utf8_lossy(&o.stderr).trim().to_string();
                            if let Ok(mut g) = first_err.lock() {
                                if g.is_none() {
                                    *g = Some(anyhow!("WinRAR shard {idx} failed (code {:?}): {msg}", o.status.code()));
                                }
                            }
                        }
                        Err(e) => {
                            if let Ok(mut g) = first_err.lock() {
                                if g.is_none() {
                                    *g = Some(anyhow!("WinRAR shard {idx} spawn error: {e}"));
                                }
                            }
                        }
                    }
                });
        });

        if let Some(e) = first_err.into_inner().ok().flatten() {
            let _ = fs::remove_dir_all(td);
            return Err(e);
        }
    }

    // Stream merged RAR5 archive natively into 4 MB BufWriter
    let merge_res = (|| -> Result<u64> {
        let mut bw = BufWriter::with_capacity(STREAM_BUF_SIZE, File::create(&abs_out)?);
        bw.write_all(RAR5_MAGIC)?;
        bw.write_all(&build_rar5_main_header())?;

        for d in &dirs {
            write_rar5_dir_block(&mut bw, &d.archive_name)?;
        }

        let mut stored_bytes = 0u64;
        for (i, item) in store_files.iter().enumerate() {
            if !progress.check_control() {
                return Err(anyhow!("Cancelled"));
            }
            write_rar5_store_block(&mut bw, item)?;
            stored_bytes += item.size;
            progress.on_progress(stored_bytes, total_bytes, i + 1, files_total, &item.archive_name);
        }

        // Append ONLY File Header (type=2) blocks from each shard verbatim
        for sp in &shard_paths {
            let f = File::open(sp)?;
            let len = f.metadata()?.len();
            if len < 8 {
                continue;
            }
            let mmap = unsafe { Mmap::map(&f)? };
            let Some(blocks) = parse_rar5_blocks(&mmap) else {
                return Err(anyhow!("Corrupt RAR5 shard produced by WinRAR: {}", sp.display()));
            };
            for blk in blocks {
                if blk.htype == 2 {
                    bw.write_all(&mmap[blk.block_start..blk.block_end])?;
                }
            }
        }

        bw.write_all(&build_rar5_end_header())?;
        bw.flush()?;
        drop(bw);
        Ok(fs::metadata(&abs_out).map(|m| m.len()).unwrap_or(0))
    })();

    if let Some(ref td) = tmp_dir {
        let _ = fs::remove_dir_all(td);
    }

    let sz = merge_res?;
    progress.on_output_bytes(sz);
    Ok(sz)
}

/// Fast hybrid RAR5 extractor:
/// - For non-solid, unencrypted, single-volume RAR5 >= 1 MB:
///   extracts Method=0 (Store) entries directly from Mmap on Rayon with AVX2 CRC32 check,
///   then extracts remaining compressed entries across K parallel `unrar` handles.
/// Returns `Ok(Some((files, bytes)))` if handled natively, or `Ok(None)` to fall back.
pub fn extract_rar5_fast(opts: &ExtractOptions, progress: Arc<dyn ProgressSink>) -> Result<Option<(usize, u64)>> {
    if !opts.password.is_empty() {
        return Ok(None);
    }
    let arch_path = Path::new(&opts.archive_path);
    let file_size = fs::metadata(arch_path)?.len();
    if file_size < 1024 * 1024 {
        return Ok(None);
    }
    let f = File::open(arch_path)?;
    let mmap = unsafe { Mmap::map(&f)? };
    let Some(blocks) = parse_rar5_blocks(&mmap) else {
        return Ok(None);
    };
    if blocks.is_empty()
        || blocks.iter().any(|b| b.is_solid || b.is_encrypted || b.is_multipart)
    {
        return Ok(None);
    }

    let file_blocks: Vec<&Rar5BlockSpan> = blocks.iter().filter(|b| b.htype == 2).collect();
    if file_blocks.is_empty() {
        return Ok(Some((0, 0)));
    }
    let all_names: Vec<String> = file_blocks.iter().map(|b| normalize_archive_name(&b.name)).collect();
    let sel: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| normalize_archive_name(s).to_ascii_lowercase())
        .collect();
    let active_names: Vec<String> = file_blocks
        .iter()
        .enumerate()
        .filter(|(ord, _)| {
            let norm = &all_names[*ord];
            !is_os_junk_entry(norm)
                && (sel.is_empty() || {
                    let nl = norm.to_ascii_lowercase();
                    sel.contains(&nl) || sel.iter().any(|p| nl.starts_with(&format!("{p}/")))
                })
        })
        .map(|(ord, _)| all_names[ord].clone())
        .collect();

    let total_files = file_blocks
        .iter()
        .enumerate()
        .filter(|(ord, b)| !b.is_dir && !is_os_junk_entry(&all_names[*ord]))
        .count();
    let total_bytes: u64 = file_blocks
        .iter()
        .enumerate()
        .filter(|(ord, _)| !is_os_junk_entry(&all_names[*ord]))
        .map(|(_, b)| b.unpacked_size)
        .sum();

    let base_dest = PathBuf::from(&opts.dest_dir);
    let arch_name = arch_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("archive");
    let plan = if opts.smart_extract {
        plan_smart_extract(&base_dest, arch_name, &active_names, opts.overwrite, false)
    } else {
        SmartExtractPlan {
            strip_prefix: detect_redundant_root_prefix(&base_dest, &active_names),
            target_dir: base_dest,
            is_single_file: false,
        }
    };
    fs::create_dir_all(&plan.target_dir)?;
    let base_canon = fs::canonicalize(&plan.target_dir).unwrap_or_else(|_| plan.target_dir.clone());

    let mut dirs = HashSet::<PathBuf>::new();
    let mut store_jobs: Vec<(&Rar5BlockSpan, PathBuf, String)> = Vec::new();
    let mut comp_targets: HashMap<usize, PathBuf> = HashMap::new();

    for (ord, blk) in file_blocks.iter().enumerate() {
        let norm = &all_names[ord];
        if is_os_junk_entry(norm) {
            continue;
        }
        let wanted = sel.is_empty() || {
            let nl = norm.to_ascii_lowercase();
            sel.contains(&nl) || sel.iter().any(|p| nl.starts_with(&format!("{p}/")))
        };
        if !wanted {
            continue;
        }
        let rel = strip_entry_root_prefix(norm, &plan.strip_prefix);
        if rel.is_empty() {
            continue;
        }
        let mut target = ensure_safe_extract_path(&base_canon, rel).map_err(|e| anyhow!(e))?;
        if blk.is_dir {
            dirs.insert(target);
            continue;
        }
        if !opts.overwrite && target.exists() {
            if plan.is_single_file {
                target = unique_collision_safe_path(&target);
            } else {
                continue;
            }
        }
        if let Some(p) = target.parent() {
            dirs.insert(p.to_path_buf());
        }
        if blk.method == 0 && blk.data_size == blk.unpacked_size {
            store_jobs.push((blk, target, norm.clone()));
        } else {
            comp_targets.insert(ord, target);
        }
    }

    for d in dirs {
        fs::create_dir_all(d)?;
    }

    let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
    let pool = sched.build_pool()?;
    let files_done = AtomicUsize::new(0);
    let bytes_done = AtomicU64::new(0);
    let first_err: Mutex<Option<anyhow::Error>> = Mutex::new(None);

    // 1. Native parallel Store extraction directly from Mmap with AVX2 CRC32 verification
    if !store_jobs.is_empty() {
        pool.install(|| {
            store_jobs.into_par_iter().for_each(|(blk, target, norm)| {
                if first_err.lock().map(|g| g.is_some()).unwrap_or(false) {
                    return;
                }
                if !progress.check_control() {
                    if let Ok(mut g) = first_err.lock() {
                        if g.is_none() {
                            *g = Some(anyhow!("Cancelled"));
                        }
                    }
                    return;
                }
                let slice = &mmap[blk.data_start..blk.block_end];
                if let Some(expected_crc) = blk.crc32 {
                    let got = crc32fast::hash(slice);
                    if got != expected_crc {
                        if let Ok(mut g) = first_err.lock() {
                            if g.is_none() {
                                *g = Some(anyhow!("RAR5 Store CRC mismatch for {norm}: {got:08X} != {expected_crc:08X}"));
                            }
                        }
                        return;
                    }
                }
                if let Err(e) = fs::write(&target, slice) {
                    if let Ok(mut g) = first_err.lock() {
                        if g.is_none() {
                            *g = Some(anyhow!("RAR5 Store write error for {norm}: {e}"));
                        }
                    }
                    return;
                }
                let fd = files_done.fetch_add(1, Ordering::Relaxed) + 1;
                let bd = bytes_done.fetch_add(blk.unpacked_size, Ordering::Relaxed) + blk.unpacked_size;
                progress.on_progress(bd, total_bytes, fd, total_files, &norm);
            });
        });
        if let Some(e) = first_err.lock().ok().and_then(|mut g| g.take()) {
            return Err(e);
        }
    }

    // 2. Parallel multi-handle UnRAR extraction ONLY for compressed entries
    if !comp_targets.is_empty() {
        let comp_list: Vec<usize> = comp_targets.keys().copied().collect();
        let comp_targets = Arc::new(comp_targets);
        let k = sched.threads.clamp(1, 8).min(comp_list.len());
        let mut worker_sets: Vec<HashSet<usize>> = (0..k).map(|_| HashSet::new()).collect();
        for (i, ord) in comp_list.into_iter().enumerate() {
            worker_sets[i % k].insert(ord);
        }

        let (tx, rx) = crossbeam_channel::bounded::<(PathBuf, Vec<u8>)>((k * 4).clamp(16, 96));
        let write_err: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let we_c = write_err.clone();
        let writer_threads = sched.threads.clamp(2, 6);

        let pipe_res = std::thread::scope(|scope| -> Result<()> {
            let wh = scope.spawn(move || {
                let mut handles = Vec::with_capacity(writer_threads);
                for _ in 0..writer_threads {
                    let rx_c = rx.clone();
                    let we_w = we_c.clone();
                    handles.push(std::thread::spawn(move || {
                        while let Ok((p, data)) = rx_c.recv() {
                            if let Err(e) = fs::write(&p, &data) {
                                if let Ok(mut g) = we_w.lock() {
                                    if g.is_none() {
                                        *g = Some(e.to_string());
                                    }
                                }
                            }
                        }
                    }));
                }
                for h in handles {
                    let _ = h.join();
                }
            });

            pool.install(|| {
                worker_sets.into_par_iter().for_each(|my_set| {
                    if my_set.is_empty() || first_err.lock().map(|g| g.is_some()).unwrap_or(false) {
                        return;
                    }
                    let mut cur = match unrar::Archive::new(arch_path).open_for_processing() {
                        Ok(c) => c,
                        Err(e) => {
                            if let Ok(mut g) = first_err.lock() {
                                if g.is_none() {
                                    *g = Some(anyhow!("RAR5 extract open error: {e}"));
                                }
                            }
                            return;
                        }
                    };
                    let mut ord = 0usize;
                    let max_ord = my_set.iter().copied().max().unwrap_or(0);
                    loop {
                        if ord > max_ord || !progress.check_control() {
                            break;
                        }
                        match cur.read_header() {
                            Ok(Some(header)) => {
                                let mine = my_set.contains(&ord);
                                ord += 1;
                                if mine && !header.entry().is_directory() {
                                    let norm = normalize_archive_name(
                                        &header.entry().filename.to_string_lossy().replace('\\', "/"),
                                    );
                                    let sz = header.entry().unpacked_size;
                                    if let Some(target) = comp_targets.get(&(ord - 1)).cloned() {
                                        let res = if sz <= 16 * 1024 * 1024 {
                                            header.read().map(|(data, next)| {
                                                let _ = tx.send((target, data));
                                                next
                                            })
                                        } else {
                                            header.extract_to(&target)
                                        };
                                        match res {
                                            Ok(next) => {
                                                cur = next;
                                                let fd = files_done.fetch_add(1, Ordering::Relaxed) + 1;
                                                let bd = bytes_done.fetch_add(sz, Ordering::Relaxed) + sz;
                                                progress.on_progress(bd, total_bytes, fd, total_files, &norm);
                                                continue;
                                            }
                                            Err(e) => {
                                                if let Ok(mut g) = first_err.lock() {
                                                    if g.is_none() {
                                                        *g = Some(anyhow!("RAR5 extract error: {e}"));
                                                    }
                                                }
                                                break;
                                            }
                                        }
                                    }
                                }
                                match header.skip() {
                                    Ok(next) => cur = next,
                                    Err(e) => {
                                        if let Ok(mut g) = first_err.lock() {
                                            if g.is_none() {
                                                *g = Some(anyhow!("RAR5 skip error: {e}"));
                                            }
                                        }
                                        break;
                                    }
                                }
                            }
                            Ok(None) => break,
                            Err(e) => {
                                if let Ok(mut g) = first_err.lock() {
                                    if g.is_none() {
                                        *g = Some(anyhow!("RAR5 read error: {e}"));
                                    }
                                }
                                break;
                            }
                        }
                    }
                });
            });

            drop(tx);
            let _ = wh.join();
            Ok(())
        });
        pipe_res?;
        if let Some(e) = first_err.into_inner().ok().flatten() {
            return Err(e);
        }
        if let Some(msg) = write_err.lock().ok().and_then(|g| g.clone()) {
            return Err(anyhow!("RAR5 write error: {msg}"));
        }
    }

    Ok(Some((
        files_done.load(Ordering::Relaxed),
        bytes_done.load(Ordering::Relaxed),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::zip_fast::NoopProgress;

    #[test]
    fn native_rar5_pack_and_unrar_roundtrip() {
        let base = std::env::temp_dir().join(format!("storm_rar5_test_{}", rand::random::<u32>()));
        let src_dir = base.join("sample_folder");
        let sub_dir = src_dir.join("nested");
        fs::create_dir_all(&sub_dir).expect("create sample dirs");
        fs::write(src_dir.join("hello.txt"), b"STORM ARCHIVATOR native RAR5 test payload!").expect("write hello");
        fs::write(sub_dir.join("data.bin"), vec![0x5Au8; 8192]).expect("write bin");

        let out_rar = base.join("sample_folder.rar");
        let opts = PackOptions {
            sources: vec![src_dir.to_string_lossy().to_string()],
            output_path: out_rar.to_string_lossy().to_string(),
            format: "rar".to_string(),
            level: 2,
            method: String::new(),
            profile: crate::engine::scheduler::ResourceProfile::Balanced,
            custom_threads: 2,
            ram_limit_mb: 256,
            smart_auto_store: true,
            password: String::new(),
            aes256: true,
            encrypt_headers: false,
            solid: false,
            split_mb: 0,
            comment: String::new(),
            excludes: Vec::new(),
            base_dir: base.to_string_lossy().to_string(),
            delete_sources_after: false,
            verify_after_pack: false,
            sfx: false,
            separate_archives: false,
        };

        let sz = pack_rar5_native_compressed(&opts, Arc::new(NoopProgress)).expect("native rar5 pack");
        assert!(sz > 64 && sz < 2048, "expected genuinely compressed rar5 size << 8192, got {sz}");

        // Verify with official unrar library
        let mut names = Vec::new();
        let mut arch = unrar::Archive::new(&out_rar).open_for_processing().expect("open rar5");
        while let Some(hdr) = arch.read_header().expect("read rar5 header") {
            let name = hdr.entry().filename.to_string_lossy().replace('\\', "/");
            names.push(name);
            arch = hdr.test().expect("crc32 test rar5 entry");
        }
        assert!(names.iter().any(|n| n.ends_with("hello.txt")), "missing hello.txt in {names:?}");
        assert!(names.iter().any(|n| n.ends_with("data.bin")), "missing data.bin in {names:?}");

        let _ = fs::remove_dir_all(&base);
    }
}
