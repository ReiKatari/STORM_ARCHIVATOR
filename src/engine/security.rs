use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Return true if an archive entry is OS metadata junk (`__MACOSX/`, `.DS_Store`,
/// `Thumbs.db`, `desktop.ini`, or AppleDouble `._*` basenames), case-insensitively.
pub fn is_os_junk_entry(raw: &str) -> bool {
    let norm = raw.replace('\\', "/");
    let trimmed = norm.trim_matches('/');
    if trimmed.is_empty() {
        return false;
    }
    if trimmed
        .split('/')
        .any(|seg| seg.eq_ignore_ascii_case("__MACOSX"))
    {
        return true;
    }
    let base = trimmed.rsplit('/').next().unwrap_or("");
    base.eq_ignore_ascii_case(".DS_Store")
        || base.eq_ignore_ascii_case("Thumbs.db")
        || base.eq_ignore_ascii_case("desktop.ini")
        || base.starts_with("._")
}

/// Sanitize an archive entry path to prevent Zip-Slip / path traversal attacks.
/// Rejects `..`, root dirs, drive prefixes, NUL bytes, and empty segments outright.
pub fn sanitize_entry_path(raw: &str) -> Option<PathBuf> {
    if raw.contains('\0') {
        return None;
    }
    let normalized = raw.replace('\\', "/");
    if normalized.is_empty() || normalized.starts_with('/') {
        return None;
    }

    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return None;
    }

    let mut out = PathBuf::new();
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                let cleaned = sanitize_windows_segment(&s);
                if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
                    return None;
                }
                out.push(cleaned);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return None;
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

#[cfg(target_os = "windows")]
fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

#[cfg(not(target_os = "windows"))]
fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

/// Validate `rel_entry`, verify no intermediate or target path component is a symlink or
/// Windows reparse point, and verify canonical parent containment under `base_canon`.
pub fn ensure_safe_extract_path(base_canon: &Path, rel_entry: &str) -> Result<PathBuf, String> {
    let rel = sanitize_entry_path(rel_entry)
        .ok_or_else(|| format!("Unsafe archive entry path rejected: {rel_entry}"))?;
    let canon_root = fs::canonicalize(base_canon).unwrap_or_else(|_| base_canon.to_path_buf());
    if let Ok(root_meta) = fs::symlink_metadata(&canon_root) {
        if is_reparse_or_symlink(&root_meta) {
            return Err(format!("Extraction root is a symlink/reparse point: {}", canon_root.display()));
        }
    }

    let mut cur = base_canon.to_path_buf();
    for comp in rel.components() {
        cur.push(comp);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if is_reparse_or_symlink(&meta) {
                    return Err(format!("Symlink/reparse point rejected at: {}", cur.display()));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(format!("Failed checking path metadata for {}: {e}", cur.display()));
            }
        }
    }

    // Verify the deepest existing ancestor resolves inside `canon_root`.
    let mut probe = cur.as_path();
    while let Some(parent) = probe.parent() {
        if parent.exists() {
            let parent_canon = fs::canonicalize(parent)
                .map_err(|e| format!("Failed to canonicalize {}: {e}", parent.display()))?;
            if !parent_canon.starts_with(&canon_root) {
                return Err(format!("Path escapes extraction root: {rel_entry}"));
            }
            break;
        }
        probe = parent;
    }

    Ok(cur)
}

#[derive(Debug, Clone)]
pub struct SmartExtractPlan {
    pub target_dir: PathBuf,
    pub strip_prefix: Option<String>,
    pub is_single_file: bool,
}

fn analyze_archive_roots(entries: &[String]) -> (usize, HashMap<String, String>, bool) {
    let mut non_junk_count = 0usize;
    let mut roots: HashMap<String, String> = HashMap::new();
    let mut any_nested = false;

    for raw in entries {
        if is_os_junk_entry(raw) {
            continue;
        }
        let norm = normalize_archive_name(raw);
        if norm.is_empty() {
            continue;
        }
        non_junk_count += 1;
        if raw.ends_with('/') || raw.ends_with('\\') || norm.contains('/') {
            any_nested = true;
        }
        if let Some(first) = norm.split('/').next() {
            if !first.is_empty() {
                roots
                    .entry(first.to_lowercase())
                    .or_insert_with(|| first.to_string());
            }
        }
    }

    (non_junk_count, roots, any_nested)
}

/// Plan Smart Extract destination, root-unwrapping prefix, and collision avoidance.
pub fn plan_smart_extract(
    base_dest: &Path,
    archive_name: &str,
    entries: &[String],
    overwrite: bool,
    force_subfolder: bool,
) -> SmartExtractPlan {
    let (non_junk_count, roots, any_nested) = analyze_archive_roots(entries);
    let stem_raw = strip_archive_extensions(archive_name);
    let stem = if stem_raw.is_empty() {
        "archive".to_string()
    } else {
        stem_raw
    };

    let is_single_file = non_junk_count == 1 && roots.len() == 1 && !any_nested;
    let single_root_dir = if !is_single_file && roots.len() == 1 {
        roots.into_values().next()
    } else {
        None
    };

    if force_subfolder {
        let raw_dir = base_dest.join(&stem);
        let target_dir = if overwrite {
            raw_dir
        } else {
            unique_collision_safe_path(&raw_dir)
        };
        let strip_prefix = single_root_dir;
        return SmartExtractPlan {
            target_dir,
            strip_prefix,
            is_single_file: false,
        };
    }

    if non_junk_count == 0 {
        let raw_dir = base_dest.join(&stem);
        let target_dir = if overwrite {
            raw_dir
        } else {
            unique_collision_safe_path(&raw_dir)
        };
        return SmartExtractPlan {
            target_dir,
            strip_prefix: None,
            is_single_file: false,
        };
    }

    if is_single_file {
        return SmartExtractPlan {
            target_dir: base_dest.to_path_buf(),
            strip_prefix: None,
            is_single_file: true,
        };
    }

    if let Some(root) = single_root_dir {
        let base_leaf_matches = base_dest
            .file_name()
            .and_then(|n| n.to_str())
            .map(|leaf| leaf.eq_ignore_ascii_case(&root) || leaf.to_lowercase() == root.to_lowercase())
            .unwrap_or(false);
        if base_leaf_matches {
            return SmartExtractPlan {
                target_dir: base_dest.to_path_buf(),
                strip_prefix: Some(root),
                is_single_file: false,
            };
        }
        let candidate = base_dest.join(&root);
        if !overwrite && candidate.exists() {
            return SmartExtractPlan {
                target_dir: unique_collision_safe_path(&candidate),
                strip_prefix: Some(root),
                is_single_file: false,
            };
        }
        return SmartExtractPlan {
            target_dir: base_dest.to_path_buf(),
            strip_prefix: None,
            is_single_file: false,
        };
    }

    let raw_dir = base_dest.join(&stem);
    let target_dir = if overwrite {
        raw_dir
    } else {
        unique_collision_safe_path(&raw_dir)
    };
    SmartExtractPlan {
        target_dir,
        strip_prefix: None,
        is_single_file: false,
    }
}

/// When `smart_extract` is false (`--extract-to-folder`), unwrap a single top-level directory
/// if it matches `base_dest`'s leaf name (case-insensitively) to avoid `<stem>/<stem>/`.
pub fn detect_redundant_root_prefix(base_dest: &Path, entries: &[String]) -> Option<String> {
    let leaf = base_dest.file_name().and_then(|n| n.to_str())?;
    let leaf_lower = leaf.to_lowercase();
    let (non_junk_count, roots, any_nested) = analyze_archive_roots(entries);
    if non_junk_count == 0 || roots.len() != 1 || !any_nested {
        return None;
    }
    let (root_lower, root_orig) = roots.into_iter().next()?;
    if root_lower == leaf_lower {
        Some(root_orig)
    } else {
        None
    }
}

/// Strip a matching leading root directory from `entry` case-insensitively.
pub fn strip_entry_root_prefix<'a>(entry: &'a str, prefix: &Option<String>) -> &'a str {
    let trimmed = entry.trim_start_matches(['/', '\\']);
    let Some(pref) = prefix.as_deref() else {
        return trimmed;
    };
    if pref.is_empty() {
        return trimmed;
    }
    if let Some(idx) = trimmed.find(['/', '\\']) {
        let first = &trimmed[..idx];
        if first.eq_ignore_ascii_case(pref) || first.to_lowercase() == pref.to_lowercase() {
            return trimmed[idx + 1..].trim_start_matches(['/', '\\']);
        }
    } else if trimmed.eq_ignore_ascii_case(pref) || trimmed.to_lowercase() == pref.to_lowercase() {
        return "";
    }
    trimmed
}

/// Return a collision-safe path: if `path` exists on disk, append ` (2)`, ` (3)`, ...
/// preserving extension for files or appending to folder name for directories.
pub fn unique_collision_safe_path(path: &Path) -> PathBuf {
    if fs::symlink_metadata(path).is_err() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let is_dir = path.is_dir();
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("output");

    let (stem, ext) = if is_dir {
        (file_name.to_string(), None)
    } else if let (Some(s), Some(e)) = (
        path.file_stem().and_then(|s| s.to_str()),
        path.extension().and_then(|e| e.to_str()),
    ) {
        if !s.is_empty() && file_name != format!(".{e}") {
            (s.to_string(), Some(e.to_string()))
        } else {
            (file_name.to_string(), None)
        }
    } else {
        (file_name.to_string(), None)
    };

    for idx in 2..=100_000usize {
        let cand_name = match &ext {
            Some(e) => format!("{stem} ({idx}).{e}"),
            None => format!("{stem} ({idx})"),
        };
        let cand = parent.join(cand_name);
        if fs::symlink_metadata(&cand).is_err() {
            return cand;
        }
    }
    path.to_path_buf()
}

/// Determine Smart Extract target directory:
/// If archive contains strictly 1 top-level root entry (a folder or file), extract directly into `dest`.
/// Otherwise create a `<archive_stem>` subfolder inside `dest`.
pub fn smart_extract_target(archive_path: &Path, dest_dir: &Path, entries: &[String]) -> PathBuf {
    let archive_name = archive_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("archive");
    plan_smart_extract(dest_dir, archive_name, entries, true, false).target_dir
}

fn strip_part_rar_suffix(name: &str) -> Option<(&str, u32)> {
    let lower = name.to_ascii_lowercase();
    let prefix = lower.strip_suffix(".rar")?;
    let dot_part = prefix.rfind(".part")?;
    let digits = &prefix[dot_part + 5..];
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let idx = digits.parse::<u32>().ok()?;
    Some((&name[..dot_part], idx))
}

fn strip_rz_split_suffix(name: &str) -> Option<(&str, char, u32)> {
    let dot = name.rfind('.')?;
    let ext = &name[dot + 1..];
    let mut chars = ext.chars();
    let kind = chars.next()?.to_ascii_lowercase();
    if kind != 'r' && kind != 'z' {
        return None;
    }
    let rest = &ext[1..];
    if rest.len() < 2 || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let idx = rest.parse::<u32>().ok()?;
    Some((&name[..dot], kind, idx))
}

fn strip_numeric_split_suffix(name: &str) -> Option<(&str, u32)> {
    let dot = name.rfind('.')?;
    let ext = &name[dot + 1..];
    if ext.len() != 3 || !ext.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let idx = ext.parse::<u32>().ok()?;
    if (1..=999).contains(&idx) {
        Some((&name[..dot], idx))
    } else {
        None
    }
}

fn strip_known_archive_suffix(name: &str) -> Option<&str> {
    let lower = name.to_ascii_lowercase();
    let compounds = [
        ".tar.zstd", ".tar.zst", ".tar.gzip", ".tar.gz", ".tar.xz", ".tar.bzip2", ".tar.bz2",
        ".tar.lz4", ".tar.lzma", ".tar.br", ".tar.snappy", ".tar.lz", ".tar.sz", ".tar.z",
        ".tgz", ".tbz2", ".tbz", ".txz", ".tzst", ".tlz4", ".tlz", ".tbr", ".taz",
    ];
    for c in compounds {
        if lower.ends_with(c) {
            return Some(&name[..name.len() - c.len()]);
        }
    }
    let singles = [
        ".zip", ".7z", ".rar", ".tar", ".gz", ".gzip", ".zst", ".zstd", ".xz", ".bz2", ".bzip2",
        ".lz4", ".lzma", ".br", ".brotli", ".sz", ".snappy", ".lz", ".z", ".iso", ".cab", ".cpio",
        ".ar", ".deb", ".udeb", ".rpm", ".lzh", ".lha", ".arj", ".xar", ".asar", ".pak", ".vpk",
        ".wad", ".bsa", ".ba2", ".phar", ".wim", ".esd", ".swm", ".chm", ".dmg", ".squashfs",
        ".zpaq", ".arc", ".arch", ".sfx", ".jar", ".apk", ".zipx",
    ];
    for s in singles {
        if lower.ends_with(s) && name.len() > s.len() {
            return Some(&name[..name.len() - s.len()]);
        }
    }
    None
}

/// Return true if `path` uses `.part<digits>.rar` or `.r<2+ digits>` split naming.
pub fn is_rar_part_filename(path: &Path) -> bool {
    let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    strip_part_rar_suffix(fname).is_some()
        || matches!(strip_rz_split_suffix(fname), Some((_, 'r', _)))
}

/// Parse split-volume group base key and 0/1-based volume index.
pub fn split_volume_base_and_index(path: &Path) -> Option<(String, u32)> {
    let fname = path.file_name().and_then(|n| n.to_str())?;
    let parent_prefix = path
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/").to_lowercase())
        .unwrap_or_default();

    if let Some((stem, idx)) = strip_part_rar_suffix(fname) {
        return Some((format!("{parent_prefix}/{}::rar_part", stem.to_lowercase()), idx));
    }
    if let Some((stem, kind, idx)) = strip_rz_split_suffix(fname) {
        let tag = if kind == 'r' { "rar_old" } else { "zip_split" };
        let norm_idx = if kind == 'r' { idx.saturating_add(1) } else { idx };
        return Some((format!("{parent_prefix}/{}::{tag}", stem.to_lowercase()), norm_idx));
    }
    if let Some((stem, idx)) = strip_numeric_split_suffix(fname) {
        return Some((format!("{parent_prefix}/{}::num", stem.to_lowercase()), idx));
    }
    let lower = fname.to_ascii_lowercase();
    if let Some(stem) = lower.strip_suffix(".rar") {
        let base_no_ext = path.with_extension("");
        let has_r00 = PathBuf::from(format!("{}.r00", base_no_ext.display())).exists()
            || PathBuf::from(format!("{}.R00", base_no_ext.display())).exists();
        if has_r00 {
            return Some((format!("{parent_prefix}/{stem}::rar_old"), 0));
        }
    } else if let Some(stem) = lower.strip_suffix(".zip") {
        let base_no_ext = path.with_extension("");
        let has_z01 = PathBuf::from(format!("{}.z01", base_no_ext.display())).exists()
            || PathBuf::from(format!("{}.Z01", base_no_ext.display())).exists();
        if has_z01 {
            return Some((format!("{parent_prefix}/{stem}::zip_split"), 0));
        }
    }
    None
}

/// Deduplicate multi-selected split volumes keeping only the primary/lowest volume per group
/// while preserving selection order.
pub fn filter_primary_split_volumes(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut has_old_rar_sib = std::collections::HashSet::<String>::new();
    let mut has_zip_sib = std::collections::HashSet::<String>::new();
    for p in paths {
        let Some(fname) = p.file_name().and_then(|n| n.to_str()) else { continue };
        let parent_prefix = p
            .parent()
            .map(|x| x.to_string_lossy().replace('\\', "/").to_lowercase())
            .unwrap_or_default();
        if let Some((stem, kind, _)) = strip_rz_split_suffix(fname) {
            let key = format!("{parent_prefix}/{}", stem.to_lowercase());
            if kind == 'r' {
                has_old_rar_sib.insert(key);
            } else {
                has_zip_sib.insert(key);
            }
        }
    }

    let classify = |p: &Path| -> Option<(String, u32)> {
        if let Some(res) = split_volume_base_and_index(p) {
            return Some(res);
        }
        let fname = p.file_name().and_then(|n| n.to_str())?;
        let lower = fname.to_ascii_lowercase();
        let parent_prefix = p
            .parent()
            .map(|x| x.to_string_lossy().replace('\\', "/").to_lowercase())
            .unwrap_or_default();
        if let Some(stem) = lower.strip_suffix(".rar") {
            let key = format!("{parent_prefix}/{stem}");
            if has_old_rar_sib.contains(&key) {
                return Some((format!("{key}::rar_old"), 0));
            }
        } else if let Some(stem) = lower.strip_suffix(".zip") {
            let key = format!("{parent_prefix}/{stem}");
            if has_zip_sib.contains(&key) {
                return Some((format!("{key}::zip_split"), 0));
            }
        }
        None
    };

    let mut best_for_group: HashMap<String, (u32, usize, PathBuf)> = HashMap::new();
    for (pos, p) in paths.iter().enumerate() {
        if let Some((base, idx)) = classify(p) {
            match best_for_group.get(&base) {
                Some((cur_idx, _, _)) if *cur_idx <= idx => {}
                _ => {
                    best_for_group.insert(base, (idx, pos, p.clone()));
                }
            }
        }
    }

    let mut emitted_groups = std::collections::HashSet::<String>::new();
    let mut out = Vec::with_capacity(paths.len());
    for p in paths {
        if let Some((base, _)) = classify(p) {
            if emitted_groups.insert(base.clone()) {
                if let Some((_, _, best)) = best_for_group.get(&base) {
                    out.push(best.clone());
                }
            }
        } else {
            out.push(p.clone());
        }
    }
    out
}

/// Strip compound archive extensions such as `.tar.zst`, `.tar.gz`, `.part1.rar`, `.zip.001`.
/// Sanitizes the resulting folder stem so reserved Windows device names are never returned.
pub fn strip_archive_extensions(file_name: &str) -> String {
    let mut stem = file_name.trim().to_string();
    if let Some((s, _)) = strip_part_rar_suffix(&stem) {
        stem = s.to_string();
    } else if let Some((s, _, _)) = strip_rz_split_suffix(&stem) {
        stem = s.to_string();
    } else if let Some((s, _)) = strip_numeric_split_suffix(&stem) {
        stem = s.to_string();
        if let Some(inner) = strip_known_archive_suffix(&stem) {
            stem = inner.to_string();
        }
    } else if let Some(inner) = strip_known_archive_suffix(&stem) {
        stem = inner.to_string();
    } else if let Some(dot) = stem.rfind('.') {
        if dot > 0 {
            let prefix = stem[..dot].trim();
            if !prefix.is_empty() {
                stem = prefix.to_string();
            }
        } else {
            stem = format!("{stem}_extracted");
        }
    } else if !stem.is_empty() {
        stem = format!("{stem}_extracted");
    }

    let sanitized = sanitize_windows_segment(stem.trim());
    if sanitized.is_empty() {
        "archive".to_string()
    } else {
        sanitized
    }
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

/// Origin metadata discovered for a downloaded archive (from NTFS `:Zone.Identifier` and filename hints).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ArchiveSourceOrigin {
    pub host_url: String,
    pub referrer_url: String,
    pub domains: Vec<String>,
}

/// Normalize a URL or raw hostname into a lowercase bare domain without `www.`.
pub fn normalize_site_domain(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let host = if trimmed.contains("://") {
        url::Url::parse(trimmed)
            .ok()
            .and_then(|u| u.host_str().map(|s| s.to_string()))
    } else {
        let stripped = trimmed
            .split(&['/', '?', '#', ' '][..])
            .next()
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("");
        if stripped.is_empty() {
            None
        } else {
            Some(stripped.to_string())
        }
    }?;
    let mut h = host.trim().trim_matches('.').to_ascii_lowercase();
    while let Some(rest) = h.strip_prefix("www.") {
        h = rest.to_string();
    }
    if h.len() < 4 || !h.contains('.') || !h.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return None;
    }
    Some(h)
}

fn push_domain_with_parent(out: &mut Vec<String>, raw: &str) {
    let Some(dom) = normalize_site_domain(raw) else { return };
    if !out.contains(&dom) {
        out.push(dom.clone());
    }
    let parts: Vec<&str> = dom.split('.').collect();
    if parts.len() >= 3 {
        let parent = parts[parts.len() - 2..].join(".");
        if parent.contains('.') && parent.len() >= 5 && !out.contains(&parent) {
            out.push(parent);
        }
    }
}

/// Read download origin domains from Windows NTFS `:Zone.Identifier` ADS and filename hints.
pub fn read_archive_source_sites(path: &Path) -> ArchiveSourceOrigin {
    let mut origin = ArchiveSourceOrigin::default();
    #[cfg(target_os = "windows")]
    {
        let ads_path = format!("{}:Zone.Identifier", path.display());
        if let Ok(content) = std::fs::read_to_string(&ads_path) {
            for line in content.lines() {
                let t = line.trim();
                if let Some(val) = t.strip_prefix("HostUrl=").or_else(|| t.strip_prefix("hosturl=")) {
                    origin.host_url = val.trim().to_string();
                    push_domain_with_parent(&mut origin.domains, val);
                } else if let Some(val) = t.strip_prefix("ReferrerUrl=").or_else(|| t.strip_prefix("referrerurl=")) {
                    origin.referrer_url = val.trim().to_string();
                    push_domain_with_parent(&mut origin.domains, val);
                }
            }
        }
    }
    // Filename domain hints like `[rutracker.org]` or `site.com_archive.zip`
    if let Some(fname) = path.file_name().and_then(|n| n.to_str()) {
        let lower = fname.to_ascii_lowercase();
        let tlds = [".org", ".com", ".net", ".ru", ".io", ".me", ".cc", ".info", ".biz", ".dev", ".gg", ".xyz", ".su", ".by", ".ua", ".tv", ".to", ".co", ".uk", ".de"];
        for tok in lower.split(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-') {
            let clean = tok.trim_matches(|c: char| c == '.' || c == '-');
            if clean.len() < 5 || !clean.contains('.') {
                continue;
            }
            if tlds.iter().any(|tld| clean.ends_with(tld)) {
                push_domain_with_parent(&mut origin.domains, clean);
            }
        }
    }
    origin
}

/// Check if a vault entry's bound site matches any domain detected for an archive.
pub fn site_matches(bound_site: &str, archive_domains: &[String]) -> bool {
    let Some(bound) = normalize_site_domain(bound_site) else {
        return false;
    };
    for d in archive_domains {
        let dl = d.to_ascii_lowercase();
        if dl == bound || dl.ends_with(&format!(".{bound}")) {
            return true;
        }
    }
    false
}

/// Parse a comma/semicolon/whitespace-separated list of site domains into deduplicated normalized domains.
pub fn parse_site_list(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split(|c: char| c == ',' || c == ';' || c == '\n' || c == '\r' || c == ' ') {
        if let Some(dom) = normalize_site_domain(part) {
            if !out.contains(&dom) {
                out.push(dom);
            }
        }
    }
    out
}
