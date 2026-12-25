use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Virtual transparent reader concatenating `.001`, `.002`, ..., `.NNN` split volumes
/// with zero temporary file duplication.
pub struct SplitReader {
    parts: Vec<(PathBuf, u64)>, // (path, cumulative_end_offset)
    total_len: u64,
    pos: u64,
    cur_idx: usize,
    cur_file: Option<File>,
}

impl SplitReader {
    pub fn open(first_part: &Path) -> io::Result<Self> {
        let name = first_part.to_string_lossy().to_string();
        let base = name
            .strip_suffix(".001")
            .or_else(|| name.strip_suffix(".z01"))
            .unwrap_or(&name);

        let mut parts = Vec::new();
        let mut total = 0u64;
        for idx in 1..=9999usize {
            let candidate = PathBuf::from(format!("{base}.{idx:03}"));
            if !candidate.exists() {
                break;
            }
            let len = fs::metadata(&candidate)?.len();
            total += len;
            parts.push((candidate, total));
        }

        if parts.is_empty() {
            let len = fs::metadata(first_part)?.len();
            total = len;
            parts.push((first_part.to_path_buf(), len));
        }

        let first_f = File::open(&parts[0].0)?;
        Ok(Self {
            parts,
            total_len: total,
            pos: 0,
            cur_idx: 0,
            cur_file: Some(first_f),
        })
    }

    pub fn volume_count(&self) -> usize {
        self.parts.len()
    }

    pub fn total_len(&self) -> u64 {
        self.total_len
    }

    fn seek_to_part_for_pos(&mut self) -> io::Result<usize> {
        let target_idx = self
            .parts
            .iter()
            .position(|(_, end)| self.pos < *end)
            .unwrap_or_else(|| self.parts.len().saturating_sub(1));
        if target_idx != self.cur_idx || self.cur_file.is_none() {
            self.cur_file = Some(File::open(&self.parts[target_idx].0)?);
            self.cur_idx = target_idx;
        }
        let part_start = if target_idx == 0 {
            0
        } else {
            self.parts[target_idx - 1].1
        };
        let local_off = self.pos.saturating_sub(part_start);
        if let Some(ref mut f) = self.cur_file {
            f.seek(SeekFrom::Start(local_off))?;
        }
        Ok(target_idx)
    }
}

impl Read for SplitReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.total_len || buf.is_empty() {
            return Ok(0);
        }
        let idx = self.seek_to_part_for_pos()?;
        let n = self.cur_file.as_mut().unwrap().read(buf)?;
        if n == 0 && idx + 1 < self.parts.len() {
            self.cur_idx = idx + 1;
            self.cur_file = Some(File::open(&self.parts[self.cur_idx].0)?);
            let n2 = self.cur_file.as_mut().unwrap().read(buf)?;
            self.pos += n2 as u64;
            return Ok(n2);
        }
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for SplitReader {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let next = match style {
            SeekFrom::Start(o) => o as i128,
            SeekFrom::Current(d) => self.pos as i128 + d as i128,
            SeekFrom::End(d) => self.total_len as i128 + d as i128,
        };
        if next < 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Negative seek"));
        }
        self.pos = (next as u64).min(self.total_len);
        self.seek_to_part_for_pos()?;
        Ok(self.pos)
    }
}

pub fn count_volumes(first_part: &Path) -> usize {
    let name = first_part.to_string_lossy().to_string();
    let Some(base) = name.strip_suffix(".001") else { return 1 };
    let mut n = 0usize;
    for idx in 1..=9999usize {
        if PathBuf::from(format!("{base}.{idx:03}")).exists() {
            n += 1;
        } else {
            break;
        }
    }
    n.max(1)
}
