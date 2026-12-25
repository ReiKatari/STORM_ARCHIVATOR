use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use sha2::{Digest, Sha256};
use storm_archivator_core::engine::codecs::{extract_archive, list_archive, pack_archive, test_archive};
use storm_archivator_core::engine::crc_combine::{crc32_combine, crc32_fast};
use storm_archivator_core::engine::scheduler::ResourceProfile;
use storm_archivator_core::engine::security::{decode_filename_bytes, sanitize_entry_path, smart_extract_target};
use storm_archivator_core::engine::zip_fast::{join_split_volumes, repair_zip, split_file_into_volumes, NoopProgress};
use storm_archivator_core::models::{ExtractOptions, PackOptions};

fn sha256_file(p: &Path) -> String {
    let data = fs::read(p).unwrap();
    Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect()
}

fn make_temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("storm_arc_test_{tag}_{}", rand::random::<u32>()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn create_sample_tree(dir: &Path) -> Vec<(String, String)> {
    fs::create_dir_all(dir.join("docs/sub")).unwrap();
    fs::create_dir_all(dir.join("media")).unwrap();

    let f1 = dir.join("hello.txt");
    fs::write(&f1, "STORM ARCHIVATOR hello world! ".repeat(200)).unwrap();

    let f2 = dir.join("docs/sub/data.json");
    fs::write(&f2, r#"{"engine":"HyperZIP","simd":true,"formats":60}"#.repeat(120)).unwrap();

    // Large 10 MB file to exercise Parallel Striped RFC-1951 Deflate + crc32_combine
    let f3 = dir.join("big_trace.log");
    {
        let mut out = File::create(&f3).unwrap();
        let line = b"2026-12-25 INFO storm_archivator striped deflate chunk checksum=ABCDEF01 speed=MAX\n";
        let mut w = 0usize;
        while w < 10 * 1024 * 1024 {
            out.write_all(line).unwrap();
            w += line.len();
        }
    }

    // Incompressible media file (2 MB pseudo-random) to exercise Smart Auto-Store
    let f4 = dir.join("media/clip.mp4");
    let mut state: u64 = 0x1234_5678_9ABC_DEF0;
    let mut rand_buf = vec![0u8; 2 * 1024 * 1024];
    for b in &mut rand_buf {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        *b = (state >> 32) as u8;
    }
    fs::write(&f4, &rand_buf).unwrap();

    vec![
        ("hello.txt".into(), sha256_file(&f1)),
        ("docs/sub/data.json".into(), sha256_file(&f2)),
        ("big_trace.log".into(), sha256_file(&f3)),
        ("media/clip.mp4".into(), sha256_file(&f4)),
    ]
}

fn default_pack(src: &Path, out: &Path, fmt: &str) -> PackOptions {
    PackOptions {
        sources: vec![src.to_string_lossy().to_string()],
        output_path: out.to_string_lossy().to_string(),
        format: fmt.to_string(),
        level: 3,
        method: String::new(),
        profile: ResourceProfile::Turbo,
        custom_threads: 0,
        ram_limit_mb: 256,
        smart_auto_store: true,
        password: String::new(),
        aes256: true,
        encrypt_headers: false,
        solid: false,
        split_mb: 0,
        comment: "STORM TEST".to_string(),
        excludes: Vec::new(),
        base_dir: src.to_string_lossy().to_string(),
        delete_sources_after: false,
        verify_after_pack: false,
        sfx: false,
        separate_archives: false,
    }
}

fn default_extract(arch: &Path, dest: &Path) -> ExtractOptions {
    ExtractOptions {
        archive_path: arch.to_string_lossy().to_string(),
        dest_dir: dest.to_string_lossy().to_string(),
        smart_extract: false,
        selected_entries: Vec::new(),
        password: String::new(),
        encoding: "auto".to_string(),
        overwrite: true,
        profile: ResourceProfile::Turbo,
        custom_threads: 0,
        ram_limit_mb: 256,
        preserve_timestamps: false,
        delete_archive_after: false,
    }
}

fn verify_tree(ext_dir: &Path, expected: &[(String, String)]) {
    for (rel, hash) in expected {
        let p = ext_dir.join(rel);
        assert!(p.exists(), "Missing extracted file: {}", p.display());
        assert_eq!(sha256_file(&p), *hash, "SHA-256 mismatch for {rel}");
    }
}

#[test]
fn hyperzip_striped_and_interop() {
    let base = make_temp_dir("zip");
    let src = base.join("src");
    let arch = base.join("out.zip");
    let ext = base.join("ext");
    let expected = create_sample_tree(&src);

    let sz = pack_archive(&default_pack(&src, &arch, "zip"), Arc::new(NoopProgress)).unwrap();
    assert!(sz > 0);

    let info = list_archive(&arch, None, "").unwrap();
    assert_eq!(info.format, "zip");
    assert!(info.file_count >= 4);

    let (checked, errs) = test_archive(&arch, "", ResourceProfile::Turbo, Arc::new(NoopProgress)).unwrap();
    assert!(errs.is_empty(), "ZIP CRC errors: {errs:?}");
    assert_eq!(checked, 4);

    extract_archive(&default_extract(&arch, &ext), Arc::new(NoopProgress)).unwrap();
    verify_tree(&ext, &expected);

    // Interop check with 7z.exe if present
    let z7 = Path::new(r"F:\STORM ALL PROJECTS\tools\7z.exe");
    if z7.exists() {
        let status = Command::new(z7).args(["t", arch.to_str().unwrap()]).status().unwrap();
        assert!(status.success(), "7z.exe rejected STORM HyperZIP archive!");
    }

    // Interop check with WinRAR (WinRAR.exe handles .zip; Rar.exe is RAR-only)
    let winrar = Path::new(r"C:\Program Files\WinRAR\WinRAR.exe");
    if winrar.exists() {
        let status = Command::new(winrar).args(["t", "-ibck", "-y", arch.to_str().unwrap()]).status().unwrap();
        assert!(status.success(), "WinRAR.exe rejected STORM HyperZIP archive!");
    }

    // Interop check with Python zipfile (validates PKWARE APPNOTE LFH + CD parity)
    let py_status = Command::new("python")
        .args(["-m", "zipfile", "-t", arch.to_str().unwrap()])
        .status();
    if let Ok(st) = py_status {
        assert!(st.success(), "Python zipfile rejected STORM HyperZIP archive!");
    }
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn zip_aes256_and_zstd() {
    let base = make_temp_dir("zip_enc");
    let src = base.join("src");
    fs::create_dir_all(&src).unwrap();
    let f = src.join("secret.txt");
    fs::write(&f, "TOP SECRET STORM PAYLOAD 2026! ".repeat(50)).unwrap();
    let exp = sha256_file(&f);

    // AES-256 ZIP
    let arch_aes = base.join("aes.zip");
    let mut p = default_pack(&src, &arch_aes, "zip");
    p.password = "StormPass!99".to_string();
    pack_archive(&p, Arc::new(NoopProgress)).unwrap();
    let mut e = default_extract(&arch_aes, &base.join("ext_aes"));
    e.password = "StormPass!99".to_string();
    extract_archive(&e, Arc::new(NoopProgress)).unwrap();
    assert_eq!(sha256_file(&base.join("ext_aes/secret.txt")), exp);

    // Zstd-in-ZIP
    let arch_z = base.join("zstd.zip");
    let mut pz = default_pack(&src, &arch_z, "zip");
    pz.method = "zstd".to_string();
    pack_archive(&pz, Arc::new(NoopProgress)).unwrap();
    extract_archive(&default_extract(&arch_z, &base.join("ext_z")), Arc::new(NoopProgress)).unwrap();
    assert_eq!(sha256_file(&base.join("ext_z/secret.txt")), exp);

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn multi_format_roundtrips() {
    let base = make_temp_dir("formats");
    let src = base.join("src");
    fs::create_dir_all(src.join("sub")).unwrap();
    let f1 = src.join("alpha.txt");
    let f2 = src.join("sub/beta.json");
    fs::write(&f1, "STORM MULTI FORMAT ALPHA ".repeat(100)).unwrap();
    fs::write(&f2, r#"{"k":"STORM"}"#.repeat(100)).unwrap();
    let expected = vec![("alpha.txt".into(), sha256_file(&f1)), ("sub/beta.json".into(), sha256_file(&f2))];

    for fmt in ["7z", "tar", "tar.zst", "tar.gz", "tar.xz", "tar.bz2", "tar.lz4", "tar.br", "cpio", "cab", "ar"] {
        let arch = base.join(format!("test.{fmt}"));
        let ext = base.join(format!("ext_{}", fmt.replace('.', "_")));
        pack_archive(&default_pack(&src, &arch, fmt), Arc::new(NoopProgress)).unwrap();
        let info = list_archive(&arch, None, "").unwrap();
        assert!(info.file_count >= 1, "Listing failed for {fmt}");
        extract_archive(&default_extract(&arch, &ext), Arc::new(NoopProgress)).unwrap();
        if fmt == "cab" || fmt == "ar" {
            // Flat container check
            assert!(ext.join("alpha.txt").exists() || ext.join("sub/beta.json").exists(), "Extract missing for {fmt}");
        } else {
            verify_tree(&ext, &expected);
        }
    }
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn real_winrar_rar5_extract() {
    let rar_exe = Path::new(r"C:\Program Files\WinRAR\Rar.exe");
    if !rar_exe.exists() {
        return;
    }
    let base = make_temp_dir("rar5");
    let src = base.join("src");
    fs::create_dir_all(&src).unwrap();
    let f = src.join("rar_payload.txt");
    fs::write(&f, "WinRAR 7.30 RAR5 interoperability test! ".repeat(120)).unwrap();
    let exp = sha256_file(&f);
    let arch = base.join("sample.rar");

    let st = Command::new(rar_exe)
        .args(["a", "-r", "-ep1", "-inul", arch.to_str().unwrap(), &format!("{}\\*", src.display())])
        .status()
        .unwrap();
    assert!(st.success());

    let info = list_archive(&arch, None, "").unwrap();
    assert_eq!(info.format, "rar");
    assert_eq!(info.file_count, 1);

    let ext = base.join("ext");
    extract_archive(&default_extract(&arch, &ext), Arc::new(NoopProgress)).unwrap();
    assert_eq!(sha256_file(&ext.join("rar_payload.txt")), exp);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn security_cp866_repair_and_split() {
    // 1. Zip-Slip guard
    assert_eq!(sanitize_entry_path("../../etc/passwd").unwrap(), PathBuf::from("etc/passwd"));
    assert_eq!(sanitize_entry_path("C:\\Windows\\System32\\evil.dll").unwrap(), PathBuf::from("Windows/System32/evil.dll"));
    assert_eq!(sanitize_entry_path("../CON.txt").unwrap(), PathBuf::from("_CON.txt"));

    // 2. Smart extract decision
    let multi = smart_extract_target(Path::new("game.zip"), Path::new("out"), &["a.txt".into(), "b.txt".into()]);
    assert_eq!(multi, PathBuf::from("out/game"));
    let single = smart_extract_target(Path::new("game.zip"), Path::new("out"), &["root/a.txt".into(), "root/b.txt".into()]);
    assert_eq!(single, PathBuf::from("out"));

    // 3. CP866 Russian mojibake decoding
    let (cp866_bytes, _, _) = encoding_rs::IBM866.encode("Привет_мир.txt");
    let decoded = decode_filename_bytes(&cp866_bytes, false, None);
    assert_eq!(decoded, "Привет_мир.txt");

    // 4. CRC32 combine consistency
    let a = b"first chunk data 123456";
    let b = b"second chunk data abcdef";
    let mut both = Vec::from(&a[..]);
    both.extend_from_slice(b);
    assert_eq!(crc32_combine(crc32_fast(a), crc32_fast(b), b.len() as u64), crc32_fast(&both));

    // 5. ZIP Repair & Split/Join
    let base = make_temp_dir("repair_split");
    let src = base.join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("keep.txt"), "RECOVER ME ".repeat(200)).unwrap();
    let good = base.join("good.zip");
    pack_archive(&default_pack(&src, &good, "zip"), Arc::new(NoopProgress)).unwrap();

    // Truncate EOCD to simulate damaged ZIP
    let mut raw = fs::read(&good).unwrap();
    raw.truncate(raw.len().saturating_sub(28));
    let damaged = base.join("damaged.zip");
    fs::write(&damaged, &raw).unwrap();
    let repaired = base.join("repaired.zip");
    let (rec, _) = repair_zip(&damaged, &repaired).unwrap();
    assert_eq!(rec, 1);

    // Split & join
    let big = base.join("blob.bin");
    fs::write(&big, vec![0x5Au8; 1500]).unwrap();
    let parts = split_file_into_volumes(&big, 600).unwrap();
    assert_eq!(parts, 3);
    let joined = base.join("joined.bin");
    join_split_volumes(&base.join("blob.bin.001"), &joined).unwrap();
    assert_eq!(sha256_file(&big), sha256_file(&joined));
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn hyperzip_adaptive_stored_stripes_interop() {
    let base = make_temp_dir("adaptive_zip");
    let src = base.join("src");
    fs::create_dir_all(&src).unwrap();

    // Build a 10 MB mixed file: 2 MB compressible text, 6 MB pseudo-random incompressible, 2 MB text!
    // Exercises mixed RFC-1951 deflate + stored BTYPE=00 stripes + BFINAL=1 in the SAME entry!
    let mixed = src.join("mixed_game_asset.dat");
    let mut data = Vec::with_capacity(10 * 1024 * 1024);
    for _ in 0..(2 * 1024 * 1024 / 64) {
        data.extend_from_slice(b"STORM_COMPRESSIBLE_HEADER_BLOCK_0123456789ABCDEF_REPEAT_PATTERN\n");
    }
    let mut st: u64 = 0xCAFE_BABE_DEAD_BEEF;
    for _ in 0..(6 * 1024 * 1024) {
        st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        data.push((st >> 32) as u8);
    }
    for _ in 0..(2 * 1024 * 1024 / 64) {
        data.extend_from_slice(b"STORM_COMPRESSIBLE_FOOTER_BLOCK_FEDCBA9876543210_END_OF_STREAM!\n");
    }
    fs::write(&mixed, &data).unwrap();
    let exp_hash = sha256_file(&mixed);

    let arch = base.join("adaptive.zip");
    let mut p = default_pack(&src, &arch, "zip");
    p.level = 2;
    pack_archive(&p, Arc::new(NoopProgress)).unwrap();

    let (_, errs) = test_archive(&arch, "", ResourceProfile::Turbo, Arc::new(NoopProgress)).unwrap();
    assert!(errs.is_empty(), "Adaptive ZIP CRC errors: {errs:?}");

    let ext = base.join("ext");
    extract_archive(&default_extract(&arch, &ext), Arc::new(NoopProgress)).unwrap();
    assert_eq!(sha256_file(&ext.join("mixed_game_asset.dat")), exp_hash);

    let z7 = Path::new(r"F:\STORM ALL PROJECTS\tools\7z.exe");
    if z7.exists() {
        let s = Command::new(z7).args(["t", arch.to_str().unwrap()]).status().unwrap();
        assert!(s.success(), "7z.exe rejected adaptive stored-stripe ZIP!");
    }
    let py = Command::new("python").args(["-m", "zipfile", "-t", arch.to_str().unwrap()]).status();
    if let Ok(s) = py {
        assert!(s.success(), "Python zipfile rejected adaptive stored-stripe ZIP!");
    }
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn hyperzip_zstd_parallel_roundtrip() {
    let base = make_temp_dir("zip_zstd_par");
    let src = base.join("src");
    let expected = create_sample_tree(&src);
    let arch = base.join("par_zstd.zip");
    let mut p = default_pack(&src, &arch, "zip");
    p.method = "zstd".to_string();
    p.level = 2;
    pack_archive(&p, Arc::new(NoopProgress)).unwrap();

    let (_, errs) = test_archive(&arch, "", ResourceProfile::Turbo, Arc::new(NoopProgress)).unwrap();
    assert!(errs.is_empty(), "Parallel Zstd-in-ZIP errors: {errs:?}");

    let ext = base.join("ext");
    extract_archive(&default_extract(&arch, &ext), Arc::new(NoopProgress)).unwrap();
    verify_tree(&ext, &expected);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn formats_asar_pak_iso_compare_analyze() {
    let base = make_temp_dir("new_fmts");
    let src = base.join("src");
    fs::create_dir_all(src.join("assets/ui")).unwrap();
    let f1 = src.join("readme.txt");
    let f2 = src.join("assets/ui/panel.json");
    let f3 = src.join("dup.txt");
    fs::write(&f1, "DUPLICATE CONTENT 1234567890 ".repeat(40)).unwrap();
    fs::write(&f2, r#"{"ui":"STORM AURORA FLUID"}"#.repeat(20)).unwrap();
    fs::write(&f3, "DUPLICATE CONTENT 1234567890 ".repeat(40)).unwrap();
    let expected = vec![
        ("readme.txt".into(), sha256_file(&f1)),
        ("assets/ui/panel.json".into(), sha256_file(&f2)),
        ("dup.txt".into(), sha256_file(&f3)),
    ];

    for fmt in ["asar", "pak", "iso"] {
        let arch = base.join(format!("pkg.{fmt}"));
        let ext = base.join(format!("ext_{fmt}"));
        pack_archive(&default_pack(&src, &arch, fmt), Arc::new(NoopProgress)).unwrap();
        let info = list_archive(&arch, None, "").unwrap();
        assert_eq!(info.file_count, 3, "Expected 3 files in {fmt}");
        extract_archive(&default_extract(&arch, &ext), Arc::new(NoopProgress)).unwrap();
        verify_tree(&ext, &expected);
    }

    // Compare & Analyze on ZIP
    let zip_a = base.join("a.zip");
    pack_archive(&default_pack(&src, &zip_a, "zip"), Arc::new(NoopProgress)).unwrap();
    let analysis = storm_archivator_core::engine::tools::analyze_archive(&zip_a, "").unwrap();
    assert_eq!(analysis.total_files, 3);
    assert!(!analysis.duplicates.is_empty(), "Expected duplicate group for readme.txt == dup.txt");

    fs::write(src.join("extra.log"), "NEW FILE").unwrap();
    let zip_b = base.join("b.zip");
    pack_archive(&default_pack(&src, &zip_b, "zip"), Arc::new(NoopProgress)).unwrap();
    let diff = storm_archivator_core::engine::tools::compare_archives(&zip_a, &zip_b, "", "").unwrap();
    assert_eq!(diff.added.len(), 1);
    assert_eq!(diff.identical_count, 3);

    // Format catalog should advertise 160+ extensions including .arch
    let exts = storm_archivator_core::engine::entropy::ALL_ASSOCIATED_EXTENSIONS;
    assert!(exts.len() >= 160, "Expected 160+ extensions, got {}", exts.len());
    assert!(exts.contains(&"arch"), "Missing .arch extension");
    assert!(exts.contains(&"asar"), "Missing .asar extension");
    assert!(exts.contains(&"vpk"), "Missing .vpk extension");

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn parallel_gzip_tar_gz_and_7z_interop() {
    use storm_archivator_core::engine::gzip_fast::compress_file_gzip_parallel;
    use storm_archivator_core::engine::scheduler::{ResourceProfile, SchedulerConfig};
    use std::io::Read;

    let base = make_temp_dir("pgzip");
    let src = base.join("src");
    fs::create_dir_all(&src).unwrap();
    let big = src.join("stream_6mb.log");
    let line = b"[2026-12-25] STORM ARCHIVATOR parallel RFC-1952 GZIP verification line 0123456789ABCDEF\n";
    let mut payload = Vec::with_capacity(6 * 1024 * 1024 + 256);
    while payload.len() < 6 * 1024 * 1024 {
        payload.extend_from_slice(line);
    }
    fs::write(&big, &payload).unwrap();
    let exp_sha = sha256_file(&big);

    // 1. Standalone .gz parallel compression -> flate2 GzDecoder + 7z t
    let gz_out = base.join("stream.gz");
    let sched = SchedulerConfig::from_profile(ResourceProfile::Turbo, 0, 256);
    compress_file_gzip_parallel(&big, &gz_out, 2, sched, true, Arc::new(NoopProgress)).unwrap();
    let mut dec = flate2::read::GzDecoder::new(fs::File::open(&gz_out).unwrap());
    let mut restored = Vec::new();
    dec.read_to_end(&mut restored).unwrap();
    assert_eq!(restored, payload);
    let sevenz = Path::new(r"F:\STORM ALL PROJECTS\tools\7z.exe");
    if sevenz.exists() {
        let st = Command::new(sevenz).args(["t", gz_out.to_str().unwrap()]).status().unwrap();
        assert!(st.success(), "7z t failed on parallel .gz");
    }

    // 2. Parallel .tar.gz pack + optimized TAR extract roundtrip
    let tgz = base.join("bundle.tar.gz");
    pack_archive(&default_pack(&src, &tgz, "tar.gz"), Arc::new(NoopProgress)).unwrap();
    if sevenz.exists() {
        let st = Command::new(sevenz).args(["t", tgz.to_str().unwrap()]).status().unwrap();
        assert!(st.success(), "7z t failed on parallel .tar.gz");
    }
    let ext = base.join("ext");
    extract_archive(&default_extract(&tgz, &ext), Arc::new(NoopProgress)).unwrap();
    assert_eq!(sha256_file(&ext.join("stream_6mb.log")), exp_sha);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn archive_content_search_and_tar_extract() {
    use storm_archivator_core::engine::tools::search_archive_content;

    let base = make_temp_dir("search_zip");
    let src = base.join("src");
    fs::create_dir_all(src.join("nested")).unwrap();
    fs::write(src.join("nested/alpha.txt"), "hello world\nUNIQUE_STORM_TOKEN_987\nbye").unwrap();
    fs::write(src.join("nested/beta.bin"), vec![0u8, 1, 2, 0, 3, 4]).unwrap();

    let z = base.join("docs.zip");
    pack_archive(&default_pack(&src, &z, "zip"), Arc::new(NoopProgress)).unwrap();

    let rep = search_archive_content(&z, "unique_storm_token_987", false, true, "", 0, 0, "", 50).unwrap();
    assert_eq!(rep.hits.len(), 1);
    assert_eq!(rep.hits[0].match_kind, "content");
    assert_eq!(rep.hits[0].line, 2);
    assert!(rep.hits[0].path.ends_with("alpha.txt"));

    let name_rep = search_archive_content(&z, "beta", false, false, "bin", 0, 0, "", 50).unwrap();
    assert_eq!(name_rep.hits.len(), 1);
    assert_eq!(name_rep.hits[0].match_kind, "name");

    let _ = fs::remove_dir_all(&base);
}
