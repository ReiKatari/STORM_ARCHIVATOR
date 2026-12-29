use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{anyhow, Result};
use flate2::read::MultiGzDecoder;
use rayon::prelude::*;

use crate::engine::entropy::{detect_format, should_auto_store_file, ArchiveFormat};
use crate::engine::scheduler::SchedulerConfig;
use crate::engine::security::{
    detect_redundant_root_prefix, ensure_safe_extract_path, is_os_junk_entry,
    is_rar_part_filename, normalize_archive_name, plan_smart_extract, safe_join_extract,
    strip_archive_extensions, strip_entry_root_prefix, unique_collision_safe_path,
    SmartExtractPlan,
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
        ArchiveFormat::TarZst => list_tar_stream(path, crate::engine::zstd_fast::ParallelZstdReader::open(path, SchedulerConfig::from_profile(crate::engine::scheduler::ResourceProfile::Balanced, 0, 256))?, "tar.zst", "TAR.ZST")?,
        ArchiveFormat::TarGz => list_tar_stream(path, flate2::read::MultiGzDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?)), "tar.gz", "TAR.GZ")?,
        ArchiveFormat::TarXz => list_tar_stream(path, xz2::read::XzDecoder::new_multi_decoder(BufReader::with_capacity(BUF_SZ, File::open(path)?)), "tar.xz", "TAR.XZ")?,
        ArchiveFormat::TarBz2 => list_tar_stream(path, bzip2::read::MultiBzDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?)), "tar.bz2", "TAR.BZ2")?,
        ArchiveFormat::TarLz4 => list_tar_stream(path, crate::engine::lz4_fast::ParallelLz4Reader::open(path, SchedulerConfig::from_profile(crate::engine::scheduler::ResourceProfile::Balanced, 0, 256))?, "tar.lz4", "TAR.LZ4")?,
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
        ArchiveFormat::TarZst => {
            let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
            extract_tar_stream(&arch_path, crate::engine::zstd_fast::ParallelZstdReader::open(&arch_path, sched)?, opts, progress)
        }
        ArchiveFormat::TarGz => extract_tar_stream(&arch_path, flate2::read::MultiGzDecoder::new(BufReader::with_capacity(4 * 1024 * 1024, File::open(&arch_path)?)), opts, progress),
        ArchiveFormat::TarXz => extract_tar_stream(&arch_path, xz2::read::XzDecoder::new_multi_decoder(BufReader::with_capacity(BUF_SZ, File::open(&arch_path)?)), opts, progress),
        ArchiveFormat::TarBz2 => extract_tar_stream(&arch_path, bzip2::read::MultiBzDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(&arch_path)?)), opts, progress),
        ArchiveFormat::TarLz4 => {
            let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
            extract_tar_stream(&arch_path, crate::engine::lz4_fast::ParallelLz4Reader::open(&arch_path, sched)?, opts, progress)
        }
        ArchiveFormat::TarBr => extract_tar_stream(&arch_path, brotli::Decompressor::new(BufReader::with_capacity(BUF_SZ, File::open(&arch_path)?), 65536), opts, progress),
        ArchiveFormat::TarLzma | ArchiveFormat::TarLz => extract_tar_stream(&arch_path, xz2::read::XzDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(&arch_path)?)), opts, progress),
        ArchiveFormat::TarZ => extract_via_external_7z(&arch_path, &base_dest, opts),
        ArchiveFormat::TarSnappy => extract_tar_stream(&arch_path, snap::read::FrameDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(&arch_path)?)), opts, progress),
        ArchiveFormat::Zst | ArchiveFormat::Gz | ArchiveFormat::Xz | ArchiveFormat::Bz2
        | ArchiveFormat::Lz4 | ArchiveFormat::Br | ArchiveFormat::Lzma | ArchiveFormat::Snappy
        | ArchiveFormat::UnixZ | ArchiveFormat::Lzip => extract_single_stream(&arch_path, &base_dest, fmt, opts, progress),
        ArchiveFormat::Cab => extract_cab(&arch_path, &base_dest, opts, progress),
        ArchiveFormat::Ar => extract_ar(&arch_path, &base_dest),
        ArchiveFormat::Deb => extract_deb(&arch_path, &base_dest),
        ArchiveFormat::Rpm => rpm::extract_rpm(&arch_path, &base_dest),
        ArchiveFormat::Cpio => cpio::extract_cpio(&arch_path, &base_dest),
        ArchiveFormat::Iso => iso9660::extract_iso(&arch_path, &base_dest),
        ArchiveFormat::Cfb => extract_cfb(&arch_path, &base_dest),
        ArchiveFormat::Lha => extract_lha(&arch_path, &base_dest),
        ArchiveFormat::Arj => arj::extract_arj(&arch_path, &base_dest)
            .or_else(|_| extract_via_external_7z(&arch_path, &base_dest, opts)),
        ArchiveFormat::Xar => xar::extract_xar_raw_toc(&arch_path, &base_dest)
            .or_else(|_| extract_via_external_7z(&arch_path, &base_dest, opts)),
        ArchiveFormat::ArchLtar => arch::extract_ltar(&arch_path, &base_dest),
        ArchiveFormat::SeaArc => arch::extract_sea_arc(&arch_path, &base_dest)
            .or_else(|_| arch::extract_freearc(&arch_path, &base_dest, &opts.password)),
        ArchiveFormat::FreeArc => arch::extract_freearc(&arch_path, &base_dest, &opts.password)
            .or_else(|_| arch::extract_sea_arc(&arch_path, &base_dest))
            .or_else(|_| extract_via_external_7z(&arch_path, &base_dest, opts)),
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
            extract_via_external_7z(&arch_path, &base_dest, opts)
        }
        ArchiveFormat::Unknown => extract_via_external_7z(&arch_path, &base_dest, opts)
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
            pack_tar_zst(opts, opts.level, sched.threads, progress)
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
            let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
            let f = File::create(&out_path)?;
            let enc = crate::engine::bz2_fast::ParallelBz2Writer::new(BufWriter::with_capacity(BUF_SZ, f), opts.level.clamp(1, 9), sched)?;
            let res = write_tar_into(opts, enc, progress)?;
            let mut inner = res.finish()?;
            inner.flush()?;
            Ok(fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0))
        }
        "tar.lz4" | "tlz4" => {
            let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
            let f = File::create(&out_path)?;
            let enc = crate::engine::lz4_fast::ParallelLz4Writer::new(BufWriter::with_capacity(BUF_SZ, f), sched, opts.smart_auto_store)?;
            let res = write_tar_into(opts, enc, progress)?;
            let mut inner = res.finish()?;
            inner.flush()?;
            Ok(fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0))
        }
        "tar.br" | "tbr" => {
            let q = match opts.level {
                0 | 1 => 1,
                2 => 2,
                3 => 4,
                4 => 6,
                5 => 9,
                _ => 11,
            };
            let lgwin = if opts.level >= 5 { 24 } else { 22 };
            let f = File::create(&out_path)?;
            let enc = brotli::CompressorWriter::new(BufWriter::with_capacity(BUF_SZ, f), 65536, q, lgwin);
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
        "rar" => crate::engine::rar5_fast::pack_rar5_fast(opts, progress),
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
        ArchiveFormat::TarZst => test_tar_mem(crate::engine::zstd_fast::ParallelZstdReader::open(path, SchedulerConfig::from_profile(profile, 0, 512))?, progress),
        ArchiveFormat::TarGz => test_tar_mem(flate2::read::MultiGzDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?)), progress),
        ArchiveFormat::TarXz => test_tar_mem(xz2::read::XzDecoder::new_multi_decoder(BufReader::with_capacity(BUF_SZ, File::open(path)?)), progress),
        ArchiveFormat::TarBz2 => test_tar_mem(bzip2::read::MultiBzDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?)), progress),
        ArchiveFormat::TarLz4 => test_tar_mem(crate::engine::lz4_fast::ParallelLz4Reader::open(path, SchedulerConfig::from_profile(profile, 0, 512))?, progress),
        ArchiveFormat::TarBr => test_tar_mem(brotli::Decompressor::new(BufReader::with_capacity(BUF_SZ, File::open(path)?), 65536), progress),
        ArchiveFormat::TarSnappy => test_tar_mem(snap::read::FrameDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?)), progress),
        ArchiveFormat::Zst => {
            let mut dec = zstd::stream::read::Decoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?))?;
            let _ = dec.window_log_max(27);
            test_stream_mem(dec)
        }
        ArchiveFormat::Gz => test_stream_mem(MultiGzDecoder::new(BufReader::with_capacity(BUF_SZ, File::open(path)?))),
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
    let f = File::open(path)?;
    let len = f.metadata()?.len();
    if len == 0 {
        return Ok((0, Vec::new()));
    }
    let mmap = unsafe { memmap2::Mmap::map(&f)? };
    let mut cur = std::io::Cursor::new(&mmap[..]);
    let archive = sevenz_rust2::Archive::read(&mut cur, &pw)
        .map_err(|e| anyhow!("7z open error: {e}"))?;
    let total_files = archive.files.iter().filter(|e| !e.is_directory).count();
    let total_bytes: u64 = archive.files.iter().map(|e| e.size).sum();
    let num_blocks = archive.blocks.len();
    let logical = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let count = std::sync::atomic::AtomicUsize::new(0);
    let bytes = std::sync::atomic::AtomicU64::new(0);
    let errs: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

    if num_blocks >= 2 {
        let per_blk = (logical / num_blocks).max(1) as u32;
        (0..num_blocks).into_par_iter().for_each(|bi| {
            let mut local_cur = std::io::Cursor::new(&mmap[..]);
            let dec = sevenz_rust2::BlockDecoder::new(per_blk, bi, &archive, &pw, &mut local_cur);
            let res = dec.for_each_entries(&mut |entry, r| {
                if !progress.check_control() { return Ok(false); }
                if !entry.is_directory {
                    let n = std::io::copy(r, &mut std::io::sink())?;
                    let c = count.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    let b = bytes.fetch_add(n, std::sync::atomic::Ordering::Relaxed) + n;
                    progress.on_progress(b, total_bytes, c, total_files, &entry.name);
                }
                Ok(true)
            });
            if let Err(e) = res {
                if let Ok(mut g) = errs.lock() { g.push(e.to_string()); }
            }
        });
    } else if num_blocks == 1 {
        let dec = sevenz_rust2::BlockDecoder::new(logical.min(16) as u32, 0, &archive, &pw, &mut cur);
        let res = dec.for_each_entries(&mut |entry, r| {
            if !progress.check_control() { return Ok(false); }
            if !entry.is_directory {
                let n = std::io::copy(r, &mut std::io::sink())?;
                let c = count.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                let b = bytes.fetch_add(n, std::sync::atomic::Ordering::Relaxed) + n;
                progress.on_progress(b, total_bytes, c, total_files, &entry.name);
            }
            Ok(true)
        });
        if let Err(e) = res {
            if let Ok(mut g) = errs.lock() { g.push(e.to_string()); }
        }
    }
    Ok((count.load(std::sync::atomic::Ordering::Relaxed), errs.into_inner().unwrap_or_default()))
}

/// Extract a single archive entry's bytes into memory (used by Quick Preview, Zero-Disk RAM Streaming, and Virtual Run).
pub fn extract_entry_bytes(
    path: &Path,
    entry_path: &str,
    password: &str,
    encoding: Option<&str>,
    max_bytes: usize,
) -> Result<(Vec<u8>, u64, bool)> {
    let fmt = detect_format(path);
    match fmt {
        ArchiveFormat::Zip => extract_zip_entry_bytes(path, entry_path, password, encoding, max_bytes),
        ArchiveFormat::SevenZ => {
            let pw = if password.is_empty() { sevenz_rust2::Password::empty() } else { sevenz_rust2::Password::from(password) };
            let f = File::open(path)?;
            let mmap = unsafe { memmap2::Mmap::map(&f)? };
            let mut cur = std::io::Cursor::new(&mmap[..]);
            let archive = sevenz_rust2::Archive::read(&mut cur, &pw).map_err(|e| anyhow!("7z error: {e}"))?;
            let target = normalize_archive_name(entry_path).to_ascii_lowercase();
            let file_idx = archive
                .files
                .iter()
                .position(|e| normalize_archive_name(&e.name).to_ascii_lowercase() == target)
                .ok_or_else(|| anyhow!("Entry not found: {entry_path}"))?;
            let target_sz = archive.files[file_idx].size;
            if target_sz == 0 || !archive.files[file_idx].has_stream {
                Ok((Vec::new(), 0, false))
            } else if let Some(bi) = archive.stream_map.file_block_index.get(file_idx).copied().flatten() {
                let mut found = None;
                let dec = sevenz_rust2::BlockDecoder::new(4, bi, &archive, &pw, &mut cur);
                let dec_res = dec.for_each_entries(&mut |entry, r| {
                    if normalize_archive_name(&entry.name).to_ascii_lowercase() == target {
                        let mut buf = Vec::new();
                        r.take(max_bytes as u64).read_to_end(&mut buf)?;
                        found = Some((buf, entry.size, entry.size > max_bytes as u64));
                        return Ok(false);
                    }
                    Ok(true)
                });
                if let Some(res) = found {
                    Ok(res)
                } else if let Err(e) = dec_res {
                    Err(anyhow!("7z entry decode error for '{entry_path}': {e}"))
                } else {
                    Err(anyhow!("Entry not found: {entry_path}"))
                }
            } else {
                Ok((Vec::new(), 0, false))
            }
        }
        ArchiveFormat::Rar => {
            let target = normalize_archive_name(entry_path).to_ascii_lowercase();
            let mut cur = if password.is_empty() {
                unrar::Archive::new(path).open_for_processing()
            } else {
                unrar::Archive::with_password(path, password).open_for_processing()
            }
            .map_err(|e| anyhow!("RAR open error: {e}"))?;
            let mut found = None;
            while let Some(header) = cur.read_header().map_err(|e| anyhow!("RAR read error: {e}"))? {
                let norm = normalize_archive_name(&header.entry().filename.to_string_lossy().replace('\\', "/")).to_ascii_lowercase();
                if norm == target && !header.entry().is_directory() {
                    let sz = header.entry().unpacked_size;
                    // Guard against OOM / RAR-bomb when previewing or streaming huge compressed entries
                    if sz > max_bytes as u64 {
                        return Ok((Vec::new(), sz, true));
                    }
                    let (mut data, _) = header.read().map_err(|e| anyhow!("RAR preview read error: {e}"))?;
                    let trunc = data.len() > max_bytes || sz > max_bytes as u64;
                    if data.len() > max_bytes {
                        data.truncate(max_bytes);
                    }
                    found = Some((data, sz, trunc));
                    break;
                }
                cur = header.skip().map_err(|e| anyhow!("RAR skip error: {e}"))?;
            }
            found.ok_or_else(|| anyhow!("Entry not found: {entry_path}"))
        }
        ArchiveFormat::Tar | ArchiveFormat::TarZst | ArchiveFormat::TarGz | ArchiveFormat::TarXz
        | ArchiveFormat::TarBz2 | ArchiveFormat::TarLz4 | ArchiveFormat::TarBr | ArchiveFormat::TarSnappy => {
            preview_tar_mem(path, fmt, entry_path, max_bytes)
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
            if let Err(e) = extract_archive(&opts, Arc::new(NoopProgress)) {
                let _ = fs::remove_dir_all(&tmp);
                return Err(anyhow!(
                    "Failed extracting entry '{entry_path}' from {}: {e}",
                    path.display()
                ));
            }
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
                f.take(max_bytes as u64).read_to_end(&mut buf)?;
                Ok((buf, sz, sz > max_bytes as u64))
            } else {
                Err(anyhow!("Could not extract entry: {entry_path}"))
            };
            let _ = fs::remove_dir_all(&tmp);
            data
        }
    }
}

/// Extract a single file inside an archive into memory for live Preview Pane.
/// Never truncates images (reads up to 64 MB and cleanly downscales large bitmaps for crisp, complete preview).
pub fn preview_entry(path: &Path, entry_path: &str, password: &str, encoding: Option<&str>) -> Result<PreviewPayload> {
    const MAX_TEXT_PREVIEW: usize = 2 * 1024 * 1024;
    const MAX_IMAGE_PREVIEW: usize = 64 * 1024 * 1024;

    let file_name = entry_path.rsplit('/').next().unwrap_or(entry_path).to_string();
    let ext = Path::new(&file_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let is_image = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "svg" | "avif");
    let is_video = matches!(ext.as_str(), "mp4" | "m4v" | "webm" | "mov" | "ogv");
    let is_audio = matches!(ext.as_str(), "mp3" | "wav" | "ogg" | "oga" | "flac" | "m4a" | "aac" | "opus");
    let is_pdf = ext == "pdf";
    let is_html = matches!(ext.as_str(), "html" | "htm");

    // For video/audio/pdf, avoid base64-encoding megabytes into JSON: UI streams directly via `/api/archive/stream` (0 bytes on disk!)
    if is_video || is_audio || is_pdf {
        let info = list_archive(path, encoding, password)?;
        let target = normalize_archive_name(entry_path).to_ascii_lowercase();
        let full_size = info
            .entries
            .iter()
            .find(|e| normalize_archive_name(&e.path).to_ascii_lowercase() == target)
            .map(|e| e.size)
            .unwrap_or(0);
        let kind = if is_video { "video" } else if is_audio { "audio" } else { "pdf" };
        return Ok(PreviewPayload {
            entry_path: entry_path.to_string(),
            file_name,
            size: full_size,
            kind: kind.to_string(),
            mime: crate::engine::vrun::mime_for_ext(&ext).to_string(),
            content: String::new(),
            truncated: false,
            width: 0,
            height: 0,
            streamable: true,
        });
    }

    let max_bytes = if is_image { MAX_IMAGE_PREVIEW } else { MAX_TEXT_PREVIEW };
    let (bytes, full_size, truncated) = extract_entry_bytes(path, entry_path, password, encoding, max_bytes)?;

    use base64::Engine;
    if is_image {
        let mut mime = crate::engine::vrun::mime_for_ext(&ext).to_string();
        let mut width = 0u32;
        let mut height = 0u32;
        let mut out_bytes = bytes;

        // Keep vector SVG and small animated GIF intact; decode & cleanly normalize/resize large raster images
        if ext != "svg" && !(ext == "gif" && out_bytes.len() <= 8 * 1024 * 1024) {
            if let Ok(dyn_img) = image::load_from_memory(&out_bytes) {
                width = dyn_img.width();
                height = dyn_img.height();
                let needs_reencode = out_bytes.len() > 1_500_000
                    || width > 1800
                    || height > 1800
                    || matches!(ext.as_str(), "bmp" | "ico");
                if needs_reencode {
                    let resized = if width > 1600 || height > 1600 {
                        dyn_img.resize(1600, 1600, image::imageops::FilterType::Triangle)
                    } else {
                        dyn_img
                    };
                    let mut enc_buf = Vec::with_capacity(256 * 1024);
                    let mut cur = std::io::Cursor::new(&mut enc_buf);
                    let has_alpha = resized.color().has_alpha();
                    if has_alpha {
                        if resized.write_to(&mut cur, image::ImageFormat::Png).is_ok() && !enc_buf.is_empty() {
                            out_bytes = enc_buf;
                            mime = "image/png".to_string();
                        }
                    } else if resized.to_rgb8().write_to(&mut cur, image::ImageFormat::Jpeg).is_ok() && !enc_buf.is_empty() {
                        out_bytes = enc_buf;
                        mime = "image/jpeg".to_string();
                    }
                }
            }
        }

        return Ok(PreviewPayload {
            entry_path: entry_path.to_string(),
            file_name,
            size: full_size,
            kind: "image".to_string(),
            mime,
            content: base64::engine::general_purpose::STANDARD.encode(&out_bytes),
            truncated,
            width,
            height,
            streamable: true,
        });
    }

    let is_probably_text = !bytes.iter().take(4096).any(|&b| b == 0);
    if is_probably_text {
        let text = String::from_utf8_lossy(&bytes).into_owned();
        Ok(PreviewPayload {
            entry_path: entry_path.to_string(),
            file_name,
            size: full_size,
            kind: if is_html { "html".to_string() } else { "text".to_string() },
            mime: if is_html { "text/html".to_string() } else { "text/plain".to_string() },
            content: text,
            truncated,
            width: 0,
            height: 0,
            streamable: is_html,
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
            width: 0,
            height: 0,
            streamable: false,
        })
    }
}

// =====================================================================
// 7-ZIP (sevenz-rust2)
// =====================================================================
fn sevenz_block_method_label(block: &sevenz_rust2::Block) -> (String, bool) {
    let mut is_enc = false;
    let mut codec_name = "7z".to_string();
    for c in &block.coders {
        match c.encoder_method_id() {
            [0x06, 0xF1, 0x07, 0x01] => is_enc = true,
            [0x00] => codec_name = "Copy".to_string(),
            [0x21] => codec_name = "LZMA2".to_string(),
            [0x03, 0x01, 0x01] => codec_name = "LZMA".to_string(),
            [0x04, 0xF7, 0x11, 0x01] => codec_name = "ZSTD".to_string(),
            [0x04, 0xF7, 0x11, 0x04] => codec_name = "LZ4".to_string(),
            [0x04, 0xF7, 0x11, 0x02] => codec_name = "Brotli".to_string(),
            [0x04, 0x01, 0x08] => codec_name = "Deflate".to_string(),
            [0x04, 0x02, 0x02] => codec_name = "BZip2".to_string(),
            [0x03, 0x04, 0x01] => codec_name = "PPMd".to_string(),
            _ => {}
        }
    }
    let lbl = if is_enc { format!("{codec_name}+AES") } else { codec_name };
    (lbl, is_enc)
}

fn nt_time_to_iso(nt: sevenz_rust2::NtTime) -> String {
    let st = std::time::SystemTime::from(nt);
    let dt: chrono::DateTime<chrono::Local> = st.into();
    if dt.format("%Y").to_string().parse::<i32>().unwrap_or(0) >= 1971 {
        dt.format("%Y-%m-%d %H:%M").to_string()
    } else {
        String::new()
    }
}

fn list_7z(path: &Path, password: &str) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(path)?.len();
    let pw = if password.is_empty() {
        sevenz_rust2::Password::empty()
    } else {
        sevenz_rust2::Password::from(password)
    };
    let reader = sevenz_rust2::ArchiveReader::open(path, pw)
        .map_err(|e| anyhow!("7z open error: {e}"))?;
    let archive = reader.archive();
    let block_meta: Vec<(String, bool)> = archive.blocks.iter().map(sevenz_block_method_label).collect();
    let mut entries = Vec::new();
    let mut total_u = 0u64;
    let mut fc = 0usize;
    let mut dc = 0usize;
    let mut any_enc = !password.is_empty();

    for (idx, e) in archive.files.iter().enumerate() {
        let norm = normalize_archive_name(&e.name);
        let short = norm.rsplit('/').next().unwrap_or(&norm).to_string();
        if e.is_directory { dc += 1; } else { fc += 1; total_u += e.size; }
        let (method, blk_enc) = archive
            .stream_map
            .file_block_index
            .get(idx)
            .copied()
            .flatten()
            .and_then(|bi| block_meta.get(bi))
            .cloned()
            .unwrap_or_else(|| ("7z".to_string(), false));
        if blk_enc { any_enc = true; }
        let modified = if e.has_last_modified_date { nt_time_to_iso(e.last_modified_date) } else { String::new() };
        entries.push(ArchiveEntry {
            index: idx,
            path: norm,
            raw_name_b64: String::new(),
            name: short,
            is_dir: e.is_directory,
            size: e.size,
            packed_size: 0,
            ratio: 0.0,
            method,
            modified,
            crc32: e.crc as u32,
            encrypted: blk_enc || !password.is_empty(),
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
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
    })
}

fn extract_7z(opts: &ExtractOptions, progress: Arc<dyn ProgressSink>) -> Result<(usize, u64)> {
    let arch_path = Path::new(&opts.archive_path);
    let pw = if opts.password.is_empty() {
        sevenz_rust2::Password::empty()
    } else {
        sevenz_rust2::Password::from(opts.password.as_str())
    };
    let f = File::open(arch_path)?;
    let arch_size = f.metadata()?.len();
    if arch_size == 0 {
        return Ok((0, 0));
    }
    let mmap = unsafe { memmap2::Mmap::map(&f)? };
    let mut cur = std::io::Cursor::new(&mmap[..]);
    let archive = sevenz_rust2::Archive::read(&mut cur, &pw)
        .map_err(|e| anyhow!("7z open error: {e}"))?;

    let sel: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| normalize_archive_name(s).to_ascii_lowercase())
        .collect();

    let mut active_names = Vec::new();
    let mut total_files = 0usize;
    let mut total_bytes = 0u64;
    for entry in &archive.files {
        let norm = normalize_archive_name(&entry.name);
        if is_os_junk_entry(&norm) {
            continue;
        }
        if !sel.is_empty() {
            let nl = norm.to_ascii_lowercase();
            if !sel.contains(&nl) && !sel.iter().any(|p| nl.starts_with(&format!("{p}/"))) {
                continue;
            }
        }
        if !entry.is_directory {
            total_files += 1;
            total_bytes += entry.size;
        }
        active_names.push(norm);
    }

    let base_dest = PathBuf::from(&opts.dest_dir);
    let arch_name = arch_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("archive");
    let plan = if opts.smart_extract {
        plan_smart_extract(&base_dest, arch_name, &active_names, opts.overwrite, false)
    } else {
        SmartExtractPlan {
            strip_prefix: detect_redundant_root_prefix(&base_dest, &active_names),
            target_dir: base_dest,
            is_single_file: false,
        }
    };
    fs::create_dir_all(&plan.target_dir)?;
    let base_canon = fs::canonicalize(&plan.target_dir).unwrap_or_else(|_| plan.target_dir.clone());

    // Pre-create all needed directories once to avoid repeated syscalls across workers
    let mut dirs_to_make = HashSet::<PathBuf>::new();
    for entry in &archive.files {
        let norm = normalize_archive_name(&entry.name);
        if is_os_junk_entry(&norm) {
            continue;
        }
        if !sel.is_empty() {
            let nl = norm.to_ascii_lowercase();
            if !sel.contains(&nl) && !sel.iter().any(|p| nl.starts_with(&format!("{p}/"))) {
                continue;
            }
        }
        let rel = strip_entry_root_prefix(&norm, &plan.strip_prefix);
        if rel.is_empty() {
            continue;
        }
        let out_p = ensure_safe_extract_path(&base_canon, rel).map_err(|e| anyhow!(e))?;
        if entry.is_directory {
            dirs_to_make.insert(out_p);
        } else if let Some(parent) = out_p.parent() {
            dirs_to_make.insert(parent.to_path_buf());
        }
    }
    for d in dirs_to_make {
        fs::create_dir_all(d)?;
    }

    let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
    let num_blocks = archive.blocks.len();
    let files_done = std::sync::atomic::AtomicUsize::new(0);
    let bytes_done = std::sync::atomic::AtomicU64::new(0);
    let overwrite = opts.overwrite;
    let preserve_ts = opts.preserve_timestamps;

    if num_blocks >= 2 {
        let pool = sched.build_pool()?;
        let per_blk_threads = (sched.threads / num_blocks).max(1).min(8) as u32;
        let first_err: std::sync::Mutex<Option<anyhow::Error>> = std::sync::Mutex::new(None);
        pool.install(|| {
            (0..num_blocks).into_par_iter().for_each(|bi| {
                if first_err.lock().map(|g| g.is_some()).unwrap_or(false) {
                    return;
                }
                let mut local_cur = std::io::Cursor::new(&mmap[..]);
                let dec = sevenz_rust2::BlockDecoder::new(per_blk_threads, bi, &archive, &pw, &mut local_cur);
                let mut copy_buf = vec![0u8; 512 * 1024];
                let res = dec.for_each_entries(&mut |entry, r| {
                    if !progress.check_control() {
                        return Ok(false);
                    }
                    if entry.is_directory {
                        return Ok(true);
                    }
                    let norm = normalize_archive_name(&entry.name);
                    if is_os_junk_entry(&norm) {
                        let _ = std::io::copy(r, &mut std::io::sink());
                        return Ok(true);
                    }
                    if !sel.is_empty() {
                        let nl = norm.to_ascii_lowercase();
                        if !sel.contains(&nl) && !sel.iter().any(|p| nl.starts_with(&format!("{p}/"))) {
                            let _ = std::io::copy(r, &mut std::io::sink());
                            return Ok(true);
                        }
                    }
                    let rel = strip_entry_root_prefix(&norm, &plan.strip_prefix);
                    if rel.is_empty() {
                        let _ = std::io::copy(r, &mut std::io::sink());
                        return Ok(true);
                    }
                    let mut out_p = ensure_safe_extract_path(&base_canon, rel)
                        .map_err(|msg| std::io::Error::new(std::io::ErrorKind::PermissionDenied, msg))?;
                    if !overwrite && out_p.exists() {
                        if plan.is_single_file {
                            out_p = unique_collision_safe_path(&out_p);
                        } else {
                            let _ = std::io::copy(r, &mut std::io::sink());
                            files_done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            return Ok(true);
                        }
                    }
                    let mtime_opt = if preserve_ts && entry.has_last_modified_date {
                        Some(std::time::SystemTime::from(entry.last_modified_date))
                    } else {
                        None
                    };
                    let mut out_f = File::create(&out_p)?;
                    if entry.size > 0 && entry.size <= 16 * 1024 * 1024 {
                        let mut data = Vec::with_capacity(entry.size as usize);
                        let n = r.read_to_end(&mut data)? as u64;
                        out_f.write_all(&data)?;
                        if let Some(st) = mtime_opt {
                            let _ = out_f.set_modified(st);
                        }
                        let fd = files_done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                        let bd = bytes_done.fetch_add(n, std::sync::atomic::Ordering::Relaxed) + n;
                        progress.on_progress(bd, total_bytes, fd, total_files, &norm);
                    } else {
                        let mut bw = BufWriter::with_capacity(BUF_SZ, out_f);
                        let mut n_total = 0u64;
                        loop {
                            let n = r.read(&mut copy_buf)?;
                            if n == 0 { break; }
                            bw.write_all(&copy_buf[..n])?;
                            n_total += n as u64;
                        }
                        bw.flush()?;
                        if let Some(st) = mtime_opt {
                            if let Ok(f_inner) = bw.into_inner() {
                                let _ = f_inner.set_modified(st);
                            }
                        }
                        let fd = files_done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                        let bd = bytes_done.fetch_add(n_total, std::sync::atomic::Ordering::Relaxed) + n_total;
                        progress.on_progress(bd, total_bytes, fd, total_files, &norm);
                    }
                    Ok(true)
                });
                if let Err(e) = res {
                    if let Ok(mut g) = first_err.lock() {
                        if g.is_none() { *g = Some(anyhow!("7z extract error: {e}")); }
                    }
                }
            });
        });
        if let Some(e) = first_err.into_inner().ok().flatten() {
            return Err(e);
        }
    } else if num_blocks == 1 {
        let pool = sched.build_pool()?;
        let num_workers = sched.threads.clamp(1, 8);
        let (tx, rx) = crossbeam_channel::bounded::<(PathBuf, Vec<u8>, Option<std::time::SystemTime>)>((num_workers * 4).clamp(16, 96));
        let write_err: std::sync::Arc<std::sync::Mutex<Option<String>>> = std::sync::Arc::new(std::sync::Mutex::new(None));
        let we_c = write_err.clone();
        let dec = sevenz_rust2::BlockDecoder::new(sched.threads.min(16) as u32, 0, &archive, &pw, &mut cur);
        let pipe_res = std::thread::scope(|scope| -> Result<()> {
            let wh = scope.spawn(move || {
                pool.scope(|s| {
                    for _ in 0..num_workers {
                        let rx_c = rx.clone();
                        let we_w = we_c.clone();
                        s.spawn(move |_| {
                            while let Ok((p, data, mtime_opt)) = rx_c.recv() {
                                let wres = (|| -> std::io::Result<()> {
                                    let mut f = File::create(&p)?;
                                    f.write_all(&data)?;
                                    if let Some(st) = mtime_opt {
                                        let _ = f.set_modified(st);
                                    }
                                    Ok(())
                                })();
                                if let Err(e) = wres {
                                    if let Ok(mut g) = we_w.lock() {
                                        if g.is_none() { *g = Some(e.to_string()); }
                                    }
                                }
                            }
                        });
                    }
                });
            });
            let dec_res = dec.for_each_entries(&mut |entry, r| {
                if !progress.check_control() { return Ok(false); }
                if entry.is_directory { return Ok(true); }
                let norm = normalize_archive_name(&entry.name);
                if is_os_junk_entry(&norm) {
                    let _ = std::io::copy(r, &mut std::io::sink());
                    return Ok(true);
                }
                if !sel.is_empty() {
                    let nl = norm.to_ascii_lowercase();
                    if !sel.contains(&nl) && !sel.iter().any(|p| nl.starts_with(&format!("{p}/"))) {
                        let _ = std::io::copy(r, &mut std::io::sink());
                        return Ok(true);
                    }
                }
                let rel = strip_entry_root_prefix(&norm, &plan.strip_prefix);
                if rel.is_empty() {
                    let _ = std::io::copy(r, &mut std::io::sink());
                    return Ok(true);
                }
                let mut out_p = ensure_safe_extract_path(&base_canon, rel)
                    .map_err(|msg| std::io::Error::new(std::io::ErrorKind::PermissionDenied, msg))?;
                if !overwrite && out_p.exists() {
                    if plan.is_single_file {
                        out_p = unique_collision_safe_path(&out_p);
                    } else {
                        let _ = std::io::copy(r, &mut std::io::sink());
                        files_done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        return Ok(true);
                    }
                }
                let mtime_opt = if preserve_ts && entry.has_last_modified_date {
                    Some(std::time::SystemTime::from(entry.last_modified_date))
                } else {
                    None
                };
                if entry.size <= 16 * 1024 * 1024 {
                    let mut buf = Vec::with_capacity(entry.size as usize);
                    let n = r.read_to_end(&mut buf)? as u64;
                    let _ = tx.send((out_p, buf, mtime_opt));
                    let fd = files_done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    let bd = bytes_done.fetch_add(n, std::sync::atomic::Ordering::Relaxed) + n;
                    progress.on_progress(bd, total_bytes, fd, total_files, &norm);
                } else {
                    let mut bw = BufWriter::with_capacity(BUF_SZ, File::create(&out_p)?);
                    let n = std::io::copy(r, &mut bw)?;
                    bw.flush()?;
                    if let Some(st) = mtime_opt {
                        if let Ok(f_inner) = bw.into_inner() {
                            let _ = f_inner.set_modified(st);
                        }
                    }
                    let fd = files_done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    let bd = bytes_done.fetch_add(n, std::sync::atomic::Ordering::Relaxed) + n;
                    progress.on_progress(bd, total_bytes, fd, total_files, &norm);
                }
                Ok(true)
            });
            drop(tx);
            let _ = wh.join();
            dec_res.map_err(|e| anyhow!("7z extract error: {e}"))?;
            Ok(())
        });
        pipe_res?;
        if let Some(msg) = write_err.lock().ok().and_then(|g| g.clone()) {
            return Err(anyhow!("7z write error: {msg}"));
        }
    }

    Ok((
        files_done.load(std::sync::atomic::Ordering::Relaxed),
        bytes_done.load(std::sync::atomic::Ordering::Relaxed),
    ))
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

enum SevenzEntrySource {
    Mem(std::io::Cursor<Vec<u8>>),
    Disk(LazyFileReader),
}

impl Read for SevenzEntrySource {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Mem(c) => c.read(buf),
            Self::Disk(d) => d.read(buf),
        }
    }
}

fn pack_7z(opts: &PackOptions, progress: Arc<dyn ProgressSink>) -> Result<u64> {
    let method_lower = opts.method.to_ascii_lowercase();
    if opts.password.is_empty() && matches!(method_lower.as_str(), "" | "lzma2" | "store") {
        return crate::engine::sevenz_fast::pack_7z_parallel(opts, progress);
    }
    let out_path = Path::new(&opts.output_path);
    let (items, total_bytes) = collect_sources(&opts.sources, &opts.base_dir, &opts.excludes)?;
    let files_total = items.iter().filter(|i| !i.is_dir).count();
    let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
    let pool = sched.build_pool()?;

    let out_file = BufWriter::with_capacity(4 * 1024 * 1024, File::create(out_path)?);
    let mut writer = sevenz_rust2::ArchiveWriter::new(out_file)
        .map_err(|e| anyhow!("7z create error: {e}"))?;

    let method_lower = opts.method.to_ascii_lowercase();
    let mut dirs_and_empty = Vec::new();
    let mut non_empty_files = Vec::new();
    for item in items {
        if item.is_dir || item.size == 0 {
            dirs_and_empty.push(item);
        } else {
            non_empty_files.push(item);
        }
    }

    // Parallel Rayon Smart Auto-Store pre-classification (avoids breaking solid blocks!)
    let mut stored_files = Vec::new();
    let mut comp_files = Vec::new();
    if opts.smart_auto_store && method_lower != "store" {
        let classified: Vec<(bool, crate::engine::zip_fast::DiskItem)> = pool.install(|| {
            non_empty_files
                .into_par_iter()
                .map(|item| {
                    let is_store = open_seq_read(&item.full_path)
                        .map(|mut f| should_auto_store_file(&item.full_path, &mut f, item.size))
                        .unwrap_or(false);
                    (is_store, item)
                })
                .collect()
        });
        for (is_store, item) in classified {
            if is_store { stored_files.push(item); } else { comp_files.push(item); }
        }
    } else if method_lower == "store" {
        stored_files = non_empty_files;
    } else {
        comp_files = non_empty_files;
    }

    // Sort compressible files by (extension, size) for higher solid ratio & faster match finding
    comp_files.sort_unstable_by(|a, b| {
        let ext_a = a.full_path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let ext_b = b.full_path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        ext_a.cmp(&ext_b).then_with(|| a.size.cmp(&b.size))
    });

    let total_comp_bytes: u64 = comp_files.iter().map(|i| i.size).sum();
    let use_solid = opts.solid && method_lower != "store" && comp_files.len() > 1;
    let num_blocks = if use_solid && total_comp_bytes >= 4 * 1024 * 1024 {
        (sched.threads / 2).clamp(2, 8).min(comp_files.len())
    } else {
        1
    };
    let target_block_bytes = (total_comp_bytes / num_blocks.max(1) as u64).max(1);

    let mut copy_methods = vec![sevenz_rust2::EncoderConfiguration::new(sevenz_rust2::EncoderMethod::COPY)];
    let mut comp_methods = Vec::new();
    match method_lower.as_str() {
        "store" => comp_methods.push(sevenz_rust2::EncoderConfiguration::new(sevenz_rust2::EncoderMethod::COPY)),
        "zstd" => comp_methods.push(sevenz_rust2::encoder_options::ZstandardOptions::from_level(crate::engine::zstd_fast::map_ui_level_to_zstd(opts.level) as u32).into()),
        "bzip2" => comp_methods.push(sevenz_rust2::encoder_options::Bzip2Options::from_level(match opts.level { 0 | 1 => 1, 2 => 3, 3 => 5, 4 => 7, _ => 9 }).into()),
        "deflate" => comp_methods.push(sevenz_rust2::encoder_options::DeflateOptions::from_level(match opts.level { 0 => 0, 1 => 1, 2 => 3, 3 => 5, 4 => 7, _ => 9 }).into()),
        "brotli" => comp_methods.push(sevenz_rust2::encoder_options::BrotliOptions::from_quality_window(match opts.level { 0 | 1 => 1, 2 => 3, 3 => 5, 4 => 7, 5 => 9, _ => 11 }, if opts.level >= 5 { 24 } else { 22 }).into()),
        "lz4" => comp_methods.push(sevenz_rust2::encoder_options::Lz4Options::default().into()),
        "ppmd" => comp_methods.push(sevenz_rust2::encoder_options::PpmdOptions::from_level(match opts.level { 0 | 1 => 1, 2 => 3, 3 => 5, 4 => 7, 5 => 8, _ => 9 }).into()),
        _ => {
            let (preset, dict_size) = match opts.level {
                0 | 1 => (1u32, 512 * 1024u32),
                2 => (1u32, 1024 * 1024u32),
                3 => (3u32, 4 * 1024 * 1024u32),
                4 => (5u32, 16 * 1024 * 1024u32),
                5 => (7u32, 32 * 1024 * 1024u32),
                _ => (9u32, 64 * 1024 * 1024u32),
            };
            let mt_threads = sched.threads.min(16) as u32;
            let chunk_size = (target_block_bytes / mt_threads.max(1) as u64)
                .clamp(dict_size as u64, (dict_size as u64 * 2).max(4 * 1024 * 1024));
            let mut lzma2 = sevenz_rust2::encoder_options::Lzma2Options::from_level_mt(preset, mt_threads, chunk_size);
            lzma2.set_dictionary_size(dict_size);
            comp_methods.push(lzma2.into());
        }
    }
    if !opts.password.is_empty() {
        writer.set_encrypt_header(opts.encrypt_headers);
        let aes = sevenz_rust2::encoder_options::AesEncoderOptions::new(opts.password.as_str().into());
        comp_methods.insert(0, aes.clone().into());
        copy_methods.insert(0, aes.into());
    }

    let mut done_bytes = 0u64;
    let mut done_files = 0usize;

    // 1. Dirs and empty files
    for item in dirs_and_empty {
        if !progress.check_control() { return Err(anyhow!("Cancelled")); }
        let mut entry = sevenz_rust2::ArchiveEntry::from_path(&item.full_path, item.archive_name.clone());
        if item.is_dir {
            entry.is_directory = true;
            let _ = writer.push_archive_entry(entry, None::<File>);
        } else {
            let _ = writer.push_archive_entry(entry, None::<File>);
            done_files += 1;
            progress.on_progress(done_bytes, total_bytes, done_files, files_total, &item.archive_name);
        }
    }

    // 2. Contiguous COPY pass for all incompressible/auto-stored files (zero solid fragmentation)
    if !stored_files.is_empty() {
        writer.set_content_methods(copy_methods);
        for item in stored_files {
            if !progress.check_control() { return Err(anyhow!("Cancelled")); }
            let entry = sevenz_rust2::ArchiveEntry::from_path(&item.full_path, item.archive_name.clone());
            let f = open_seq_read(&item.full_path)?;
            writer
                .push_archive_entry(entry, Some(BufReader::with_capacity(BUF_SZ, f)))
                .map_err(|e| anyhow!("7z store error: {e}"))?;
            done_bytes += item.size;
            done_files += 1;
            progress.on_progress(done_bytes, total_bytes, done_files, files_total, &item.archive_name);
        }
    }

    // 3. Balanced multi-solid blocks with parallel pre-reading for files <= 4 MB
    if !comp_files.is_empty() {
        writer.set_content_methods(comp_methods);
        if use_solid {
            let mut batches: Vec<Vec<crate::engine::zip_fast::DiskItem>> = Vec::new();
            let mut cur_batch = Vec::new();
            let mut cur_bytes = 0u64;
            for item in comp_files {
                if cur_bytes > 0
                    && batches.len() + 1 < num_blocks
                    && cur_bytes + item.size > target_block_bytes
                {
                    batches.push(std::mem::take(&mut cur_batch));
                    cur_bytes = 0;
                }
                cur_bytes += item.size;
                cur_batch.push(item);
            }
            if !cur_batch.is_empty() {
                batches.push(cur_batch);
            }

            for batch in batches {
                if !progress.check_control() { return Err(anyhow!("Cancelled")); }
                let batch_sz: u64 = batch.iter().map(|i| i.size).sum();
                let last_name = batch.last().map(|i| i.archive_name.clone()).unwrap_or_default();
                let loaded: Vec<(sevenz_rust2::ArchiveEntry, sevenz_rust2::SourceReader<SevenzEntrySource>)> =
                    pool.install(|| {
                        batch
                            .into_par_iter()
                            .map(|item| {
                                let entry = sevenz_rust2::ArchiveEntry::from_path(&item.full_path, item.archive_name);
                                let src = if item.size <= 4 * 1024 * 1024 {
                                    if let Ok(data) = fs::read(&item.full_path) {
                                        SevenzEntrySource::Mem(std::io::Cursor::new(data))
                                    } else {
                                        SevenzEntrySource::Disk(LazyFileReader::new(item.full_path))
                                    }
                                } else {
                                    SevenzEntrySource::Disk(LazyFileReader::new(item.full_path))
                                };
                                (entry, sevenz_rust2::SourceReader::new(src))
                            })
                            .collect()
                    });
                let mut entries = Vec::with_capacity(loaded.len());
                let mut readers = Vec::with_capacity(loaded.len());
                for (e, r) in loaded {
                    entries.push(e);
                    readers.push(r);
                }
                let n_files = entries.len();
                writer
                    .push_archive_entries(entries, readers)
                    .map_err(|e| anyhow!("7z solid batch error: {e}"))?;
                done_bytes += batch_sz;
                done_files += n_files;
                progress.on_progress(done_bytes, total_bytes, done_files, files_total, &last_name);
            }
        } else {
            for item in comp_files {
                if !progress.check_control() { return Err(anyhow!("Cancelled")); }
                let entry = sevenz_rust2::ArchiveEntry::from_path(&item.full_path, item.archive_name.clone());
                let f = open_seq_read(&item.full_path)?;
                writer
                    .push_archive_entry(entry, Some(BufReader::with_capacity(BUF_SZ, f)))
                    .map_err(|e| anyhow!("7z add error: {e}"))?;
                done_bytes += item.size;
                done_files += 1;
                progress.on_progress(done_bytes, total_bytes, done_files, files_total, &item.archive_name);
            }
        }
    }

    let mut bw = writer.finish().map_err(|e| anyhow!("7z finish error: {e}"))?;
    bw.flush()?;
    drop(bw);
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
    let vols = split::count_volumes(path);
    let is_split = vols > 1 || is_rar_part_filename(path);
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
        is_split,
        volume_count: vols,
        supports_write: true,
        encoding_used: "utf-16".to_string(),
        entries,
        load_ms: 0.0,
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
    })
}

fn extract_rar(opts: &ExtractOptions, progress: Arc<dyn ProgressSink>) -> Result<(usize, u64)> {
    if let Some(res) = crate::engine::rar5_fast::extract_rar5_fast(opts, progress.clone())? {
        return Ok(res);
    }
    let arch_path = Path::new(&opts.archive_path);
    let file_size = fs::metadata(arch_path)?.len();
    let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);

    let sel: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| normalize_archive_name(s).to_ascii_lowercase())
        .collect();

    let is_solid;
    let mut all_names = Vec::new();
    let mut active_names = Vec::new();
    let mut total_files = 0usize;
    let mut total_bytes = 0u64;
    {
        let arch = if opts.password.is_empty() {
            unrar::Archive::new(arch_path).open_for_listing()
        } else {
            unrar::Archive::with_password(arch_path, &opts.password).open_for_listing()
        }
        .map_err(|e| anyhow!("RAR open error: {e}"))?;
        is_solid = arch.is_solid();
        for res in arch {
            let hdr = res.map_err(|e| anyhow!("RAR header error: {e}"))?;
            let norm = normalize_archive_name(&hdr.filename.to_string_lossy().replace('\\', "/"));
            if !is_os_junk_entry(&norm) {
                let wanted = sel.is_empty() || {
                    let nl = norm.to_ascii_lowercase();
                    sel.contains(&nl) || sel.iter().any(|p| nl.starts_with(&format!("{p}/")))
                };
                if wanted {
                    if !hdr.is_directory() {
                        total_files += 1;
                        total_bytes += hdr.unpacked_size;
                    }
                    active_names.push(norm.clone());
                }
            }
            all_names.push(norm);
        }
    }

    let base_dest = PathBuf::from(&opts.dest_dir);
    let arch_name = arch_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("archive");
    let plan = if opts.smart_extract {
        plan_smart_extract(&base_dest, arch_name, &active_names, opts.overwrite, false)
    } else {
        SmartExtractPlan {
            strip_prefix: detect_redundant_root_prefix(&base_dest, &active_names),
            target_dir: base_dest,
            is_single_file: false,
        }
    };
    fs::create_dir_all(&plan.target_dir)?;
    let base_canon = fs::canonicalize(&plan.target_dir).unwrap_or_else(|_| plan.target_dir.clone());

    // Parallel multi-handle extraction for non-solid RAR archives (>= 8 entries, >= 2 MB)
    if !is_solid && total_files >= 8 && file_size >= 2 * 1024 * 1024 && sched.threads >= 2 {
        let mut dirs = HashSet::<PathBuf>::new();
        for name in &active_names {
            let rel = strip_entry_root_prefix(name, &plan.strip_prefix);
            if rel.is_empty() {
                continue;
            }
            let target = ensure_safe_extract_path(&base_canon, rel).map_err(|e| anyhow!(e))?;
            if let Some(p) = target.parent() { dirs.insert(p.to_path_buf()); }
        }
        for d in dirs { fs::create_dir_all(d)?; }

        let k = sched.threads.clamp(2, 4).min(all_names.len().max(1));
        let pool = sched.build_pool()?;
        let files_done = std::sync::atomic::AtomicUsize::new(0);
        let bytes_done = std::sync::atomic::AtomicU64::new(0);
        let first_err: std::sync::Mutex<Option<anyhow::Error>> = std::sync::Mutex::new(None);
        let overwrite = opts.overwrite;
        pool.install(|| {
            (0..k).into_par_iter().for_each(|worker_id| {
                if first_err.lock().map(|g| g.is_some()).unwrap_or(false) { return; }
                let opened = if opts.password.is_empty() {
                    unrar::Archive::new(arch_path).open_for_processing()
                } else {
                    unrar::Archive::with_password(arch_path, &opts.password).open_for_processing()
                };
                let mut cur = match opened {
                    Ok(c) => c,
                    Err(e) => {
                        if let Ok(mut g) = first_err.lock() {
                            if g.is_none() { *g = Some(anyhow!("RAR extract open error: {e}")); }
                        }
                        return;
                    }
                };
                let mut idx = 0usize;
                loop {
                    if !progress.check_control() { break; }
                    match cur.read_header() {
                        Ok(Some(header)) => {
                            let my_turn = (idx % k) == worker_id;
                            idx += 1;
                            let name = header.entry().filename.to_string_lossy().replace('\\', "/");
                            let norm = normalize_archive_name(&name);
                            let size = header.entry().unpacked_size;
                            let is_dir = header.entry().is_directory();
                            let wanted = my_turn && !is_os_junk_entry(&norm) && (sel.is_empty() || {
                                let nl = norm.to_ascii_lowercase();
                                sel.contains(&nl) || sel.iter().any(|p| nl.starts_with(&format!("{p}/")))
                            });
                            if wanted {
                                let rel = strip_entry_root_prefix(&norm, &plan.strip_prefix);
                                if !rel.is_empty() {
                                    match ensure_safe_extract_path(&base_canon, rel) {
                                        Ok(mut target) => {
                                            if is_dir {
                                                if let Err(e) = fs::create_dir_all(&target) {
                                                    if let Ok(mut g) = first_err.lock() {
                                                        if g.is_none() {
                                                            *g = Some(anyhow!("RAR mkdir error for {}: {e}", target.display()));
                                                        }
                                                    }
                                                    break;
                                                }
                                            } else if !overwrite && target.exists() && !plan.is_single_file {
                                                // skip existing
                                            } else {
                                                if !overwrite && target.exists() && plan.is_single_file {
                                                    target = unique_collision_safe_path(&target);
                                                }
                                                if let Some(p) = target.parent() {
                                                    if let Err(e) = fs::create_dir_all(p) {
                                                        if let Ok(mut g) = first_err.lock() {
                                                            if g.is_none() {
                                                                *g = Some(anyhow!("RAR mkdir error for {}: {e}", p.display()));
                                                            }
                                                        }
                                                        break;
                                                    }
                                                }
                                                let res = if size <= 16 * 1024 * 1024 {
                                                    header.read().map(|(data, next)| (fs::write(&target, &data), next))
                                                } else {
                                                    header.extract_to(&target).map(|next| (Ok(()), next))
                                                };
                                                match res {
                                                    Ok((Ok(()), next)) => {
                                                        cur = next;
                                                        let fd = files_done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                                                        let bd = bytes_done.fetch_add(size, std::sync::atomic::Ordering::Relaxed) + size;
                                                        progress.on_progress(bd, total_bytes, fd, total_files, &norm);
                                                        continue;
                                                    }
                                                    Ok((Err(e), _)) => {
                                                        if let Ok(mut g) = first_err.lock() {
                                                            if g.is_none() { *g = Some(anyhow!("RAR write error: {e}")); }
                                                        }
                                                        break;
                                                    }
                                                    Err(e) => {
                                                        if let Ok(mut g) = first_err.lock() {
                                                            if g.is_none() { *g = Some(anyhow!("RAR extract error: {e}")); }
                                                        }
                                                        break;
                                                    }
                                                }
                                            }
                                        }
                                        Err(msg) => {
                                            if let Ok(mut g) = first_err.lock() {
                                                if g.is_none() { *g = Some(anyhow!(msg)); }
                                            }
                                            break;
                                        }
                                    }
                                }
                            }
                            match header.skip() {
                                Ok(next) => cur = next,
                                Err(e) => {
                                    if let Ok(mut g) = first_err.lock() {
                                        if g.is_none() { *g = Some(anyhow!("RAR skip error: {e}")); }
                                    }
                                    break;
                                }
                            }
                        }
                        Ok(None) => break,
                        Err(e) => {
                            if let Ok(mut g) = first_err.lock() {
                                if g.is_none() { *g = Some(anyhow!("RAR read error: {e}")); }
                            }
                            break;
                        }
                    }
                }
            });
        });
        if let Some(e) = first_err.into_inner().ok().flatten() {
            return Err(e);
        }
        return Ok((
            files_done.load(std::sync::atomic::Ordering::Relaxed),
            bytes_done.load(std::sync::atomic::Ordering::Relaxed),
        ));
    }

    // Decoupled async writer pool for solid or small RAR archives
    let mut cur = if opts.password.is_empty() {
        unrar::Archive::new(arch_path).open_for_processing()
    } else {
        unrar::Archive::with_password(arch_path, &opts.password).open_for_processing()
    }
    .map_err(|e| anyhow!("RAR extract open error: {e}"))?;

    let pool = sched.build_pool()?;
    let num_workers = sched.threads.clamp(1, 8);
    let (tx, rx) = crossbeam_channel::bounded::<(PathBuf, Vec<u8>)>((num_workers * 4).clamp(16, 96));
    let write_err: std::sync::Arc<std::sync::Mutex<Option<String>>> = std::sync::Arc::new(std::sync::Mutex::new(None));
    let we_c = write_err.clone();
    let mut created_dirs = HashSet::<PathBuf>::new();
    let mut files = 0usize;
    let mut bytes = 0u64;
    let overwrite = opts.overwrite;

    let pipe_res = std::thread::scope(|scope| -> Result<()> {
        let wh = scope.spawn(move || {
            pool.scope(|s| {
                for _ in 0..num_workers {
                    let rx_c = rx.clone();
                    let we_w = we_c.clone();
                    s.spawn(move |_| {
                        while let Ok((p, data)) = rx_c.recv() {
                            if let Err(e) = fs::write(&p, &data) {
                                if let Ok(mut g) = we_w.lock() {
                                    if g.is_none() { *g = Some(e.to_string()); }
                                }
                            }
                        }
                    });
                }
            });
        });

        while let Some(header) = cur.read_header().map_err(|e| anyhow!("RAR read error: {e}"))? {
            if !progress.check_control() {
                drop(tx);
                let _ = wh.join();
                return Err(anyhow!("Cancelled"));
            }
            let name = header.entry().filename.to_string_lossy().replace('\\', "/");
            let norm = normalize_archive_name(&name);
            let size = header.entry().unpacked_size;
            let is_dir = header.entry().is_directory();
            let wanted = !is_os_junk_entry(&norm) && (sel.is_empty() || {
                let nl = norm.to_ascii_lowercase();
                sel.contains(&nl) || sel.iter().any(|p| nl.starts_with(&format!("{p}/")))
            });
            if wanted {
                let rel = strip_entry_root_prefix(&norm, &plan.strip_prefix);
                if !rel.is_empty() {
                    let mut target = ensure_safe_extract_path(&base_canon, rel).map_err(|e| anyhow!(e))?;
                    if is_dir {
                        if created_dirs.insert(target.clone()) { fs::create_dir_all(&target)?; }
                        cur = header.skip().map_err(|e| anyhow!("RAR skip error: {e}"))?;
                        continue;
                    } else if !overwrite && target.exists() && !plan.is_single_file {
                        cur = header.skip().map_err(|e| anyhow!("RAR skip error: {e}"))?;
                        continue;
                    } else {
                        if !overwrite && target.exists() && plan.is_single_file {
                            target = unique_collision_safe_path(&target);
                        }
                        if let Some(p) = target.parent() {
                            if created_dirs.insert(p.to_path_buf()) { fs::create_dir_all(p)?; }
                        }
                        if size <= 16 * 1024 * 1024 {
                            let (data, next) = header.read().map_err(|e| anyhow!("RAR extract error: {e}"))?;
                            cur = next;
                            let _ = tx.send((target, data));
                        } else {
                            cur = header.extract_to(&target).map_err(|e| anyhow!("RAR extract error: {e}"))?;
                        }
                        files += 1;
                        bytes += size;
                        progress.on_progress(bytes, total_bytes.max(bytes), files, total_files.max(files), &norm);
                        continue;
                    }
                }
            }
            cur = header.skip().map_err(|e| anyhow!("RAR skip error: {e}"))?;
        }
        drop(tx);
        let _ = wh.join();
        Ok(())
    });
    pipe_res?;
    if let Some(msg) = write_err.lock().ok().and_then(|g| g.clone()) {
        return Err(anyhow!("RAR write error: {msg}"));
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
        let is_dir = header.entry().is_directory();
        let name = header.entry().filename.to_string_lossy().to_string();
        if is_dir {
            cur = header.skip().map_err(|e| anyhow!("RAR skip error: {e}"))?;
            continue;
        }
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

#[allow(dead_code)]
fn pack_rar_via_winrar(opts: &PackOptions) -> Result<u64> {
    let Some(rar_exe) = detect_external_winrar() else {
        return Err(anyhow!("Packing .rar requires WinRAR installed on the system (RARLAB proprietary format). Use .zip, .7z, or .tar.zst for built-in ultra-fast packing!"));
    };
    let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
    let abs_out = if Path::new(&opts.output_path).is_absolute() {
        PathBuf::from(&opts.output_path)
    } else {
        std::env::current_dir()?.join(&opts.output_path)
    };
    let mut cmd = Command::new(rar_exe);
    hide_window(&mut cmd);
    cmd.arg("a")
        .arg("-r")
        .arg("-ma5")
        .arg(format!("-mt{}", sched.threads.clamp(1, 64)))
        .arg("-ep1")
        .arg("-o+")
        .arg("-inul")
        .arg(format!("-m{}", opts.level.clamp(0, 5)));
    if opts.solid {
        cmd.arg("-s");
    }
    if opts.smart_auto_store {
        let mut store_exts: Vec<String> = vec![
            "mp4", "mkv", "avi", "mov", "webm", "jpg", "jpeg", "png", "webp", "gif",
            "mp3", "ogg", "flac", "aac", "m4a", "zip", "7z", "rar", "gz", "zst",
            "xz", "bz2", "lz4", "woff2", "br", "cab", "apk",
        ]
        .into_iter()
        .map(|s| s.to_string())
        .collect();
        let mut seen_ext: std::collections::HashSet<String> = store_exts.iter().cloned().collect();
        let mut sampled = 0usize;
        for src in &opts.sources {
            let sp = Path::new(src);
            if !sp.exists() {
                continue;
            }
            for entry in walkdir::WalkDir::new(sp).into_iter().filter_map(|e| e.ok()) {
                if !entry.file_type().is_file() {
                    continue;
                }
                let ep = entry.path();
                let Some(ext) = ep.extension().and_then(|x| x.to_str()).map(|s| s.to_ascii_lowercase()) else {
                    continue;
                };
                if ext.is_empty() || seen_ext.contains(&ext) {
                    continue;
                }
                sampled += 1;
                if sampled > 64 {
                    break;
                }
                if let Ok(mut f) = File::open(ep) {
                    let sz = f.metadata().map(|m| m.len()).unwrap_or(0);
                    if sz >= 4096 && should_auto_store_file(ep, &mut f, sz) {
                        seen_ext.insert(ext.clone());
                        store_exts.push(ext);
                    }
                }
            }
            if sampled > 64 {
                break;
            }
        }
        cmd.arg(format!("-ms{}", store_exts.join(";")));
    }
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
    for ex in &opts.excludes {
        let trimmed = ex.trim();
        if !trimmed.is_empty() {
            cmd.arg(format!("-x{trimmed}"));
        }
    }
    cmd.arg(&abs_out);
    if !opts.base_dir.is_empty() && Path::new(&opts.base_dir).is_dir() && opts.sources.len() == 1 && Path::new(&opts.sources[0]) == Path::new(&opts.base_dir) {
        cmd.current_dir(&opts.base_dir);
        cmd.arg("*");
    } else {
        for s in &opts.sources {
            cmd.arg(s);
        }
    }
    let out = cmd.stdout(Stdio::null()).stderr(Stdio::piped()).output()?;
    if !out.status.success() {
        return Err(anyhow!("WinRAR failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(fs::metadata(&abs_out).map(|m| m.len()).unwrap_or(0))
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
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
    })
}

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn move_extracted_tree(src_dir: &Path, dst_dir: &Path, overwrite: bool, is_single_file: bool) -> Result<()> {
    fs::create_dir_all(dst_dir)?;
    for entry in fs::read_dir(src_dir)? {
        let entry = entry?;
        let src_p = entry.path();
        let name = entry.file_name();
        let mut dst_p = dst_dir.join(&name);
        let is_dir = entry.file_type()?.is_dir();
        if is_dir {
            if !dst_p.exists() {
                if fs::rename(&src_p, &dst_p).is_ok() {
                    continue;
                }
            }
            move_extracted_tree(&src_p, &dst_p, overwrite, false)?;
            let _ = fs::remove_dir(&src_p);
        } else {
            if dst_p.exists() {
                if !overwrite {
                    if is_single_file {
                        dst_p = unique_collision_safe_path(&dst_p);
                    } else {
                        let _ = fs::remove_file(&src_p);
                        continue;
                    }
                } else {
                    let _ = fs::remove_file(&dst_p);
                }
            }
            if fs::rename(&src_p, &dst_p).is_err() {
                fs::copy(&src_p, &dst_p)?;
                let _ = fs::remove_file(&src_p);
            }
        }
    }
    Ok(())
}

fn finalize_staged_extraction(
    staging: &Path,
    base_dest: &Path,
    arch_name: &str,
    seen_entries: &[String],
    opts: &ExtractOptions,
) -> Result<()> {
    let plan = if opts.smart_extract {
        plan_smart_extract(base_dest, arch_name, seen_entries, opts.overwrite, false)
    } else {
        SmartExtractPlan {
            strip_prefix: detect_redundant_root_prefix(base_dest, seen_entries),
            target_dir: base_dest.to_path_buf(),
            is_single_file: false,
        }
    };

    if let Some(ref pref) = plan.strip_prefix {
        for entry in fs::read_dir(staging)? {
            let entry = entry?;
            let fname = entry.file_name();
            let s = fname.to_string_lossy();
            if entry.file_type()?.is_dir() && (s.eq_ignore_ascii_case(pref) || s.to_lowercase() == pref.to_lowercase()) {
                move_extracted_tree(&entry.path(), &plan.target_dir, opts.overwrite, plan.is_single_file)?;
            } else {
                let mut dst_p = plan.target_dir.join(&fname);
                if entry.file_type()?.is_dir() {
                    move_extracted_tree(&entry.path(), &dst_p, opts.overwrite, false)?;
                } else {
                    if dst_p.exists() && !opts.overwrite {
                        if plan.is_single_file {
                            dst_p = unique_collision_safe_path(&dst_p);
                        } else {
                            continue;
                        }
                    } else if dst_p.exists() {
                        let _ = fs::remove_file(&dst_p);
                    }
                    if fs::rename(entry.path(), &dst_p).is_err() {
                        fs::copy(entry.path(), &dst_p)?;
                    }
                }
            }
        }
        return Ok(());
    }

    if plan.target_dir != base_dest && !plan.target_dir.exists() {
        if let Some(p) = plan.target_dir.parent() {
            fs::create_dir_all(p)?;
        }
        if fs::rename(staging, &plan.target_dir).is_ok() {
            return Ok(());
        }
    }
    move_extracted_tree(staging, &plan.target_dir, opts.overwrite, plan.is_single_file)
}

fn extract_tar_stream<R: Read>(arch_path: &Path, reader: R, opts: &ExtractOptions, progress: Arc<dyn ProgressSink>) -> Result<(usize, u64)> {
    let base_dest = PathBuf::from(&opts.dest_dir);
    fs::create_dir_all(&base_dest)?;
    let staging_guard = TempDirGuard(base_dest.join(format!(".storm_tar_tmp_{}", rand::random::<u32>())));
    fs::create_dir_all(&staging_guard.0)?;
    let staging_canon = fs::canonicalize(&staging_guard.0).unwrap_or_else(|_| staging_guard.0.clone());

    let sel: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| normalize_archive_name(s).to_ascii_lowercase())
        .collect();
    let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
    let num_workers = sched.threads.clamp(1, 16);
    let pool = sched.build_pool()?;
    let (tx, rx) = crossbeam_channel::bounded::<(PathBuf, Vec<u8>)>((num_workers * 4).clamp(16, 128));
    let write_err: std::sync::Arc<std::sync::Mutex<Option<String>>> = std::sync::Arc::new(std::sync::Mutex::new(None));
    let we_c = write_err.clone();
    let mut created_dirs = HashSet::<PathBuf>::new();
    let mut copy_buf = vec![0u8; 1024 * 1024];

    let mut ar = tar::Archive::new(BufReader::with_capacity(4 * 1024 * 1024, reader));
    let mut files = 0usize;
    let mut bytes = 0u64;
    let mut seen_entries = Vec::new();

    let pipe_res = std::thread::scope(|scope| -> Result<()> {
        let writer_h = scope.spawn(move || {
            pool.scope(|s| {
                for _ in 0..num_workers {
                    let rx_c = rx.clone();
                    let we_w = we_c.clone();
                    s.spawn(move |_| {
                        while let Ok((target, data)) = rx_c.recv() {
                            if let Err(e) = fs::write(&target, &data) {
                                if let Ok(mut g) = we_w.lock() {
                                    if g.is_none() { *g = Some(e.to_string()); }
                                }
                            }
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
            let etype = entry.header().entry_type();
            if etype.is_symlink() || etype.is_hard_link() {
                return Err(anyhow!("Symlink/hardlink entry rejected in TAR archive"));
            }
            let raw_p = entry.path()?.to_string_lossy().replace('\\', "/");
            if is_os_junk_entry(&raw_p) {
                continue;
            }
            let norm = normalize_archive_name(&raw_p);
            if norm.is_empty() {
                continue;
            }
            if !sel.is_empty() {
                let nl = norm.to_ascii_lowercase();
                if !sel.contains(&nl) && !sel.iter().any(|p| nl.starts_with(&format!("{p}/"))) {
                    continue;
                }
            }
            let target = ensure_safe_extract_path(&staging_canon, &raw_p).map_err(|e| anyhow!(e))?;
            if etype.is_dir() {
                seen_entries.push(format!("{norm}/"));
                if created_dirs.insert(target.clone()) {
                    fs::create_dir_all(&target)?;
                }
            } else if etype.is_file() {
                seen_entries.push(norm.clone());
                if let Some(p) = target.parent() {
                    if created_dirs.insert(p.to_path_buf()) {
                        fs::create_dir_all(p)?;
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
    if let Some(msg) = write_err.lock().ok().and_then(|g| g.clone()) {
        return Err(anyhow!("TAR write error: {msg}"));
    }

    let arch_name = arch_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("archive");
    finalize_staged_extraction(&staging_guard.0, &base_dest, arch_name, &seen_entries, opts)?;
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
        ArchiveFormat::TarZst => Box::new(crate::engine::zstd_fast::ParallelZstdReader::open(path, SchedulerConfig::from_profile(crate::engine::scheduler::ResourceProfile::Balanced, 0, 256))?),
        ArchiveFormat::TarGz => Box::new(MultiGzDecoder::new(f)),
        ArchiveFormat::TarXz => Box::new(xz2::read::XzDecoder::new_multi_decoder(f)),
        ArchiveFormat::TarBz2 => Box::new(bzip2::read::MultiBzDecoder::new(f)),
        ArchiveFormat::TarLz4 => Box::new(crate::engine::lz4_fast::ParallelLz4Reader::open(path, SchedulerConfig::from_profile(crate::engine::scheduler::ResourceProfile::Balanced, 0, 256))?),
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

fn pack_tar_zst(opts: &PackOptions, ui_level: u32, threads: usize, progress: Arc<dyn ProgressSink>) -> Result<u64> {
    let out_path = Path::new(&opts.output_path);
    let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
    let f = File::create(out_path)?;
    let bw = BufWriter::with_capacity(BUF_SZ, f);
    if ui_level >= 4 {
        // Long-Distance-Matching multithreaded solid TAR.ZST (64-128 MB window, >1 GB/s unpack!)
        let enc = crate::engine::zstd_fast::build_ldm_zstd_encoder(bw, ui_level, threads)?;
        let finished = write_tar_into(opts, enc, progress)?;
        let mut inner = finished.finish()?;
        inner.flush()?;
    } else {
        let zlvl = crate::engine::zstd_fast::map_ui_level_to_zstd(ui_level);
        let enc = crate::engine::zstd_fast::ParallelZstdWriter::new(
            bw,
            zlvl,
            sched,
            opts.smart_auto_store,
        )?;
        let finished = write_tar_into(opts, enc, progress)?;
        let mut inner = finished.finish()?;
        inner.flush()?;
    }
    Ok(fs::metadata(out_path).map(|m| m.len()).unwrap_or(0))
}

fn map_ui_level_to_xz(ui_level: u32) -> u32 {
    const LZMA_PRESET_EXTREME: u32 = 1 << 31;
    match ui_level {
        0 => 0,
        1 => 1,
        2 => 3,
        3 => 5,
        4 => 6,
        5 => 8,
        _ => 9 | LZMA_PRESET_EXTREME,
    }
}

fn pack_tar_xz(opts: &PackOptions, progress: Arc<dyn ProgressSink>) -> Result<u64> {
    let out_path = Path::new(&opts.output_path);
    let sched = SchedulerConfig::from_profile(opts.profile, opts.custom_threads, opts.ram_limit_mb);
    let stream = xz2::stream::MtStreamBuilder::new()
        .threads(sched.threads.max(1) as u32)
        .preset(map_ui_level_to_xz(opts.level))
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
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
    })
}

fn extract_single_stream(path: &Path, dest: &Path, fmt: ArchiveFormat, opts: &ExtractOptions, progress: Arc<dyn ProgressSink>) -> Result<(usize, u64)> {
    fs::create_dir_all(dest)?;
    let base_canon = fs::canonicalize(dest).unwrap_or_else(|_| dest.to_path_buf());
    let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("output");
    let out_name = strip_archive_extensions(fname);
    let mut target = ensure_safe_extract_path(&base_canon, &out_name).map_err(|e| anyhow!(e))?;
    if !opts.overwrite && target.exists() {
        target = unique_collision_safe_path(&target);
    }
    let src = BufReader::with_capacity(BUF_SZ, File::open(path)?);
    let mut out = BufWriter::with_capacity(BUF_SZ, File::create(&target)?);

    let sched_r = SchedulerConfig::from_profile(crate::engine::scheduler::ResourceProfile::Balanced, 0, 512);
    let bytes = match fmt {
        ArchiveFormat::Zst => std::io::copy(&mut crate::engine::zstd_fast::ParallelZstdReader::open(path, sched_r)?, &mut out)?,
        ArchiveFormat::Gz => std::io::copy(&mut flate2::read::MultiGzDecoder::new(src), &mut out)?,
        ArchiveFormat::Xz => std::io::copy(&mut xz2::read::XzDecoder::new_multi_decoder(src), &mut out)?,
        ArchiveFormat::Bz2 => std::io::copy(&mut bzip2::read::MultiBzDecoder::new(src), &mut out)?,
        ArchiveFormat::Lz4 => std::io::copy(&mut crate::engine::lz4_fast::ParallelLz4Reader::open(path, sched_r)?, &mut out)?,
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
        ArchiveFormat::Lzip => return extract_via_external_7z(path, dest, opts),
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
            drop(src);
            drop(f);
            return crate::engine::zstd_fast::compress_file_zstd_parallel(
                src_path,
                out_path,
                opts.level,
                sched,
                opts.smart_auto_store,
            );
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
                .preset(map_ui_level_to_xz(opts.level))
                .encoder()?;
            let mut enc = xz2::write::XzEncoder::new_stream(f, stream);
            std::io::copy(&mut src, &mut enc)?;
            enc.finish()?.flush()?;
        }
        "bz2" => {
            let mut enc = crate::engine::bz2_fast::ParallelBz2Writer::new(f, opts.level.clamp(1, 9), sched)?;
            std::io::copy(&mut src, &mut enc)?;
            enc.finish()?.flush()?;
        }
        "lz4" => {
            drop(src);
            drop(f);
            return crate::engine::lz4_fast::compress_file_lz4_parallel(
                src_path,
                out_path,
                sched,
                opts.smart_auto_store,
            );
        }
        "br" => {
            let q = match opts.level {
                0 | 1 => 1,
                2 => 2,
                3 => 4,
                4 => 6,
                5 => 9,
                _ => 11,
            };
            let lgwin = if opts.level >= 5 { 24 } else { 22 };
            let mut enc = brotli::CompressorWriter::new(f, 65536, q, lgwin);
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
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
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
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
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
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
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
        let rel = p.trim_start_matches('/');
        let Some(target) = safe_join_extract(dest, rel) else { continue };
        if is_dir {
            fs::create_dir_all(&target)?;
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
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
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
                fs::create_dir_all(&target)?;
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
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
    })
}

fn strip_split_suffix_only(file_name: &str) -> String {
    if let Some(dot) = file_name.rfind('.') {
        let ext = &file_name[dot + 1..];
        if ext.len() >= 3 && ext.bytes().all(|b| b.is_ascii_digit()) {
            return file_name[..dot].to_string();
        }
        let lower_ext = ext.to_ascii_lowercase();
        if lower_ext.starts_with('z') && ext.len() >= 3 && ext[1..].bytes().all(|b| b.is_ascii_digit()) {
            return format!("{}.zip", &file_name[..dot]);
        }
        if lower_ext.starts_with('r') && ext.len() >= 3 && ext[1..].bytes().all(|b| b.is_ascii_digit()) {
            return format!("{}.rar", &file_name[..dot]);
        }
    }
    file_name.to_string()
}

fn sniff_split_inner_format(inner_name: &str, head: &[u8]) -> ArchiveFormat {
    let lower = inner_name.to_ascii_lowercase();
    if lower.ends_with(".tar.zst") || lower.ends_with(".tar.zstd") || lower.ends_with(".tzst") {
        return ArchiveFormat::TarZst;
    }
    if lower.ends_with(".tar.gz") || lower.ends_with(".tar.gzip") || lower.ends_with(".tgz") {
        return ArchiveFormat::TarGz;
    }
    if lower.ends_with(".tar.xz") || lower.ends_with(".txz") {
        return ArchiveFormat::TarXz;
    }
    if lower.ends_with(".tar.bz2") || lower.ends_with(".tar.bzip2") || lower.ends_with(".tbz2") || lower.ends_with(".tbz") {
        return ArchiveFormat::TarBz2;
    }
    if lower.ends_with(".tar.lz4") || lower.ends_with(".tlz4") {
        return ArchiveFormat::TarLz4;
    }
    if lower.ends_with(".tar.br") || lower.ends_with(".tbr") {
        return ArchiveFormat::TarBr;
    }
    if lower.ends_with(".tar.lzma") || lower.ends_with(".tlz") || lower.ends_with(".tar.lz") {
        return ArchiveFormat::TarLzma;
    }
    if lower.ends_with(".tar.sz") || lower.ends_with(".tar.snappy") {
        return ArchiveFormat::TarSnappy;
    }
    if lower.ends_with(".tar") || (head.len() >= 262 && &head[257..262] == b"ustar") {
        return ArchiveFormat::Tar;
    }
    if lower.ends_with(".zip")
        || (head.len() >= 4 && (&head[0..4] == b"PK\x03\x04" || &head[0..4] == b"PK\x05\x06" || &head[0..4] == b"PK\x07\x08"))
    {
        return ArchiveFormat::Zip;
    }
    if lower.ends_with(".rar")
        || (head.len() >= 7 && (&head[0..7] == b"Rar!\x1A\x07\x00" || (head.len() >= 8 && &head[0..8] == b"Rar!\x1A\x07\x01\x00")))
    {
        return ArchiveFormat::Rar;
    }
    if lower.ends_with(".7z") || (head.len() >= 6 && &head[0..6] == b"7z\xBC\xAF\x27\x1C") {
        return ArchiveFormat::SevenZ;
    }
    ArchiveFormat::Unknown
}

fn extract_zip_from_reader<R: Read + Seek>(
    arch_path: &Path,
    reader: R,
    opts: &ExtractOptions,
    progress: Arc<dyn ProgressSink>,
) -> Result<(usize, u64)> {
    let mut za = zip::ZipArchive::new(BufReader::with_capacity(2 * 1024 * 1024, reader))?;
    let total = za.len();
    let sel: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| normalize_archive_name(s).to_ascii_lowercase())
        .collect();
    let enc_ov = if opts.encoding.is_empty() || opts.encoding == "auto" {
        None
    } else {
        Some(opts.encoding.as_str())
    };

    let mut raw_names = Vec::with_capacity(total);
    let mut total_bytes = 0u64;
    for i in 0..total {
        if let Ok(e) = za.by_index_raw(i) {
            let name = crate::engine::security::decode_filename_bytes(e.name_raw(), false, enc_ov);
            if !is_os_junk_entry(&name) {
                let norm = normalize_archive_name(&name);
                if sel.is_empty() || {
                    let nl = norm.to_ascii_lowercase();
                    sel.contains(&nl) || sel.iter().any(|p| nl.starts_with(&format!("{p}/")))
                } {
                    total_bytes += e.size();
                    raw_names.push(name);
                }
            }
        }
    }

    let base_dest = PathBuf::from(&opts.dest_dir);
    let arch_name = arch_path.file_name().and_then(|n| n.to_str()).unwrap_or("archive");
    let plan = if opts.smart_extract {
        plan_smart_extract(&base_dest, arch_name, &raw_names, opts.overwrite, false)
    } else {
        SmartExtractPlan {
            strip_prefix: detect_redundant_root_prefix(&base_dest, &raw_names),
            target_dir: base_dest,
            is_single_file: false,
        }
    };
    fs::create_dir_all(&plan.target_dir)?;
    let base_canon = fs::canonicalize(&plan.target_dir).unwrap_or_else(|_| plan.target_dir.clone());

    let mut files = 0usize;
    let mut bytes = 0u64;
    for i in 0..total {
        if !progress.check_control() {
            return Err(anyhow!("Cancelled"));
        }
        let mut entry = if opts.password.is_empty() {
            za.by_index(i)?
        } else {
            za.by_index_decrypt(i, opts.password.as_bytes())?
        };
        let name = crate::engine::security::decode_filename_bytes(entry.name_raw(), false, enc_ov);
        if entry.unix_mode().map(|m| (m & 0o170000) == 0o120000).unwrap_or(false) {
            return Err(anyhow!("Symlink entry rejected in split ZIP archive: {name}"));
        }
        if is_os_junk_entry(&name) {
            continue;
        }
        let norm = normalize_archive_name(&name);
        if !sel.is_empty() {
            let nl = norm.to_ascii_lowercase();
            if !sel.contains(&nl) && !sel.iter().any(|p| nl.starts_with(&format!("{p}/"))) {
                continue;
            }
        }
        let rel = strip_entry_root_prefix(&name, &plan.strip_prefix);
        if rel.is_empty() {
            continue;
        }
        let mut out_p = ensure_safe_extract_path(&base_canon, rel).map_err(|e| anyhow!(e))?;
        if entry.is_dir() {
            fs::create_dir_all(&out_p)?;
            continue;
        }
        if !opts.overwrite && out_p.exists() {
            if plan.is_single_file {
                out_p = unique_collision_safe_path(&out_p);
            } else {
                continue;
            }
        }
        if let Some(p) = out_p.parent() {
            fs::create_dir_all(p)?;
        }
        let mut out_f = BufWriter::with_capacity(2 * 1024 * 1024, File::create(&out_p)?);
        let n = std::io::copy(&mut entry, &mut out_f)?;
        out_f.flush()?;
        files += 1;
        bytes += n;
        progress.on_progress(bytes, total_bytes.max(bytes), files, total, &norm);
    }
    Ok((files, bytes))
}

fn extract_split(path: &Path, dest: &Path, opts: &ExtractOptions, progress: Arc<dyn ProgressSink>) -> Result<(usize, u64)> {
    fs::create_dir_all(dest)?;
    let vols = split::resolve_split_volume_paths(path);
    let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("joined.zip");
    let inner_name = strip_split_suffix_only(fname);

    let mut reader = split::SplitReader::open(path)?;
    let mut head = [0u8; 512];
    let n = reader.read(&mut head)?;
    reader.seek(SeekFrom::Start(0))?;
    let fmt = sniff_split_inner_format(&inner_name, &head[..n]);

    match fmt {
        ArchiveFormat::Zip => return extract_zip_from_reader(path, reader, opts, progress),
        ArchiveFormat::Tar => return extract_tar_stream(path, reader, opts, progress),
        ArchiveFormat::TarGz => {
            return extract_tar_stream(path, flate2::read::MultiGzDecoder::new(BufReader::with_capacity(BUF_SZ, reader)), opts, progress);
        }
        ArchiveFormat::TarBz2 => {
            return extract_tar_stream(path, bzip2::read::MultiBzDecoder::new(BufReader::with_capacity(BUF_SZ, reader)), opts, progress);
        }
        ArchiveFormat::TarXz | ArchiveFormat::TarLzma | ArchiveFormat::TarLz => {
            return extract_tar_stream(path, xz2::read::XzDecoder::new_multi_decoder(BufReader::with_capacity(BUF_SZ, reader)), opts, progress);
        }
        ArchiveFormat::TarZst => {
            return extract_tar_stream(path, zstd::stream::read::Decoder::new(BufReader::with_capacity(BUF_SZ, reader))?, opts, progress);
        }
        ArchiveFormat::TarLz4 => {
            return extract_tar_stream(path, lz4_flex::frame::FrameDecoder::new(BufReader::with_capacity(BUF_SZ, reader)), opts, progress);
        }
        ArchiveFormat::TarBr => {
            return extract_tar_stream(path, brotli::Decompressor::new(BufReader::with_capacity(BUF_SZ, reader), 65536), opts, progress);
        }
        ArchiveFormat::TarSnappy => {
            return extract_tar_stream(path, snap::read::FrameDecoder::new(BufReader::with_capacity(BUF_SZ, reader)), opts, progress);
        }
        ArchiveFormat::Rar => {
            if let Some(first_vol) = vols.first() {
                let low = first_vol.to_string_lossy().to_ascii_lowercase();
                if low.ends_with(".rar") || low.ends_with(".r00") {
                    let mut r_opts = opts.clone();
                    r_opts.archive_path = first_vol.to_string_lossy().to_string();
                    return extract_rar(&r_opts, progress);
                }
            }
        }
        _ => {}
    }

    // Scoped RAII temp-dir guard ONLY for formats that require a filesystem path (e.g. .7z.001, .iso.001, raw blob)
    let tmp_guard = TempDirGuard(std::env::temp_dir().join(format!("storm_split_{}", rand::random::<u32>())));
    fs::create_dir_all(&tmp_guard.0)?;
    let tmp_joined = tmp_guard.0.join(&inner_name);
    {
        let mut out = BufWriter::with_capacity(8 * 1024 * 1024, File::create(&tmp_joined)?);
        std::io::copy(&mut reader, &mut out)?;
        out.flush()?;
    }

    let inner_fmt = detect_format(&tmp_joined);
    if inner_fmt != ArchiveFormat::Unknown && inner_fmt != ArchiveFormat::SplitVolume {
        let mut inner_opts = opts.clone();
        inner_opts.archive_path = tmp_joined.to_string_lossy().to_string();
        extract_archive(&inner_opts, progress)
    } else {
        let base_canon = fs::canonicalize(dest).unwrap_or_else(|_| dest.to_path_buf());
        let mut out_p = ensure_safe_extract_path(&base_canon, &inner_name).map_err(|e| anyhow!(e))?;
        if !opts.overwrite && out_p.exists() {
            out_p = unique_collision_safe_path(&out_p);
        }
        fs::copy(&tmp_joined, &out_p)?;
        let sz = fs::metadata(&out_p).map(|m| m.len()).unwrap_or(0);
        Ok((1, sz))
    }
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
        detected_source_sites: Vec::new(),
        auto_unlocked_label: String::new(),
        auto_unlocked_site: String::new(),
    })
}

#[cfg(target_os = "windows")]
fn is_reparse_or_symlink_meta(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

#[cfg(not(target_os = "windows"))]
fn is_reparse_or_symlink_meta(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

fn extract_via_external_7z(path: &Path, dest: &Path, opts: &ExtractOptions) -> Result<(usize, u64)> {
    let Some(zexe) = detect_external_7zip() else {
        return Err(anyhow!("External 7z bridge not available for this exotic container format"));
    };
    fs::create_dir_all(dest)?;
    let staging = TempDirGuard(dest.join(format!(".storm_7z_tmp_{}", rand::random::<u32>())));
    fs::create_dir_all(&staging.0)?;

    let mut cmd = Command::new(zexe);
    hide_window(&mut cmd);
    cmd.arg("x").arg("-y").arg(format!("-o{}", staging.0.display()));
    if !opts.password.is_empty() {
        cmd.arg(format!("-p{}", opts.password));
    }
    cmd.arg(path);
    let out = cmd.output()?;
    if !out.status.success() {
        return Err(anyhow!("7z extract failed: {}", String::from_utf8_lossy(&out.stderr)));
    }

    let mut fc = 0usize;
    let mut bytes = 0u64;
    let mut seen_entries = Vec::new();
    let mut junk_paths = Vec::new();

    for e in walkdir::WalkDir::new(&staging.0).follow_links(false).into_iter().filter_map(|x| x.ok()) {
        let ep = e.path();
        if ep == staging.0 {
            continue;
        }
        let meta = fs::symlink_metadata(ep)?;
        if is_reparse_or_symlink_meta(&meta) {
            return Err(anyhow!("Symlink/reparse point rejected in archive: {}", ep.display()));
        }
        let rel = ep
            .strip_prefix(&staging.0)
            .unwrap_or(ep)
            .to_string_lossy()
            .replace('\\', "/");
        if is_os_junk_entry(&rel) {
            junk_paths.push((ep.to_path_buf(), meta.is_dir()));
            continue;
        }
        if meta.is_dir() {
            seen_entries.push(format!("{rel}/"));
        } else if meta.is_file() {
            fc += 1;
            bytes += meta.len();
            seen_entries.push(rel);
        }
    }

    for (jp, is_dir) in junk_paths.into_iter().rev() {
        if is_dir {
            let _ = fs::remove_dir_all(jp);
        } else {
            let _ = fs::remove_file(jp);
        }
    }

    let arch_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("archive");
    finalize_staged_extraction(&staging.0, dest, arch_name, &seen_entries, opts)?;
    Ok((fc, bytes))
}

/// Result of resolving a saved DPAPI Key Vault entry against an archive.
#[derive(Debug, Clone)]
pub struct VaultMatch {
    pub id: String,
    pub label: String,
    pub matched_site: Option<String>,
    pub password: String,
}

/// Cryptographically verify whether `password` actually decrypts an archive (zero header-only false positives!).
pub fn verify_archive_password(path: &Path, password: &str) -> bool {
    if !path.exists() {
        return false;
    }
    let fmt = detect_format(path);
    match fmt {
        ArchiveFormat::Zip => {
            let Ok(file) = File::open(path) else { return false };
            let Ok(mut za) = zip::ZipArchive::new(file) else { return false };
            let mut saw_encrypted = false;
            let mut verified_empty_only = false;
            for i in 0..za.len() {
                let (is_dir, is_enc, size, method) = match za.by_index_raw(i) {
                    Ok(e) => (e.is_dir(), e.encrypted(), e.size(), e.compression()),
                    Err(_) => continue,
                };
                if is_dir || !is_enc {
                    continue;
                }
                saw_encrypted = true;
                let Ok(mut dec) = za.by_index_decrypt(i, password.as_bytes()) else {
                    return false;
                };
                let mut sink_buf = [0u8; 8192];
                // For Stored entries (especially ZipCrypto), read up to 4 MB so CRC32 check runs and eliminates 1/256 false positives
                let read_cap = if method == zip::CompressionMethod::Stored {
                    size.min(4 * 1024 * 1024)
                } else {
                    65536
                };
                let mut read_total = 0u64;
                let entry_ok = loop {
                    match dec.read(&mut sink_buf) {
                        Ok(0) => break true,
                        Ok(n) => {
                            read_total += n as u64;
                            if read_cap > 0 && read_total >= read_cap && method != zip::CompressionMethod::Stored {
                                break true;
                            }
                            if method == zip::CompressionMethod::Stored && read_total > 4 * 1024 * 1024 {
                                break true;
                            }
                        }
                        Err(_) => return false,
                    }
                };
                if entry_ok {
                    if size > 0 {
                        return true;
                    }
                    verified_empty_only = true;
                }
            }
            // No encrypted entry found -> treat as openable; if only 0-byte encrypted entries existed, use their result
            !saw_encrypted || verified_empty_only
        }
        ArchiveFormat::SevenZ => {
            let Ok(file) = File::open(path) else { return false };
            let Ok(mmap) = (unsafe { memmap2::Mmap::map(&file) }) else { return false };
            let pw = if password.is_empty() {
                sevenz_rust2::Password::empty()
            } else {
                sevenz_rust2::Password::from(password)
            };
            let mut cur = std::io::Cursor::new(&mmap[..]);
            let Ok(archive) = sevenz_rust2::Archive::read(&mut cur, &pw) else {
                return false;
            };
            if archive.blocks.is_empty() {
                return true;
            }
            // Find first non-empty file block and attempt decoding up to 64 KB
            let target_bi = archive
                .files
                .iter()
                .enumerate()
                .find(|(_, e)| !e.is_directory && e.has_stream && e.size > 0)
                .and_then(|(idx, _)| archive.stream_map.file_block_index.get(idx).copied().flatten())
                .unwrap_or(0);
            let dec = sevenz_rust2::BlockDecoder::new(1, target_bi, &archive, &pw, &mut cur);
            let mut ok = true;
            let mut tested = false;
            let res = dec.for_each_entries(&mut |entry, r| {
                if !entry.is_directory && entry.size > 0 {
                    tested = true;
                    let mut buf = [0u8; 8192];
                    let mut got = 0u64;
                    loop {
                        match r.read(&mut buf) {
                            Ok(0) => return Ok(false),
                            Ok(n) => {
                                got += n as u64;
                                if got >= 65536 {
                                    return Ok(false);
                                }
                            }
                            Err(e) => {
                                ok = false;
                                return Err(sevenz_rust2::Error::MaybeBadPassword(e));
                            }
                        }
                    }
                }
                Ok(true)
            });
            res.is_ok() && ok && (tested || archive.files.iter().all(|e| e.is_directory || e.size == 0))
        }
        ArchiveFormat::Rar => {
            let opened = if password.is_empty() {
                unrar::Archive::new(path).open_for_processing()
            } else {
                unrar::Archive::with_password(path, password).open_for_processing()
            };
            let Ok(mut cur) = opened else { return false };
            let mut saw_any = false;
            loop {
                match cur.read_header() {
                    Ok(Some(header)) => {
                        saw_any = true;
                        if !header.entry().is_directory() {
                            if header.entry().is_encrypted() {
                                return header.test().is_ok();
                            }
                            cur = match header.skip() {
                                Ok(n) => n,
                                Err(_) => return false,
                            };
                        } else {
                            cur = match header.skip() {
                                Ok(n) => n,
                                Err(_) => return false,
                            };
                        }
                    }
                    Ok(None) => return saw_any,
                    // Header read error (e.g. wrong password on RAR5 -hp header-encrypted archive) -> MUST return false!
                    Err(_) => return false,
                }
            }
        }
        _ => list_archive(path, None, password).is_ok(),
    }
}

struct ZeroizeString(String);

impl ZeroizeString {
    fn as_str(&self) -> &str {
        &self.0
    }
    fn into_inner(mut self) -> String {
        std::mem::take(&mut self.0)
    }
}

impl Drop for ZeroizeString {
    fn drop(&mut self) {
        // SAFETY: Zeroizes owned String buffer bytes before deallocation.
        unsafe {
            let bytes = self.0.as_mut_vec();
            for b in bytes.iter_mut() {
                std::ptr::write_volatile(b, 0);
            }
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

/// Resolve the best matching Key Vault password for an archive:
/// Priority 1: vault entries whose bound `sites` match NTFS `:Zone.Identifier` or filename domains.
/// Priority 2: remaining `auto_apply` entries ordered by `(use_count desc, last_used_at desc)`.
pub fn resolve_vault_password_for_archive(path: &Path, settings: &crate::models::AppSettings) -> Option<VaultMatch> {
    if settings.password_vault.is_empty() {
        return None;
    }
    let origin = crate::engine::security::read_archive_source_sites(path);

    let mut site_candidates: Vec<(&crate::models::VaultEntry, String)> = Vec::new();
    let mut general_candidates: Vec<&crate::models::VaultEntry> = Vec::new();

    for entry in &settings.password_vault {
        let mut matched_site: Option<String> = None;
        for s in &entry.sites {
            if crate::engine::security::site_matches(s, &origin.domains) {
                matched_site = crate::engine::security::normalize_site_domain(s);
                break;
            }
        }
        if let Some(site) = matched_site {
            site_candidates.push((entry, site));
        } else if entry.auto_apply {
            general_candidates.push(entry);
        }
    }

    site_candidates.sort_by(|a, b| {
        b.0.use_count
            .cmp(&a.0.use_count)
            .then_with(|| b.0.last_used_at.cmp(&a.0.last_used_at))
    });
    general_candidates.sort_by(|a, b| {
        b.use_count
            .cmp(&a.use_count)
            .then_with(|| b.last_used_at.cmp(&a.last_used_at))
    });

    for (entry, site) in site_candidates {
        if let Some(raw_pw) = crate::storage::dpapi_unprotect(&entry.secret_b64) {
            let pw = ZeroizeString(raw_pw);
            if !pw.as_str().is_empty() && verify_archive_password(path, pw.as_str()) {
                return Some(VaultMatch {
                    id: entry.id.clone(),
                    label: entry.label.clone(),
                    matched_site: Some(site),
                    password: pw.into_inner(),
                });
            }
        }
    }
    for entry in general_candidates {
        if let Some(raw_pw) = crate::storage::dpapi_unprotect(&entry.secret_b64) {
            let pw = ZeroizeString(raw_pw);
            if !pw.as_str().is_empty() && verify_archive_password(path, pw.as_str()) {
                return Some(VaultMatch {
                    id: entry.id.clone(),
                    label: entry.label.clone(),
                    matched_site: None,
                    password: pw.into_inner(),
                });
            }
        }
    }
    None
}
