#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};

fn read_u16_le(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
fn read_u32_le(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}
fn read_u64_le(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        b[off], b[off + 1], b[off + 2], b[off + 3],
        b[off + 4], b[off + 5], b[off + 6], b[off + 7],
    ])
}

fn is_windows_reserved_name(seg: &str) -> bool {
    let trimmed = seg.trim_end_matches(|c| c == '.' || c == ' ');
    let stem = trimmed.split('.').next().unwrap_or("").to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
            | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
            | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
    )
}

fn safe_join(root: &Path, raw: &str) -> Option<PathBuf> {
    let cleaned = raw.replace('\\', "/");
    let mut out = root.to_path_buf();
    for comp in Path::new(&cleaned).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                let sanitized = s.trim_end_matches(|c| c == '.' || c == ' ');
                if sanitized.is_empty() || s.contains(':') || s.contains('\0') || is_windows_reserved_name(sanitized) {
                    return None;
                }
                out.push(sanitized);
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}

fn extract_self_zip(data: &[u8], dest: &Path) -> Result<(usize, u64), String> {
    if data.len() < 22 {
        return Err("Archive trailer missing".to_string());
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
    let eocd = eocd_pos.ok_or_else(|| "No embedded ZIP archive found".to_string())?;
    let mut cd_size = read_u32_le(data, eocd + 12) as u64;
    let mut cd_offset = read_u32_le(data, eocd + 16) as u64;

    if eocd >= 20 && &data[eocd - 20..eocd - 16] == b"PK\x06\x07" {
        if let Ok(e64) = usize::try_from(read_u64_le(data, eocd - 12)) {
            if e64.checked_add(56).map(|end| end <= data.len()).unwrap_or(false) && &data[e64..e64 + 4] == b"PK\x06\x06" {
                cd_size = read_u64_le(data, e64 + 40);
                cd_offset = read_u64_le(data, e64 + 48);
            }
        }
    }

    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let mut pos = cd_offset as usize;
    let end = (cd_offset as usize).saturating_add(cd_size as usize).min(data.len());
    let mut files = 0usize;
    let mut total_bytes = 0u64;

    while pos.checked_add(46).map(|e| e <= end).unwrap_or(false) && &data[pos..pos + 4] == b"PK\x01\x02" {
        let method = read_u16_le(data, pos + 10);
        let expected_crc = read_u32_le(data, pos + 16);
        let mut comp_sz = read_u32_le(data, pos + 20) as u64;
        let mut uncomp_sz = read_u32_le(data, pos + 24) as u64;
        let nlen = read_u16_le(data, pos + 28) as usize;
        let elen = read_u16_le(data, pos + 30) as usize;
        let clen = read_u16_le(data, pos + 32) as usize;
        let mut local_off = read_u32_le(data, pos + 42) as u64;

        let name_s = pos + 46;
        let name_e = name_s.checked_add(nlen).ok_or_else(|| "Corrupt SFX name length".to_string())?;
        if name_e > end {
            return Err("Truncated SFX Central Directory entry".to_string());
        }
        let name = String::from_utf8_lossy(&data[name_s..name_e]).into_owned();
        let ex_s = name_e;
        let ex_e = ex_s.checked_add(elen).ok_or_else(|| "Corrupt SFX extra length".to_string())?.min(end);
        let mut ex = ex_s;
        while ex.checked_add(4).map(|x| x <= ex_e).unwrap_or(false) {
            let tag = read_u16_le(data, ex);
            let sz = read_u16_le(data, ex + 2) as usize;
            let body_e = ex.saturating_add(4).saturating_add(sz).min(ex_e);
            if tag == 0x0001 {
                let mut fp = ex + 4;
                if uncomp_sz == 0xFFFF_FFFF && fp + 8 <= body_e { uncomp_sz = read_u64_le(data, fp); fp += 8; }
                if comp_sz == 0xFFFF_FFFF && fp + 8 <= body_e { comp_sz = read_u64_le(data, fp); fp += 8; }
                if local_off == 0xFFFF_FFFF && fp + 8 <= body_e { local_off = read_u64_le(data, fp); }
            }
            ex = body_e;
        }
        pos = ex_e.saturating_add(clen);

        if name.ends_with('/') || name.ends_with('\\') {
            if let Some(d) = safe_join(dest, &name) {
                let _ = fs::create_dir_all(d);
            }
            continue;
        }
        let lo = usize::try_from(local_off).map_err(|_| format!("Invalid local offset for {name}"))?;
        let lo_hdr_end = lo.checked_add(30).ok_or_else(|| format!("Local header overflow for {name}"))?;
        if lo_hdr_end > data.len() || &data[lo..lo + 4] != b"PK\x03\x04" {
            return Err(format!("Corrupt local header for {name}"));
        }
        let ln = read_u16_le(data, lo + 26) as usize;
        let le = read_u16_le(data, lo + 28) as usize;
        let pay_s = lo_hdr_end.checked_add(ln).and_then(|v| v.checked_add(le))
            .ok_or_else(|| format!("Payload start overflow for {name}"))?;
        let csz = usize::try_from(comp_sz).map_err(|_| format!("Invalid packed size for {name}"))?;
        let pay_e = pay_s.checked_add(csz).ok_or_else(|| format!("Payload end overflow for {name}"))?;
        if pay_e > data.len() {
            return Err(format!("Truncated payload for {name}"));
        }
        let payload = &data[pay_s..pay_e];

        let Some(target) = safe_join(dest, &name) else {
            return Err(format!("Unsafe archive entry path rejected: {name}"));
        };
        if let Some(p) = target.parent() {
            let _ = fs::create_dir_all(p);
        }
        let write_res: Result<(u64, u32), String> = (|| {
            let mut out = BufWriter::with_capacity(1024 * 1024, File::create(&target).map_err(|e| e.to_string())?);
            let mut hasher = crc32fast::Hasher::new();
            let mut written = 0u64;
            let mut copy_checked = |reader: &mut dyn Read| -> Result<(), String> {
                let mut buf = [0u8; 65536];
                loop {
                    let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
                    if n == 0 {
                        break;
                    }
                    written = written.saturating_add(n as u64);
                    if written > uncomp_sz {
                        return Err(format!("Decompressed size exceeds header for {name}"));
                    }
                    hasher.update(&buf[..n]);
                    out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                }
                Ok(())
            };
            match method {
                0 => {
                    if payload.len() as u64 != uncomp_sz {
                        return Err(format!("Stored size mismatch for {name}"));
                    }
                    hasher.update(payload);
                    out.write_all(payload).map_err(|e| e.to_string())?;
                    written = payload.len() as u64;
                }
                8 => {
                    let mut dec = flate2::read::DeflateDecoder::new(payload).take(uncomp_sz.saturating_add(1));
                    copy_checked(&mut dec)?;
                }
                93 => {
                    let mut dec = zstd::stream::read::Decoder::new(payload)
                        .map_err(|e| e.to_string())?
                        .take(uncomp_sz.saturating_add(1));
                    copy_checked(&mut dec)?;
                }
                other => return Err(format!("Unsupported SFX codec {other} for {name}")),
            }
            out.flush().map_err(|e| e.to_string())?;
            if written != uncomp_sz {
                return Err(format!("Size mismatch for {name}: expected {uncomp_sz}, got {written}"));
            }
            let got_crc = hasher.finalize();
            if got_crc != expected_crc {
                return Err(format!("CRC32 mismatch for {name}: {got_crc:08X} != {expected_crc:08X}"));
            }
            Ok((written, got_crc))
        })();
        match write_res {
            Ok((written, _)) => {
                total_bytes += written;
                files += 1;
            }
            Err(e) => {
                let _ = fs::remove_file(&target);
                return Err(e);
            }
        }
    }
    Ok((files, total_bytes))
}

#[cfg(target_os = "windows")]
fn show_msg(title: &str, text: &str, is_err: bool) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK};
    let t: Vec<u16> = OsStr::new(title).encode_wide().chain(std::iter::once(0)).collect();
    let m: Vec<u16> = OsStr::new(text).encode_wide().chain(std::iter::once(0)).collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            m.as_ptr(),
            t.as_ptr(),
            MB_OK | if is_err { MB_ICONERROR } else { MB_ICONINFORMATION },
        );
    }
}

#[cfg(not(target_os = "windows"))]
fn show_msg(_title: &str, _text: &str, _is_err: bool) {}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let silent = args.iter().any(|a| a == "--silent" || a == "-y");
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            if !silent { show_msg("STORM ARCHIVATOR SFX", &e.to_string(), true); }
            std::process::exit(1);
        }
    };
    let stem = exe.file_stem().and_then(|s| s.to_str()).unwrap_or("extracted");
    let dest = if let Some(pos) = args.iter().position(|a| a == "-o" || a == "--out") {
        args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| exe.parent().unwrap_or(Path::new(".")).join(stem))
    } else {
        exe.parent().unwrap_or(Path::new(".")).join(stem)
    };

    let file = match File::open(&exe) {
        Ok(f) => f,
        Err(e) => {
            if !silent { show_msg("STORM ARCHIVATOR SFX", &e.to_string(), true); }
            std::process::exit(1);
        }
    };
    let mmap = match unsafe { memmap2::Mmap::map(&file) } {
        Ok(m) => m,
        Err(e) => {
            if !silent { show_msg("STORM ARCHIVATOR SFX", &e.to_string(), true); }
            std::process::exit(1);
        }
    };

    match extract_self_zip(&mmap, &dest) {
        Ok((files, bytes)) => {
            if !silent {
                let mb = bytes as f64 / (1024.0 * 1024.0);
                show_msg(
                    "STORM ARCHIVATOR SFX",
                    &format!("Extracted {files} files ({mb:.2} MB) to:\n{}", dest.display()),
                    false,
                );
            }
        }
        Err(e) => {
            if !silent { show_msg("STORM ARCHIVATOR SFX", &e, true); }
            std::process::exit(1);
        }
    }
}
