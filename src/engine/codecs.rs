use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{anyhow, Result};
use flate2::read::GzDecoder;
use rayon::prelude::*;

use crate::engine::entropy::{detect_format, should_auto_store_file, ArchiveFormat};
use crate::engine::scheduler::SchedulerConfig;
use crate::engine::security::{
    normalize_archive_name, safe_join_extract, smart_extract_target, strip_archive_extensions,
};
use crate::engine::zip_fast::{
    collect_sources, dos_to_iso, extract_zip, extract_zip_entry_bytes, list_zip, open_seq_read, pack_zip,
    test_zip, NoopProgress, ProgressSink,
};
use crate::formats::{arch, arj, containers, cpio, iso9660, rpm, split, text_enc, xar};
use crate::models::{ArchiveEntry, ArchiveInfo, ExtractOptions, PackOptions, PreviewPayload};
use crate::storage::{detect_external_7zip, detect_external_winrar};

const BUF_SZ: usize = 2 * 1024 * 1024;

#[cfg(target_os = "windows")]
fn hide_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
}
#[cfg(not(target_os = "windows"))]
fn hide_window(_cmd: &mut Command) {}

/// List entries of ANY supported archive format (45+ extensions).
pub fn list_archive(path: &Path, encoding_override: Option<&str>, password: &str) -> Result<ArchiveInfo> {
    if !path.exists() {
        return Err(anyhow!("Archive not found: {}", path.display()));
    }
    let t0 = Instant::now();
    let fmt = detect_format(path);
    let mut info = match fmt {
        ArchiveFormat::Zip => list_zip(path, encoding_override)?,
        ArchiveFormat::SevenZ => list_7z(path, password)?,
        ArchiveFormat::Rar => list_rar(path, password)?,
        ArchiveFormat::Tar => list_tar_stream(path, File::open(path)?, "tar", "TAR")?,
        ArchiveFormat::TarZst => list_tar_stream(path, zstd::stream::read::Decoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?))?, "tar.zst", "TAR.ZST")?,
        ArchiveFormat::TarGz => list_tar_stream(path, GzDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?)), "tar.gz", "TAR.GZ")?,
        ArchiveFormat::TarXz => list_tar_stream(path, xz2::read::XzDecoder::new_multi_decoder(BufReader::with_capacity(BUF_SZ, File::open(path)?)), "tar.xz", "TAR.XZ")?,
        ArchiveFormat::TarBz2 => list_tar_stream(path, bzip2::read::MultiBzDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?)), "tar.bz2", "TAR.BZ2")?,
        ArchiveFormat::TarLz4 => list_tar_stream(path, lz4_flex::frame::FrameDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?)), "tar.lz4", "TAR.LZ4")?,
        ArchiveFormat::TarBr => list_tar_stream(path, brotli::Decompressor::new(BufReader::with_capacity(BUF_SZ, File::open(path)?), 65536), "tar.br", "TAR.BR")?,
        ArchiveFormat::TarLzma | ArchiveFormat::TarLz => list_tar_stream(path, xz2::read::XzDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?)), "tar.lzma", "TAR.LZMA")?,
        ArchiveFormat::TarZ => list_single_stream(path, fmt)?,
        ArchiveFormat::TarSnappy => list_tar_stream(path, snap::read::FrameDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?)), "tar.sz", "TAR.SZ")?,
        ArchiveFormat::Zst | ArchiveFormat::Gz | ArchiveFormat::Xz | ArchiveFormat::Bz2
        | ArchiveFormat::Lz4 | ArchiveFormat::Br | ArchiveFormat::Lzma | ArchiveFormat::Snappy
        | ArchiveFormat::UnixZ | ArchiveFormat::Lzip => list_single_stream(path, fmt)?,
        ArchiveFormat::Cab => list_cab(path)?,
        ArchiveFormat::Ar => list_ar(path, false)?,
        ArchiveFormat::Deb => list_ar(path, true)?,
        ArchiveFormat::Rpm => rpm::list_rpm(path)?,
        ArchiveFormat::Cpio => cpio::list_cpio(path)?,
        ArchiveFormat::Iso => iso9660::list_iso(path)?,
        ArchiveFormat::Cfb => list_cfb(path)?,
        ArchiveFormat::Lha => list_lha(path)?,
        ArchiveFormat::Arj => arj::list_arj(path)?,
        ArchiveFormat::Xar => xar::list_xar(path)?,
        ArchiveFormat::ArchLtar => arch::list_ltar(path)?,
        ArchiveFormat::SeaArc => arch::list_sea_arc(path)?,
        ArchiveFormat::FreeArc => arch::list_freearc(path)
            .or_else(|_| arch::list_sea_arc(path))
            .or_else(|_| list_via_external_7z(path, fmt, password))?,
        ArchiveFormat::Asar => containers::list_asar(path)?,
        ArchiveFormat::Vpk => containers::list_vpk(path)?,
        ArchiveFormat::Pak => containers::list_pak(path)?,
        ArchiveFormat::Wad => containers::list_wad(path)?,
        ArchiveFormat::Bsa => containers::list_bsa(path)?,
        ArchiveFormat::Phar => containers::list_phar(path)
            .or_else(|_| list_zip(path, encoding_override))?,
        ArchiveFormat::UuEncoded => text_enc::list_uue(path)?,
        ArchiveFormat::SplitVolume => list_split(path)?,
        ArchiveFormat::Wim | ArchiveFormat::Chm | ArchiveFormat::Dmg | ArchiveFormat::SquashFs
        | ArchiveFormat::Zpaq | ArchiveFormat::SevenZBridge => {
            list_via_external_7z(path, fmt, password)?
        }
        ArchiveFormat::Unknown => list_via_external_7z(path, fmt, password)
            .or_else(|_| list_zip(path, encoding_override))?,
    };
    info.load_ms = t0.elapsed().as_secs_f64() * 1000.0;
    Ok(info)
}

/// Extract ANY supported archive format.
pub fn extract_archive(opts: &ExtractOptions, progress: Arc<dyn ProgressSink>) -> Result<(usize, u64)> {
    let arch_path = PathBuf::from(&opts.archive_path);
    if !arch_path.exists() {
        return Err(anyhow!("Archive not found: {}", arch_path.display()));
    }
    let fmt = detect_format(&arch_path);
    let base_dest = PathBuf::from(&opts.dest_dir);

    let res = match fmt {
        ArchiveFormat::Zip => extract_zip(opts, progress),
        ArchiveFormat::SevenZ => extract_7z(opts, progress),
        ArchiveFormat::Rar => extract_rar(opts, progress),
        ArchiveFormat::Tar => extract_tar_stream(&arch_path, File::open(&arch_path)?, opts, progress),
        ArchiveFormat::TarZst => extract_tar_stream(&arch_path, zstd::stream::read::Decoder::new(BufReader::with_capacity(BUF_SZ, File::open(&arch_path)?))?, opts, progress),
        ArchiveFormat::TarGz => extract_tar_stream(&arch_path, GzDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(&arch_path)?)), opts, progress),
        ArchiveFormat::TarXz => extract_tar_stream(&arch_path, xz2::read::XzDecoder::new_multi_decoder(BufReader::with_capacity(BUF_SZ, File::open(&arch_path)?)), opts, progress),
        ArchiveFormat::TarBz2 => extract_tar_stream(&arch_path, bzip2::read::MultiBzDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(&arch_path)?)), opts, progress),
        ArchiveFormat::TarLz4 => extract_tar_stream(&arch_path, lz4_flex::frame::FrameDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(&arch_path)?)), opts, progress),
        ArchiveFormat::TarBr => extract_tar_stream(&arch_path, brotli::Decompressor::new(BufReader::with_capacity(BUF_SZ, File::open(&arch_path)?), 65536), opts, progress),
        ArchiveFormat::TarLzma | ArchiveFormat::TarLz => extract_tar_stream(&arch_path, xz2::read::XzDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(&arch_path)?)), opts, progress),
        ArchiveFormat::TarZ => extract_via_external_7z(&arch_path, &base_dest, &opts.password),
        ArchiveFormat::TarSnappy => extract_tar_stream(&arch_path, snap::read::FrameDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(&arch_path)?)), opts, progress),
        ArchiveFormat::Zst | ArchiveFormat::Gz | ArchiveFormat::Xz | ArchiveFormat::Bz2
        | ArchiveFormat::Lz4 | ArchiveFormat::Br | ArchiveFormat::Lzma | ArchiveFormat::Snappy
        | ArchiveFormat::UnixZ | ArchiveFormat::Lzip => extract_single_stream(&arch_path, &base_dest, fmt, progress),
        ArchiveFormat::Cab => extract_cab(&arch_path, &base_dest, opts, progress),
        ArchiveFormat::Ar => extract_ar(&arch_path, &base_dest),
        ArchiveFormat::Deb => extract_deb(&arch_path, &base_dest),
        ArchiveFormat::Rpm => rpm::extract_rpm(&arch_path, &base_dest),
        ArchiveFormat::Cpio => cpio::extract_cpio(&arch_path, &base_dest),
        ArchiveFormat::Iso => iso9660::extract_iso(&arch_path, &base_dest),
        ArchiveFormat::Cfb => extract_cfb(&arch_path, &base_dest),
        ArchiveFormat::Lha => extract_lha(&arch_path, &base_dest),
        ArchiveFormat::Arj => arj::extract_arj(&arch_path, &base_dest)
            .or_else(|_| extract_via_external_7z(&arch_path, &base_dest, &opts.password)),
        ArchiveFormat::Xar => xar::extract_xar_raw_toc(&arch_path, &base_dest)
            .or_else(|_| extract_via_external_7z(&arch_path, &base_dest, &opts.password)),
        ArchiveFormat::ArchLtar => arch::extract_ltar(&arch_path, &base_dest),
        ArchiveFormat::SeaArc => arch::extract_sea_arc(&arch_path, &base_dest)
            .or_else(|_| arch::extract_freearc(&arch_path, &base_dest, &opts.password)),
        ArchiveFormat::FreeArc => arch::extract_freearc(&arch_path, &base_dest, &opts.password)
            .or_else(|_| arch::extract_sea_arc(&arch_path, &base_dest))
            .or_else(|_| extract_via_external_7z(&arch_path, &base_dest, &opts.password)),
        ArchiveFormat::Asar => containers::extract_asar(&arch_path, &base_dest),
        ArchiveFormat::Vpk => containers::extract_vpk(&arch_path, &base_dest),
        ArchiveFormat::Pak => containers::extract_pak(&arch_path, &base_dest),
        ArchiveFormat::Wad => containers::extract_wad(&arch_path, &base_dest),
        ArchiveFormat::Bsa => containers::extract_bsa(&arch_path, &base_dest),
        ArchiveFormat::Phar => containers::extract_phar(&arch_path, &base_dest)
            .or_else(|_| extract_zip(opts, progress)),
        ArchiveFormat::UuEncoded => text_enc::extract_uue(&arch_path, &base_dest),
        ArchiveFormat::SplitVolume => extract_split(&arch_path, &base_dest, opts, progress),
        ArchiveFormat::Wim | ArchiveFormat::Chm | ArchiveFormat::Dmg | ArchiveFormat::SquashFs
        | ArchiveFormat::Zpaq | ArchiveFormat::SevenZBridge => {
            extract_via_external_7z(&arch_path, &base_dest, &opts.password)
        }
        ArchiveFormat::Unknown => extract_via_external_7z(&arch_path, &base_dest, &opts.password)
            .or_else(|_| extract_zip(opts, progress)),
    };

    if res.is_ok() && opts.delete_archive_after {
        let _ = fs::remove_file(&arch_path);
    }
    res
}

/// Pack files/folders into ANY writable format (default `.zip`).
pub fn pack_archive(opts: &PackOptions, progress: Arc<dyn ProgressSink>) -> Result<u64> {
    let fmt = opts.format.trim().trim_start_matches('.').to_ascii_lowercase();
    let out_path = PathBuf::from(&opts.output_path);
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }

    match fmt.as_str() {
        "zip" | "" => pack_zip(opts, progress),
        "7z" => pack_7z(opts, progress),
        "tar" => pack_tar(opts, progress, |w| Ok(w)),
        "tar.zst" | "tzst" => {
            let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
            let lvl = (opts.level as i32 * 2 + 1).clamp(1, 19);
            pack_tar_zst(opts, lvl, sched.threads, progress)
        }
        "tar.gz" | "tgz" => {
            let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
            let f = File::create(&out_path)?;
            let enc = crate::engine::gzip_fast::ParallelGzipWriter::new(
                BufWriter::with_capacity(BUF_SZ, f),
                opts.level.clamp(0, 9),
                sched,
                opts.smart_auto_store,
            )?;
            let res = write_tar_into(opts, enc, progress)?;
            let mut inner = res.finish()?;
            inner.flush()?;
            Ok(fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0))
        }
        "tar.xz" | "txz" => pack_tar_xz(opts, progress),
        "tar.bz2" | "tbz2" | "tbz" => {
            let lvl = bzip2::Compression::new(opts.level.clamp(1, 9));
            let f = File::create(&out_path)?;
            let enc = bzip2::write::BzEncoder::new(BufWriter::with_capacity(BUF_SZ, f), lvl);
            let res = write_tar_into(opts, enc, progress)?;
            let mut inner = res.finish()?;
            inner.flush()?;
            Ok(fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0))
        }
        "tar.lz4" | "tlz4" => {
            let f = File::create(&out_path)?;
            let info = lz4_flex::frame::FrameInfo::new().block_size(lz4_flex::frame::BlockSize::Max4MB);
            let enc = lz4_flex::frame::FrameEncoder::with_frame_info(info, BufWriter::with_capacity(BUF_SZ, f));
            let res = write_tar_into(opts, enc, progress)?;
            let mut inner = res.finish()?;
            inner.flush()?;
            Ok(fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0))
        }
        "tar.br" | "tbr" => {
            let q = opts.level.clamp(1, 9);
            let f = File::create(&out_path)?;
            let enc = brotli::CompressorWriter::new(BufWriter::with_capacity(BUF_SZ, f), 65536, q, 22);
            let mut finished = write_tar_into(opts, enc, progress)?;
            finished.flush()?;
            drop(finished);
            Ok(fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0))
        }
        "tar.sz" | "tar.snappy" => {
            let f = File::create(&out_path)?;
            let enc = snap::write::FrameEncoder::new(BufWriter::with_capacity(BUF_SZ, f));
            let mut finished = write_tar_into(opts, enc, progress)?;
            finished.flush()?;
            drop(finished);
            Ok(fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0))
        }
        "zst" | "gz" | "xz" | "bz2" | "lz4" | "br" | "sz" => pack_single_stream(opts, &fmt, progress),
        "cab" => pack_cab(opts),
        "ar" => pack_ar(opts),
        "cpio" => cpio::pack_cpio(&opts.sources, &out_path, &opts.base_dir, &opts.excludes),
        "iso" => iso9660::pack_iso(&opts.sources, &out_path, &opts.base_dir, &opts.excludes),
        "asar" => containers::pack_asar(&opts.sources, &out_path, &opts.base_dir, &opts.excludes),
        "pak" => containers::pack_pak(&opts.sources, &out_path, &opts.base_dir, &opts.excludes),
        "wim" => pack_wim_via_7z(opts),
        "sfx" => crate::engine::sfx::create_sfx_archive(opts, progress),
        "rar" => pack_rar_via_winrar(opts),
        other => Err(anyhow!("Packing format '{other}' is read-only or unsupported")),
    }
}

/// Test integrity of an archive directly in memory (zero `%TEMP%` disk writes for ZIP, RAR, 7z, TAR.*, single streams).
pub fn test_archive(path: &Path, password: &str, profile: crate::engine::scheduler::ResourceProfile, progress: Arc<dyn ProgressSink>) -> Result<(usize, Vec<String>)> {
    let fmt = detect_format(path);
    match fmt {
        ArchiveFormat::Zip => test_zip(path, password, profile, progress),
        ArchiveFormat::Rar => test_rar(path, password),
        ArchiveFormat::SevenZ => test_7z_mem(path, password, progress),
        ArchiveFormat::Tar => test_tar_mem(File::open(path)?, progress),
        ArchiveFormat::TarZst => test_tar_mem(zstd::stream::read::Decoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?))?, progress),
        ArchiveFormat::TarGz => test_tar_mem(GzDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?)), progress),
        ArchiveFormat::TarXz => test_tar_mem(xz2::read::XzDecoder::new_multi_decoder(BufReader::with_capacity(BUF_SZ, File::open(path)?)), progress),
        ArchiveFormat::TarBz2 => test_tar_mem(bzip2::read::MultiBzDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?)), progress),
        ArchiveFormat::TarLz4 => test_tar_mem(lz4_flex::frame::FrameDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?)), progress),
        ArchiveFormat::TarBr => test_tar_mem(brotli::Decompressor::new(BufReader::with_capacity(BUF_SZ, File::open(path)?), 65536), progress),
        ArchiveFormat::TarSnappy => test_tar_mem(snap::read::FrameDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?)), progress),
        ArchiveFormat::Zst => test_stream_mem(zstd::stream::read::Decoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?))?),
        ArchiveFormat::Gz => test_stream_mem(GzDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?))),
        ArchiveFormat::Xz => test_stream_mem(xz2::read::XzDecoder::new_multi_decoder(BufReader::with_capacity(BUF_SZ, File::open(path)?))),
        ArchiveFormat::Bz2 => test_stream_mem(bzip2::read::MultiBzDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?))),
        ArchiveFormat::Lz4 => test_stream_mem(lz4_flex::frame::FrameDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?))),
        ArchiveFormat::Br => test_stream_mem(brotli::Decompressor::new(BufReader::with_capacity(BUF_SZ, File::open(path)?), 65536)),
        ArchiveFormat::Snappy => test_stream_mem(snap::read::FrameDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?))),
        _ => {
            let tmp = std::env::temp_dir().join(format!("storm_test_{}", rand::random::<u64>()));
            let opts = ExtractOptions {
                archive_path: path.to_string_lossy().to_string(),
                dest_dir: tmp.to_string_lossy().to_string(),
                smart_extract: false,
                selected_entries: Vec::new(),
                password: password.to_string(),
                encoding: "auto".to_string(),
                overwrite: true,
                profile,
                custom_threads: 0,
                ram_limit_mb: 128,
                preserve_timestamps: false,
                delete_archive_after: false,
            };
            let res = extract_archive(&opts, progress);
            let _ = fs::remove_dir_all(&tmp);
            match res {
                Ok((n, _)) => Ok((n, Vec::new())),
                Err(e) => Ok((0, vec![e.to_string()])),
            }
        }
    }
}

fn test_stream_mem<R: Read>(mut r: R) -> Result<(usize, Vec<String>)> {
    match std::io::copy(&mut r, &mut std::io::sink()) {
        Ok(_) => Ok((1, Vec::new())),
        Err(e) => Ok((0, vec![e.to_string()])),
    }
}

fn test_tar_mem<R: Read>(reader: R, progress: Arc<dyn ProgressSink>) -> Result<(usize, Vec<String>)> {
    let mut ar = tar::Archive::new(reader);
    let mut count = 0usize;
    let mut bytes = 0u64;
    for item in ar.entries()? {
        if !progress.check_control() {
            return Err(anyhow!("Cancelled"));
        }
        let mut e = item?;
        if e.header().entry_type().is_file() {
            bytes += std::io::copy(&mut e, &mut std::io::sink())?;
            count += 1;
            progress.on_progress(bytes, bytes, count, count, "CRC");
        }
    }
    Ok((count, Vec::new()))
}

fn test_7z_mem(path: &Path, password: &str, progress: Arc<dyn ProgressSink>) -> Result<(usize, Vec<String>)> {
    let pw = if password.is_empty() {
        sevenz_rust2::Password::empty()
    } else {
        sevenz_rust2::Password::from(password)
    };
    let mut reader = sevenz_rust2::ArchiveReader::open(path, pw)
        .map_err(|e| anyhow!("7z open error: {e}"))?;
    let total_files = reader.archive().files.len();
    let total_bytes: u64 = reader.archive().files.iter().map(|f| f.size).sum();
    let mut count = 0usize;
    let mut bytes = 0u64;
    let mut errs = Vec::new();
    let res = reader.for_each_entries(|entry, r| {
        if !progress.check_control() { return Ok(false); }
        if !entry.is_directory {
            let n = std::io::copy(r, &mut std::io::sink())?;
            bytes += n;
            count += 1;
            progress.on_progress(bytes, total_bytes, count, total_files, &entry.name);
        }
        Ok(true)
    });
    if let Err(e) = res {
        errs.push(e.to_string());
    }
    Ok((count, errs))
}

/// Extract a single file inside an archive into memory for live Preview Pane.
pub fn preview_entry(path: &Path, entry_path: &str, password: &str, encoding: Option<&str>) -> Result<PreviewPayload> {
    const MAX_PREVIEW: usize = 2 * 1024 * 1024;
    let fmt = detect_format(path);
    let (bytes, full_size, truncated) = match fmt {
        ArchiveFormat::Zip => extract_zip_entry_bytes(path, entry_path, password, encoding, MAX_PREVIEW)?,
        ArchiveFormat::SevenZ => {
            let pw = if password.is_empty() { sevenz_rust2::Password::empty() } else { sevenz_rust2::Password::from(password) };
            let mut reader = sevenz_rust2::ArchiveReader::open(path, pw).map_err(|e| anyhow!("7z error: {e}"))?;
            let target = normalize_archive_name(entry_path).to_ascii_lowercase();
            let mut found = None;
            let _ = reader.for_each_entries(|entry, r| {
                let norm = normalize_archive_name(&entry.name).to_ascii_lowercase();
                if norm == target {
                    let mut buf = Vec::new();
                    let _ = r.take(MAX_PREVIEW as u64).read_to_end(&mut buf);
                    found = Some((buf, entry.size, entry.size > MAX_PREVIEW as u64));
                    return Ok(false);
                }
                Ok(true)
            });
            found.ok_or_else(|| anyhow!("Entry not found: {entry_path}"))?
        }
        ArchiveFormat::Tar | ArchiveFormat::TarZst | ArchiveFormat::TarGz | ArchiveFormat::TarXz
        | ArchiveFormat::TarBz2 | ArchiveFormat::TarLz4 | ArchiveFormat::TarBr | ArchiveFormat::TarSnappy => {
            preview_tar_mem(path, fmt, entry_path, MAX_PREVIEW)?
        }
        _ => {
            let tmp = std::env::temp_dir().join(format!("storm_prev_{}", rand::random::<u64>()));
            let opts = ExtractOptions {
                archive_path: path.to_string_lossy().to_string(),
                dest_dir: tmp.to_string_lossy().to_string(),
                smart_extract: false,
                selected_entries: vec![entry_path.to_string()],
                password: password.to_string(),
                encoding: encoding.unwrap_or("auto").to_string(),
                overwrite: true,
                profile: crate::engine::scheduler::ResourceProfile::Balanced,
                custom_threads: 2,
                ram_limit_mb: 64,
                preserve_timestamps: false,
                delete_archive_after: false,
            };
            let _ = extract_archive(&opts, Arc::new(NoopProgress));
            let candidate = safe_join_extract(&tmp, entry_path).unwrap_or_else(|| tmp.clone());
            let mut found = None;
            if candidate.is_file() {
                found = Some(candidate);
            } else {
                for e in walkdir::WalkDir::new(&tmp).into_iter().filter_map(|x| x.ok()) {
                    if e.file_type().is_file() {
                        found = Some(e.path().to_path_buf());
                        break;
                    }
                }
            }
            let data = if let Some(fp) = found {
                let f = File::open(&fp)?;
                let sz = f.metadata()?.len();
                let mut buf = Vec::new();
                f.take(MAX_PREVIEW as u64).read_to_end(&mut buf)?;
                (buf, sz, sz > MAX_PREVIEW as u64)
            } else {
                return Err(anyhow!("Could not preview entry: {entry_path}"));
            };
            let _ = fs::remove_dir_all(&tmp);
            data
        }
    };

    let file_name = entry_path.rsplit('/').next().unwrap_or(entry_path).to_string();
    let ext = Path::new(&file_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    use base64::Engine;
    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "svg") {
        let mime = match ext.as_str() {
            "jpg" | "jpeg" => "image/jpeg",
            "svg" => "image/svg+xml",
            "ico" => "image/x-icon",
            other => match other {
                "png" => "image/png",
                "gif" => "image/gif",
                "webp" => "image/webp",
                _ => "image/bmp",
            },
        };
        return Ok(PreviewPayload {
            entry_path: entry_path.to_string(),
            file_name,
            size: full_size,
            kind: "image".to_string(),
            mime: mime.to_string(),
            content: base64::engine::general_purpose::STANDARD.encode(&bytes),
            truncated,
        });
    }

    let is_probably_text = !bytes.iter().take(4096).any(|&b| b == 0);
    if is_probably_text {
        let text = String::from_utf8_lossy(&bytes).into_owned();
        Ok(PreviewPayload {
            entry_path: entry_path.to_string(),
            file_name,
            size: full_size,
            kind: "text".to_string(),
            mime: "text/plain".to_string(),
            content: text,
            truncated,
        })
    } else {
        // Produce crisp 4 KB hex dump
        let limit = bytes.len().min(4096);
        let mut dump = String::new();
        for (row, chunk) in bytes[..limit].chunks(16).enumerate() {
            dump.push_str(&format!("{:08X}  ", row * 16));
            for i in 0..16 {
                if i < chunk.len() {
                    dump.push_str(&format!("{:02X} ", chunk[i]));
                } else {
                    dump.push_str("   ");
                }
                if i == 7 { dump.push(' '); }
            }
            dump.push(' ');
            for &b in chunk {
                dump.push(if b.is_ascii_graphic() || b == b' ' { b as char } else { '.' });
            }
            dump.push('\n');
        }
        Ok(PreviewPayload {
            entry_path: entry_path.to_string(),
            file_name,
            size: full_size,
            kind: "hex".to_string(),
            mime: "application/octet-stream".to_string(),
            content: dump,
            truncated: bytes.len() > limit || truncated,
        })
    }
}

// =====================================================================
// 7-ZIP (sevenz-rust2)
// =====================================================================
fn list_7z(path: &Path, password: &str) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let pw = if password.is_empty() {
        sevenz_rust2::Password::empty()
    } else {
        sevenz_rust2::Password::from(password)
    };
    let reader = sevenz_rust2::ArchiveReader::open(path, pw)
        .map_err(|e| anyhow!("7z open error: {e}"))?;
    let mut entries = Vec::new();
    let mut total_u = 0u64;
    let mut fc = 0usize;
    let mut dc = 0usize;
    let mut any_enc = false;

    for (idx, e) in reader.archive().files.iter().enumerate() {
        let norm = normalize_archive_name(&e.name);
        let short = norm.rsplit('/').next().unwrap_or(&norm).to_string();
        if e.is_directory { dc += 1; } else { fc += 1; total_u += e.size; }
        if e.has_stream && e.crc == 0 && e.size > 0 { any_enc = false; }
        entries.push(ArchiveEntry {
            index: idx,
            path: norm,
            raw_name_b64: String::new(),
            name: short,
            is_dir: e.is_directory,
            size: e.size,
            packed_size: 0,
            ratio: 0.0,
            method: "7z/LZMA2".to_string(),
            modified: String::new(),
            crc32: e.crc as u32,
            encrypted: !password.is_empty(),
            comment: String::new(),
            attributes: e.windows_attributes,
        });
    }
    let ratio = if total_u > 0 { file_size as f64 / total_u as f64 * 100.0 } else { 0.0 };
    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: "7z".to_string(),
        format_display: "7-Zip".to_string(),
        file_size,
        total_uncompressed: total_u,
        total_packed: file_size,
        ratio,
        entry_count: entries.len(),
        file_count: fc,
        dir_count: dc,
        comment: String::new(),
        is_encrypted: any_enc,
        is_split: false,
        volume_count: 1,
        supports_write: true,
        encoding_used: "utf-16".to_string(),
        entries,
        load_ms: 0.0,
    })
}

fn extract_7z(opts: &ExtractOptions, progress: Arc<dyn ProgressSink>) -> Result<(usize, u64)> {
    let arch_path = Path::new(&opts.archive_path);
    let pw = if opts.password.is_empty() {
        sevenz_rust2::Password::empty()
    } else {
        sevenz_rust2::Password::from(opts.password.as_str())
    };
    let mut reader = sevenz_rust2::ArchiveReader::open(arch_path, pw)
        .map_err(|e| anyhow!("7z open error: {e}"))?;
    let all_names: Vec<String> = reader.archive().files.iter().map(|f| f.name.clone()).collect();
    let total_files = all_names.len();
    let total_bytes: u64 = reader.archive().files.iter().map(|f| f.size).sum();

    let dest = if opts.smart_extract {
        smart_extract_target(arch_path, Path::new(&opts.dest_dir), &all_names)
    } else {
        PathBuf::from(&opts.dest_dir)
    };
    fs::create_dir_all(&dest)?;

    let sel: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| normalize_archive_name(s).to_ascii_lowercase())
        .collect();
    let mut files_done = 0usize;
    let mut bytes_done = 0u64;

    reader
        .for_each_entries(|entry, r| {
            if !progress.check_control() {
                return Ok(false);
            }
            let norm = normalize_archive_name(&entry.name);
            if !sel.is_empty() {
                let nl = norm.to_ascii_lowercase();
                if !sel.contains(&nl) && !sel.iter().any(|p| nl.starts_with(&format!("{p}/"))) {
                    return Ok(true);
                }
            }
            let Some(out_p) = safe_join_extract(&dest, &norm) else { return Ok(true) };
            if entry.is_directory {
                let _ = fs::create_dir_all(&out_p);
            } else {
                if let Some(parent) = out_p.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let mut out_f = BufWriter::with_capacity(BUF_SZ, File::create(&out_p)?);
                let n = std::io::copy(r, &mut out_f)?;
                out_f.flush()?;
                files_done += 1;
                bytes_done += n;
                progress.on_progress(bytes_done, total_bytes, files_done, total_files, &norm);
            }
            Ok(true)
        })
        .map_err(|e| anyhow!("7z extract error: {e}"))?;

    Ok((files_done, bytes_done))
}

struct LazyFileReader {
    path: PathBuf,
    inner: Option<BufReader<File>>,
    eof: bool,
}

impl LazyFileReader {
    fn new(path: PathBuf) -> Self {
        Self { path, inner: None, eof: false }
    }
}

impl Read for LazyFileReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.eof {
            return Ok(0);
        }
        if self.inner.is_none() {
            let f = open_seq_read(&self.path)?;
            self.inner = Some(BufReader::with_capacity(1024 * 1024, f));
        }
        let n = self.inner.as_mut().unwrap().read(buf)?;
        if n == 0 {
            self.inner = None;
            self.eof = true;
        }
        Ok(n)
    }
}

fn pack_7z(opts: &PackOptions, progress: Arc<dyn ProgressSink>) -> Result<u64> {
    let out_path = Path::new(&opts.output_path);
    let (items, total_bytes) = collect_sources(&opts.sources, &opts.base_dir, &opts.excludes)?;
    let files_total = items.iter().filter(|i| !i.is_dir).count();
    let mut writer = sevenz_rust2::ArchiveWriter::create(out_path)
        .map_err(|e| anyhow!("7z create error: {e}"))?;

    let method_lower = opts.method.to_ascii_lowercase();
    let mut methods = Vec::new();
    match method_lower.as_str() {
        "store" => methods.push(sevenz_rust2::EncoderConfiguration::new(sevenz_rust2::EncoderMethod::COPY)),
        "zstd" => methods.push(sevenz_rust2::encoder_options::ZstandardOptions::from_level(opts.level.clamp(1, 19)).into()),
        "bzip2" => methods.push(sevenz_rust2::encoder_options::Bzip2Options::from_level(opts.level.clamp(1, 9)).into()),
        "deflate" => methods.push(sevenz_rust2::encoder_options::DeflateOptions::from_level(opts.level.clamp(1, 9)).into()),
        "brotli" => methods.push(sevenz_rust2::encoder_options::BrotliOptions::from_quality_window(opts.level.clamp(1, 11), 22).into()),
        "lz4" => methods.push(sevenz_rust2::encoder_options::Lz4Options::default().into()),
        "ppmd" => methods.push(sevenz_rust2::encoder_options::PpmdOptions::from_level(opts.level.clamp(0, 9)).into()),
        _ => {
            let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
            let lzma2 = sevenz_rust2::encoder_options::Lzma2Options::from_level_mt(
                opts.level.clamp(0, 9),
                sched.threads.min(16) as u32,
                4 * 1024 * 1024,
            );
            methods.push(lzma2.into());
        }
    }
    let mut copy_methods = vec![sevenz_rust2::EncoderConfiguration::new(sevenz_rust2::EncoderMethod::COPY)];
    if !opts.password.is_empty() {
        writer.set_encrypt_header(opts.encrypt_headers);
        let aes = sevenz_rust2::encoder_options::AesEncoderOptions::new(opts.password.as_str().into());
        methods.insert(0, aes.clone().into());
        copy_methods.insert(0, aes.into());
    }
    writer.set_content_methods(methods.clone());
    let mut is_copy_mode = method_lower == "store";

    let mut done_bytes = 0u64;
    let mut done_files = 0usize;
    let solid_max_bytes: u64 = 64 * 1024 * 1024;
    let solid_max_files: usize = 256;
    let mut batch_entries: Vec<sevenz_rust2::ArchiveEntry> = Vec::new();
    let mut batch_readers: Vec<sevenz_rust2::SourceReader<LazyFileReader>> = Vec::new();
    let mut batch_bytes = 0u64;
    let mut last_name = String::new();

    let flush_batch = |writer: &mut sevenz_rust2::ArchiveWriter<File>,
                       is_copy_mode: &mut bool,
                       batch_entries: &mut Vec<sevenz_rust2::ArchiveEntry>,
                       batch_readers: &mut Vec<sevenz_rust2::SourceReader<LazyFileReader>>,
                       batch_bytes: &mut u64,
                       done_bytes: &mut u64,
                       done_files: &mut usize,
                       last_name: &str| -> Result<()> {
        if batch_entries.is_empty() {
            return Ok(());
        }
        if *is_copy_mode {
            writer.set_content_methods(methods.clone());
            *is_copy_mode = false;
        }
        let entries = std::mem::take(batch_entries);
        let readers = std::mem::take(batch_readers);
        let n_files = entries.len();
        let n_bytes = *batch_bytes;
        *batch_bytes = 0;
        writer
            .push_archive_entries(entries, readers)
            .map_err(|e| anyhow!("7z solid batch error: {e}"))?;
        *done_bytes += n_bytes;
        *done_files += n_files;
        progress.on_progress(*done_bytes, total_bytes, *done_files, files_total, last_name);
        Ok(())
    };

    for item in items {
        if !progress.check_control() {
            return Err(anyhow!("Cancelled"));
        }
        let mut entry = sevenz_rust2::ArchiveEntry::from_path(&item.full_path, item.archive_name.clone());
        if item.is_dir {
            entry.is_directory = true;
            let _ = writer.push_archive_entry(entry, None::<File>);
            continue;
        }
        if item.size == 0 {
            let _ = writer.push_archive_entry(entry, None::<File>);
            done_files += 1;
            progress.on_progress(done_bytes, total_bytes, done_files, files_total, &item.archive_name);
            continue;
        }

        let auto_store = if opts.smart_auto_store && method_lower != "store" {
            let mut f = open_seq_read(&item.full_path)?;
            let hit = should_auto_store_file(&item.full_path, &mut f, item.size);
            if hit {
                let _ = f.seek(SeekFrom::Start(0));
                Some(f)
            } else {
                None
            }
        } else {
            None
        };

        if let Some(f) = auto_store {
            if !is_copy_mode {
                writer.set_content_methods(copy_methods.clone());
                is_copy_mode = true;
            }
            writer
                .push_archive_entry(entry, Some(BufReader::with_capacity(BUF_SZ, f)))
                .map_err(|e| anyhow!("7z store error: {e}"))?;
            done_bytes += item.size;
            done_files += 1;
            progress.on_progress(done_bytes, total_bytes, done_files, files_total, &item.archive_name);
        } else if opts.solid && method_lower != "store" {
            if batch_bytes > 0 && (batch_bytes + item.size > solid_max_bytes || batch_entries.len() >= solid_max_files) {
                flush_batch(
                    &mut writer, &mut is_copy_mode, &mut batch_entries, &mut batch_readers,
                    &mut batch_bytes, &mut done_bytes, &mut done_files, &last_name,
                )?;
            }
            last_name = item.archive_name.clone();
            batch_bytes += item.size;
            batch_entries.push(entry);
            batch_readers.push(sevenz_rust2::SourceReader::new(LazyFileReader::new(item.full_path)));
        } else {
            if is_copy_mode && method_lower != "store" {
                writer.set_content_methods(methods.clone());
                is_copy_mode = false;
            }
            let f = open_seq_read(&item.full_path)?;
            writer
                .push_archive_entry(entry, Some(BufReader::with_capacity(BUF_SZ, f)))
                .map_err(|e| anyhow!("7z add error: {e}"))?;
            done_bytes += item.size;
            done_files += 1;
            progress.on_progress(done_bytes, total_bytes, done_files, files_total, &item.archive_name);
        }
    }
    flush_batch(
        &mut writer, &mut is_copy_mode, &mut batch_entries, &mut batch_readers,
        &mut batch_bytes, &mut done_bytes, &mut done_files, &last_name,
    )?;
    writer.finish().map_err(|e| anyhow!("7z finish error: {e}"))?;
    let sz = fs::metadata(out_path).map(|m| m.len()).unwrap_or(0);
    progress.on_output_bytes(sz);
    Ok(sz)
}

// =====================================================================
// RAR4 / RAR5 (Official RARLAB UnRAR Engine via `unrar`)
// =====================================================================
fn list_rar(path: &Path, password: &str) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let arch = if password.is_empty() {
        unrar::Archive::new(path).open_for_listing()
    } else {
        unrar::Archive::with_password(path, password).open_for_listing()
    }
    .map_err(|e| anyhow!("RAR open error: {e}"))?;

    let mut entries = Vec::new();
    let mut total_u = 0u64;
    let mut total_p = 0u64;
    let mut fc = 0usize;
    let mut dc = 0usize;
    let mut any_enc = false;

    for (idx, res) in arch.enumerate() {
        let hdr = res.map_err(|e| anyhow!("RAR header error: {e}"))?;
        let name = hdr.filename.to_string_lossy().replace('\\', "/");
        let norm = normalize_archive_name(&name);
        let short = norm.rsplit('/').next().unwrap_or(&norm).to_string();
        let is_dir = hdr.is_directory();
        if is_dir { dc += 1; } else { fc += 1; }
        if hdr.is_encrypted() { any_enc = true; }
        total_u += hdr.unpacked_size;
        let ratio = 0.0;
        total_p += 0;
        entries.push(ArchiveEntry {
            index: idx,
            path: norm,
            raw_name_b64: String::new(),
            name: short,
            is_dir,
            size: hdr.unpacked_size,
            packed_size: 0,
            ratio,
            method: format!("RAR ({})", hdr.method),
            modified: if hdr.file_time > 0 { dos_to_iso((hdr.file_time & 0xFFFF) as u16, (hdr.file_time >> 16) as u16) } else { String::new() },
            crc32: hdr.file_crc,
            encrypted: hdr.is_encrypted(),
            comment: String::new(),
            attributes: hdr.file_attr,
        });
    }
    let ratio = if total_u > 0 { file_size as f64 / total_u as f64 * 100.0 } else { 0.0 };
    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: "rar".to_string(),
        format_display: "RAR".to_string(),
        file_size,
        total_uncompressed: total_u,
        total_packed: if total_p > 0 { total_p } else { file_size },
        ratio,
        entry_count: entries.len(),
        file_count: fc,
        dir_count: dc,
        comment: String::new(),
        is_encrypted: any_enc,
        is_split: path.to_string_lossy().to_ascii_lowercase().contains(".part"),
        volume_count: 1,
        supports_write: detect_external_winrar().is_some(),
        encoding_used: "utf-16".to_string(),
        entries,
        load_ms: 0.0,
    })
}

fn extract_rar(opts: &ExtractOptions, progress: Arc<dyn ProgressSink>) -> Result<(usize, u64)> {
    let arch_path = Path::new(&opts.archive_path);
    let info = list_rar(arch_path, &opts.password)?;
    let all_names: Vec<String> = info.entries.iter().map(|e| e.path.clone()).collect();
    let total_files = info.file_count;
    let total_bytes = info.total_uncompressed;
    let dest = if opts.smart_extract {
        smart_extract_target(arch_path, Path::new(&opts.dest_dir), &all_names)
    } else {
        PathBuf::from(&opts.dest_dir)
    };
    fs::create_dir_all(&dest)?;

    let sel: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| normalize_archive_name(s).to_ascii_lowercase())
        .collect();

    let mut cur = if opts.password.is_empty() {
        unrar::Archive::new(arch_path).open_for_processing()
    } else {
        unrar::Archive::with_password(arch_path, &opts.password).open_for_processing()
    }
    .map_err(|e| anyhow!("RAR extract open error: {e}"))?;

    let mut files = 0usize;
    let mut bytes = 0u64;

    while let Some(header) = cur.read_header().map_err(|e| anyhow!("RAR read error: {e}"))? {
        if !progress.check_control() {
            return Err(anyhow!("Cancelled"));
        }
        let name = header.entry().filename.to_string_lossy().replace('\\', "/");
        let norm = normalize_archive_name(&name);
        let size = header.entry().unpacked_size;
        let is_dir = header.entry().is_directory();

        let wanted = sel.is_empty() || {
            let nl = norm.to_ascii_lowercase();
            sel.contains(&nl) || sel.iter().any(|p| nl.starts_with(&format!("{p}/")))
        };

        if wanted {
            if let Some(target) = safe_join_extract(&dest, &norm) {
                if is_dir {
                    let _ = fs::create_dir_all(&target);
                    cur = header.skip().map_err(|e| anyhow!("RAR skip error: {e}"))?;
                } else {
                    if let Some(p) = target.parent() { let _ = fs::create_dir_all(p); }
                    cur = header.extract_to(&target).map_err(|e| anyhow!("RAR extract error: {e}"))?;
                    files += 1;
                    bytes += size;
                    progress.on_progress(bytes, total_bytes, files, total_files, &norm);
                }
                continue;
            }
        }
        cur = header.skip().map_err(|e| anyhow!("RAR skip error: {e}"))?;
    }
    Ok((files, bytes))
}

fn test_rar(path: &Path, password: &str) -> Result<(usize, Vec<String>)> {
    let mut cur = if password.is_empty() {
        unrar::Archive::new(path).open_for_processing()
    } else {
        unrar::Archive::with_password(path, password).open_for_processing()
    }
    .map_err(|e| anyhow!("RAR open error: {e}"))?;
    let mut count = 0usize;
    let mut errors = Vec::new();
    while let Some(header) = cur.read_header().map_err(|e| anyhow!("RAR read error: {e}"))? {
        let name = header.entry().filename.to_string_lossy().to_string();
        match header.test() {
            Ok(next) => {
                cur = next;
                count += 1;
            }
            Err(e) => {
                errors.push(format!("{name}: {e}"));
                break;
            }
        }
    }
    Ok((count, errors))
}

fn pack_rar_via_winrar(opts: &PackOptions) -> Result<u64> {
    let Some(rar_exe) = detect_external_winrar() else {
        return Err(anyhow!("Packing .rar requires WinRAR installed on the system (RARLAB proprietary format). Use .zip, .7z, or .tar.zst for built-in ultra-fast packing!"));
    };
    let mut cmd = Command::new(rar_exe);
    hide_window(&mut cmd);
    cmd.arg("a").arg("-r").arg(format!("-m{}", opts.level.clamp(0, 5)));
    if !opts.password.is_empty() {
        if opts.encrypt_headers {
            cmd.arg(format!("-hp{}", opts.password));
        } else {
            cmd.arg(format!("-p{}", opts.password));
        }
    }
    if opts.split_mb > 0 {
        cmd.arg(format!("-v{}m", opts.split_mb));
    }
    cmd.arg(&opts.output_path);
    for s in &opts.sources {
        cmd.arg(s);
    }
    let out = cmd.stdout(Stdio::null()).stderr(Stdio::piped()).output()?;
    if !out.status.success() {
        return Err(anyhow!("WinRAR failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(fs::metadata(&opts.output_path).map(|m| m.len()).unwrap_or(0))
}

// =====================================================================
// TAR & TAR.* (Multi-threaded ZSTD, Parallel XZ, MultiBZ2, GZ, LZ4, BR)
// =====================================================================
fn list_tar_stream<R: Read>(path: &Path, reader: R, fmt: &str, disp: &str) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let mut ar = tar::Archive::new(reader);
    let mut entries = Vec::new();
    let mut total_u = 0u64;
    let mut fc = 0usize;
    let mut dc = 0usize;

    for (idx, item) in ar.entries()?.enumerate() {
        let entry = item?;
        let raw_p = entry.path()?.to_string_lossy().replace('\\', "/");
        let norm = normalize_archive_name(&raw_p);
        let is_dir = entry.header().entry_type().is_dir();
        let sz = entry.size();
        if is_dir { dc += 1; } else { fc += 1; total_u += sz; }
        let short = norm.rsplit('/').next().unwrap_or(&norm).to_string();
        entries.push(ArchiveEntry {
            index: idx,
            path: norm,
            raw_name_b64: String::new(),
            name: short,
            is_dir,
            size: sz,
            packed_size: 0,
            ratio: 0.0,
            method: disp.to_string(),
            modified: entry.header().mtime().ok().and_then(|ts| {
                if ts > 0 {
                    chrono::DateTime::from_timestamp(ts as i64, 0)
                        .map(|dt| dt.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string())
                } else { None }
            }).unwrap_or_default(),
            crc32: 0,
            encrypted: false,
            comment: String::new(),
            attributes: entry.header().mode().unwrap_or(0),
        });
    }
    let ratio = if total_u > 0 { file_size as f64 / total_u as f64 * 100.0 } else { 0.0 };
    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: fmt.to_string(),
        format_display: disp.to_string(),
        file_size,
        total_uncompressed: total_u,
        total_packed: file_size,
        ratio,
        entry_count: entries.len(),
        file_count: fc,
        dir_count: dc,
        comment: String::new(),
        is_encrypted: false,
        is_split: false,
        volume_count: 1,
        supports_write: true,
        encoding_used: "utf-8".to_string(),
        entries,
        load_ms: 0.0,
    })
}

fn extract_tar_stream<R: Read>(arch_path: &Path, reader: R, opts: &ExtractOptions, progress: Arc<dyn ProgressSink>) -> Result<(usize, u64)> {
    let base_dest = PathBuf::from(&opts.dest_dir);
    let dest = if opts.smart_extract {
        base_dest.join(strip_archive_extensions(arch_path.file_name().and_then(|n| n.to_str()).unwrap_or("archive")))
    } else {
        base_dest
    };
    fs::create_dir_all(&dest)?;

    let sel: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| normalize_archive_name(s).to_ascii_lowercase())
        .collect();
    let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
    let num_workers = sched.threads.clamp(1, 16);
    let pool = sched.build_pool()?;
    let (tx, rx) = crossbeam_channel::bounded::<(PathBuf, Vec<u8>)>((num_workers * 4).clamp(16, 128));
    let mut created_dirs = HashSet::<PathBuf>::new();
    let mut copy_buf = vec![0u8; 1024 * 1024];

    let mut ar = tar::Archive::new(BufReader::with_capacity(4 * 1024 * 1024, reader));
    let mut files = 0usize;
    let mut bytes = 0u64;

    let pipe_res = std::thread::scope(|scope| -> Result<()> {
        let writer_h = scope.spawn(move || {
            pool.scope(|s| {
                for _ in 0..num_workers {
                    let rx_c = rx.clone();
                    s.spawn(move |_| {
                        while let Ok((target, data)) = rx_c.recv() {
                            let _ = fs::write(&target, &data);
                        }
                    });
                }
            });
        });

        for item in ar.entries()? {
            if !progress.check_control() {
                drop(tx);
                let _ = writer_h.join();
                return Err(anyhow!("Cancelled"));
            }
            let mut entry = item?;
            let raw_p = entry.path()?.to_string_lossy().replace('\\', "/");
            let norm = normalize_archive_name(&raw_p);
            if !sel.is_empty() {
                let nl = norm.to_ascii_lowercase();
                if !sel.contains(&nl) && !sel.iter().any(|p| nl.starts_with(&format!("{p}/"))) {
                    continue;
                }
            }
            let Some(target) = safe_join_extract(&dest, &norm) else { continue };
            if entry.header().entry_type().is_dir() {
                if created_dirs.insert(target.clone()) {
                    let _ = fs::create_dir_all(&target);
                }
            } else if entry.header().entry_type().is_file() {
                if let Some(p) = target.parent() {
                    if created_dirs.insert(p.to_path_buf()) {
                        let _ = fs::create_dir_all(p);
                    }
                }
                let sz = entry.size();
                if sz <= 4 * 1024 * 1024 {
                    let mut buf = Vec::with_capacity(sz as usize);
                    let n = entry.read_to_end(&mut buf)? as u64;
                    let _ = tx.send((target, buf));
                    bytes += n;
                } else {
                    let out_f = File::create(&target)?;
                    let mut out = BufWriter::with_capacity(4 * 1024 * 1024, out_f);
                    let mut n_total = 0u64;
                    loop {
                        let n = entry.read(&mut copy_buf)?;
                        if n == 0 { break; }
                        out.write_all(&copy_buf[..n])?;
                        n_total += n as u64;
                    }
                    out.flush()?;
                    bytes += n_total;
                }
                files += 1;
                progress.on_progress(bytes, bytes, files, files, &norm);
            }
        }
        drop(tx);
        let _ = writer_h.join();
        Ok(())
    });
    pipe_res?;
    Ok((files, bytes))
}

fn write_tar_into<W: Write>(opts: &PackOptions, out: W, progress: Arc<dyn ProgressSink>) -> Result<W> {
    let (items, total_bytes) = collect_sources(&opts.sources, &opts.base_dir, &opts.excludes)?;
    let files_total = items.iter().filter(|i| !i.is_dir).count();
    let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
    let pool = sched.build_pool()?;
    let mut tb = tar::Builder::new(out);
    tb.mode(tar::HeaderMode::Deterministic);
    let mut bd = 0u64;
    let mut fd = 0usize;

    for item in items.iter().filter(|i| i.is_dir) {
        if !progress.check_control() {
            return Err(anyhow!("Cancelled"));
        }
        let _ = tb.append_dir(&item.archive_name, &item.full_path);
    }

    let (mut small_files, large_files): (Vec<_>, Vec<_>) = items
        .iter()
        .filter(|i| !i.is_dir)
        .partition(|i| i.size <= 4 * 1024 * 1024);
    small_files.sort_unstable_by(|a, b| a.full_path.cmp(&b.full_path));

    if !small_files.is_empty() {
        let cap = (sched.threads * 4).clamp(16, 96);
        let (tx, rx) = crossbeam_channel::bounded::<(String, u64, Vec<u8>)>(cap);
        let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel_p = cancelled.clone();
        let prog_p = progress.clone();

        let pipe_res = std::thread::scope(|scope| -> Result<()> {
            let prod = scope.spawn(|| {
                pool.install(|| {
                    small_files.par_iter().for_each(|item| {
                        if cancel_p.load(std::sync::atomic::Ordering::Relaxed) {
                            return;
                        }
                        if !prog_p.check_control() {
                            cancel_p.store(true, std::sync::atomic::Ordering::Relaxed);
                            return;
                        }
                        let Ok(mut f) = open_seq_read(&item.full_path) else { return };
                        let mtime = f
                            .metadata()
                            .and_then(|m| m.modified())
                            .ok()
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|d| d.as_secs())
                            .unwrap_or(0);
                        let mut buf = Vec::with_capacity(item.size as usize);
                        if f.read_to_end(&mut buf).is_ok() {
                            let _ = tx.send((item.archive_name.clone(), mtime, buf));
                        }
                    });
                });
                drop(tx);
            });

            for (name, mtime, buf) in rx.iter() {
                let mut hdr = tar::Header::new_gnu();
                hdr.set_entry_type(tar::EntryType::Regular);
                hdr.set_size(buf.len() as u64);
                hdr.set_mode(0o644);
                hdr.set_mtime(mtime);
                hdr.set_cksum();
                tb.append_data(&mut hdr, &name, &buf[..])?;
                bd += buf.len() as u64;
                fd += 1;
                progress.on_progress(bd, total_bytes, fd, files_total, &name);
            }
            let _ = prod.join();
            Ok(())
        });
        pipe_res?;
        if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(anyhow!("Cancelled"));
        }
    }

    for item in large_files {
        if !progress.check_control() {
            return Err(anyhow!("Cancelled"));
        }
        let f = open_seq_read(&item.full_path)?;
        let mtime = f
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut hdr = tar::Header::new_gnu();
        hdr.set_entry_type(tar::EntryType::Regular);
        hdr.set_size(item.size);
        hdr.set_mode(0o644);
        hdr.set_mtime(mtime);
        hdr.set_cksum();
        tb.append_data(&mut hdr, &item.archive_name, BufReader::with_capacity(2 * 1024 * 1024, f))?;
        bd += item.size;
        fd += 1;
        progress.on_progress(bd, total_bytes, fd, files_total, &item.archive_name);
    }

    tb.into_inner().map_err(|e| anyhow!("TAR finalize error: {e}"))
}

fn preview_tar_mem(path: &Path, fmt: ArchiveFormat, entry_path: &str, max_bytes: usize) -> Result<(Vec<u8>, u64, bool)> {
    let target = normalize_archive_name(entry_path).to_ascii_lowercase();
    let f = BufReader::with_capacity(BUF_SZ, File::open(path)?);
    let reader: Box<dyn Read> = match fmt {
        ArchiveFormat::Tar => Box::new(f),
        ArchiveFormat::TarZst => Box::new(zstd::stream::read::Decoder::new(f)?),
        ArchiveFormat::TarGz => Box::new(GzDecoder::new(f)),
        ArchiveFormat::TarXz => Box::new(xz2::read::XzDecoder::new_multi_decoder(f)),
        ArchiveFormat::TarBz2 => Box::new(bzip2::read::MultiBzDecoder::new(f)),
        ArchiveFormat::TarLz4 => Box::new(lz4_flex::frame::FrameDecoder::new(f)),
        ArchiveFormat::TarBr => Box::new(brotli::Decompressor::new(f, 65536)),
        ArchiveFormat::TarSnappy => Box::new(snap::read::FrameDecoder::new(f)),
        _ => return Err(anyhow!("Unsupported TAR preview format")),
    };
    let mut ar = tar::Archive::new(reader);
    for item in ar.entries()? {
        let e = item?;
        let norm = normalize_archive_name(&e.path()?.to_string_lossy()).to_ascii_lowercase();
        if norm == target {
            let sz = e.size();
            let mut buf = Vec::new();
            e.take(max_bytes as u64).read_to_end(&mut buf)?;
            return Ok((buf, sz, sz > max_bytes as u64));
        }
    }
    Err(anyhow!("Entry not found: {entry_path}"))
}

fn pack_wim_via_7z(opts: &PackOptions) -> Result<u64> {
    let Some(zexe) = detect_external_7zip() else {
        return Err(anyhow!("Packing .wim requires 7z.exe bridge"));
    };
    let mut cmd = Command::new(zexe);
    hide_window(&mut cmd);
    cmd.arg("a").arg("-twim").arg("-bd").arg("-bso0").arg(&opts.output_path);
    for s in &opts.sources { cmd.arg(s); }
    let out = cmd.output()?;
    if !out.status.success() {
        return Err(anyhow!("7z WIM pack failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(fs::metadata(&opts.output_path).map(|m| m.len()).unwrap_or(0))
}

fn pack_tar<F, W>(opts: &PackOptions, progress: Arc<dyn ProgressSink>, wrap: F) -> Result<u64>
where
    F: FnOnce(BufWriter<File>) -> Result<W>,
    W: Write,
{
    let out_path = Path::new(&opts.output_path);
    let bw = BufWriter::with_capacity(BUF_SZ, File::create(out_path)?);
    let w = wrap(bw)?;
    let mut finished = write_tar_into(opts, w, progress)?;
    finished.flush()?;
    drop(finished);
    Ok(fs::metadata(out_path).map(|m| m.len()).unwrap_or(0))
}

fn pack_tar_zst(opts: &PackOptions, level: i32, threads: usize, progress: Arc<dyn ProgressSink>) -> Result<u64> {
    let out_path = Path::new(&opts.output_path);
    let f = File::create(out_path)?;
    let mut enc = zstd::stream::write::Encoder::new(BufWriter::with_capacity(BUF_SZ, f), level)?;
    let _ = enc.multithread(threads.max(1) as u32);
    let finished = write_tar_into(opts, enc, progress)?;
    let mut inner = finished.finish()?;
    inner.flush()?;
    let sz = fs::metadata(out_path).map(|m| m.len()).unwrap_or(0);
    Ok(sz)
}

fn pack_tar_xz(opts: &PackOptions, progress: Arc<dyn ProgressSink>) -> Result<u64> {
    let out_path = Path::new(&opts.output_path);
    let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
    let stream = xz2::stream::MtStreamBuilder::new()
        .threads(sched.threads.max(1) as u32)
        .preset(opts.level.clamp(0, 9))
        .encoder()?;
    let f = File::create(out_path)?;
    let enc = xz2::write::XzEncoder::new_stream(BufWriter::with_capacity(BUF_SZ, f), stream);
    let finished = write_tar_into(opts, enc, progress)?;
    let mut inner = finished.finish()?;
    inner.flush()?;
    Ok(fs::metadata(out_path).map(|m| m.len()).unwrap_or(0))
}

// =====================================================================
// Single-file streams (.zst, .gz, .xz, .bz2, .lz4, .br, .sz, .Z, .lz)
// =====================================================================
fn list_single_stream(path: &Path, fmt: ArchiveFormat) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let inner_name = strip_archive_extensions(fname);
    let entry = ArchiveEntry {
        index: 0,
        path: inner_name.clone(),
        raw_name_b64: String::new(),
        name: inner_name,
        is_dir: false,
        size: file_size,
        packed_size: file_size,
        ratio: 100.0,
        method: fmt.display_name().to_string(),
        modified: String::new(),
        crc32: 0,
        encrypted: false,
        comment: String::new(),
        attributes: 0,
    };
    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: fname.to_string(),
        format: fmt.as_str().to_string(),
        format_display: fmt.display_name().to_string(),
        file_size,
        total_uncompressed: file_size,
        total_packed: file_size,
        ratio: 100.0,
        entry_count: 1,
        file_count: 1,
        dir_count: 0,
        comment: String::new(),
        is_encrypted: false,
        is_split: false,
        volume_count: 1,
        supports_write: true,
        encoding_used: "utf-8".to_string(),
        entries: vec![entry],
        load_ms: 0.0,
    })
}

fn extract_single_stream(path: &Path, dest: &Path, fmt: ArchiveFormat, progress: Arc<dyn ProgressSink>) -> Result<(usize, u64)> {
    fs::create_dir_all(dest)?;
    let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("output");
    let out_name = strip_archive_extensions(fname);
    let target = safe_join_extract(dest, &out_name).unwrap_or_else(|| dest.join("output.bin"));
    let src = BufReader::with_capacity(BUF_SZ, File::open(path)?);
    let mut out = BufWriter::with_capacity(BUF_SZ, File::create(&target)?);

    let bytes = match fmt {
        ArchiveFormat::Zst => std::io::copy(&mut zstd::stream::read::Decoder::new(src)?, &mut out)?,
        ArchiveFormat::Gz => std::io::copy(&mut GzDecoder::new(src), &mut out)?,
        ArchiveFormat::Xz => std::io::copy(&mut xz2::read::XzDecoder::new_multi_decoder(src), &mut out)?,
        ArchiveFormat::Bz2 => std::io::copy(&mut bzip2::read::MultiBzDecoder::new(src), &mut out)?,
        ArchiveFormat::Lz4 => std::io::copy(&mut lz4_flex::frame::FrameDecoder::new(src), &mut out)?,
        ArchiveFormat::Br => std::io::copy(&mut brotli::Decompressor::new(src, 65536), &mut out)?,
        ArchiveFormat::Lzma => std::io::copy(&mut xz2::read::XzDecoder::new(src), &mut out)?,
        ArchiveFormat::Snappy => std::io::copy(&mut snap::read::FrameDecoder::new(src), &mut out)?,
        ArchiveFormat::UnixZ => {
            let mut raw = Vec::new();
            let mut s = src;
            s.read_to_end(&mut raw)?;
            if raw.len() < 3 || raw[0] != 0x1F || raw[1] != 0x9D {
                return Err(anyhow!("Invalid Unix .Z header"));
            }
            let max_bits = raw[2] & 0x1F;
            let mut dec = weezl::decode::Decoder::new(weezl::BitOrder::Lsb, (max_bits.clamp(9, 16) - 1) as u8);
            let decoded = dec.decode(&raw[3..]).map_err(|e| anyhow!("LZW decode error: {e}"))?;
            out.write_all(&decoded)?;
            decoded.len() as u64
        }
        ArchiveFormat::Lzip => return extract_via_external_7z(path, dest, ""),
        _ => return Err(anyhow!("Unsupported stream format")),
    };
    out.flush()?;
    progress.on_progress(bytes, bytes, 1, 1, &out_name);
    Ok((1, bytes))
}

fn pack_single_stream(opts: &PackOptions, fmt: &str, progress: Arc<dyn ProgressSink>) -> Result<u64> {
    if opts.sources.is_empty() {
        return Err(anyhow!("No input file selected"));
    }
    let src_path = Path::new(&opts.sources[0]);
    if src_path.is_dir() {
        // Automatically promote directory to tar.<fmt>
        let mut promoted = opts.clone();
        promoted.format = format!("tar.{fmt}");
        return pack_archive(&promoted, progress);
    }
    let out_path = Path::new(&opts.output_path);
    let mut src = BufReader::with_capacity(BUF_SZ, File::open(src_path)?);
    let f = BufWriter::with_capacity(BUF_SZ, File::create(out_path)?);
    let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);

    match fmt {
        "zst" => {
            let mut enc = zstd::stream::write::Encoder::new(f, (opts.level as i32 * 2 + 1).clamp(1, 19))?;
            let _ = enc.multithread(sched.threads.max(1) as u32);
            std::io::copy(&mut src, &mut enc)?;
            enc.finish()?.flush()?;
        }
        "gz" => {
            drop(src);
            drop(f);
            return crate::engine::gzip_fast::compress_file_gzip_parallel(
                src_path,
                out_path,
                opts.level.clamp(0, 9),
                sched,
                opts.smart_auto_store,
                progress,
            );
        }
        "xz" => {
            let stream = xz2::stream::MtStreamBuilder::new()
                .threads(sched.threads.max(1) as u32)
                .preset(opts.level.clamp(0, 9))
                .encoder()?;
            let mut enc = xz2::write::XzEncoder::new_stream(f, stream);
            std::io::copy(&mut src, &mut enc)?;
            enc.finish()?.flush()?;
        }
        "bz2" => {
            let mut enc = bzip2::write::BzEncoder::new(f, bzip2::Compression::new(opts.level.clamp(1, 9)));
            std::io::copy(&mut src, &mut enc)?;
            enc.finish()?.flush()?;
        }
        "lz4" => {
            let info = lz4_flex::frame::FrameInfo::new().block_size(lz4_flex::frame::BlockSize::Max4MB);
            let mut enc = lz4_flex::frame::FrameEncoder::with_frame_info(info, f);
            std::io::copy(&mut src, &mut enc)?;
            enc.finish()?.flush()?;
        }
        "br" => {
            let mut enc = brotli::CompressorWriter::new(f, 65536, opts.level.clamp(1, 9), 22);
            std::io::copy(&mut src, &mut enc)?;
            enc.flush()?;
        }
        "sz" => {
            let mut enc = snap::write::FrameEncoder::new(f);
            std::io::copy(&mut src, &mut enc)?;
            enc.flush()?;
        }
        _ => return Err(anyhow!("Unsupported stream format: {fmt}")),
    }
    Ok(fs::metadata(out_path).map(|m| m.len()).unwrap_or(0))
}

// =====================================================================
// CAB, AR, DEB, CFB/MSI, LHA/LZH
// =====================================================================
fn list_cab(path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let cabinet = cab::Cabinet::new(BufReader::new(File::open(path)?))?;
    let mut entries = Vec::new();
    let mut total_u = 0u64;
    let mut idx = 0usize;
    for folder in cabinet.folder_entries() {
        for f in folder.file_entries() {
            let name = normalize_archive_name(f.name());
            let short = name.rsplit('/').next().unwrap_or(&name).to_string();
            let sz = f.uncompressed_size() as u64;
            total_u += sz;
            entries.push(ArchiveEntry {
                index: idx,
                path: name,
                raw_name_b64: String::new(),
                name: short,
                is_dir: false,
                size: sz,
                packed_size: 0,
                ratio: 0.0,
                method: "CAB".to_string(),
                modified: String::new(),
                crc32: 0,
                encrypted: false,
                comment: String::new(),
                attributes: 0,
            });
            idx += 1;
        }
    }
    let count = entries.len();
    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: "cab".to_string(),
        format_display: "Microsoft CAB".to_string(),
        file_size,
        total_uncompressed: total_u,
        total_packed: file_size,
        ratio: if total_u > 0 { file_size as f64 / total_u as f64 * 100.0 } else { 0.0 },
        entry_count: count,
        file_count: count,
        dir_count: 0,
        comment: String::new(),
        is_encrypted: false,
        is_split: false,
        volume_count: 1,
        supports_write: true,
        encoding_used: "utf-8".to_string(),
        entries,
        load_ms: 0.0,
    })
}

fn extract_cab(path: &Path, dest: &Path, opts: &ExtractOptions, progress: Arc<dyn ProgressSink>) -> Result<(usize, u64)> {
    fs::create_dir_all(dest)?;
    let mut cabinet = cab::Cabinet::new(BufReader::new(File::open(path)?))?;
    let names: Vec<String> = cabinet
        .folder_entries()
        .flat_map(|fo| fo.file_entries().map(|fe| fe.name().to_string()))
        .collect();
    let total = names.len();
    let mut files = 0usize;
    let mut bytes = 0u64;
    for name in names {
        if !progress.check_control() { return Err(anyhow!("Cancelled")); }
        if !opts.selected_entries.is_empty() && !opts.selected_entries.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
            continue;
        }
        let mut r = cabinet.read_file(&name)?;
        if let Some(target) = safe_join_extract(dest, &name) {
            if let Some(p) = target.parent() { fs::create_dir_all(p)?; }
            let mut out = BufWriter::with_capacity(1024 * 1024, File::create(&target)?);
            bytes += std::io::copy(&mut r, &mut out)?;
            out.flush()?;
            files += 1;
            progress.on_progress(files as u64, total as u64, files, total, &name);
        }
    }
    Ok((files, bytes))
}

fn pack_cab(opts: &PackOptions) -> Result<u64> {
    let out_path = Path::new(&opts.output_path);
    let (items, _) = collect_sources(&opts.sources, &opts.base_dir, &opts.excludes)?;
    let mut builder = cab::CabinetBuilder::new();
    let folder = builder.add_folder(cab::CompressionType::MsZip);
    let file_items: Vec<_> = items.into_iter().filter(|i| !i.is_dir).collect();
    for it in &file_items {
        folder.add_file(&it.archive_name);
    }
    let mut writer = builder.build(File::create(out_path)?)?;
    for it in &file_items {
        if let Some(mut wf) = writer.next_file()? {
            let mut src = File::open(&it.full_path)?;
            std::io::copy(&mut src, &mut wf)?;
        }
    }
    let _ = writer.finish()?;
    Ok(fs::metadata(out_path).map(|m| m.len()).unwrap_or(0))
}

fn list_ar(path: &Path, is_deb: bool) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let mut archive = ar::Archive::new(File::open(path)?);
    let mut entries = Vec::new();
    let mut total_u = 0u64;
    let mut idx = 0usize;
    while let Some(res) = archive.next_entry() {
        let e = res?;
        let name = String::from_utf8_lossy(e.header().identifier()).trim().to_string();
        let sz = e.header().size();
        total_u += sz;
        entries.push(ArchiveEntry {
            index: idx,
            path: name.clone(),
            raw_name_b64: String::new(),
            name,
            is_dir: false,
            size: sz,
            packed_size: sz,
            ratio: 100.0,
            method: if is_deb { "DEB/AR" } else { "AR" }.to_string(),
            modified: String::new(),
            crc32: 0,
            encrypted: false,
            comment: String::new(),
            attributes: e.header().mode(),
        });
        idx += 1;
    }
    let count = entries.len();
    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: if is_deb { "deb" } else { "ar" }.to_string(),
        format_display: if is_deb { "Debian Package" } else { "Unix AR" }.to_string(),
        file_size,
        total_uncompressed: total_u,
        total_packed: file_size,
        ratio: 100.0,
        entry_count: count,
        file_count: count,
        dir_count: 0,
        comment: String::new(),
        is_encrypted: false,
        is_split: false,
        volume_count: 1,
        supports_write: !is_deb,
        encoding_used: "utf-8".to_string(),
        entries,
        load_ms: 0.0,
    })
}

fn extract_ar(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    fs::create_dir_all(dest)?;
    let mut archive = ar::Archive::new(File::open(path)?);
    let mut files = 0usize;
    let mut bytes = 0u64;
    while let Some(res) = archive.next_entry() {
        let mut e = res?;
        let name = String::from_utf8_lossy(e.header().identifier()).trim().to_string();
        if let Some(target) = safe_join_extract(dest, &name) {
            let mut out = BufWriter::with_capacity(1024 * 1024, File::create(target)?);
            bytes += std::io::copy(&mut e, &mut out)?;
            out.flush()?;
            files += 1;
        }
    }
    Ok((files, bytes))
}

fn extract_deb(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    fs::create_dir_all(dest)?;
    let (mut files, mut bytes) = extract_ar(path, dest)?;
    // Automatically expand inner data.tar.* inside .deb if present
    for entry in fs::read_dir(dest)? {
        let p = entry?.path();
        let n = p.file_name().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
        if n.starts_with("data.tar") {
            let opts = ExtractOptions {
                archive_path: p.to_string_lossy().to_string(),
                dest_dir: dest.to_string_lossy().to_string(),
                smart_extract: false,
                selected_entries: Vec::new(),
                password: String::new(),
                encoding: "utf-8".to_string(),
                overwrite: true,
                profile: crate::engine::scheduler::ResourceProfile::Balanced,
                custom_threads: 0,
                ram_limit_mb: 128,
                preserve_timestamps: false,
                delete_archive_after: false,
            };
            if let Ok((f2, b2)) = extract_archive(&opts, Arc::new(NoopProgress)) {
                files += f2;
                bytes += b2;
            }
        }
    }
    Ok((files, bytes))
}

fn pack_ar(opts: &PackOptions) -> Result<u64> {
    let out_path = Path::new(&opts.output_path);
    let (items, _) = collect_sources(&opts.sources, &opts.base_dir, &opts.excludes)?;
    let mut builder = ar::Builder::new(File::create(out_path)?);
    for it in items.into_iter().filter(|i| !i.is_dir) {
        let name = Path::new(&it.archive_name)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .as_bytes();
        let mut f = File::open(&it.full_path)?;
        builder.append_file(name, &mut f)?;
    }
    Ok(fs::metadata(out_path).map(|m| m.len()).unwrap_or(0))
}

fn list_cfb(path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let comp = cfb::open(path)?;
    let mut entries = Vec::new();
    let mut total_u = 0u64;
    let mut fc = 0usize;
    let mut dc = 0usize;
    for (idx, e) in comp.walk().enumerate() {
        let norm = normalize_archive_name(&e.path().to_string_lossy());
        if norm.is_empty() { continue; }
        let is_dir = e.is_storage();
        if is_dir { dc += 1; } else { fc += 1; total_u += e.len(); }
        let short = norm.rsplit('/').next().unwrap_or(&norm).to_string();
        entries.push(ArchiveEntry {
            index: idx,
            path: norm,
            raw_name_b64: String::new(),
            name: short,
            is_dir,
            size: if is_dir { 0 } else { e.len() },
            packed_size: if is_dir { 0 } else { e.len() },
            ratio: 100.0,
            method: "CFB/OLE".to_string(),
            modified: String::new(),
            crc32: 0,
            encrypted: false,
            comment: String::new(),
            attributes: 0,
        });
    }
    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: "msi".to_string(),
        format_display: "MSI / OLE CFB".to_string(),
        file_size,
        total_uncompressed: total_u,
        total_packed: file_size,
        ratio: 100.0,
        entry_count: entries.len(),
        file_count: fc,
        dir_count: dc,
        comment: String::new(),
        is_encrypted: false,
        is_split: false,
        volume_count: 1,
        supports_write: false,
        encoding_used: "utf-16".to_string(),
        entries,
        load_ms: 0.0,
    })
}

fn extract_cfb(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    fs::create_dir_all(dest)?;
    let mut comp = cfb::open(path)?;
    let paths: Vec<(String, bool)> = comp
        .walk()
        .filter_map(|e| {
            let p = e.path().to_string_lossy().to_string();
            if p == "/" { None } else { Some((p, e.is_storage())) }
        })
        .collect();
    let mut files = 0usize;
    let mut bytes = 0u64;
    for (p, is_dir) in paths {
        let Some(target) = safe_join_extract(dest, &p) else { continue };
        if is_dir {
            let _ = fs::create_dir_all(&target);
        } else {
            if let Some(parent) = target.parent() { fs::create_dir_all(parent)?; }
            let mut stream = comp.open_stream(&p)?;
            let mut out = BufWriter::with_capacity(1024 * 1024, File::create(&target)?);
            bytes += std::io::copy(&mut stream, &mut out)?;
            out.flush()?;
            files += 1;
        }
    }
    Ok((files, bytes))
}

fn list_lha(path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let mut reader = delharc::parse_file(path).map_err(|e| anyhow!("LHA error: {e}"))?;
    let mut entries = Vec::new();
    let mut total_u = 0u64;
    let mut total_p = 0u64;
    let mut idx = 0usize;
    loop {
        let hdr = reader.header();
        let name = normalize_archive_name(&hdr.parse_pathname().to_string_lossy());
        let is_dir = hdr.is_directory();
        let sz = hdr.original_size;
        let pk = hdr.compressed_size;
        total_u += sz;
        total_p += pk;
        let short = name.rsplit('/').next().unwrap_or(&name).to_string();
        entries.push(ArchiveEntry {
            index: idx,
            path: name,
            raw_name_b64: String::new(),
            name: short,
            is_dir,
            size: sz,
            packed_size: pk,
            ratio: if sz > 0 { pk as f64 / sz as f64 * 100.0 } else { 0.0 },
            method: format!("LHA {:?}", hdr.compression_method()),
            modified: String::new(),
            crc32: hdr.file_crc as u32,
            encrypted: false,
            comment: String::new(),
            attributes: 0,
        });
        idx += 1;
        if !reader.next_file().map_err(|e| anyhow!("LHA next error: {e}"))? {
            break;
        }
    }
    let count = entries.len();
    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: "lzh".to_string(),
        format_display: "LHA / LZH".to_string(),
        file_size,
        total_uncompressed: total_u,
        total_packed: total_p,
        ratio: if total_u > 0 { total_p as f64 / total_u as f64 * 100.0 } else { 0.0 },
        entry_count: count,
        file_count: count,
        dir_count: 0,
        comment: String::new(),
        is_encrypted: false,
        is_split: false,
        volume_count: 1,
        supports_write: false,
        encoding_used: "auto".to_string(),
        entries,
        load_ms: 0.0,
    })
}

fn extract_lha(path: &Path, dest: &Path) -> Result<(usize, u64)> {
    fs::create_dir_all(dest)?;
    let mut reader = delharc::parse_file(path).map_err(|e| anyhow!("LHA error: {e}"))?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    loop {
        let hdr = reader.header();
        let name = hdr.parse_pathname().to_string_lossy().to_string();
        let is_dir = hdr.is_directory();
        if let Some(target) = safe_join_extract(dest, &name) {
            if is_dir {
                let _ = fs::create_dir_all(&target);
            } else if reader.is_decoder_supported() {
                if let Some(p) = target.parent() { fs::create_dir_all(p)?; }
                let mut out = BufWriter::with_capacity(1024 * 1024, File::create(&target)?);
                bytes += std::io::copy(&mut reader, &mut out)?;
                out.flush()?;
                files += 1;
            }
        }
        if !reader.next_file().map_err(|e| anyhow!("LHA next error: {e}"))? {
            break;
        }
    }
    Ok((files, bytes))
}

// =====================================================================
// Split Volumes (.001) & External 7z Bridge for Exotic OS Disk Images
// =====================================================================
fn list_split(path: &Path) -> Result<ArchiveInfo> {
    let vols = split::count_volumes(path);
    let total_sz = split::SplitReader::open(path).map(|r| r.total_len()).unwrap_or(0);
    let inner_name = strip_archive_extensions(path.file_name().and_then(|n| n.to_str()).unwrap_or("archive"));
    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: "001".to_string(),
        format_display: format!("Split Archive ({vols} vols)"),
        file_size: total_sz,
        total_uncompressed: total_sz,
        total_packed: total_sz,
        ratio: 100.0,
        entry_count: 1,
        file_count: 1,
        dir_count: 0,
        comment: format!("{vols} parts detected"),
        is_encrypted: false,
        is_split: true,
        volume_count: vols,
        supports_write: false,
        encoding_used: "utf-8".to_string(),
        entries: vec![ArchiveEntry {
            index: 0,
            path: inner_name.clone(),
            raw_name_b64: String::new(),
            name: inner_name,
            is_dir: false,
            size: total_sz,
            packed_size: total_sz,
            ratio: 100.0,
            method: "Multi-Volume".to_string(),
            modified: String::new(),
            crc32: 0,
            encrypted: false,
            comment: String::new(),
            attributes: 0,
        }],
        load_ms: 0.0,
    })
}

fn extract_split(path: &Path, dest: &Path, opts: &ExtractOptions, progress: Arc<dyn ProgressSink>) -> Result<(usize, u64)> {
    fs::create_dir_all(dest)?;
    let joined_name = strip_archive_extensions(path.file_name().and_then(|n| n.to_str()).unwrap_or("joined.zip"));
    let tmp_joined = std::env::temp_dir().join(format!("storm_split_{}_{joined_name}", rand::random::<u32>()));
    crate::engine::zip_fast::join_split_volumes(path, &tmp_joined)?;
    let mut inner_opts = opts.clone();
    inner_opts.archive_path = tmp_joined.to_string_lossy().to_string();
    let fmt = detect_format(&tmp_joined);
    let res = if fmt != ArchiveFormat::Unknown && fmt != ArchiveFormat::SplitVolume {
        extract_archive(&inner_opts, progress)
    } else {
        let out_p = dest.join(&joined_name);
        fs::copy(&tmp_joined, &out_p)?;
        let sz = fs::metadata(&out_p).map(|m| m.len()).unwrap_or(0);
        Ok((1, sz))
    };
    let _ = fs::remove_file(&tmp_joined);
    res
}

fn list_via_external_7z(path: &Path, fmt: ArchiveFormat, password: &str) -> Result<ArchiveInfo> {
    let Some(zexe) = detect_external_7zip() else {
        return Err(anyhow!("Format '{}' requires optional 7z.exe bridge which was not detected", fmt.display_name()));
    };
    let mut cmd = Command::new(zexe);
    hide_window(&mut cmd);
    cmd.arg("l").arg("-slt");
    if !password.is_empty() {
        cmd.arg(format!("-p{password}"));
    }
    cmd.arg(path);
    let out = cmd.output()?;
    if !out.status.success() {
        return Err(anyhow!("7z list failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let file_size = fs::metadata(path)?.len();
    let mut entries = Vec::new();
    let mut cur_path = String::new();
    let mut cur_size = 0u64;
    let mut cur_pack = 0u64;
    let mut cur_dir = false;
    let mut cur_method = String::new();
    let mut cur_mod = String::new();
    let mut cur_enc = false;
    let mut in_block = false;
    let mut idx = 0usize;
    let mut total_u = 0u64;
    let mut fc = 0usize;
    let mut dc = 0usize;

    let flush = |entries: &mut Vec<ArchiveEntry>, cur_path: &mut String, cur_size: &mut u64, cur_pack: &mut u64, cur_dir: &mut bool, cur_method: &mut String, cur_mod: &mut String, cur_enc: &mut bool, idx: &mut usize, total_u: &mut u64, fc: &mut usize, dc: &mut usize| {
        if !cur_path.is_empty() && *cur_path != path.to_string_lossy() {
            let norm = normalize_archive_name(cur_path);
            let short = norm.rsplit('/').next().unwrap_or(&norm).to_string();
            if *cur_dir { *dc += 1; } else { *fc += 1; *total_u += *cur_size; }
            entries.push(ArchiveEntry {
                index: *idx,
                path: norm,
                raw_name_b64: String::new(),
                name: short,
                is_dir: *cur_dir,
                size: *cur_size,
                packed_size: *cur_pack,
                ratio: if *cur_size > 0 { *cur_pack as f64 / *cur_size as f64 * 100.0 } else { 0.0 },
                method: cur_method.clone(),
                modified: cur_mod.clone(),
                crc32: 0,
                encrypted: *cur_enc,
                comment: String::new(),
                attributes: 0,
            });
            *idx += 1;
        }
        cur_path.clear();
        *cur_size = 0;
        *cur_pack = 0;
        *cur_dir = false;
        cur_method.clear();
        cur_mod.clear();
        *cur_enc = false;
    };

    for line in text.lines() {
        let t = line.trim();
        if t == "----------" {
            in_block = true;
            continue;
        }
        if !in_block { continue; }
        if t.is_empty() {
            flush(&mut entries, &mut cur_path, &mut cur_size, &mut cur_pack, &mut cur_dir, &mut cur_method, &mut cur_mod, &mut cur_enc, &mut idx, &mut total_u, &mut fc, &mut dc);
            continue;
        }
        if let Some(v) = t.strip_prefix("Path = ") { cur_path = v.to_string(); }
        else if let Some(v) = t.strip_prefix("Size = ") { cur_size = v.parse().unwrap_or(0); }
        else if let Some(v) = t.strip_prefix("Packed Size = ") { cur_pack = v.parse().unwrap_or(0); }
        else if let Some(v) = t.strip_prefix("Folder = ") { cur_dir = v == "+"; }
        else if let Some(v) = t.strip_prefix("Method = ") { cur_method = v.to_string(); }
        else if let Some(v) = t.strip_prefix("Modified = ") { cur_mod = v.to_string(); }
        else if let Some(v) = t.strip_prefix("Encrypted = ") { cur_enc = v == "+"; }
    }
    flush(&mut entries, &mut cur_path, &mut cur_size, &mut cur_pack, &mut cur_dir, &mut cur_method, &mut cur_mod, &mut cur_enc, &mut idx, &mut total_u, &mut fc, &mut dc);

    Ok(ArchiveInfo {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
        format: fmt.as_str().to_string(),
        format_display: fmt.display_name().to_string(),
        file_size,
        total_uncompressed: total_u,
        total_packed: file_size,
        ratio: if total_u > 0 { file_size as f64 / total_u as f64 * 100.0 } else { 0.0 },
        entry_count: entries.len(),
        file_count: fc,
        dir_count: dc,
        comment: String::new(),
        is_encrypted: false,
        is_split: false,
        volume_count: 1,
        supports_write: false,
        encoding_used: "utf-16".to_string(),
        entries,
        load_ms: 0.0,
    })
}

fn extract_via_external_7z(path: &Path, dest: &Path, password: &str) -> Result<(usize, u64)> {
    let Some(zexe) = detect_external_7zip() else {
        return Err(anyhow!("External 7z bridge not available for this exotic container format"));
    };
    fs::create_dir_all(dest)?;
    let mut cmd = Command::new(zexe);
    hide_window(&mut cmd);
    cmd.arg("x").arg("-y").arg(format!("-o{}", dest.display()));
    if !password.is_empty() {
        cmd.arg(format!("-p{password}"));
    }
    cmd.arg(path);
    let out = cmd.output()?;
    if !out.status.success() {
        return Err(anyhow!("7z extract failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    let mut fc = 0usize;
    let mut bytes = 0u64;
    for e in walkdir::WalkDir::new(dest).into_iter().filter_map(|x| x.ok()) {
        if e.file_type().is_file() {
            fc += 1;
            bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
    Ok((fc, bytes))
}

#[allow(dead_code)]
fn _unused_rayon() {
    let _ = [1, 2, 3].par_iter().sum::<i32>();
}
