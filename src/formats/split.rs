use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

fn find_existing_ci(candidates: &[PathBuf]) -> Option<PathBuf> {
    for c in candidates {
        if c.exists() {
            return Some(c.clone());
        }
    }
    None
}

fn parse_part_rar(name: &str) -> Option<(&str, usize)> {
    let lower = name.to_ascii_lowercase();
    let prefix = lower.strip_suffix(".rar")?;
    let dot_part = prefix.rfind(".part")?;
    let digits = &prefix[dot_part + 5..];
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((&name[..dot_part], digits.len()))
}

fn parse_rz_volume(name: &str) -> Option<(&str, char, usize)> {
    let dot = name.rfind('.')?;
    let ext = &name[dot + 1..];
    let mut chars = ext.chars();
    let kind = chars.next()?.to_ascii_lowercase();
    if kind != 'r' && kind != 'z' {
        return None;
    }
    let rest = &ext[1..];
    if rest.len() < 2 || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((&name[..dot], kind, rest.len()))
}

fn parse_numeric_volume(name: &str) -> Option<(&str, usize)> {
    let dot = name.rfind('.')?;
    let ext = &name[dot + 1..];
    if ext.len() < 3 || !ext.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let val = ext.parse::<u32>().ok()?;
    if val >= 1 {
        Some((&name[..dot], ext.len()))
    } else {
        None
    }
}

/// Resolve all sequential split volumes starting from volume 1 (normalizing any volume
/// `.001`..`.999`, `.z01`..`.z99`/`.zip`, `.r00`..`.r99`/`.rar`, or `.part<N>.rar` case-insensitively).
pub fn resolve_split_volume_paths(any_part: &Path) -> Vec<PathBuf> {
    let parent = any_part.parent();
    let Some(fname) = any_part.file_name().and_then(|n| n.to_str()) else {
        return if any_part.exists() { vec![any_part.to_path_buf()] } else { Vec::new() };
    };
    let make_path = |file_str: String| -> PathBuf {
        match parent {
            Some(p) if !p.as_os_str().is_empty() => p.join(file_str),
            _ => PathBuf::from(file_str),
        }
    };

    let mut out = Vec::new();
    let lower = fname.to_ascii_lowercase();

    if let Some((base, hint_width)) = parse_part_rar(fname) {
        let mut width = hint_width;
        let check_w = |w: usize, idx: usize| -> Option<PathBuf> {
            let lo = make_path(format!("{base}.part{idx:0w$}.rar"));
            let hi = make_path(format!("{base}.PART{idx:0w$}.RAR"));
            let mix = make_path(format!("{base}.part{idx:0w$}.RAR"));
            find_existing_ci(&[lo, hi, mix])
        };
        if check_w(width, 1).is_none() {
            for cand_w in 1..=5 {
                if check_w(cand_w, 1).is_some() {
                    width = cand_w;
                    break;
                }
            }
        }
        for idx in 1..=9999usize {
            if let Some(p) = check_w(width, idx) {
                out.push(p);
            } else {
                break;
            }
        }
    } else if let Some((base, 'r', width)) = parse_rz_volume(fname) {
        if let Some(first) = find_existing_ci(&[
            make_path(format!("{base}.rar")),
            make_path(format!("{base}.RAR")),
        ]) {
            out.push(first);
        }
        for idx in 0..=9999usize {
            if let Some(p) = find_existing_ci(&[
                make_path(format!("{base}.r{idx:0width$}")),
                make_path(format!("{base}.R{idx:0width$}")),
            ]) {
                out.push(p);
            } else {
                break;
            }
        }
    } else if let Some((base, 'z', width)) = parse_rz_volume(fname) {
        for idx in 1..=9999usize {
            if let Some(p) = find_existing_ci(&[
                make_path(format!("{base}.z{idx:0width$}")),
                make_path(format!("{base}.Z{idx:0width$}")),
            ]) {
                out.push(p);
            } else {
                break;
            }
        }
        if let Some(last) = find_existing_ci(&[
            make_path(format!("{base}.zip")),
            make_path(format!("{base}.ZIP")),
        ]) {
            out.push(last);
        }
    } else if let Some(base_len) = lower.strip_suffix(".rar").map(|s| s.len()) {
        let base = &fname[..base_len];
        if let Some(first) = find_existing_ci(&[
            make_path(format!("{base}.rar")),
            make_path(format!("{base}.RAR")),
        ]) {
            out.push(first);
        }
        for idx in 0..=9999usize {
            if let Some(p) = find_existing_ci(&[
                make_path(format!("{base}.r{idx:02}")),
                make_path(format!("{base}.R{idx:02}")),
            ]) {
                out.push(p);
            } else {
                break;
            }
        }
    } else if let Some(base_len) = lower.strip_suffix(".zip").map(|s| s.len()) {
        let base = &fname[..base_len];
        for idx in 1..=9999usize {
            if let Some(p) = find_existing_ci(&[
                make_path(format!("{base}.z{idx:02}")),
                make_path(format!("{base}.Z{idx:02}")),
            ]) {
                out.push(p);
            } else {
                break;
            }
        }
        if let Some(last) = find_existing_ci(&[
            make_path(format!("{base}.zip")),
            make_path(format!("{base}.ZIP")),
        ]) {
            out.push(last);
        }
    } else if let Some((base, width)) = parse_numeric_volume(fname) {
        for idx in 1..=9999usize {
            let cand = make_path(format!("{base}.{idx:0width$}"));
            if cand.exists() {
                out.push(cand);
            } else {
                break;
            }
        }
    }

    if out.is_empty() && any_part.exists() {
        out.push(any_part.to_path_buf());
    }
    out
}

/// Virtual transparent reader concatenating `.001`, `.z01`/`.zip`, `.r00`/`.rar`,
/// or `.part<N>.rar` split volumes with zero temporary file duplication.
pub struct SplitReader {
    parts: Vec<(PathBuf, u64)>, // (path, cumulative_end_offset)
    total_len: u64,
    pos: u64,
    cur_idx: usize,
    cur_file: Option<File>,
}

impl SplitReader {
    pub fn open(first_part: &Path) -> io::Result<Self> {
        let paths = resolve_split_volume_paths(first_part);
        let mut parts = Vec::new();
        let mut total = 0u64;
        for candidate in paths {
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
    resolve_split_volume_paths(first_part).len().max(1)
}
