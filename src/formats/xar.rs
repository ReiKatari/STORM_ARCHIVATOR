use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use anyhow::{anyhow, Result};

use crate::engine::security::{normalize_archive_name, safe_join_extract};
use crate::models::{ArchiveEntry, ArchiveInfo};

const BUF_SZ: usize = 1024 * 1024;

#[derive(Clone)]
struct XarFileEntry {
    path: String,
    is_dir: bool,
    offset: u64,
    length: u64,
    size: u64,
    encoding: String,
}

fn read_xar_toc(path: &Path) -> Result<(u64, String)> {
    const MAX_XAR_TOC_COMP: u64 = 16 * 1024 * 1024;
    const MAX_XAR_TOC_XML: u64 = 32 * 1024 * 1024;
    let mut f = File::open(path)?;
    let file_len = f.metadata()?.len();
    let mut hdr = [0u8; 28];
    f.read_exact(&mut hdr)?;
    if &hdr[0..4] != b"xar!" {
        return Err(anyhow!("Invalid XAR magic"));
    }
    let hdr_sz = u16::from_be_bytes([hdr[4], hdr[5]]) as u64;
    let toc_comp = u64::from_be_bytes([hdr[8], hdr[9], hdr[10], hdr[11], hdr[12], hdr[13], hdr[14], hdr[15]]);
    let heap_offset = hdr_sz.checked_add(toc_comp).ok_or_else(|| anyhow!("XAR TOC overflow"))?;
    if hdr_sz < 28 || toc_comp == 0 || toc_comp > MAX_XAR_TOC_COMP || heap_offset > file_len {
        return Err(anyhow!("Invalid or oversized XAR TOC ({toc_comp} bytes)"));
    }
    f.seek(SeekFrom::Start(hdr_sz))?;
    let mut toc_buf = vec![0u8; toc_comp as usize];
    f.read_exact(&mut toc_buf)?;
    let mut xml = String::new();
    let mut dec = flate2::read::ZlibDecoder::new(&toc_buf[..]).take(MAX_XAR_TOC_XML + 1);
    dec.read_to_string(&mut xml)?;
    if xml.len() as u64 > MAX_XAR_TOC_XML {
        return Err(anyhow!("XAR XML TOC exceeds 32 MB safety cap"));
    }
    Ok((heap_offset, xml))
}

fn extract_tag_text(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let s = block.find(&open)? + open.len();
    let e = block[s..].find(&close)? + s;
    Some(block[s..e].trim().to_string())
}

fn parse_xar_xml(xml: &str) -> Vec<XarFileEntry> {
    let mut out = Vec::new();
    let mut stack: Vec<(String, bool, Option<u64>, Option<u64>, Option<u64>, String)> = Vec::new();
    let mut in_data = false;
    let mut pos = 0usize;
    let bytes = xml.as_bytes();

    while pos < bytes.len() {
        let Some(rel_lt) = xml[pos..].find('<') else { break };
        let lt = pos + rel_lt;
        let Some(rel_gt) = xml[lt..].find('>') else { break };
        let gt = lt + rel_gt;
        let tag_raw = xml[lt + 1..gt].trim();
        let next_pos = gt + 1;

        if tag_raw.starts_with("file ") || tag_raw == "file" {
            stack.push((String::new(), false, None, None, None, String::new()));
        } else if tag_raw == "/file" {
            if let Some((name, is_dir, off, len, sz, enc)) = stack.pop() {
                if !name.is_empty() {
                    let prefix = stack
                        .iter()
                        .filter(|s| !s.0.is_empty())
                        .map(|s| s.0.as_str())
                        .collect::<Vec<_>>()
                        .join("/");
                    let full = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
                    let norm = normalize_archive_name(&full);
                    if !norm.is_empty() {
                        out.push(XarFileEntry {
                            path: norm,
                            is_dir,
                            offset: off.unwrap_or(0),
                            length: len.unwrap_or(0),
                            size: sz.unwrap_or(len.unwrap_or(0)),
                            encoding: enc,
                        });
                    }
                }
            }
        } else if tag_raw == "data" || tag_raw.starts_with("data ") {
            in_data = true;
        } else if tag_raw == "/data" {
            in_data = false;
        } else if let Some(top) = stack.last_mut() {
            if tag_raw == "name" {
                if let Some(end_rel) = xml[next_pos..].find("</name>") {
                    if top.0.is_empty() {
                        top.0 = xml[next_pos..next_pos + end_rel].trim().to_string();
                    }
                }
            } else if tag_raw == "type" {
                if let Some(end_rel) = xml[next_pos..].find("</type>") {
                    let ty = xml[next_pos..next_pos + end_rel].trim();
                    if ty == "directory" { top.1 = true; }
                }
            } else if in_data && tag_raw == "offset" {
                if let Some(end_rel) = xml[next_pos..].find("</offset>") {
                    top.2 = xml[next_pos..next_pos + end_rel].trim().parse().ok();
                }
            } else if in_data && tag_raw == "length" {
                if let Some(end_rel) = xml[next_pos..].find("</length>") {
                    top.3 = xml[next_pos..next_pos + end_rel].trim().parse().ok();
                }
            } else if in_data && tag_raw == "size" {
                if let Some(end_rel) = xml[next_pos..].find("</size>") {
                    top.4 = xml[next_pos..next_pos + end_rel].trim().parse().ok();
                }
            } else if in_data && tag_raw.starts_with("encoding") {
                if let Some(s) = tag_raw.find("style=\"") {
                    let rest = &tag_raw[s + 7..];
                    if let Some(e) = rest.find('"') {
                        top.5 = rest[..e].to_string();
                    }
                }
            }
        }
        pos = next_pos;
    }

    // Fallback flat regex if XML had unusual formatting
    if out.is_empty() {
        let mut cursor = 0usize;
        while let Some(s) = xml[cursor..].find("<file") {
            let start = cursor + s;
            let Some(e) = xml[start..].find("</file>") else { break };
            let block = &xml[start..start + e];
            if let Some(name) = extract_tag_text(block, "name") {
                let norm = normalize_archive_name(&name);
                if !norm.is_empty() {
                    out.push(XarFileEntry {
                        path: norm,
                        is_dir: extract_tag_text(block, "type").as_deref() == Some("directory"),
                        offset: extract_tag_text(block, "offset").and_then(|v| v.parse().ok()).unwrap_or(0),
                        length: extract_tag_text(block, "length").and_then(|v| v.parse().ok()).unwrap_or(0),
                        size: extract_tag_text(block, "size").and_then(|v| v.parse().ok()).unwrap_or(0),
                        encoding: String::new(),
                    });
                }
            }
            cursor = start + e + 7;
        }
    }
    out
}

pub fn list_xar(path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let (_heap_off, xml) = read_xar_toc(path)?;
    let parsed = parse_xar_xml(&xml);
    let mut total_u = 0u64;
    let mut total_p = 0u64;
    let mut fc = 0usize;
    let mut dc = 0usize;

    let entries: Vec<ArchiveEntry> = parsed
        .into_iter()
        .enumerate()
        .map(|(idx, it)| {
            if it.is_dir { dc += 1; } else { fc += 1; total_u += it.size; total_p += it.length; }
            let short = it.path.rsplit('/').next().unwrap_or(&it.path).to_string();
            let method = if it.encoding.contains("gzip") || it.encoding.contains("zlib") {
                "XAR/Zlib"
            } else if it.encoding.contains("bzip2") {
                "XAR/BZip2"
            } else if it.encoding.contains("lzma") || it.encoding.contains("xz") {
                "XAR/LZMA"
            } else {
                "XAR"
            };
            ArchiveEntry {
                index: idx,
                path: it.path,
                raw_name_b64: String::new(),
                name: short,
                is_dir: it.is_dir,
                size: it.size,
                packed_size: it.length,
                ratio: if it.size > 0 { it.length as f64 / it.size as f64 * 100.0 } else { 0.0 },
                method: method.to_string(),
                modified: String::new(),
                crc32: 0,
                encrypted: false,
                comment: String::new(),
                attributes: 0,
            }
        })
        .collect();
    let count = entries.len();
    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: "xar".to_string(),
        format_display: "XAR / PKG".to_string(),
        file_size,
        total_uncompressed: total_u,
        total_packed: if total_p > 0 { total_p } else { file_size },
        ratio: if total_u > 0 { total_p as f64 / total_u as f64 * 100.0 } else { 100.0 },
        entry_count: count,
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
    })
}

/// Extract real XAR payloads (raw, zlib, bzip2, lzma). Returns Err if an unsupported codec
/// is encountered so callers can cleanly fall back to the external 7z.exe bridge.
pub fn extract_xar_raw_toc(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    let (heap_off, xml) = read_xar_toc(path)?;
    let parsed = parse_xar_xml(&xml);
    if parsed.is_empty() {
        return Err(anyhow!("XAR TOC contained no extractable entries"));
    }

    fs::create_dir_all(dest)?;
    let mut f = File::open(path)?;
    let file_len = f.metadata()?.len();
    let mut files = 0usize;
    let mut bytes = 0u64;

    for it in parsed {
        let Some(target) = safe_join_extract(dest, &it.path) else { continue };
        if it.is_dir {
            let _ = fs::create_dir_all(&target);
            continue;
        }
        if it.length == 0 && it.size > 0 {
            return Err(anyhow!("XAR entry {} missing heap offset/length", it.path));
        }
        let start = heap_off
            .checked_add(it.offset)
            .ok_or_else(|| anyhow!("XAR entry {} offset overflow", it.path))?;
        let end = start
            .checked_add(it.length)
            .ok_or_else(|| anyhow!("XAR entry {} end overflow", it.path))?;
        if end > file_len {
            return Err(anyhow!("XAR entry {} exceeds file bounds", it.path));
        }
        if let Some(p) = target.parent() { fs::create_dir_all(p)?; }
        f.seek(SeekFrom::Start(start))?;
        let mut src = (&mut f).take(it.length);
        let mut out = BufWriter::with_capacity(BUF_SZ, File::create(&target)?);
        let enc = it.encoding.to_ascii_lowercase();
        let max_out = if it.size > 0 {
            it.size
        } else {
            it.length.saturating_mul(64).max(16 * 1024 * 1024).min(4 * 1024 * 1024 * 1024)
        };
        let written = if enc.is_empty() || enc.contains("octet-stream") {
            std::io::copy(&mut src, &mut out)?
        } else if enc.contains("gzip") || enc.contains("zlib") {
            let mut dec = flate2::read::ZlibDecoder::new(src).take(max_out.saturating_add(1));
            let n = std::io::copy(&mut dec, &mut out)?;
            if n > max_out {
                let _ = fs::remove_file(&target);
                return Err(anyhow!("XAR entry {} exceeded declared size (Zip-Bomb guard)", it.path));
            }
            n
        } else if enc.contains("bzip2") {
            let mut dec = bzip2::read::BzDecoder::new(src).take(max_out.saturating_add(1));
            let n = std::io::copy(&mut dec, &mut out)?;
            if n > max_out {
                let _ = fs::remove_file(&target);
                return Err(anyhow!("XAR entry {} exceeded declared size (Zip-Bomb guard)", it.path));
            }
            n
        } else if enc.contains("lzma") || enc.contains("xz") {
            let mut dec = xz2::read::XzDecoder::new(src).take(max_out.saturating_add(1));
            let n = std::io::copy(&mut dec, &mut out)?;
            if n > max_out {
                let _ = fs::remove_file(&target);
                return Err(anyhow!("XAR entry {} exceeded declared size (Zip-Bomb guard)", it.path));
            }
            n
        } else {
            return Err(anyhow!("Unsupported XAR encoding '{enc}' for {}", it.path));
        };
        out.flush()?;
        files += 1;
        bytes += written;
    }

    if files == 0 {
        return Err(anyhow!("XAR extraction produced zero files"));
    }
    Ok((files, bytes))
}
