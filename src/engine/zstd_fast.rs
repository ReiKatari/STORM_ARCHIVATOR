use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use anyhow::{anyhow, Result};
use memmap2::Mmap;
use rayon::prelude::*;

use crate::engine::entropy::shannon_entropy;
use crate::engine::scheduler::SchedulerConfig;

const ZSTD_CHUNK_SIZE: usize = 2 * 1024 * 1024;
const ZSTD_MAGIC: u32 = 0xFD2F_B528;

/// Parallel multi-frame Zstandard writer (100% RFC 8878 compliant concatenated frames).
/// Enables parallel multi-core decompression in `ParallelZstdReader` and full compatibility with `zstd`, `7-Zip`, and `WinRAR`.
pub struct ParallelZstdWriter<W: Write> {
    out: Option<W>,
    level: i32,
    threads: usize,
    smart_auto_store: bool,
    cur: Vec<u8>,
    batch: Vec<Vec<u8>>,
    pool: rayon::ThreadPool,
}

impl<W: Write> ParallelZstdWriter<W> {
    pub fn new(out: W, level: i32, sched: SchedulerConfig, smart_auto_store: bool) -> Result<Self> {
        let threads = sched.threads.clamp(1, 32);
        let pool = sched.build_pool()?;
        Ok(Self {
            out: Some(out),
            level: level.clamp(1, 19),
            threads,
            smart_auto_store,
            cur: Vec::with_capacity(ZSTD_CHUNK_SIZE),
            batch: Vec::with_capacity(threads),
            pool,
        })
    }

    fn flush_batch(&mut self) -> io::Result<()> {
        if self.batch.is_empty() {
            return Ok(());
        }
        let chunks = std::mem::take(&mut self.batch);
        let base_lvl = self.level;
        let smart = self.smart_auto_store;
        let encoded: Result<Vec<Vec<u8>>, io::Error> = self.pool.install(|| {
            chunks
                .into_par_iter()
                .map(|raw| {
                    let high_ent = if smart && raw.len() >= 8192 {
                        let mid = raw.len() / 2;
                        shannon_entropy(&raw[mid..mid + 4096]) > 7.75
                    } else {
                        false
                    };
                    let eff_lvl = if high_ent { -5 } else { base_lvl };
                    let mut comp = zstd::bulk::Compressor::new(eff_lvl)?;
                    let _ = comp.include_contentsize(true);
                    let _ = comp.set_pledged_src_size(Some(raw.len() as u64));
                    comp.compress(&raw)
                })
                .collect()
        });
        let w = self.out.as_mut().ok_or_else(|| io::Error::other("Zstd writer closed"))?;
        for frame in encoded? {
            w.write_all(&frame)?;
        }
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<W> {
        if !self.cur.is_empty() {
            let last = std::mem::take(&mut self.cur);
            self.batch.push(last);
        }
        self.flush_batch()?;
        self.out.take().ok_or_else(|| io::Error::other("Zstd writer already finished"))
    }
}

impl<W: Write> Write for ParallelZstdWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut off = 0usize;
        while off < buf.len() {
            let take = (ZSTD_CHUNK_SIZE - self.cur.len()).min(buf.len() - off);
            self.cur.extend_from_slice(&buf[off..off + take]);
            off += take;
            if self.cur.len() == ZSTD_CHUNK_SIZE {
                let full = std::mem::replace(&mut self.cur, Vec::with_capacity(ZSTD_CHUNK_SIZE));
                self.batch.push(full);
                if self.batch.len() >= self.threads {
                    self.flush_batch()?;
                }
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(w) = self.out.as_mut() {
            w.flush()?;
        }
        Ok(())
    }
}

/// Parallel multi-frame Zstandard reader over `memmap2` + Rayon.
/// Automatically falls back to streaming `zstd::stream::read::Decoder` for single-frame archives.
pub enum ParallelZstdReader {
    Parallel {
        mmap: Mmap,
        frames: Vec<(usize, usize)>,
        next_frame: usize,
        batch_size: usize,
        pool: rayon::ThreadPool,
        queue: std::collections::VecDeque<Vec<u8>>,
        cur: Vec<u8>,
        cur_pos: usize,
    },
    Fallback(Box<zstd::stream::read::Decoder<'static, io::BufReader<File>>>),
}

impl ParallelZstdReader {
    pub fn open(path: &Path, sched: SchedulerConfig) -> Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        if len >= 16 {
            if let Ok(mmap) = unsafe { Mmap::map(&file) } {
                if let Some(frames) = scan_zstd_frames(&mmap) {
                    if frames.len() >= 2 {
                        let batch_size = sched.threads.clamp(1, 32);
                        let pool = sched.build_pool()?;
                        return Ok(Self::Parallel {
                            mmap,
                            frames,
                            next_frame: 0,
                            batch_size,
                            pool,
                            queue: std::collections::VecDeque::new(),
                            cur: Vec::new(),
                            cur_pos: 0,
                        });
                    }
                }
            }
        }
        let file2 = File::open(path)?;
        let mut dec = zstd::stream::read::Decoder::new(file2)?;
        let _ = dec.window_log_max(27);
        Ok(Self::Fallback(Box::new(dec)))
    }
}

fn scan_zstd_frames(data: &[u8]) -> Option<Vec<(usize, usize)>> {
    let mut frames = Vec::new();
    let mut off = 0usize;
    while off + 4 <= data.len() {
        let magic = u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]]);
        if magic != ZSTD_MAGIC {
            return None;
        }
        let frame_len = zstd::zstd_safe::find_frame_compressed_size(&data[off..]).ok()?;
        if frame_len == 0 || off + frame_len > data.len() {
            return None;
        }
        frames.push((off, frame_len));
        off += frame_len;
    }
    if frames.is_empty() {
        None
    } else {
        Some(frames)
    }
}

impl Read for ParallelZstdReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Fallback(d) => d.read(buf),
            Self::Parallel {
                mmap,
                frames,
                next_frame,
                batch_size,
                pool,
                queue,
                cur,
                cur_pos,
            } => {
                while *cur_pos >= cur.len() {
                    if let Some(nb) = queue.pop_front() {
                        *cur = nb;
                        *cur_pos = 0;
                        break;
                    }
                    if *next_frame >= frames.len() {
                        return Ok(0);
                    }
                    let end = (*next_frame + *batch_size).min(frames.len());
                    let slice = &frames[*next_frame..end];
                    *next_frame = end;
                    let decoded: Result<Vec<Vec<u8>>, io::Error> = pool.install(|| {
                        slice
                            .par_iter()
                            .map(|&(off, len)| {
                                let raw = &mmap[off..off + len];
                                if let Ok(Some(cs)) = zstd::zstd_safe::get_frame_content_size(raw) {
                                    if cs <= 64 * 1024 * 1024 {
                                        return zstd::bulk::decompress(raw, cs as usize);
                                    }
                                }
                                zstd::stream::decode_all(raw)
                            })
                            .collect()
                    });
                    for b in decoded? {
                        queue.push_back(b);
                    }
                }
                let avail = cur.len() - *cur_pos;
                let take = avail.min(buf.len());
                buf[..take].copy_from_slice(&cur[*cur_pos..*cur_pos + take]);
                *cur_pos += take;
                Ok(take)
            }
        }
    }
}

/// Map UI compression level (0..6) to full Zstandard range (1..19).
#[inline]
pub fn map_ui_level_to_zstd(ui_level: u32) -> i32 {
    match ui_level {
        0 | 1 => 1,
        2 => 3,
        3 => 6,
        4 => 11,
        5 => 16,
        _ => 19,
    }
}

/// Build a multithreaded Long-Distance-Matching Zstd streaming encoder (64-128 MB window)
/// for Maximum/Ultra TAR.ZST & .zst compression with >1 GB/s decompression speed.
pub fn build_ldm_zstd_encoder<'a, W: Write>(
    out: W,
    ui_level: u32,
    threads: usize,
) -> Result<zstd::stream::write::Encoder<'a, W>> {
    let zlvl = map_ui_level_to_zstd(ui_level);
    let mut enc = zstd::stream::write::Encoder::new(out, zlvl)?;
    let _ = enc.multithread(threads.clamp(1, 32) as u32);
    let _ = enc.include_checksum(true);
    let _ = enc.long_distance_matching(true);
    let wlog = if ui_level >= 6 { 27 } else { 26 }; // 128 MB on Ultra, 64 MB on Good/Max
    let _ = enc.window_log(wlog);
    Ok(enc)
}

pub fn compress_file_zstd_parallel(src: &Path, dst: &Path, ui_level: u32, sched: SchedulerConfig, smart: bool) -> Result<u64> {
    let mut r = io::BufReader::with_capacity(2 * 1024 * 1024, crate::engine::zip_fast::open_seq_read(src)?);
    let f = File::create(dst)?;
    let bw = io::BufWriter::with_capacity(2 * 1024 * 1024, f);
    if ui_level >= 4 {
        let mut enc = build_ldm_zstd_encoder(bw, ui_level, sched.threads)?;
        io::copy(&mut r, &mut enc)?;
        let mut inner = enc.finish()?;
        inner.flush()?;
    } else {
        let zlvl = map_ui_level_to_zstd(ui_level);
        let mut w = ParallelZstdWriter::new(bw, zlvl, sched, smart)?;
        io::copy(&mut r, &mut w)?;
        let mut inner = w.finish().map_err(|e| anyhow!("{e}"))?;
        inner.flush()?;
    }
    Ok(std::fs::metadata(dst)?.len())
}
