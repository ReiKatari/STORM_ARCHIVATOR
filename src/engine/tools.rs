use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};

use crate::engine::codecs::{extract_archive, pack_archive};
use crate::engine::scheduler::ResourceProfile;
use crate::engine::zip_fast::NoopProgress;
use crate::models::{BenchmarkRow, ExtractOptions, HashReport, PackOptions};
use crate::storage::{detect_external_7zip, detect_external_winrar};

fn hex_lower(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Compute CRC32, MD5, SHA-1, SHA-256, SHA-512, and BLAKE3 in a single streaming pass!
pub fn compute_hashes(path: &Path) -> Result<HashReport> {
    let t0 = Instant::now();
    let mut f = File::open(path)?;
    let size = f.metadata()?.len();
    let mut crc = crc32fast::Hasher::new();
    let mut md5 = Md5::new();
    let mut sha1 = Sha1::new();
    let mut sha256 = Sha256::new();
    let mut sha512 = Sha512::new();
    let mut b3 = blake3::Hasher::new();

    let mut buf = vec![0u8; 2 * 1024 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 { break; }
        let chunk = &buf[..n];
        crc.update(chunk);
        md5.update(chunk);
        sha1.update(chunk);
        sha256.update(chunk);
        sha512.update(chunk);
        b3.update(chunk);
    }

    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let speed_mb_s = (size as f64 / (1024.0 * 1024.0)) / (elapsed_ms / 1000.0).max(0.001);

    Ok(HashReport {
        path: path.to_string_lossy().to_string(),
        size,
        crc32: format!("{:08X}", crc.finalize()),
        md5: hex_lower(&md5.finalize()),
        sha1: hex_lower(&sha1.finalize()),
        sha256: hex_lower(&sha256.finalize()),
        sha512: hex_lower(&sha512.finalize()),
        blake3: b3.finalize().to_hex().to_string(),
        elapsed_ms,
        speed_mb_s,
    })
}

/// Generate a realistic synthetic mixed corpus (~64 MB) for in-app speed benchmarking.
fn build_bench_corpus(dir: &Path) -> Result<u64> {
    fs::create_dir_all(dir)?;
    let sub_code = dir.join("source");
    let sub_json = dir.join("data");
    let sub_logs = dir.join("logs");
    let sub_media = dir.join("media");
    for d in [&sub_code, &sub_json, &sub_logs, &sub_media] {
        fs::create_dir_all(d)?;
    }
    let mut total = 0u64;

    // 180 realistic source files (~14 MB)
    let code_block = b"pub fn process_archive_chunk(input: &[u8], level: u32) -> Result<Vec<u8>> {\n    let mut hasher = crc32fast::Hasher::new();\n    hasher.update(input);\n    let compressed = compress_fast(input, level)?;\n    Ok(compressed)\n}\n";
    for i in 0..180 {
        let p = sub_code.join(format!("module_{i:03}.rs"));
        let mut buf = Vec::with_capacity(80 * 1024);
        for k in 0..380 {
            buf.extend_from_slice(format!("// block {i}-{k}\n").as_bytes());
            buf.extend_from_slice(code_block);
        }
        fs::write(&p, &buf)?;
        total += buf.len() as u64;
    }

    // 80 structured JSON records (~14 MB)
    for i in 0..80 {
        let p = sub_json.join(format!("dataset_{i:03}.json"));
        let mut s = String::with_capacity(180 * 1024);
        s.push('[');
        for k in 0..1600 {
            if k > 0 { s.push(','); }
            s.push_str(&format!("{{\"id\":{k},\"shard\":{i},\"name\":\"STORM_NODE_{k}\",\"status\":\"active\",\"ratio\":0.42}}"));
        }
        s.push(']');
        fs::write(&p, s.as_bytes())?;
        total += s.len() as u64;
    }

    // 1 large structured log file (24 MB) to trigger parallel striped deflate
    let big_log = sub_logs.join("server_trace_24mb.log");
    {
        let mut f = File::create(&big_log)?;
        let line = b"[2026-12-25 03:30:00.123] INFO storm::engine: parallel worker finished chunk checksum=A1B2C3D4 ratio=31.4% speed=1420.5MB/s\n";
        let mut written = 0u64;
        while written < 24 * 1024 * 1024 {
            f.write_all(line)?;
            written += line.len() as u64;
        }
        total += written;
    }

    // 8 incompressible pseudo-random media files (12 MB total) to test Smart Auto-Store
    let mut rng_state: u64 = 0x5EED_C0DE_1234_5678;
    for i in 0..8 {
        let p = sub_media.join(format!("clip_{i:02}.mp4"));
        let mut buf = vec![0u8; 1536 * 1024];
        for b in buf.iter_mut() {
            rng_state = rng_state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            *b = (rng_state >> 32) as u8;
        }
        fs::write(&p, &buf)?;
        total += buf.len() as u64;
    }

    Ok(total)
}

#[cfg(target_os = "windows")]
fn hide_win(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000);
}
#[cfg(not(target_os = "windows"))]
fn hide_win(_cmd: &mut Command) {}

/// Run live head-to-head benchmark comparing STORM ARCHIVATOR formats + detected WinRAR / 7-Zip.
pub fn run_live_benchmark(include_external: bool) -> Result<Vec<BenchmarkRow>> {
    let base = std::env::temp_dir().join(format!("storm_bench_{}", rand::random::<u32>()));
    let corpus = base.join("corpus");
    let out_dir = base.join("out");
    let ext_dir = base.join("ext");
    fs::create_dir_all(&out_dir)?;
    let corpus_bytes = build_bench_corpus(&corpus)?;
    let corpus_mb = corpus_bytes as f64 / (1024.0 * 1024.0);
    let mut rows = Vec::new();

    let storm_cases = [
        ("STORM ARCHIVATOR", "zip", ResourceProfile::Turbo, "Turbo", 2u32),
        ("STORM ARCHIVATOR", "zip", ResourceProfile::Balanced, "Balanced", 3u32),
        ("STORM ARCHIVATOR", "tar.lz4", ResourceProfile::Turbo, "Turbo", 1u32),
        ("STORM ARCHIVATOR", "tar.zst", ResourceProfile::Turbo, "Turbo", 2u32),
        ("STORM ARCHIVATOR", "tar.gz", ResourceProfile::Turbo, "Turbo", 2u32),
        ("STORM ARCHIVATOR", "7z", ResourceProfile::Turbo, "Turbo", 1u32),
        ("STORM ARCHIVATOR", "7z", ResourceProfile::Balanced, "Balanced", 3u32),
    ];

    for (tool, fmt, profile, prof_label, lvl) in storm_cases {
        let arch = out_dir.join(format!("storm_{prof_label}_{}.{}", fmt.replace('.', "_"), fmt));
        let ed = ext_dir.join(format!("storm_{prof_label}_{}", fmt.replace('.', "_")));
        let p_opts = PackOptions {
            sources: vec![corpus.to_string_lossy().to_string()],
            output_path: arch.to_string_lossy().to_string(),
            format: fmt.to_string(),
            level: lvl,
            method: String::new(),
            profile,
            custom_threads: 0,
            ram_limit_mb: 512,
            smart_auto_store: true,
            password: String::new(),
            aes256: true,
            encrypt_headers: false,
            solid: fmt == "7z",
            split_mb: 0,
            comment: String::new(),
            excludes: Vec::new(),
            base_dir: corpus.to_string_lossy().to_string(),
            delete_sources_after: false,
            verify_after_pack: false,
            sfx: false,
            separate_archives: false,
        };
        let t0 = Instant::now();
        let out_sz = pack_archive(&p_opts, Arc::new(NoopProgress))?;
        let pack_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let e_opts = ExtractOptions {
            archive_path: arch.to_string_lossy().to_string(),
            dest_dir: ed.to_string_lossy().to_string(),
            smart_extract: false,
            selected_entries: Vec::new(),
            password: String::new(),
            encoding: "auto".to_string(),
            overwrite: true,
            profile,
            custom_threads: 0,
            ram_limit_mb: 512,
            preserve_timestamps: false,
            delete_archive_after: false,
        };
        let t1 = Instant::now();
        let (_, _) = extract_archive(&e_opts, Arc::new(NoopProgress))?;
        let unpack_ms = t1.elapsed().as_secs_f64() * 1000.0;

        rows.push(BenchmarkRow {
            tool: tool.to_string(),
            format: fmt.to_uppercase(),
            profile: prof_label.to_string(),
            corpus_mb,
            output_mb: out_sz as f64 / (1024.0 * 1024.0),
            ratio_pct: (out_sz as f64 / corpus_bytes as f64) * 100.0,
            pack_ms,
            pack_mb_s: corpus_mb / (pack_ms / 1000.0).max(0.001),
            unpack_ms,
            unpack_mb_s: corpus_mb / (unpack_ms / 1000.0).max(0.001),
            peak_ram_mb: 0.0,
            verified: true,
        });
        let _ = fs::remove_dir_all(&ed);
    }

    // STORM RAR5 benchmarks (Turbo lvl 1 & Balanced lvl 3 - native Store + LPT shards + hybrid Mmap extract)
    if detect_external_winrar().is_some() {
        for (lvl, prof_label) in [(1u32, "Turbo"), (3u32, "Balanced")] {
            let arch = out_dir.join(format!("storm_rar5_{lvl}.rar"));
            let ed = ext_dir.join(format!("storm_rar5_{lvl}"));
            let p_opts = PackOptions {
                sources: vec![corpus.to_string_lossy().to_string()],
                output_path: arch.to_string_lossy().to_string(),
                format: "rar".to_string(),
                level: lvl,
                method: String::new(),
                profile: ResourceProfile::Turbo,
                custom_threads: 0,
                ram_limit_mb: 512,
                smart_auto_store: true,
                password: String::new(),
                aes256: true,
                encrypt_headers: false,
                solid: false,
                split_mb: 0,
                comment: String::new(),
                excludes: Vec::new(),
                base_dir: corpus.to_string_lossy().to_string(),
                delete_sources_after: false,
                verify_after_pack: false,
                sfx: false,
                separate_archives: false,
            };
            let t0 = Instant::now();
            let pack_res = pack_archive(&p_opts, Arc::new(NoopProgress));
            let pack_ms = t0.elapsed().as_secs_f64() * 1000.0;
            if let Ok(out_sz) = pack_res {
                if arch.exists() {
                    let e_opts = ExtractOptions {
                        archive_path: arch.to_string_lossy().to_string(),
                        dest_dir: ed.to_string_lossy().to_string(),
                        smart_extract: false,
                        selected_entries: Vec::new(),
                        password: String::new(),
                        encoding: "auto".to_string(),
                        overwrite: true,
                        profile: ResourceProfile::Turbo,
                        custom_threads: 0,
                        ram_limit_mb: 512,
                        preserve_timestamps: false,
                        delete_archive_after: false,
                    };
                    let t1 = Instant::now();
                    let u_ok = extract_archive(&e_opts, Arc::new(NoopProgress)).is_ok();
                    let unpack_ms = t1.elapsed().as_secs_f64() * 1000.0;
                    rows.push(BenchmarkRow {
                        tool: "STORM ARCHIVATOR".to_string(),
                        format: "RAR5".to_string(),
                        profile: prof_label.to_string(),
                        corpus_mb,
                        output_mb: out_sz as f64 / (1024.0 * 1024.0),
                        ratio_pct: (out_sz as f64 / corpus_bytes as f64) * 100.0,
                        pack_ms,
                        pack_mb_s: corpus_mb / (pack_ms / 1000.0).max(0.001),
                        unpack_ms,
                        unpack_mb_s: corpus_mb / (unpack_ms / 1000.0).max(0.001),
                        peak_ram_mb: 0.0,
                        verified: u_ok,
                    });
                    let _ = fs::remove_dir_all(&ed);
                }
            }
        }
    }

    if include_external {
        if let Some(rar) = detect_external_winrar() {
            let rar_dir = PathBuf::from(&rar).parent().map(|p| p.to_path_buf()).unwrap_or_default();
            let arch = out_dir.join("winrar.rar");
            let ed = ext_dir.join("winrar_rar");
            let _ = fs::create_dir_all(&ed);
            let t0 = Instant::now();
            let mut c = Command::new(&rar);
            hide_win(&mut c);
            c.arg("a").arg("-r").arg("-m3").arg("-ep1").arg("-inul").arg(&arch).arg(format!("{}\\*", corpus.display()));
            let ok = c.status().map(|s| s.success()).unwrap_or(false);
            let pack_ms = t0.elapsed().as_secs_f64() * 1000.0;
            if ok && arch.exists() {
                let out_sz = fs::metadata(&arch)?.len();
                let unrar_exe = rar_dir.join("UnRAR.exe");
                let exe = if unrar_exe.exists() { unrar_exe } else { PathBuf::from(&rar) };
                let t1 = Instant::now();
                let mut e = Command::new(exe);
                hide_win(&mut e);
                e.arg("x").arg("-y").arg("-inul").arg(&arch).arg(format!("{}\\", ed.display()));
                let u_ok = e.status().map(|s| s.success()).unwrap_or(false);
                let unpack_ms = t1.elapsed().as_secs_f64() * 1000.0;
                rows.push(BenchmarkRow {
                    tool: "WinRAR".to_string(),
                    format: "RAR5".to_string(),
                    profile: "Default -m3".to_string(),
                    corpus_mb,
                    output_mb: out_sz as f64 / (1024.0 * 1024.0),
                    ratio_pct: (out_sz as f64 / corpus_bytes as f64) * 100.0,
                    pack_ms,
                    pack_mb_s: corpus_mb / (pack_ms / 1000.0).max(0.001),
                    unpack_ms,
                    unpack_mb_s: corpus_mb / (unpack_ms / 1000.0).max(0.001),
                    peak_ram_mb: 0.0,
                    verified: u_ok,
                });
            }
        }
        if let Some(z7) = detect_external_7zip() {
            for (fmt_lbl, tflag, ext, mx) in [("7Z", "-t7z", "7z", "-mx=5"), ("ZIP", "-tzip", "zip", "-mx=5")] {
                let arch = out_dir.join(format!("sevenzip.{ext}"));
                let ed = ext_dir.join(format!("sevenzip_{ext}"));
                let t0 = Instant::now();
                let mut c = Command::new(&z7);
                hide_win(&mut c);
                c.arg("a").arg(tflag).arg(mx).arg("-mmt=on").arg("-bd").arg("-bso0").arg(&arch).arg(format!("{}\\*", corpus.display()));
                let ok = c.status().map(|s| s.success()).unwrap_or(false);
                let pack_ms = t0.elapsed().as_secs_f64() * 1000.0;
                if ok && arch.exists() {
                    let out_sz = fs::metadata(&arch)?.len();
                    let t1 = Instant::now();
                    let mut e = Command::new(&z7);
                    hide_win(&mut e);
                    e.arg("x").arg("-y").arg("-bd").arg("-bso0").arg(format!("-o{}", ed.display())).arg(&arch);
                    let u_ok = e.status().map(|s| s.success()).unwrap_or(false);
                    let unpack_ms = t1.elapsed().as_secs_f64() * 1000.0;
                    rows.push(BenchmarkRow {
                        tool: "7-Zip".to_string(),
                        format: fmt_lbl.to_string(),
                        profile: format!("Default {mx}"),
                        corpus_mb,
                        output_mb: out_sz as f64 / (1024.0 * 1024.0),
                        ratio_pct: (out_sz as f64 / corpus_bytes as f64) * 100.0,
                        pack_ms,
                        pack_mb_s: corpus_mb / (pack_ms / 1000.0).max(0.001),
                        unpack_ms,
                        unpack_mb_s: corpus_mb / (unpack_ms / 1000.0).max(0.001),
                        peak_ram_mb: 0.0,
                        verified: u_ok,
                    });
                }
            }
        }
    }

    let _ = fs::remove_dir_all(&base);
    Ok(rows)
}

#[derive(serde::Serialize)]
pub struct DiffEntry {
    pub path: String,
    pub status: String, // "added" | "removed" | "modified"
    pub size_a: u64,
    pub size_b: u64,
    pub crc_a: u32,
    pub crc_b: u32,
}

#[derive(serde::Serialize)]
pub struct ArchiveDiffReport {
    pub path_a: String,
    pub path_b: String,
    pub total_a: usize,
    pub total_b: usize,
    pub identical_count: usize,
    pub added: Vec<DiffEntry>,
    pub removed: Vec<DiffEntry>,
    pub modified: Vec<DiffEntry>,
}

/// Compare two archives by normalized entry path, uncompressed size, and CRC32.
pub fn compare_archives(path_a: &Path, path_b: &Path, password_a: &str, password_b: &str) -> Result<ArchiveDiffReport> {
    let info_a = crate::engine::codecs::list_archive(path_a, None, password_a)?;
    let info_b = crate::engine::codecs::list_archive(path_b, None, password_b)?;

    let mut map_a = std::collections::BTreeMap::new();
    for e in info_a.entries.into_iter().filter(|x| !x.is_dir) {
        map_a.insert(e.path.clone(), (e.size, e.crc32));
    }
    let mut map_b = std::collections::BTreeMap::new();
    for e in info_b.entries.into_iter().filter(|x| !x.is_dir) {
        map_b.insert(e.path.clone(), (e.size, e.crc32));
    }

    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut modified = Vec::new();
    let mut identical_count = 0usize;

    for (k, &(sa, ca)) in &map_a {
        match map_b.get(k) {
            None => removed.push(DiffEntry { path: k.clone(), status: "removed".to_string(), size_a: sa, size_b: 0, crc_a: ca, crc_b: 0 }),
            Some(&(sb, cb)) => {
                if sa == sb && (ca == cb || ca == 0 || cb == 0) {
                    identical_count += 1;
                } else {
                    modified.push(DiffEntry { path: k.clone(), status: "modified".to_string(), size_a: sa, size_b: sb, crc_a: ca, crc_b: cb });
                }
            }
        }
    }
    for (k, &(sb, cb)) in &map_b {
        if !map_a.contains_key(k) {
            added.push(DiffEntry { path: k.clone(), status: "added".to_string(), size_a: 0, size_b: sb, crc_a: 0, crc_b: cb });
        }
    }

    Ok(ArchiveDiffReport {
        path_a: path_a.to_string_lossy().to_string(),
        path_b: path_b.to_string_lossy().to_string(),
        total_a: map_a.len(),
        total_b: map_b.len(),
        identical_count,
        added,
        removed,
        modified,
    })
}

#[derive(serde::Serialize)]
pub struct ExtStat {
    pub ext: String,
    pub count: usize,
    pub size: u64,
    pub packed: u64,
    pub ratio_pct: f64,
}

#[derive(serde::Serialize)]
pub struct DuplicateGroup {
    pub size: u64,
    pub crc32: String,
    pub paths: Vec<String>,
    pub wasted_bytes: u64,
}

#[derive(serde::Serialize)]
pub struct ArchiveAnalysis {
    pub file_name: String,
    pub total_files: usize,
    pub total_size: u64,
    pub total_packed: u64,
    pub saved_bytes: i64,
    pub top_files: Vec<(String, u64, u64)>,
    pub by_extension: Vec<ExtStat>,
    pub duplicates: Vec<DuplicateGroup>,
}

/// Space, extension breakdown, and duplicate (size + CRC32) analyzer for any open archive.
pub fn analyze_archive(path: &Path, password: &str) -> Result<ArchiveAnalysis> {
    let info = crate::engine::codecs::list_archive(path, None, password)?;
    let mut files: Vec<_> = info.entries.into_iter().filter(|e| !e.is_dir).collect();

    let mut ext_map: std::collections::HashMap<String, (usize, u64, u64)> = std::collections::HashMap::new();
    let mut dup_map: std::collections::HashMap<(u64, u32), Vec<String>> = std::collections::HashMap::new();
    for e in &files {
        let ext = Path::new(&e.name)
            .extension()
            .and_then(|x| x.to_str())
            .map(|s| format!(".{}", s.to_ascii_lowercase()))
            .unwrap_or_else(|| "(no ext)".to_string());
        let slot = ext_map.entry(ext).or_insert((0, 0, 0));
        slot.0 += 1;
        slot.1 += e.size;
        slot.2 += e.packed_size;
        if e.size > 0 && e.crc32 != 0 {
            dup_map.entry((e.size, e.crc32)).or_default().push(e.path.clone());
        }
    }

    let mut by_extension: Vec<ExtStat> = ext_map
        .into_iter()
        .map(|(ext, (count, size, packed))| ExtStat {
            ext,
            count,
            size,
            packed,
            ratio_pct: if size > 0 { packed as f64 / size as f64 * 100.0 } else { 0.0 },
        })
        .collect();
    by_extension.sort_by(|a, b| b.size.cmp(&a.size));
    by_extension.truncate(16);

    files.sort_by(|a, b| b.size.cmp(&a.size));
    let top_files: Vec<(String, u64, u64)> = files.iter().take(12).map(|e| (e.path.clone(), e.size, e.packed_size)).collect();

    let mut duplicates: Vec<DuplicateGroup> = dup_map
        .into_iter()
        .filter(|(_, paths)| paths.len() > 1)
        .map(|((size, crc), paths)| {
            let wasted = size * (paths.len() as u64 - 1);
            DuplicateGroup { size, crc32: format!("{crc:08X}"), paths, wasted_bytes: wasted }
        })
        .collect();
    duplicates.sort_by(|a, b| b.wasted_bytes.cmp(&a.wasted_bytes));
    duplicates.truncate(20);

    let saved_bytes = info.total_uncompressed as i64 - info.total_packed as i64;
    Ok(ArchiveAnalysis {
        file_name: info.file_name,
        total_files: info.file_count,
        total_size: info.total_uncompressed,
        total_packed: info.total_packed,
        saved_bytes,
        top_files,
        by_extension,
        duplicates,
    })
}

/// Silently scan a file or archive with Windows Defender (`MpCmdRun.exe -Scan -ScanType 3`).
pub fn scan_archive_defender(path: &Path) -> serde_json::Value {
    let mp_candidates = [
        r"C:\Program Files\Windows Defender\MpCmdRun.exe",
        r"C:\ProgramData\Microsoft\Windows Defender\Platform",
    ];
    let mut mp_exe: Option<PathBuf> = None;
    if Path::new(mp_candidates[0]).exists() {
        mp_exe = Some(PathBuf::from(mp_candidates[0]));
    } else if let Ok(rd) = fs::read_dir(mp_candidates[1]) {
        let mut dirs: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|x| x.path())).filter(|p| p.is_dir()).collect();
        dirs.sort();
        if let Some(latest) = dirs.pop() {
            let cand = latest.join("MpCmdRun.exe");
            if cand.exists() { mp_exe = Some(cand); }
        }
    }
    let Some(exe) = mp_exe else {
        return serde_json::json!({ "status": "unavailable", "details": "Windows Defender MpCmdRun.exe not found" });
    };
    let mut cmd = Command::new(exe);
    hide_win(&mut cmd);
    cmd.arg("-Scan").arg("-ScanType").arg("3").arg("-File").arg(path);
    match cmd.output() {
        Ok(out) => {
            let code = out.status.code().unwrap_or(-1);
            let txt = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let details = if !txt.is_empty() { txt } else { err };
            let status = match code {
                0 => "clean",
                2 => "threat",
                _ => "error",
            };
            serde_json::json!({ "status": status, "code": code, "details": details })
        }
        Err(e) => serde_json::json!({ "status": "unavailable", "details": e.to_string() }),
    }
}

/// Search filenames and optionally full text content inside any supported archive.
#[allow(clippy::too_many_arguments)]
pub fn search_archive_content(
    path: &Path,
    query: &str,
    case_sensitive: bool,
    search_content: bool,
    ext_filter: &str,
    min_size: u64,
    max_size: u64,
    password: &str,
    max_hits: usize,
) -> Result<crate::models::ArchiveSearchReport> {
    use crate::engine::codecs::{list_archive, preview_entry};
    use crate::engine::entropy::{detect_format, ArchiveFormat};
    use crate::engine::zip_fast::search_zip_content;

    if password.is_empty() && detect_format(path) == ArchiveFormat::Zip {
        if let Ok(rep) = search_zip_content(path, query, case_sensitive, search_content, ext_filter, min_size, max_size, max_hits) {
            return Ok(rep);
        }
    }

    let t0 = Instant::now();
    let info = list_archive(path, None, password)?;
    let needle = if case_sensitive { query.to_string() } else { query.to_lowercase() };
    let ext_want = ext_filter.trim().trim_start_matches('.').to_ascii_lowercase();
    let limit = max_hits.clamp(1, 500);
    let mut hits = Vec::new();
    let mut scanned = 0usize;
    let mut truncated = false;

    for e in info.entries {
        if e.is_dir { continue; }
        if e.size < min_size || (max_size > 0 && e.size > max_size) { continue; }
        if !ext_want.is_empty() {
            let fe = Path::new(&e.path).extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
            if fe != ext_want { continue; }
        }
        scanned += 1;
        let cmp = if case_sensitive { e.path.clone() } else { e.path.to_lowercase() };
        let mut hit_name = false;
        if !needle.is_empty() && cmp.contains(&needle) {
            hit_name = true;
            hits.push(crate::models::ArchiveSearchHit {
                path: e.path.clone(),
                match_kind: "name".to_string(),
                size: e.size,
                line: 0,
                snippet: String::new(),
            });
            if hits.len() >= limit { truncated = true; break; }
        }
        if search_content && !needle.is_empty() && !hit_name && e.size > 0 && e.size <= 2 * 1024 * 1024 {
            if let Ok(prev) = preview_entry(path, &e.path, password, None) {
                if prev.kind == "text" {
                    for (li, line) in prev.content.lines().enumerate() {
                        let hay = if case_sensitive { std::borrow::Cow::Borrowed(line) } else { std::borrow::Cow::Owned(line.to_lowercase()) };
                        if hay.contains(&needle) {
                            let snippet: String = line.trim().chars().take(160).collect();
                            hits.push(crate::models::ArchiveSearchHit {
                                path: e.path.clone(),
                                match_kind: "content".to_string(),
                                size: e.size,
                                line: li + 1,
                                snippet,
                            });
                            if hits.len() >= limit { truncated = true; }
                            break;
                        }
                    }
                    if truncated { break; }
                }
            }
        }
    }

    Ok(crate::models::ArchiveSearchReport {
        query: query.to_string(),
        scanned_files: scanned,
        hits,
        truncated,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
    })
}
