use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Extensions that are almost always already compressed or encrypted.
/// Auto-Store skips pointless CPU deflate and copies them at NVMe wire speed.
const INCOMPRESSIBLE_EXTS: &[&str] = &[
    "jpg", "jpeg", "jxl", "webp", "avif", "heic", "heif", "png", "gif", "mp4", "m4v", "mkv",
    "avi", "mov", "webm", "wmv", "flv", "ts", "mts", "mp3", "m4a", "aac", "ogg", "oga", "opus",
    "flac", "wma", "zip", "7z", "rar", "gz", "gzip", "tgz", "xz", "txz", "zst", "zstd", "tzst",
    "bz2", "bzip2", "tbz2", "lz4", "br", "brotli", "lzma", "lz", "cab", "deb", "rpm", "apk",
    "aab", "ipa", "xpi", "crx", "jar", "war", "ear", "whl", "nupkg", "vsix", "epub", "cbz",
    "cbr", "docx", "xlsx", "pptx", "odt", "ods", "odp", "woff2", "pdf", "dmg", "zpaq", "arj",
    "lha", "lzh", "xar", "pkg", "chm", "wim", "esd", "swm", "squashfs",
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
    let len = sample.len() as f64;
    let mut h = 0.0f64;
    for &c in &counts {
        if c > 0 {
            let p = c as f64 / len;
            h -= p * p.log2();
        }
    }
    h
}

/// Decide whether to skip compression (store verbatim) for maximum speed.
/// Returns `true` when Auto-Store believes compression would waste CPU for < 1% gain.
pub fn should_auto_store(path: &Path, sample: &[u8]) -> bool {
    if sample.len() < 128 {
        return false;
    }
    let h = shannon_entropy(sample);
    if is_likely_incompressible_ext(path) {
        // Still allow compression if someone saved a compressible BMP/XML with wrong ext
        return h > 7.45;
    }
    h > 7.92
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
    Wim,
    Chm,
    Dmg,
    SquashFs,
    Zpaq,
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
            Self::Wim => "wim",
            Self::Chm => "chm",
            Self::Dmg => "dmg",
            Self::SquashFs => "squashfs",
            Self::Zpaq => "zpaq",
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
            Self::Wim => "Windows WIM",
            Self::Chm => "Microsoft CHM",
            Self::Dmg => "Apple DMG",
            Self::SquashFs => "SquashFS",
            Self::Zpaq => "ZPAQ",
            Self::UuEncoded => "UU/XX/B64",
            Self::SplitVolume => "Split Volume",
            Self::Unknown => "Unknown",
        }
    }
}

/// Detect archive format from file extension first (for compound `.tar.*`), then magic bytes.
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
    if fname.ends_with(".deb") {
        return ArchiveFormat::Deb;
    }
    if fname.ends_with(".rpm") {
        return ArchiveFormat::Rpm;
    }
    if fname.ends_with(".001") {
        return ArchiveFormat::SplitVolume;
    }

    // Magic byte sniffing overrides misleading extensions (e.g. .bin / .dat / renamed archive)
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
        if h.len() >= 4 && (&h[0..4] == b"hsqs" || &h[0..4] == b"sqsh") {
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
        }
    }

    // Fallback to extension mapping
    match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "zip" | "zipx" | "jar" | "war" | "ear" | "apk" | "aab" | "ipa" | "xpi" | "crx"
        | "whl" | "nupkg" | "vsix" | "epub" | "cbz" | "docx" | "xlsx" | "pptx" | "odt"
        | "ods" | "odp" | "kmz" | "mcpack" | "mcworld" | "pk3" | "pk4" | "fb2z" => ArchiveFormat::Zip,
        "7z" | "cb7" => ArchiveFormat::SevenZ,
        "rar" | "cbr" | "r00" => ArchiveFormat::Rar,
        "tar" | "cbt" => ArchiveFormat::Tar,
        "zst" | "zstd" => ArchiveFormat::Zst,
        "gz" | "gzip" => ArchiveFormat::Gz,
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
        "msi" | "msp" | "cfb" | "ole" | "doc" | "xls" | "ppt" => ArchiveFormat::Cfb,
        "lha" | "lzh" => ArchiveFormat::Lha,
        "arj" => ArchiveFormat::Arj,
        "xar" | "pkg" => ArchiveFormat::Xar,
        "wim" | "esd" | "swm" => ArchiveFormat::Wim,
        "chm" => ArchiveFormat::Chm,
        "dmg" => ArchiveFormat::Dmg,
        "squashfs" | "sfs" | "snap" => ArchiveFormat::SquashFs,
        "zpaq" => ArchiveFormat::Zpaq,
        "uu" | "uue" | "xxe" | "b64" | "hqx" => ArchiveFormat::UuEncoded,
        _ => ArchiveFormat::Unknown,
    }
}

/// Complete list of supported archive extensions for Windows associations & UI matrix.
pub const ALL_ASSOCIATED_EXTENSIONS: &[&str] = &[
    "zip", "7z", "rar", "tar", "gz", "tgz", "xz", "txz", "bz2", "tbz2", "tbz",
    "zst", "zstd", "tzst", "lz4", "tlz4", "br", "tbr", "lzma", "tlz", "lz", "sz", "z",
    "cab", "iso", "ar", "deb", "rpm", "cpio", "msi", "msp", "lha", "lzh", "arj",
    "xar", "pkg", "wim", "esd", "swm", "chm", "dmg", "squashfs", "zpaq",
    "cbz", "cbr", "cb7", "cbt", "jar", "war", "ear", "apk", "xpi", "crx", "whl",
    "nupkg", "vsix", "epub", "uue", "uu", "xxe", "001",
];

pub const RECOMMENDED_EXTENSIONS: &[&str] = &[
    "zip", "7z", "rar", "tar", "gz", "tgz", "xz", "txz", "bz2", "tbz2",
    "zst", "tzst", "lz4", "br", "lzma", "cab", "iso", "lzh", "lha", "arj",
    "cpio", "deb", "rpm", "wim", "001",
];
