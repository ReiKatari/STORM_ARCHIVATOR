use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use anyhow::{anyhow, Context, Result};
use base64::Engine;
use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveTime, TimeZone, Timelike};
use crossbeam_channel::bounded;
use flate2::{Compress, Compression, FlushCompress};
use memmap2::Mmap;
use rayon::prelude::*;
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipArchive, ZipWriter};

use crate::engine::crc_combine::{crc32_combine, crc32_fast};
use crate::engine::entropy::{
    should_auto_store_for_level, shannon_entropy, ArchiveFormat,
};
use crate::engine::scheduler::SchedulerConfig;
use crate::engine::security::{
    decode_filename_bytes, detect_redundant_root_prefix, ensure_safe_extract_path, is_excluded,
    is_os_junk_entry, normalize_archive_name, plan_smart_extract, strip_entry_root_prefix,
    unique_collision_safe_path, SmartExtractPlan,
};
use crate::models::{ArchiveEntry, ArchiveInfo, ExtractOptions, PackOptions};

/// Threshold above which a single file uses Parallel Striped RFC-1951 Deflate
/// (`zlib-rs` SIMD + adaptive stored blocks + `crc32_combine` Galois matrix merge).
const STRIPED_THRESHOLD: u64 = 4 * 1024 * 1024;
const STRIPE_CHUNK_SIZE: usize = 2 * 1024 * 1024;
const STORED_PIPE_CHUNK: usize = 4 * 1024 * 1024;
/// Maximum file size buffered directly inside a single parallel worker item (Path A).
const FAST_INMEM_LIMIT: u64 = 4 * 1024 * 1024;

/// ZIP Method IDs
const METHOD_STORED: u16 = 0;
const METHOD_DEFLATE: u16 = 8;
const METHOD_BZIP2: u16 = 12;
const METHOD_LZMA: u16 = 14;
const METHOD_ZSTD: u16 = 93;
const METHOD_XZ: u16 = 95;
const METHOD_AES: u16 = 99;

/// Flags
const GP_UTF8: u16 = 1 << 11;
const GP_DATA_DESC: u16 = 1 << 3;

/// Open a file with Windows `FILE_FLAG_SEQUENTIAL_SCAN` (`0x0800_0000`) for maximum NVMe read-ahead.
pub fn open_seq_read(path: &Path) -> std::io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x0800_0000);
    }
    opts.open(path)
}

#[inline]
fn profile_out_buf_size(sched: &SchedulerConfig) -> usize {
    if sched.ram_limit_mb >= 512 {
        16 * 1024 * 1024
    } else if sched.ram_limit_mb >= 192 {
        8 * 1024 * 1024
    } else {
        2 * 1024 * 1024
    }
}

pub trait ProgressSink: Send + Sync {
    fn on_progress(&self, bytes_done: u64, bytes_total: u64, files_done: usize, files_total: usize, current: &str);
    fn on_output_bytes(&self, out_bytes: u64);
    fn check_control(&self) -> bool; // returns false if cancelled
}

pub struct NoopProgress;
impl ProgressSink for NoopProgress {
    fn on_progress(&self, _bd: u64, _bt: u64, _fd: usize, _ft: usize, _c: &str) {}
    fn on_output_bytes(&self, _ob: u64) {}
    fn check_control(&self) -> bool { true }
}

thread_local! {
    static TL_DECOMPRESSOR: RefCell<libdeflater::Decompressor> = RefCell::new(libdeflater::Decompressor::new());
}

fn make_compressor(level: i32) -> libdeflater::Compressor {
    let clamped = level.clamp(0, 12);
    let lvl = libdeflater::CompressionLvl::new(clamped)
        .unwrap_or_else(|_| libdeflater::CompressionLvl::new(3).unwrap());
    libdeflater::Compressor::new(lvl)
}

#[inline]
fn map_zip_level_to_libdeflate(ui_level: u32) -> i32 {
    match ui_level {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 4,
        4 => 6,
        5 => 9,
        _ => 12,
    }
}

#[inline]
fn map_zip_level_to_zlib(ui_level: u32) -> Compression {
    match ui_level {
        0 => Compression::none(),
        1 => Compression::new(1),
        2 => Compression::new(2),
        3 => Compression::new(3),
        4 => Compression::new(5),
        5 => Compression::new(7),
        _ => Compression::new(9),
    }
}

/// Emit valid byte-aligned RFC-1951 uncompressed (stored, BTYPE=00) blocks.
/// Each block is up to 65535 bytes; if `is_final_stripe`, the last block sets BFINAL=1.
fn emit_rfc1951_stored_blocks(raw: &[u8], is_final_stripe: bool, out: &mut Vec<u8>) {
    let num_blocks = (raw.len() + 65534) / 65535;
    out.reserve(raw.len() + num_blocks * 5 + 5);
    if raw.is_empty() {
        if is_final_stripe {
            out.extend_from_slice(&[0x01, 0x00, 0x00, 0xFF, 0xFF]);
        }
        return;
    }
    let mut off = 0usize;
    while off < raw.len() {
        let len = (raw.len() - off).min(65535);
        let is_last_block = is_final_stripe && (off + len == raw.len());
        let bfinal = if is_last_block { 0x01u8 } else { 0x00u8 };
        let l16 = len as u16;
        let nl16 = !l16;
        out.push(bfinal);
        out.extend_from_slice(&l16.to_le_bytes());
        out.extend_from_slice(&nl16.to_le_bytes());
        out.extend_from_slice(&raw[off..off + len]);
        off += len;
    }
}

fn system_time_to_dos(st: Option<SystemTime>) -> (u16, u16) {
    let dt: DateTime<Local> = st.unwrap_or_else(SystemTime::now).into();
    let year = dt.year().clamp(1980, 2107) as u16;
    let month = dt.month().clamp(1, 12) as u16;
    let day = dt.day().clamp(1, 31) as u16;
    let hour = dt.hour().clamp(0, 23) as u16;
    let min = dt.minute().clamp(0, 59) as u16;
    let sec = (dt.second() / 2).clamp(0, 29) as u16;
    let dos_date = ((year - 1980) << 9) | (month << 5) | day;
    let dos_time = (hour << 11) | (min << 5) | sec;
    (dos_time, dos_date)
}

fn dos_to_system_time(dos_time: u16, dos_date: u16) -> Option<SystemTime> {
    let year = ((dos_date >> 9) & 0x7F) as i32 + 1980;
    let month = ((dos_date >> 5) & 0x0F).clamp(1, 12) as u32;
    let day = (dos_date & 0x1F).clamp(1, 31) as u32;
    let hour = ((dos_time >> 11) & 0x1F).min(23) as u32;
    let min = ((dos_time >> 5) & 0x3F).min(59) as u32;
    let sec = ((dos_time & 0x1F) * 2).min(59) as u32;
    let nd = NaiveDate::from_ymd_opt(year, month, day)?;
    let nt = NaiveTime::from_hms_opt(hour, min, sec)?;
    let dt = Local.from_local_datetime(&nd.and_time(nt)).single()?;
    Some(SystemTime::from(dt))
}

pub fn dos_to_iso(dos_time: u16, dos_date: u16) -> String {
    let year = ((dos_date >> 9) & 0x7F) as i32 + 1980;
    let month = ((dos_date >> 5) & 0x0F).clamp(1, 12);
    let day = (dos_date & 0x1F).clamp(1, 31);
    let hour = ((dos_time >> 11) & 0x1F).min(23);
    let min = ((dos_time >> 5) & 0x3F).min(59);
    let sec = ((dos_time & 0x1F) * 2).min(59);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{min:02}:{sec:02}")
}

#[derive(Clone)]
pub struct DiskItem {
    pub full_path: PathBuf,
    pub archive_name: String,
    pub is_dir: bool,
    pub size: u64,
    pub dos_time: u16,
    pub dos_date: u16,
    pub ext_attr: u32,
}

pub fn collect_sources(sources: &[String], base_dir: &str, excludes: &[String]) -> Result<(Vec<DiskItem>, u64)> {
    let mut items = Vec::new();
    let mut total_bytes = 0u64;
    let base_override = if !base_dir.trim().is_empty() {
        Some(PathBuf::from(base_dir))
    } else {
        None
    };

    for src in sources {
        let p = PathBuf::from(src);
        if !p.exists() {
            return Err(anyhow!("Source not found: {}", p.display()));
        }
        let anchor = base_override
            .clone()
            .or_else(|| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));

        if p.is_file() {
            let rel = p
                .strip_prefix(&anchor)
                .unwrap_or_else(|_| Path::new(p.file_name().unwrap_or_default()))
                .to_string_lossy()
                .to_string();
            let norm = normalize_archive_name(&rel);
            if norm.is_empty() || is_excluded(&norm, excludes) {
                continue;
            }
            let meta = fs::metadata(&p)?;
            let (dt, dd) = system_time_to_dos(meta.modified().ok());
            total_bytes += meta.len();
            items.push(DiskItem {
                full_path: p,
                archive_name: norm,
                is_dir: false,
                size: meta.len(),
                dos_time: dt,
                dos_date: dd,
                ext_attr: 0x20,
            });
        } else {
            let walker = WalkDir::new(&p).follow_links(false).into_iter();
            for entry in walker.filter_map(|e| e.ok()) {
                let ep = entry.path();
                let rel = ep
                    .strip_prefix(&anchor)
                    .unwrap_or_else(|_| ep.strip_prefix(&p).unwrap_or(ep))
                    .to_string_lossy()
                    .to_string();
                let norm = normalize_archive_name(&rel);
                if norm.is_empty() || is_excluded(&norm, excludes) {
                    continue;
                }
                let meta = match entry.metadata() {
                    Ok(m) => m,
                    Err(_) => continue,
                };
                let (dt, dd) = system_time_to_dos(meta.modified().ok());
                if meta.is_dir() {
                    items.push(DiskItem {
                        full_path: ep.to_path_buf(),
                        archive_name: format!("{norm}/"),
                        is_dir: true,
                        size: 0,
                        dos_time: dt,
                        dos_date: dd,
                        ext_attr: 0x10,
                    });
                } else if meta.is_file() {
                    total_bytes += meta.len();
                    items.push(DiskItem {
                        full_path: ep.to_path_buf(),
                        archive_name: norm,
                        is_dir: false,
                        size: meta.len(),
                        dos_time: dt,
                        dos_date: dd,
                        ext_attr: 0x20,
                    });
                }
            }
        }
    }
    Ok((items, total_bytes))
}

struct CdRecord {
    name: Vec<u8>,
    method: u16,
    flags: u16,
    dos_time: u16,
    dos_date: u16,
    crc32: u32,
    comp_size: u64,
    uncomp_size: u64,
    local_offset: u64,
    ext_attr: u32,
}

/// Pure-speed ZIP64 writer that accepts raw pre-compressed payloads directly with zero re-compression.
struct RawZipWriter<W: Write + Seek> {
    out: W,
    pos: u64,
    records: Vec<CdRecord>,
    comment: Vec<u8>,
}

impl<W: Write + Seek> RawZipWriter<W> {
    fn new(out: W, comment: &str) -> Self {
        Self {
            out,
            pos: 0,
            records: Vec::new(),
            comment: comment.as_bytes().to_vec(),
        }
    }

    fn write_all_counted(&mut self, buf: &[u8]) -> Result<()> {
        self.out.write_all(buf)?;
        self.pos += buf.len() as u64;
        Ok(())
    }

    fn write_entry_complete(
        &mut self,
        name: &str,
        method: u16,
        dos_time: u16,
        dos_date: u16,
        crc32: u32,
        uncomp_size: u64,
        payload: &[u8],
        ext_attr: u32,
    ) -> Result<()> {
        let name_bytes = name.as_bytes();
        let comp_size = payload.len() as u64;
        let need_zip64 = comp_size >= 0xFFFF_FFFF || uncomp_size >= 0xFFFF_FFFF;
        let local_offset = self.pos;
        let flags = if name.is_ascii() { 0 } else { GP_UTF8 };
        let ver_needed: u16 = if need_zip64 { 45 } else { 20 };

        let mut extra = Vec::with_capacity(if need_zip64 { 20 } else { 0 });
        if need_zip64 {
            extra.extend_from_slice(&0x0001u16.to_le_bytes());
            extra.extend_from_slice(&16u16.to_le_bytes());
            extra.extend_from_slice(&uncomp_size.to_le_bytes());
            extra.extend_from_slice(&comp_size.to_le_bytes());
        }

        let mut hdr = Vec::with_capacity(30 + name_bytes.len() + extra.len());
        hdr.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        hdr.extend_from_slice(&ver_needed.to_le_bytes());
        hdr.extend_from_slice(&flags.to_le_bytes());
        hdr.extend_from_slice(&method.to_le_bytes());
        hdr.extend_from_slice(&dos_time.to_le_bytes());
        hdr.extend_from_slice(&dos_date.to_le_bytes());
        hdr.extend_from_slice(&crc32.to_le_bytes());
        hdr.extend_from_slice(&(if need_zip64 { 0xFFFF_FFFFu32 } else { comp_size as u32 }).to_le_bytes());
        hdr.extend_from_slice(&(if need_zip64 { 0xFFFF_FFFFu32 } else { uncomp_size as u32 }).to_le_bytes());
        hdr.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        hdr.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        hdr.extend_from_slice(name_bytes);
        hdr.extend_from_slice(&extra);

        self.write_all_counted(&hdr)?;
        if !payload.is_empty() {
            self.write_all_counted(payload)?;
        }

        self.records.push(CdRecord {
            name: name_bytes.to_vec(),
            method,
            flags,
            dos_time,
            dos_date,
            crc32,
            comp_size,
            uncomp_size,
            local_offset,
            ext_attr,
        });
        Ok(())
    }

    fn begin_stream_entry(
        &mut self,
        name: &str,
        method: u16,
        dos_time: u16,
        dos_date: u16,
        expected_uncomp_size: u64,
    ) -> Result<(u64, u16, Vec<u8>, bool)> {
        let name_bytes = name.as_bytes().to_vec();
        let local_offset = self.pos;
        let need_zip64_slot = expected_uncomp_size >= 0xFFFF_FFFF;
        let flags = if name.is_ascii() { 0 } else { GP_UTF8 };
        let ver_needed: u16 = if need_zip64_slot { 45 } else { 20 };

        let extra_len: u16 = if need_zip64_slot { 20 } else { 0 };
        let mut hdr = Vec::with_capacity(30 + name_bytes.len() + extra_len as usize);
        hdr.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        hdr.extend_from_slice(&ver_needed.to_le_bytes());
        hdr.extend_from_slice(&flags.to_le_bytes());
        hdr.extend_from_slice(&method.to_le_bytes());
        hdr.extend_from_slice(&dos_time.to_le_bytes());
        hdr.extend_from_slice(&dos_date.to_le_bytes());
        hdr.extend_from_slice(&0u32.to_le_bytes());
        hdr.extend_from_slice(&0u32.to_le_bytes());
        hdr.extend_from_slice(&0u32.to_le_bytes());
        hdr.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        hdr.extend_from_slice(&extra_len.to_le_bytes());
        hdr.extend_from_slice(&name_bytes);
        if need_zip64_slot {
            hdr.extend_from_slice(&0x0001u16.to_le_bytes());
            hdr.extend_from_slice(&16u16.to_le_bytes());
            hdr.extend_from_slice(&0u64.to_le_bytes());
            hdr.extend_from_slice(&0u64.to_le_bytes());
        }
        self.write_all_counted(&hdr)?;
        Ok((local_offset, flags, name_bytes, need_zip64_slot))
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_stream_entry(
        &mut self,
        local_offset: u64,
        flags: u16,
        name_bytes: Vec<u8>,
        need_zip64_slot: bool,
        method: u16,
        dos_time: u16,
        dos_date: u16,
        crc32: u32,
        comp_size: u64,
        uncomp_size: u64,
        ext_attr: u32,
    ) -> Result<()> {
        let end_pos = self.pos;
        let overflow = comp_size >= 0xFFFF_FFFF || uncomp_size >= 0xFFFF_FFFF;
        self.out.seek(SeekFrom::Start(local_offset + 14))?;
        self.out.write_all(&crc32.to_le_bytes())?;
        if need_zip64_slot {
            self.out.write_all(&0xFFFF_FFFFu32.to_le_bytes())?;
            self.out.write_all(&0xFFFF_FFFFu32.to_le_bytes())?;
            self.out.seek(SeekFrom::Start(local_offset + 30 + name_bytes.len() as u64 + 4))?;
            self.out.write_all(&uncomp_size.to_le_bytes())?;
            self.out.write_all(&comp_size.to_le_bytes())?;
            self.out.seek(SeekFrom::Start(end_pos))?;
        } else if !overflow {
            self.out.write_all(&(comp_size as u32).to_le_bytes())?;
            self.out.write_all(&(uncomp_size as u32).to_le_bytes())?;
            self.out.seek(SeekFrom::Start(end_pos))?;
        } else {
            self.out.seek(SeekFrom::Start(local_offset + 6))?;
            let dd_flags = flags | GP_DATA_DESC;
            self.out.write_all(&dd_flags.to_le_bytes())?;
            self.out.seek(SeekFrom::Start(end_pos))?;
            let mut dd = Vec::with_capacity(24);
            dd.extend_from_slice(&0x0807_4B50u32.to_le_bytes());
            dd.extend_from_slice(&crc32.to_le_bytes());
            dd.extend_from_slice(&comp_size.to_le_bytes());
            dd.extend_from_slice(&uncomp_size.to_le_bytes());
            self.write_all_counted(&dd)?;
            self.records.push(CdRecord {
                name: name_bytes,
                method,
                flags: dd_flags,
                dos_time,
                dos_date,
                crc32,
                comp_size,
                uncomp_size,
                local_offset,
                ext_attr,
            });
            return Ok(());
        }

        self.records.push(CdRecord {
            name: name_bytes,
            method,
            flags,
            dos_time,
            dos_date,
            crc32,
            comp_size,
            uncomp_size,
            local_offset,
            ext_attr,
        });
        Ok(())
    }

    fn finish(mut self) -> Result<u64> {
        let cd_offset = self.pos;
        let mut cd_buf = Vec::with_capacity(self.records.len() * 64);

        for rec in &self.records {
            let need_zip64_c = rec.comp_size >= 0xFFFF_FFFF;
            let need_zip64_u = rec.uncomp_size >= 0xFFFF_FFFF;
            let need_zip64_o = rec.local_offset >= 0xFFFF_FFFF;
            let need_zip64 = need_zip64_c || need_zip64_u || need_zip64_o;
            let ver_needed: u16 = if need_zip64 || (rec.flags & GP_DATA_DESC) != 0 { 45 } else { 20 };

            let mut extra = Vec::new();
            if need_zip64 {
                let mut z64_fields = Vec::new();
                if need_zip64_u { z64_fields.extend_from_slice(&rec.uncomp_size.to_le_bytes()); }
                if need_zip64_c { z64_fields.extend_from_slice(&rec.comp_size.to_le_bytes()); }
                if need_zip64_o { z64_fields.extend_from_slice(&rec.local_offset.to_le_bytes()); }
                extra.extend_from_slice(&0x0001u16.to_le_bytes());
                extra.extend_from_slice(&(z64_fields.len() as u16).to_le_bytes());
                extra.extend_from_slice(&z64_fields);
            }

            cd_buf.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
            cd_buf.extend_from_slice(&((3u16 << 8) | 45).to_le_bytes());
            cd_buf.extend_from_slice(&ver_needed.to_le_bytes());
            cd_buf.extend_from_slice(&rec.flags.to_le_bytes());
            cd_buf.extend_from_slice(&rec.method.to_le_bytes());
            cd_buf.extend_from_slice(&rec.dos_time.to_le_bytes());
            cd_buf.extend_from_slice(&rec.dos_date.to_le_bytes());
            cd_buf.extend_from_slice(&rec.crc32.to_le_bytes());
            cd_buf.extend_from_slice(&(if need_zip64_c { 0xFFFF_FFFFu32 } else { rec.comp_size as u32 }).to_le_bytes());
            cd_buf.extend_from_slice(&(if need_zip64_u { 0xFFFF_FFFFu32 } else { rec.uncomp_size as u32 }).to_le_bytes());
            cd_buf.extend_from_slice(&(rec.name.len() as u16).to_le_bytes());
            cd_buf.extend_from_slice(&(extra.len() as u16).to_le_bytes());
            cd_buf.extend_from_slice(&0u16.to_le_bytes());
            cd_buf.extend_from_slice(&0u16.to_le_bytes());
            cd_buf.extend_from_slice(&0u16.to_le_bytes());
            cd_buf.extend_from_slice(&rec.ext_attr.to_le_bytes());
            cd_buf.extend_from_slice(&(if need_zip64_o { 0xFFFF_FFFFu32 } else { rec.local_offset as u32 }).to_le_bytes());
            cd_buf.extend_from_slice(&rec.name);
            cd_buf.extend_from_slice(&extra);
        }

        let cd_size = cd_buf.len() as u64;
        self.write_all_counted(&cd_buf)?;

        let total_entries = self.records.len() as u64;
        let need_eocd64 = total_entries >= 0xFFFF || cd_size >= 0xFFFF_FFFF || cd_offset >= 0xFFFF_FFFF;
        if need_eocd64 {
            let eocd64_offset = self.pos;
            let mut e64 = Vec::with_capacity(56 + 20);
            e64.extend_from_slice(&0x0606_4B50u32.to_le_bytes());
            e64.extend_from_slice(&44u64.to_le_bytes());
            e64.extend_from_slice(&45u16.to_le_bytes());
            e64.extend_from_slice(&45u16.to_le_bytes());
            e64.extend_from_slice(&0u32.to_le_bytes());
            e64.extend_from_slice(&0u32.to_le_bytes());
            e64.extend_from_slice(&total_entries.to_le_bytes());
            e64.extend_from_slice(&total_entries.to_le_bytes());
            e64.extend_from_slice(&cd_size.to_le_bytes());
            e64.extend_from_slice(&cd_offset.to_le_bytes());
            e64.extend_from_slice(&0x0706_4B50u32.to_le_bytes());
            e64.extend_from_slice(&0u32.to_le_bytes());
            e64.extend_from_slice(&eocd64_offset.to_le_bytes());
            e64.extend_from_slice(&1u32.to_le_bytes());
            self.write_all_counted(&e64)?;
        }

        let comment_len = self.comment.len().min(65535);
        let mut eocd = Vec::with_capacity(22 + comment_len);
        eocd.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
        eocd.extend_from_slice(&0u16.to_le_bytes());
        eocd.extend_from_slice(&0u16.to_le_bytes());
        eocd.extend_from_slice(&(if need_eocd64 { 0xFFFFu16 } else { total_entries as u16 }).to_le_bytes());
        eocd.extend_from_slice(&(if need_eocd64 { 0xFFFFu16 } else { total_entries as u16 }).to_le_bytes());
        eocd.extend_from_slice(&(if need_eocd64 { 0xFFFF_FFFFu32 } else { cd_size as u32 }).to_le_bytes());
        eocd.extend_from_slice(&(if need_eocd64 { 0xFFFF_FFFFu32 } else { cd_offset as u32 }).to_le_bytes());
        eocd.extend_from_slice(&(comment_len as u16).to_le_bytes());
        eocd.extend_from_slice(&self.comment[..comment_len]);
        self.write_all_counted(&eocd)?;

        self.out.flush()?;
        Ok(self.pos)
    }
}

struct PreparedEntry {
    item: DiskItem,
    method: u16,
    crc32: u32,
    payload: Vec<u8>,
}

/// Counting writer adapter for streaming encoders (Zstd-in-ZIP, TAR.*, etc.).
struct CountingWriter<W: Write> {
    inner: W,
    count: u64,
}
impl<W: Write> Write for CountingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.count += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// HyperZIP v2 parallel pack engine.
/// - Path A (`< 4 MB`): sorted by path, thread-local reusable scratch buffers, `libdeflater` AVX2 or `zstd`
/// - Path B (`>= 4 MB`): 3-stage overlapped pipeline (`Reader -> Rayon -> Ordered Writer`) with
///   multi-point entropy probe, adaptive RFC-1951 stored stripes, and `crc32_combine` Galois merge
/// - Path C: Encrypted (AES-256) or exotic codecs (`bzip2`, `lzma`, `xz`)
pub fn pack_zip(opts: &PackOptions, progress: Arc<dyn ProgressSink>) -> Result<u64> {
    let out_path = PathBuf::from(&opts.output_path);
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let (items, total_bytes) = collect_sources(&opts.sources, &opts.base_dir, &opts.excludes)?;
    let files_total = items.iter().filter(|i| !i.is_dir).count();
    let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
    let pool = sched.build_pool()?;

    let method_lower = opts.method.trim().to_ascii_lowercase();
    let use_special_path = !opts.password.is_empty()
        || matches!(method_lower.as_str(), "bzip2" | "lzma" | "xz");

    let out_size = if use_special_path {
        pack_zip_special(&out_path, &items, total_bytes, files_total, opts, &sched, progress.clone())?
    } else {
        pack_zip_hyper(&out_path, &items, total_bytes, files_total, opts, &sched, &pool, progress.clone())?
    };

    if opts.split_mb > 0 && out_size > opts.split_mb * 1024 * 1024 {
        split_file_into_volumes(&out_path, opts.split_mb * 1024 * 1024)?;
    }
    Ok(out_size)
}

fn pack_zip_hyper(
    out_path: &Path,
    items: &[DiskItem],
    total_bytes: u64,
    files_total: usize,
    opts: &PackOptions,
    sched: &SchedulerConfig,
    pool: &rayon::ThreadPool,
    progress: Arc<dyn ProgressSink>,
) -> Result<u64> {
    let file = File::create(out_path).with_context(|| format!("Cannot create {}", out_path.display()))?;
    let buf_writer = BufWriter::with_capacity(profile_out_buf_size(sched), file);
    let mut writer = RawZipWriter::new(buf_writer, &opts.comment);

    let use_zstd = opts.method.eq_ignore_ascii_case("zstd");
    let store_only = opts.level == 0 || opts.method.eq_ignore_ascii_case("store");
    let level_ld = map_zip_level_to_libdeflate(opts.level);
    let level_zl = map_zip_level_to_zlib(opts.level);
    let level_zstd = crate::engine::zstd_fast::map_ui_level_to_zstd(opts.level);
    let smart_store = opts.smart_auto_store;
    // On Maximum/Ultra (lvl 5-6), keep files up to 24 MB in Path A so libdeflater lvl 9/12 runs single-pass!
    let inmem_limit = if opts.level >= 5 && sched.ram_limit_mb >= 256 {
        24 * 1024 * 1024
    } else {
        FAST_INMEM_LIMIT
    };

    let bytes_done = Arc::new(AtomicU64::new(0));
    let files_done = Arc::new(AtomicUsize::new(0));
    let cancelled = Arc::new(AtomicBool::new(false));

    // Write directories first (zero compression)
    for item in items.iter().filter(|i| i.is_dir) {
        writer.write_entry_complete(
            &item.archive_name,
            METHOD_STORED,
            item.dos_time,
            item.dos_date,
            0,
            0,
            &[],
            item.ext_attr,
        )?;
    }

    let (mut small_files, large_files): (Vec<&DiskItem>, Vec<&DiskItem>) = items
        .iter()
        .filter(|i| !i.is_dir)
        .partition(|i| i.size < inmem_limit);

    // Sort small files by path for NTFS MFT spatial read locality
    small_files.sort_unstable_by(|a, b| a.full_path.cmp(&b.full_path));

    // Path A: Bounded parallel compression with thread-local reusable scratch buffers
    if !small_files.is_empty() {
        let cap = (sched.threads * 4).clamp(12, 160);
        let (tx, rx) = bounded::<PreparedEntry>(cap);

        let bytes_done_p = bytes_done.clone();
        let files_done_p = files_done.clone();
        let cancelled_p = cancelled.clone();
        let progress_p = progress.clone();
        let path_a_err: std::sync::Mutex<Option<anyhow::Error>> = std::sync::Mutex::new(None);
        let err_ref = &path_a_err;

        let writer_res = std::thread::scope(|scope| -> Result<()> {
            let producer = scope.spawn(|| {
                pool.install(|| {
                    small_files.par_iter().for_each_init(
                        || {
                            let zc = if use_zstd {
                                zstd::bulk::Compressor::new(level_zstd).ok()
                            } else {
                                None
                            };
                            (
                                make_compressor(level_ld),
                                zc,
                                Vec::<u8>::with_capacity(64 * 1024),
                            )
                        },
                        |(comp, zcomp, in_buf), item| {
                            if cancelled_p.load(Ordering::Relaxed)
                                || err_ref.lock().map(|g| g.is_some()).unwrap_or(false)
                            {
                                return;
                            }
                            if !progress_p.check_control() {
                                cancelled_p.store(true, Ordering::Relaxed);
                                return;
                            }
                            let mut f = match open_seq_read(&item.full_path) {
                                Ok(f) => f,
                                Err(e) => {
                                    if let Ok(mut g) = err_ref.lock() {
                                        if g.is_none() {
                                            *g = Some(anyhow!("Cannot open {}: {e}", item.full_path.display()));
                                        }
                                    }
                                    return;
                                }
                            };
                            in_buf.clear();
                            if let Err(e) = f.read_to_end(in_buf) {
                                if let Ok(mut g) = err_ref.lock() {
                                    if g.is_none() {
                                        *g = Some(anyhow!("Read error {}: {e}", item.full_path.display()));
                                    }
                                }
                                return;
                            }
                            let crc = crc32_fast(in_buf);
                            let auto_skip = if smart_store {
                                crate::engine::entropy::should_auto_store_buffer_for_level(
                                    &item.full_path,
                                    in_buf,
                                    opts.level,
                                    use_zstd,
                                )
                            } else {
                                false
                            };
                            let (method, payload) = if store_only || in_buf.is_empty() || auto_skip {
                                (METHOD_STORED, in_buf.clone())
                            } else if use_zstd {
                                if let Some(zc) = zcomp.as_mut() {
                                    match zc.compress(in_buf) {
                                        Ok(out) if out.len() < in_buf.len() => (METHOD_ZSTD, out),
                                        _ => (METHOD_STORED, in_buf.clone()),
                                    }
                                } else {
                                    (METHOD_STORED, in_buf.clone())
                                }
                            } else {
                                let bound = comp.deflate_compress_bound(in_buf.len());
                                let mut out = vec![0u8; bound];
                                match comp.deflate_compress(in_buf, &mut out) {
                                    Ok(n) if n < in_buf.len() => {
                                        out.truncate(n);
                                        (METHOD_DEFLATE, out)
                                    }
                                    _ => (METHOD_STORED, in_buf.clone()),
                                }
                            };
                            let _ = tx.send(PreparedEntry {
                                item: (*item).clone(),
                                method,
                                crc32: crc,
                                payload,
                            });
                        },
                    );
                });
                drop(tx);
            });

            for prep in rx.iter() {
                writer.write_entry_complete(
                    &prep.item.archive_name,
                    prep.method,
                    prep.item.dos_time,
                    prep.item.dos_date,
                    prep.crc32,
                    prep.item.size,
                    &prep.payload,
                    prep.item.ext_attr,
                )?;
                let bd = bytes_done_p.fetch_add(prep.item.size, Ordering::Relaxed) + prep.item.size;
                let fd = files_done_p.fetch_add(1, Ordering::Relaxed) + 1;
                progress_p.on_output_bytes(writer.pos);
                progress_p.on_progress(bd, total_bytes, fd, files_total, &prep.item.archive_name);
            }

            let _ = producer.join();
            Ok(())
        });
        writer_res?;
        if let Some(e) = path_a_err.into_inner().ok().flatten() {
            drop(writer);
            let _ = fs::remove_file(out_path);
            return Err(e);
        }
    }

    if cancelled.load(Ordering::Relaxed) {
        drop(writer);
        let _ = fs::remove_file(out_path);
        return Err(anyhow!("Cancelled"));
    }

    // Path B1: Parallel medium auto-stored files (4..32 MB) with zero seek/flush overhead
    const MED_STORED_MAX: u64 = 32 * 1024 * 1024;
    let (med_candidates, mut stream_large): (Vec<&DiskItem>, Vec<&DiskItem>) = large_files
        .into_iter()
        .partition(|i| i.size <= MED_STORED_MAX);

    if !med_candidates.is_empty() {
        enum MedResult<'a> {
            Stored(&'a DiskItem, u32, Vec<u8>),
            Compress(&'a DiskItem),
        }
        let med_cap = (sched.ram_limit_mb / 32).clamp(2, 6);
        let (mtx, mrx) = bounded::<MedResult<'_>>(med_cap);
        let cancel_m = cancelled.clone();
        let progress_m = progress.clone();
        let mut med_err: Option<String> = None;

        std::thread::scope(|scope| {
            let prod = scope.spawn(|| {
                pool.install(|| {
                    med_candidates.par_iter().for_each(|item| {
                        if cancel_m.load(Ordering::Relaxed) {
                            return;
                        }
                        if !progress_m.check_control() {
                            cancel_m.store(true, Ordering::Relaxed);
                            return;
                        }
                        let Ok(mut f) = open_seq_read(&item.full_path) else {
                            let _ = mtx.send(MedResult::Compress(*item));
                            return;
                        };
                        let stored = store_only || (smart_store && should_auto_store_for_level(&item.full_path, &mut f, item.size, opts.level, use_zstd));
                        if stored {
                            let mut buf = Vec::with_capacity(item.size as usize);
                            if f.read_to_end(&mut buf).is_ok() {
                                let crc = crc32_fast(&buf);
                                let _ = mtx.send(MedResult::Stored(*item, crc, buf));
                                return;
                            }
                        }
                        let _ = mtx.send(MedResult::Compress(*item));
                    });
                });
                drop(mtx);
            });

            for res in mrx.iter() {
                match res {
                    MedResult::Stored(item, crc, buf) => {
                        if med_err.is_none() {
                            if let Err(e) = writer.write_entry_complete(
                                &item.archive_name,
                                METHOD_STORED,
                                item.dos_time,
                                item.dos_date,
                                crc,
                                buf.len() as u64,
                                &buf,
                                item.ext_attr,
                            ) {
                                med_err = Some(e.to_string());
                                cancel_m.store(true, Ordering::Relaxed);
                            } else {
                                let bd = bytes_done.fetch_add(buf.len() as u64, Ordering::Relaxed) + buf.len() as u64;
                                let fd = files_done.fetch_add(1, Ordering::Relaxed) + 1;
                                progress.on_output_bytes(writer.pos);
                                progress.on_progress(bd, total_bytes, fd, files_total, &item.archive_name);
                            }
                        }
                    }
                    MedResult::Compress(item) => {
                        stream_large.push(item);
                    }
                }
            }
            let _ = prod.join();
        });

        if cancelled.load(Ordering::Relaxed) {
            drop(writer);
            let _ = fs::remove_file(out_path);
            return Err(anyhow!("Cancelled"));
        }
        if let Some(msg) = med_err {
            drop(writer);
            let _ = fs::remove_file(out_path);
            return Err(anyhow!("{msg}"));
        }
    }

    // Path B2: Large files (> 32 MB or compressible >= 4 MB)
    for item in stream_large {
        if !progress.check_control() {
            drop(writer);
            let _ = fs::remove_file(out_path);
            return Err(anyhow!("Cancelled"));
        }
        let mut src = open_seq_read(&item.full_path)?;
        let auto_store_hit = smart_store && should_auto_store_for_level(&item.full_path, &mut src, item.size, opts.level, use_zstd);

        if store_only || auto_store_hit || item.size < STRIPED_THRESHOLD {
            // 2-stage overlapped Reader -> Writer pipeline with recycled 4 MB buffers!
            let (local_off, flags, name_bytes, z64_slot) =
                writer.begin_stream_entry(&item.archive_name, METHOD_STORED, item.dos_time, item.dos_date, item.size)?;

            let pipe_depth = 4usize;
            let (free_tx, free_rx) = bounded::<Vec<u8>>(pipe_depth);
            let (data_tx, data_rx) = bounded::<(Vec<u8>, usize, u32)>(pipe_depth);
            for _ in 0..pipe_depth {
                let _ = free_tx.send(vec![0u8; STORED_PIPE_CHUNK]);
            }

            let cancel_flag = Arc::new(AtomicBool::new(false));
            let cancel_r = cancel_flag.clone();
            let read_err = std::thread::scope(|scope| -> Result<(u64, u32)> {
                let reader_h = scope.spawn(move || -> Result<()> {
                    loop {
                        if cancel_r.load(Ordering::Relaxed) {
                            break;
                        }
                        let mut buf = match free_rx.recv() {
                            Ok(b) => b,
                            Err(_) => break,
                        };
                        let mut filled = 0usize;
                        while filled < STORED_PIPE_CHUNK {
                            let n = src.read(&mut buf[filled..])?;
                            if n == 0 { break; }
                            filled += n;
                        }
                        if filled == 0 {
                            break;
                        }
                        let crc = crc32_fast(&buf[..filled]);
                        if data_tx.send((buf, filled, crc)).is_err() {
                            break;
                        }
                    }
                    drop(data_tx);
                    Ok(())
                });

                let mut combined_crc = 0u32;
                let mut uncomp = 0u64;
                for (buf, n, crc) in data_rx.iter() {
                    if !progress.check_control() {
                        cancel_flag.store(true, Ordering::Relaxed);
                        drop(data_rx);
                        let _ = reader_h.join();
                        return Err(anyhow!("Cancelled"));
                    }
                    writer.write_all_counted(&buf[..n])?;
                    uncomp += n as u64;
                    combined_crc = if uncomp == n as u64 {
                        crc
                    } else {
                        crc32_combine(combined_crc, crc, n as u64)
                    };
                    let _ = free_tx.send(buf);
                    let bd = bytes_done.fetch_add(n as u64, Ordering::Relaxed) + n as u64;
                    progress.on_output_bytes(writer.pos);
                    progress.on_progress(bd, total_bytes, files_done.load(Ordering::Relaxed), files_total, &item.archive_name);
                }

                reader_h.join().map_err(|_| anyhow!("Reader panicked"))??;
                Ok((uncomp, combined_crc))
            });

            match read_err {
                Ok((uncomp, crc)) => {
                    writer.finish_stream_entry(
                        local_off, flags, name_bytes, z64_slot, METHOD_STORED,
                        item.dos_time, item.dos_date, crc, uncomp, uncomp, item.ext_attr,
                    )?;
                    let fd = files_done.fetch_add(1, Ordering::Relaxed) + 1;
                    progress.on_progress(bytes_done.load(Ordering::Relaxed), total_bytes, fd, files_total, &item.archive_name);
                }
                Err(e) => {
                    drop(writer);
                    let _ = fs::remove_file(out_path);
                    return Err(e);
                }
            }
            continue;
        }

        if use_zstd {
            // Parallel multithreaded Zstd-in-ZIP stream!
            let (local_off, flags, name_bytes, z64_slot) =
                writer.begin_stream_entry(&item.archive_name, METHOD_ZSTD, item.dos_time, item.dos_date, item.size)?;
            let start_pos = writer.pos;
            let mut cw = CountingWriter { inner: &mut writer.out, count: 0 };
            let mut enc = zstd::stream::write::Encoder::new(&mut cw, level_zstd)?;
            let _ = enc.multithread(sched.threads.max(1) as u32);
            if opts.level >= 5 {
                let _ = enc.long_distance_matching(true);
                let _ = enc.window_log(26);
            }
            let mut hasher = crc32fast::Hasher::new();
            let mut buf = vec![0u8; 4 * 1024 * 1024];
            let mut uncomp = 0u64;
            loop {
                if !progress.check_control() {
                    drop(enc);
                    drop(writer);
                    let _ = fs::remove_file(out_path);
                    return Err(anyhow!("Cancelled"));
                }
                let n = src.read(&mut buf)?;
                if n == 0 { break; }
                hasher.update(&buf[..n]);
                enc.write_all(&buf[..n])?;
                uncomp += n as u64;
                let bd = bytes_done.fetch_add(n as u64, Ordering::Relaxed) + n as u64;
                progress.on_progress(bd, total_bytes, files_done.load(Ordering::Relaxed), files_total, &item.archive_name);
            }
            let inner = enc.finish()?;
            let comp_len = inner.count;
            writer.pos = start_pos + comp_len;
            progress.on_output_bytes(writer.pos);
            writer.finish_stream_entry(
                local_off, flags, name_bytes, z64_slot, METHOD_ZSTD,
                item.dos_time, item.dos_date, hasher.finalize(), comp_len, uncomp, item.ext_attr,
            )?;
            let fd = files_done.fetch_add(1, Ordering::Relaxed) + 1;
            progress.on_progress(bytes_done.load(Ordering::Relaxed), total_bytes, fd, files_total, &item.archive_name);
            continue;
        }

        // True 3-Stage Overlapped Pipeline: Reader -> Rayon Workers (Adaptive Stored/Deflate) -> Reordered Writer!
        let (local_off, flags, name_bytes, z64_slot) =
            writer.begin_stream_entry(&item.archive_name, METHOD_DEFLATE, item.dos_time, item.dos_date, item.size)?;

        let num_threads = sched.threads.max(1);
        let pipe_cap = (num_threads * 2).clamp(4, 32);
        let (raw_tx, raw_rx) = bounded::<(usize, Vec<u8>, bool)>(pipe_cap);
        let (done_tx, done_rx) = bounded::<(usize, Vec<u8>, u32, u64)>(pipe_cap);
        let (free_tx, free_rx) = bounded::<Vec<u8>>(pipe_cap + 2);
        for _ in 0..(pipe_cap + 2) {
            let _ = free_tx.send(vec![0u8; STRIPE_CHUNK_SIZE]);
        }

        let cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel_r = cancel_flag.clone();
        let cancel_w = cancel_flag.clone();

        let pipe_res = std::thread::scope(|scope| -> Result<(u64, u64, u32)> {
            // Stage 1: Sequential Read-Ahead Reader with true EOF lookahead so `is_last` (BFINAL=1) is exact even if file size changed mid-read
            let reader_h = scope.spawn(move || -> Result<()> {
                let mut seq = 0usize;
                let mut pending: Option<Vec<u8>> = None;
                loop {
                    if cancel_r.load(Ordering::Relaxed) { break; }
                    let mut buf = match free_rx.recv() {
                        Ok(b) => b,
                        Err(_) => break,
                    };
                    buf.resize(STRIPE_CHUNK_SIZE, 0);
                    let mut filled = 0usize;
                    while filled < STRIPE_CHUNK_SIZE {
                        let n = src.read(&mut buf[filled..])?;
                        if n == 0 { break; }
                        filled += n;
                    }
                    if filled == 0 {
                        if let Some(last_buf) = pending.take() {
                            let _ = raw_tx.send((seq, last_buf, true));
                        }
                        break;
                    }
                    buf.truncate(filled);
                    if let Some(prev_buf) = pending.replace(buf) {
                        if raw_tx.send((seq, prev_buf, false)).is_err() {
                            break;
                        }
                        seq += 1;
                    }
                }
                if let Some(last_buf) = pending.take() {
                    if !cancel_r.load(Ordering::Relaxed) {
                        let _ = raw_tx.send((seq, last_buf, true));
                    }
                }
                drop(raw_tx);
                Ok(())
            });

            // Stage 2: Dedicated Parallel Workers (zero par_bridge overhead, reusable cbuf, zero realloc)
            let worker_h = scope.spawn(move || {
                pool.scope(|s| {
                    for _ in 0..num_threads {
                        let rx = raw_rx.clone();
                        let dtx = done_tx.clone();
                        let ftx = free_tx.clone();
                        let cw = cancel_w.clone();
                        s.spawn(move |_| {
                            let mut comp = Compress::new(level_zl, false);
                            let mut tmp = vec![0u8; 128 * 1024];
                            let mut cbuf = Vec::<u8>::with_capacity(256 * 1024);
                            while let Ok((seq, raw, is_last)) = rx.recv() {
                                if cw.load(Ordering::Relaxed) {
                                    break;
                                }
                                let raw_len = raw.len() as u64;
                                let crc = crc32_fast(&raw);

                                let skip_deflate = if smart_store && raw.len() >= 8192 {
                                    let mid = raw.len() / 2;
                                    shannon_entropy(&raw[mid..mid + 4096]) > 7.75
                                } else {
                                    false
                                };

                                cbuf.clear();
                                if skip_deflate {
                                    emit_rfc1951_stored_blocks(&raw, is_last, &mut cbuf);
                                } else {
                                    comp.reset();
                                    let flush = if is_last { FlushCompress::Finish } else { FlushCompress::Sync };
                                    let mut in_pos = 0usize;
                                    let mut ok_deflate = true;
                                    loop {
                                        let before_in = comp.total_in();
                                        let before_out = comp.total_out();
                                        let status = comp.compress(&raw[in_pos..], &mut tmp, flush);
                                        let consumed = (comp.total_in() - before_in) as usize;
                                        let produced = (comp.total_out() - before_out) as usize;
                                        in_pos += consumed;
                                        if produced > 0 {
                                            cbuf.extend_from_slice(&tmp[..produced]);
                                        }
                                        match status {
                                            Ok(flate2::Status::StreamEnd) => break,
                                            Ok(flate2::Status::Ok) if in_pos >= raw.len() && produced == 0 && !is_last => break,
                                            Ok(flate2::Status::Ok) | Ok(flate2::Status::BufError) => {
                                                if consumed == 0 && produced == 0 {
                                                    break;
                                                }
                                            }
                                            Err(_) => { ok_deflate = false; break; }
                                        }
                                    }
                                    if !ok_deflate || cbuf.len() >= raw.len() {
                                        cbuf.clear();
                                        emit_rfc1951_stored_blocks(&raw, is_last, &mut cbuf);
                                    }
                                }

                                let out = cbuf.clone();
                                let _ = ftx.send(raw);
                                if dtx.send((seq, out, crc, raw_len)).is_err() {
                                    break;
                                }
                            }
                        });
                    }
                });
                drop(done_tx);
            });

            // Stage 3: Ordered Writer draining BTreeMap reorder buffer continuously
            let mut next_seq = 0usize;
            let mut reorder = BTreeMap::<usize, (Vec<u8>, u32, u64)>::new();
            let mut combined_crc = 0u32;
            let mut total_comp = 0u64;
            let mut total_uncomp = 0u64;

            for (seq, comp_bytes, chunk_crc, raw_len) in done_rx.iter() {
                if !progress.check_control() {
                    cancel_flag.store(true, Ordering::Relaxed);
                    break;
                }
                reorder.insert(seq, (comp_bytes, chunk_crc, raw_len));
                while let Some((cb, cc, rl)) = reorder.remove(&next_seq) {
                    writer.write_all_counted(&cb)?;
                    total_comp += cb.len() as u64;
                    total_uncomp += rl;
                    combined_crc = if total_uncomp == rl {
                        cc
                    } else {
                        crc32_combine(combined_crc, cc, rl)
                    };
                    let bd = bytes_done.fetch_add(rl, Ordering::Relaxed) + rl;
                    progress.on_output_bytes(writer.pos);
                    progress.on_progress(bd, total_bytes, files_done.load(Ordering::Relaxed), files_total, &item.archive_name);
                    next_seq += 1;
                }
            }

            let _ = worker_h.join();
            let _ = reader_h.join();
            if cancel_flag.load(Ordering::Relaxed) {
                return Err(anyhow!("Cancelled"));
            }
            Ok((total_comp, total_uncomp, combined_crc))
        });

        match pipe_res {
            Ok((total_comp, total_uncomp, combined_crc)) => {
                writer.finish_stream_entry(
                    local_off, flags, name_bytes, z64_slot, METHOD_DEFLATE,
                    item.dos_time, item.dos_date, combined_crc, total_comp, total_uncomp, item.ext_attr,
                )?;
                let fd = files_done.fetch_add(1, Ordering::Relaxed) + 1;
                progress.on_progress(bytes_done.load(Ordering::Relaxed), total_bytes, fd, files_total, &item.archive_name);
            }
            Err(e) => {
                drop(writer);
                let _ = fs::remove_file(out_path);
                return Err(e);
            }
        }
    }

    let final_size = writer.finish()?;
    progress.on_output_bytes(final_size);
    progress.on_progress(total_bytes, total_bytes, files_total, files_total, "Done");
    Ok(final_size)
}

/// Path C: ZIP with AES-256 encryption, BZip2, LZMA, or XZ.
fn pack_zip_special(
    out_path: &Path,
    items: &[DiskItem],
    total_bytes: u64,
    files_total: usize,
    opts: &PackOptions,
    sched: &SchedulerConfig,
    progress: Arc<dyn ProgressSink>,
) -> Result<u64> {
    let file = File::create(out_path)?;
    let buf_writer = BufWriter::with_capacity(profile_out_buf_size(sched), file);
    let mut zw = ZipWriter::new(buf_writer);
    if !opts.comment.is_empty() {
        zw.set_comment(opts.comment.as_str());
    }

    let method = match opts.method.trim().to_ascii_lowercase().as_str() {
        "store" => CompressionMethod::Stored,
        "zstd" => CompressionMethod::Zstd,
        "bzip2" => CompressionMethod::Bzip2,
        "lzma" => CompressionMethod::Lzma,
        "xz" => CompressionMethod::Xz,
        _ => CompressionMethod::Deflated,
    };
    let lvl = match method {
        CompressionMethod::Zstd => crate::engine::zstd_fast::map_ui_level_to_zstd(opts.level) as i64,
        CompressionMethod::Stored => 0,
        _ => match opts.level {
            0 => 0,
            1 => 1,
            2 => 3,
            3 => 5,
            4 => 7,
            _ => 9,
        },
    };

    let mut bytes_done = 0u64;
    let mut files_done = 0usize;
    let mut buf = vec![0u8; 2 * 1024 * 1024];

    for item in items {
        if !progress.check_control() {
            let _ = fs::remove_file(out_path);
            return Err(anyhow!("Cancelled"));
        }
        if item.is_dir {
            zw.add_directory(&item.archive_name, SimpleFileOptions::default())?;
            continue;
        }
        let mut fopts = SimpleFileOptions::default()
            .compression_method(method)
            .compression_level(if method == CompressionMethod::Stored { None } else { Some(lvl) })
            .large_file(item.size >= 0x8000_0000);
        if !opts.password.is_empty() {
            fopts = fopts.with_aes_encryption(AesMode::Aes256, &opts.password);
        }
        zw.start_file(&item.archive_name, fopts)?;
        let mut src = open_seq_read(&item.full_path)?;
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 { break; }
            zw.write_all(&buf[..n])?;
            bytes_done += n as u64;
            progress.on_progress(bytes_done, total_bytes, files_done, files_total, &item.archive_name);
        }
        files_done += 1;
        progress.on_progress(bytes_done, total_bytes, files_done, files_total, &item.archive_name);
    }

    let mut finished = zw.finish()?;
    finished.flush()?;
    let final_size = fs::metadata(out_path).map(|m| m.len()).unwrap_or(0);
    progress.on_output_bytes(final_size);
    Ok(final_size)
}

#[derive(Clone)]
struct ParsedCdEntry {
    name: String,
    raw_name: Vec<u8>,
    is_dir: bool,
    method: u16,
    #[allow(dead_code)]
    flags: u16,
    dos_time: u16,
    dos_date: u16,
    crc32: u32,
    comp_size: u64,
    uncomp_size: u64,
    local_offset: u64,
    ext_attr: u32,
    encrypted: bool,
    comment: String,
}

#[inline]
fn read_u16_le(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
#[inline]
fn read_u32_le(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}
#[inline]
fn read_u64_le(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        b[off], b[off + 1], b[off + 2], b[off + 3],
        b[off + 4], b[off + 5], b[off + 6], b[off + 7],
    ])
}

fn method_name(m: u16) -> String {
    match m {
        METHOD_STORED => "Store".to_string(),
        METHOD_DEFLATE => "Deflate".to_string(),
        9 => "Deflate64".to_string(),
        METHOD_BZIP2 => "BZip2".to_string(),
        METHOD_LZMA => "LZMA".to_string(),
        METHOD_ZSTD => "Zstd".to_string(),
        METHOD_XZ => "XZ".to_string(),
        METHOD_AES => "AES-256".to_string(),
        other => format!("Method {other}"),
    }
}

/// Ultra-fast zero-copy Central Directory parser over mmap.
fn parse_zip_cd(data: &[u8], encoding_override: Option<&str>) -> Result<(Vec<ParsedCdEntry>, String)> {
    if data.len() < 22 {
        return Err(anyhow!("ZIP file too short"));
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
    let eocd = eocd_pos.ok_or_else(|| anyhow!("ZIP End of Central Directory not found"))?;
    let mut total_entries = read_u16_le(data, eocd + 10) as u64;
    let mut cd_size = read_u32_le(data, eocd + 12) as u64;
    let mut cd_offset = read_u32_le(data, eocd + 16) as u64;
    let comment_len = read_u16_le(data, eocd + 20) as usize;
    let comment = if eocd + 22 + comment_len <= data.len() {
        String::from_utf8_lossy(&data[eocd + 22..eocd + 22 + comment_len]).into_owned()
    } else {
        String::new()
    };

    if eocd >= 20 && &data[eocd - 20..eocd - 16] == b"PK\x06\x07" {
        let eocd64_off = read_u64_le(data, eocd - 12) as usize;
        if eocd64_off + 56 <= data.len() && &data[eocd64_off..eocd64_off + 4] == b"PK\x06\x06" {
            total_entries = read_u64_le(data, eocd64_off + 32);
            cd_size = read_u64_le(data, eocd64_off + 40);
            cd_offset = read_u64_le(data, eocd64_off + 48);
        }
    }

    let mut pos = cd_offset as usize;
    let end = (cd_offset as usize).saturating_add(cd_size as usize).min(data.len());
    let mut entries = Vec::with_capacity((total_entries as usize).min(200_000));

    while pos + 46 <= end && &data[pos..pos + 4] == b"PK\x01\x02" {
        let flags = read_u16_le(data, pos + 8);
        let method = read_u16_le(data, pos + 10);
        let dos_time = read_u16_le(data, pos + 12);
        let dos_date = read_u16_le(data, pos + 14);
        let crc32 = read_u32_le(data, pos + 16);
        let mut comp_size = read_u32_le(data, pos + 20) as u64;
        let mut uncomp_size = read_u32_le(data, pos + 24) as u64;
        let name_len = read_u16_le(data, pos + 28) as usize;
        let extra_len = read_u16_le(data, pos + 30) as usize;
        let cmt_len = read_u16_le(data, pos + 32) as usize;
        let ext_attr = read_u32_le(data, pos + 38);
        let mut local_offset = read_u32_le(data, pos + 42) as u64;

        let name_start = pos.checked_add(46).ok_or_else(|| anyhow!("ZIP CD overflow"))?;
        let name_end = name_start.checked_add(name_len).ok_or_else(|| anyhow!("ZIP CD name overflow"))?.min(data.len());
        let raw_name = data[name_start..name_end].to_vec();

        let extra_start = name_end;
        let extra_end = extra_start.checked_add(extra_len).ok_or_else(|| anyhow!("ZIP CD extra overflow"))?.min(data.len());
        let extra = &data[extra_start..extra_end];
        let mut ex = 0usize;
        while ex.checked_add(4).map(|e| e <= extra.len()).unwrap_or(false) {
            let tag = read_u16_le(extra, ex);
            let sz = read_u16_le(extra, ex + 2) as usize;
            let body_s = ex + 4;
            let body_e = body_s.saturating_add(sz).min(extra.len());
            if tag == 0x0001 {
                let mut fpos = body_s;
                if uncomp_size == 0xFFFF_FFFF && fpos + 8 <= body_e {
                    uncomp_size = read_u64_le(extra, fpos);
                    fpos += 8;
                }
                if comp_size == 0xFFFF_FFFF && fpos + 8 <= body_e {
                    comp_size = read_u64_le(extra, fpos);
                    fpos += 8;
                }
                if local_offset == 0xFFFF_FFFF && fpos + 8 <= body_e {
                    local_offset = read_u64_le(extra, fpos);
                }
            }
            ex = body_e;
        }

        let cmt_start = extra_end;
        let cmt_end = cmt_start.checked_add(cmt_len).ok_or_else(|| anyhow!("ZIP CD comment overflow"))?.min(data.len());
        let ecmt = String::from_utf8_lossy(&data[cmt_start..cmt_end]).into_owned();

        let utf8_flag = (flags & GP_UTF8) != 0;
        let name = decode_filename_bytes(&raw_name, utf8_flag, encoding_override);
        let is_dir = name.ends_with('/') || name.ends_with('\\');
        let encrypted = (flags & 1) != 0 || method == METHOD_AES;

        entries.push(ParsedCdEntry {
            name,
            raw_name,
            is_dir,
            method,
            flags,
            dos_time,
            dos_date,
            crc32,
            comp_size,
            uncomp_size,
            local_offset,
            ext_attr,
            encrypted,
            comment: ecmt,
        });

        pos = cmt_end;
    }

    Ok((entries, comment))
}

fn locate_payload<'a>(data: &'a [u8], local_offset: u64, comp_size: u64) -> Option<&'a [u8]> {
    let off = usize::try_from(local_offset).ok()?;
    let hdr_end = off.checked_add(30)?;
    if hdr_end > data.len() || &data[off..off + 4] != b"PK\x03\x04" {
        return None;
    }
    let nlen = read_u16_le(data, off + 26) as usize;
    let elen = read_u16_le(data, off + 28) as usize;
    let start = hdr_end.checked_add(nlen)?.checked_add(elen)?;
    let csz = usize::try_from(comp_size).ok()?;
    let end = start.checked_add(csz)?;
    if end > data.len() {
        return None;
    }
    Some(&data[start..end])
}

pub fn list_zip(path: &Path, encoding_override: Option<&str>) -> Result<ArchiveInfo> {
    let t0 = Instant::now();
    let f = File::open(path)?;
    let file_size = f.metadata()?.len();
    let b64 = base64::engine::general_purpose::STANDARD;

    let (parsed, comment) = if file_size > 0 {
        let mmap = unsafe { Mmap::map(&f)? };
        parse_zip_cd(&mmap, encoding_override)?
    } else {
        (Vec::new(), String::new())
    };

    let mut total_uncomp = 0u64;
    let mut total_packed = 0u64;
    let mut file_count = 0usize;
    let mut dir_count = 0usize;
    let mut any_enc = false;

    let entries: Vec<ArchiveEntry> = parsed
        .into_iter()
        .enumerate()
        .map(|(idx, e)| {
            if e.is_dir { dir_count += 1; } else { file_count += 1; }
            if e.encrypted { any_enc = true; }
            total_uncomp += e.uncomp_size;
            total_packed += e.comp_size;
            let ratio = if e.uncomp_size > 0 {
                ((e.comp_size as f64) / (e.uncomp_size as f64)) * 100.0
            } else {
                0.0
            };
            let norm = normalize_archive_name(&e.name);
            let short = norm.rsplit('/').next().unwrap_or(&norm).to_string();
            ArchiveEntry {
                index: idx,
                path: norm,
                raw_name_b64: if e.raw_name.is_ascii() { String::new() } else { b64.encode(&e.raw_name) },
                name: short,
                is_dir: e.is_dir,
                size: e.uncomp_size,
                packed_size: e.comp_size,
                ratio,
                method: method_name(e.method),
                modified: dos_to_iso(e.dos_time, e.dos_date),
                crc32: e.crc32,
                encrypted: e.encrypted,
                comment: e.comment,
                attributes: e.ext_attr,
            }
        })
        .collect();

    let ratio = if total_uncomp > 0 {
        (total_packed as f64 / total_uncomp as f64) * 100.0
    } else {
        0.0
    };

    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: ArchiveFormat::Zip.as_str().to_string(),
        format_display: "ZIP".to_string(),
        file_size,
        total_uncompressed: total_uncomp,
        total_packed,
        ratio,
        entry_count: entries.len(),
        file_count,
        dir_count,
        comment,
        is_encrypted: any_enc,
        is_split: false,
        volume_count: 1,
        supports_write: true,
        encoding_used: encoding_override.unwrap_or("auto").to_string(),
        entries,
        load_ms: t0.elapsed().as_secs_f64() * 1000.0,
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
    })
}

/// HyperUnpack v2: parallel zero-copy mmap extraction with thread-local reusable buffers,
/// NTFS file pre-allocation (`set_len`), and DOS timestamp preservation.
pub fn extract_zip(opts: &ExtractOptions, progress: Arc<dyn ProgressSink>) -> Result<(usize, u64)> {
    let arch_path = PathBuf::from(&opts.archive_path);
    let f = File::open(&arch_path)?;
    let file_size = f.metadata()?.len();
    if file_size == 0 {
        return Ok((0, 0));
    }

    let mmap = Arc::new(unsafe { Mmap::map(&f)? });
    let enc_ov = if opts.encoding.is_empty() || opts.encoding == "auto" {
        None
    } else {
        Some(opts.encoding.as_str())
    };
    let (mut entries, _) = parse_zip_cd(&mmap, enc_ov)?;
    let cd_meta: Vec<(bool, u32, u16, u16)> = entries
        .iter()
        .map(|e| ((e.flags & GP_UTF8) != 0, e.ext_attr, e.dos_time, e.dos_date))
        .collect();

    entries.retain(|e| !is_os_junk_entry(&e.name));

    if !opts.selected_entries.is_empty() {
        let sel: HashSet<String> = opts
            .selected_entries
            .iter()
            .map(|s| normalize_archive_name(s).to_ascii_lowercase())
            .collect();
        entries.retain(|e| {
            let n = normalize_archive_name(&e.name).to_ascii_lowercase();
            sel.contains(&n) || sel.iter().any(|prefix| n.starts_with(&format!("{prefix}/")))
        });
    }

    let base_dest = PathBuf::from(&opts.dest_dir);
    let names: Vec<String> = entries.iter().map(|e| e.name.clone()).collect();
    let arch_name = arch_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("archive");
    let plan = if opts.smart_extract {
        plan_smart_extract(&base_dest, arch_name, &names, opts.overwrite, false)
    } else {
        SmartExtractPlan {
            strip_prefix: detect_redundant_root_prefix(&base_dest, &names),
            target_dir: base_dest,
            is_single_file: false,
        }
    };
    fs::create_dir_all(&plan.target_dir)?;
    let base_canon = fs::canonicalize(&plan.target_dir).unwrap_or_else(|_| plan.target_dir.clone());

    let needs_fallback = entries.iter().any(|e| {
        e.encrypted || !matches!(e.method, METHOD_STORED | METHOD_DEFLATE | METHOD_ZSTD)
    });
    if needs_fallback {
        return extract_zip_fallback(&arch_path, &plan, &cd_meta, opts, progress);
    }

    // Sort by local_offset for sequential OS page-cache read-ahead
    entries.sort_unstable_by_key(|e| e.local_offset);

    let mut dirs = HashSet::<PathBuf>::new();
    let mut total_bytes = 0u64;
    let mut file_entries = Vec::new();
    for e in entries {
        if ((e.ext_attr >> 16) & 0o170000) == 0o120000 {
            return Err(anyhow!("Symlink entry rejected in ZIP archive: {}", e.name));
        }
        let rel = strip_entry_root_prefix(&e.name, &plan.strip_prefix).to_string();
        if rel.is_empty() {
            continue;
        }
        let mut out_p = ensure_safe_extract_path(&base_canon, &rel).map_err(|msg| anyhow!(msg))?;
        if e.is_dir {
            dirs.insert(out_p);
        } else {
            if plan.is_single_file && !opts.overwrite && out_p.exists() {
                out_p = unique_collision_safe_path(&out_p);
            }
            if let Some(parent) = out_p.parent() {
                dirs.insert(parent.to_path_buf());
            }
            total_bytes += e.uncomp_size;
            file_entries.push((e, rel, out_p));
        }
    }
    for d in dirs {
        fs::create_dir_all(&d)?;
    }
    for (_, rel, _) in &file_entries {
        let _ = ensure_safe_extract_path(&base_canon, rel).map_err(|msg| anyhow!(msg))?;
    }

    let files_total = file_entries.len();
    let bytes_done = Arc::new(AtomicU64::new(0));
    let files_done = Arc::new(AtomicUsize::new(0));
    let cancelled = Arc::new(AtomicBool::new(false));
    let overwrite = opts.overwrite;
    let preserve_ts = opts.preserve_timestamps;

    let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
    let pool = sched.build_pool()?;
    let err_slot = Arc::new(std::sync::Mutex::new(Option::<String>::None));

    pool.install(|| {
        file_entries.par_iter().for_each_init(
            || Vec::<u8>::with_capacity(256 * 1024),
            |scratch, (entry, _rel, out_path)| {
                if cancelled.load(Ordering::Relaxed) {
                    return;
                }
                if !progress.check_control() {
                    cancelled.store(true, Ordering::Relaxed);
                    return;
                }
                if !overwrite && out_path.exists() {
                    let bd = bytes_done.fetch_add(entry.uncomp_size, Ordering::Relaxed) + entry.uncomp_size;
                    let fd = files_done.fetch_add(1, Ordering::Relaxed) + 1;
                    progress.on_progress(bd, total_bytes, fd, files_total, &entry.name);
                    return;
                }
                let Some(payload) = locate_payload(&mmap, entry.local_offset, entry.comp_size) else {
                    if let Ok(mut slot) = err_slot.lock() {
                        if slot.is_none() {
                            *slot = Some(format!("Corrupt offset for {}", entry.name));
                        }
                    }
                    cancelled.store(true, Ordering::Relaxed);
                    return;
                };

                let res: Result<()> = (|| {
                    if entry.uncomp_size == 0 {
                        File::create(out_path)?;
                        return Ok(());
                    }

                    let out_f = File::create(out_path)?;

                    match entry.method {
                        METHOD_STORED => {
                            if payload.len() as u64 != entry.uncomp_size {
                                return Err(anyhow!("Stored size mismatch for {}", entry.name));
                            }
                            let got_crc = crc32_fast(payload);
                            if got_crc != entry.crc32 {
                                return Err(anyhow!("CRC32 mismatch for {} ({got_crc:08X} != {:08X})", entry.name, entry.crc32));
                            }
                            let mut f = out_f;
                            f.write_all(payload)?;
                            if preserve_ts {
                                if let Some(st) = dos_to_system_time(entry.dos_time, entry.dos_date) {
                                    let _ = f.set_modified(st);
                                }
                            }
                        }
                        METHOD_DEFLATE => {
                            let fast_deflate_cap = ((sched.ram_limit_mb as u64).saturating_mul(1024 * 1024) / 2).clamp(32 * 1024 * 1024, 128 * 1024 * 1024);
                            if entry.uncomp_size <= fast_deflate_cap {
                                let target_len = entry.uncomp_size as usize;
                                if scratch.len() < target_len {
                                    scratch.resize(target_len, 0);
                                }
                                let n = TL_DECOMPRESSOR.with(|d| {
                                    d.borrow_mut().deflate_decompress(payload, &mut scratch[..target_len])
                                })?;
                                if n != target_len {
                                    return Err(anyhow!("Size mismatch for {}", entry.name));
                                }
                                let got_crc = crc32_fast(&scratch[..n]);
                                if got_crc != entry.crc32 {
                                    return Err(anyhow!("CRC32 mismatch for {} ({got_crc:08X} != {:08X})", entry.name, entry.crc32));
                                }
                                let mut f = out_f;
                                f.write_all(&scratch[..n])?;
                                if preserve_ts {
                                    if let Some(st) = dos_to_system_time(entry.dos_time, entry.dos_date) {
                                        let _ = f.set_modified(st);
                                    }
                                }
                            } else {
                                let mut dec = flate2::read::DeflateDecoder::new(payload).take(entry.uncomp_size.saturating_add(1));
                                let mut bw = BufWriter::with_capacity(4 * 1024 * 1024, out_f);
                                let mut hasher = crc32fast::Hasher::new();
                                let mut written = 0u64;
                                {
                                    if scratch.len() < 1024 * 1024 {
                                        scratch.resize(1024 * 1024, 0);
                                    }
                                    loop {
                                        let n = dec.read(&mut scratch[..1024 * 1024])?;
                                        if n == 0 { break; }
                                        written = written.saturating_add(n as u64);
                                        if written > entry.uncomp_size {
                                            return Err(anyhow!("Decompressed output exceeds header size for {}", entry.name));
                                        }
                                        hasher.update(&scratch[..n]);
                                        bw.write_all(&scratch[..n])?;
                                    }
                                }
                                bw.flush()?;
                                if written != entry.uncomp_size {
                                    return Err(anyhow!("Size mismatch for {}", entry.name));
                                }
                                let got_crc = hasher.finalize();
                                if got_crc != entry.crc32 {
                                    return Err(anyhow!("CRC32 mismatch for {} ({got_crc:08X} != {:08X})", entry.name, entry.crc32));
                                }
                                if preserve_ts {
                                    if let Some(st) = dos_to_system_time(entry.dos_time, entry.dos_date) {
                                        let _ = bw.into_inner().map(|f| { let _ = f.set_modified(st); });
                                    }
                                }
                            }
                        }
                        METHOD_ZSTD => {
                            if entry.uncomp_size <= 64 * 1024 * 1024 {
                                let dec = zstd::bulk::decompress(payload, entry.uncomp_size as usize)?;
                                if dec.len() as u64 != entry.uncomp_size {
                                    return Err(anyhow!("Size mismatch for {}", entry.name));
                                }
                                let got_crc = crc32_fast(&dec);
                                if got_crc != entry.crc32 {
                                    return Err(anyhow!("CRC32 mismatch for {} ({got_crc:08X} != {:08X})", entry.name, entry.crc32));
                                }
                                let mut f = out_f;
                                f.write_all(&dec)?;
                                if preserve_ts {
                                    if let Some(st) = dos_to_system_time(entry.dos_time, entry.dos_date) {
                                        let _ = f.set_modified(st);
                                    }
                                }
                            } else {
                                let mut dec = zstd::stream::read::Decoder::new(payload)?.take(entry.uncomp_size.saturating_add(1));
                                let mut bw = BufWriter::with_capacity(4 * 1024 * 1024, out_f);
                                let mut hasher = crc32fast::Hasher::new();
                                let mut written = 0u64;
                                {
                                    if scratch.len() < 1024 * 1024 {
                                        scratch.resize(1024 * 1024, 0);
                                    }
                                    loop {
                                        let n = dec.read(&mut scratch[..1024 * 1024])?;
                                        if n == 0 { break; }
                                        written = written.saturating_add(n as u64);
                                        if written > entry.uncomp_size {
                                            return Err(anyhow!("Decompressed output exceeds header size for {}", entry.name));
                                        }
                                        hasher.update(&scratch[..n]);
                                        bw.write_all(&scratch[..n])?;
                                    }
                                }
                                bw.flush()?;
                                if written != entry.uncomp_size {
                                    return Err(anyhow!("Size mismatch for {}", entry.name));
                                }
                                let got_crc = hasher.finalize();
                                if got_crc != entry.crc32 {
                                    return Err(anyhow!("CRC32 mismatch for {} ({got_crc:08X} != {:08X})", entry.name, entry.crc32));
                                }
                                if preserve_ts {
                                    if let Some(st) = dos_to_system_time(entry.dos_time, entry.dos_date) {
                                        let _ = bw.into_inner().map(|f| { let _ = f.set_modified(st); });
                                    }
                                }
                            }
                        }
                        other => return Err(anyhow!("Unsupported method {other}")),
                    }
                    Ok(())
                })();

                if let Err(e) = res {
                    if let Ok(mut slot) = err_slot.lock() {
                        if slot.is_none() {
                            *slot = Some(format!("{}: {e}", entry.name));
                        }
                    }
                    cancelled.store(true, Ordering::Relaxed);
                }

                let bd = bytes_done.fetch_add(entry.uncomp_size, Ordering::Relaxed) + entry.uncomp_size;
                let fd = files_done.fetch_add(1, Ordering::Relaxed) + 1;
                progress.on_progress(bd, total_bytes, fd, files_total, &entry.name);
            },
        );
    });

    if let Some(msg) = err_slot.lock().ok().and_then(|s| s.clone()) {
        return Err(anyhow!(msg));
    }
    if cancelled.load(Ordering::Relaxed) {
        return Err(anyhow!("Cancelled"));
    }
    progress.on_progress(total_bytes, total_bytes, files_total, files_total, "Done");
    Ok((files_total, total_bytes))
}

fn extract_zip_fallback(
    arch_path: &Path,
    plan: &SmartExtractPlan,
    cd_meta: &[(bool, u32, u16, u16)],
    opts: &ExtractOptions,
    progress: Arc<dyn ProgressSink>,
) -> Result<(usize, u64)> {
    let f = File::open(arch_path)?;
    let mut za = ZipArchive::new(BufReader::with_capacity(2 * 1024 * 1024, f))?;
    let total = za.len();
    let sel: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| normalize_archive_name(s).to_ascii_lowercase())
        .collect();
    let base_canon = fs::canonicalize(&plan.target_dir).unwrap_or_else(|_| plan.target_dir.clone());

    let mut extracted_files = 0usize;
    let mut extracted_bytes = 0u64;
    let mut total_bytes = 0u64;
    for i in 0..total {
        if let Ok(e) = za.by_index_raw(i) {
            total_bytes += e.size();
        }
    }

    let enc_override = if opts.encoding.is_empty() || opts.encoding == "auto" {
        None
    } else {
        Some(opts.encoding.as_str())
    };
    for i in 0..total {
        if !progress.check_control() {
            return Err(anyhow!("Cancelled"));
        }
        let (gp_utf8, ext_attr, dos_time, dos_date) = cd_meta.get(i).copied().unwrap_or((false, 0, 0, 0));
        if ((ext_attr >> 16) & 0o170000) == 0o120000 {
            return Err(anyhow!("Symlink entry rejected in ZIP archive at index {i}"));
        }
        let mut entry = if opts.password.is_empty() {
            za.by_index(i)?
        } else {
            za.by_index_decrypt(i, opts.password.as_bytes())?
        };
        let decoded_name = decode_filename_bytes(entry.name_raw(), gp_utf8, enc_override);
        if is_os_junk_entry(&decoded_name) {
            continue;
        }
        let norm = normalize_archive_name(&decoded_name);
        if !sel.is_empty() {
            let nl = norm.to_ascii_lowercase();
            if !sel.contains(&nl) && !sel.iter().any(|p| nl.starts_with(&format!("{p}/"))) {
                continue;
            }
        }
        let rel = strip_entry_root_prefix(&decoded_name, &plan.strip_prefix);
        if rel.is_empty() {
            continue;
        }
        let mut out_p = ensure_safe_extract_path(&base_canon, rel).map_err(|msg| anyhow!(msg))?;
        if entry.is_dir() {
            fs::create_dir_all(&out_p)?;
            continue;
        }
        if !opts.overwrite && out_p.exists() {
            if plan.is_single_file {
                out_p = unique_collision_safe_path(&out_p);
            } else {
                continue;
            }
        }
        if let Some(parent) = out_p.parent() {
            fs::create_dir_all(parent)?;
        }
        out_p = ensure_safe_extract_path(&base_canon, rel).map_err(|msg| anyhow!(msg))?;
        if plan.is_single_file && !opts.overwrite && out_p.exists() {
            out_p = unique_collision_safe_path(&out_p);
        }
        let mut out_f = BufWriter::with_capacity(2 * 1024 * 1024, File::create(&out_p)?);
        let n = std::io::copy(&mut entry, &mut out_f)?;
        out_f.flush()?;
        if opts.preserve_timestamps {
            if let Some(st) = dos_to_system_time(dos_time, dos_date) {
                if let Ok(inner_f) = out_f.into_inner() {
                    let _ = inner_f.set_modified(st);
                }
            }
        }
        extracted_files += 1;
        extracted_bytes += n;
        progress.on_progress(extracted_bytes, total_bytes, extracted_files, total, &norm);
    }
    Ok((extracted_files, extracted_bytes))
}

pub fn extract_zip_entry_bytes(
    path: &Path,
    entry_path: &str,
    password: &str,
    encoding_override: Option<&str>,
    max_bytes: usize,
) -> Result<(Vec<u8>, u64, bool)> {
    let target = normalize_archive_name(entry_path).to_ascii_lowercase();
    let f = File::open(path)?;
    if password.is_empty() {
        let mmap = unsafe { Mmap::map(&f)? };
        if let Ok((entries, _)) = parse_zip_cd(&mmap, encoding_override) {
            if let Some(e) = entries.into_iter().find(|e| normalize_archive_name(&e.name).to_ascii_lowercase() == target) {
                if !e.encrypted && matches!(e.method, METHOD_STORED | METHOD_DEFLATE | METHOD_ZSTD) {
                    if let Some(payload) = locate_payload(&mmap, e.local_offset, e.comp_size) {
                        let truncated = e.uncomp_size > max_bytes as u64;
                        let out = match e.method {
                            METHOD_STORED => payload[..payload.len().min(max_bytes)].to_vec(),
                            METHOD_DEFLATE => {
                                let mut dec = flate2::read::DeflateDecoder::new(payload).take(max_bytes as u64);
                                let mut buf = Vec::new();
                                dec.read_to_end(&mut buf)?;
                                buf
                            }
                            METHOD_ZSTD => {
                                let mut dec = zstd::stream::read::Decoder::new(payload)?.take(max_bytes as u64);
                                let mut buf = Vec::new();
                                dec.read_to_end(&mut buf)?;
                                buf
                            }
                            _ => Vec::new(),
                        };
                        return Ok((out, e.uncomp_size, truncated));
                    }
                }
            }
        }
    }

    let mut za = ZipArchive::new(BufReader::new(f))?;
    for i in 0..za.len() {
        let matches_name = {
            let e = za.by_index_raw(i)?;
            let dec_name = decode_filename_bytes(e.name_raw(), false, encoding_override);
            normalize_archive_name(&dec_name).to_ascii_lowercase() == target
                || normalize_archive_name(e.name()).to_ascii_lowercase() == target
        };
        if matches_name {
            let entry = if password.is_empty() {
                za.by_index(i)?
            } else {
                za.by_index_decrypt(i, password.as_bytes())?
            };
            let orig_sz = entry.size();
            let mut limited = entry.take(max_bytes as u64);
            let mut buf = Vec::new();
            limited.read_to_end(&mut buf)?;
            return Ok((buf, orig_sz, orig_sz > max_bytes as u64));
        }
    }
    Err(anyhow!("Entry not found: {entry_path}"))
}

/// Test ZIP archive integrity (decompresses & verifies CRC32 in parallel with reusable buffers).
pub fn test_zip(path: &Path, password: &str, profile: ResourceProfile, progress: Arc<dyn ProgressSink>) -> Result<(usize, Vec<String>)> {
    let f = File::open(path)?;
    let mmap = unsafe { Mmap::map(&f)? };
    let (entries, _) = parse_zip_cd(&mmap, None)?;

    let can_fast = password.is_empty()
        && entries.iter().all(|e| !e.encrypted && matches!(e.method, METHOD_STORED | METHOD_DEFLATE | METHOD_ZSTD));

    if !can_fast {
        let f2 = File::open(path)?;
        let mut za = ZipArchive::new(BufReader::new(f2))?;
        let mut errors = Vec::new();
        let total = za.len();
        for i in 0..total {
            let res = if password.is_empty() { za.by_index(i) } else { za.by_index_decrypt(i, password.as_bytes()) };
            match res {
                Ok(mut e) => {
                    if let Err(err) = std::io::copy(&mut e, &mut std::io::sink()) {
                        errors.push(format!("{}: {err}", e.name()));
                    }
                }
                Err(err) => errors.push(format!("Entry #{i}: {err}")),
            }
            progress.on_progress(i as u64 + 1, total as u64, i + 1, total, "Testing");
        }
        return Ok((total, errors));
    }

    let files: Vec<ParsedCdEntry> = entries.into_iter().filter(|e| !e.is_dir).collect();
    let total = files.len();
    let done = Arc::new(AtomicUsize::new(0));
    let errors = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sched = SchedulerConfig::from_profile(profile, 0, 256);
    let pool = sched.build_pool()?;

    pool.install(|| {
        files.par_iter().for_each_init(
            || Vec::<u8>::with_capacity(256 * 1024),
            |scratch, e| {
                let Some(payload) = locate_payload(&mmap, e.local_offset, e.comp_size) else {
                    if let Ok(mut errs) = errors.lock() { errs.push(format!("{}: bad header", e.name)); }
                    return;
                };
                let crc_res: Result<u32> = match e.method {
                    METHOD_STORED => Ok(crc32_fast(payload)),
                    METHOD_DEFLATE => (|| -> Result<u32> {
                        if e.uncomp_size <= 128 * 1024 * 1024 {
                            let target_len = e.uncomp_size as usize;
                            if scratch.len() < target_len { scratch.resize(target_len, 0); }
                            TL_DECOMPRESSOR.with(|d| {
                                d.borrow_mut().deflate_decompress(payload, &mut scratch[..target_len])
                            })?;
                            Ok(crc32_fast(&scratch[..target_len]))
                        } else {
                            let mut dec = flate2::read::DeflateDecoder::new(payload);
                            let mut h = crc32fast::Hasher::new();
                            let mut tmp = vec![0u8; 512 * 1024];
                            loop {
                                let n = dec.read(&mut tmp)?;
                                if n == 0 { break; }
                                h.update(&tmp[..n]);
                            }
                            Ok(h.finalize())
                        }
                    })(),
                    METHOD_ZSTD => (|| -> Result<u32> {
                        let mut dec = zstd::stream::read::Decoder::new(payload)?;
                        let mut h = crc32fast::Hasher::new();
                        let mut tmp = vec![0u8; 512 * 1024];
                        loop {
                            let n = dec.read(&mut tmp)?;
                            if n == 0 { break; }
                            h.update(&tmp[..n]);
                        }
                        Ok(h.finalize())
                    })(),
                    _ => Ok(e.crc32),
                };
                match crc_res {
                    Ok(c) if c == e.crc32 => {}
                    Ok(c) => {
                        if let Ok(mut errs) = errors.lock() {
                            errs.push(format!("{}: CRC mismatch ({c:08X} != {:08X})", e.name, e.crc32));
                        }
                    }
                    Err(err) => {
                        if let Ok(mut errs) = errors.lock() {
                            errs.push(format!("{}: {err}", e.name));
                        }
                    }
                }
                let d = done.fetch_add(1, Ordering::Relaxed) + 1;
                progress.on_progress(d as u64, total as u64, d, total, &e.name);
            },
        );
    });

    let err_list = errors.lock().map(|v| v.clone()).unwrap_or_default();
    Ok((total, err_list))
}

/// Remove entries from a ZIP archive using raw copy (zero re-compression!).
pub fn delete_zip_entries(path: &Path, entries_to_delete: &[String]) -> Result<usize> {
    let del: HashSet<String> = entries_to_delete
        .iter()
        .map(|s| normalize_archive_name(s).to_ascii_lowercase())
        .collect();
    let tmp = path.with_extension("zip.storm_tmp");
    let removed;
    {
        let f_in = File::open(path)?;
        let mut za = ZipArchive::new(BufReader::new(f_in))?;
        let f_out = File::create(&tmp)?;
        let mut zw = ZipWriter::new(BufWriter::with_capacity(8 * 1024 * 1024, f_out));
        let mut rm = 0usize;
        for i in 0..za.len() {
            let entry = za.by_index_raw(i)?;
            let norm = normalize_archive_name(entry.name()).to_ascii_lowercase();
            if del.contains(&norm) || del.iter().any(|p| norm.starts_with(&format!("{p}/"))) {
                rm += 1;
                continue;
            }
            zw.raw_copy_file(entry)?;
        }
        zw.finish()?;
        removed = rm;
    }
    fs::rename(&tmp, path)?;
    Ok(removed)
}

/// Rename an entry inside a ZIP archive using raw copy (zero re-compression!).
pub fn rename_zip_entry(path: &Path, old_name: &str, new_name: &str) -> Result<()> {
    let target = normalize_archive_name(old_name).to_ascii_lowercase();
    let replacement = normalize_archive_name(new_name);
    if replacement.is_empty() {
        return Err(anyhow!("Invalid new entry name"));
    }
    let tmp = path.with_extension("zip.storm_tmp");
    {
        let f_in = File::open(path)?;
        let mut za = ZipArchive::new(BufReader::new(f_in))?;
        let f_out = File::create(&tmp)?;
        let mut zw = ZipWriter::new(BufWriter::with_capacity(8 * 1024 * 1024, f_out));
        for i in 0..za.len() {
            let entry = za.by_index_raw(i)?;
            let norm = normalize_archive_name(entry.name()).to_ascii_lowercase();
            if norm == target {
                zw.raw_copy_file_rename(entry, &replacement)?;
            } else {
                zw.raw_copy_file(entry)?;
            }
        }
        zw.finish()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Update archive comment cleanly via raw copy.
pub fn set_zip_comment(path: &Path, comment: &str) -> Result<()> {
    let tmp = path.with_extension("zip.storm_tmp");
    {
        let f_in = File::open(path)?;
        let mut za = ZipArchive::new(BufReader::new(f_in))?;
        let f_out = File::create(&tmp)?;
        let mut zw = ZipWriter::new(BufWriter::with_capacity(8 * 1024 * 1024, f_out));
        zw.set_comment(comment);
        for i in 0..za.len() {
            let entry = za.by_index_raw(i)?;
            zw.raw_copy_file(entry)?;
        }
        zw.finish()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Add files or folders to an existing ZIP archive (raw copies existing entries, compresses new ones).
pub fn add_files_to_zip(path: &Path, new_sources: &[String], level: u32) -> Result<usize> {
    let (new_items, _) = collect_sources(new_sources, "", &[])?;
    let tmp = path.with_extension("zip.storm_tmp");
    let added = new_items.len();
    {
        let f_in = File::open(path)?;
        let mut za = ZipArchive::new(BufReader::new(f_in))?;
        let f_out = File::create(&tmp)?;
        let mut zw = ZipWriter::new(BufWriter::with_capacity(8 * 1024 * 1024, f_out));
        for i in 0..za.len() {
            let entry = za.by_index_raw(i)?;
            zw.raw_copy_file(entry)?;
        }
        let fopts = SimpleFileOptions::default()
            .compression_method(if level == 0 { CompressionMethod::Stored } else { CompressionMethod::Deflated })
            .compression_level(if level == 0 { None } else { Some(level.min(9) as i64) });
        for item in &new_items {
            if item.is_dir {
                zw.add_directory(&item.archive_name, fopts)?;
            } else {
                zw.start_file(&item.archive_name, fopts)?;
                let mut src = open_seq_read(&item.full_path)?;
                std::io::copy(&mut src, &mut zw)?;
            }
        }
        zw.finish()?;
    }
    fs::rename(&tmp, path)?;
    Ok(added)
}

/// Repair a damaged or truncated ZIP archive by scanning raw bytes for `PK\x03\x04` Local File Headers.
pub fn repair_zip(damaged_path: &Path, output_path: &Path) -> Result<(usize, usize)> {
    let f = File::open(damaged_path)?;
    let mmap = unsafe { Mmap::map(&f)? };
    let data = &mmap[..];

    let out_f = File::create(output_path)?;
    let mut writer = RawZipWriter::new(BufWriter::with_capacity(8 * 1024 * 1024, out_f), "Repaired by STORM ARCHIVATOR");

    let mut recovered = 0usize;
    let mut skipped = 0usize;
    let mut pos = 0usize;

    while pos + 30 <= data.len() {
        let Some(rel) = find_sig(&data[pos..], b"PK\x03\x04") else { break };
        let hdr = pos + rel;
        if hdr + 30 > data.len() { break; }

        let flags = read_u16_le(data, hdr + 6);
        let method = read_u16_le(data, hdr + 8);
        let dos_time = read_u16_le(data, hdr + 10);
        let dos_date = read_u16_le(data, hdr + 12);
        let crc = read_u32_le(data, hdr + 14);
        let comp_sz = read_u32_le(data, hdr + 18) as usize;
        let uncomp_sz = read_u32_le(data, hdr + 22) as usize;
        let nlen = read_u16_le(data, hdr + 26) as usize;
        let elen = read_u16_le(data, hdr + 28) as usize;

        let name_s = hdr + 30;
        let name_e = name_s.saturating_add(nlen);
        let payload_s = name_e.saturating_add(elen);
        if payload_s > data.len() || nlen == 0 || nlen > 1024 {
            pos = hdr + 4;
            continue;
        }
        let name = decode_filename_bytes(&data[name_s..name_e], (flags & GP_UTF8) != 0, None);
        if sanitize_check(&name) {
            if comp_sz > 0 && payload_s + comp_sz <= data.len() && (method == METHOD_STORED || method == METHOD_DEFLATE) {
                let payload = &data[payload_s..payload_s + comp_sz];
                let ok = if method == METHOD_STORED {
                    crc == 0 || crc32_fast(payload) == crc
                } else {
                    let mut dec = flate2::read::DeflateDecoder::new(payload);
                    std::io::copy(&mut dec, &mut std::io::sink()).is_ok()
                };
                if ok {
                    writer.write_entry_complete(
                        &normalize_archive_name(&name),
                        method, dos_time, dos_date, crc, uncomp_sz as u64, payload, 0x20,
                    )?;
                    recovered += 1;
                    pos = payload_s + comp_sz;
                    continue;
                }
            } else if name.ends_with('/') {
                writer.write_entry_complete(
                    &format!("{}/", normalize_archive_name(&name)),
                    METHOD_STORED, dos_time, dos_date, 0, 0, &[], 0x10,
                )?;
                recovered += 1;
                pos = payload_s;
                continue;
            }
        }
        skipped += 1;
        pos = hdr + 4;
    }

    writer.finish()?;
    Ok((recovered, skipped))
}

fn find_sig(haystack: &[u8], sig: &[u8; 4]) -> Option<usize> {
    haystack.windows(4).position(|w| w == sig)
}

fn sanitize_check(name: &str) -> bool {
    !name.is_empty() && !name.contains('\0')
}

/// Shift all ZIP Central Directory `local_offset` and EOCD `cd_offset` fields by `shift` bytes
/// so a prepended native SFX executable stub + appended ZIP remain 100% readable by 7-Zip/WinRAR/STORM!
pub fn patch_zip_offsets_for_sfx(zip_bytes: &mut [u8], shift: u64) -> Result<()> {
    if zip_bytes.len() < 22 {
        return Err(anyhow!("ZIP payload too small for SFX"));
    }
    let search_start = zip_bytes.len().saturating_sub(65557);
    let mut eocd_pos = None;
    for i in (search_start..=zip_bytes.len() - 22).rev() {
        if &zip_bytes[i..i + 4] == b"PK\x05\x06" {
            let clen = read_u16_le(zip_bytes, i + 20) as usize;
            if i + 22 + clen <= zip_bytes.len() {
                eocd_pos = Some(i);
                break;
            }
        }
    }
    let eocd = eocd_pos.ok_or_else(|| anyhow!("ZIP EOCD not found"))?;
    let mut cd_size = read_u32_le(zip_bytes, eocd + 12) as u64;
    let mut cd_offset = read_u32_le(zip_bytes, eocd + 16) as u64;

    if eocd >= 20 && &zip_bytes[eocd - 20..eocd - 16] == b"PK\x06\x07" {
        let eocd64_off = read_u64_le(zip_bytes, eocd - 12);
        let e64 = eocd64_off as usize;
        if e64 + 56 <= zip_bytes.len() && &zip_bytes[e64..e64 + 4] == b"PK\x06\x06" {
            cd_size = read_u64_le(zip_bytes, e64 + 40);
            cd_offset = read_u64_le(zip_bytes, e64 + 48);
            let new_cd64 = cd_offset + shift;
            zip_bytes[e64 + 48..e64 + 56].copy_from_slice(&new_cd64.to_le_bytes());
        }
        let new_e64_off = eocd64_off + shift;
        zip_bytes[eocd - 12..eocd - 4].copy_from_slice(&new_e64_off.to_le_bytes());
    }

    let mut pos = cd_offset as usize;
    let end = (cd_offset as usize).saturating_add(cd_size as usize).min(zip_bytes.len());
    while pos + 46 <= end && &zip_bytes[pos..pos + 4] == b"PK\x01\x02" {
        let uncomp32 = read_u32_le(zip_bytes, pos + 24);
        let comp32 = read_u32_le(zip_bytes, pos + 20);
        let nlen = read_u16_le(zip_bytes, pos + 28) as usize;
        let elen = read_u16_le(zip_bytes, pos + 30) as usize;
        let clen = read_u16_le(zip_bytes, pos + 32) as usize;
        let off32 = read_u32_le(zip_bytes, pos + 42);
        if off32 != 0xFFFF_FFFF {
            let new_off = (off32 as u64).checked_add(shift).ok_or_else(|| anyhow!("SFX offset overflow"))?;
            if new_off < 0xFFFF_FFFF {
                zip_bytes[pos + 42..pos + 46].copy_from_slice(&(new_off as u32).to_le_bytes());
            } else {
                return Err(anyhow!("SFX ZIP exceeds 4 GB 32-bit offset limit"));
            }
        } else {
            let ex_s = pos + 46 + nlen;
            let ex_e = (ex_s + elen).min(zip_bytes.len());
            let mut ex = ex_s;
            while ex + 4 <= ex_e {
                let tag = read_u16_le(zip_bytes, ex);
                let sz = read_u16_le(zip_bytes, ex + 2) as usize;
                if tag == 0x0001 {
                    let mut fp = ex + 4;
                    if uncomp32 == 0xFFFF_FFFF { fp += 8; }
                    if comp32 == 0xFFFF_FFFF { fp += 8; }
                    if fp + 8 <= ex_e {
                        let o64 = read_u64_le(zip_bytes, fp) + shift;
                        zip_bytes[fp..fp + 8].copy_from_slice(&o64.to_le_bytes());
                    }
                    break;
                }
                ex += 4 + sz;
            }
        }
        pos = pos + 46 + nlen + elen + clen;
    }

    if cd_offset != 0xFFFF_FFFF && cd_offset + shift < 0xFFFF_FFFF {
        let new_cd = (cd_offset + shift) as u32;
        zip_bytes[eocd + 16..eocd + 20].copy_from_slice(&new_cd.to_le_bytes());
    }
    Ok(())
}

/// Split an archive file into `.001`, `.002`, ... volumes.
pub fn split_file_into_volumes(path: &Path, volume_bytes: u64) -> Result<usize> {
    let mut src = open_seq_read(path)?;
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    let mut part = 1usize;
    let base = path.to_string_lossy().to_string();
    loop {
        let out_name = format!("{base}.{part:03}");
        let mut out = BufWriter::with_capacity(4 * 1024 * 1024, File::create(&out_name)?);
        let mut written = 0u64;
        while written < volume_bytes {
            let need = (volume_bytes - written).min(buf.len() as u64) as usize;
            let n = src.read(&mut buf[..need])?;
            if n == 0 { break; }
            out.write_all(&buf[..n])?;
            written += n as u64;
        }
        out.flush()?;
        if written == 0 {
            let _ = fs::remove_file(&out_name);
            part -= 1;
            break;
        }
        if written < volume_bytes {
            break;
        }
        part += 1;
    }
    Ok(part)
}

/// Join `.001`..`.999`, `.z01`..`.z99`/`.zip`, `.r00`..`.r99`/`.rar`, or `.part<N>.rar`
/// split volumes into a single target file (case-insensitive, normalized from volume 1).
pub fn join_split_volumes(first_part: &Path, output_path: &Path) -> Result<u64> {
    let parts = crate::formats::split::resolve_split_volume_paths(first_part);
    if parts.is_empty() {
        return Err(anyhow!("Split volume not found: {}", first_part.display()));
    }
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let mut out = BufWriter::with_capacity(8 * 1024 * 1024, File::create(output_path)?);
    let mut total = 0u64;
    for p in parts {
        let mut src = open_seq_read(&p)?;
        total += std::io::copy(&mut src, &mut out)?;
    }
    out.flush()?;
    Ok(total)
}

pub use crate::engine::scheduler::ResourceProfile;

/// Fast single-mmap parallel filename & full-text content search inside an unencrypted ZIP.
#[allow(clippy::too_many_arguments)]
pub fn search_zip_content(
    path: &Path,
    query: &str,
    case_sensitive: bool,
    search_content: bool,
    ext_filter: &str,
    min_size: u64,
    max_size: u64,
    max_hits: usize,
) -> Result<crate::models::ArchiveSearchReport> {
    use std::sync::atomic::AtomicBool;
    let t0 = Instant::now();
    let f = File::open(path)?;
    let mmap = unsafe { Mmap::map(&f)? };
    let (entries, _) = parse_zip_cd(&mmap, None)?;
    if entries.iter().any(|e| e.encrypted) {
        return Err(anyhow!("Encrypted ZIP requires password fallback"));
    }
    let needle = if case_sensitive { query.to_string() } else { query.to_lowercase() };
    let ext_want = ext_filter.trim().trim_start_matches('.').to_ascii_lowercase();
    let limit = max_hits.clamp(1, 500);
    let hits_mutex = std::sync::Mutex::new(Vec::<crate::models::ArchiveSearchHit>::new());
    let truncated = AtomicBool::new(false);
    let scanned = AtomicUsize::new(0);
    const MAX_TEXT_SCAN: u64 = 8 * 1024 * 1024;

    entries.par_iter().for_each_init(
        || Vec::<u8>::with_capacity(64 * 1024),
        |scratch, e| {
            if e.is_dir || truncated.load(Ordering::Relaxed) {
                return;
            }
            if e.uncomp_size < min_size || (max_size > 0 && e.uncomp_size > max_size) {
                return;
            }
            let norm = normalize_archive_name(&e.name);
            if !ext_want.is_empty() {
                let fe = Path::new(&norm).extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
                if fe != ext_want {
                    return;
                }
            }
            scanned.fetch_add(1, Ordering::Relaxed);
            let name_cmp = if case_sensitive { norm.clone() } else { norm.to_lowercase() };
            let mut matched_name = false;
            if !needle.is_empty() && name_cmp.contains(&needle) {
                matched_name = true;
                if let Ok(mut g) = hits_mutex.lock() {
                    if g.len() < limit {
                        g.push(crate::models::ArchiveSearchHit {
                            path: norm.clone(),
                            match_kind: "name".to_string(),
                            size: e.uncomp_size,
                            line: 0,
                            snippet: String::new(),
                        });
                    } else {
                        truncated.store(true, Ordering::Relaxed);
                        return;
                    }
                }
            }
            if !search_content || needle.is_empty() || matched_name || e.uncomp_size == 0 || e.uncomp_size > MAX_TEXT_SCAN {
                return;
            }
            let Some(payload) = locate_payload(&mmap, e.local_offset, e.comp_size) else { return };
            let slice: &[u8] = match e.method {
                METHOD_STORED => payload,
                METHOD_DEFLATE => {
                    let tlen = e.uncomp_size as usize;
                    if scratch.len() < tlen { scratch.resize(tlen, 0); }
                    let ok = TL_DECOMPRESSOR.with(|d| d.borrow_mut().deflate_decompress(payload, &mut scratch[..tlen])).is_ok();
                    if !ok { return; }
                    &scratch[..tlen]
                }
                METHOD_ZSTD => {
                    if let Ok(dec) = zstd::bulk::decompress(payload, e.uncomp_size as usize) {
                        scratch.clear();
                        scratch.extend_from_slice(&dec);
                        &scratch[..]
                    } else {
                        return;
                    }
                }
                _ => return,
            };
            let probe = &slice[..slice.len().min(1024)];
            if probe.contains(&0) {
                return;
            }
            let text = String::from_utf8_lossy(slice);
            for (li, line) in text.lines().enumerate() {
                let hay = if case_sensitive { std::borrow::Cow::Borrowed(line) } else { std::borrow::Cow::Owned(line.to_lowercase()) };
                if hay.contains(&needle) {
                    let snippet: String = line.trim().chars().take(160).collect();
                    if let Ok(mut g) = hits_mutex.lock() {
                        if g.len() < limit {
                            g.push(crate::models::ArchiveSearchHit {
                                path: norm.clone(),
                                match_kind: "content".to_string(),
                                size: e.uncomp_size,
                                line: li + 1,
                                snippet,
                            });
                        } else {
                            truncated.store(true, Ordering::Relaxed);
                        }
                    }
                    break;
                }
            }
        },
    );

    let mut hits = hits_mutex.into_inner().unwrap_or_default();
    hits.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(crate::models::ArchiveSearchReport {
        query: query.to_string(),
        scanned_files: scanned.load(Ordering::Relaxed),
        hits,
        truncated: truncated.load(Ordering::Relaxed),
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
    })
}
