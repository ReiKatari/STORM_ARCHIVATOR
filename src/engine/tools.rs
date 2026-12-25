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
        ("STORM ARCHIVATOR", "tar.zst", ResourceProfile::Turbo, "Turbo", 2u32),
        ("STORM ARCHIVATOR", "tar.lz4", ResourceProfile::Turbo, "Turbo", 1u32),
        ("STORM ARCHIVATOR", "7z", ResourceProfile::Balanced, "Balanced", 3u32),
    ];

    for (tool, fmt, profile, prof_label, lvl) in storm_cases {
        let arch = out_dir.join(format!("storm_{prof_label}.{fmt}"));
        let ed = ext_dir.join(format!("storm_{prof_label}_{fmt}"));
        let p_opts = PackOptions {
            sources: vec![corpus.to_string_lossy().to_string()],
            output_path: arch.to_string_lossy().to_string(),
            format: fmt.to_string(),
            level: lvl,
            method: String::new(),
            profile,
            custom_threads: 0,
            ram_limit_mb: 256,
            smart_auto_store: true,
            password: String::new(),
            aes256: true,
            encrypt_headers: false,
            solid: false,
            split_mb: 0,
            comment: String::new(),
            excludes: Vec::new(),
            base_dir: corpus.to_string_lossy().to_string(),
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
            ram_limit_mb: 256,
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
            let arch = out_dir.join("sevenzip.zip");
            let ed = ext_dir.join("sevenzip_zip");
            let t0 = Instant::now();
            let mut c = Command::new(&z7);
            hide_win(&mut c);
            c.arg("a").arg("-tzip").arg("-mx=5").arg("-mmt=on").arg("-bd").arg("-bso0").arg(&arch).arg(format!("{}\\*", corpus.display()));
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
                    format: "ZIP".to_string(),
                    profile: "Default -mx=5".to_string(),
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

    let _ = fs::remove_dir_all(&base);
    Ok(rows)
}
