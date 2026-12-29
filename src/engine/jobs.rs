use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use chrono::Utc;
use sysinfo::System;
use tokio::sync::broadcast;

use crate::engine::codecs::{extract_archive, pack_archive, test_archive};
use crate::engine::zip_fast::ProgressSink;
use crate::models::{ExtractOptions, JobSnapshot, JobStatus, PackOptions, SpeedSample};

struct JobControl {
    cancelled: AtomicBool,
    paused: Mutex<bool>,
    cond: Condvar,
}

impl JobControl {
    fn new() -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            paused: Mutex::new(false),
            cond: Condvar::new(),
        }
    }

    fn set_paused(&self, p: bool) {
        if let Ok(mut g) = self.paused.lock() {
            *g = p;
            if !p {
                self.cond.notify_all();
            }
        }
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.set_paused(false);
    }

    fn wait_and_check(&self) -> bool {
        if self.cancelled.load(Ordering::Acquire) {
            return false;
        }
        if let Ok(mut g) = self.paused.lock() {
            while *g && !self.cancelled.load(Ordering::Acquire) {
                g = self.cond.wait(g).unwrap_or_else(|e| e.into_inner());
            }
        }
        !self.cancelled.load(Ordering::Acquire)
    }
}

struct SinkAdapter {
    id: String,
    manager: JobManager,
    ctrl: Arc<JobControl>,
    start: Instant,
    last_emit_ms: AtomicU64,
    last_bytes: AtomicU64,
    output_bytes: AtomicU64,
}

impl ProgressSink for SinkAdapter {
    #[inline]
    fn on_output_bytes(&self, out_bytes: u64) {
        self.output_bytes.store(out_bytes, Ordering::Relaxed);
    }

    #[inline]
    fn check_control(&self) -> bool {
        let ok = self.ctrl.wait_and_check();
        if !ok {
            self.manager.update_status(&self.id, JobStatus::Cancelled, "Cancelled");
        }
        ok
    }

    #[inline]
    fn on_progress(&self, bytes_done: u64, bytes_total: u64, files_done: usize, files_total: usize, current: &str) {
        // Lock-free ~2 ns guard skips 99.9% of calls on hot worker/writer loops!
        let elapsed_ms = self.start.elapsed().as_millis() as u64;
        let prev_ms = self.last_emit_ms.load(Ordering::Relaxed);
        let is_done = bytes_total > 0 && bytes_done >= bytes_total;
        if !is_done && elapsed_ms.saturating_sub(prev_ms) < 80 {
            return;
        }
        if self
            .last_emit_ms
            .compare_exchange(prev_ms, elapsed_ms, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
            && !is_done
        {
            return;
        }

        let dt_s = (elapsed_ms.saturating_sub(prev_ms) as f64 / 1000.0).max(0.001);
        let prev_b = self.last_bytes.swap(bytes_done, Ordering::Relaxed);
        let inst_mb_s = (bytes_done.saturating_sub(prev_b) as f64 / (1024.0 * 1024.0)) / dt_s;
        let elapsed_s = (elapsed_ms as f64 / 1000.0).max(0.001);
        let avg_mb_s = (bytes_done as f64 / (1024.0 * 1024.0)) / elapsed_s;
        let out_b = self.output_bytes.load(Ordering::Relaxed);
        let pct = if bytes_total > 0 {
            (bytes_done as f64 / bytes_total as f64 * 100.0).clamp(0.0, 100.0)
        } else if files_total > 0 {
            (files_done as f64 / files_total as f64 * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let eta_ms = if avg_mb_s > 0.05 && bytes_total > bytes_done {
            let rem_mb = (bytes_total - bytes_done) as f64 / (1024.0 * 1024.0);
            ((rem_mb / avg_mb_s) * 1000.0) as u64
        } else {
            0
        };

        let (cpu_pct, ram_mb) = self.manager.sample_sys();
        self.manager.update_progress(
            &self.id,
            bytes_done,
            bytes_total,
            files_done,
            files_total,
            current,
            pct,
            inst_mb_s,
            avg_mb_s,
            out_b,
            elapsed_ms,
            eta_ms,
            cpu_pct,
            ram_mb,
        );
    }
}

struct QueueGate {
    active: Mutex<usize>,
    cond: Condvar,
    max_concurrent: AtomicUsize,
}

impl QueueGate {
    fn new(limit: usize) -> Self {
        Self {
            active: Mutex::new(0),
            cond: Condvar::new(),
            max_concurrent: AtomicUsize::new(limit.clamp(1, 8)),
        }
    }

    fn set_limit(&self, limit: usize) {
        self.max_concurrent.store(limit.clamp(1, 8), Ordering::Relaxed);
        self.cond.notify_all();
    }

    fn acquire(&self, ctrl: &JobControl) -> bool {
        let mut g = self.active.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if ctrl.cancelled.load(Ordering::Acquire) {
                return false;
            }
            if *g < self.max_concurrent.load(Ordering::Relaxed) {
                *g += 1;
                return true;
            }
            g = self.cond.wait_timeout(g, std::time::Duration::from_millis(250))
                .map(|r| r.0)
                .unwrap_or_else(|e| e.into_inner().0);
        }
    }

    fn release(&self) {
        let mut g = self.active.lock().unwrap_or_else(|e| e.into_inner());
        *g = g.saturating_sub(1);
        self.cond.notify_all();
    }
}

#[derive(Clone)]
pub struct JobManager {
    jobs: Arc<Mutex<Vec<JobSnapshot>>>,
    controls: Arc<Mutex<HashMap<String, Arc<JobControl>>>>,
    cpu_pct_x10: Arc<AtomicU32>,
    ram_mb_x10: Arc<AtomicU32>,
    gate: Arc<QueueGate>,
    events_tx: broadcast::Sender<String>,
}

impl JobManager {
    pub fn new(events_tx: broadcast::Sender<String>) -> Self {
        let cpu_pct_x10 = Arc::new(AtomicU32::new(0));
        let ram_mb_x10 = Arc::new(AtomicU32::new(0));

        // Single background telemetry sampler thread (500 ms tick) -> zero Mutex contention on worker threads!
        let cpu_c = cpu_pct_x10.clone();
        let ram_c = ram_mb_x10.clone();
        let tx_c = events_tx.clone();
        std::thread::spawn(move || {
            let mut sys = System::new_all();
            let pid = sysinfo::get_current_pid().ok();
            let mut tick = 0u64;
            loop {
                sys.refresh_cpu_usage();
                sys.refresh_memory();
                let cpu = sys.global_cpu_usage();
                let ram_mb = pid
                    .and_then(|p| sys.process(p))
                    .map(|pr| pr.memory() as f64 / (1024.0 * 1024.0))
                    .unwrap_or(0.0);
                cpu_c.store((cpu.max(0.0) * 10.0) as u32, Ordering::Relaxed);
                ram_c.store((ram_mb.max(0.0) * 10.0) as u32, Ordering::Relaxed);

                tick += 1;
                if tick % 4 == 0 {
                    if let Ok(payload) = serde_json::to_string(&serde_json::json!({
                        "type": "telemetry",
                        "cpu_pct": (cpu * 10.0).round() / 10.0,
                        "ram_mb": (ram_mb * 10.0).round() / 10.0,
                    })) {
                        let _ = tx_c.send(payload);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        });

        Self {
            jobs: Arc::new(Mutex::new(Vec::new())),
            controls: Arc::new(Mutex::new(HashMap::new())),
            cpu_pct_x10,
            ram_mb_x10,
            gate: Arc::new(QueueGate::new(2)),
            events_tx,
        }
    }

    pub fn set_max_concurrent(&self, n: usize) {
        self.gate.set_limit(n);
    }

    #[inline]
    pub fn sample_sys(&self) -> (f32, f64) {
        (
            self.cpu_pct_x10.load(Ordering::Relaxed) as f32 / 10.0,
            self.ram_mb_x10.load(Ordering::Relaxed) as f64 / 10.0,
        )
    }

    pub fn snapshot(&self) -> Vec<JobSnapshot> {
        self.jobs.lock().map(|v| v.clone()).unwrap_or_default()
    }

    pub fn active_count(&self) -> usize {
        self.jobs
            .lock()
            .map(|list| list.iter().filter(|j| matches!(j.status, JobStatus::Running | JobStatus::Paused | JobStatus::Queued)).count())
            .unwrap_or(0)
    }

    fn emit(&self) {
        let snap = self.snapshot();
        if let Ok(payload) = serde_json::to_string(&serde_json::json!({
            "type": "jobs",
            "jobs": snap,
        })) {
            let _ = self.events_tx.send(payload);
        }
    }

    fn register_job(&self, kind: &str, title: String, source: String, target: String, format: String) -> (String, Arc<JobControl>) {
        let id = format!("job_{}_{}", Utc::now().timestamp_millis(), rand::random::<u16>());
        let ctrl = Arc::new(JobControl::new());
        let job = JobSnapshot {
            id: id.clone(),
            kind: kind.to_string(),
            title,
            source,
            target,
            format,
            status: JobStatus::Queued,
            progress_pct: 0.0,
            bytes_done: 0,
            bytes_total: 0,
            files_done: 0,
            files_total: 0,
            current_file: String::new(),
            speed_mb_s: 0.0,
            avg_speed_mb_s: 0.0,
            ratio_pct: 0.0,
            elapsed_ms: 0,
            eta_ms: 0,
            output_size: 0,
            error: String::new(),
            warnings: Vec::new(),
            speed_history: Vec::new(),
            created_at: Utc::now().to_rfc3339(),
        };
        if let Ok(mut list) = self.jobs.lock() {
            list.insert(0, job);
            if list.len() > 50 {
                list.truncate(50);
            }
        }
        if let Ok(mut ctrls) = self.controls.lock() {
            ctrls.insert(id.clone(), ctrl.clone());
        }
        self.emit();
        (id, ctrl)
    }

    #[allow(clippy::too_many_arguments)]
    fn update_progress(
        &self,
        id: &str,
        bytes_done: u64,
        bytes_total: u64,
        files_done: usize,
        files_total: usize,
        current: &str,
        pct: f64,
        speed_mb_s: f64,
        avg_mb_s: f64,
        output_size: u64,
        elapsed_ms: u64,
        eta_ms: u64,
        cpu_pct: f32,
        ram_mb: f64,
    ) {
        if let Ok(mut list) = self.jobs.lock() {
            if let Some(j) = list.iter_mut().find(|x| x.id == id) {
                j.bytes_done = bytes_done;
                j.bytes_total = bytes_total;
                j.files_done = files_done;
                j.files_total = files_total;
                j.current_file = current.to_string();
                j.progress_pct = pct;
                j.speed_mb_s = speed_mb_s;
                j.avg_speed_mb_s = avg_mb_s;
                j.output_size = output_size;
                j.ratio_pct = if bytes_done > 0 && output_size > 0 {
                    (output_size as f64 / bytes_done as f64) * 100.0
                } else {
                    0.0
                };
                j.elapsed_ms = elapsed_ms;
                j.eta_ms = eta_ms;
                j.speed_history.push(SpeedSample {
                    ts_ms: elapsed_ms,
                    mb_s: speed_mb_s.max(avg_mb_s * 0.25),
                    cpu_pct,
                    ram_mb,
                });
                if j.speed_history.len() > 120 {
                    j.speed_history.remove(0);
                }
            }
        }
        self.emit();
    }

    fn update_status(&self, id: &str, status: JobStatus, err: &str) {
        if let Ok(mut list) = self.jobs.lock() {
            if let Some(j) = list.iter_mut().find(|x| x.id == id) {
                j.status = status;
                if status == JobStatus::Completed {
                    j.progress_pct = 100.0;
                    j.eta_ms = 0;
                }
                if !err.is_empty() {
                    j.error = err.to_string();
                }
            }
        }
        self.emit();
    }

    fn finalize_job(&self, id: &str, status: JobStatus, out_size: u64, elapsed_ms: u64, err: String) {
        if let Ok(mut list) = self.jobs.lock() {
            if let Some(j) = list.iter_mut().find(|x| x.id == id) {
                j.status = status;
                j.elapsed_ms = elapsed_ms;
                if out_size > 0 {
                    j.output_size = out_size;
                    if j.bytes_total > 0 {
                        j.ratio_pct = out_size as f64 / j.bytes_total as f64 * 100.0;
                    }
                }
                if status == JobStatus::Completed {
                    j.progress_pct = 100.0;
                    j.eta_ms = 0;
                    let total_mb = j.bytes_total.max(out_size) as f64 / (1024.0 * 1024.0);
                    let secs = (elapsed_ms as f64 / 1000.0).max(0.001);
                    j.avg_speed_mb_s = total_mb / secs;
                }
                j.error = err;
            }
        }
        if let Ok(mut ctrls) = self.controls.lock() {
            ctrls.remove(id);
        }
        self.emit();
    }

    pub fn spawn_pack(&self, opts: PackOptions) -> String {
        let out_name = std::path::Path::new(&opts.output_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("archive")
            .to_string();
        let src_label = if opts.sources.len() == 1 {
            opts.sources[0].clone()
        } else {
            format!("{}", opts.sources.len())
        };
        let fmt_tag = if opts.sfx { "sfx".to_string() } else { opts.format.clone() };
        let (id, ctrl) = self.register_job("pack", out_name, src_label, opts.output_path.clone(), fmt_tag);
        let mgr = self.clone();
        let job_id = id.clone();

        std::thread::spawn(move || {
            struct GateGuard(Arc<QueueGate>);
            impl Drop for GateGuard {
                fn drop(&mut self) {
                    self.0.release();
                }
            }
            if !mgr.gate.acquire(&ctrl) {
                mgr.finalize_job(&job_id, JobStatus::Cancelled, 0, 0, "Cancelled".to_string());
                return;
            }
            let _gate_guard = GateGuard(mgr.gate.clone());
            mgr.update_status(&job_id, JobStatus::Running, "");
            let start = Instant::now();
            let sink = Arc::new(SinkAdapter {
                id: job_id.clone(),
                manager: mgr.clone(),
                ctrl: ctrl.clone(),
                start,
                last_emit_ms: AtomicU64::new(0),
                last_bytes: AtomicU64::new(0),
                output_bytes: AtomicU64::new(0),
            });
            let pack_res = if opts.sfx {
                crate::engine::sfx::create_sfx_archive(&opts, sink.clone())
            } else {
                pack_archive(&opts, sink.clone())
            };
            match pack_res {
                Ok(out_sz) => {
                    let mut err_msg = String::new();
                    let mut st = JobStatus::Completed;
                    if opts.verify_after_pack && !opts.sfx {
                        match test_archive(
                            std::path::Path::new(&opts.output_path),
                            &opts.password,
                            opts.profile,
                            Arc::new(crate::engine::zip_fast::NoopProgress),
                        ) {
                            Ok((_c, errs)) if errs.is_empty() => {}
                            Ok((_c, errs)) => {
                                st = JobStatus::Failed;
                                err_msg = errs.join("; ");
                            }
                            Err(e) => {
                                st = JobStatus::Failed;
                                err_msg = format!("Post-pack verification failed: {e}");
                            }
                        }
                    }
                    if st == JobStatus::Completed && opts.delete_sources_after {
                        for s in &opts.sources {
                            let p = std::path::Path::new(s);
                            if p.is_dir() {
                                let _ = std::fs::remove_dir_all(p);
                            } else if p.is_file() {
                                let _ = std::fs::remove_file(p);
                            }
                        }
                    }
                    mgr.finalize_job(&job_id, st, out_sz, start.elapsed().as_millis() as u64, err_msg);
                }
                Err(e) => {
                    let st = if e.to_string().contains("Cancelled") { JobStatus::Cancelled } else { JobStatus::Failed };
                    mgr.finalize_job(&job_id, st, 0, start.elapsed().as_millis() as u64, e.to_string());
                }
            }
        });
        id
    }

    pub fn spawn_extract(&self, opts: ExtractOptions) -> String {
        let name = std::path::Path::new(&opts.archive_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("archive")
            .to_string();
        let (id, ctrl) = self.register_job("extract", name, opts.archive_path.clone(), opts.dest_dir.clone(), "extract".to_string());
        let mgr = self.clone();
        let job_id = id.clone();

        std::thread::spawn(move || {
            struct GateGuard(Arc<QueueGate>);
            impl Drop for GateGuard {
                fn drop(&mut self) {
                    self.0.release();
                }
            }
            if !mgr.gate.acquire(&ctrl) {
                mgr.finalize_job(&job_id, JobStatus::Cancelled, 0, 0, "Cancelled".to_string());
                return;
            }
            let _gate_guard = GateGuard(mgr.gate.clone());
            mgr.update_status(&job_id, JobStatus::Running, "");
            let start = Instant::now();
            let sink = Arc::new(SinkAdapter {
                id: job_id.clone(),
                manager: mgr.clone(),
                ctrl: ctrl.clone(),
                start,
                last_emit_ms: AtomicU64::new(0),
                last_bytes: AtomicU64::new(0),
                output_bytes: AtomicU64::new(0),
            });
            match extract_archive(&opts, sink) {
                Ok((_fc, bytes)) => mgr.finalize_job(&job_id, JobStatus::Completed, bytes, start.elapsed().as_millis() as u64, String::new()),
                Err(e) => {
                    let st = if e.to_string().contains("Cancelled") { JobStatus::Cancelled } else { JobStatus::Failed };
                    mgr.finalize_job(&job_id, st, 0, start.elapsed().as_millis() as u64, e.to_string());
                }
            }
        });
        id
    }

    /// Atomic single-job batch archive conversion: extracts to `tmp_dir`, packs to target format,
    /// and removes `tmp_dir` ONLY after `pack_archive` completes (eliminates temp-dir race!).
    pub fn spawn_convert(&self, extract_opts: ExtractOptions, pack_opts: PackOptions, tmp_dir: std::path::PathBuf) -> String {
        let out_name = std::path::Path::new(&pack_opts.output_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("archive")
            .to_string();
        let (id, ctrl) = self.register_job(
            "convert",
            out_name,
            extract_opts.archive_path.clone(),
            pack_opts.output_path.clone(),
            pack_opts.format.clone(),
        );
        let mgr = self.clone();
        let job_id = id.clone();

        std::thread::spawn(move || {
            struct TempGuard(std::path::PathBuf);
            impl Drop for TempGuard {
                fn drop(&mut self) {
                    let _ = std::fs::remove_dir_all(&self.0);
                }
            }
            let _guard = TempGuard(tmp_dir);

            struct GateGuard(Arc<QueueGate>);
            impl Drop for GateGuard {
                fn drop(&mut self) {
                    self.0.release();
                }
            }
            if !mgr.gate.acquire(&ctrl) {
                mgr.finalize_job(&job_id, JobStatus::Cancelled, 0, 0, "Cancelled".to_string());
                return;
            }
            let _gate_guard = GateGuard(mgr.gate.clone());
            mgr.update_status(&job_id, JobStatus::Running, "");
            let start = Instant::now();
            let sink = Arc::new(SinkAdapter {
                id: job_id.clone(),
                manager: mgr.clone(),
                ctrl: ctrl.clone(),
                start,
                last_emit_ms: AtomicU64::new(0),
                last_bytes: AtomicU64::new(0),
                output_bytes: AtomicU64::new(0),
            });
            let res = match extract_archive(&extract_opts, sink.clone()) {
                Ok(_) => pack_archive(&pack_opts, sink),
                Err(e) => Err(e),
            };
            drop(_guard);
            match res {
                Ok(out_sz) => {
                    mgr.finalize_job(&job_id, JobStatus::Completed, out_sz, start.elapsed().as_millis() as u64, String::new());
                }
                Err(e) => {
                    let st = if e.to_string().contains("Cancelled") { JobStatus::Cancelled } else { JobStatus::Failed };
                    mgr.finalize_job(&job_id, st, 0, start.elapsed().as_millis() as u64, e.to_string());
                }
            }
        });
        id
    }

    pub fn spawn_test(&self, archive_path: String, password: String, profile: crate::engine::scheduler::ResourceProfile) -> String {
        let name = std::path::Path::new(&archive_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("archive")
            .to_string();
        let (id, ctrl) = self.register_job("test", name, archive_path.clone(), "CRC32".to_string(), "test".to_string());
        let mgr = self.clone();
        let job_id = id.clone();

        std::thread::spawn(move || {
            struct GateGuard(Arc<QueueGate>);
            impl Drop for GateGuard {
                fn drop(&mut self) {
                    self.0.release();
                }
            }
            if !mgr.gate.acquire(&ctrl) {
                mgr.finalize_job(&job_id, JobStatus::Cancelled, 0, 0, "Cancelled".to_string());
                return;
            }
            let _gate_guard = GateGuard(mgr.gate.clone());
            mgr.update_status(&job_id, JobStatus::Running, "");
            let start = Instant::now();
            let sink = Arc::new(SinkAdapter {
                id: job_id.clone(),
                manager: mgr.clone(),
                ctrl,
                start,
                last_emit_ms: AtomicU64::new(0),
                last_bytes: AtomicU64::new(0),
                output_bytes: AtomicU64::new(0),
            });
            match test_archive(std::path::Path::new(&archive_path), &password, profile, sink) {
                Ok((_count, errs)) if errs.is_empty() => {
                    mgr.finalize_job(&job_id, JobStatus::Completed, 0, start.elapsed().as_millis() as u64, String::new());
                }
                Ok((_count, errs)) => {
                    mgr.finalize_job(&job_id, JobStatus::Failed, 0, start.elapsed().as_millis() as u64, errs.join("; "));
                }
                Err(e) => {
                    mgr.finalize_job(&job_id, JobStatus::Failed, 0, start.elapsed().as_millis() as u64, e.to_string());
                }
            }
        });
        id
    }

    pub fn pause_job(&self, id: &str) {
        if let Ok(ctrls) = self.controls.lock() {
            if let Some(c) = ctrls.get(id) {
                c.set_paused(true);
                self.update_status(id, JobStatus::Paused, "");
            }
        }
    }

    pub fn resume_job(&self, id: &str) {
        if let Ok(ctrls) = self.controls.lock() {
            if let Some(c) = ctrls.get(id) {
                c.set_paused(false);
                self.update_status(id, JobStatus::Running, "");
            }
        }
    }

    pub fn cancel_job(&self, id: &str) {
        if let Ok(ctrls) = self.controls.lock() {
            if let Some(c) = ctrls.get(id) {
                c.cancel();
            }
        }
    }

    /// Atomically flag every Running/Paused/Queued job as cancelled and wake any blocked workers
    /// so immediate exit (Law 69) stops background work cleanly without hanging.
    pub fn cancel_all(&self) {
        if let Ok(ctrls) = self.controls.lock() {
            for c in ctrls.values() {
                c.cancel();
            }
        }
        self.gate.cond.notify_all();
        if let Ok(mut list) = self.jobs.lock() {
            for j in list.iter_mut() {
                if matches!(j.status, JobStatus::Running | JobStatus::Paused | JobStatus::Queued) {
                    j.status = JobStatus::Cancelled;
                    if j.error.is_empty() {
                        j.error = "Cancelled".to_string();
                    }
                }
            }
        }
        self.emit();
    }

    pub fn pause_all(&self) {
        let ids: Vec<String> = self.controls.lock().map(|m| m.keys().cloned().collect()).unwrap_or_default();
        for id in ids {
            self.pause_job(&id);
        }
    }

    pub fn resume_all(&self) {
        let ids: Vec<String> = self.controls.lock().map(|m| m.keys().cloned().collect()).unwrap_or_default();
        for id in ids {
            self.resume_job(&id);
        }
    }

    pub fn clear_finished(&self) {
        if let Ok(mut list) = self.jobs.lock() {
            list.retain(|j| matches!(j.status, JobStatus::Running | JobStatus::Paused | JobStatus::Queued));
        }
        self.emit();
    }

    pub fn overall_progress(&self) -> (u64, u64) {
        if let Ok(list) = self.jobs.lock() {
            let active: Vec<&JobSnapshot> = list
                .iter()
                .filter(|j| matches!(j.status, JobStatus::Running | JobStatus::Paused))
                .collect();
            if active.is_empty() {
                return (0, 0);
            }
            let sum_pct: f64 = active.iter().map(|j| j.progress_pct).sum();
            let avg = (sum_pct / active.len() as f64).round() as u64;
            return (avg.min(100), 100);
        }
        (0, 0)
    }
}
