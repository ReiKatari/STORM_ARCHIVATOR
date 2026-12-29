//! Zero-Footprint Direct Archive Execution & Pure-RAM Streaming Engine.
//!
//! Tier 1 (`RamStreamCache`): Streams images, video, audio, PDF, HTML, and text directly
//! from archive memory over localhost HTTP with full `206 Partial Content` Range seeking
//! (literally 0 bytes written to SSD/HDD).
//!
//! Tier 2 (`VirtualRunManager`): Runs `.exe`, `.bat`, Office documents, or any external file
//! directly from an archive using Windows `FILE_ATTRIBUTE_TEMPORARY` (NTFS RAM page-cache
//! priority), smart sibling DLL/asset co-staging for portable executables, Windows Job Object
//! process-tree tracking, and automatic instant zero-footprint deletion the moment the process exits.

use std::collections::{HashMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use serde::Serialize;

use crate::engine::codecs::{extract_archive, extract_entry_bytes, list_archive};
use crate::engine::scheduler::ResourceProfile;
use crate::engine::security::{ensure_safe_extract_path, normalize_archive_name};
use crate::engine::zip_fast::NoopProgress;
use crate::models::ExtractOptions;

const MAX_CACHE_BYTES: usize = 128 * 1024 * 1024;
const MAX_CACHE_ITEMS: usize = 4;
const MAX_STREAM_ENTRY_BYTES: usize = 128 * 1024 * 1024;
const MAX_VRUN_DEPS_BYTES: u64 = 512 * 1024 * 1024;
const FILE_ATTRIBUTE_TEMPORARY: u32 = 0x0000_0100;

pub fn mime_for_ext(ext: &str) -> &'static str {
    match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "ogv" => "video/ogg",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "oga" => "audio/ogg",
        "flac" => "audio/flac",
        "m4a" | "aac" => "audio/mp4",
        "opus" => "audio/opus",
        "pdf" => "application/pdf",
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "xml" => "application/xml; charset=utf-8",
        "txt" | "md" | "log" | "rs" | "py" | "cs" | "cpp" | "c" | "h" | "ini" | "toml" | "yaml" | "yml" => {
            "text/plain; charset=utf-8"
        }
        _ => "application/octet-stream",
    }
}

pub fn is_executable_ext(ext: &str) -> bool {
    matches!(
        ext,
        "exe" | "com" | "bat" | "cmd" | "ps1" | "vbs" | "msi" | "jar" | "scr"
    )
}

#[derive(Clone)]
pub struct CachedStreamEntry {
    pub key: String,
    pub bytes: Arc<Vec<u8>>,
    pub mime: String,
    pub etag: String,
    pub file_name: String,
    pub created: Instant,
}

#[derive(Default)]
struct StreamCacheInner {
    items: VecDeque<CachedStreamEntry>,
    total_bytes: usize,
}

/// Bounded in-memory LRU cache backing zero-disk HTTP Range streaming (`/api/archive/stream`).
#[derive(Clone, Default)]
pub struct RamStreamCache {
    inner: Arc<Mutex<StreamCacheInner>>,
}

impl RamStreamCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get_or_load(
        &self,
        archive_path: &Path,
        entry_path: &str,
        password: &str,
        encoding: Option<&str>,
    ) -> Result<CachedStreamEntry> {
        let norm_entry = normalize_archive_name(entry_path);
        let meta = fs::metadata(archive_path)?;
        let file_len = meta.len();
        let mtime_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let enc_norm = encoding.unwrap_or("auto").trim().to_ascii_lowercase();
        let pw_hash = {
            use sha2::{Digest, Sha256};
            let digest = Sha256::digest(password.as_bytes());
            format!("{:016x}", u64::from_le_bytes(digest[..8].try_into().unwrap_or([0u8; 8])))
        };
        let key = format!(
            "{}::{}::{}::{}::{}::{}",
            archive_path.to_string_lossy(),
            file_len,
            mtime_nanos,
            norm_entry,
            enc_norm,
            pw_hash
        );

        if let Ok(mut g) = self.inner.lock() {
            if let Some(pos) = g.items.iter().position(|x| x.key == key) {
                if g.items[pos].created.elapsed() < Duration::from_secs(300) {
                    let hit = g.items.remove(pos).unwrap();
                    g.items.push_back(hit.clone());
                    return Ok(hit);
                } else if let Some(old) = g.items.remove(pos) {
                    g.total_bytes = g.total_bytes.saturating_sub(old.bytes.len());
                }
            }
        }

        let (bytes, _full_size, truncated) =
            extract_entry_bytes(archive_path, &norm_entry, password, encoding, MAX_STREAM_ENTRY_BYTES)?;
        if truncated {
            return Err(anyhow!("Entry exceeds 128 MB RAM streaming cap; use Virtual Run or Extract."));
        }
        let file_name = norm_entry.rsplit('/').next().unwrap_or(&norm_entry).to_string();
        let ext = Path::new(&file_name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let crc = crc32fast::hash(&bytes);
        let etag = format!("\"{:08x}-{}\"", crc, bytes.len());
        let entry = CachedStreamEntry {
            key,
            bytes: Arc::new(bytes),
            mime: mime_for_ext(&ext).to_string(),
            etag,
            file_name,
            created: Instant::now(),
        };

        if let Ok(mut g) = self.inner.lock() {
            let sz = entry.bytes.len();
            while !g.items.is_empty() && (g.items.len() >= MAX_CACHE_ITEMS || g.total_bytes + sz > MAX_CACHE_BYTES) {
                if let Some(old) = g.items.pop_front() {
                    g.total_bytes = g.total_bytes.saturating_sub(old.bytes.len());
                }
            }
            if sz <= MAX_CACHE_BYTES {
                g.total_bytes += sz;
                g.items.push_back(entry.clone());
            }
        }
        Ok(entry)
    }

    pub fn clear(&self) {
        if let Ok(mut g) = self.inner.lock() {
            g.items.clear();
            g.total_bytes = 0;
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct VRunSessionInfo {
    pub id: String,
    pub archive_path: String,
    pub entry_path: String,
    pub file_name: String,
    pub staged_dir: String,
    pub staged_bytes: u64,
    pub staged_files: usize,
    pub pid: u32,
    pub tracked_process: bool,
    pub ram_cached: bool,
    pub started_at: String,
}

#[derive(Clone)]
pub struct VirtualRunManager {
    sessions: Arc<Mutex<HashMap<String, VRunSessionInfo>>>,
    job_handles: Arc<Mutex<HashMap<String, usize>>>,
    events_tx: Option<tokio::sync::broadcast::Sender<String>>,
}

impl VirtualRunManager {
    pub fn new(events_tx: Option<tokio::sync::broadcast::Sender<String>>) -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            job_handles: Arc::new(Mutex::new(HashMap::new())),
            events_tx,
        }
    }

    pub(crate) fn register_job_handle(&self, id: &str, raw_handle: usize) {
        if raw_handle != 0 {
            if let Ok(mut g) = self.job_handles.lock() {
                g.insert(id.to_string(), raw_handle);
            }
        }
    }

    fn take_and_terminate_job(&self, id: &str) {
        let raw = self.job_handles.lock().ok().and_then(|mut g| g.remove(id));
        if let Some(h) = raw {
            terminate_job_handle(h);
        }
    }

    pub fn list_sessions(&self) -> Vec<VRunSessionInfo> {
        self.sessions
            .lock()
            .map(|g| g.values().cloned().collect())
            .unwrap_or_default()
    }

    fn broadcast_sessions(&self) {
        if let Some(tx) = &self.events_tx {
            let list = self.list_sessions();
            if let Ok(msg) = serde_json::to_string(&serde_json::json!({
                "type": "vrun",
                "sessions": list,
            })) {
                let _ = tx.send(msg);
            }
        }
    }

    /// Remove stale `storm_vrun_<old_pid>_*` directories left behind if a previous process crashed.
    pub fn cleanup_orphaned_dirs() {
        let tmp = std::env::temp_dir();
        let my_pid = std::process::id();
        let Ok(rd) = fs::read_dir(&tmp) else {
            return;
        };
        for item in rd.filter_map(|e| e.ok()) {
            let name = item.file_name().to_string_lossy().to_string();
            let Some(rest) = name.strip_prefix("storm_vrun_") else {
                continue;
            };
            let pid_str = rest.split('_').next().unwrap_or("");
            if let Ok(pid) = pid_str.parse::<u32>() {
                if pid != my_pid && !is_pid_alive(pid) {
                    let _ = fs::remove_dir_all(item.path());
                }
            }
        }
    }

    /// Stage an entry into a RAM-cached (`FILE_ATTRIBUTE_TEMPORARY`) ephemeral sandbox,
    /// without executing it (useful for tests or staging before launch).
    pub fn stage_ephemeral(
        &self,
        archive_path: &Path,
        entry_path: &str,
        password: &str,
        encoding: Option<&str>,
        with_deps: bool,
    ) -> Result<(VRunSessionInfo, PathBuf)> {
        let norm_entry = normalize_archive_name(entry_path);
        let file_name = norm_entry.rsplit('/').next().unwrap_or(&norm_entry).to_string();
        let ext = Path::new(&file_name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let id = format!("vr_{:08x}", rand::random::<u32>());
        let sandbox_dir = std::env::temp_dir().join(format!("storm_vrun_{}_{id}", std::process::id()));
        fs::create_dir_all(&sandbox_dir)?;
        struct SandboxGuard {
            dir: Option<PathBuf>,
        }
        impl Drop for SandboxGuard {
            fn drop(&mut self) {
                if let Some(d) = self.dir.take() {
                    let _ = fs::remove_dir_all(&d);
                }
            }
        }
        let mut sandbox_guard = SandboxGuard {
            dir: Some(sandbox_dir.clone()),
        };
        let sandbox_canon = fs::canonicalize(&sandbox_dir).unwrap_or_else(|_| sandbox_dir.clone());

        let mut staged_files = 0usize;
        let mut staged_bytes = 0u64;
        let target_path: PathBuf;

        // For portable executables inside an archive, optionally co-stage sibling DLLs/assets in the same directory
        let mut did_subtree = false;
        if with_deps && is_executable_ext(&ext) {
            if let Ok(info) = list_archive(archive_path, encoding, password) {
                let parent_prefix = norm_entry
                    .rsplit_once('/')
                    .map(|(p, _)| format!("{p}/"))
                    .unwrap_or_default();
                let siblings: Vec<String> = info
                    .entries
                    .iter()
                    .filter(|e| !e.is_dir && (parent_prefix.is_empty() || e.path.starts_with(&parent_prefix)))
                    .map(|e| e.path.clone())
                    .collect();
                let sib_bytes: u64 = info
                    .entries
                    .iter()
                    .filter(|e| !e.is_dir && (parent_prefix.is_empty() || e.path.starts_with(&parent_prefix)))
                    .map(|e| e.size)
                    .sum();
                if siblings.len() > 1 && sib_bytes <= MAX_VRUN_DEPS_BYTES {
                    let eopts = ExtractOptions {
                        archive_path: archive_path.to_string_lossy().to_string(),
                        dest_dir: sandbox_dir.to_string_lossy().to_string(),
                        smart_extract: false,
                        selected_entries: siblings,
                        password: password.to_string(),
                        encoding: encoding.unwrap_or("auto").to_string(),
                        overwrite: true,
                        profile: ResourceProfile::Turbo,
                        custom_threads: 0,
                        ram_limit_mb: 512,
                        preserve_timestamps: false,
                        delete_archive_after: false,
                    };
                    let (f_cnt, b_cnt) = extract_archive(&eopts, Arc::new(NoopProgress))?;
                    staged_files = f_cnt;
                    staged_bytes = b_cnt;
                    mark_tree_temporary(&sandbox_dir);
                    did_subtree = true;
                }
            }
        }

        if did_subtree {
            target_path = ensure_safe_extract_path(&sandbox_canon, &norm_entry)
                .map_err(|e| anyhow!(e))?;
            if !target_path.exists() {
                let _ = fs::remove_dir_all(&sandbox_dir);
                return Err(anyhow!("Target entry missing after staging: {norm_entry}"));
            }
        } else {
            let (bytes, _orig, truncated) = extract_entry_bytes(
                archive_path,
                &norm_entry,
                password,
                encoding,
                MAX_VRUN_DEPS_BYTES as usize,
            )?;
            if truncated {
                let _ = fs::remove_dir_all(&sandbox_dir);
                return Err(anyhow!("Entry exceeds 512 MB ephemeral run limit"));
            }
            target_path = ensure_safe_extract_path(&sandbox_canon, &norm_entry)
                .map_err(|e| anyhow!(e))?;
            if let Some(p) = target_path.parent() {
                fs::create_dir_all(p)?;
            }
            write_ram_cached_temp_file(&target_path, &bytes)?;
            staged_files = 1;
            staged_bytes = bytes.len() as u64;
        }

        let session = VRunSessionInfo {
            id: id.clone(),
            archive_path: archive_path.to_string_lossy().to_string(),
            entry_path: norm_entry,
            file_name,
            staged_dir: sandbox_dir.to_string_lossy().to_string(),
            staged_bytes,
            staged_files,
            pid: 0,
            tracked_process: false,
            ram_cached: true,
            started_at: chrono::Utc::now().to_rfc3339(),
        };
        if let Ok(mut g) = self.sessions.lock() {
            g.insert(id, session.clone());
        }
        sandbox_guard.dir = None;
        self.broadcast_sessions();
        Ok((session, target_path))
    }

    /// Launch any file directly from an archive in a RAM-cached ephemeral sandbox
    /// with automatic process-tree exit watching and instant zero-footprint cleanup.
    pub fn launch_entry(
        &self,
        archive_path: &Path,
        entry_path: &str,
        password: &str,
        encoding: Option<&str>,
        with_deps: bool,
    ) -> Result<VRunSessionInfo> {
        let (mut session, target_path) =
            self.stage_ephemeral(archive_path, entry_path, password, encoding, with_deps)?;

        match spawn_and_watch_ephemeral(&target_path, &session.id, self.clone()) {
            Ok((pid, tracked)) => {
                session.pid = pid;
                session.tracked_process = tracked;
                if let Ok(mut g) = self.sessions.lock() {
                    if let Some(s) = g.get_mut(&session.id) {
                        s.pid = pid;
                        s.tracked_process = tracked;
                    }
                }
                self.broadcast_sessions();
                Ok(session)
            }
            Err(e) => {
                self.cleanup_session(&session.id);
                Err(e)
            }
        }
    }

    pub fn cleanup_session(&self, id: &str) -> bool {
        self.take_and_terminate_job(id);
        let dir = self
            .sessions
            .lock()
            .ok()
            .and_then(|mut g| g.remove(id))
            .map(|s| PathBuf::from(s.staged_dir));
        let removed = if let Some(d) = dir {
            remove_dir_with_retries(&d)
        } else {
            false
        };
        self.broadcast_sessions();
        removed
    }

    pub fn cleanup_all(&self) -> usize {
        let jobs: Vec<usize> = self
            .job_handles
            .lock()
            .ok()
            .map(|mut g| g.drain().map(|(_, h)| h).collect())
            .unwrap_or_default();
        for h in jobs {
            terminate_job_handle(h);
        }
        let dirs: Vec<PathBuf> = self
            .sessions
            .lock()
            .ok()
            .map(|mut g| g.drain().map(|(_, s)| PathBuf::from(s.staged_dir)).collect())
            .unwrap_or_default();
        let mut cnt = 0usize;
        for d in dirs {
            if remove_dir_with_retries(&d) {
                cnt += 1;
            }
        }
        self.broadcast_sessions();
        cnt
    }

    /// Non-blocking immediate-exit cleanup (Law 69): terminates job objects, performs a single
    /// non-blocking removal pass with zero sleeps, and schedules locked remnants for reboot deletion
    /// so UI shutdown completes in < 50 ms.
    pub fn cleanup_all_fast(&self) -> usize {
        let jobs: Vec<usize> = self
            .job_handles
            .lock()
            .ok()
            .map(|mut g| g.drain().map(|(_, h)| h).collect())
            .unwrap_or_default();
        for h in jobs {
            terminate_job_handle(h);
        }
        let dirs: Vec<PathBuf> = self
            .sessions
            .lock()
            .ok()
            .map(|mut g| g.drain().map(|(_, s)| PathBuf::from(s.staged_dir)).collect())
            .unwrap_or_default();
        let mut cnt = 0usize;
        for d in dirs {
            if !d.exists() || fs::remove_dir_all(&d).is_ok() || !d.exists() {
                cnt += 1;
            } else {
                schedule_delete_on_reboot(&d);
            }
        }
        self.broadcast_sessions();
        cnt
    }
}

#[cfg(target_os = "windows")]
fn schedule_delete_on_reboot(dir: &Path) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    const MOVEFILE_DELAY_UNTIL_REBOOT: u32 = 0x0000_0004;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(
            lp_existing_file_name: *const u16,
            lp_new_file_name: *const u16,
            dw_flags: u32,
        ) -> i32;
    }
    for entry in walkdir::WalkDir::new(dir).contents_first(true).into_iter().filter_map(|e| e.ok()) {
        let p = entry.path();
        if fs::remove_file(p).is_ok() || fs::remove_dir(p).is_ok() {
            continue;
        }
        let w: Vec<u16> = OsStr::new(p).encode_wide().chain(std::iter::once(0)).collect();
        unsafe {
            let _ = MoveFileExW(w.as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT);
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn schedule_delete_on_reboot(_dir: &Path) {}

fn remove_dir_with_retries(dir: &Path) -> bool {
    if !dir.exists() {
        return true;
    }
    for _ in 0..12 {
        if fs::remove_dir_all(dir).is_ok() || !dir.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    !dir.exists()
}

fn write_ram_cached_temp_file(path: &Path, data: &[u8]) -> Result<()> {
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.attributes(FILE_ATTRIBUTE_TEMPORARY);
    }
    let mut f = opts.open(path)?;
    f.write_all(data)?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn mark_tree_temporary(dir: &Path) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::SetFileAttributesW;

    for e in walkdir::WalkDir::new(dir).into_iter().filter_map(|x| x.ok()) {
        if e.file_type().is_file() {
            let w: Vec<u16> = OsStr::new(e.path())
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            unsafe {
                let _ = SetFileAttributesW(w.as_ptr(), FILE_ATTRIBUTE_TEMPORARY);
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn mark_tree_temporary(_dir: &Path) {}

#[cfg(target_os = "windows")]
fn is_pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    const STILL_ACTIVE: u32 = 259;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0 && code == STILL_ACTIVE;
        CloseHandle(h);
        ok
    }
}

#[cfg(not(target_os = "windows"))]
fn is_pid_alive(_pid: u32) -> bool {
    false
}

#[cfg(target_os = "windows")]
fn terminate_job_handle(raw: usize) {
    if raw == 0 {
        return;
    }
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    #[link(name = "kernel32")]
    extern "system" {
        fn TerminateJobObject(h_job: HANDLE, u_exit_code: u32) -> i32;
    }
    unsafe {
        let hj = raw as HANDLE;
        let _ = TerminateJobObject(hj, 0);
        CloseHandle(hj);
    }
}

#[cfg(not(target_os = "windows"))]
fn terminate_job_handle(_raw: usize) {}

#[cfg(target_os = "windows")]
fn spawn_and_watch_ephemeral(
    target_path: &Path,
    session_id: &str,
    mgr: VirtualRunManager,
) -> Result<(u32, bool)> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, GetProcessId, WaitForSingleObject, INFINITE, PROCESS_INFORMATION,
        STARTUPINFOW,
    };
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    #[repr(C)]
    #[allow(non_snake_case)]
    struct JobBasicLimit {
        PerProcessUserTimeLimit: i64,
        PerJobUserTimeLimit: i64,
        LimitFlags: u32,
        MinimumWorkingSetSize: usize,
        MaximumWorkingSetSize: usize,
        ActiveProcessLimit: u32,
        Affinity: usize,
        PriorityClass: u32,
        SchedulingClass: u32,
    }

    #[repr(C)]
    #[allow(non_snake_case)]
    struct IoCounters {
        ReadOperationCount: u64,
        WriteOperationCount: u64,
        OtherOperationCount: u64,
        ReadTransferCount: u64,
        WriteTransferCount: u64,
        OtherTransferCount: u64,
    }

    #[repr(C)]
    #[allow(non_snake_case)]
    struct JobExtendedLimit {
        BasicLimitInformation: JobBasicLimit,
        IoInfo: IoCounters,
        ProcessMemoryLimit: usize,
        JobMemoryLimit: usize,
        PeakProcessMemoryUsed: usize,
        PeakJobMemoryUsed: usize,
    }

    #[repr(C)]
    #[allow(non_snake_case)]
    struct JobAssocCompletionPort {
        CompletionKey: *mut core::ffi::c_void,
        CompletionPort: HANDLE,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(lp_attrs: *const core::ffi::c_void, lp_name: *const u16) -> HANDLE;
        fn AssignProcessToJobObject(h_job: HANDLE, h_proc: HANDLE) -> i32;
        fn SetInformationJobObject(
            h_job: HANDLE,
            info_class: u32,
            lp_info: *const core::ffi::c_void,
            cb_len: u32,
        ) -> i32;
        fn CreateIoCompletionPort(
            file_handle: HANDLE,
            existing_port: HANDLE,
            completion_key: usize,
            num_threads: u32,
        ) -> HANDLE;
        fn GetQueuedCompletionStatus(
            completion_port: HANDLE,
            lp_num_bytes: *mut u32,
            lp_key: *mut usize,
            lp_overlapped: *mut *mut core::ffi::c_void,
            dw_ms: u32,
        ) -> i32;
    }

    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    const JOB_OBJECT_ASSOCIATE_COMPLETION_PORT: u32 = 7;
    const JOB_OBJECT_EXTENDED_LIMIT_INFO: u32 = 9;
    const JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO: u32 = 4;

    let to_w = |s: &OsStr| -> Vec<u16> { s.encode_wide().chain(std::iter::once(0)).collect() };
    let ext = target_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let work_dir = target_path.parent().unwrap_or_else(|| Path::new("."));

    let (h_proc, pid): (HANDLE, u32) = if ext == "exe" {
        let app_w = to_w(target_path.as_os_str());
        let dir_w = to_w(work_dir.as_os_str());
        let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            CreateProcessW(
                app_w.as_ptr(),
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                0,
                0,
                ptr::null(),
                dir_w.as_ptr(),
                &si,
                &mut pi,
            )
        };
        if ok == 0 {
            return Err(anyhow!("Failed to start executable: {}", std::io::Error::last_os_error()));
        }
        unsafe { CloseHandle(pi.hThread) };
        (pi.hProcess, pi.dwProcessId)
    } else {
        let file_w = to_w(target_path.as_os_str());
        let dir_w = to_w(work_dir.as_os_str());
        let verb_w = to_w(OsStr::new("open"));
        let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        sei.lpVerb = verb_w.as_ptr();
        sei.lpFile = file_w.as_ptr();
        sei.lpDirectory = dir_w.as_ptr();
        sei.nShow = SW_SHOWNORMAL as i32;
        let ok = unsafe { ShellExecuteExW(&mut sei) };
        if ok == 0 {
            return Err(anyhow!("Failed to launch file: {}", std::io::Error::last_os_error()));
        }
        let pid = if !sei.hProcess.is_null() {
            unsafe { GetProcessId(sei.hProcess) }
        } else {
            0
        };
        (sei.hProcess, pid)
    };

    if h_proc.is_null() {
        // Handed off to existing OS app via DDE/COM (e.g. Photos/Browser): keep tracked until manual cleanup or app exit
        return Ok((0, false));
    }

    let h_job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    let mut h_iocp: HANDLE = ptr::null_mut();
    let mut job_attached = false;

    if !h_job.is_null() {
        let mut ext_lim: JobExtendedLimit = unsafe { std::mem::zeroed() };
        ext_lim.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        unsafe {
            let _ = SetInformationJobObject(
                h_job,
                JOB_OBJECT_EXTENDED_LIMIT_INFO,
                &ext_lim as *const _ as *const core::ffi::c_void,
                std::mem::size_of::<JobExtendedLimit>() as u32,
            );
        }
        h_iocp = unsafe { CreateIoCompletionPort(INVALID_HANDLE_VALUE, ptr::null_mut(), 0, 1) };
        if !h_iocp.is_null() {
            let assoc = JobAssocCompletionPort {
                CompletionKey: h_job,
                CompletionPort: h_iocp,
            };
            let ok_port = unsafe {
                SetInformationJobObject(
                    h_job,
                    JOB_OBJECT_ASSOCIATE_COMPLETION_PORT,
                    &assoc as *const _ as *const core::ffi::c_void,
                    std::mem::size_of::<JobAssocCompletionPort>() as u32,
                )
            };
            if ok_port == 0 {
                unsafe { CloseHandle(h_iocp) };
                h_iocp = ptr::null_mut();
            }
        }
        job_attached = unsafe { AssignProcessToJobObject(h_job, h_proc) != 0 };
        if !job_attached {
            if !h_iocp.is_null() {
                unsafe { CloseHandle(h_iocp) };
                h_iocp = ptr::null_mut();
            }
            unsafe { CloseHandle(h_job) };
        }
    }

    let h_proc_raw = h_proc as usize;
    let h_job_raw = if job_attached { h_job as usize } else { 0usize };
    let h_iocp_raw = h_iocp as usize;
    let sid = session_id.to_string();

    if h_job_raw != 0 {
        mgr.register_job_handle(&sid, h_job_raw);
    }

    std::thread::spawn(move || unsafe {
        let hp = h_proc_raw as HANDLE;
        if h_job_raw != 0 && h_iocp_raw != 0 {
            let hiocp = h_iocp_raw as HANDLE;
            let mut msg_id = 0u32;
            let mut key = 0usize;
            let mut ov: *mut core::ffi::c_void = ptr::null_mut();
            loop {
                let ok = GetQueuedCompletionStatus(hiocp, &mut msg_id, &mut key, &mut ov, INFINITE);
                if ok == 0 || msg_id == JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO {
                    break;
                }
            }
            CloseHandle(hiocp);
            CloseHandle(hp);
        } else {
            let _ = WaitForSingleObject(hp, INFINITE);
            CloseHandle(hp);
        }
        // cleanup_session closes & terminates job handle (if still registered) and removes sandbox dir
        mgr.cleanup_session(&sid);
    });

    Ok((pid, true))
}

#[cfg(not(target_os = "windows"))]
fn spawn_and_watch_ephemeral(
    target_path: &Path,
    _session_id: &str,
    _mgr: VirtualRunManager,
) -> Result<(u32, bool)> {
    let _ = open::that(target_path);
    Ok((0, false))
}
