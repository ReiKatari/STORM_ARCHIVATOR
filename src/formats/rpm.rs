use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::{anyhow, Result};

use crate::formats::cpio;
use crate::models::ArchiveInfo;

/// Locate compressed CPIO payload offset inside an RPM package.
fn find_rpm_payload_offset(r: &mut BufReader<File>) -> Result<(u64, &'static str)> {
    let mut lead = [0u8; 96];
    r.read_exact(&mut lead)?;
    if &lead[0..4] != [0xED, 0xAB, 0xEE, 0xDB] {
        return Err(anyhow!("Invalid RPM signature"));
    }

    // Skip signature header (16-byte header + index entries + store, padded to 8 bytes)
    skip_rpm_header(r, true)?;
    // Skip main header (no 8-byte pad after main header)
    skip_rpm_header(r, false)?;

    let pos = r.stream_position()?;
    let mut magic = [0u8; 6];
    let n = r.read(&mut magic)?;
    r.seek(SeekFrom::Start(pos))?;

    let kind = if n >= 4 && &magic[0..4] == [0x28, 0xB5, 0x2F, 0xFD] {
        "zst"
    } else if n >= 6 && &magic[0..6] == [0xFD, 0x37, 0x7A, 0x58, 0x5A, 0x00] {
        "xz"
    } else if n >= 2 && magic[0] == 0x1F && magic[1] == 0x8B {
        "gz"
    } else if n >= 3 && &magic[0..3] == b"BZh" {
        "bz2"
    } else {
        "raw"
    };
    Ok((pos, kind))
}

fn skip_rpm_header(r: &mut BufReader<File>, align8: bool) -> Result<()> {
    let mut hdr = [0u8; 16];
    r.read_exact(&mut hdr)?;
    if &hdr[0..3] != [0x8E, 0xAD, 0xE8] {
        return Err(anyhow!("Invalid RPM header magic"));
    }
    let nindex = u32::from_be_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as u64;
    let hsize = u32::from_be_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]) as u64;
    let mut skip = nindex * 16 + hsize;
    if align8 {
        let rem = skip % 8;
        if rem != 0 {
            skip += 8 - rem;
        }
    }
    r.seek(SeekFrom::Current(skip as i64))?;
    Ok(())
}

pub fn list_rpm(path: &Path) -> Result<ArchiveInfo> {
    let file_size = std::fs::metadata(path)?.len();
    let mut r = BufReader::new(File::open(path)?);
    let (_off, kind) = find_rpm_payload_offset(&mut r)?;
    let mut info = match kind {
        "zst" => {
            let mut dec = zstd::stream::read::Decoder::new(r)?;
            let mut data = Vec::new();
            dec.read_to_end(&mut data)?;
            let entries = cpio::read_cpio_entries_meta(&mut std::io::Cursor::new(data))?;
            build_info(path, file_size, entries, "RPM (Zstd+CPIO)")
        }
        "xz" => {
            let mut dec = xz2::read::XzDecoder::new(r);
            let mut data = Vec::new();
            dec.read_to_end(&mut data)?;
            let entries = cpio::read_cpio_entries_meta(&mut std::io::Cursor::new(data))?;
            build_info(path, file_size, entries, "RPM (XZ+CPIO)")
        }
        "gz" => {
            let mut dec = flate2::read::GzDecoder::new(r);
            let mut data = Vec::new();
            dec.read_to_end(&mut data)?;
            let entries = cpio::read_cpio_entries_meta(&mut std::io::Cursor::new(data))?;
            build_info(path, file_size, entries, "RPM (GZ+CPIO)")
        }
        "bz2" => {
            let mut dec = bzip2::read::BzDecoder::new(r);
            let mut data = Vec::new();
            dec.read_to_end(&mut data)?;
            let entries = cpio::read_cpio_entries_meta(&mut std::io::Cursor::new(data))?;
            build_info(path, file_size, entries, "RPM (BZ2+CPIO)")
        }
        _ => {
            let entries = cpio::read_cpio_entries_meta(&mut r)?;
            build_info(path, file_size, entries, "RPM (CPIO)")
        }
    };
    info.format = "rpm".to_string();
    Ok(info)
}

pub fn extract_rpm(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    let mut r = BufReader::new(File::open(path)?);
    let (_off, kind) = find_rpm_payload_offset(&mut r)?;
    match kind {
        "zst" => {
            let mut dec = zstd::stream::read::Decoder::new(r)?;
            cpio::extract_cpio_stream(&mut dec, dest)
        }
        "xz" => {
            let mut dec = xz2::read::XzDecoder::new(r);
            cpio::extract_cpio_stream(&mut dec, dest)
        }
        "gz" => {
            let mut dec = flate2::read::GzDecoder::new(r);
            cpio::extract_cpio_stream(&mut dec, dest)
        }
        "bz2" => {
            let mut dec = bzip2::read::BzDecoder::new(r);
            cpio::extract_cpio_stream(&mut dec, dest)
        }
        _ => cpio::extract_cpio_stream(&mut r, dest),
    }
}

fn build_info(path: &Path, file_size: u64, entries: Vec<crate::models::ArchiveEntry>, disp: &str) -> ArchiveInfo {
    let total_uncomp: u64 = entries.iter().map(|e| e.size).sum();
    let fc = entries.iter().filter(|e| !e.is_dir).count();
    let dc = entries.iter().filter(|e| e.is_dir).count();
    ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: "rpm".to_string(),
        format_display: disp.to_string(),
        file_size,
        total_uncompressed: total_uncomp,
        total_packed: file_size,
        ratio: if total_uncomp > 0 { file_size as f64 / total_uncomp as f64 * 100.0 } else { 0.0 },
        entry_count: entries.len(),
        file_count: fc,
        dir_count: dc,
        comment: String::new(),
        is_encrypted: false,
        is_split: false,
        volume_count: 1,
        supports_write: false,
        encoding_used: "utf-8".to_string(),
        entries,
        load_ms: 0.0,
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
    }
}
