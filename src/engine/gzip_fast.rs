use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::path::Path;
use std::sync::Arc;

use anyhow::{anyhow, Result};
use flate2::{Compress, Compression, FlushCompress};
use rayon::prelude::*;

use crate::engine::crc_combine::{crc32_combine, crc32_fast};
use crate::engine::entropy::shannon_entropy;
use crate::engine::scheduler::SchedulerConfig;
use crate::engine::zip_fast::{open_seq_read, ProgressSink};

const GZIP_STRIPE_SIZE: usize = 2 * 1024 * 1024;
const GZIP_HEADER: [u8; 10] = [0x1F, 0x8B, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03];

/// Emit raw RFC-1951 uncompressed stored blocks (`BTYPE=00`).
/// If `is_final`, the last block sets `BFINAL=1`.
pub fn emit_rfc1951_stored(raw: &[u8], is_final: bool, out: &mut Vec<u8>) {
    let num_blocks = (raw.len() + 65534) / 65535;
    out.reserve(raw.len() + num_blocks * 5 + 5);
    if raw.is_empty() {
        if is_final {
            out.extend_from_slice(&[0x01, 0x00, 0x00, 0xFF, 0xFF]);
        }
        return;
    }
    let mut off = 0usize;
    while off < raw.len() {
        let len = (raw.len() - off).min(65535);
        let last_block = is_final && (off + len == raw.len());
        let bfinal = if last_block { 0x01u8 } else { 0x00u8 };
        let l16 = len as u16;
        let nl16 = !l16;
        out.push(bfinal);
        out.extend_from_slice(&l16.to_le_bytes());
        out.extend_from_slice(&nl16.to_le_bytes());
        out.extend_from_slice(&raw[off..off + len]);
        off += len;
    }
}

/// Compress a single 2 MB stripe into raw RFC-1951 bytes using reusable scratch buffers.
fn compress_stripe(
    raw: &[u8],
    is_final: bool,
    _level: Compression,
    smart_store: bool,
    comp: &mut Compress,
    tmp: &mut Vec<u8>,
    out: &mut Vec<u8>,
) -> u32 {
    let crc = crc32_fast(raw);
    let skip_deflate = if smart_store && raw.len() >= 8192 {
        let mid = raw.len() / 2;
        shannon_entropy(&raw[mid..mid + 4096]) > 7.75
    } else {
        false
    };

    out.clear();
    if skip_deflate {
        emit_rfc1951_stored(raw, is_final, out);
        return crc;
    }

    comp.reset();
    let flush = if is_final { FlushCompress::Finish } else { FlushCompress::Sync };
    let mut in_pos = 0usize;
    let mut ok = true;
    loop {
        let before_in = comp.total_in();
        let before_out = comp.total_out();
        let status = comp.compress(&raw[in_pos..], tmp, flush);
        let consumed = (comp.total_in() - before_in) as usize;
        let produced = (comp.total_out() - before_out) as usize;
        in_pos += consumed;
        if produced > 0 {
            out.extend_from_slice(&tmp[..produced]);
        }
        match status {
            Ok(flate2::Status::StreamEnd) => break,
            Ok(flate2::Status::Ok) if in_pos >= raw.len() && produced == 0 && !is_final => break,
            Ok(flate2::Status::Ok) | Ok(flate2::Status::BufError) => {
                if consumed == 0 && produced == 0 {
                    break;
                }
            }
            Err(_) => {
                ok = false;
                break;
            }
        }
    }

    if !ok || out.len() >= raw.len() {
        out.clear();
        emit_rfc1951_stored(raw, is_final, out);
    }
    crc
}

/// Parallel RFC-1952 single-member GZIP writer powered by striped RFC-1951 DEFLATE
/// (`zlib-rs` SIMD + adaptive stored blocks + GF(2) `crc32_combine`).
pub struct ParallelGzipWriter<W: Write> {
    inner: W,
    pool: rayon::ThreadPool,
    level: Compression,
    smart_store: bool,
    header_written: bool,
    cur: Vec<u8>,
    pending: Vec<Vec<u8>>,
    batch_limit: usize,
    combined_crc: u32,
    total_in: u64,
    total_out: u64,
}

impl<W: Write> ParallelGzipWriter<W> {
    pub fn new(
        inner: W,
        level: u32,
        sched: SchedulerConfig,
        smart_store: bool,
    ) -> Result<Self> {
        let pool = sched.build_pool()?;
        let batch_limit = (sched.threads * 2).clamp(4, 32);
        let zl_level = match level {
            0 => Compression::none(),
            1 => Compression::new(1),
            2 => Compression::new(2),
            3 => Compression::new(3),
            4 => Compression::new(4),
            5 => Compression::new(5),
            6 => Compression::new(6),
            7 => Compression::new(7),
            8 => Compression::new(8),
            _ => Compression::new(9),
        };
        Ok(Self {
            inner,
            pool,
            level: zl_level,
            smart_store,
            header_written: false,
            cur: Vec::with_capacity(GZIP_STRIPE_SIZE),
            pending: Vec::with_capacity(batch_limit),
            batch_limit,
            combined_crc: 0,
            total_in: 0,
            total_out: 0,
        })
    }

    fn ensure_header(&mut self) -> io::Result<()> {
        if !self.header_written {
            self.inner.write_all(&GZIP_HEADER)?;
            self.total_out += GZIP_HEADER.len() as u64;
            self.header_written = true;
        }
        Ok(())
    }

    fn flush_pending(&mut self, final_flush: bool) -> io::Result<()> {
        self.ensure_header()?;
        if self.pending.is_empty() {
            if final_flush && self.total_in == 0 {
                let empty_end = [0x01u8, 0x00, 0x00, 0xFF, 0xFF];
                self.inner.write_all(&empty_end)?;
                self.total_out += empty_end.len() as u64;
            }
            return Ok(());
        }

        let batch = std::mem::take(&mut self.pending);
        let last_idx = batch.len() - 1;
        let level = self.level;
        let smart_store = self.smart_store;

        let results: Vec<(Vec<u8>, u32, u64)> = self.pool.install(|| {
            batch
                .par_iter()
                .enumerate()
                .map_init(
                    || (Compress::new(level, false), vec![0u8; 128 * 1024]),
                    |(comp, tmp), (idx, raw)| {
                        let is_final = final_flush && idx == last_idx;
                        let mut out = Vec::with_capacity((raw.len() / 2).max(4096));
                        let crc = compress_stripe(raw, is_final, level, smart_store, comp, tmp, &mut out);
                        (out, crc, raw.len() as u64)
                    },
                )
                .collect()
        });

        for (comp_bytes, chunk_crc, raw_len) in results {
            self.inner.write_all(&comp_bytes)?;
            self.total_out += comp_bytes.len() as u64;
            if self.total_in == 0 {
                self.combined_crc = chunk_crc;
            } else {
                self.combined_crc = crc32_combine(self.combined_crc, chunk_crc, raw_len);
            }
            self.total_in += raw_len;
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<W> {
        if !self.cur.is_empty() {
            let chunk = std::mem::take(&mut self.cur);
            self.pending.push(chunk);
        }
        self.flush_pending(true)?;
        let mut trailer = [0u8; 8];
        trailer[0..4].copy_from_slice(&self.combined_crc.to_le_bytes());
        trailer[4..8].copy_from_slice(&((self.total_in & 0xFFFF_FFFF) as u32).to_le_bytes());
        self.inner.write_all(&trailer)?;
        self.total_out += 8;
        self.inner.flush()?;
        Ok(self.inner)
    }
}

impl<W: Write> Write for ParallelGzipWriter<W> {
    fn write(&mut self, mut buf: &[u8]) -> io::Result<usize> {
        let orig_len = buf.len();
        while !buf.is_empty() {
            let space = GZIP_STRIPE_SIZE - self.cur.len();
            let take = space.min(buf.len());
            self.cur.extend_from_slice(&buf[..take]);
            buf = &buf[take..];
            if self.cur.len() == GZIP_STRIPE_SIZE {
                let full = std::mem::replace(&mut self.cur, Vec::with_capacity(GZIP_STRIPE_SIZE));
                self.pending.push(full);
                if self.pending.len() >= self.batch_limit {
                    self.flush_pending(false)?;
                }
            }
        }
        Ok(orig_len)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Compress a single file into a standard RFC-1952 `.gz` archive using parallel stripes.
pub fn compress_file_gzip_parallel(
    src_path: &Path,
    dst_path: &Path,
    level: u32,
    sched: SchedulerConfig,
    smart_store: bool,
    progress: Arc<dyn ProgressSink>,
) -> Result<u64> {
    let mut src = open_seq_read(src_path)?;
    let total = src.metadata().map(|m| m.len()).unwrap_or(0);
    let out_f = BufWriter::with_capacity(8 * 1024 * 1024, File::create(dst_path)?);
    let mut gz = ParallelGzipWriter::new(out_f, level, sched, smart_store)?;
    let mut buf = vec![0u8; GZIP_STRIPE_SIZE];
    let mut done = 0u64;
    let name = src_path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    loop {
        if !progress.check_control() {
            return Err(anyhow!("Cancelled"));
        }
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        gz.write_all(&buf[..n])?;
        done += n as u64;
        progress.on_progress(done, total, 0, 1, name);
    }
    let mut inner = gz.finish()?;
    inner.flush()?;
    let sz = std::fs::metadata(dst_path).map(|m| m.len()).unwrap_or(0);
    progress.on_output_bytes(sz);
    progress.on_progress(total, total, 1, 1, name);
    Ok(sz)
}
