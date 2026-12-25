use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use anyhow::{anyhow, Result};
use memmap2::Mmap;
use rayon::prelude::*;

use crate::engine::entropy::shannon_entropy;
use crate::engine::scheduler::SchedulerConfig;

const LZ4_MAGIC: [u8; 4] = [0x04, 0x22, 0x4D, 0x18];
const LZ4_BLOCK_MAX_4MB: usize = 4 * 1024 * 1024;
const UNCOMPRESSED_FLAG: u32 = 0x8000_0000;

/// Exact XXH32 implementation (seed 0) used by the LZ4 Frame descriptor checksum byte.
fn xxh32_seed0(input: &[u8]) -> u32 {
    const P1: u32 = 0x9E37_79B1;
    const P2: u32 = 0x85EB_CA77;
    const P3: u32 = 0xC2B2_AE3D;
    const P4: u32 = 0x27D4_EB2F;
    const P5: u32 = 0x1656_67B1;

    let mut h32 = P5.wrapping_add(input.len() as u32);
    let mut i = 0usize;
    while i + 4 <= input.len() {
        let k1 = u32::from_le_bytes([input[i], input[i + 1], input[i + 2], input[i + 3]]);
        h32 = h32.wrapping_add(k1.wrapping_mul(P3));
        h32 = h32.rotate_left(17).wrapping_mul(P4);
        i += 4;
    }
    while i < input.len() {
        h32 = h32.wrapping_add((input[i] as u32).wrapping_mul(P5));
        h32 = h32.rotate_left(11).wrapping_mul(P1);
        i += 1;
    }
    h32 ^= h32 >> 15;
    h32 = h32.wrapping_mul(P2);
    h32 ^= h32 >> 13;
    h32 = h32.wrapping_mul(P3);
    h32 ^= h32 >> 16;
    h32
}

/// Parallel Block LZ4 Frame writer (100% standard LZ4 Frame Format, independent 4 MB blocks).
pub struct ParallelLz4Writer<W: Write> {
    out: Option<W>,
    threads: usize,
    smart_auto_store: bool,
    cur: Vec<u8>,
    batch: Vec<Vec<u8>>,
    pool: rayon::ThreadPool,
}

impl<W: Write> ParallelLz4Writer<W> {
    pub fn new(mut out: W, sched: SchedulerConfig, smart_auto_store: bool) -> Result<Self> {
        let flg: u8 = 0x60; // Version 01, Independent blocks, no block/content checksum
        let bd: u8 = 0x70;  // 4 MB max block size
        let hc: u8 = ((xxh32_seed0(&[flg, bd]) >> 8) & 0xFF) as u8;
        out.write_all(&LZ4_MAGIC)?;
        out.write_all(&[flg, bd, hc])?;

        let threads = sched.threads.clamp(1, 32);
        let pool = sched.build_pool()?;
        Ok(Self {
            out: Some(out),
            threads,
            smart_auto_store,
            cur: Vec::with_capacity(LZ4_BLOCK_MAX_4MB),
            batch: Vec::with_capacity(threads),
            pool,
        })
    }

    fn flush_batch(&mut self) -> io::Result<()> {
        if self.batch.is_empty() {
            return Ok(());
        }
        let chunks = std::mem::take(&mut self.batch);
        let smart = self.smart_auto_store;
        let encoded: Vec<(bool, Vec<u8>)> = self.pool.install(|| {
            chunks
                .into_par_iter()
                .map(|raw| {
                    let skip = if smart && raw.len() >= 8192 {
                        let mid = raw.len() / 2;
                        shannon_entropy(&raw[mid..mid + 4096]) > 7.75
                    } else {
                        false
                    };
                    if !skip {
                        let comp = lz4_flex::block::compress(&raw);
                        if comp.len() < raw.len() {
                            return (true, comp);
                        }
                    }
                    (false, raw)
                })
                .collect()
        });

        let w = self.out.as_mut().ok_or_else(|| io::Error::other("LZ4 writer closed"))?;
        for (is_comp, data) in encoded {
            let hdr = if is_comp {
                data.len() as u32
            } else {
                UNCOMPRESSED_FLAG | (data.len() as u32)
            };
            w.write_all(&hdr.to_le_bytes())?;
            w.write_all(&data)?;
        }
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<W> {
        if !self.cur.is_empty() {
            let last = std::mem::take(&mut self.cur);
            self.batch.push(last);
        }
        self.flush_batch()?;
        let mut w = self.out.take().ok_or_else(|| io::Error::other("LZ4 writer already finished"))?;
        w.write_all(&0u32.to_le_bytes())?; // EndMark
        Ok(w)
    }
}

impl<W: Write> Write for ParallelLz4Writer<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut off = 0usize;
        while off < buf.len() {
            let take = (LZ4_BLOCK_MAX_4MB - self.cur.len()).min(buf.len() - off);
            self.cur.extend_from_slice(&buf[off..off + take]);
            off += take;
            if self.cur.len() == LZ4_BLOCK_MAX_4MB {
                let full = std::mem::replace(&mut self.cur, Vec::with_capacity(LZ4_BLOCK_MAX_4MB));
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

/// Parallel LZ4 Frame reader using zero-copy `memmap2` + Rayon batch decompression.
/// Automatically falls back to `lz4_flex::frame::FrameDecoder` for dependent or checksummed frames.
pub enum ParallelLz4Reader {
    Parallel {
        mmap: Mmap,
        blocks: Vec<(usize, usize, bool)>, // (offset, len, is_compressed)
        max_block_size: usize,
        next_block: usize,
        batch_size: usize,
        pool: rayon::ThreadPool,
        queue: std::collections::VecDeque<Vec<u8>>,
        cur: Vec<u8>,
        cur_pos: usize,
    },
    Fallback(Box<lz4_flex::frame::FrameDecoder<io::BufReader<File>>>),
}

impl ParallelLz4Reader {
    pub fn open(path: &Path, sched: SchedulerConfig) -> Result<Self> {
        let file = File::open(path)?;
        let file_len = file.metadata()?.len();
        if file_len >= 12 {
            if let Ok(mmap) = unsafe { Mmap::map(&file) } {
                if let Some((blocks, max_block_size)) = parse_independent_lz4_blocks(&mmap) {
                    if blocks.len() >= 2 {
                        let batch_size = sched.threads.clamp(1, 32);
                        let pool = sched.build_pool()?;
                        return Ok(Self::Parallel {
                            mmap,
                            blocks,
                            max_block_size,
                            next_block: 0,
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
        Ok(Self::Fallback(Box::new(lz4_flex::frame::FrameDecoder::new(
            io::BufReader::with_capacity(2 * 1024 * 1024, file2),
        ))))
    }
}

fn parse_independent_lz4_blocks(data: &[u8]) -> Option<(Vec<(usize, usize, bool)>, usize)> {
    let mut off = 0usize;
    let mut all_blocks = Vec::new();
    let mut global_max = LZ4_BLOCK_MAX_4MB;
    while off + 4 <= data.len() {
        if data[off..off + 4] != LZ4_MAGIC {
            return None;
        }
        off += 4;
        if off + 3 > data.len() {
            return None;
        }
        let flg = data[off];
        let bd = data[off + 1];
        off += 2;
        let version = (flg >> 6) & 0x03;
        let b_indep = (flg & 0x20) != 0;
        let b_checksum = (flg & 0x10) != 0;
        let c_size = (flg & 0x08) != 0;
        let c_checksum = (flg & 0x04) != 0;
        let dict_id = (flg & 0x01) != 0;
        if version != 1 || !b_indep || b_checksum {
            return None;
        }
        if c_size {
            off += 8;
        }
        if dict_id {
            off += 4;
        }
        if off >= data.len() {
            return None;
        }
        off += 1; // skip HC byte
        let max_bs = match (bd >> 4) & 0x07 {
            4 => 64 * 1024,
            5 => 256 * 1024,
            6 => 1024 * 1024,
            7 => 4 * 1024 * 1024,
            _ => return None,
        };
        global_max = global_max.max(max_bs);
        loop {
            if off + 4 > data.len() {
                return None;
            }
            let bsz = u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]]);
            off += 4;
            if bsz == 0 {
                break;
            }
            let is_uncomp = (bsz & UNCOMPRESSED_FLAG) != 0;
            let len = (bsz & !UNCOMPRESSED_FLAG) as usize;
            if off + len > data.len() {
                return None;
            }
            all_blocks.push((off, len, !is_uncomp));
            off += len;
        }
        if c_checksum {
            if off + 4 > data.len() {
                return None;
            }
            off += 4;
        }
    }
    if all_blocks.is_empty() {
        None
    } else {
        Some((all_blocks, global_max))
    }
}

impl Read for ParallelLz4Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Fallback(d) => d.read(buf),
            Self::Parallel {
                mmap,
                blocks,
                max_block_size,
                next_block,
                batch_size,
                pool,
                queue,
                cur,
                cur_pos,
            } => {
                while *cur_pos >= cur.len() {
                    if let Some(next_buf) = queue.pop_front() {
                        *cur = next_buf;
                        *cur_pos = 0;
                        break;
                    }
                    if *next_block >= blocks.len() {
                        return Ok(0);
                    }
                    let end = (*next_block + *batch_size).min(blocks.len());
                    let slice = &blocks[*next_block..end];
                    *next_block = end;
                    let max_bs = *max_block_size;
                    let decoded: Result<Vec<Vec<u8>>, io::Error> = pool.install(|| {
                        slice
                            .par_iter()
                            .map(|&(off, len, is_comp)| {
                                let raw = &mmap[off..off + len];
                                if is_comp {
                                    lz4_flex::block::decompress(raw, max_bs)
                                        .map_err(|e| io::Error::other(format!("LZ4 block error: {e}")))
                                } else {
                                    Ok(raw.to_vec())
                                }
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

pub fn compress_file_lz4_parallel(src: &Path, dst: &Path, sched: SchedulerConfig, smart: bool) -> Result<u64> {
    let mut r = io::BufReader::with_capacity(2 * 1024 * 1024, crate::engine::zip_fast::open_seq_read(src)?);
    let f = File::create(dst)?;
    let mut w = ParallelLz4Writer::new(io::BufWriter::with_capacity(2 * 1024 * 1024, f), sched, smart)?;
    io::copy(&mut r, &mut w)?;
    let mut inner = w.finish().map_err(|e| anyhow!("{e}"))?;
    inner.flush()?;
    Ok(std::fs::metadata(dst)?.len())
}
