use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use sha2::{Digest, Sha256};
use storm_archivator_core::engine::codecs::{extract_archive, list_archive, pack_archive, test_archive};
use storm_archivator_core::engine::crc_combine::{crc32_combine, crc32_fast};
use storm_archivator_core::engine::scheduler::ResourceProfile;
use storm_archivator_core::engine::security::{
    decode_filename_bytes, detect_redundant_root_prefix, ensure_safe_extract_path,
    filter_primary_split_volumes, is_os_junk_entry, plan_smart_extract, sanitize_entry_path,
    smart_extract_target, strip_archive_extensions, strip_entry_root_prefix,
    unique_collision_safe_path,
};
use storm_archivator_core::engine::vrun::RamStreamCache;
use storm_archivator_core::engine::zip_fast::{join_split_volumes, repair_zip, split_file_into_volumes, NoopProgress};
use storm_archivator_core::formats::split::{count_volumes, SplitReader};
use storm_archivator_core::models::{
    clamp_rect_to_work_area, should_persist_normal_bounds, theme_bg_rgba, ExtractOptions,
    PackOptions,
};

fn silent_command<S: AsRef<std::ffi::OsStr>>(program: S) -> Command {
    let mut cmd = std::process::Command::new(program);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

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
        let status = silent_command(z7).args(["t", arch.to_str().unwrap()]).status().unwrap();
        assert!(status.success(), "7z.exe rejected STORM HyperZIP archive!");
    }

    // Interop check with WinRAR (WinRAR.exe handles .zip; Rar.exe is RAR-only)
    let winrar = Path::new(r"C:\Program Files\WinRAR\WinRAR.exe");
    if winrar.exists() {
        let status = silent_command(winrar).args(["t", "-ibck", "-y", arch.to_str().unwrap()]).status().unwrap();
        assert!(status.success(), "WinRAR.exe rejected STORM HyperZIP archive!");
    }

    // Interop check with Python zipfile (validates PKWARE APPNOTE LFH + CD parity)
    let py_status = silent_command("python")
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

    let st = silent_command(rar_exe)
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
    // 1. Zip-Slip guard (reject traversal, drive prefixes, and root paths; guard reserved DOS names)
    assert!(sanitize_entry_path("../../etc/passwd").is_none());
    assert!(sanitize_entry_path("C:\\Windows\\System32\\evil.dll").is_none());
    assert!(sanitize_entry_path("../CON.txt").is_none());
    assert!(sanitize_entry_path("/etc/passwd").is_none());
    assert_eq!(sanitize_entry_path("CON.txt").unwrap(), PathBuf::from("_CON.txt"));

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
        let s = silent_command(z7).args(["t", arch.to_str().unwrap()]).status().unwrap();
        assert!(s.success(), "7z.exe rejected adaptive stored-stripe ZIP!");
    }
    let py = silent_command("python").args(["-m", "zipfile", "-t", arch.to_str().unwrap()]).status();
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
        let st = silent_command(sevenz).args(["t", gz_out.to_str().unwrap()]).status().unwrap();
        assert!(st.success(), "7z t failed on parallel .gz");
    }

    // 2. Parallel .tar.gz pack + optimized TAR extract roundtrip
    let tgz = base.join("bundle.tar.gz");
    pack_archive(&default_pack(&src, &tgz, "tar.gz"), Arc::new(NoopProgress)).unwrap();
    if sevenz.exists() {
        let st = silent_command(sevenz).args(["t", tgz.to_str().unwrap()]).status().unwrap();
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

#[test]
fn sevenz_multi_block_parallel_and_7z_interop() {
    let base = make_temp_dir("7z_par");
    let src = base.join("src");
    fs::create_dir_all(src.join("text")).unwrap();
    fs::create_dir_all(src.join("media")).unwrap();
    let mut expected = Vec::new();

    for i in 0..8 {
        let p = src.join(format!("text/doc_{i}.log"));
        let line = format!("[{i}] STORM 7Z multi-block parallel LZMA2 verification line 0123456789ABCDEF\n");
        let data = line.repeat(20_000); // ~1.4 MB each (~11.2 MB total compressible)
        fs::write(&p, &data).unwrap();
        expected.push((format!("text/doc_{i}.log"), sha256_file(&p)));
    }
    let bin_p = src.join("media/random.mp4");
    let mut st: u64 = 0x51A7_C0DE_1234_5678;
    let mut rnd = vec![0u8; 2 * 1024 * 1024];
    for b in &mut rnd {
        st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        *b = (st >> 32) as u8;
    }
    fs::write(&bin_p, &rnd).unwrap();
    expected.push(("media/random.mp4".into(), sha256_file(&bin_p)));

    let sevenz = Path::new(r"F:\STORM ALL PROJECTS\tools\7z.exe");
    for lvl in [1u32, 3u32] {
        let arch = base.join(format!("par_lvl{lvl}.7z"));
        let ext = base.join(format!("ext_lvl{lvl}"));
        let mut p = default_pack(&src, &arch, "7z");
        p.level = lvl;
        p.solid = true;
        pack_archive(&p, Arc::new(NoopProgress)).unwrap();

        let info = list_archive(&arch, None, "").unwrap();
        assert_eq!(info.format, "7z");
        assert!(!info.is_encrypted, "Unencrypted 7Z should report is_encrypted=false");
        assert!(info.file_count >= 9, "Expected 9 files in 7Z, got {}", info.file_count);
        let non_dir = info.entries.iter().find(|e| !e.is_dir && e.size > 0).unwrap();
        assert!(!non_dir.method.is_empty(), "7Z entry method should be populated");
        assert!(!non_dir.modified.is_empty(), "7Z entry modified timestamp should be populated");

        let (checked, errs) = test_archive(&arch, "", ResourceProfile::Turbo, Arc::new(NoopProgress)).unwrap();
        assert!(errs.is_empty(), "7Z test errors (lvl {lvl}): {errs:?}");
        assert_eq!(checked, 9);

        extract_archive(&default_extract(&arch, &ext), Arc::new(NoopProgress)).unwrap();
        verify_tree(&ext, &expected);

        if sevenz.exists() {
            let status = silent_command(sevenz).args(["t", arch.to_str().unwrap()]).status().unwrap();
            assert!(status.success(), "7z.exe rejected STORM multi-block 7Z (lvl {lvl})!");
        }
        let winrar = Path::new(r"C:\Program Files\WinRAR\WinRAR.exe");
        if winrar.exists() {
            let status = silent_command(winrar).args(["t", "-ibck", "-y", arch.to_str().unwrap()]).status().unwrap();
            assert!(status.success(), "WinRAR.exe rejected STORM multi-block 7Z (lvl {lvl})!");
        }
    }
    // Empty directory + Cyrillic filename check in native 7Z
    let uni_src = base.join("uni_src");
    fs::create_dir_all(uni_src.join("пустая_папка")).unwrap();
    let uni_f = uni_src.join("привет_мир.txt");
    fs::write(&uni_f, "Кириллица в 7Z ".repeat(50)).unwrap();
    let uni_arch = base.join("uni.7z");
    pack_archive(&default_pack(&uni_src, &uni_arch, "7z"), Arc::new(NoopProgress)).unwrap();
    if sevenz.exists() {
        let status = silent_command(sevenz).args(["t", uni_arch.to_str().unwrap()]).status().unwrap();
        assert!(status.success(), "7z.exe rejected Unicode 7Z!");
    }
    let uni_ext = base.join("uni_ext");
    extract_archive(&default_extract(&uni_arch, &uni_ext), Arc::new(NoopProgress)).unwrap();
    assert_eq!(sha256_file(&uni_ext.join("привет_мир.txt")), sha256_file(&uni_f));
    assert!(uni_ext.join("пустая_папка").is_dir());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn rar5_parallel_extract_and_speed_verify() {
    let base = make_temp_dir("rar5_par");
    let src = base.join("src");
    fs::create_dir_all(src.join("data")).unwrap();
    fs::create_dir_all(src.join("media")).unwrap();
    fs::create_dir_all(src.join("пустая_папка")).unwrap();
    let mut expected = Vec::new();
    let mut raw_total = 0u64;
    for i in 0..12 {
        let p = src.join(format!("data/part_{i:02}.txt"));
        let line = format!("WinRAR RAR5 parallel multi-handle extraction payload #{i} 0123456789\n");
        let data = line.repeat(6000); // ~420 KB each (~5 MB total)
        raw_total += data.len() as u64;
        fs::write(&p, &data).unwrap();
        expected.push((format!("data/part_{i:02}.txt"), sha256_file(&p)));
    }
    // Large >= 5 MB file (exercises dedicated shard worker)
    let big_p = src.join("data/large_trace.log");
    {
        let mut f = File::create(&big_p).unwrap();
        let line = b"[2026] STORM RAR5 dedicated shard large file test line 0123456789ABCDEF\n";
        let mut w = 0usize;
        while w < 5 * 1024 * 1024 {
            f.write_all(line).unwrap();
            w += line.len();
        }
        raw_total += w as u64;
    }
    expected.push(("data/large_trace.log".into(), sha256_file(&big_p)));
    // Incompressible .mp4 (exercises native Rust Store writer + Mmap AVX2 CRC extractor)
    let mp4_p = src.join("media/clip.mp4");
    let mut st: u64 = 0xD00D_F00D_1234_5678;
    let mut rnd = vec![0u8; 2 * 1024 * 1024];
    for b in &mut rnd {
        st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        *b = (st >> 32) as u8;
    }
    raw_total += rnd.len() as u64;
    fs::write(&mp4_p, &rnd).unwrap();
    expected.push(("media/clip.mp4".into(), sha256_file(&mp4_p)));
    // Cyrillic filename (exercises UTF-8 BOM -scfl listfile / native UTF-8 RAR5 header)
    let cyr_p = src.join("data/тест_кириллицы.txt");
    let cyr_data = "Проверка кириллицы в RAR5 ".repeat(200);
    raw_total += cyr_data.len() as u64;
    fs::write(&cyr_p, &cyr_data).unwrap();
    expected.push(("data/тест_кириллицы.txt".into(), sha256_file(&cyr_p)));

    let unrar_exe = Path::new(r"C:\Program Files\WinRAR\UnRAR.exe");
    let sevenz = Path::new(r"F:\STORM ALL PROJECTS\tools\7z.exe");
    for lvl in [1u32, 3u32, 5u32, 6u32] {
        let arch = base.join(format!("multi_lvl{lvl}.rar"));
        let mut p = default_pack(&src, &arch, "rar");
        p.level = lvl;
        p.solid = false;
        let out_sz = pack_archive(&p, Arc::new(NoopProgress)).unwrap();

        // Must genuinely compress the ~10 MB text payload (2 MB random .mp4 + <1 MB compressed text << 5 MB)
        assert!(
            out_sz < (raw_total / 2),
            "RAR5 lvl {lvl} did not genuinely compress! out_sz={out_sz}, raw_total={raw_total}"
        );

        let info = list_archive(&arch, None, "").unwrap();
        assert_eq!(info.format, "rar");
        assert_eq!(info.file_count, 15, "Expected 15 files in RAR5 lvl {lvl}");
        let big_entry = info
            .entries
            .iter()
            .find(|e| e.path.ends_with("large_trace.log"))
            .expect("Missing large_trace.log in RAR5 listing");
        assert!(
            big_entry.packed_size < big_entry.size / 10,
            "large_trace.log in RAR5 lvl {lvl} should compress >10x, got {} -> {}",
            big_entry.size,
            big_entry.packed_size
        );

        let (checked, errs) = test_archive(&arch, "", ResourceProfile::Turbo, Arc::new(NoopProgress)).unwrap();
        assert!(errs.is_empty(), "RAR5 test errors (lvl {lvl}): {errs:?}");
        assert_eq!(checked, 15);

        if unrar_exe.exists() {
            let status = silent_command(unrar_exe).args(["t", "-inul", arch.to_str().unwrap()]).status().unwrap();
            assert!(status.success(), "UnRAR.exe rejected STORM RAR5 (lvl {lvl})!");
        }
        if sevenz.exists() {
            let status = silent_command(sevenz).args(["t", arch.to_str().unwrap()]).status().unwrap();
            assert!(status.success(), "7z.exe rejected STORM RAR5 (lvl {lvl})!");
        }

        let ext = base.join(format!("ext_lvl{lvl}"));
        extract_archive(&default_extract(&arch, &ext), Arc::new(NoopProgress)).unwrap();
        verify_tree(&ext, &expected);
        assert!(ext.join("пустая_папка").is_dir());
    }
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn ultra_compression_all_formats_and_bcj() {
    let base = make_temp_dir("ultra_all");
    let src = base.join("src");
    fs::create_dir_all(src.join("bin")).unwrap();
    fs::create_dir_all(src.join("docs")).unwrap();

    // Structured text + JSON with long-range repetition (rewards deep dictionaries & LDM)
    let mut txt = Vec::with_capacity(2 * 1024 * 1024);
    for i in 0..8000u32 {
        let s = format!(
            "record={i:05} module=storm_engine_v133 status=OK payload=alpha_beta_gamma_delta_{:03}\n",
            i % 128
        );
        txt.extend_from_slice(s.as_bytes());
    }
    let txt_p = src.join("docs/report.log");
    fs::write(&txt_p, &txt).unwrap();

    // Synthetic x86 PE-like executable with dense E8/E9 relative calls (exercises 7Z BCJ x86 + LZMA2!)
    let mut exe_buf = vec![0u8; 512 * 1024];
    exe_buf[0] = b'M';
    exe_buf[1] = b'Z';
    let mut pos = 64usize;
    let target_fn: i32 = 0x0001_2340;
    while pos + 16 < exe_buf.len() {
        exe_buf[pos] = 0x55; // push ebp
        exe_buf[pos + 1] = 0x89;
        exe_buf[pos + 2] = 0xE5;
        exe_buf[pos + 3] = 0xE8; // call rel32
        let rel = target_fn.wrapping_sub((pos + 8) as i32);
        exe_buf[pos + 4..pos + 8].copy_from_slice(&rel.to_le_bytes());
        exe_buf[pos + 8] = 0xE9; // jmp rel32
        let rel2 = (target_fn + 0x200).wrapping_sub((pos + 13) as i32);
        exe_buf[pos + 9..pos + 13].copy_from_slice(&rel2.to_le_bytes());
        exe_buf[pos + 13] = 0x5D;
        exe_buf[pos + 14] = 0xC3;
        exe_buf[pos + 15] = 0x90;
        pos += 16;
    }
    let exe_p = src.join("bin/demo_app.exe");
    fs::write(&exe_p, &exe_buf).unwrap();

    let expected = vec![
        ("docs/report.log".into(), sha256_file(&txt_p)),
        ("bin/demo_app.exe".into(), sha256_file(&exe_p)),
    ];
    let sevenz = Path::new(r"F:\STORM ALL PROJECTS\tools\7z.exe");

    // 1. 7Z: lvl 0 (COPY), lvl 1 (Fast), lvl 6 (Ultra 64MB Bt4 + BCJ x86)
    let a7_0 = base.join("lvl0.7z");
    let mut p0 = default_pack(&src, &a7_0, "7z");
    p0.level = 0;
    pack_archive(&p0, Arc::new(NoopProgress)).unwrap();
    if sevenz.exists() {
        let st = silent_command(sevenz).args(["t", a7_0.to_str().unwrap()]).status().unwrap();
        assert!(st.success(), "7z.exe rejected STORM 7Z lvl 0 COPY!");
    }
    extract_archive(&default_extract(&a7_0, &base.join("ext_7z_0")), Arc::new(NoopProgress)).unwrap();
    verify_tree(&base.join("ext_7z_0"), &expected);

    let a7_1 = base.join("lvl1.7z");
    let mut p1 = default_pack(&src, &a7_1, "7z");
    p1.level = 1;
    p1.solid = true;
    let sz_7z_1 = pack_archive(&p1, Arc::new(NoopProgress)).unwrap();

    let a7_6 = base.join("lvl6.7z");
    let mut p6 = default_pack(&src, &a7_6, "7z");
    p6.level = 6;
    p6.solid = true;
    let sz_7z_6 = pack_archive(&p6, Arc::new(NoopProgress)).unwrap();
    assert!(
        sz_7z_6 < sz_7z_1,
        "7Z Ultra lvl 6 ({sz_7z_6}) should beat lvl 1 ({sz_7z_1})"
    );
    if sevenz.exists() {
        let st = silent_command(sevenz).args(["t", a7_6.to_str().unwrap()]).status().unwrap();
        assert!(st.success(), "7z.exe rejected STORM 7Z Ultra BCJ x86 archive!");
    }
    extract_archive(&default_extract(&a7_6, &base.join("ext_7z_6")), Arc::new(NoopProgress)).unwrap();
    verify_tree(&base.join("ext_7z_6"), &expected);

    // 2. ZIP (Deflate lvl 6 & ZIP+Zstd lvl 6)
    let az_1 = base.join("lvl1.zip");
    let mut pz1 = default_pack(&src, &az_1, "zip");
    pz1.level = 1;
    let sz_zip_1 = pack_archive(&pz1, Arc::new(NoopProgress)).unwrap();

    let az_6 = base.join("lvl6.zip");
    let mut pz6 = default_pack(&src, &az_6, "zip");
    pz6.level = 6;
    let sz_zip_6 = pack_archive(&pz6, Arc::new(NoopProgress)).unwrap();
    assert!(sz_zip_6 <= sz_zip_1, "ZIP lvl 6 ({sz_zip_6}) should be <= lvl 1 ({sz_zip_1})");
    if sevenz.exists() {
        let st = silent_command(sevenz).args(["t", az_6.to_str().unwrap()]).status().unwrap();
        assert!(st.success(), "7z.exe rejected STORM ZIP lvl 6!");
    }
    extract_archive(&default_extract(&az_6, &base.join("ext_zip_6")), Arc::new(NoopProgress)).unwrap();
    verify_tree(&base.join("ext_zip_6"), &expected);

    let azz = base.join("zstd6.zip");
    let mut pzz = default_pack(&src, &azz, "zip");
    pzz.method = "zstd".to_string();
    pzz.level = 6;
    pack_archive(&pzz, Arc::new(NoopProgress)).unwrap();
    extract_archive(&default_extract(&azz, &base.join("ext_zip_z6")), Arc::new(NoopProgress)).unwrap();
    verify_tree(&base.join("ext_zip_z6"), &expected);

    // 3. TAR.ZST (LDM 128 MB on lvl 6), TAR.XZ (extreme lvl 6), TAR.BR (q=11), TAR.GZ, TAR.BZ2
    for fmt in ["tar.zst", "tar.xz", "tar.br", "tar.gz", "tar.bz2"] {
        let a_low = base.join(format!("low.{fmt}"));
        let a_hi = base.join(format!("ultra.{fmt}"));
        let mut pl = default_pack(&src, &a_low, fmt);
        pl.level = 1;
        let sz_low = pack_archive(&pl, Arc::new(NoopProgress)).unwrap();

        let mut ph = default_pack(&src, &a_hi, fmt);
        ph.level = 6;
        let sz_hi = pack_archive(&ph, Arc::new(NoopProgress)).unwrap();
        if fmt == "tar.bz2" {
            // BWT block size 900 KB vs 100 KB can vary slightly across mixed text+binary boundaries; verify >10x ratio
            assert!(
                sz_hi < 120_000,
                "tar.bz2 lvl 6 should achieve >10x compression on 1.19 MB corpus, got {sz_hi}"
            );
        } else {
            assert!(
                sz_hi <= sz_low,
                "{fmt} lvl 6 ({sz_hi}) should be <= lvl 1 ({sz_low})"
            );
        }

        let (_, errs) = test_archive(&a_hi, "", ResourceProfile::Turbo, Arc::new(NoopProgress)).unwrap();
        assert!(errs.is_empty(), "{fmt} lvl 6 test errors: {errs:?}");

        let ext_dir = base.join(format!("ext_ultra_{}", fmt.replace('.', "_")));
        extract_archive(&default_extract(&a_hi, &ext_dir), Arc::new(NoopProgress)).unwrap();
        verify_tree(&ext_dir, &expected);

        if (fmt == "tar.gz" || fmt == "tar.bz2" || fmt == "tar.xz") && sevenz.exists() {
            let st = silent_command(sevenz).args(["t", a_hi.to_str().unwrap()]).status().unwrap();
            assert!(st.success(), "7z.exe rejected STORM Ultra {fmt}!");
        }
    }

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn large_png_preview_not_truncated() {
    use base64::Engine;
    use storm_archivator_core::engine::codecs::preview_entry;

    let base = make_temp_dir("large_png_preview");
    let src = base.join("src");
    fs::create_dir_all(&src).unwrap();

    // Generate a valid 2400x1600 high-detail RGBA PNG (> 3 MB, exceeding old 2 MB truncation limit)
    let w = 2400u32;
    let h = 1600u32;
    let mut img = image::RgbaImage::new(w, h);
    let mut st: u64 = 0x1337_C0DE_ABCD_9876;
    for y in 0..h {
        for x in 0..w {
            st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let n = (st >> 40) as u8;
            let r = ((x * 255 / w) as u8).wrapping_add(n & 0x3F);
            let g = ((y * 255 / h) as u8).wrapping_add((n >> 1) & 0x3F);
            let b = (((x ^ y) & 0xFF) as u8).wrapping_add((n >> 2) & 0x3F);
            img.put_pixel(x, y, image::Rgba([r, g, b, 255]));
        }
    }
    let png_path = src.join("big_screenshot.png");
    img.save(&png_path).unwrap();
    let png_size = fs::metadata(&png_path).unwrap().len();
    assert!(
        png_size > 2_500_000,
        "Test PNG should exceed old 2 MB limit, got {png_size} bytes"
    );

    for fmt in ["zip", "7z", "rar"] {
        let arch = base.join(format!("shot.{fmt}"));
        let mut p = default_pack(&src, &arch, fmt);
        p.level = 1;
        pack_archive(&p, Arc::new(NoopProgress)).unwrap();

        let prev = preview_entry(&arch, "big_screenshot.png", "", None).unwrap();
        assert_eq!(prev.kind, "image", "Expected image kind for {fmt}");
        assert!(!prev.truncated, "Large PNG must NOT be truncated in {fmt}!");
        assert!(prev.streamable, "Image preview should be streamable in {fmt}");
        assert_eq!(prev.width, w, "Original width mismatch in {fmt}");
        assert_eq!(prev.height, h, "Original height mismatch in {fmt}");

        let raw_preview = base64::engine::general_purpose::STANDARD
            .decode(&prev.content)
            .expect("Valid base64 preview payload");
        let decoded = image::load_from_memory(&raw_preview)
            .expect("Preview image bytes must decode cleanly without truncation!");
        assert!(decoded.width() >= 600 && decoded.width() <= 1600);
        assert!(decoded.height() >= 400 && decoded.height() <= 1600);
    }

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn vrun_zero_footprint_and_stream_cache() {
    use storm_archivator_core::engine::vrun::{RamStreamCache, VirtualRunManager};

    let base = make_temp_dir("vrun_zero");
    let src = base.join("src");
    fs::create_dir_all(src.join("app")).unwrap();
    let bat_data = b"@echo off\r\necho STORM ZERO FOOTPRINT\r\n";
    let dll_data = b"FAKE_SIBLING_DLL_PAYLOAD_1234567890";
    let media_data = b"VIRTUAL_STREAM_PAYLOAD_".repeat(500);
    fs::write(src.join("app/run.bat"), bat_data).unwrap();
    fs::write(src.join("app/helper.dll"), dll_data).unwrap();
    fs::write(src.join("notes.txt"), &media_data).unwrap();

    let arch = base.join("bundle.zip");
    pack_archive(&default_pack(&src, &arch, "zip"), Arc::new(NoopProgress)).unwrap();

    // 1. Tier 1 Pure-RAM Stream Cache: exact bytes, zero disk files
    let cache = RamStreamCache::new();
    let entry1 = cache.get_or_load(&arch, "notes.txt", "", None).unwrap();
    assert_eq!(entry1.bytes.as_slice(), media_data.as_slice());
    // Second fetch hits RAM cache
    let entry2 = cache.get_or_load(&arch, "notes.txt", "", None).unwrap();
    assert_eq!(entry2.bytes.len(), media_data.len());

    // 2. Tier 2 Ephemeral Sandbox with sibling DLL co-staging + FILE_ATTRIBUTE_TEMPORARY + instant cleanup
    let vrun = VirtualRunManager::new(None);
    let (sess, staged_bat) = vrun.stage_ephemeral(&arch, "app/run.bat", "", None, true).unwrap();
    assert!(staged_bat.exists());
    let staged_dir = PathBuf::from(&sess.staged_dir);
    assert!(staged_dir.join("app/helper.dll").exists(), "Sibling DLL should be co-staged");
    assert_eq!(sess.staged_files, 2);
    assert!(sess.ram_cached);

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt;
        let attrs = fs::metadata(&staged_bat).unwrap().file_attributes();
        assert_ne!(
            attrs & 0x100,
            0,
            "Staged ephemeral file should have FILE_ATTRIBUTE_TEMPORARY (0x100), got {attrs:#x}"
        );
    }

    assert!(vrun.cleanup_session(&sess.id));
    assert!(!staged_dir.exists(), "Sandbox directory must be completely removed after cleanup");
    assert!(vrun.list_sessions().is_empty());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn parallel_lz4_zstd_bz2_roundtrips() {
    let base = make_temp_dir("par_streams");
    let src = base.join("src");
    fs::create_dir_all(src.join("logs")).unwrap();
    let f1 = src.join("logs/big.log");
    let line = b"STORM parallel LZ4 ZSTD BZ2 GZ streaming frame verification 0123456789ABCDEF\n";
    let mut data = Vec::with_capacity(6 * 1024 * 1024 + 128);
    while data.len() < 6 * 1024 * 1024 {
        data.extend_from_slice(line);
    }
    fs::write(&f1, &data).unwrap();

    let f2 = src.join("incompressible.bin");
    let mut st: u64 = 0xDEAD_BEEF_CAFE_BABE;
    let mut rnd = vec![0u8; 2 * 1024 * 1024];
    for b in &mut rnd {
        st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        *b = (st >> 32) as u8;
    }
    fs::write(&f2, &rnd).unwrap();

    let expected = vec![
        ("logs/big.log".into(), sha256_file(&f1)),
        ("incompressible.bin".into(), sha256_file(&f2)),
    ];
    let sevenz = Path::new(r"F:\STORM ALL PROJECTS\tools\7z.exe");

    for fmt in ["tar.lz4", "tar.zst", "tar.bz2", "tar.gz"] {
        let arch = base.join(format!("stream.{fmt}"));
        let ext = base.join(format!("ext_{}", fmt.replace('.', "_")));
        pack_archive(&default_pack(&src, &arch, fmt), Arc::new(NoopProgress)).unwrap();

        let info = list_archive(&arch, None, "").unwrap();
        assert_eq!(info.file_count, 2, "Expected 2 files in {fmt}");

        let (_, errs) = test_archive(&arch, "", ResourceProfile::Turbo, Arc::new(NoopProgress)).unwrap();
        assert!(errs.is_empty(), "Test errors in {fmt}: {errs:?}");

        extract_archive(&default_extract(&arch, &ext), Arc::new(NoopProgress)).unwrap();
        verify_tree(&ext, &expected);

        if (fmt == "tar.gz" || fmt == "tar.bz2") && sevenz.exists() {
            let status = silent_command(sevenz).args(["t", arch.to_str().unwrap()]).status().unwrap();
            assert!(status.success(), "7z.exe rejected parallel {fmt}!");
        }
    }
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn site_bound_key_vault_zone_identifier_auto_unlock() {
    use storm_archivator_core::engine::codecs::{
        resolve_vault_password_for_archive, verify_archive_password,
    };
    use storm_archivator_core::engine::security::read_archive_source_sites;
    use storm_archivator_core::models::{AppSettings, VaultEntry};
    use storm_archivator_core::storage;

    let base = make_temp_dir("vault_site");
    let src = base.join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("secret.txt"), "Site-bound key vault payload! ".repeat(80)).unwrap();

    // Create encrypted ZIP and encrypted 7Z
    let enc_zip = base.join("bundle.zip");
    let mut pz = default_pack(&src, &enc_zip, "zip");
    pz.password = "SiteSecret!2026".to_string();
    pack_archive(&pz, Arc::new(NoopProgress)).unwrap();

    let enc_7z = base.join("bundle.7z");
    let mut p7 = default_pack(&src, &enc_7z, "7z");
    p7.password = "SiteSecret!2026".to_string();
    p7.encrypt_headers = true;
    pack_archive(&p7, Arc::new(NoopProgress)).unwrap();

    // Direct cryptographic verification (zero false positives)
    assert!(!verify_archive_password(&enc_zip, "WrongPassword"));
    assert!(verify_archive_password(&enc_zip, "SiteSecret!2026"));
    assert!(!verify_archive_password(&enc_7z, "WrongPassword"));
    assert!(verify_archive_password(&enc_7z, "SiteSecret!2026"));

    // Write NTFS :Zone.Identifier ADS onto both archives
    #[cfg(target_os = "windows")]
    {
        let ads_content = "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://cdn.example-site.org/files/bundle.zip\r\n";
        fs::write(format!("{}:Zone.Identifier", enc_zip.display()), ads_content).unwrap();
        fs::write(format!("{}:Zone.Identifier", enc_7z.display()), ads_content).unwrap();
        let origin = read_archive_source_sites(&enc_zip);
        assert!(origin.domains.contains(&"cdn.example-site.org".to_string()), "domains={:?}", origin.domains);
        assert!(origin.domains.contains(&"example-site.org".to_string()), "domains={:?}", origin.domains);

        // Vault with: (1) high-use wrong key, (2) global auto-apply right key, (3) site-bound right key
        let mut settings = AppSettings::default();
        settings.password_vault = vec![
            VaultEntry {
                id: "wrong".into(),
                label: "Wrong".into(),
                secret_b64: storage::dpapi_protect("WrongPassword").unwrap(),
                created_at: "2026-01-01T00:00:00Z".into(),
                sites: vec!["other-site.net".into()],
                auto_apply: true,
                use_count: 99,
                last_used_at: "2026-12-01T00:00:00Z".into(),
            },
            VaultEntry {
                id: "global_ok".into(),
                label: "GlobalOK".into(),
                secret_b64: storage::dpapi_protect("SiteSecret!2026").unwrap(),
                created_at: "2026-01-01T00:00:00Z".into(),
                sites: vec![],
                auto_apply: true,
                use_count: 50,
                last_used_at: "2026-12-01T00:00:00Z".into(),
            },
            VaultEntry {
                id: "site_ok".into(),
                label: "SiteOK".into(),
                secret_b64: storage::dpapi_protect("SiteSecret!2026").unwrap(),
                created_at: "2026-01-01T00:00:00Z".into(),
                sites: vec!["example-site.org".into()],
                auto_apply: false,
                use_count: 1,
                last_used_at: "2026-06-01T00:00:00Z".into(),
            },
        ];

        let m_zip = resolve_vault_password_for_archive(&enc_zip, &settings).expect("Should match site-bound ZIP key");
        assert_eq!(m_zip.id, "site_ok");
        assert_eq!(m_zip.matched_site.as_deref(), Some("example-site.org"));

        let m_7z = resolve_vault_password_for_archive(&enc_7z, &settings).expect("Should match site-bound 7Z key");
        assert_eq!(m_7z.id, "site_ok");
        assert_eq!(m_7z.matched_site.as_deref(), Some("example-site.org"));
    }

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn verify_archive_password_no_false_positive_on_rar_and_zip() {
    use storm_archivator_core::engine::codecs::verify_archive_password;

    let base = make_temp_dir("verify_pw_strict");
    let src = base.join("src");
    fs::create_dir_all(&src).unwrap();
    // Include a 0-byte file first (alphabetically) to ensure empty entry never causes false positive!
    fs::write(src.join("00_empty.txt"), b"").unwrap();
    fs::write(src.join("01_payload.txt"), "Strict password check payload! ".repeat(40)).unwrap();

    // 1. Encrypted ZIP (both AES-256 and ZipCrypto)
    for aes in [true, false] {
        let z = base.join(if aes { "aes.zip" } else { "zipcrypto.zip" });
        let mut pz = default_pack(&src, &z, "zip");
        pz.password = "StrictZip#2026".to_string();
        pz.aes256 = aes;
        pack_archive(&pz, Arc::new(NoopProgress)).unwrap();
        assert!(!verify_archive_password(&z, "WrongPassword!"), "ZIP false positive (aes={aes})");
        assert!(verify_archive_password(&z, "StrictZip#2026"), "ZIP valid password rejected (aes={aes})");
    }

    // 2. Corrupt / unreadable RAR header must NEVER return true
    let bad_rar = base.join("corrupt_hp.rar");
    let mut junk = b"Rar!\x1A\x07\x01\x00".to_vec();
    junk.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF, 0x01, 0x02, 0x03, 0x04, 0xFF, 0xEE]);
    fs::write(&bad_rar, &junk).unwrap();
    assert!(
        !verify_archive_password(&bad_rar, "AnyWrongPassword"),
        "Unreadable/corrupt RAR header must return false"
    );

    // 3. Real WinRAR -hp header-encrypted RAR5 if Rar.exe is present
    if let Some(rar_bin) = storm_archivator_core::storage::detect_external_winrar() {
        let hp_rar = base.join("header_enc.rar");
        let st = silent_command(&rar_bin)
            .args([
                "a", "-ep1", "-r", "-ma5", "-m3", "-hpStrictRar#2026", "-idq",
                hp_rar.to_str().unwrap(),
                src.to_str().unwrap(),
            ])
            .status()
            .unwrap();
        if st.success() && hp_rar.exists() {
            assert!(!verify_archive_password(&hp_rar, "WrongPassword!"), "RAR -hp false positive!");
            assert!(verify_archive_password(&hp_rar, "StrictRar#2026"), "RAR -hp valid password rejected!");
        }
    }

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn gzip_exact_batch_multiple_bfinal_valid() {
    use flate2::read::GzDecoder;
    use std::io::Read;

    let base = make_temp_dir("gzip_bfinal");
    // Exactly 8 MiB = 4 * 2 MiB blocks (exact multiple of batch_limit on 2-thread run -> exercises BFINAL=1 edge case!)
    let exact_len = 8 * 1024 * 1024usize;
    let mut payload = Vec::with_capacity(exact_len);
    let pat = b"STORM_GZIP_BFINAL_BOUNDARY_LINE_0123456789ABCDEF_REPEAT_CHECK!\n\n";
    while payload.len() < exact_len {
        let rem = exact_len - payload.len();
        payload.extend_from_slice(&pat[..rem.min(pat.len())]);
    }
    let src_file = base.join("exact_8mb.bin");
    fs::write(&src_file, &payload).unwrap();
    let expected_sha = sha256_file(&src_file);

    let gz_path = base.join("exact_8mb.bin.gz");
    let mut p = default_pack(&src_file, &gz_path, "gz");
    p.level = 3;
    p.custom_threads = 2;
    pack_archive(&p, Arc::new(NoopProgress)).unwrap();

    // Decode with standard flate2 GzDecoder (strictly checks BFINAL + CRC32 + ISIZE)
    let mut dec = GzDecoder::new(fs::File::open(&gz_path).unwrap());
    let mut decoded = Vec::with_capacity(exact_len);
    dec.read_to_end(&mut decoded).expect("flate2 GzDecoder rejected exact-batch-multiple GZIP!");
    assert_eq!(decoded.len(), exact_len);
    let out_file = base.join("decoded.bin");
    fs::write(&out_file, &decoded).unwrap();
    assert_eq!(sha256_file(&out_file), expected_sha);

    let sevenz = Path::new(r"F:\STORM ALL PROJECTS\tools\7z.exe");
    if sevenz.exists() {
        let st = silent_command(sevenz).args(["t", gz_path.to_str().unwrap()]).status().unwrap();
        assert!(st.success(), "7z.exe rejected exact-batch-multiple GZIP!");
    }

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn zip_corrupt_crc_rejected_and_cp866_extract_parity() {
    use storm_archivator_core::engine::codecs::preview_entry;

    let base = make_temp_dir("zip_crc_cp866");
    let src = base.join("src");
    fs::create_dir_all(&src).unwrap();
    let marker = b"STORM_CRC32_INTEGRITY_SENTINEL_PAYLOAD_1234567890";
    fs::write(src.join("check.txt"), marker).unwrap();

    // 1. Corrupt 1 byte of Stored payload -> extract_archive MUST fail CRC-32 check!
    let bad_zip = base.join("corrupt_crc.zip");
    let mut p = default_pack(&src, &bad_zip, "zip");
    p.level = 0; // Stored so sentinel bytes appear verbatim in archive
    pack_archive(&p, Arc::new(NoopProgress)).unwrap();

    let mut raw = fs::read(&bad_zip).unwrap();
    let pos = raw
        .windows(marker.len())
        .position(|w| w == marker)
        .expect("Sentinel bytes not found in Stored ZIP");
    raw[pos + 5] ^= 0xFF; // flip 1 byte inside payload without updating CRC-32
    fs::write(&bad_zip, &raw).unwrap();

    let ext_bad = base.join("ext_bad");
    let res = extract_archive(&default_extract(&bad_zip, &ext_bad), Arc::new(NoopProgress));
    assert!(res.is_err(), "Corrupt ZIP payload CRC-32 MUST be rejected by extract_archive!");

    // 2. Build raw CP866 (non-UTF8, flag bit 11 = 0) Stored ZIP for "отчет_866.txt"
    let (cp866_name, _, _) = encoding_rs::IBM866.encode("отчет_866.txt");
    let name_bytes = cp866_name.as_ref();
    let body = b"CP866_EXTRACTION_AND_PREVIEW_OK";
    let crc = crc32fast::hash(body);
    let mut zbytes: Vec<u8> = Vec::new();
    // Local file header
    zbytes.extend_from_slice(&0x04034B50u32.to_le_bytes());
    zbytes.extend_from_slice(&20u16.to_le_bytes()); // version needed
    zbytes.extend_from_slice(&0u16.to_le_bytes());  // flags = 0 (NOT UTF-8)
    zbytes.extend_from_slice(&0u16.to_le_bytes());  // method = Stored
    zbytes.extend_from_slice(&0u16.to_le_bytes());  // mod time
    zbytes.extend_from_slice(&0x5821u16.to_le_bytes()); // mod date
    zbytes.extend_from_slice(&crc.to_le_bytes());
    zbytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
    zbytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
    zbytes.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
    zbytes.extend_from_slice(&0u16.to_le_bytes());  // extra len
    zbytes.extend_from_slice(name_bytes);
    zbytes.extend_from_slice(body);
    let cd_offset = zbytes.len() as u32;
    // Central directory header
    zbytes.extend_from_slice(&0x02014B50u32.to_le_bytes());
    zbytes.extend_from_slice(&20u16.to_le_bytes());
    zbytes.extend_from_slice(&20u16.to_le_bytes());
    zbytes.extend_from_slice(&0u16.to_le_bytes());  // flags = 0
    zbytes.extend_from_slice(&0u16.to_le_bytes());  // method = Stored
    zbytes.extend_from_slice(&0u16.to_le_bytes());
    zbytes.extend_from_slice(&0x5821u16.to_le_bytes());
    zbytes.extend_from_slice(&crc.to_le_bytes());
    zbytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
    zbytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
    zbytes.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
    zbytes.extend_from_slice(&0u16.to_le_bytes());
    zbytes.extend_from_slice(&0u16.to_le_bytes());
    zbytes.extend_from_slice(&0u16.to_le_bytes());
    zbytes.extend_from_slice(&0u16.to_le_bytes());
    zbytes.extend_from_slice(&0u32.to_le_bytes());
    zbytes.extend_from_slice(&0u32.to_le_bytes());  // local header offset
    zbytes.extend_from_slice(name_bytes);
    let cd_size = (zbytes.len() as u32) - cd_offset;
    // EOCD
    zbytes.extend_from_slice(&0x06054B50u32.to_le_bytes());
    zbytes.extend_from_slice(&0u16.to_le_bytes());
    zbytes.extend_from_slice(&0u16.to_le_bytes());
    zbytes.extend_from_slice(&1u16.to_le_bytes());
    zbytes.extend_from_slice(&1u16.to_le_bytes());
    zbytes.extend_from_slice(&cd_size.to_le_bytes());
    zbytes.extend_from_slice(&cd_offset.to_le_bytes());
    zbytes.extend_from_slice(&0u16.to_le_bytes());

    let cp_zip = base.join("cp866_legacy.zip");
    fs::write(&cp_zip, &zbytes).unwrap();

    let info = list_archive(&cp_zip, Some("cp866"), "").unwrap();
    assert_eq!(info.entries.len(), 1);
    assert_eq!(info.entries[0].path, "отчет_866.txt");

    let ext_cp = base.join("ext_cp866");
    let mut eopts = default_extract(&cp_zip, &ext_cp);
    eopts.encoding = "cp866".to_string();
    extract_archive(&eopts, Arc::new(NoopProgress)).unwrap();
    assert_eq!(fs::read(ext_cp.join("отчет_866.txt")).unwrap(), body);

    let prev = preview_entry(&cp_zip, "отчет_866.txt", "", Some("cp866")).unwrap();
    assert!(prev.content.contains("CP866_EXTRACTION_AND_PREVIEW_OK"));

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn malformed_containers_and_legacy_no_oom_panic() {
    let base = make_temp_dir("malformed_no_oom");

    // 1. Malformed XAR with huge toc_comp (500 MB) in a 32-byte file
    let xar_p = base.join("bad.xar");
    let mut xar = Vec::new();
    xar.extend_from_slice(b"xar!");
    xar.extend_from_slice(&28u16.to_be_bytes());
    xar.extend_from_slice(&1u16.to_be_bytes());
    xar.extend_from_slice(&(500_000_000u64).to_be_bytes()); // toc_comp
    xar.extend_from_slice(&(500_000_000u64).to_be_bytes()); // toc_uncomp
    xar.extend_from_slice(&1u32.to_be_bytes());
    fs::write(&xar_p, &xar).unwrap();
    assert!(list_archive(&xar_p, None, "").is_err(), "Malformed XAR should return Err");

    // 2. Malformed CPIO with huge namesize = 0xFFFFFFFF
    let cpio_p = base.join("bad.cpio");
    let mut cpio = Vec::new();
    cpio.extend_from_slice(b"070701");
    for _ in 0..11 {
        cpio.extend_from_slice(b"00000000");
    }
    cpio.extend_from_slice(b"FFFFFFFF"); // namesize
    cpio.extend_from_slice(b"00000000"); // check
    fs::write(&cpio_p, &cpio).unwrap();
    assert!(list_archive(&cpio_p, None, "").is_err(), "Malformed CPIO should return Err");

    // 3. Malformed LTAR (.arch00) with huge file count
    let ltar_p = base.join("bad.arch00");
    let mut ltar = Vec::new();
    ltar.extend_from_slice(b"LTAR");
    ltar.extend_from_slice(&3u32.to_le_bytes());
    ltar.extend_from_slice(&0x7FFF_FFFFu32.to_le_bytes()); // name table size
    ltar.extend_from_slice(&0x7FFF_FFFFu32.to_le_bytes()); // dir count
    ltar.extend_from_slice(&0x7FFF_FFFFu32.to_le_bytes()); // file count
    ltar.extend_from_slice(&[0u8; 32]);
    fs::write(&ltar_p, &ltar).unwrap();
    assert!(list_archive(&ltar_p, None, "").is_err(), "Malformed LTAR should return Err");

    // 4. Malformed Quake PAK with huge dir_len
    let pak_p = base.join("bad.pak");
    let mut pak = Vec::new();
    pak.extend_from_slice(b"PACK");
    pak.extend_from_slice(&12u32.to_le_bytes());
    pak.extend_from_slice(&0x7FFF_FF00u32.to_le_bytes());
    fs::write(&pak_p, &pak).unwrap();
    assert!(list_archive(&pak_p, None, "").is_err(), "Malformed PAK should return Err");

    // 5. Malformed Doom WAD with huge lump count
    let wad_p = base.join("bad.wad");
    let mut wad = Vec::new();
    wad.extend_from_slice(b"IWAD");
    wad.extend_from_slice(&0x7FFF_FFFFu32.to_le_bytes());
    wad.extend_from_slice(&12u32.to_le_bytes());
    fs::write(&wad_p, &wad).unwrap();
    assert!(list_archive(&wad_p, None, "").is_err(), "Malformed WAD should return Err");

    // 6. Malformed Bethesda BSA with huge folder/file counts
    let bsa_p = base.join("bad.bsa");
    let mut bsa = Vec::new();
    bsa.extend_from_slice(b"BSA\0");
    bsa.extend_from_slice(&104u32.to_le_bytes());
    bsa.extend_from_slice(&36u32.to_le_bytes());
    bsa.extend_from_slice(&0u32.to_le_bytes());
    bsa.extend_from_slice(&0x7FFF_FFFFu32.to_le_bytes()); // folder_count
    bsa.extend_from_slice(&0x7FFF_FFFFu32.to_le_bytes()); // file_count
    bsa.extend_from_slice(&[0u8; 16]);
    fs::write(&bsa_p, &bsa).unwrap();
    assert!(list_archive(&bsa_p, None, "").is_err(), "Malformed BSA should return Err");

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn storage_atomic_save_rotating_log_and_diag_export() {
    use storm_archivator_core::models::AppSettings;
    use storm_archivator_core::storage;

    let base = make_temp_dir("storage_diag");
    let mut st = AppSettings::default();
    st.theme = "cyberpunk".to_string();
    st.window_x = Some(120);
    st.window_y = Some(80);
    st.window_w = Some(1440);
    st.window_h = Some(900);
    st.window_maximized = false;

    storage::save_settings_in_dir(&base, &st).expect("Atomic settings save failed");
    // Ensure zero leftover .tmp files
    for entry in fs::read_dir(&base).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().to_string();
        assert!(!name.ends_with(".tmp"), "Leftover temp file found: {name}");
    }
    let loaded = storage::load_settings_in_dir(&base);
    assert_eq!(loaded.theme, "cyberpunk_2077");
    assert_eq!(loaded.window_x, Some(120));
    assert_eq!(loaded.window_w, Some(1440));

    // Write a log line with sensitive markers and verify redaction inside exported diagnostics ZIP
    storage::append_log("INFO", "diag test token=LEAK_TOK_999 password=LEAK_PASS_999 done");
    let diag_zip = base.join("diag_bundle.zip");
    storage::export_diagnostics_bundle(&diag_zip).expect("export_diagnostics_bundle failed");
    assert!(diag_zip.exists());

    let info = list_archive(&diag_zip, None, "").unwrap();
    let names: Vec<String> = info.entries.iter().map(|e| e.path.clone()).collect();
    assert!(names.iter().any(|n| n == "diagnostics_summary.json"), "Missing diagnostics_summary.json: {names:?}");
    assert!(names.iter().any(|n| n == "settings_sanitized.json"), "Missing settings_sanitized.json: {names:?}");

    let ext = base.join("diag_ext");
    extract_archive(&default_extract(&diag_zip, &ext), Arc::new(NoopProgress)).unwrap();
    for entry in walkdir::WalkDir::new(&ext).into_iter().filter_map(|e| e.ok()) {
        if entry.file_type().is_file() {
            let txt = fs::read_to_string(entry.path()).unwrap_or_default();
            assert!(!txt.contains("LEAK_TOK_999"), "Token leaked in {:?}", entry.path());
            assert!(!txt.contains("LEAK_PASS_999"), "Password leaked in {:?}", entry.path());
        }
    }

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn batch_convert_no_tmpdir_race() {
    use storm_archivator_core::engine::jobs::JobManager;
    use storm_archivator_core::models::JobStatus;

    let base = make_temp_dir("convert_race");
    let src = base.join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("alpha.txt"), "Convert race safety verification ".repeat(200)).unwrap();
    fs::write(src.join("beta.txt"), "Second file inside converted archive ".repeat(150)).unwrap();

    let in_zip = base.join("input.zip");
    pack_archive(&default_pack(&src, &in_zip, "zip"), Arc::new(NoopProgress)).unwrap();

    let tmp_dir = base.join("convert_staging_tmp");
    fs::create_dir_all(&tmp_dir).unwrap();
    let out_7z = base.join("converted.7z");

    let (tx, _rx) = tokio::sync::broadcast::channel(32);
    let jm = JobManager::new(tx);
    let eopts = default_extract(&in_zip, &tmp_dir);
    let popts = default_pack(&tmp_dir, &out_7z, "7z");
    let job_id = jm.spawn_convert(eopts, popts, tmp_dir.clone());

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut final_snap = None;
    while std::time::Instant::now() < deadline {
        if let Some(s) = jm.snapshot().into_iter().find(|j| j.id == job_id) {
            if matches!(s.status, JobStatus::Completed | JobStatus::Failed | JobStatus::Cancelled) {
                final_snap = Some(s);
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let snap = final_snap.expect("spawn_convert job timed out");
    assert_eq!(snap.status, JobStatus::Completed, "spawn_convert failed: {}", snap.error);
    assert!(out_7z.exists(), "Converted .7z missing!");
    // RAII TempGuard must have removed tmp_dir AFTER pack finished
    assert!(!tmp_dir.exists(), "tmp_dir was not cleaned up by TempGuard!");

    let (_, errs) = test_archive(&out_7z, "", ResourceProfile::Turbo, Arc::new(NoopProgress)).unwrap();
    assert!(errs.is_empty(), "Converted .7z test errors: {errs:?}");

    let sevenz = Path::new(r"F:\STORM ALL PROJECTS\tools\7z.exe");
    if sevenz.exists() {
        let st = silent_command(sevenz).args(["t", out_7z.to_str().unwrap()]).status().unwrap();
        assert!(st.success(), "7z.exe rejected converted .7z!");
    }

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn ecosystem_profile_roundtrip_and_sync() {
    use storm_archivator_core::models::AppSettings;
    use storm_archivator_core::storage;

    let base = make_temp_dir("eco_profile_sync");
    let eco_path = base.join("ecosystem_profile.json");
    // Seed sibling app extra keys to verify non-destructive JSON merge
    fs::write(
        &eco_path,
        r##"{"theme":"storm","accent":"#06B6D4","font":"Manrope","language":"de","scale":"125","change_source":"user_appearance","appearance_rev":1,"sibling_custom_key":"keep_me"}"##,
    )
    .unwrap();

    let prof = storage::read_ecosystem_profile_at(&eco_path).expect("Should parse ecosystem profile");
    let mut s = AppSettings::default();
    assert!(storage::apply_ecosystem_profile(&mut s, &prof));
    // Legacy "storm" migrates cleanly to STORM HYPERION 2026 canonical "energy"
    assert_eq!(s.theme, "energy");
    assert_eq!(s.accent, "#06B6D4");
    assert_eq!(s.font, "Manrope");
    assert_eq!(s.language, "de");
    assert_eq!(s.scale, "125");
    assert!((s.ui_scale - 1.25).abs() < 0.01);

    // Write back updated theme and ensure sibling key is preserved
    s.theme = "day".to_string();
    storage::write_ecosystem_profile_at(&eco_path, &s).expect("Atomic ecosystem profile write failed");
    let raw: serde_json::Value = serde_json::from_str(&fs::read_to_string(&eco_path).unwrap()).unwrap();
    assert!(raw["theme"] == "day" || raw["theme"] == "STORM DAY");
    assert_eq!(raw["sibling_custom_key"], "keep_me");
    assert_eq!(raw["updated_by"], "STORM ARCHIVATOR");

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn def013_ecosystem_profile_explicit_user_only_and_isolation() {
    use storm_archivator_core::models::AppSettings;
    use storm_archivator_core::storage;

    struct EnvGuard {
        prev_appdata: Option<std::ffi::OsString>,
        prev_localappdata: Option<std::ffi::OsString>,
    }
    impl Drop for EnvGuard {
        fn drop(&mut self) {
            match &self.prev_appdata {
                Some(v) => std::env::set_var("APPDATA", v),
                None => std::env::remove_var("APPDATA"),
            }
            match &self.prev_localappdata {
                Some(v) => std::env::set_var("LOCALAPPDATA", v),
                None => std::env::remove_var("LOCALAPPDATA"),
            }
        }
    }

    let base = make_temp_dir("def013_eco");
    let appdata_dir = base.join("appdata");
    let local_dir = base.join("localappdata");
    let storm_dir = appdata_dir.join("STORM");
    fs::create_dir_all(&storm_dir).unwrap();
    fs::create_dir_all(&local_dir).unwrap();
    let eco_path = storm_dir.join("ecosystem_profile.json");

    fs::write(
        &eco_path,
        r##"{"theme":"midnight","accent":"#38BDF8","change_source":"user_appearance","appearance_rev":5,"sibling_custom_key":"preserve_me"}"##,
    )
    .unwrap();

    let _env_guard = EnvGuard {
        prev_appdata: std::env::var_os("APPDATA"),
        prev_localappdata: std::env::var_os("LOCALAPPDATA"),
    };
    std::env::set_var("APPDATA", &appdata_dir);
    std::env::set_var("LOCALAPPDATA", &local_dir);

    // 1. save_settings MUST NOT overwrite host ecosystem_profile.json
    let mut s = AppSettings::default();
    s.theme = "day".to_string();
    s.last_dir = r"C:\Temp".to_string();
    storage::save_settings(&s).unwrap();
    let after_plain: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&eco_path).unwrap()).unwrap();
    assert_eq!(after_plain["theme"], "midnight");
    assert_eq!(after_plain["appearance_rev"], 5);

    // 2. save_user_appearance_settings stamps change_source="user_appearance" + monotonic appearance_rev
    storage::save_user_appearance_settings(&mut s).unwrap();
    let after_user_1: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&eco_path).unwrap()).unwrap();
    assert!(after_user_1["theme"] == "day" || after_user_1["theme"] == "STORM DAY");
    assert_eq!(after_user_1["change_source"], "user_appearance");
    assert_eq!(after_user_1["sibling_custom_key"], "preserve_me");
    let rev1 = after_user_1["appearance_rev"]
        .as_u64()
        .expect("appearance_rev must be stamped");
    assert!(rev1 > 5, "appearance_rev must advance monotonically (got {rev1})");

    s.theme = "gothic".to_string();
    storage::save_user_appearance_settings(&mut s).unwrap();
    let after_user_2: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&eco_path).unwrap()).unwrap();
    let rev2 = after_user_2["appearance_rev"].as_u64().unwrap();
    assert!(rev2 > rev1, "appearance_rev must increase on subsequent saves");

    // 3. sync_ecosystem_profile = false does not overwrite host ecosystem_profile.json
    s.sync_ecosystem_profile = false;
    s.theme = "energy".to_string();
    storage::save_user_appearance_settings(&mut s).unwrap();
    let after_nosync: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&eco_path).unwrap()).unwrap();
    assert!(after_nosync["theme"] == "gothic" || after_nosync["theme"] == "STORM GOTHIC");
    assert_eq!(after_nosync["appearance_rev"].as_u64(), Some(rev2));

    // 4. Untrusted / non-user profiles must be ignored
    let untrusted_no_src = base.join("eco_no_src.json");
    fs::write(&untrusted_no_src, r##"{"theme":"day","accent":"#000000"}"##).unwrap();
    let untrusted_bg = base.join("eco_bg.json");
    fs::write(
        &untrusted_bg,
        r##"{"theme":"day","change_source":"background_test","appearance_rev":999}"##,
    )
    .unwrap();
    for bad_path in [&untrusted_no_src, &untrusted_bg] {
        let mut target = AppSettings::default();
        target.theme = "night".to_string();
        if let Some(prof) = storage::read_ecosystem_profile_at(bad_path) {
            assert!(
                !storage::apply_ecosystem_profile(&mut target, &prof),
                "Untrusted ecosystem profile {} should be ignored",
                bad_path.display()
            );
        }
        assert_eq!(target.theme, "night");
    }

    // 5. Portable mode isolation: storage.rs must gate ecosystem_profile access behind !is_portable()
    let storage_src = include_str!("../src/storage.rs");
    assert!(
        storage_src.contains("is_portable()")
            && storage_src.contains("save_user_appearance_settings"),
        "Portable mode isolation guard missing in src/storage.rs"
    );

    drop(_env_guard);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn job_manager_cancel_all_stops_running_paused_and_queued_jobs() {
    use storm_archivator_core::engine::jobs::JobManager;
    use storm_archivator_core::models::JobStatus;

    let base = make_temp_dir("jm_cancel_all");
    let src = base.join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("blob.txt"), "STORM CANCEL ALL TEST PAYLOAD 0123456789\n".repeat(15_000))
        .unwrap();

    let (tx, _rx) = tokio::sync::broadcast::channel(32);
    let jm = JobManager::new(tx);
    jm.set_max_concurrent(1);

    let out1 = base.join("out1.7z");
    let out2 = base.join("out2.7z");
    let mut p1 = default_pack(&src, &out1, "7z");
    p1.level = 5;
    let mut p2 = default_pack(&src, &out2, "7z");
    p2.level = 5;

    let id1 = jm.spawn_pack(p1);
    jm.pause_job(&id1);
    let id2 = jm.spawn_pack(p2);
    assert!(jm.active_count() >= 1, "Expected active/paused/queued jobs before cancel_all");

    jm.cancel_all();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        if jm.active_count() == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(jm.active_count(), 0, "JobManager::cancel_all() left active jobs");
    let snaps = jm.snapshot();
    for jid in [&id1, &id2] {
        let j = snaps.iter().find(|x| &x.id == jid).expect("Job snapshot missing");
        assert_eq!(j.status, JobStatus::Cancelled, "Job {jid} was not Cancelled: {:?}", j.status);
    }

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn asar_deep_nesting_and_overflow_safe() {
    let base = make_temp_dir("asar_hardening");
    let p = base.join("deep.asar");

    // Build ASAR with 140 nested directories (exceeds MAX_ASAR_DEPTH=128)
    let mut json_str = String::from(r#"{"files":{"leaf":{"size":1,"offset":"0"}}}"#);
    for i in 0..140 {
        json_str = format!(r#"{{"files":{{"d{i}":{json_str}}}}}"#);
    }
    let jb = json_str.as_bytes();
    let pad = (4 - (jb.len() % 4)) % 4;
    let hdr_sz = (jb.len() + pad + 8) as u32;
    let mut buf = Vec::new();
    buf.extend_from_slice(&4u32.to_le_bytes());
    buf.extend_from_slice(&hdr_sz.to_le_bytes());
    buf.extend_from_slice(&((jb.len() + pad + 4) as u32).to_le_bytes());
    buf.extend_from_slice(&(jb.len() as u32).to_le_bytes());
    buf.extend_from_slice(jb);
    buf.extend(std::iter::repeat_n(0u8, pad));
    fs::write(&p, &buf).unwrap();

    let err = list_archive(&p, None, "").expect_err("Deeply nested ASAR must return Err, not stack overflow");
    let es = err.to_string();
    assert!(es.contains("depth") || es.contains("recursion"), "Unexpected error: {es}");

    // Build ASAR with u64::MAX offset to verify checked_add bounds check
    let p2 = base.join("overflow.asar");
    let jb2 = br#"{"files":{"evil.bin":{"size":10,"offset":"18446744073709551615"}}}"#;
    let pad2 = (4 - (jb2.len() % 4)) % 4;
    let hdr_sz2 = (jb2.len() + pad2 + 8) as u32;
    let mut buf2 = Vec::new();
    buf2.extend_from_slice(&4u32.to_le_bytes());
    buf2.extend_from_slice(&hdr_sz2.to_le_bytes());
    buf2.extend_from_slice(&((jb2.len() + pad2 + 4) as u32).to_le_bytes());
    buf2.extend_from_slice(&(jb2.len() as u32).to_le_bytes());
    buf2.extend_from_slice(jb2);
    buf2.extend(std::iter::repeat_n(0u8, pad2));
    fs::write(&p2, &buf2).unwrap();

    let res = extract_archive(&default_extract(&p2, &base.join("out_ov")), Arc::new(NoopProgress));
    assert!(res.is_err(), "Overflowing ASAR offset must return Err cleanly");

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn arj_stored_crc32_verification_and_streaming() {
    let base = make_temp_dir("arj_crc");
    let arj_path = base.join("stored.arj");

    fn build_arj_block(hdr_body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&[0x60, 0xEA]);
        out.extend_from_slice(&(hdr_body.len() as u16).to_le_bytes());
        out.extend_from_slice(hdr_body);
        out.extend_from_slice(&crc32fast::hash(hdr_body).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // no extended header
        out
    }

    // Main archive header (30-byte basic + name + comment)
    let mut main_hdr = vec![0u8; 30];
    main_hdr[0] = 30;
    main_hdr.extend_from_slice(b"stored.arj\0\0");

    let payload = b"STORM_ARJ_STREAMING_CRC32_OK_PAYLOAD_1234567890";
    let good_crc = crc32fast::hash(payload);

    let mut file_hdr = vec![0u8; 30];
    file_hdr[0] = 30;
    file_hdr[5] = 0; // method = Stored
    file_hdr[12..16].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    file_hdr[16..20].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    file_hdr[20..24].copy_from_slice(&good_crc.to_le_bytes());
    file_hdr.extend_from_slice(b"hello.txt\0\0");

    let mut arj = Vec::new();
    arj.extend_from_slice(&build_arj_block(&main_hdr));
    arj.extend_from_slice(&build_arj_block(&file_hdr));
    arj.extend_from_slice(payload);
    arj.extend_from_slice(&[0x60, 0xEA, 0x00, 0x00]); // end of archive
    fs::write(&arj_path, &arj).unwrap();

    let ext_ok = base.join("ext_ok");
    extract_archive(&default_extract(&arj_path, &ext_ok), Arc::new(NoopProgress)).unwrap();
    assert_eq!(fs::read(ext_ok.join("hello.txt")).unwrap(), payload);

    // Corrupt 1 byte of payload -> CRC32 verification must fail and delete partial file
    let bad_arj = base.join("corrupt.arj");
    let mut bad = arj.clone();
    let idx = bad.windows(payload.len()).position(|w| w == payload).unwrap();
    bad[idx + 3] ^= 0x55;
    fs::write(&bad_arj, &bad).unwrap();

    let ext_bad = base.join("ext_bad");
    assert!(
        extract_archive(&default_extract(&bad_arj, &ext_bad), Arc::new(NoopProgress)).is_err(),
        "Corrupted ARJ stored entry must fail CRC32 check!"
    );
    assert!(!ext_bad.join("hello.txt").exists(), "Corrupt partial file must be cleaned up");

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn smart_extract_edge_cases() {
    let base = make_temp_dir("smart_ext_edges");

    // 1. Empty entries list creates archive-stem subfolder
    let empty_plan = plan_smart_extract(&base, "empty.zip", &[], true, false);
    assert_eq!(empty_plan.target_dir, base.join("empty"));
    assert!(empty_plan.strip_prefix.is_none());
    assert!(!empty_plan.is_single_file);

    // 2. Single root file extracts directly without wrapper folder
    let single_file_plan = plan_smart_extract(&base, "doc.zip", &["readme.txt".into()], true, false);
    assert_eq!(single_file_plan.target_dir, base);
    assert!(single_file_plan.strip_prefix.is_none());
    assert!(single_file_plan.is_single_file);

    // 3. Single root dir extracts without double nesting foo/foo/
    let single_dir_plan = plan_smart_extract(
        &base,
        "foo.zip",
        &["foo/a.txt".into(), "foo/sub/b.txt".into()],
        true,
        false,
    );
    assert_eq!(single_dir_plan.target_dir, base);
    assert!(single_dir_plan.strip_prefix.is_none());
    assert!(!single_dir_plan.is_single_file);

    let leaf_match_plan = plan_smart_extract(
        &base.join("foo"),
        "foo.zip",
        &["foo/a.txt".into(), "foo/sub/b.txt".into()],
        true,
        false,
    );
    assert_eq!(leaf_match_plan.target_dir, base.join("foo"));
    assert_eq!(leaf_match_plan.strip_prefix.as_deref(), Some("foo"));

    // 4. OS junk entries (__MACOSX/, .DS_Store, Thumbs.db, desktop.ini, ._file) ignored
    assert!(is_os_junk_entry("__MACOSX/"));
    assert!(is_os_junk_entry("__MACOSX/._readme.txt"));
    assert!(is_os_junk_entry(".DS_Store"));
    assert!(is_os_junk_entry("sub/Thumbs.db"));
    assert!(is_os_junk_entry("desktop.ini"));
    assert!(is_os_junk_entry("._file"));
    assert!(!is_os_junk_entry("src/main.rs"));

    let junk_plus_single = plan_smart_extract(
        &base,
        "mac.zip",
        &[
            "__MACOSX/".into(),
            "__MACOSX/._note.txt".into(),
            ".DS_Store".into(),
            "Thumbs.db".into(),
            "desktop.ini".into(),
            "._file".into(),
            "note.txt".into(),
        ],
        true,
        false,
    );
    assert!(junk_plus_single.is_single_file);
    assert_eq!(junk_plus_single.target_dir, base);

    let junk_plus_dir = plan_smart_extract(
        &base,
        "pkg.zip",
        &[
            "__MACOSX/._app".into(),
            ".DS_Store".into(),
            "app/bin.exe".into(),
            "app/cfg.ini".into(),
        ],
        true,
        false,
    );
    assert!(!junk_plus_dir.is_single_file);
    assert_eq!(junk_plus_dir.target_dir, base);

    // 5. Mixed-case roots (Root/a.txt + root/b.txt) treated as single root
    let mixed_plan = plan_smart_extract(
        &base.join("root"),
        "mixed.zip",
        &["Root/a.txt".into(), "root/b.txt".into()],
        true,
        false,
    );
    assert!(!mixed_plan.is_single_file);
    assert_eq!(mixed_plan.target_dir, base.join("root"));
    assert_eq!(mixed_plan.strip_prefix.as_deref(), Some("Root"));
    assert_eq!(strip_entry_root_prefix("Root/a.txt", &mixed_plan.strip_prefix), "a.txt");
    assert_eq!(strip_entry_root_prefix("root/b.txt", &mixed_plan.strip_prefix), "b.txt");

    // 6. force_subfolder=true unwraps matching root dir (--extract-each never makes foo/foo/)
    let each_plan = plan_smart_extract(
        &base,
        "foo.zip",
        &["foo/a.txt".into(), "foo/sub/b.txt".into()],
        false,
        true,
    );
    assert_eq!(each_plan.target_dir, base.join("foo"));
    assert_eq!(each_plan.strip_prefix.as_deref(), Some("foo"));
    assert!(!each_plan.is_single_file);
    assert_eq!(
        detect_redundant_root_prefix(&base.join("foo"), &["foo/a.txt".into(), "foo/sub/b.txt".into()]).as_deref(),
        Some("foo")
    );

    // 7. Collision-safe unique_collision_safe_path (dir (2) / file (2).txt)
    let dir_p = base.join("dir");
    fs::create_dir_all(&dir_p).unwrap();
    assert_eq!(unique_collision_safe_path(&dir_p), base.join("dir (2)"));
    fs::create_dir_all(base.join("dir (2)")).unwrap();
    assert_eq!(unique_collision_safe_path(&dir_p), base.join("dir (3)"));

    let file_p = base.join("file.txt");
    fs::write(&file_p, b"hi").unwrap();
    assert_eq!(unique_collision_safe_path(&file_p), base.join("file (2).txt"));

    // 8. Compound extensions & reserved Windows names
    assert_eq!(strip_archive_extensions("a.tar.zst"), "a");
    assert_eq!(strip_archive_extensions("a.tar.lz4"), "a");
    assert_eq!(strip_archive_extensions("a.tgz"), "a");
    assert_eq!(strip_archive_extensions("a.part01.rar"), "a");
    assert_eq!(strip_archive_extensions("a.part0002.rar"), "a");
    assert_eq!(strip_archive_extensions("a.zip.001"), "a");
    assert_eq!(strip_archive_extensions("a.r00"), "a");
    assert_eq!(strip_archive_extensions("CON.zip"), "_CON");
    assert_eq!(strip_archive_extensions("NUL.tar.gz"), "_NUL");

    // 9. filter_primary_split_volumes deduplication
    let deduped = filter_primary_split_volumes(&[
        base.join("a.part2.rar"),
        base.join("a.part1.rar"),
        base.join("b.zip.002"),
        base.join("b.zip.001"),
        base.join("single.7z"),
    ]);
    assert_eq!(
        deduped,
        vec![
            base.join("a.part1.rar"),
            base.join("b.zip.001"),
            base.join("single.7z"),
        ]
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn ensure_safe_extract_path_blocks_traversal_and_symlinks() {
    let base = make_temp_dir("safe_extract_path");
    let extract_root = base.join("extract");
    let outside = base.join("outside");
    fs::create_dir_all(&extract_root).unwrap();
    fs::create_dir_all(&outside).unwrap();
    let base_canon = fs::canonicalize(&extract_root).unwrap();

    // Valid nested path is contained under base_canon
    let ok_path = ensure_safe_extract_path(&base_canon, "nested/sub/ok.txt").unwrap();
    assert!(ok_path.starts_with(&base_canon));

    // Traversal, absolute, drive-letter, and NUL paths must be rejected
    for bad in [
        "../outside.txt",
        "nested/../../outside.txt",
        "/etc/passwd",
        r"C:\Windows\System32\evil.dll",
        "bad\0name.txt",
    ] {
        assert!(
            ensure_safe_extract_path(&base_canon, bad).is_err(),
            "Expected unsafe entry to be rejected: {bad}"
        );
    }

    // Symlink / reparse point component must be rejected when OS permits creating one
    let link_dir = base_canon.join("link_escape");
    #[cfg(windows)]
    let link_res = std::os::windows::fs::symlink_dir(&outside, &link_dir);
    #[cfg(not(windows))]
    let link_res = std::os::unix::fs::symlink(&outside, &link_dir);
    if link_res.is_ok() {
        assert!(
            ensure_safe_extract_path(&base_canon, "link_escape/pwn.txt").is_err(),
            "Symlink escape must be rejected by ensure_safe_extract_path"
        );
    }

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn split_volume_discovery_from_part2() {
    let base = make_temp_dir("split_from_part2");
    let p1 = base.join("sample.zip.001");
    let p2 = base.join("sample.zip.002");

    let chunk1: Vec<u8> = (0..512usize).map(|i| (i & 0xFF) as u8).collect();
    let chunk2: Vec<u8> = (0..400usize).map(|i| ((i * 3 + 7) & 0xFF) as u8).collect();
    fs::write(&p1, &chunk1).unwrap();
    fs::write(&p2, &chunk2).unwrap();

    assert_eq!(count_volumes(&p2), 2);
    let mut reader = SplitReader::open(&p2).unwrap();
    assert_eq!(reader.volume_count(), 2);
    assert_eq!(reader.total_len(), (chunk1.len() + chunk2.len()) as u64);

    let mut all = Vec::new();
    reader.read_to_end(&mut all).unwrap();
    let mut expected = chunk1.clone();
    expected.extend_from_slice(&chunk2);
    assert_eq!(all, expected);

    // Seek across the 512-byte volume boundary
    reader.seek(SeekFrom::Start(500)).unwrap();
    let mut span = [0u8; 32];
    reader.read_exact(&mut span).unwrap();
    assert_eq!(&span[..], &expected[500..532]);

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn ram_stream_cache_invalidates_on_change() {
    let base = make_temp_dir("ram_cache_inval");
    let src = base.join("src");
    fs::create_dir_all(&src).unwrap();
    let note = src.join("note.txt");
    let arch = base.join("stream.zip");

    let v1 = b"VERSION_ONE_STREAM_PAYLOAD";
    fs::write(&note, v1).unwrap();
    pack_archive(&default_pack(&src, &arch, "zip"), Arc::new(NoopProgress)).unwrap();

    let cache = RamStreamCache::new();
    let e1 = cache.get_or_load(&arch, "note.txt", "", None).unwrap();
    assert_eq!(e1.bytes.as_slice(), v1);

    std::thread::sleep(std::time::Duration::from_millis(25));
    let v2 = b"VERSION_TWO_UPDATED_STREAM_PAYLOAD_LONGER";
    fs::write(&note, v2).unwrap();
    pack_archive(&default_pack(&src, &arch, "zip"), Arc::new(NoopProgress)).unwrap();

    let e2 = cache.get_or_load(&arch, "note.txt", "", None).unwrap();
    assert_eq!(e2.bytes.as_slice(), v2);

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn headless_cli_and_silent_shell_roundtrip() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_storm_archivator"));
    assert!(bin.exists(), "Binary missing: {}", bin.display());

    let base = make_temp_dir("headless_cli");
    let src = base.join("src");
    fs::create_dir_all(src.join("sub")).unwrap();
    let f1 = src.join("hello.txt");
    let f2 = src.join("sub/info.json");
    fs::write(&f1, "STORM HEADLESS CLI TEST PAYLOAD\n".repeat(40)).unwrap();
    fs::write(&f2, r#"{"ok":true,"mode":"headless"}"#.repeat(20)).unwrap();
    let exp_f1 = sha256_file(&f1);
    let exp_f2 = sha256_file(&f2);

    let cli_zip = base.join("cli_bundle.zip");

    // 1. --cli-pack
    let pack_out = silent_command(&bin)
        .args([
            "--cli-pack",
            "zip",
            "turbo",
            "3",
            cli_zip.to_str().unwrap(),
            src.to_str().unwrap(),
        ])
        .env("STORM_BYPASS_SINGLE_INSTANCE", "1")
        .env("STORM_QA_SILENT_BG", "1")
        .output()
        .unwrap();
    assert!(
        pack_out.status.success(),
        "--cli-pack failed: {}",
        String::from_utf8_lossy(&pack_out.stderr)
    );
    assert!(cli_zip.exists());

    // 2. --cli-list
    let list_out = silent_command(&bin)
        .args(["--cli-list", cli_zip.to_str().unwrap()])
        .env("STORM_BYPASS_SINGLE_INSTANCE", "1")
        .env("STORM_QA_SILENT_BG", "1")
        .output()
        .unwrap();
    assert!(list_out.status.success());
    let list_stdout = String::from_utf8_lossy(&list_out.stdout);
    assert!(list_stdout.contains("hello.txt"), "Unexpected --cli-list output: {list_stdout}");

    // 3. --cli-test
    let test_out = silent_command(&bin)
        .args(["--cli-test", cli_zip.to_str().unwrap()])
        .env("STORM_BYPASS_SINGLE_INSTANCE", "1")
        .env("STORM_QA_SILENT_BG", "1")
        .output()
        .unwrap();
    assert!(test_out.status.success());
    let test_stdout = String::from_utf8_lossy(&test_out.stdout);
    assert!(test_stdout.contains("\"ok\":true"), "Unexpected --cli-test output: {test_stdout}");

    // 4. --cli-extract
    let ext_cli = base.join("ext_cli");
    let ext_out = silent_command(&bin)
        .args(["--cli-extract", "turbo", cli_zip.to_str().unwrap(), ext_cli.to_str().unwrap()])
        .env("STORM_BYPASS_SINGLE_INSTANCE", "1")
        .env("STORM_QA_SILENT_BG", "1")
        .output()
        .unwrap();
    assert!(
        ext_out.status.success(),
        "--cli-extract failed: {}",
        String::from_utf8_lossy(&ext_out.stderr)
    );
    assert_eq!(sha256_file(&ext_cli.join("hello.txt")), exp_f1);
    assert_eq!(sha256_file(&ext_cli.join("sub/info.json")), exp_f2);

    // 5. Silent background --extract-smart (zero double-nesting + collision-safe naming)
    let smart_dir = base.join("smart_case");
    let foo_src = base.join("foo_src");
    fs::create_dir_all(foo_src.join("foo/sub")).unwrap();
    fs::write(foo_src.join("foo/inner.txt"), b"SMART_INNER").unwrap();
    fs::write(foo_src.join("foo/sub/deep.txt"), b"SMART_DEEP").unwrap();
    fs::create_dir_all(&smart_dir).unwrap();
    let foo_zip = smart_dir.join("foo.zip");
    pack_archive(&default_pack(&foo_src, &foo_zip, "zip"), Arc::new(NoopProgress)).unwrap();

    let st_smart_1 = silent_command(&bin)
        .args(["--extract-smart", foo_zip.to_str().unwrap()])
        .env("STORM_BYPASS_SINGLE_INSTANCE", "1")
        .env("STORM_QA_SILENT_BG", "1")
        .env("STORM_NO_SHELL_COALESCE", "1")
        .status()
        .unwrap();
    assert!(st_smart_1.success(), "--extract-smart run 1 failed");
    assert!(smart_dir.join("foo/inner.txt").exists());
    assert!(smart_dir.join("foo/sub/deep.txt").exists());
    assert!(!smart_dir.join("foo/foo").exists(), "--extract-smart caused double nesting!");

    let st_smart_2 = silent_command(&bin)
        .args(["--extract-smart", foo_zip.to_str().unwrap()])
        .env("STORM_BYPASS_SINGLE_INSTANCE", "1")
        .env("STORM_QA_SILENT_BG", "1")
        .env("STORM_NO_SHELL_COALESCE", "1")
        .status()
        .unwrap();
    assert!(st_smart_2.success(), "--extract-smart run 2 failed");
    assert!(smart_dir.join("foo (2)/inner.txt").exists(), "Collision-safe foo (2) missing!");

    // 6. Silent background --extract-each (zero double-nesting + collision-safe naming)
    let each_dir = base.join("each_case");
    let bar_src = base.join("bar_src");
    fs::create_dir_all(bar_src.join("bar")).unwrap();
    fs::write(bar_src.join("bar/item.txt"), b"EACH_ITEM").unwrap();
    fs::create_dir_all(&each_dir).unwrap();
    let bar_zip = each_dir.join("bar.zip");
    pack_archive(&default_pack(&bar_src, &bar_zip, "zip"), Arc::new(NoopProgress)).unwrap();

    let st_each_1 = silent_command(&bin)
        .args(["--extract-each", bar_zip.to_str().unwrap()])
        .env("STORM_BYPASS_SINGLE_INSTANCE", "1")
        .env("STORM_QA_SILENT_BG", "1")
        .env("STORM_NO_SHELL_COALESCE", "1")
        .status()
        .unwrap();
    assert!(st_each_1.success(), "--extract-each run 1 failed");
    assert!(each_dir.join("bar/item.txt").exists());
    assert!(!each_dir.join("bar/bar").exists(), "--extract-each caused double nesting!");

    let st_each_2 = silent_command(&bin)
        .args(["--extract-each", bar_zip.to_str().unwrap()])
        .env("STORM_BYPASS_SINGLE_INSTANCE", "1")
        .env("STORM_QA_SILENT_BG", "1")
        .env("STORM_NO_SHELL_COALESCE", "1")
        .status()
        .unwrap();
    assert!(st_each_2.success(), "--extract-each run 2 failed");
    assert!(each_dir.join("bar (2)").is_dir(), "Collision-safe bar (2) missing!");

    // 7. Headless --startup-smoke-test (DEF-018 / DEF-019)
    let smoke_out = silent_command(&bin)
        .args(["--startup-smoke-test"])
        .env("STORM_BYPASS_SINGLE_INSTANCE", "1")
        .env("STORM_QA_SILENT_BG", "1")
        .output()
        .unwrap();
    assert!(
        smoke_out.status.success(),
        "--startup-smoke-test failed: {}",
        String::from_utf8_lossy(&smoke_out.stderr)
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn window_geometry_clamping_prevents_offscreen_and_oversized_clip() {
    // 1. Oversized 1920x1032 at (893, 847) on a 1920x1032 work area clamps cleanly to (0, 0, 1920, 1032)
    assert_eq!(
        clamp_rect_to_work_area(Some(893), Some(847), 1920, 1032, 0, 0, 1920, 1032),
        (0, 0, 1920, 1032)
    );

    // 2. Off-screen / straddling (3200, 1800) 1400x860 on (0, 0, 3840, 2112) clamps to (2440, 1252, 1400, 860)
    assert_eq!(
        clamp_rect_to_work_area(Some(3200), Some(1800), 1400, 860, 0, 0, 3840, 2112),
        (2440, 1252, 1400, 860)
    );

    // 3. Negative monitor coords (-1920, 0, 0, 1032) with None pos centers cleanly inside Monitor 3
    assert_eq!(
        clamp_rect_to_work_area(None, None, 1400, 860, -1920, 0, 0, 1032),
        (-1660, 86, 1400, 860)
    );

    // 4. Minimum size clamp (300x300 -> 420x500, <= 500px for Win11 Snap Layouts DEF-015)
    assert_eq!(
        clamp_rect_to_work_area(Some(100), Some(100), 300, 300, 0, 0, 1920, 1032),
        (100, 100, 420, 500)
    );

    // 5. Placement guard rejects maximized or full-work-area sizes (within 2px)
    assert!(!should_persist_normal_bounds(true, 1400, 860, 1920, 1032));
    assert!(!should_persist_normal_bounds(false, 1920, 1032, 1920, 1032));
    assert!(!should_persist_normal_bounds(false, 1918, 1030, 1920, 1032));
    assert!(!should_persist_normal_bounds(false, 300, 300, 1920, 1032));
    assert!(should_persist_normal_bounds(false, 1400, 860, 1920, 1032));

    // 6. Theme background RGBA matches STORM HYPERION 2026 tokens
    assert_eq!(theme_bg_rgba("day"), (248, 250, 253, 255));
    assert_eq!(theme_bg_rgba("midnight"), (10, 9, 28, 255));
    assert_eq!(theme_bg_rgba("cyberpunk_2077"), (8, 7, 12, 255));
}

#[test]
fn law69_def015_def016_def018_desktop_invariants() {
    let main_rs = include_str!("../src/main.rs");

    // Law 69 & DEF-015: IPC handler + native Snap Layouts overlay + min_inner_size <= 500.0
    assert!(
        main_rs.contains("with_ipc_handler"),
        "Law 69 requires with_ipc_handler in src/main.rs"
    );
    assert!(
        main_rs.contains("STORM_SNAP_MAX_OVERLAY"),
        "DEF-015 requires STORM_SNAP_MAX_OVERLAY in src/main.rs"
    );
    assert!(
        main_rs.contains("HTMAXBUTTON"),
        "DEF-015 requires HTMAXBUTTON in src/main.rs"
    );
    assert!(
        main_rs.contains("SYNCING_WEBVIEW"),
        "DEF-016/DEF-019 requires SYNCING_WEBVIEW re-entrancy guard in src/main.rs"
    );
    assert!(
        main_rs.contains("--startup-smoke-test"),
        "DEF-018/DEF-019 requires --startup-smoke-test in src/main.rs"
    );

    let min_line = main_rs
        .lines()
        .find(|l| l.contains("with_min_inner_size"))
        .expect("with_min_inner_size missing in src/main.rs");
    let nums: Vec<f64> = min_line
        .split(|c: char| !c.is_ascii_digit() && c != '.')
        .filter(|s| !s.is_empty() && s.contains('.'))
        .filter_map(|s| s.parse::<f64>().ok())
        .collect();
    assert!(
        nums.len() >= 2 && nums[0] <= 500.0 && nums[1] <= 500.0,
        "DEF-015 requires min_inner_size <= 500x500, found line: {min_line}"
    );

    // DEF-019: EVERY WindowEvent::Resized arm must NEVER call sync_webview_to_client_rect / SendMessageW(WM_SIZE) / SWP_FRAMECHANGED
    let mut checked_arms = 0usize;
    let mut scan = 0usize;
    while let Some(rel) = main_rs[scan..].find("WindowEvent::Resized") {
        let abs = scan + rel;
        let tail = &main_rs[abs..];
        if let Some(arrow) = tail.find("=>") {
            if arrow < 260 {
                if let Some(open_rel) = tail[arrow..].find('{') {
                    if open_rel < 40 {
                        let start = abs + arrow + open_rel;
                        let bytes = main_rs.as_bytes();
                        let mut depth = 0i32;
                        let mut end = start;
                        for (off, &b) in bytes[start..].iter().enumerate() {
                            if b == b'{' {
                                depth += 1;
                            } else if b == b'}' {
                                depth -= 1;
                                if depth == 0 {
                                    end = start + off;
                                    break;
                                }
                            }
                        }
                        let resized_arm = &main_rs[start..=end];
                        checked_arms += 1;
                        for forbidden in [
                            "sync_webview_to_client_rect",
                            "SendMessageW",
                            "WM_SIZE",
                            "SWP_FRAMECHANGED",
                        ] {
                            assert!(
                                !resized_arm.contains(forbidden),
                                "DEF-019 violation: WindowEvent::Resized arm must not contain {forbidden}:\n{resized_arm}"
                            );
                        }
                    }
                }
            }
        }
        scan = abs + "WindowEvent::Resized".len();
    }
    assert!(checked_arms >= 1, "Expected at least one WindowEvent::Resized arm in src/main.rs");
}
