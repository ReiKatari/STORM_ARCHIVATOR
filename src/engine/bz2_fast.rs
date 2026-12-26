use std::io::{self, Write};

use anyhow::Result;
use rayon::prelude::*;

use crate::engine::scheduler::SchedulerConfig;

const BZ2_BLOCK_SIZE: usize = 900 * 1024;

/// Parallel BZip2 writer emitting valid concatenated `.bz2` streams (100% pbzip2 / MultiBzDecoder compatible).
pub struct ParallelBz2Writer<W: Write> {
    out: Option<W>,
    level: bzip2::Compression,
    threads: usize,
    cur: Vec<u8>,
    batch: Vec<Vec<u8>>,
    pool: rayon::ThreadPool,
}

impl<W: Write> ParallelBz2Writer<W> {
    pub fn new(out: W, level: u32, sched: SchedulerConfig) -> Result<Self> {
        let threads = sched.threads.clamp(1, 32);
        let pool = sched.build_pool()?;
        let bz_lvl = match level {
            0 | 1 => 1,
            2 => 3,
            3 => 5,
            4 => 7,
            _ => 9,
        };
        Ok(Self {
            out: Some(out),
            level: bzip2::Compression::new(bz_lvl),
            threads,
            cur: Vec::with_capacity(BZ2_BLOCK_SIZE),
            batch: Vec::with_capacity(threads),
            pool,
        })
    }

    fn flush_batch(&mut self) -> io::Result<()> {
        if self.batch.is_empty() {
            return Ok(());
        }
        let chunks = std::mem::take(&mut self.batch);
        let lvl = self.level;
        let encoded: Result<Vec<Vec<u8>>, io::Error> = self.pool.install(|| {
            chunks
                .into_par_iter()
                .map(|raw| {
                    let mut enc = bzip2::write::BzEncoder::new(Vec::with_capacity(raw.len() / 2), lvl);
                    enc.write_all(&raw)?;
                    enc.finish()
                })
                .collect()
        });
        let w = self.out.as_mut().ok_or_else(|| io::Error::other("BZ2 writer closed"))?;
        for stream in encoded? {
            w.write_all(&stream)?;
        }
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<W> {
        if !self.cur.is_empty() {
            let last = std::mem::take(&mut self.cur);
            self.batch.push(last);
        }
        self.flush_batch()?;
        self.out.take().ok_or_else(|| io::Error::other("BZ2 writer already finished"))
    }
}

impl<W: Write> Write for ParallelBz2Writer<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut off = 0usize;
        while off < buf.len() {
            let take = (BZ2_BLOCK_SIZE - self.cur.len()).min(buf.len() - off);
            self.cur.extend_from_slice(&buf[off..off + take]);
            off += take;
            if self.cur.len() == BZ2_BLOCK_SIZE {
                let full = std::mem::replace(&mut self.cur, Vec::with_capacity(BZ2_BLOCK_SIZE));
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
