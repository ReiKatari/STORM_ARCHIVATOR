use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::num::NonZeroU64;
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Result};
use crc32fast::Hasher;
use lzma_rust2::{
    filter::bcj::BcjWriter, EncodeMode, Lzma2Options, Lzma2Writer, Lzma2WriterMt, LzmaOptions,
    MfType,
};
use rayon::prelude::*;

use crate::engine::entropy::should_auto_store_for_level;
use crate::engine::scheduler::SchedulerConfig;
use crate::engine::zip_fast::{collect_sources, open_seq_read, DiskItem, ProgressSink};
use crate::models::PackOptions;

const SEVEN_Z_SIGNATURE: &[u8; 6] = b"7z\xBC\xAF\x27\x1C";
const SIGNATURE_HEADER_SIZE: u64 = 32;
const LARGE_MT_FILE_THRESHOLD: u64 = 8 * 1024 * 1024;
const COPY_BUF_SIZE: usize = 256 * 1024;

const K_END: u8 = 0x00;
const K_HEADER: u8 = 0x01;
const K_MAIN_STREAMS_INFO: u8 = 0x04;
const K_FILES_INFO: u8 = 0x05;
const K_PACK_INFO: u8 = 0x06;
const K_UNPACK_INFO: u8 = 0x07;
const K_SUB_STREAMS_INFO: u8 = 0x08;
const K_SIZE: u8 = 0x09;
const K_CRC: u8 = 0x0A;
const K_FOLDER: u8 = 0x0B;
const K_CODERS_UNPACK_SIZE: u8 = 0x0C;
const K_NUM_UNPACK_STREAM: u8 = 0x0D;
const K_EMPTY_STREAM: u8 = 0x0E;
const K_EMPTY_FILE: u8 = 0x0F;
const K_NAME: u8 = 0x11;
const K_M_TIME: u8 = 0x14;
const K_WIN_ATTRIBUTES: u8 = 0x15;
const K_ENCODED_HEADER: u8 = 0x17;

#[inline]
fn write_7z_u64(out: &mut Vec<u8>, mut value: u64) {
    let mut first = 0u8;
    let mut mask = 0x80u8;
    let mut i = 0u32;
    while i < 8 {
        if value < (1u64 << (7 * (i + 1))) {
            first |= (value >> (8 * i)) as u8;
            break;
        }
        first |= mask;
        mask >>= 1;
        i += 1;
    }
    out.push(first);
    while i > 0 {
        out.push((value & 0xFF) as u8);
        value >>= 8;
        i -= 1;
    }
}

/// Exact 7-Zip LZMA2 dictionary size property byte encoding (for codec 0x21).
#[inline]
fn lzma2_dict_prop(dict_size: u32) -> u8 {
    if dict_size <= 4096 {
        return 0;
    }
    if dict_size >= (1u32 << 31) {
        return 40;
    }
    let p = 31 - dict_size.leading_zeros();
    if dict_size == (1u32 << p) {
        ((p.saturating_sub(12)) * 2) as u8
    } else if dict_size <= (3u32 << (p - 1)) {
        ((p.saturating_sub(12)) * 2 + 1) as u8
    } else {
        ((p.saturating_sub(11)) * 2) as u8
    }
}

fn is_x86_executable_ext(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str(),
        "exe" | "dll" | "sys" | "ocx" | "pyd" | "scr" | "cpl" | "drv" | "efi" | "so"
    )
}

fn lzma2_options_for_level(level: u32) -> (Lzma2Options, u8) {
    let lzma = match level {
        0 | 1 => LzmaOptions::new(
            256 * 1024,
            LzmaOptions::LC_DEFAULT,
            LzmaOptions::LP_DEFAULT,
            LzmaOptions::PB_DEFAULT,
            EncodeMode::Fast,
            32,
            MfType::Hc4,
            4,
        ),
        2 => LzmaOptions::new(
            1024 * 1024,
            LzmaOptions::LC_DEFAULT,
            LzmaOptions::LP_DEFAULT,
            LzmaOptions::PB_DEFAULT,
            EncodeMode::Fast,
            48,
            MfType::Hc4,
            8,
        ),
        3 => LzmaOptions::new(
            4 * 1024 * 1024,
            LzmaOptions::LC_DEFAULT,
            LzmaOptions::LP_DEFAULT,
            LzmaOptions::PB_DEFAULT,
            EncodeMode::Fast,
            64,
            MfType::Hc4,
            16,
        ),
        4 => LzmaOptions::new(
            16 * 1024 * 1024,
            LzmaOptions::LC_DEFAULT,
            LzmaOptions::LP_DEFAULT,
            LzmaOptions::PB_DEFAULT,
            EncodeMode::Normal,
            32,
            MfType::Bt4,
            0,
        ),
        5 => LzmaOptions::new(
            32 * 1024 * 1024,
            LzmaOptions::LC_DEFAULT,
            LzmaOptions::LP_DEFAULT,
            LzmaOptions::PB_DEFAULT,
            EncodeMode::Normal,
            64,
            MfType::Bt4,
            0,
        ),
        _ => LzmaOptions::new(
            64 * 1024 * 1024,
            LzmaOptions::LC_DEFAULT,
            LzmaOptions::LP_DEFAULT,
            LzmaOptions::PB_DEFAULT,
            EncodeMode::Normal,
            273,
            MfType::Bt4,
            0,
        ),
    };
    let prop = lzma2_dict_prop(lzma.dict_size);
    (
        Lzma2Options {
            lzma_options: lzma,
            chunk_size: None,
        },
        prop,
    )
}

fn file_mtime_filetime(path: &Path) -> u64 {
    const EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;
    let st = fs::metadata(path).and_then(|m| m.modified()).unwrap_or(SystemTime::now());
    let dur = st.duration_since(UNIX_EPOCH).unwrap_or_default();
    let ticks = dur
        .as_secs()
        .saturating_mul(10_000_000)
        .saturating_add((dur.subsec_nanos() / 100) as u64);
    ticks.saturating_add(EPOCH_DIFF_100NS)
}

#[derive(Clone)]
struct StreamFileMeta {
    name: String,
    size: u64,
    crc: u32,
    mtime: u64,
    attrs: u32,
}

#[derive(Clone, Copy)]
enum BlockCodec {
    Copy,
    Lzma2(u8),
    BcjX86Lzma2(u8),
}

struct FinishedBlock {
    codec: BlockCodec,
    pack_size: u64,
    pack_crc: u32,
    total_unpack: u64,
    files: Vec<StreamFileMeta>,
    payload: Option<Vec<u8>>, // None when already streamed straight to disk (COPY)
}

fn write_bitset_msb(bits: &[bool]) -> Vec<u8> {
    let mut out = vec![0u8; (bits.len() + 7) / 8];
    for (i, &b) in bits.iter().enumerate() {
        if b {
            out[i / 8] |= 0x80 >> (i & 7);
        }
    }
    out
}

fn build_raw_7z_header(blocks: &[FinishedBlock], empty_items: &[&DiskItem]) -> Vec<u8> {
    let mut h = Vec::with_capacity(64 * 1024);
    h.push(K_HEADER);

    if !blocks.is_empty() {
        h.push(K_MAIN_STREAMS_INFO);

        // K_PACK_INFO
        h.push(K_PACK_INFO);
        write_7z_u64(&mut h, 0);
        write_7z_u64(&mut h, blocks.len() as u64);
        h.push(K_SIZE);
        for b in blocks {
            write_7z_u64(&mut h, b.pack_size);
        }
        h.push(K_CRC);
        h.push(1); // all defined
        for b in blocks {
            h.extend_from_slice(&b.pack_crc.to_le_bytes());
        }
        h.push(K_END);

        // K_UNPACK_INFO
        h.push(K_UNPACK_INFO);
        h.push(K_FOLDER);
        write_7z_u64(&mut h, blocks.len() as u64);
        h.push(0); // external = 0
        for b in blocks {
            match b.codec {
                BlockCodec::Copy => {
                    write_7z_u64(&mut h, 1);
                    h.push(0x01); // id len 1, no props
                    h.push(0x00); // COPY
                }
                BlockCodec::Lzma2(prop) => {
                    write_7z_u64(&mut h, 1);
                    h.push(0x21); // id len 1 | has props (0x20)
                    h.push(0x21); // LZMA2
                    h.push(0x01); // props len 1
                    h.push(prop);
                }
                BlockCodec::BcjX86Lzma2(prop) => {
                    // 2 coders: Coder 0 = LZMA2 (packed stream 0), Coder 1 = BCJ x86 (unpack post-filter)
                    write_7z_u64(&mut h, 2);
                    h.push(0x21);
                    h.push(0x21);
                    h.push(0x01);
                    h.push(prop);
                    h.push(0x04); // id len 4, no props
                    h.extend_from_slice(&[0x03, 0x03, 0x01, 0x03]); // BCJ x86
                    // BindPair: in_index=1 (BCJ in) <- out_index=0 (LZMA2 out)
                    write_7z_u64(&mut h, 1);
                    write_7z_u64(&mut h, 0);
                }
            }
        }
        h.push(K_CODERS_UNPACK_SIZE);
        for b in blocks {
            match b.codec {
                BlockCodec::BcjX86Lzma2(_) => {
                    write_7z_u64(&mut h, b.total_unpack);
                    write_7z_u64(&mut h, b.total_unpack);
                }
                _ => write_7z_u64(&mut h, b.total_unpack),
            }
        }
        h.push(K_END);

        // K_SUB_STREAMS_INFO
        h.push(K_SUB_STREAMS_INFO);
        let needs_num_streams = blocks.iter().any(|b| b.files.len() != 1);
        if needs_num_streams {
            h.push(K_NUM_UNPACK_STREAM);
            for b in blocks {
                write_7z_u64(&mut h, b.files.len() as u64);
            }
        }
        let needs_sizes = blocks.iter().any(|b| b.files.len() > 1);
        if needs_sizes {
            h.push(K_SIZE);
            for b in blocks {
                if b.files.len() > 1 {
                    for f in &b.files[..b.files.len() - 1] {
                        write_7z_u64(&mut h, f.size);
                    }
                }
            }
        }
        let mut all_crcs = Vec::new();
        for b in blocks {
            for f in &b.files {
                all_crcs.push(f.crc);
            }
        }
        if !all_crcs.is_empty() {
            h.push(K_CRC);
            h.push(1); // all defined
            for c in all_crcs {
                h.extend_from_slice(&c.to_le_bytes());
            }
        }
        h.push(K_END);

        h.push(K_END); // end K_MAIN_STREAMS_INFO
    }

    // Collect ordered file entries: stream files first, empty files/dirs after
    let stream_count: usize = blocks.iter().map(|b| b.files.len()).sum();
    let total_entries = stream_count + empty_items.len();

    h.push(K_FILES_INFO);
    write_7z_u64(&mut h, total_entries as u64);

    if !empty_items.is_empty() {
        let mut empty_bits = vec![false; total_entries];
        for i in stream_count..total_entries {
            empty_bits[i] = true;
        }
        let bs = write_bitset_msb(&empty_bits);
        h.push(K_EMPTY_STREAM);
        write_7z_u64(&mut h, bs.len() as u64);
        h.extend_from_slice(&bs);

        let empty_file_bits: Vec<bool> = empty_items.iter().map(|i| !i.is_dir).collect();
        if empty_file_bits.iter().any(|&x| x) {
            let ebs = write_bitset_msb(&empty_file_bits);
            h.push(K_EMPTY_FILE);
            write_7z_u64(&mut h, ebs.len() as u64);
            h.extend_from_slice(&ebs);
        }
    }

    // K_NAME (UTF-16LE null-terminated)
    let mut names_buf = Vec::with_capacity(total_entries * 48);
    names_buf.push(0); // external = 0
    for b in blocks {
        for f in &b.files {
            for u in f.name.encode_utf16() {
                names_buf.extend_from_slice(&u.to_le_bytes());
            }
            names_buf.extend_from_slice(&[0, 0]);
        }
    }
    for item in empty_items {
        let clean = item.archive_name.trim_end_matches('/');
        for u in clean.encode_utf16() {
            names_buf.extend_from_slice(&u.to_le_bytes());
        }
        names_buf.extend_from_slice(&[0, 0]);
    }
    h.push(K_NAME);
    write_7z_u64(&mut h, names_buf.len() as u64);
    h.extend_from_slice(&names_buf);

    // K_M_TIME
    if total_entries > 0 {
        let mut mtime_buf = Vec::with_capacity(2 + total_entries * 8);
        mtime_buf.push(1); // all defined
        mtime_buf.push(0); // external = 0
        for b in blocks {
            for f in &b.files {
                mtime_buf.extend_from_slice(&f.mtime.to_le_bytes());
            }
        }
        for item in empty_items {
            mtime_buf.extend_from_slice(&file_mtime_filetime(&item.full_path).to_le_bytes());
        }
        h.push(K_M_TIME);
        write_7z_u64(&mut h, mtime_buf.len() as u64);
        h.extend_from_slice(&mtime_buf);

        // K_WIN_ATTRIBUTES
        let mut attr_buf = Vec::with_capacity(2 + total_entries * 4);
        attr_buf.push(1); // all defined
        attr_buf.push(0); // external = 0
        for b in blocks {
            for f in &b.files {
                attr_buf.extend_from_slice(&f.attrs.to_le_bytes());
            }
        }
        for item in empty_items {
            let a: u32 = if item.is_dir { 0x10 } else { 0x20 };
            attr_buf.extend_from_slice(&a.to_le_bytes());
        }
        h.push(K_WIN_ATTRIBUTES);
        write_7z_u64(&mut h, attr_buf.len() as u64);
        h.extend_from_slice(&attr_buf);
    }

    h.push(K_END); // end K_FILES_INFO
    h.push(K_END); // end K_HEADER
    h
}

fn build_encoded_7z_header(raw_header: &[u8], pack_pos: u64) -> (Option<Vec<u8>>, Vec<u8>) {
    if raw_header.len() >= 256 {
        let (opts, prop) = lzma2_options_for_level(1);
        let mut packed = Vec::with_capacity(raw_header.len() / 2);
        let mut writer = Lzma2Writer::new(&mut packed, opts);
        if writer.write_all(raw_header).is_ok() {
            if let Ok(buf) = writer.finish() {
                if buf.len() + 24 < raw_header.len() {
                    let pack_crc = crc32fast::hash(buf);
                    let raw_crc = crc32fast::hash(raw_header);
                    let mut eh = Vec::with_capacity(64);
                    eh.push(K_ENCODED_HEADER);
                    eh.push(K_PACK_INFO);
                    write_7z_u64(&mut eh, pack_pos);
                    write_7z_u64(&mut eh, 1);
                    eh.push(K_SIZE);
                    write_7z_u64(&mut eh, buf.len() as u64);
                    eh.push(K_CRC);
                    eh.push(1);
                    eh.extend_from_slice(&pack_crc.to_le_bytes());
                    eh.push(K_END);

                    eh.push(K_UNPACK_INFO);
                    eh.push(K_FOLDER);
                    write_7z_u64(&mut eh, 1);
                    eh.push(0);
                    write_7z_u64(&mut eh, 1);
                    eh.push(0x21);
                    eh.push(0x21);
                    eh.push(0x01);
                    eh.push(prop);
                    eh.push(K_CODERS_UNPACK_SIZE);
                    write_7z_u64(&mut eh, raw_header.len() as u64);
                    eh.push(K_END);

                    eh.push(K_SUB_STREAMS_INFO);
                    eh.push(K_CRC);
                    eh.push(1);
                    eh.extend_from_slice(&raw_crc.to_le_bytes());
                    eh.push(K_END);

                    eh.push(K_END);
                    return (Some(packed), eh);
                }
            }
        }
    }
    (None, raw_header.to_vec())
}

fn compress_batch_single_thread(
    batch: Vec<DiskItem>,
    opts: Lzma2Options,
    prop: u8,
    use_bcj: bool,
    done_files: &AtomicUsize,
    done_bytes: &AtomicU64,
    files_total: usize,
    total_bytes: u64,
    progress: &Arc<dyn ProgressSink>,
) -> Result<FinishedBlock> {
    let batch_unpack: u64 = batch.iter().map(|i| i.size).sum();
    let est = (batch_unpack / 3).clamp(4096, 16 * 1024 * 1024) as usize;
    let mut buf = vec![0u8; COPY_BUF_SIZE];
    let mut files_meta = Vec::with_capacity(batch.len());

    let packed = if use_bcj {
        let mut writer = BcjWriter::new_x86(Lzma2Writer::new(Vec::with_capacity(est), opts), 0);
        for item in batch {
            if !progress.check_control() {
                return Err(anyhow!("Cancelled"));
            }
            let mut f = open_seq_read(&item.full_path)?;
            let mut hasher = Hasher::new();
            let mut sz = 0u64;
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                writer.write_all(&buf[..n])?;
                sz += n as u64;
            }
            let mtime = file_mtime_filetime(&item.full_path);
            files_meta.push(StreamFileMeta {
                name: item.archive_name.clone(),
                size: sz,
                crc: hasher.finalize(),
                mtime,
                attrs: 0x20,
            });
            let df = done_files.fetch_add(1, Ordering::Relaxed) + 1;
            let db = done_bytes.fetch_add(sz, Ordering::Relaxed) + sz;
            progress.on_progress(db, total_bytes, df, files_total, &item.archive_name);
        }
        let lz2 = writer.finish()?;
        lz2.finish()?
    } else {
        let mut writer = Lzma2Writer::new(Vec::with_capacity(est), opts);
        for item in batch {
            if !progress.check_control() {
                return Err(anyhow!("Cancelled"));
            }
            let mut f = open_seq_read(&item.full_path)?;
            let mut hasher = Hasher::new();
            let mut sz = 0u64;
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                writer.write_all(&buf[..n])?;
                sz += n as u64;
            }
            let mtime = file_mtime_filetime(&item.full_path);
            files_meta.push(StreamFileMeta {
                name: item.archive_name.clone(),
                size: sz,
                crc: hasher.finalize(),
                mtime,
                attrs: 0x20,
            });
            let df = done_files.fetch_add(1, Ordering::Relaxed) + 1;
            let db = done_bytes.fetch_add(sz, Ordering::Relaxed) + sz;
            progress.on_progress(db, total_bytes, df, files_total, &item.archive_name);
        }
        writer.finish()?
    };

    let pack_size = packed.len() as u64;
    let pack_crc = crc32fast::hash(&packed);
    let total_unpack: u64 = files_meta.iter().map(|m| m.size).sum();
    Ok(FinishedBlock {
        codec: if use_bcj { BlockCodec::BcjX86Lzma2(prop) } else { BlockCodec::Lzma2(prop) },
        pack_size,
        pack_crc,
        total_unpack,
        files: files_meta,
        payload: Some(packed),
    })
}

fn compress_large_file_mt(
    item: DiskItem,
    base_opts: Lzma2Options,
    prop: u8,
    use_bcj: bool,
    threads: usize,
    done_files: &AtomicUsize,
    done_bytes: &AtomicU64,
    files_total: usize,
    total_bytes: u64,
    progress: &Arc<dyn ProgressSink>,
) -> Result<FinishedBlock> {
    let mut mt_opts = base_opts;
    let min_chunk = mt_opts.lzma_options.dict_size as u64;
    let max_chunk = (min_chunk * 2).max(2 * 1024 * 1024).min(64 * 1024 * 1024);
    let chunk = (item.size / threads.max(1) as u64).clamp(min_chunk, max_chunk);
    mt_opts.set_chunk_size(NonZeroU64::new(chunk));

    let est = (item.size / 3).clamp(64 * 1024, 32 * 1024 * 1024) as usize;
    let lz_mt = Lzma2WriterMt::new(Vec::with_capacity(est), mt_opts, threads.clamp(1, 16) as u32)
        .map_err(|e| anyhow!("LZMA2 MT init error: {e}"))?;

    let mut f = open_seq_read(&item.full_path)?;
    let mut buf = vec![0u8; 512 * 1024];
    let mut hasher = Hasher::new();
    let mut sz = 0u64;
    let packed = if use_bcj {
        let mut writer = BcjWriter::new_x86(lz_mt, 0);
        loop {
            if !progress.check_control() {
                return Err(anyhow!("Cancelled"));
            }
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            writer.write_all(&buf[..n])?;
            sz += n as u64;
        }
        let inner = writer.finish()?;
        inner.finish()?
    } else {
        let mut writer = lz_mt;
        loop {
            if !progress.check_control() {
                return Err(anyhow!("Cancelled"));
            }
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            writer.write_all(&buf[..n])?;
            sz += n as u64;
        }
        writer.finish()?
    };

    let pack_size = packed.len() as u64;
    let pack_crc = crc32fast::hash(&packed);
    let mtime = file_mtime_filetime(&item.full_path);

    let df = done_files.fetch_add(1, Ordering::Relaxed) + 1;
    let db = done_bytes.fetch_add(sz, Ordering::Relaxed) + sz;
    progress.on_progress(db, total_bytes, df, files_total, &item.archive_name);

    Ok(FinishedBlock {
        codec: if use_bcj { BlockCodec::BcjX86Lzma2(prop) } else { BlockCodec::Lzma2(prop) },
        pack_size,
        pack_crc,
        total_unpack: sz,
        files: vec![StreamFileMeta {
            name: item.archive_name,
            size: sz,
            crc: hasher.finalize(),
            mtime,
            attrs: 0x20,
        }],
        payload: Some(packed),
    })
}

/// Ultra-fast parallel native 7Z (LZMA2 + COPY) packer bypassing sevenz-rust2's 4 KB copy loop
/// and `CompressWrapWriter` per-write buffer reallocation bug.
pub fn pack_7z_parallel(opts: &PackOptions, progress: Arc<dyn ProgressSink>) -> Result<u64> {
    let out_path = Path::new(&opts.output_path);
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let (items, total_bytes) = collect_sources(&opts.sources, &opts.base_dir, &opts.excludes)?;
    let files_total = items.iter().filter(|i| !i.is_dir).count();
    let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
    let pool = sched.build_pool()?;
    let method_lower = opts.method.to_ascii_lowercase();

    let mut dirs_and_empty = Vec::new();
    let mut non_empty_files = Vec::new();
    for item in items {
        if item.is_dir || item.size == 0 {
            dirs_and_empty.push(item);
        } else {
            non_empty_files.push(item);
        }
    }

    let mut stored_files = Vec::new();
    let mut comp_files = Vec::new();
    if method_lower == "store" || opts.level == 0 {
        stored_files = non_empty_files;
    } else if opts.smart_auto_store {
        let lvl = opts.level;
        let classified: Vec<(bool, DiskItem)> = pool.install(|| {
            non_empty_files
                .into_par_iter()
                .map(|item| {
                    let is_store = open_seq_read(&item.full_path)
                        .map(|mut f| should_auto_store_for_level(&item.full_path, &mut f, item.size, lvl, true))
                        .unwrap_or(false);
                    (is_store, item)
                })
                .collect()
        });
        for (is_store, item) in classified {
            if is_store {
                stored_files.push(item);
            } else {
                comp_files.push(item);
            }
        }
    } else {
        comp_files = non_empty_files;
    }

    let (lzma2_opts, prop) = lzma2_options_for_level(opts.level);
    let done_files = AtomicUsize::new(dirs_and_empty.iter().filter(|i| !i.is_dir).count());
    let done_bytes = AtomicU64::new(0);

    let mut all_blocks: Vec<FinishedBlock> = Vec::new();
    let enable_bcj = opts.level >= 3;
    let use_solid = opts.solid || opts.level >= 4;
    let large_threshold = if opts.level >= 5 {
        32 * 1024 * 1024
    } else {
        LARGE_MT_FILE_THRESHOLD
    };

    // Split executables (for BCJ x86 pre-filter) vs general data, and large vs small/medium
    let mut large_files: Vec<(bool, DiskItem)> = Vec::new();
    let mut exe_small: Vec<DiskItem> = Vec::new();
    let mut gen_small: Vec<DiskItem> = Vec::new();
    for item in comp_files {
        let is_exe = enable_bcj && is_x86_executable_ext(&item.full_path);
        if item.size >= large_threshold {
            large_files.push((is_exe, item));
        } else if is_exe {
            exe_small.push(item);
        } else {
            gen_small.push(item);
        }
    }

    let make_batches = |mut list: Vec<DiskItem>, use_bcj: bool| -> Vec<(bool, Vec<DiskItem>)> {
        if list.is_empty() {
            return Vec::new();
        }
        list.sort_unstable_by(|a, b| {
            let ea = a.full_path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            let eb = b.full_path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            ea.cmp(&eb).then_with(|| a.size.cmp(&b.size))
        });
        if use_solid {
            let total_sz: u64 = list.iter().map(|i| i.size).sum();
            let k = if opts.level >= 6 {
                // Ultra: huge unified solid blocks (up to 256 MB per block) for max cross-file ratio
                ((total_sz / (256 * 1024 * 1024)) as usize + 1).clamp(1, 4).min(list.len())
            } else if opts.level == 5 {
                // Maximum: large solid blocks (up to 128 MB)
                ((total_sz / (128 * 1024 * 1024)) as usize + 1).clamp(1, 6).min(list.len())
            } else if total_sz >= 1024 * 1024 {
                sched.threads.clamp(2, 16).min(list.len())
            } else {
                1
            };
            let target = (total_sz / k as u64).max(1);
            let mut out_batches = Vec::with_capacity(k);
            let mut cur = Vec::new();
            let mut cur_sz = 0u64;
            for item in list {
                if cur_sz > 0 && out_batches.len() + 1 < k && cur_sz + item.size > target {
                    out_batches.push((use_bcj, std::mem::take(&mut cur)));
                    cur_sz = 0;
                }
                cur_sz += item.size;
                cur.push(item);
            }
            if !cur.is_empty() {
                out_batches.push((use_bcj, cur));
            }
            out_batches
        } else {
            list.into_iter().map(|i| (use_bcj, vec![i])).collect()
        }
    };

    let mut batches = make_batches(gen_small, false);
    batches.extend(make_batches(exe_small, true));

    // Open output .7z file up front and stream compressed blocks straight to disk (bounds peak RAM!)
    let mut bw = BufWriter::with_capacity(4 * 1024 * 1024, File::create(out_path)?);
    bw.write_all(&[0u8; SIGNATURE_HEADER_SIZE as usize])?;
    let mut offset = 0u64;

    if !batches.is_empty() {
        let cap = (sched.ram_limit_mb / 64).clamp(2, 8);
        let (tx, rx) = crossbeam_channel::bounded::<FinishedBlock>(cap);
        let first_err: Mutex<Option<anyhow::Error>> = Mutex::new(None);
        let err_ref = &first_err;
        let lzma2_ref = &lzma2_opts;
        let done_files_ref = &done_files;
        let done_bytes_ref = &done_bytes;
        let progress_ref = &progress;

        let pipe_res = std::thread::scope(|scope| -> Result<()> {
            let prod = scope.spawn(move || {
                pool.install(|| {
                    batches.into_par_iter().for_each(|(use_bcj, b)| {
                        if err_ref.lock().map(|g| g.is_some()).unwrap_or(false) {
                            return;
                        }
                        match compress_batch_single_thread(
                            b,
                            lzma2_ref.clone(),
                            prop,
                            use_bcj,
                            done_files_ref,
                            done_bytes_ref,
                            files_total,
                            total_bytes,
                            progress_ref,
                        ) {
                            Ok(blk) => {
                                let _ = tx.send(blk);
                            }
                            Err(e) => {
                                if let Ok(mut g) = err_ref.lock() {
                                    if g.is_none() {
                                        *g = Some(e);
                                    }
                                }
                            }
                        }
                    });
                });
                drop(tx);
            });

            for mut blk in rx.iter() {
                if let Some(data) = blk.payload.take() {
                    bw.write_all(&data)?;
                    offset += data.len() as u64;
                }
                all_blocks.push(blk);
            }
            let _ = prod.join();
            Ok(())
        });
        pipe_res?;
        if let Some(e) = first_err.into_inner().ok().flatten() {
            drop(bw);
            let _ = fs::remove_file(out_path);
            return Err(e);
        }
    }

    // 2. Compress large files with multi-threaded Lzma2WriterMt and flush each block straight to disk
    for (use_bcj, lf) in large_files {
        let mut blk = compress_large_file_mt(
            lf,
            lzma2_opts.clone(),
            prop,
            use_bcj,
            sched.threads,
            &done_files,
            &done_bytes,
            files_total,
            total_bytes,
            &progress,
        )?;
        if let Some(data) = blk.payload.take() {
            bw.write_all(&data)?;
            offset += data.len() as u64;
        }
        all_blocks.push(blk);
    }

    // Stream stored (COPY) files directly without buffering all of them in RAM
    let mut copy_buf = vec![0u8; 1024 * 1024];
    for item in stored_files {
        if !progress.check_control() {
            return Err(anyhow!("Cancelled"));
        }
        let mut f = open_seq_read(&item.full_path)?;
        let mut hasher = Hasher::new();
        let mut sz = 0u64;
        loop {
            let n = f.read(&mut copy_buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&copy_buf[..n]);
            bw.write_all(&copy_buf[..n])?;
            sz += n as u64;
        }
        let crc = hasher.finalize();
        let mtime = file_mtime_filetime(&item.full_path);
        offset += sz;
        all_blocks.push(FinishedBlock {
            codec: BlockCodec::Copy,
            pack_size: sz,
            pack_crc: crc,
            total_unpack: sz,
            files: vec![StreamFileMeta {
                name: item.archive_name.clone(),
                size: sz,
                crc,
                mtime,
                attrs: 0x20,
            }],
            payload: None,
        });
        let df = done_files.fetch_add(1, Ordering::Relaxed) + 1;
        let db = done_bytes.fetch_add(sz, Ordering::Relaxed) + sz;
        progress.on_progress(db, total_bytes, df, files_total, &item.archive_name);
    }

    // Build and optionally compress header
    let empty_refs: Vec<&DiskItem> = dirs_and_empty.iter().collect();
    let raw_header = build_raw_7z_header(&all_blocks, &empty_refs);
    let (enc_stream, next_header) = build_encoded_7z_header(&raw_header, offset);
    if let Some(es) = enc_stream {
        bw.write_all(&es)?;
        offset += es.len() as u64;
    }
    bw.write_all(&next_header)?;
    bw.flush()?;

    // Patch 32-byte v0.4 SignatureHeader at offset 0
    let mut inner = bw.into_inner()?;
    let next_hdr_crc = crc32fast::hash(&next_header);
    let mut hh = [0u8; SIGNATURE_HEADER_SIZE as usize];
    hh[0..6].copy_from_slice(SEVEN_Z_SIGNATURE);
    hh[6] = 0;
    hh[7] = 4;
    hh[12..20].copy_from_slice(&offset.to_le_bytes());
    hh[20..28].copy_from_slice(&(next_header.len() as u64).to_le_bytes());
    hh[28..32].copy_from_slice(&next_hdr_crc.to_le_bytes());
    let start_hdr_crc = crc32fast::hash(&hh[12..32]);
    hh[8..12].copy_from_slice(&start_hdr_crc.to_le_bytes());

    inner.seek(SeekFrom::Start(0))?;
    inner.write_all(&hh)?;
    inner.flush()?;
    drop(inner);

    let final_sz = fs::metadata(out_path).map(|m| m.len()).unwrap_or(0);
    progress.on_output_bytes(final_sz);
    Ok(final_sz)
}
