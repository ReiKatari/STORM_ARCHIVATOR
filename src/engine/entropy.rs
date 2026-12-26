use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Extensions that are almost always already compressed, encrypted, or packed game assets.
/// Auto-Store skips pointless CPU deflate and copies them at NVMe wire speed.
const INCOMPRESSIBLE_EXTS: &[&str] = &[
    // Images & textures
    "jpg", "jpeg", "jxl", "webp", "avif", "heic", "heif", "png", "gif", "dds", "ktx2", "bc7", "exr",
    // Video
    "mp4", "m4v", "mkv", "avi", "mov", "webm", "wmv", "flv", "ts", "mts", "m2ts", "vob",
    // Audio
    "mp3", "m4a", "aac", "ogg", "oga", "opus", "flac", "wma", "wem", "fsb", "bnk",
    // Archives & packages
    "zip", "zipx", "7z", "rar", "gz", "gzip", "tgz", "xz", "txz", "zst", "zstd", "tzst",
    "bz2", "bzip2", "tbz2", "lz4", "br", "brotli", "lzma", "lz", "sz", "cab", "deb", "udeb",
    "rpm", "apk", "xapk", "apkm", "aab", "ipa", "xpi", "crx", "jar", "war", "ear", "whl",
    "nupkg", "vsix", "epub", "cbz", "cbr", "cb7", "docx", "xlsx", "pptx", "odt", "ods", "odp",
    "appx", "msix", "woff2", "pdf", "dmg", "zpaq", "arj", "lha", "lzh", "xar", "pkg", "chm",
    "wim", "esd", "swm", "squashfs", "ace", "arc", "wrc", "r00", "r01", "z01", "001", "sfx",
    // Game engines & disk images
    "pak", "ucas", "utoc", "pck", "vpk", "bsa", "ba2", "arch00", "arch01", "arch05", "arch06",
    "bundle", "assets", "ress", "asar", "iso", "vmdk", "vhd", "vhdx", "qcow2", "vdi", "sqlite", "db",
];

#[inline]
pub fn is_likely_incompressible_ext(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    INCOMPRESSIBLE_EXTS.contains(&lower.as_str())
}

/// Fast Shannon entropy estimator in bits/byte (0.0 ..= 8.0).
pub fn shannon_entropy(sample: &[u8]) -> f64 {
    if sample.is_empty() {
        return 0.0;
    }
    let mut counts = [0u32; 256];
    for &b in sample {
        counts[b as usize] += 1;
    }
    let inv_len = 1.0f64 / sample.len() as f64;
    let mut h = 0.0f64;
    for &c in &counts {
        if c > 0 {
            let p = c as f64 * inv_len;
            h -= p * p.log2();
        }
    }
    h
}

/// Fast in-memory Auto-Store check for small/medium buffers or stripes.
pub fn should_auto_store(path: &Path, sample: &[u8]) -> bool {
    if sample.len() < 128 {
        return false;
    }
    let h = shannon_entropy(sample);
    if is_likely_incompressible_ext(path) {
        return h > 7.20;
    }
    h > 7.72
}

/// Strongly incompressible media/archive extensions (video, lossy audio, modern archives).
const STRICT_INCOMPRESSIBLE_EXTS: &[&str] = &[
    "jpg", "jpeg", "jxl", "webp", "avif", "heic", "heif",
    "mp4", "m4v", "mkv", "avi", "mov", "webm", "wmv", "flv", "ts", "mts", "m2ts", "vob",
    "mp3", "m4a", "aac", "ogg", "oga", "opus", "wma",
    "7z", "rar", "xz", "txz", "zst", "zstd", "tzst", "br", "brotli", "lzma", "zpaq", "woff2",
];

/// Level-aware Smart Auto-Store probe:
/// - Level 1..3 (Turbo/Balanced) on Deflate/ZIP: uses fast 3-point entropy + trial deflate.
/// - Level 4 (Good) or strong codecs (7Z/Zstd/XZ/Brotli/RAR5): skips only strictly incompressible
///   containers (`STRICT_INCOMPRESSIBLE_EXTS` with entropy > 7.65 or generic entropy > 7.88).
/// - Level 5..6 (Maximum/Ultra): NEVER auto-stores unless median entropy > 7.95 on already-packed video/archives.
pub fn should_auto_store_for_level(
    path: &Path,
    file: &mut File,
    size: u64,
    level: u32,
    strong_codec: bool,
) -> bool {
    if size < 4096 {
        return false;
    }
    if level >= 5 {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if !STRICT_INCOMPRESSIBLE_EXTS.contains(&ext.as_str()) {
            return false;
        }
        let offsets = [
            (size * 15) / 100,
            (size * 50) / 100,
            ((size * 85) / 100).min(size.saturating_sub(4096)),
        ];
        let mut hs = [0.0f64; 3];
        let mut buf = [0u8; 4096];
        for (i, off) in offsets.iter().enumerate() {
            if file.seek(SeekFrom::Start(*off)).is_ok() {
                let n = file.read(&mut buf).unwrap_or(0);
                hs[i] = shannon_entropy(&buf[..n]);
            }
        }
        let _ = file.seek(SeekFrom::Start(0));
        hs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        return hs[1] > 7.94;
    }
    if strong_codec || level >= 4 {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let strict_known = STRICT_INCOMPRESSIBLE_EXTS.contains(&ext.as_str());
        let offsets = [
            (size * 15) / 100,
            (size * 50) / 100,
            ((size * 85) / 100).min(size.saturating_sub(4096)),
        ];
        let mut hs = [0.0f64; 3];
        let mut buf = [0u8; 4096];
        for (i, off) in offsets.iter().enumerate() {
            if file.seek(SeekFrom::Start(*off)).is_ok() {
                let n = file.read(&mut buf).unwrap_or(0);
                hs[i] = shannon_entropy(&buf[..n]);
            }
        }
        let _ = file.seek(SeekFrom::Start(0));
        hs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median = hs[1];
        return if strict_known { median > 7.60 } else { median > 7.88 };
    }
    should_auto_store_file(path, file, size)
}

/// In-memory equivalent of `should_auto_store_for_level` using 3-point sampling + 16 KB trial
/// compression without any extra disk seeks (used by HyperZIP Path A).
pub fn should_auto_store_buffer_for_level(
    path: &Path,
    buf: &[u8],
    level: u32,
    strong_codec: bool,
) -> bool {
    let size = buf.len();
    if size < 4096 {
        return false;
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let sample_median = |data: &[u8]| -> f64 {
        if data.len() < 64 * 1024 {
            return shannon_entropy(&data[..data.len().min(4096)]);
        }
        let offs = [
            (data.len() * 15) / 100,
            (data.len() * 50) / 100,
            ((data.len() * 85) / 100).min(data.len().saturating_sub(4096)),
        ];
        let mut hs = [
            shannon_entropy(&data[offs[0]..(offs[0] + 4096).min(data.len())]),
            shannon_entropy(&data[offs[1]..(offs[1] + 4096).min(data.len())]),
            shannon_entropy(&data[offs[2]..(offs[2] + 4096).min(data.len())]),
        ];
        hs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        hs[1]
    };

    if level >= 5 {
        if !STRICT_INCOMPRESSIBLE_EXTS.contains(&ext.as_str()) {
            return false;
        }
        return sample_median(buf) > 7.94;
    }
    let median = sample_median(buf);
    if strong_codec || level >= 4 {
        let strict_known = STRICT_INCOMPRESSIBLE_EXTS.contains(&ext.as_str());
        return if strict_known { median > 7.60 } else { median > 7.88 };
    }
    let trial_eligible = matches!(ext.as_str(), "png" | "pdf" | "sqlite" | "db" | "pak" | "vpk" | "bsa" | "ba2");
    if trial_eligible && size >= 32 * 1024 && median >= 7.10 && median <= 7.85 {
        let mid = (size / 2).min(size.saturating_sub(16384));
        let slice = &buf[mid..(mid + 16384).min(size)];
        if let Ok(lvl) = libdeflater::CompressionLvl::new(1) {
            let mut comp = libdeflater::Compressor::new(lvl);
            let mut trial_out = vec![0u8; comp.deflate_compress_bound(slice.len())];
            if let Ok(n) = comp.deflate_compress(slice, &mut trial_out) {
                return n as f64 >= slice.len() as f64 * 0.96;
            }
        }
    }
    let known = is_likely_incompressible_ext(path);
    if known { median > 7.20 } else { median > 7.72 }
}

/// Multi-point Auto-Store probe for large files (>= 64 KB).
/// Samples 3 strategic 4 KB windows (15%, 50%, 85%) to avoid uncompressed headers/TOCs at offset 0,
/// computes median entropy, and runs a 16 KB level-1 trial deflate on borderline files (including PNG/PDF/SQLite/PAK).
pub fn should_auto_store_file(path: &Path, file: &mut File, size: u64) -> bool {
    if size < 4096 {
        return false;
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let known = is_likely_incompressible_ext(path);
    if size < 64 * 1024 {
        let mut s = [0u8; 4096];
        let n = file.read(&mut s).unwrap_or(0);
        let _ = file.seek(SeekFrom::Start(0));
        if n < 128 { return false; }
        let h = shannon_entropy(&s[..n]);
        return if known { h > 7.20 } else { h > 7.72 };
    }

    let offsets = [
        (size * 15) / 100,
        (size * 50) / 100,
        ((size * 85) / 100).min(size.saturating_sub(4096)),
    ];
    let mut hs = [0.0f64; 3];
    let mut buf = [0u8; 4096];
    for (i, off) in offsets.iter().enumerate() {
        if file.seek(SeekFrom::Start(*off)).is_ok() {
            let n = file.read(&mut buf).unwrap_or(0);
            hs[i] = shannon_entropy(&buf[..n]);
        }
    }
    hs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = hs[1];

    // Run 16 KB trial BEFORE hard 7.20 cutoff on partially-compressible formats (PNG/PDF/SQLite/game assets)
    let trial_eligible = matches!(ext.as_str(), "png" | "pdf" | "sqlite" | "db" | "pak" | "vpk" | "bsa" | "ba2");
    if (trial_eligible && median >= 7.10 && median <= 7.85) || (size >= 1024 * 1024 && median >= 7.15 && median <= 7.72) {
        let mid = (size / 2).min(size.saturating_sub(16384));
        if file.seek(SeekFrom::Start(mid)).is_ok() {
            let mut trial_in = [0u8; 16384];
            if file.read_exact(&mut trial_in).is_ok() {
                if let Ok(lvl) = libdeflater::CompressionLvl::new(1) {
                    let mut comp = libdeflater::Compressor::new(lvl);
                    let mut trial_out = vec![0u8; comp.deflate_compress_bound(trial_in.len())];
                    if let Ok(n) = comp.deflate_compress(&trial_in, &mut trial_out) {
                        let _ = file.seek(SeekFrom::Start(0));
                        return n as f64 >= trial_in.len() as f64 * 0.96;
                    }
                }
            }
        }
    }

    let _ = file.seek(SeekFrom::Start(0));
    if known { median > 7.20 } else { median > 7.72 }
}

/// Known archive format identifiers detected by magic bytes or extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    SevenZ,
    Rar,
    Tar,
    TarZst,
    TarGz,
    TarXz,
    TarBz2,
    TarLz4,
    TarBr,
    TarLzma,
    TarLz,
    TarSnappy,
    TarZ,
    Zst,
    Gz,
    Xz,
    Bz2,
    Lz4,
    Br,
    Lzma,
    Lzip,
    Snappy,
    UnixZ,
    Cab,
    Ar,
    Deb,
    Rpm,
    Cpio,
    Iso,
    Cfb,
    Lha,
    Arj,
    Xar,
    ArchLtar,
    SeaArc,
    FreeArc,
    Asar,
    Vpk,
    Pak,
    Wad,
    Bsa,
    Phar,
    Wim,
    Chm,
    Dmg,
    SquashFs,
    Zpaq,
    SevenZBridge,
    UuEncoded,
    SplitVolume,
    Unknown,
}

impl ArchiveFormat {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZ => "7z",
            Self::Rar => "rar",
            Self::Tar => "tar",
            Self::TarZst => "tar.zst",
            Self::TarGz => "tar.gz",
            Self::TarXz => "tar.xz",
            Self::TarBz2 => "tar.bz2",
            Self::TarLz4 => "tar.lz4",
            Self::TarBr => "tar.br",
            Self::TarLzma => "tar.lzma",
            Self::TarLz => "tar.lz",
            Self::TarSnappy => "tar.sz",
            Self::TarZ => "tar.Z",
            Self::Zst => "zst",
            Self::Gz => "gz",
            Self::Xz => "xz",
            Self::Bz2 => "bz2",
            Self::Lz4 => "lz4",
            Self::Br => "br",
            Self::Lzma => "lzma",
            Self::Lzip => "lz",
            Self::Snappy => "sz",
            Self::UnixZ => "Z",
            Self::Cab => "cab",
            Self::Ar => "ar",
            Self::Deb => "deb",
            Self::Rpm => "rpm",
            Self::Cpio => "cpio",
            Self::Iso => "iso",
            Self::Cfb => "msi",
            Self::Lha => "lzh",
            Self::Arj => "arj",
            Self::Xar => "xar",
            Self::ArchLtar => "arch",
            Self::SeaArc => "arc",
            Self::FreeArc => "arc",
            Self::Asar => "asar",
            Self::Vpk => "vpk",
            Self::Pak => "pak",
            Self::Wad => "wad",
            Self::Bsa => "bsa",
            Self::Phar => "phar",
            Self::Wim => "wim",
            Self::Chm => "chm",
            Self::Dmg => "dmg",
            Self::SquashFs => "squashfs",
            Self::Zpaq => "zpaq",
            Self::SevenZBridge => "img",
            Self::UuEncoded => "uue",
            Self::SplitVolume => "001",
            Self::Unknown => "unknown",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Zip => "ZIP",
            Self::SevenZ => "7-Zip",
            Self::Rar => "RAR",
            Self::Tar => "TAR",
            Self::TarZst => "TAR.ZST",
            Self::TarGz => "TAR.GZ",
            Self::TarXz => "TAR.XZ",
            Self::TarBz2 => "TAR.BZ2",
            Self::TarLz4 => "TAR.LZ4",
            Self::TarBr => "TAR.BR",
            Self::TarLzma => "TAR.LZMA",
            Self::TarLz => "TAR.LZ",
            Self::TarSnappy => "TAR.SZ",
            Self::TarZ => "TAR.Z",
            Self::Zst => "Zstandard",
            Self::Gz => "GZip",
            Self::Xz => "XZ",
            Self::Bz2 => "BZip2",
            Self::Lz4 => "LZ4",
            Self::Br => "Brotli",
            Self::Lzma => "LZMA",
            Self::Lzip => "LZip",
            Self::Snappy => "Snappy",
            Self::UnixZ => "Unix Compress (.Z)",
            Self::Cab => "Microsoft CAB",
            Self::Ar => "Unix AR",
            Self::Deb => "Debian Package",
            Self::Rpm => "RPM Package",
            Self::Cpio => "CPIO",
            Self::Iso => "ISO-9660 Image",
            Self::Cfb => "MSI / OLE CFB",
            Self::Lha => "LHA / LZH",
            Self::Arj => "ARJ",
            Self::Xar => "XAR / PKG",
            Self::ArchLtar => "ARCH (Lithtech LTAR)",
            Self::SeaArc => "SEA ARC",
            Self::FreeArc => "FreeArc (.arc/.arch)",
            Self::Asar => "Electron ASAR",
            Self::Vpk => "Valve VPK",
            Self::Pak => "Quake PAK",
            Self::Wad => "Doom WAD",
            Self::Bsa => "Bethesda BSA/BA2",
            Self::Phar => "PHP PHAR",
            Self::Wim => "Windows WIM",
            Self::Chm => "Microsoft CHM",
            Self::Dmg => "Apple DMG",
            Self::SquashFs => "SquashFS",
            Self::Zpaq => "ZPAQ",
            Self::SevenZBridge => "Disk / OS / Firmware",
            Self::UuEncoded => "UU / XX / B64",
            Self::SplitVolume => "Split Volume",
            Self::Unknown => "Unknown",
        }
    }
}

/// Detect archive format from compound extensions first, then universal magic-byte sniffing
/// (so `.arch`, `.bin`, `.dat`, or renamed containers always dispatch to the real engine!).
pub fn detect_format(path: &Path) -> ArchiveFormat {
    let fname = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    // Compound tar extensions
    if fname.ends_with(".tar.zst") || fname.ends_with(".tar.zstd") || fname.ends_with(".tzst") {
        return ArchiveFormat::TarZst;
    }
    if fname.ends_with(".tar.gz") || fname.ends_with(".tar.gzip") || fname.ends_with(".tgz") {
        return ArchiveFormat::TarGz;
    }
    if fname.ends_with(".tar.xz") || fname.ends_with(".txz") {
        return ArchiveFormat::TarXz;
    }
    if fname.ends_with(".tar.bz2") || fname.ends_with(".tar.bzip2") || fname.ends_with(".tbz2") || fname.ends_with(".tbz") {
        return ArchiveFormat::TarBz2;
    }
    if fname.ends_with(".tar.lz4") || fname.ends_with(".tlz4") {
        return ArchiveFormat::TarLz4;
    }
    if fname.ends_with(".tar.br") || fname.ends_with(".tbr") {
        return ArchiveFormat::TarBr;
    }
    if fname.ends_with(".tar.lzma") || fname.ends_with(".tlz") {
        return ArchiveFormat::TarLzma;
    }
    if fname.ends_with(".tar.lz") {
        return ArchiveFormat::TarLz;
    }
    if fname.ends_with(".tar.sz") || fname.ends_with(".tar.snappy") {
        return ArchiveFormat::TarSnappy;
    }
    if fname.ends_with(".tar.z") || fname.ends_with(".taz") {
        return ArchiveFormat::TarZ;
    }
    if fname.ends_with(".deb") || fname.ends_with(".udeb") || fname.ends_with(".ipk") || fname.ends_with(".opk") {
        return ArchiveFormat::Deb;
    }
    if fname.ends_with(".rpm") {
        return ArchiveFormat::Rpm;
    }
    if fname.ends_with(".001") {
        return ArchiveFormat::SplitVolume;
    }
    if fname.ends_with(".phar") {
        return ArchiveFormat::Phar;
    }

    // Universal magic-byte sniffing (handles .arch, .dat, renamed archives, SFX, etc.)
    if let Ok(mut f) = File::open(path) {
        let mut head = [0u8; 512];
        let n = f.read(&mut head).unwrap_or(0);
        let h = &head[..n];

        if h.len() >= 4 && (&h[0..4] == b"PK\x03\x04" || &h[0..4] == b"PK\x05\x06" || &h[0..4] == b"PK\x07\x08") {
            return ArchiveFormat::Zip;
        }
        if h.len() >= 6 && &h[0..6] == b"7z\xBC\xAF\x27\x1C" {
            return ArchiveFormat::SevenZ;
        }
        if h.len() >= 7 && &h[0..7] == b"Rar!\x1A\x07\x00" {
            return ArchiveFormat::Rar;
        }
        if h.len() >= 8 && &h[0..8] == b"Rar!\x1A\x07\x01\x00" {
            return ArchiveFormat::Rar;
        }
        if h.len() >= 4 && &h[0..4] == b"LTAR" {
            return ArchiveFormat::ArchLtar;
        }
        if h.len() >= 4 && &h[0..4] == b"ArC\x01" {
            return ArchiveFormat::FreeArc;
        }
        if h.len() >= 4 && &h[0..4] == b"PACK" {
            return ArchiveFormat::Pak;
        }
        if h.len() >= 4 && &h[0..4] == [0x34, 0x12, 0xAA, 0x55] {
            return ArchiveFormat::Vpk;
        }
        if h.len() >= 4 && (&h[0..4] == b"IWAD" || &h[0..4] == b"PWAD") {
            return ArchiveFormat::Wad;
        }
        if h.len() >= 4 && (&h[0..4] == b"BSA\0" || &h[0..4] == b"BTDX") {
            return ArchiveFormat::Bsa;
        }
        if h.len() >= 16 && u32::from_le_bytes([h[0], h[1], h[2], h[3]]) == 4 && h[16..].windows(8).any(|w| w == b"\"files\":") {
            return ArchiveFormat::Asar;
        }
        if h.len() >= 4 && &h[0..4] == [0x28, 0xB5, 0x2F, 0xFD] {
            return ArchiveFormat::Zst;
        }
        if h.len() >= 2 && h[0] == 0x1F && h[1] == 0x8B {
            return ArchiveFormat::Gz;
        }
        if h.len() >= 6 && &h[0..6] == [0xFD, 0x37, 0x7A, 0x58, 0x5A, 0x00] {
            return ArchiveFormat::Xz;
        }
        if h.len() >= 3 && &h[0..3] == b"BZh" {
            return ArchiveFormat::Bz2;
        }
        if h.len() >= 4 && &h[0..4] == [0x04, 0x22, 0x4D, 0x18] {
            return ArchiveFormat::Lz4;
        }
        if h.len() >= 4 && &h[0..4] == b"LZIP" {
            return ArchiveFormat::Lzip;
        }
        if h.len() >= 10 && &h[0..10] == b"\xFF\x06\x00\x00sNaPpY" {
            return ArchiveFormat::Snappy;
        }
        if h.len() >= 2 && h[0] == 0x1F && h[1] == 0x9D {
            return ArchiveFormat::UnixZ;
        }
        if h.len() >= 4 && &h[0..4] == b"MSCF" {
            return ArchiveFormat::Cab;
        }
        if h.len() >= 8 && &h[0..8] == b"!<arch>\n" {
            return ArchiveFormat::Ar;
        }
        if h.len() >= 4 && &h[0..4] == [0xED, 0xAB, 0xEE, 0xDB] {
            return ArchiveFormat::Rpm;
        }
        if h.len() >= 6 && (&h[0..6] == b"070701" || &h[0..6] == b"070702" || &h[0..6] == b"070707") {
            return ArchiveFormat::Cpio;
        }
        if h.len() >= 8 && &h[0..8] == [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1] {
            return ArchiveFormat::Cfb;
        }
        if h.len() >= 7 && h[2] == b'-' && h[3] == b'l' && h[6] == b'-' {
            return ArchiveFormat::Lha;
        }
        if h.len() >= 2 && h[0] == 0x60 && h[1] == 0xEA {
            return ArchiveFormat::Arj;
        }
        if h.len() >= 4 && &h[0..4] == b"xar!" {
            return ArchiveFormat::Xar;
        }
        if h.len() >= 8 && &h[0..8] == b"MSWIM\0\0\0" {
            return ArchiveFormat::Wim;
        }
        if h.len() >= 4 && &h[0..4] == b"ITSF" {
            return ArchiveFormat::Chm;
        }
        if h.len() >= 4 && (&h[0..4] == b"hsqs" || &h[0..4] == b"sqsh" || &h[0..4] == b"shsq" || &h[0..4] == b"qshs") {
            return ArchiveFormat::SquashFs;
        }
        if h.len() >= 4 && (&h[0..4] == b"zPQ\x01" || &h[0..4] == b"7kSt") {
            return ArchiveFormat::Zpaq;
        }
        if h.len() >= 262 && &h[257..262] == b"ustar" {
            return ArchiveFormat::Tar;
        }
        if h.starts_with(b"begin ") || h.starts_with(b"begin-base64 ") {
            return ArchiveFormat::UuEncoded;
        }
        if h.len() >= 8 && &h[0..8] == b"conectix" {
            return ArchiveFormat::SevenZBridge;
        }
        if h.len() >= 8 && &h[0..8] == b"vhdxfile" {
            return ArchiveFormat::SevenZBridge;
        }
        if h.len() >= 4 && &h[0..4] == b"KDMV" {
            return ArchiveFormat::SevenZBridge;
        }
        if h.len() >= 4 && &h[0..4] == [0x51, 0x46, 0x49, 0xFB] {
            return ArchiveFormat::SevenZBridge;
        }
        if h.len() >= 15 && &h[0..2] == [0x1A, 0x01] || (h.len() >= 15 && h[0] == 0x1A && matches!(h[1], 2..=9) && fname.ends_with(".arc")) {
            return ArchiveFormat::SeaArc;
        }

        // ISO-9660 primary volume descriptor signature `CD001` at offset 0x8001
        if f.seek(SeekFrom::Start(0x8001)).is_ok() {
            let mut iso_sig = [0u8; 5];
            if f.read_exact(&mut iso_sig).is_ok() && &iso_sig == b"CD001" {
                return ArchiveFormat::Iso;
            }
        }
        // Apple DMG `koly` trailer at EOF-512
        if let Ok(meta) = f.metadata() {
            if meta.len() >= 512 && f.seek(SeekFrom::End(-512)).is_ok() {
                let mut koly = [0u8; 4];
                if f.read_exact(&mut koly).is_ok() && &koly == b"koly" {
                    return ArchiveFormat::Dmg;
                }
            }
            // Check if PE executable (.exe) is actually a self-extracting ZIP archive (SFX)
            if h.len() >= 2 && &h[0..2] == b"MZ" && fname.ends_with(".exe") {
                let tail_len = meta.len().min(65557);
                if f.seek(SeekFrom::End(-(tail_len as i64))).is_ok() {
                    let mut tail = vec![0u8; tail_len as usize];
                    if f.read_exact(&mut tail).is_ok() && tail.windows(4).any(|w| w == b"PK\x05\x06") {
                        return ArchiveFormat::Zip;
                    }
                }
            }
        }
    }

    // Extension fallback (160+ extensions)
    match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "zip" | "zipx" | "z01" | "jar" | "war" | "ear" | "apk" | "xapk" | "apkm" | "aab" | "ipa"
        | "xpi" | "crx" | "whl" | "nupkg" | "vsix" | "epub" | "cbz" | "docx" | "dotx" | "xlsx"
        | "xltx" | "pptx" | "potx" | "odt" | "ods" | "odp" | "odg" | "odf" | "odb" | "oxt"
        | "kmz" | "mcpack" | "mcworld" | "mcaddon" | "pk3" | "pk4" | "pk7" | "scs" | "love"
        | "sb3" | "3mf" | "usdz" | "appx" | "msix" | "msixbundle" | "fb2z" => ArchiveFormat::Zip,
        "7z" | "cb7" => ArchiveFormat::SevenZ,
        "rar" | "cbr" | "r00" | "r01" => ArchiveFormat::Rar,
        "tar" | "cbt" | "ova" | "gem" | "crate" => ArchiveFormat::Tar,
        "zst" | "zstd" => ArchiveFormat::Zst,
        "gz" | "gzip" | "svgz" => ArchiveFormat::Gz,
        "xz" => ArchiveFormat::Xz,
        "bz2" | "bzip2" => ArchiveFormat::Bz2,
        "lz4" => ArchiveFormat::Lz4,
        "br" | "brotli" => ArchiveFormat::Br,
        "lzma" => ArchiveFormat::Lzma,
        "lz" => ArchiveFormat::Lzip,
        "sz" | "snappy" => ArchiveFormat::Snappy,
        "z" => ArchiveFormat::UnixZ,
        "cab" => ArchiveFormat::Cab,
        "ar" | "a" | "lib" => ArchiveFormat::Ar,
        "cpio" => ArchiveFormat::Cpio,
        "iso" => ArchiveFormat::Iso,
        "msi" | "msp" | "msm" | "cfb" | "ole" | "doc" | "xls" | "ppt" | "aaf" => ArchiveFormat::Cfb,
        "lha" | "lzh" => ArchiveFormat::Lha,
        "arj" | "a01" => ArchiveFormat::Arj,
        "xar" | "pkg" | "xip" => ArchiveFormat::Xar,
        "arch" | "arch00" | "arch01" | "arch05" | "arch06" => ArchiveFormat::ArchLtar,
        "arc" | "wrc" => ArchiveFormat::FreeArc,
        "asar" => ArchiveFormat::Asar,
        "vpk" => ArchiveFormat::Vpk,
        "pak" => ArchiveFormat::Pak,
        "wad" => ArchiveFormat::Wad,
        "bsa" | "ba2" => ArchiveFormat::Bsa,
        "phar" => ArchiveFormat::Phar,
        "wim" | "esd" | "swm" | "ppkg" => ArchiveFormat::Wim,
        "chm" | "chi" | "chq" | "chw" => ArchiveFormat::Chm,
        "dmg" => ArchiveFormat::Dmg,
        "squashfs" | "sfs" | "snap" => ArchiveFormat::SquashFs,
        "zpaq" => ArchiveFormat::Zpaq,
        "udf" | "img" | "ima" | "vhd" | "vhdx" | "avhdx" | "vmdk" | "vdi" | "qcow" | "qcow2"
        | "qcow2c" | "apfs" | "hfs" | "hfsx" | "ntfs" | "fat" | "ext" | "ext2" | "ext3" | "ext4"
        | "cramfs" | "simg" | "mbr" | "gpt" | "apm" | "lpimg" | "nsis" | "hxs" | "hxi" | "hxr"
        | "hxq" | "hxw" | "lit" | "mslz" | "pmd" | "swf" | "elf" | "macho" | "scap" | "uefif"
        | "obj" | "ace" | "cba" | "zoo" | "sit" | "dar" | "pea" => ArchiveFormat::SevenZBridge,
        "uu" | "uue" | "xxe" | "b64" | "hqx" => ArchiveFormat::UuEncoded,
        _ => ArchiveFormat::Unknown,
    }
}

/// Complete list of 160+ supported archive, package, disk, firmware & game container extensions.
pub const ALL_ASSOCIATED_EXTENSIONS: &[&str] = &[
    // Core & Multi-codec Archives
    "zip", "zipx", "z01", "7z", "rar", "r00", "r01", "tar", "ova", "gem", "crate",
    "gz", "gzip", "tgz", "svgz", "xz", "txz", "bz2", "bzip2", "tbz2", "tbz",
    "zst", "zstd", "tzst", "lz4", "tlz4", "br", "tbr", "lzma", "tlz", "lz", "sz", "z", "taz",
    // Classic, .arch & High-Compression Formats
    "arch", "arch00", "arch01", "arch05", "arch06", "arc", "wrc",
    "cab", "lha", "lzh", "arj", "a01", "ace", "zoo", "sit", "pea", "dar", "zpaq", "pmd",
    "uue", "uu", "xxe", "b64", "hqx", "001", "sfx",
    // Game & App Containers
    "asar", "vpk", "pak", "wad", "bsa", "ba2", "phar", "pk3", "pk4", "pk7",
    "mcpack", "mcworld", "mcaddon", "scs", "love", "sb3", "3mf", "usdz",
    // OS Packages & Installers
    "ar", "a", "lib", "deb", "udeb", "ipk", "opk", "rpm", "cpio",
    "msi", "msp", "msm", "cfb", "ole", "xar", "pkg", "xip",
    "wim", "esd", "swm", "ppkg", "chm", "chi", "chq", "chw",
    "hxs", "hxi", "hxr", "hxq", "hxw", "lit", "nsis", "mslz",
    // Disk, VM & Filesystem Images
    "iso", "udf", "img", "ima", "dmg", "squashfs", "sfs", "snap",
    "vhd", "vhdx", "avhdx", "vmdk", "vdi", "qcow", "qcow2", "qcow2c",
    "apfs", "hfs", "hfsx", "ntfs", "fat", "ext", "ext2", "ext3", "ext4",
    "cramfs", "simg", "mbr", "gpt", "apm", "lpimg",
    // Firmware & Binary Containers
    "elf", "macho", "scap", "uefif", "obj", "swf", "flv",
    // App, Document & Comic Containers (ZIP/RAR/7z/TAR based)
    "cbz", "cbr", "cb7", "cbt", "cba",
    "jar", "war", "ear", "apk", "xapk", "apkm", "aab", "ipa", "xpi", "crx",
    "whl", "nupkg", "vsix", "appx", "msix", "msixbundle", "epub", "fb2z", "kmz",
    "docx", "dotx", "xlsx", "xltx", "pptx", "potx", "odt", "ods", "odp", "odg", "odf", "odb", "oxt",
];

pub const RECOMMENDED_EXTENSIONS: &[&str] = &[
    "zip", "zipx", "7z", "rar", "tar", "gz", "tgz", "xz", "txz", "bz2", "tbz2",
    "zst", "tzst", "lz4", "br", "lzma", "arch", "arch00", "arch05", "arc",
    "cab", "iso", "lzh", "lha", "arj", "cpio", "deb", "rpm", "wim", "asar", "pak", "vpk", "001",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FormatDescriptor {
    pub category: String,
    pub label: String,
    pub extensions: Vec<String>,
    pub can_read: bool,
    pub can_write: bool,
    pub engine: String,
}

pub fn format_catalog() -> Vec<FormatDescriptor> {
    let mk = |cat: &str, label: &str, exts: &[&str], r: bool, w: bool, eng: &str| FormatDescriptor {
        category: cat.to_string(),
        label: label.to_string(),
        extensions: exts.iter().map(|s| s.to_string()).collect(),
        can_read: r,
        can_write: w,
        engine: eng.to_string(),
    };
    vec![
        mk("core", "ZIP / ZIP64 (HyperZIP v2)", &["zip", "zipx", "z01", "sfx"], true, true, "native"),
        mk("core", "7-Zip (LZMA2/Zstd/PPMd)", &["7z", "cb7"], true, true, "native"),
        mk("core", "RAR / RAR4 / RAR5 (Native + UnRAR)", &["rar", "r00", "r01", "cbr"], true, true, "native"),
        mk("core", "TAR & Streams", &["tar", "tar.zst", "tzst", "tar.gz", "tgz", "tar.xz", "txz", "tar.bz2", "tbz2", "tbz", "tar.lz4", "tlz4", "tar.br", "tbr", "tar.sz", "tar.lzma", "tlz", "tar.lz", "tar.z", "taz", "ova", "gem", "crate"], true, true, "native"),
        mk("core", "Single-File Codecs", &["zst", "zstd", "gz", "gzip", "svgz", "xz", "bz2", "bzip2", "lz4", "br", "brotli", "lzma", "lz", "sz", "z", "pmd"], true, true, "native"),
        mk("classic", "ARCH / Lithtech LTAR", &["arch", "arch00", "arch01", "arch05", "arch06"], true, false, "native"),
        mk("classic", "ARC / FreeArc", &["arc", "wrc"], true, false, "native+bridge"),
        mk("classic", "Microsoft CAB", &["cab"], true, true, "native"),
        mk("classic", "LHA / LZH / ARJ", &["lha", "lzh", "arj", "a01"], true, false, "native"),
        mk("classic", "Legacy / Text Encodings", &["uue", "uu", "xxe", "b64", "hqx", "ace", "cba", "zoo", "sit", "pea", "dar", "zpaq", "001"], true, false, "native+bridge"),
        mk("games", "Electron ASAR", &["asar"], true, true, "native"),
        mk("games", "Quake / Half-Life PAK", &["pak"], true, true, "native"),
        mk("games", "Valve Source VPK", &["vpk"], true, false, "native"),
        mk("games", "Doom / Build WAD", &["wad"], true, false, "native"),
        mk("games", "Bethesda BSA / BA2", &["bsa", "ba2"], true, false, "native"),
        mk("games", "Game Asset Packages", &["pk3", "pk4", "pk7", "mcpack", "mcworld", "mcaddon", "scs", "love", "sb3"], true, true, "native"),
        mk("packages", "Unix AR / DEB / RPM / CPIO", &["ar", "a", "lib", "deb", "udeb", "ipk", "opk", "rpm", "cpio"], true, true, "native"),
        mk("packages", "MSI / OLE / XAR / PKG", &["msi", "msp", "msm", "cfb", "ole", "xar", "pkg", "xip"], true, false, "native"),
        mk("packages", "Windows WIM / CHM / NSIS", &["wim", "esd", "swm", "ppkg", "chm", "chi", "chq", "chw", "hxs", "hxi", "hxr", "hxq", "hxw", "lit", "nsis", "mslz"], true, true, "bridge"),
        mk("packages", "PHP PHAR & Mobile/App", &["phar", "apk", "xapk", "apkm", "aab", "ipa", "appx", "msix", "msixbundle", "jar", "war", "ear", "xpi", "crx", "whl", "nupkg", "vsix"], true, true, "native"),
        mk("disks", "ISO-9660 / Joliet", &["iso"], true, true, "native"),
        mk("disks", "VM & Disk Images", &["udf", "img", "ima", "dmg", "squashfs", "sfs", "snap", "vhd", "vhdx", "avhdx", "vmdk", "vdi", "qcow", "qcow2", "qcow2c", "apfs", "hfs", "hfsx", "ntfs", "fat", "ext", "ext2", "ext3", "ext4", "cramfs", "simg", "mbr", "gpt", "apm", "lpimg"], true, false, "bridge"),
        mk("docs", "Documents, 3D & Comics", &["epub", "fb2z", "cbz", "cbt", "docx", "dotx", "xlsx", "xltx", "pptx", "potx", "odt", "ods", "odp", "odg", "odf", "odb", "oxt", "kmz", "3mf", "usdz"], true, true, "native"),
        mk("firmware", "Firmware & Binaries", &["elf", "macho", "scap", "uefif", "obj", "swf", "flv"], true, false, "bridge"),
    ]
}
