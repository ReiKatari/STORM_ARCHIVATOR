#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;
use storm_archivator_core::engine::codecs::{
    extract_archive, list_archive, pack_archive, resolve_vault_password_for_archive, test_archive,
};
use storm_archivator_core::engine::jobs::JobManager;
use storm_archivator_core::engine::scheduler::ResourceProfile;
use storm_archivator_core::engine::security::strip_archive_extensions;
use storm_archivator_core::engine::tools::run_live_benchmark;
use storm_archivator_core::engine::vrun::{RamStreamCache, VirtualRunManager};
use storm_archivator_core::engine::zip_fast::{NoopProgress, ProgressSink};
use storm_archivator_core::models::{ExtractOptions, PackOptions, UserEvent};
use storm_archivator_core::{storage, taskbar, tray, updater, web};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::windows::WindowExtWindows;
use tao::window::{Icon, ResizeDirection, WindowBuilder};
use tokio::sync::broadcast;
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, EnumWindows, GetWindowTextW, IsIconic, SetForegroundWindow,
    ShowWindow, MSGFLT_ALLOW, SW_RESTORE, SW_SHOW,
};
use wry::{DragDropEvent, WebContext, WebViewBuilder};

const ICON_PNG_BYTES: &[u8] = include_bytes!("../assets/icon_128.png");
const WM_COPYGLOBALDATA_MSG: u32 = 0x0049;
const WM_COPYDATA_MSG: u32 = 0x004A;
const WM_DROPFILES_MSG: u32 = 0x0233;
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn load_window_icon() -> Option<Icon> {
    let img = image::load_from_memory(ICON_PNG_BYTES).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Icon::from_rgba(img.into_raw(), w, h).ok()
}

fn parse_resize_dir(s: &str) -> Option<ResizeDirection> {
    match s {
        "n" => Some(ResizeDirection::North),
        "s" => Some(ResizeDirection::South),
        "e" => Some(ResizeDirection::East),
        "w" => Some(ResizeDirection::West),
        "ne" => Some(ResizeDirection::NorthEast),
        "nw" => Some(ResizeDirection::NorthWest),
        "se" => Some(ResizeDirection::SouthEast),
        "sw" => Some(ResizeDirection::SouthWest),
        _ => None,
    }
}

fn js_escape_json(v: &serde_json::Value) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "null".to_string())
}

/// Handle pure headless CLI commands (used by benchmarks, tests, and shell scripts).
fn maybe_run_cli(args: &[String]) -> Option<i32> {
    if args.is_empty() {
        return None;
    }
    let cmd = args[0].as_str();
    match cmd {
        "--version" => {
            println!("{}", storm_archivator_core::version());
            Some(0)
        }
        "--register-shell" => {
            let mut s = storage::load_settings();
            let lang = storage::resolve_language(&s.language);
            let exts: Vec<String> = storm_archivator_core::engine::entropy::RECOMMENDED_EXTENSIONS
                .iter()
                .map(|x| x.to_string())
                .collect();
            let ctx_ok = storm_archivator_core::win_shell::set_context_menu(true, &lang).is_ok();
            let assoc_ok = storm_archivator_core::win_shell::apply_file_associations(&exts).is_ok();
            if ctx_ok {
                s.context_menu_enabled = true;
            }
            if assoc_ok {
                s.associated_extensions = exts;
            }
            let _ = storage::save_settings(&s);
            Some(if ctx_ok && assoc_ok { 0 } else { 1 })
        }
        "--unregister-shell" => {
            let mut s = storage::load_settings();
            let all_exts: Vec<String> = storm_archivator_core::engine::entropy::ALL_ASSOCIATED_EXTENSIONS
                .iter()
                .map(|x| x.to_string())
                .collect();
            let _ = storm_archivator_core::win_shell::set_context_menu(false, "en");
            let _ = storm_archivator_core::win_shell::clear_file_associations(&all_exts);
            s.context_menu_enabled = false;
            s.associated_extensions.clear();
            let _ = storage::save_settings(&s);
            Some(0)
        }
        "--cli-pack" => {
            // --cli-pack <format> <profile> <level> <output> <src1> [src2...]
            if args.len() < 6 {
                eprintln!("Usage: --cli-pack <fmt> <turbo|balanced|eco> <level> <output> <sources...>");
                return Some(2);
            }
            let fmt = args[1].clone();
            let prof = match args[2].to_ascii_lowercase().as_str() {
                "turbo" => ResourceProfile::Turbo,
                "eco" => ResourceProfile::Eco,
                _ => ResourceProfile::Balanced,
            };
            let level: u32 = args[3].parse().unwrap_or(3);
            let output_path = args[4].clone();
            let sources = args[5..].to_vec();
            let base_dir = if sources.len() == 1 && Path::new(&sources[0]).is_dir() {
                sources[0].clone()
            } else {
                String::new()
            };
            let opts = PackOptions {
                sources,
                output_path,
                format: fmt,
                level,
                method: String::new(),
                profile: prof,
                custom_threads: 0,
                ram_limit_mb: 512,
                smart_auto_store: true,
                password: String::new(),
                aes256: true,
                encrypt_headers: false,
                solid: true,
                split_mb: 0,
                comment: String::new(),
                excludes: Vec::new(),
                base_dir,
                delete_sources_after: false,
                verify_after_pack: false,
                sfx: false,
                separate_archives: false,
            };
            let t0 = std::time::Instant::now();
            match pack_archive(&opts, Arc::new(NoopProgress)) {
                Ok(sz) => {
                    println!(
                        "{{\"ok\":true,\"size\":{sz},\"ms\":{:.2}}}",
                        t0.elapsed().as_secs_f64() * 1000.0
                    );
                    Some(0)
                }
                Err(e) => {
                    eprintln!("PACK_ERR: {e}");
                    Some(1)
                }
            }
        }
        "--cli-extract" => {
            // --cli-extract <profile> <archive> <dest>
            if args.len() < 4 {
                eprintln!("Usage: --cli-extract <turbo|balanced|eco> <archive> <dest>");
                return Some(2);
            }
            let prof = match args[1].to_ascii_lowercase().as_str() {
                "turbo" => ResourceProfile::Turbo,
                "eco" => ResourceProfile::Eco,
                _ => ResourceProfile::Balanced,
            };
            let opts = ExtractOptions {
                archive_path: args[2].clone(),
                dest_dir: args[3].clone(),
                smart_extract: false,
                selected_entries: Vec::new(),
                password: String::new(),
                encoding: "auto".to_string(),
                overwrite: true,
                profile: prof,
                custom_threads: 0,
                ram_limit_mb: 512,
                preserve_timestamps: false,
                delete_archive_after: false,
            };
            let t0 = std::time::Instant::now();
            match extract_archive(&opts, Arc::new(NoopProgress)) {
                Ok((files, bytes)) => {
                    println!(
                        "{{\"ok\":true,\"files\":{files},\"bytes\":{bytes},\"ms\":{:.2}}}",
                        t0.elapsed().as_secs_f64() * 1000.0
                    );
                    Some(0)
                }
                Err(e) => {
                    eprintln!("EXTRACT_ERR: {e}");
                    Some(1)
                }
            }
        }
        "--cli-list" => {
            if args.len() < 2 {
                return Some(2);
            }
            match list_archive(Path::new(&args[1]), None, "") {
                Ok(info) => {
                    println!("{}", serde_json::to_string(&info).unwrap_or_default());
                    Some(0)
                }
                Err(e) => {
                    eprintln!("LIST_ERR: {e}");
                    Some(1)
                }
            }
        }
        "--cli-test" => {
            if args.len() < 2 {
                return Some(2);
            }
            match test_archive(Path::new(&args[1]), "", ResourceProfile::Turbo, Arc::new(NoopProgress)) {
                Ok((count, errs)) => {
                    println!("{}", json!({ "ok": errs.is_empty(), "checked": count, "errors": errs }));
                    Some(if errs.is_empty() { 0 } else { 1 })
                }
                Err(e) => {
                    eprintln!("TEST_ERR: {e}");
                    Some(1)
                }
            }
        }
        "--cli-bench" => {
            let include_ext = !args.iter().any(|a| a == "--no-external");
            match run_live_benchmark(include_ext) {
                Ok(rows) => {
                    println!("{}", serde_json::to_string_pretty(&rows).unwrap_or_default());
                    Some(0)
                }
                Err(e) => {
                    eprintln!("BENCH_ERR: {e}");
                    Some(1)
                }
            }
        }
        "--diag-export" => {
            let out_p = args
                .get(1)
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    storage::data_dir().join(format!(
                        "storm_archivator_diag_{}.zip",
                        chrono::Local::now().format("%Y%m%d_%H%M%S")
                    ))
                });
            match storage::export_diagnostics_bundle(&out_p) {
                Ok(p) => {
                    println!("{}", p.display());
                    Some(0)
                }
                Err(e) => {
                    eprintln!("DIAG_ERR: {e}");
                    Some(1)
                }
            }
        }
        "--headless-server" => {
            let port: u16 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(18765);
            let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
            rt.block_on(async move {
                let settings = Arc::new(Mutex::new(storage::load_settings()));
                let (events_tx, _) = broadcast::channel::<String>(64);
                let jobs = JobManager::new(events_tx.clone());
                let http_client = reqwest::Client::builder().timeout(Duration::from_secs(15)).build().unwrap();
                let state = web::AppState {
                    settings,
                    jobs,
                    events_tx: events_tx.clone(),
                    token: "headless".to_string(),
                    on_event: None,
                    http_client,
                    last_update: Arc::new(Mutex::new(None)),
                    unlocked_passwords: Arc::new(Mutex::new(std::collections::HashMap::new())),
                    vrun: Arc::new(VirtualRunManager::new(Some(events_tx))),
                    stream_cache: Arc::new(RamStreamCache::new()),
                    headless: true,
                };
                let addr = web::start_server(state, port).await.expect("bind server");
                println!("HEADLESS_URL=http://{addr}/");
                loop {
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                }
            });
            Some(0)
        }
        _ => None,
    }
}

fn expand_cli_paths(raw_args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::<String>::new();
    let mut push_unique = |p: String| {
        let trimmed = p.trim();
        if trimmed.is_empty() {
            return;
        }
        let key = trimmed.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(trimmed.to_string());
        }
    };
    let mut i = 0usize;
    while i < raw_args.len() {
        if raw_args[i] == "--paths-file" && i + 1 < raw_args.len() {
            let list_path = Path::new(&raw_args[i + 1]);
            if let Ok(content) = std::fs::read_to_string(list_path) {
                let content = content.strip_prefix('\u{feff}').unwrap_or(&content);
                for line in content.lines() {
                    push_unique(line.to_string());
                }
            }
            let _ = std::fs::remove_file(list_path);
            i += 2;
            continue;
        }
        push_unique(raw_args[i].clone());
        i += 1;
    }
    out
}

fn parse_cli_action(args: &[String]) -> Option<(String, Vec<String>)> {
    if args.is_empty() {
        return None;
    }
    match args[0].as_str() {
        "--extract-here" | "--extract-smart" | "--extract-to-folder" | "--extract-prompt"
        | "--test" | "--pack-zip" | "--pack-rar" | "--pack-7z" | "--pack-zst" | "--pack-dialog" => {
            Some((args[0].clone(), expand_cli_paths(&args[1..])))
        }
        "--paths-file" => {
            let paths = expand_cli_paths(args);
            if paths.is_empty() { None } else { Some(("--open".to_string(), paths)) }
        }
        other if Path::new(other).exists() => Some(("--open".to_string(), expand_cli_paths(args))),
        _ => None,
    }
}

fn is_coalesceable_shell_action(action: &str) -> bool {
    matches!(
        action,
        "--pack-zip"
            | "--pack-rar"
            | "--pack-7z"
            | "--pack-zst"
            | "--pack-dialog"
            | "--extract-here"
            | "--extract-smart"
            | "--extract-to-folder"
            | "--extract-prompt"
            | "--test"
    )
}

fn fnv1a_64_hex(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

fn normalize_parent_key(path: &str) -> String {
    let trimmed = path.trim_end_matches(|c| c == '\\' || c == '/');
    let p = if trimmed.ends_with(':') { Path::new(path) } else { Path::new(trimmed) };
    p.parent()
        .map(|d| d.to_string_lossy().trim_end_matches(|c| c == '\\' || c == '/').to_lowercase())
        .unwrap_or_default()
}

/// Coalesce simultaneous single-file launches from Windows classic context menu
/// (where Explorer spawns one process per selected item) into a single multi-file batch.
fn coalesce_shell_invocation_with_timings(
    action: &str,
    paths: Vec<String>,
    idle_wait: Duration,
    max_wait: Duration,
) -> Option<Vec<String>> {
    if paths.len() != 1 || !is_coalesceable_shell_action(action) {
        return Some(paths);
    }
    if std::env::var_os("STORM_NO_SHELL_COALESCE").is_some() {
        return Some(paths);
    }

    let parent_key = normalize_parent_key(&paths[0]);
    let token = fnv1a_64_hex(&format!("{action}|{parent_key}"));
    let mutex_name = to_wide(&format!("Local\\STORM_SHELL_COALESCE_{token}"));
    let tmp_dir = std::env::temp_dir();
    let batch_file = tmp_dir.join(format!("storm_shell_batch_{token}.txt"));
    let open_file = tmp_dir.join(format!("storm_shell_batch_{token}.open"));

    let h_mutex = unsafe { CreateMutexW(ptr::null(), 0, mutex_name.as_ptr()) };
    if h_mutex.is_null() {
        return Some(paths);
    }

    struct MutexHandle(*mut core::ffi::c_void);
    impl Drop for MutexHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CloseHandle(self.0) };
            }
        }
    }
    let _mh = MutexHandle(h_mutex);

    let acquire = || -> bool {
        let w = unsafe { WaitForSingleObject(h_mutex, 5000) };
        w == WAIT_OBJECT_0 || w == WAIT_ABANDONED
    };
    let release = || {
        unsafe { ReleaseMutex(h_mutex) };
    };

    if !acquire() {
        return Some(paths);
    }

    let gate_active = std::fs::metadata(&open_file)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|mt| mt.elapsed().ok())
        .map(|age| age < Duration::from_secs(4))
        .unwrap_or(false);

    if gate_active {
        // Follower process: append our path to the leader's batch and exit silently.
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&batch_file) {
            use std::io::Write;
            let _ = writeln!(f, "{}", paths[0]);
            let _ = f.flush();
        }
        let _ = std::fs::write(&open_file, format!("{}", std::process::id()));
        release();
        return None;
    }

    // Leader process: initialize batch gate and wait briefly for sibling launches.
    let _ = std::fs::write(&batch_file, format!("{}\n", paths[0]));
    let _ = std::fs::write(&open_file, format!("{}", std::process::id()));
    let mut last_len = std::fs::metadata(&batch_file).map(|m| m.len()).unwrap_or(0);
    release();

    let start = std::time::Instant::now();
    let mut last_growth = std::time::Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(25));
        if acquire() {
            let cur_len = std::fs::metadata(&batch_file).map(|m| m.len()).unwrap_or(last_len);
            if cur_len > last_len {
                last_len = cur_len;
                last_growth = std::time::Instant::now();
            }
            let done = last_growth.elapsed() >= idle_wait || start.elapsed() >= max_wait;
            if done {
                let content = std::fs::read_to_string(&batch_file).unwrap_or_default();
                let _ = std::fs::remove_file(&open_file);
                let _ = std::fs::remove_file(&batch_file);
                release();
                let mut collected = Vec::new();
                let mut seen = std::collections::HashSet::<String>::new();
                for line in content.lines() {
                    let t = line.trim();
                    if !t.is_empty() && seen.insert(t.to_ascii_lowercase()) {
                        collected.push(t.to_string());
                    }
                }
                if collected.is_empty() {
                    return Some(paths);
                }
                return Some(collected);
            }
            release();
        } else if start.elapsed() >= max_wait {
            break;
        }
    }
    Some(paths)
}

fn coalesce_shell_invocation(action: &str, paths: Vec<String>) -> Option<Vec<String>> {
    coalesce_shell_invocation_with_timings(
        action,
        paths,
        Duration::from_millis(350),
        Duration::from_millis(2500),
    )
}

fn is_background_shell_action(action: &str) -> bool {
    matches!(action, "--pack-zip" | "--pack-rar" | "--pack-7z" | "--pack-zst")
}

fn fmt_size_short(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn notify_explorer_dir(dir: &Path) {
    use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_UPDATEDIR, SHCNF_PATHW};
    let w = to_wide(&dir.to_string_lossy());
    unsafe {
        SHChangeNotify(SHCNE_UPDATEDIR as i32, SHCNF_PATHW, w.as_ptr() as *const _, ptr::null());
    }
}

fn stem_for_shell_pack(first: &Path, count: usize) -> String {
    if count > 1 {
        if let Some(parent_name) = first
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return parent_name.to_string();
        }
    }
    if first.is_dir() {
        return first
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("archive")
            .to_string();
    }
    let fname = first.file_name().and_then(|n| n.to_str()).unwrap_or("archive");
    let lower = fname.to_ascii_lowercase();
    const COMPOUNDS: &[&str] = &[
        ".tar.zst", ".tar.zstd", ".tar.gz", ".tar.gzip", ".tar.xz", ".tar.bz2",
        ".tar.bzip2", ".tar.lz4", ".tar.br", ".tar.lzma", ".tar.lz", ".tar.sz",
        ".tar.z", ".zip.001", ".7z.001", ".tar.001", ".part1.rar", ".part01.rar",
        ".part001.rar",
    ];
    for c in COMPOUNDS {
        if lower.ends_with(c) {
            let keep = fname.len().saturating_sub(c.len());
            let s = fname[..keep].trim();
            return if s.is_empty() { "archive".to_string() } else { s.to_string() };
        }
    }
    if let Some(dot) = fname.rfind('.') {
        if dot > 0 {
            let s = fname[..dot].trim();
            if !s.is_empty() {
                return s.to_string();
            }
        }
    }
    fname.to_string()
}

fn build_shell_pack_options(
    action: &str,
    paths: &[String],
    settings: &storm_archivator_core::models::AppSettings,
) -> Option<(PackOptions, PathBuf, String)> {
    if paths.is_empty() {
        return None;
    }
    let first = PathBuf::from(&paths[0]);
    let parent = first.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    let stem = stem_for_shell_pack(&first, paths.len());
    let fmt = match action {
        "--pack-rar" => "rar",
        "--pack-7z" => "7z",
        "--pack-zst" => "tar.zst",
        _ => "zip",
    };
    let mut out_name = format!("{stem}.{fmt}");
    let mut out_p = parent.join(&out_name);
    if out_p.exists() {
        for n in 2..=9999u32 {
            let cand_name = format!("{stem} ({n}).{fmt}");
            let cand_p = parent.join(&cand_name);
            if !cand_p.exists() {
                out_name = cand_name;
                out_p = cand_p;
                break;
            }
        }
    }
    let level = settings.default_level.clamp(1, 6);
    let opts = PackOptions {
        sources: paths.to_vec(),
        output_path: out_p.to_string_lossy().to_string(),
        format: fmt.to_string(),
        level,
        method: String::new(),
        profile: settings.resource_profile,
        custom_threads: settings.custom_threads,
        ram_limit_mb: settings.ram_limit_mb.max(256),
        smart_auto_store: settings.smart_auto_store,
        password: String::new(),
        aes256: settings.aes256_default,
        encrypt_headers: false,
        solid: fmt == "7z",
        split_mb: 0,
        comment: String::new(),
        excludes: Vec::new(),
        base_dir: parent.to_string_lossy().to_string(),
        delete_sources_after: false,
        verify_after_pack: false,
        sfx: false,
        separate_archives: false,
    };
    Some((opts, parent, out_name))
}

/// Run Explorer context-menu quick pack 100% silently in the background (ZERO window, ZERO focus steal!).
fn run_cold_background_pack(action: &str, paths: &[String]) -> i32 {
    let settings = storage::load_settings();
    let Some((opts, parent, out_name)) = build_shell_pack_options(action, paths, &settings) else {
        return 0;
    };
    let lang = storage::resolve_language(&settings.language);
    let tray = tray::spawn_tray(&settings.theme, &settings.accent, &lang, |_| {});
    tray.update_tooltip(&format!("STORM ARCHIVATOR - {out_name} (0%)"));

    struct BgTrayProgress {
        tray_ref: std::sync::Arc<tray::TrayHandle>,
        name: String,
        last_pct: std::sync::atomic::AtomicU64,
    }
    impl ProgressSink for BgTrayProgress {
        fn on_progress(&self, bd: u64, bt: u64, _fd: usize, _ft: usize, _cur: &str) {
            if bt > 0 {
                let pct = ((bd as f64 / bt as f64) * 100.0).clamp(0.0, 100.0) as u64;
                let prev = self.last_pct.load(std::sync::atomic::Ordering::Relaxed);
                if pct >= prev + 5 || pct == 100 {
                    self.last_pct.store(pct, std::sync::atomic::Ordering::Relaxed);
                    self.tray_ref.update_tooltip(&format!("STORM ARCHIVATOR - {} ({pct}%)", self.name));
                }
            }
        }
        fn on_output_bytes(&self, _ob: u64) {}
        fn check_control(&self) -> bool { true }
    }

    let tray_arc = Arc::new(tray);
    let sink = Arc::new(BgTrayProgress {
        tray_ref: tray_arc.clone(),
        name: out_name.clone(),
        last_pct: std::sync::atomic::AtomicU64::new(0),
    });

    let t0 = std::time::Instant::now();
    let res = pack_archive(&opts, sink);
    let elapsed_s = t0.elapsed().as_secs_f64();
    notify_explorer_dir(&parent);

    let code = match res {
        Ok(out_sz) => {
            let body = if lang == "ru" {
                format!("{out_name} - готово ({}, {:.2} с)", fmt_size_short(out_sz), elapsed_s)
            } else {
                format!("{out_name} - done ({}, {:.2} s)", fmt_size_short(out_sz), elapsed_s)
            };
            tray_arc.show_balloon("STORM ARCHIVATOR", &body);
            std::thread::sleep(Duration::from_millis(1600));
            0
        }
        Err(e) => {
            tray_arc.show_balloon("STORM ARCHIVATOR", &format!("{out_name}: {e}"));
            std::thread::sleep(Duration::from_millis(2800));
            1
        }
    };
    tray_arc.destroy();
    std::thread::sleep(Duration::from_millis(120));
    code
}

fn forward_to_existing_instance(action: Option<&(String, Vec<String>)>) -> bool {
    if std::env::var_os("STORM_BYPASS_SINGLE_INSTANCE").is_some() {
        return false;
    }
    let is_bg = action.map(|(a, _)| is_background_shell_action(a)).unwrap_or(false);
    unsafe {
        let name = to_wide("Local\\STORM_ARCHIVATOR_SINGLE_INSTANCE_V1");
        let h_mutex = CreateMutexW(ptr::null(), 1, name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if !h_mutex.is_null() {
                CloseHandle(h_mutex);
            }
            // Wait briefly if the primary instance is still completing startup and writing runtime_endpoint.json
            let mut ep = storage::read_runtime_endpoint_full();
            for _ in 0..8 {
                if ep.is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
                ep = storage::read_runtime_endpoint_full();
            }
            let saved_hwnd = ep.as_ref().map(|(_, _, h)| *h).unwrap_or(0);
            if let Some((port, tok, _)) = ep {
                if let Some((act, paths)) = action {
                    if let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
                        if let Ok(c) = reqwest::Client::builder().timeout(Duration::from_secs(2)).build() {
                            let url = format!("http://127.0.0.1:{port}/api/cli-action");
                            let _ = rt.block_on(async {
                                c.post(&url)
                                    .header("X-Storm-Token", &tok)
                                    .json(&json!({ "action": act, "paths": paths }))
                                    .send()
                                    .await
                            });
                        }
                    }
                }
            }
            if is_bg {
                // Background shell pack: NEVER pop up or steal focus from Windows Explorer!
                return true;
            }
            if saved_hwnd != 0 {
                let h = saved_hwnd as HWND;
                if windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(h) != 0 {
                    if IsIconic(h) != 0 {
                        ShowWindow(h, SW_RESTORE);
                    } else {
                        ShowWindow(h, SW_SHOW);
                    }
                    SetForegroundWindow(h);
                    return true;
                }
            }
            unsafe extern "system" fn enum_proc(hwnd: HWND, _lp: LPARAM) -> BOOL {
                let mut buf = [0u16; 128];
                let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
                if len > 0 {
                    let title = String::from_utf16_lossy(&buf[..len as usize]);
                    if title.starts_with("STORM ARCHIVATOR")
                        && !title.ends_with("Tray")
                        && !title.ends_with("Menu")
                    {
                        if IsIconic(hwnd) != 0 {
                            ShowWindow(hwnd, SW_RESTORE);
                        } else {
                            ShowWindow(hwnd, SW_SHOW);
                        }
                        SetForegroundWindow(hwnd);
                        return 0;
                    }
                }
                1
            }
            EnumWindows(Some(enum_proc), 0);
            return true;
        }
        if is_bg && !h_mutex.is_null() {
            // Cold-start background pack must NOT hold the GUI single-instance mutex!
            CloseHandle(h_mutex);
        }
    }
    false
}

fn resolve_pw_from_settings(
    path: &Path,
    settings: &Arc<Mutex<storm_archivator_core::models::AppSettings>>,
) -> String {
    let snapshot = settings.lock().map(|s| s.clone()).unwrap_or_default();
    if let Some(m) = resolve_vault_password_for_archive(path, &snapshot) {
        if let Ok(mut s) = settings.lock() {
            if let Some(entry) = s.password_vault.iter_mut().find(|v| v.id == m.id) {
                entry.use_count = entry.use_count.saturating_add(1);
                entry.last_used_at = chrono::Utc::now().to_rfc3339();
                let _ = storage::save_settings(&s);
            }
        }
        return m.password;
    }
    String::new()
}

fn dispatch_shell_action(action: &str, paths: &[String], jobs: &JobManager, settings: &Arc<Mutex<storm_archivator_core::models::AppSettings>>, send_ev: impl Fn(UserEvent) + Send + Sync + 'static) {
    let eval_tx = |js: String| send_ev(UserEvent::EvalJs(js));
    if paths.is_empty() {
        return;
    }
    let first = PathBuf::from(&paths[0]);
    let parent = first.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    let stem = strip_archive_extensions(first.file_name().and_then(|n| n.to_str()).unwrap_or("archive"));
    let profile = settings.lock().map(|s| s.resource_profile).unwrap_or(ResourceProfile::Balanced);

    match action {
        "--open" => {
            eval_tx(format!("window.__stormOpenArchive && window.__stormOpenArchive({})", js_escape_json(&json!(paths[0]))));
        }
        "--extract-smart" | "--extract-here" | "--extract-to-folder" => {
            let smart = action == "--extract-smart";
            let dest_dir = if action == "--extract-to-folder" {
                parent.join(&stem)
            } else {
                parent.clone()
            };
            for raw in paths {
                let p = PathBuf::from(raw);
                let pw = resolve_pw_from_settings(&p, settings);
                let per_dest = if action == "--extract-to-folder" && paths.len() > 1 {
                    let s2 = strip_archive_extensions(p.file_name().and_then(|n| n.to_str()).unwrap_or("archive"));
                    p.parent().map(|x| x.to_path_buf()).unwrap_or_else(|| parent.clone()).join(s2)
                } else {
                    dest_dir.clone()
                };
                jobs.spawn_extract(ExtractOptions {
                    archive_path: raw.clone(),
                    dest_dir: per_dest.to_string_lossy().to_string(),
                    smart_extract: smart,
                    selected_entries: Vec::new(),
                    password: pw,
                    encoding: "auto".to_string(),
                    overwrite: true,
                    profile,
                    custom_threads: 0,
                    ram_limit_mb: 256,
                    preserve_timestamps: true,
                    delete_archive_after: false,
                });
            }
            eval_tx("window.__stormSwitchView && window.__stormSwitchView('tasks')".to_string());
        }
        "--extract-prompt" => {
            let arch_list = paths.to_vec();
            let jobs_c = jobs.clone();
            let settings_c = settings.clone();
            std::thread::spawn(move || {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    let dest = folder.to_string_lossy().to_string();
                    for raw in arch_list {
                        let p = PathBuf::from(&raw);
                        let pw = resolve_pw_from_settings(&p, &settings_c);
                        jobs_c.spawn_extract(ExtractOptions {
                            archive_path: raw,
                            dest_dir: dest.clone(),
                            smart_extract: true,
                            selected_entries: Vec::new(),
                            password: pw,
                            encoding: "auto".to_string(),
                            overwrite: true,
                            profile,
                            custom_threads: 0,
                            ram_limit_mb: 256,
                            preserve_timestamps: true,
                            delete_archive_after: false,
                        });
                    }
                }
            });
            eval_tx("window.__stormSwitchView && window.__stormSwitchView('tasks')".to_string());
        }
        "--test" => {
            for raw in paths {
                let pw = resolve_pw_from_settings(Path::new(raw), settings);
                jobs.spawn_test(raw.clone(), pw, profile);
            }
            eval_tx("window.__stormSwitchView && window.__stormSwitchView('tasks')".to_string());
        }
        "--pack-dialog" => {
            eval_tx(format!(
                "window.__stormSwitchView && window.__stormSwitchView('pack'); window.__stormAddPackSources && window.__stormAddPackSources({})",
                js_escape_json(&json!(paths))
            ));
        }
        "--pack-zip" | "--pack-rar" | "--pack-7z" | "--pack-zst" => {
            let snap = settings.lock().map(|s| s.clone()).unwrap_or_default();
            if let Some((opts, parent, out_name)) = build_shell_pack_options(action, paths, &snap) {
                let job_id = jobs.spawn_pack(opts);
                let jobs_w = jobs.clone();
                let lang = storage::resolve_language(&snap.language);
                std::thread::spawn(move || {
                    loop {
                        std::thread::sleep(Duration::from_millis(250));
                        let done_snap = jobs_w.snapshot().into_iter().find(|j| j.id == job_id);
                        if let Some(j) = done_snap {
                            match j.status {
                                storm_archivator_core::models::JobStatus::Completed => {
                                    notify_explorer_dir(&parent);
                                    let secs = j.elapsed_ms as f64 / 1000.0;
                                    let body = if lang == "ru" {
                                        format!("{out_name} - готово ({}, {:.2} с)", fmt_size_short(j.output_size), secs)
                                    } else {
                                        format!("{out_name} - done ({}, {:.2} s)", fmt_size_short(j.output_size), secs)
                                    };
                                    send_ev(UserEvent::TrayBalloon("STORM ARCHIVATOR".to_string(), body));
                                    break;
                                }
                                storm_archivator_core::models::JobStatus::Failed => {
                                    send_ev(UserEvent::TrayBalloon("STORM ARCHIVATOR".to_string(), format!("{out_name}: {}", j.error)));
                                    break;
                                }
                                storm_archivator_core::models::JobStatus::Cancelled => break,
                                _ => {}
                            }
                        } else {
                            break;
                        }
                    }
                });
            }
            // Silent background execution: do NOT force-switch views or show window!
        }
        _ => {}
    }
}

fn is_rect_visible_on_any_monitor(x: i32, y: i32, w: i32, h: i32) -> bool {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromRect, MONITOR_DEFAULTTONULL};
    let rc = RECT {
        left: x,
        top: y,
        right: x.saturating_add(w.max(200)),
        bottom: y.saturating_add(h.max(200)),
    };
    unsafe { !MonitorFromRect(&rc, MONITOR_DEFAULTTONULL).is_null() }
}

fn persist_window_placement(
    window: &tao::window::Window,
    settings: &Arc<Mutex<storm_archivator_core::models::AppSettings>>,
) {
    let is_min = window.is_minimized();
    if is_min {
        return;
    }
    let is_max = window.is_maximized();
    if let Ok(mut s) = settings.lock() {
        s.window_maximized = is_max;
        if !is_max {
            if let Ok(pos) = window.outer_position() {
                let sz = window.inner_size();
                if sz.width >= 600 && sz.height >= 400 {
                    s.window_x = Some(pos.x);
                    s.window_y = Some(pos.y);
                    s.window_w = Some(sz.width);
                    s.window_h = Some(sz.height);
                }
            }
        }
        let _ = storage::save_settings(&s);
    }
}

fn main() {
    storage::install_panic_hook();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = maybe_run_cli(&args) {
        std::process::exit(code);
    }

    let init_action = match parse_cli_action(&args) {
        Some((act, paths)) => match coalesce_shell_invocation(&act, paths) {
            Some(merged) if !merged.is_empty() => Some((act, merged)),
            _ => return,
        },
        None => None,
    };
    // If another instance is already running, hand off silently for background shell actions or bring window to front for interactive ones.
    if let Some((ref act, ref paths)) = init_action {
        if is_background_shell_action(act) {
            if forward_to_existing_instance(init_action.as_ref()) {
                return;
            }
            // Cold-start Explorer quick-pack: run 100% silently in background (zero GUI window)!
            std::process::exit(run_cold_background_pack(act, paths));
        }
    }
    if forward_to_existing_instance(init_action.as_ref()) {
        return;
    }

    VirtualRunManager::cleanup_orphaned_dirs();

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let aumid = to_wide("STORM.ARCHIVATOR");
        let _ = SetCurrentProcessExplicitAppUserModelID(aumid.as_ptr());
    }

    let settings = Arc::new(Mutex::new(storage::load_settings()));
    let (events_tx, _) = broadcast::channel::<String>(128);
    let jobs = JobManager::new(events_tx.clone());
    if let Ok(s) = settings.lock() {
        jobs.set_max_concurrent(s.max_concurrent_jobs);
    }
    let token = web::generate_token();
    let http_client = reqwest::Client::builder().timeout(Duration::from_secs(15)).build().unwrap();
    let last_update = Arc::new(Mutex::new(None));

    let rt = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let vrun = Arc::new(VirtualRunManager::new(Some(events_tx.clone())));
    let stream_cache = Arc::new(RamStreamCache::new());
    let cb_proxy = proxy.clone();
    let state = web::AppState {
        settings: settings.clone(),
        jobs: jobs.clone(),
        events_tx: events_tx.clone(),
        token: token.clone(),
        on_event: Some(Arc::new(move |ev| {
            let _ = cb_proxy.send_event(ev);
        })),
        http_client: http_client.clone(),
        last_update: last_update.clone(),
        unlocked_passwords: Arc::new(Mutex::new(std::collections::HashMap::new())),
        vrun: vrun.clone(),
        stream_cache,
        headless: false,
    };

    let bound_port = rt
        .block_on(async { web::start_server(state.clone(), 0).await })
        .expect("Failed to start local UI server")
        .port();

    let (saved_pos, saved_sz, saved_max) = settings
        .lock()
        .map(|s| {
            let sz = match (s.window_w, s.window_h) {
                (Some(w), Some(h)) if w >= 900 && h >= 540 && w <= 7680 && h <= 4320 => Some((w, h)),
                _ => None,
            };
            let pos = match (s.window_x, s.window_y) {
                (Some(x), Some(y)) => {
                    let (rw, rh) = sz.map(|(w, h)| (w as i32, h as i32)).unwrap_or((1400, 860));
                    if is_rect_visible_on_any_monitor(x, y, rw, rh) { Some((x, y)) } else { None }
                }
                _ => None,
            };
            (pos, sz, s.window_maximized)
        })
        .unwrap_or((None, None, false));

    let title = format!("STORM ARCHIVATOR {}", env!("CARGO_PKG_VERSION"));
    let mut wb = WindowBuilder::new()
        .with_title(&title)
        .with_decorations(false)
        .with_min_inner_size(tao::dpi::LogicalSize::new(1140.0, 680.0))
        .with_window_icon(load_window_icon());
    wb = if let Some((w, h)) = saved_sz {
        wb.with_inner_size(tao::dpi::PhysicalSize::new(w, h))
    } else {
        wb.with_inner_size(tao::dpi::LogicalSize::new(1400.0, 860.0))
    };
    if let Some((x, y)) = saved_pos {
        wb = wb.with_position(tao::dpi::PhysicalPosition::new(x, y));
    }
    if saved_max {
        wb = wb.with_maximized(true);
    }
    let window = wb.build(&event_loop).expect("Failed to create window");

    let hwnd = window.hwnd() as HWND;
    storage::write_runtime_endpoint_with_hwnd(bound_port, &token, hwnd as isize);
    unsafe {
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as *const _, 4);
        // Bypass UIPI so Explorer Drag-and-Drop always works even when elevated
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYGLOBALDATA_MSG, MSGFLT_ALLOW, ptr::null_mut());
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA_MSG, MSGFLT_ALLOW, ptr::null_mut());
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_DROPFILES_MSG, MSGFLT_ALLOW, ptr::null_mut());
    }

    let wv_data = storage::data_dir().join("webview2");
    let mut web_ctx = WebContext::new(Some(wv_data));
    let url = format!("http://127.0.0.1:{bound_port}/");
    let dd_proxy = proxy.clone();
    let webview = WebViewBuilder::new_with_web_context(&mut web_ctx)
        .with_url(&url)
        .with_drag_drop_handler(move |ev| {
            if let DragDropEvent::Drop { paths, .. } = ev {
                let list: Vec<String> = paths.into_iter().map(|p| p.to_string_lossy().to_string()).collect();
                if !list.is_empty() {
                    let _ = dd_proxy.send_event(UserEvent::FilesDropped(list));
                }
            }
            true
        })
        .build(&window)
        .expect("Failed to create WebView2");

    let (init_theme, init_accent, init_lang) = settings
        .lock()
        .map(|s| (s.theme.clone(), s.accent.clone(), storage::resolve_language(&s.language)))
        .unwrap_or_else(|_| ("midnight".to_string(), "#8b5cf6".to_string(), "en".to_string()));

    let tray_proxy = proxy.clone();
    let tray_jobs = jobs.clone();
    let tray = tray::spawn_tray(&init_theme, &init_accent, &init_lang, move |act| match act {
        tray::TrayAction::ShowWindow => { let _ = tray_proxy.send_event(UserEvent::ShowWindow); }
        tray::TrayAction::NewArchive => {
            let _ = tray_proxy.send_event(UserEvent::ShowWindow);
            let _ = tray_proxy.send_event(UserEvent::EvalJs("window.__stormSwitchView && window.__stormSwitchView('pack')".to_string()));
        }
        tray::TrayAction::ExtractArchive => {
            let _ = tray_proxy.send_event(UserEvent::ShowWindow);
            let _ = tray_proxy.send_event(UserEvent::PickArchive);
        }
        tray::TrayAction::PauseAll => {
            tray_jobs.pause_all();
        }
        tray::TrayAction::ResumeAll => {
            tray_jobs.resume_all();
        }
        tray::TrayAction::SystemShutdown | tray::TrayAction::Exit => {
            let _ = tray_proxy.send_event(UserEvent::ExitApp);
        }
    });

    let taskbar_ctrl = taskbar::TaskbarController::new();

    // Ensure Win11 modern top-level context menu Sparse Package is registered when enabled
    let (ctx_enabled, ctx_lang) = settings
        .lock()
        .map(|s| (s.context_menu_enabled, storage::resolve_language(&s.language)))
        .unwrap_or((false, "en".to_string()));
    if ctx_enabled {
        std::thread::spawn(move || {
            let _ = storm_archivator_core::win_shell::ensure_win11_sparse_package(&ctx_lang);
        });
    }

    // Background silent update check on startup
    let auto_check_upd = settings.lock().map(|s| s.auto_check_updates).unwrap_or(true);
    if auto_check_upd {
        let client_u = http_client.clone();
        let last_u = last_update.clone();
        let up_proxy = proxy.clone();
        rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            let info = updater::check_for_updates(&client_u).await;
            if info.has_update {
                if let Ok(mut g) = last_u.lock() {
                    *g = Some(info.clone());
                }
                let _ = up_proxy.send_event(UserEvent::EvalJs(format!(
                    "window.__stormOnUpdateAvailable && window.__stormOnUpdateAvailable({})",
                    js_escape_json(&serde_json::to_value(&info).unwrap_or_default())
                )));
            }
        });
    }

    // Periodic taskbar progress + tray tooltip mirror
    {
        let jobs_m = jobs.clone();
        let tb_proxy = proxy.clone();
        rt.spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let (done, total) = jobs_m.overall_progress();
                let _ = tb_proxy.send_event(UserEvent::TaskbarProgress(done, total));
                if total > 0 {
                    let _ = tb_proxy.send_event(UserEvent::TrayTooltip(format!("STORM ARCHIVATOR - {done}%")));
                } else {
                    let _ = tb_proxy.send_event(UserEvent::TrayTooltip("STORM ARCHIVATOR".to_string()));
                }
            }
        });
    }

    // Execute initial CLI / Explorer double-click action after short UI load delay
    if let Some((act, paths)) = init_action {
        let p_act = proxy.clone();
        rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(900)).await;
            let _ = p_act.send_event(UserEvent::CliAction(act, paths));
        });
    }

    let hwnd_raw = hwnd as isize;
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                persist_window_placement(&window, &settings);
                let to_tray = settings.lock().map(|s| s.close_to_tray).unwrap_or(true);
                if to_tray {
                    window.set_visible(false);
                } else if webview
                    .evaluate_script("window.__stormRequestExit && window.__stormRequestExit()")
                    .is_err()
                {
                    let _ = vrun.cleanup_all();
                    tray.destroy();
                    storage::clear_runtime_endpoint();
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::WindowEvent { event: WindowEvent::Resized(_) | WindowEvent::Moved(_), .. } => {
                persist_window_placement(&window, &settings);
            }
            Event::UserEvent(ev) => match ev {
                UserEvent::ShowWindow => {
                    window.set_visible(true);
                    window.set_minimized(false);
                    window.set_focus();
                    unsafe { SetForegroundWindow(hwnd_raw as HWND); }
                }
                UserEvent::HideToTray => {
                    persist_window_placement(&window, &settings);
                    window.set_visible(false);
                }
                UserEvent::MinimizeWindow => window.set_minimized(true),
                UserEvent::ToggleMaximize => {
                    window.set_maximized(!window.is_maximized());
                    persist_window_placement(&window, &settings);
                }
                UserEvent::DragWindow => { let _ = window.drag_window(); }
                UserEvent::DragResizeWindow(dir_s) => {
                    if let Some(d) = parse_resize_dir(&dir_s) {
                        let _ = window.drag_resize_window(d);
                    }
                }
                UserEvent::ExitApp => {
                    persist_window_placement(&window, &settings);
                    let _ = vrun.cleanup_all();
                    tray.destroy();
                    storage::clear_runtime_endpoint();
                    *control_flow = ControlFlow::Exit;
                }
                UserEvent::TrayThemeChanged(t, a) => tray.update_theme(&t, &a),
                UserEvent::TrayLangChanged(l) => tray.update_language(&l),
                UserEvent::TrayTooltip(tip) => tray.update_tooltip(&tip),
                UserEvent::TrayBalloon(t, b) => tray.show_balloon(&t, &b),
                UserEvent::TaskbarProgress(d, t) => taskbar_ctrl.set_progress(hwnd_raw, d, t),
                UserEvent::EvalJs(js) => { let _ = webview.evaluate_script(&js); }
                UserEvent::FilesDropped(paths) => {
                    let js = format!("window.__stormOnFilesDropped && window.__stormOnFilesDropped({})", js_escape_json(&json!(paths)));
                    let _ = webview.evaluate_script(&js);
                }
                UserEvent::CliAction(act, paths) => {
                    let ev_p = proxy.clone();
                    dispatch_shell_action(&act, &paths, &jobs, &settings, move |ev| {
                        let _ = ev_p.send_event(ev);
                    });
                }
                UserEvent::PickArchive => {
                    let p2 = proxy.clone();
                    std::thread::spawn(move || {
                        if let Some(f) = rfd::FileDialog::new()
                            .add_filter("Archives", storm_archivator_core::engine::entropy::ALL_ASSOCIATED_EXTENSIONS)
                            .add_filter("All files", &["*"])
                            .pick_file()
                        {
                            let s = f.to_string_lossy().to_string();
                            let _ = p2.send_event(UserEvent::EvalJs(format!(
                                "window.__stormOpenArchive && window.__stormOpenArchive({})",
                                js_escape_json(&json!(s))
                            )));
                        }
                    });
                }
                UserEvent::PickFilesToAddToArchive(arch_path) => {
                    let p2 = proxy.clone();
                    std::thread::spawn(move || {
                        if let Some(files) = rfd::FileDialog::new().pick_files() {
                            let list: Vec<String> = files.into_iter().map(|p| p.to_string_lossy().to_string()).collect();
                            let _ = p2.send_event(UserEvent::EvalJs(format!(
                                "window.__stormOnAddToArchivePicked && window.__stormOnAddToArchivePicked({}, {})",
                                js_escape_json(&json!(arch_path)),
                                js_escape_json(&json!(list))
                            )));
                        }
                    });
                }
                UserEvent::PickFileForInput(target_id) => {
                    let p2 = proxy.clone();
                    std::thread::spawn(move || {
                        if target_id == "convOutDir" || target_id == "batchExtOutDir" {
                            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                let s = folder.to_string_lossy().to_string();
                                let _ = p2.send_event(UserEvent::EvalJs(format!(
                                    "window.__stormOnFileInputPicked && window.__stormOnFileInputPicked({}, {})",
                                    js_escape_json(&json!(target_id)),
                                    js_escape_json(&json!(s))
                                )));
                            }
                        } else if target_id == "convPaths" || target_id == "batchExtPaths" {
                            if let Some(files) = rfd::FileDialog::new().pick_files() {
                                let list: Vec<String> = files.into_iter().map(|p| p.to_string_lossy().to_string()).collect();
                                let _ = p2.send_event(UserEvent::EvalJs(format!(
                                    "window.__stormOnFileInputPicked && window.__stormOnFileInputPicked({}, {})",
                                    js_escape_json(&json!(target_id)),
                                    js_escape_json(&json!(list.join("\n")))
                                )));
                            }
                        } else if let Some(file) = rfd::FileDialog::new().pick_file() {
                            let s = file.to_string_lossy().to_string();
                            let _ = p2.send_event(UserEvent::EvalJs(format!(
                                "window.__stormOnFileInputPicked && window.__stormOnFileInputPicked({}, {})",
                                js_escape_json(&json!(target_id)),
                                js_escape_json(&json!(s))
                            )));
                        }
                    });
                }
                UserEvent::PickFilesToPack => {
                    let p2 = proxy.clone();
                    std::thread::spawn(move || {
                        if let Some(files) = rfd::FileDialog::new().pick_files() {
                            let list: Vec<String> = files.into_iter().map(|p| p.to_string_lossy().to_string()).collect();
                            let _ = p2.send_event(UserEvent::EvalJs(format!(
                                "window.__stormAddPackSources && window.__stormAddPackSources({})",
                                js_escape_json(&json!(list))
                            )));
                        }
                    });
                }
                UserEvent::PickFolderToPack => {
                    let p2 = proxy.clone();
                    std::thread::spawn(move || {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            let s = folder.to_string_lossy().to_string();
                            let _ = p2.send_event(UserEvent::EvalJs(format!(
                                "window.__stormAddPackSources && window.__stormAddPackSources({})",
                                js_escape_json(&json!([s]))
                            )));
                        }
                    });
                }
                UserEvent::PickExtractDir(arch_path) => {
                    let p2 = proxy.clone();
                    std::thread::spawn(move || {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            let dest = folder.to_string_lossy().to_string();
                            let _ = p2.send_event(UserEvent::EvalJs(format!(
                                "window.__stormOnExtractDirPicked && window.__stormOnExtractDirPicked({}, {})",
                                js_escape_json(&json!(arch_path)),
                                js_escape_json(&json!(dest))
                            )));
                        }
                    });
                }
                UserEvent::PickOutputArchive(default_name, ext) => {
                    let p2 = proxy.clone();
                    std::thread::spawn(move || {
                        let e = ext.trim_start_matches('.').to_string();
                        if let Some(file) = rfd::FileDialog::new()
                            .set_file_name(&default_name)
                            .add_filter(&e.to_uppercase(), &[&e])
                            .save_file()
                        {
                            let s = file.to_string_lossy().to_string();
                            let _ = p2.send_event(UserEvent::EvalJs(format!(
                                "window.__stormOnOutputPicked && window.__stormOnOutputPicked({})",
                                js_escape_json(&json!(s))
                            )));
                        }
                    });
                }
                UserEvent::ShowInExplorer(p) => {
                    let _ = std::process::Command::new("explorer.exe").arg(format!("/select,{p}")).spawn();
                }
                UserEvent::LaunchUpdate(installer_path) => {
                    let _ = vrun.cleanup_all();
                    let _ = open::that(&installer_path);
                    tray.destroy();
                    storage::clear_runtime_endpoint();
                    *control_flow = ControlFlow::Exit;
                }
                UserEvent::CheckUpdateNow => {
                    let c = http_client.clone();
                    let lu = last_update.clone();
                    let p2 = proxy.clone();
                    rt.spawn(async move {
                        let info = updater::check_for_updates(&c).await;
                        if let Ok(mut g) = lu.lock() { *g = Some(info.clone()); }
                        let _ = p2.send_event(UserEvent::EvalJs(format!(
                            "window.__stormOnUpdateResult && window.__stormOnUpdateResult({})",
                            js_escape_json(&serde_json::to_value(&info).unwrap_or_default())
                        )));
                    });
                }
            },
            _ => {}
        }
    });
}

#[cfg(test)]
mod shell_multi_select_tests {
    use super::*;

    #[test]
    fn expand_paths_file_reads_utf8_and_deduplicates() {
        let dir = std::env::temp_dir().join(format!("storm_pf_test_{}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let list_file = dir.join("paths.txt");
        let p1 = dir.join("файл_1.txt");
        let p2 = dir.join("папка_данных");
        std::fs::write(
            &list_file,
            format!("\u{feff}{}\r\n{}\r\n{}\r\n", p1.display(), p2.display(), p1.display()),
        )
        .unwrap();

        let args = vec![
            "--pack-zip".to_string(),
            "--paths-file".to_string(),
            list_file.to_string_lossy().to_string(),
        ];
        let parsed = parse_cli_action(&args).expect("parsed action");
        assert_eq!(parsed.0, "--pack-zip");
        assert_eq!(parsed.1.len(), 2);
        assert_eq!(parsed.1[0], p1.to_string_lossy());
        assert_eq!(parsed.1[1], p2.to_string_lossy());
        assert!(!list_file.exists(), "temp paths file must be cleaned up");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_classic_shell_invocations_coalesce_into_single_archive_batch() {
        let dir = std::env::temp_dir().join(format!("storm_coalesce_test_{}", rand::random::<u64>()));
        std::fs::create_dir_all(dir.join("sub_folder")).unwrap();
        let files: Vec<String> = (1..=5)
            .map(|i| {
                let p = dir.join(format!("file_{i}.txt"));
                std::fs::write(&p, format!("hello {i}")).unwrap();
                p.to_string_lossy().to_string()
            })
            .chain(std::iter::once(dir.join("sub_folder").to_string_lossy().to_string()))
            .collect();

        std::fs::write(dir.join("sub_folder").join("nested.txt"), "nested data").unwrap();

        let barrier = Arc::new(std::sync::Barrier::new(files.len()));
        let mut handles = Vec::new();
        for f in files.clone() {
            let b = barrier.clone();
            handles.push(std::thread::spawn(move || {
                b.wait();
                coalesce_shell_invocation_with_timings(
                    "--pack-zip",
                    vec![f],
                    Duration::from_millis(180),
                    Duration::from_millis(1500),
                )
            }));
        }

        let mut leaders = Vec::new();
        let mut followers = 0usize;
        for h in handles {
            match h.join().unwrap() {
                Some(batch) => leaders.push(batch),
                None => followers += 1,
            }
        }

        assert_eq!(leaders.len(), 1, "exactly one leader must win the batch");
        assert_eq!(followers, files.len() - 1, "all sibling invocations must merge as followers");
        let merged = &leaders[0];
        assert_eq!(merged.len(), files.len(), "leader batch must contain every selected file and folder");

        let settings = storm_archivator_core::models::AppSettings::default();
        let expected_dir_name = dir.file_name().unwrap().to_string_lossy().to_string();
        for (flag, ext) in [
            ("--pack-zip", "zip"),
            ("--pack-7z", "7z"),
            ("--pack-rar", "rar"),
            ("--pack-zst", "tar.zst"),
        ] {
            let (opts, parent, out_name) = build_shell_pack_options(flag, merged, &settings).unwrap();
            assert!(!opts.separate_archives);
            assert_eq!(opts.sources.len(), files.len());
            assert_eq!(parent, dir);
            assert_eq!(out_name, format!("{expected_dir_name}.{ext}"));

            let out_sz = pack_archive(&opts, Arc::new(NoopProgress))
                .unwrap_or_else(|e| panic!("pack multi-select {ext} failed: {e}"));
            assert!(out_sz > 0, "{ext} output size must be > 0");
            let listed = list_archive(Path::new(&opts.output_path), None, "")
                .unwrap_or_else(|e| panic!("list packed {ext} failed: {e}"));
            let names: Vec<String> = listed.entries.iter().map(|e| e.path.replace('\\', "/")).collect();
            for i in 1..=5 {
                assert!(
                    names.iter().any(|n| n.ends_with(&format!("file_{i}.txt"))),
                    "[{ext}] missing file_{i}.txt in single combined archive: {names:?}"
                );
            }
            assert!(
                names.iter().any(|n| n.ends_with("sub_folder/nested.txt")),
                "[{ext}] missing nested folder file in single combined archive: {names:?}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}

