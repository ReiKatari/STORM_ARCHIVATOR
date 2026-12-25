use std::path::{Component, Path, PathBuf};

/// Sanitize an archive entry path to prevent Zip-Slip / path traversal attacks.
/// Strips drive letters, root prefixes, leading slashes, and `..` segments.
pub fn sanitize_entry_path(raw: &str) -> Option<PathBuf> {
    let normalized = raw.replace('\\', "/");
    let trimmed = normalized.trim_start_matches('/');
    if trimmed.is_empty() {
        return None;
    }

    // Reject Windows drive prefix like "C:/..."
    let bytes = trimmed.as_bytes();
    let without_drive = if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        trimmed[2..].trim_start_matches('/')
    } else {
        trimmed
    };

    let mut out = PathBuf::new();
    for comp in Path::new(without_drive).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                let cleaned = sanitize_windows_segment(&s);
                if !cleaned.is_empty() && cleaned != "." && cleaned != ".." {
                    out.push(cleaned);
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                // Skip unsafe traversal segments rather than escaping target dir
            }
        }
    }

    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Replace forbidden Windows filename characters and trailing dots/spaces in a single path segment.
fn sanitize_windows_segment(seg: &str) -> String {
    let mut s: String = seg
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\0'..='\x1f' => '_',
            other => other,
        })
        .collect();
    while s.ends_with(' ') || s.ends_with('.') {
        if s == "." || s == ".." {
            return String::new();
        }
        s.pop();
    }
    if s.is_empty() {
        return String::new();
    }
    // Guard reserved DOS device names (CON, PRN, AUX, NUL, COM1-9, LPT1-9)
    let stem = s.split('.').next().unwrap_or(&s).to_ascii_uppercase();
    let is_reserved = matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if is_reserved {
        s.insert(0, '_');
    }
    s
}

/// Normalize entry path for storage inside archives using forward slashes.
pub fn normalize_archive_name(raw: &str) -> String {
    let s = raw.replace('\\', "/");
    let parts: Vec<&str> = s
        .split('/')
        .filter(|p| !p.is_empty() && *p != "." && *p != "..")
        .collect();
    parts.join("/")
}

/// Join base extraction directory with sanitized relative entry path and ensure containment.
pub fn safe_join_extract(base: &Path, entry_name: &str) -> Option<PathBuf> {
    let rel = sanitize_entry_path(entry_name)?;
    Some(base.join(rel))
}

/// Determine Smart Extract target directory:
/// If archive contains strictly 1 top-level root entry (a folder or file), extract directly into `dest`.
/// Otherwise create a `<archive_stem>` subfolder inside `dest`.
pub fn smart_extract_target(archive_path: &Path, dest_dir: &Path, entries: &[String]) -> PathBuf {
    let mut roots = std::collections::HashSet::<String>::new();
    for name in entries {
        let norm = normalize_archive_name(name);
        if norm.is_empty() {
            continue;
        }
        let first = norm.split('/').next().unwrap_or("");
        if !first.is_empty() {
            roots.insert(first.to_ascii_lowercase());
            if roots.len() > 1 {
                break;
            }
        }
    }
    if roots.len() <= 1 {
        dest_dir.to_path_buf()
    } else {
        let stem = strip_archive_extensions(
            archive_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("archive"),
        );
        dest_dir.join(stem)
    }
}

/// Strip compound archive extensions such as `.tar.zst`, `.tar.gz`, `.part1.rar`, `.zip.001`.
pub fn strip_archive_extensions(file_name: &str) -> String {
    let lower = file_name.to_ascii_lowercase();
    let compounds = [
        ".tar.zst", ".tar.zstd", ".tar.gz", ".tar.gzip", ".tar.xz", ".tar.bz2", ".tar.bzip2",
        ".tar.lz4", ".tar.br", ".tar.lzma", ".tar.lz", ".tar.sz", ".tar.snappy", ".tar.z",
        ".part1.rar", ".part01.rar", ".part001.rar", ".zip.001", ".7z.001", ".tar.001",
    ];
    for c in compounds {
        if lower.ends_with(c) {
            let keep = file_name.len().saturating_sub(c.len());
            let res = file_name[..keep].trim();
            return if res.is_empty() { "archive".to_string() } else { res.to_string() };
        }
    }
    if let Some(dot) = file_name.rfind('.') {
        if dot > 0 {
            let res = file_name[..dot].trim();
            if !res.is_empty() {
                return res.to_string();
            }
        }
    }
    format!("{file_name}_extracted")
}

/// Build an exclusion matcher supporting simple glob patterns (`*.tmp`, `node_modules/`, `.git`).
pub fn is_excluded(rel_path: &str, patterns: &[String]) -> bool {
    if patterns.is_empty() {
        return false;
    }
    let norm = rel_path.replace('\\', "/").to_ascii_lowercase();
    let file_name = norm.rsplit('/').next().unwrap_or(&norm);
    for raw in patterns {
        let p = raw.trim().replace('\\', "/").to_ascii_lowercase();
        if p.is_empty() {
            continue;
        }
        let dir_only = p.ends_with('/');
        let core = p.trim_matches('/');
        if core.is_empty() {
            continue;
        }
        if !core.contains('*') && !core.contains('?') {
            if dir_only {
                if norm.split('/').any(|seg| seg == core) {
                    return true;
                }
            } else if norm == core
                || file_name == core
                || norm.split('/').any(|seg| seg == core)
            {
                return true;
            }
            continue;
        }
        if wildcard_match(core, file_name) || wildcard_match(core, &norm) {
            return true;
        }
    }
    false
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p = pattern.as_bytes();
    let t = text.as_bytes();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

/// Detect and decode legacy archive filename bytes (UTF-8, CP866 Russian DOS, Win1251, Shift-JIS, GBK, EUC-KR).
pub fn decode_filename_bytes(raw: &[u8], utf8_flag: bool, override_encoding: Option<&str>) -> String {
    if let Some(enc_name) = override_encoding {
        let lower = enc_name.trim().to_ascii_lowercase();
        if lower != "auto" && !lower.is_empty() {
            if lower == "utf-8" || lower == "utf8" {
                return String::from_utf8_lossy(raw).into_owned();
            }
            if let Some(enc) = encoding_rs::Encoding::for_label(lower.as_bytes()) {
                let (cow, _, _) = enc.decode(raw);
                return cow.into_owned();
            }
        }
    }
    if utf8_flag {
        return String::from_utf8_lossy(raw).into_owned();
    }
    if raw.is_ascii() {
        return String::from_utf8_lossy(raw).into_owned();
    }
    if let Ok(s) = std::str::from_utf8(raw) {
        return s.to_string();
    }
    // Check if CP866 looks like plausible Russian Cyrillic (common in Windows/DOS ZIPs)
    let (cp866_str, _, _) = encoding_rs::IBM866.decode(raw);
    let cyr_score = count_plausible_cyrillic(&cp866_str);
    let (w1251_str, _, _) = encoding_rs::WINDOWS_1251.decode(raw);
    let w1251_score = count_plausible_cyrillic(&w1251_str);

    // Let chardetng vote for CJK/other legacy encodings
    let mut det = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
    det.feed(raw, true);
    let guessed = det.guess(None, chardetng::Utf8Detection::Allow);
    let (guessed_str, _, bad) = guessed.decode(raw);

    if cyr_score >= w1251_score && cyr_score > 0 && is_mostly_cp866_bytes(raw) {
        cp866_str.into_owned()
    } else if w1251_score > cyr_score && w1251_score > 0 {
        w1251_str.into_owned()
    } else if !bad {
        guessed_str.into_owned()
    } else if cyr_score > 0 {
        cp866_str.into_owned()
    } else {
        guessed_str.into_owned()
    }
}

fn count_plausible_cyrillic(s: &str) -> usize {
    let mut score = 0usize;
    for c in s.chars() {
        if ('\u{0410}'..='\u{044F}').contains(&c) || c == 'Ё' || c == 'ё' {
            score += 2;
        } else if ('\u{2500}'..='\u{259F}').contains(&c) {
            // Box-drawing chars strongly signal wrong CP866 decoding
            return 0;
        }
    }
    score
}

fn is_mostly_cp866_bytes(raw: &[u8]) -> bool {
    let mut non_ascii = 0usize;
    let mut in_cp866_cyr = 0usize;
    for &b in raw {
        if b >= 0x80 {
            non_ascii += 1;
            if (0x80..=0xAF).contains(&b) || (0xE0..=0xF1).contains(&b) {
                in_cp866_cyr += 1;
            }
        }
    }
    non_ascii > 0 && in_cp866_cyr * 4 >= non_ascii * 3
}
