use std::convert::Infallible;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Query, Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, COOKIE, SET_COOKIE};
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use rand::Rng;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::broadcast;

use crate::engine::codecs::{list_archive, preview_entry};
use crate::engine::entropy::{detect_format, format_catalog, ArchiveFormat, ALL_ASSOCIATED_EXTENSIONS, RECOMMENDED_EXTENSIONS};
use crate::engine::jobs::JobManager;
use crate::engine::scheduler::ResourceProfile;
use crate::engine::tools::{analyze_archive, compare_archives, compute_hashes, run_live_benchmark, scan_archive_defender, search_archive_content};
use crate::engine::zip_fast::{
    add_files_to_zip, delete_zip_entries, join_split_volumes, rename_zip_entry, repair_zip,
    set_zip_comment, split_file_into_volumes,
};
use crate::models::{AppSettings, ExtractOptions, FsEntry, PackOptions, SystemInfo, UpdateInfo, UserEvent, VaultEntry};
use crate::storage;
use crate::updater;
use crate::win_shell;

const UI_INDEX_HTML: &str = include_str!("../ui/index.html");
const UI_STYLES_CSS: &str = include_str!("../ui/styles.css");
const UI_I18N_JS: &str = include_str!("../ui/i18n.js");
const UI_CHARTS_JS: &str = include_str!("../ui/charts.js");
const UI_GUIDE_JS: &str = include_str!("../ui/guide.js");
const UI_APP_JS: &str = include_str!("../ui/app.js");
const ICON_PNG_BYTES: &[u8] = include_bytes!("../assets/icon_128.png");

const INDEX_CSP: &str = "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none';";

pub type EventCb = Arc<dyn Fn(UserEvent) + Send + Sync>;

#[derive(Clone)]
pub struct AppState {
    pub settings: Arc<Mutex<AppSettings>>,
    pub jobs: JobManager,
    pub events_tx: broadcast::Sender<String>,
    pub token: String,
    pub on_event: Option<EventCb>,
    pub http_client: reqwest::Client,
    pub last_update: Arc<Mutex<Option<UpdateInfo>>>,
    pub headless: bool,
}

pub fn generate_token() -> String {
    let mut b = [0u8; 24];
    rand::rng().fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn check_auth(req: &Request, state: &AppState) -> bool {
    if state.headless {
        return true;
    }
    let path = req.uri().path();
    if path == "/" || path.starts_with("/ui/") || path == "/icon.png" || path.starts_with("/assets/") {
        return true;
    }
    if let Some(h) = req.headers().get("x-storm-token").and_then(|v| v.to_str().ok()) {
        if h == state.token {
            return true;
        }
    }
    if let Some(c) = req.headers().get(COOKIE).and_then(|v| v.to_str().ok()) {
        for part in c.split(';') {
            let p = part.trim();
            if let Some(val) = p.strip_prefix("storm_arc_tok=") {
                if val == state.token {
                    return true;
                }
            }
        }
    }
    if let Some(q) = req.uri().query() {
        for pair in q.split('&') {
            if let Some(val) = pair.strip_prefix("token=") {
                if val == state.token {
                    return true;
                }
            }
        }
    }
    false
}

async fn auth_mw(State(state): State<AppState>, req: Request, next: Next) -> Response {
    if !check_auth(&req, &state) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    next.run(req).await
}

fn emit_host(state: &AppState, ev: UserEvent) {
    if let Some(cb) = &state.on_event {
        cb(ev);
    }
}

async fn serve_index(State(state): State<AppState>) -> Response {
    let mut resp = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "text/html; charset=utf-8")
        .header(CACHE_CONTROL, "no-store")
        .header("Content-Security-Policy", INDEX_CSP)
        .body(Body::from(UI_INDEX_HTML))
        .unwrap();
    let cookie = format!("storm_arc_tok={}; HttpOnly; SameSite=Strict; Path=/", state.token);
    if let Ok(hv) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().append(SET_COOKIE, hv);
    }
    resp
}

async fn serve_asset(ct: &'static str, body: &'static [u8]) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, ct)
        .header(CACHE_CONTROL, "no-cache")
        .body(Body::from(body))
        .unwrap()
}

async fn api_guide_img(axum::extract::Path(name): axum::extract::Path<String>) -> Response {
    let safe = name.replace("..", "").replace(['/', '\\'], "");
    let p = storage::exe_dir().join("assets").join("guide").join(&safe);
    let fallback = PathBuf::from("assets").join("guide").join(&safe);
    let target = if p.exists() { p } else { fallback };
    if let Ok(bytes) = fs::read(&target) {
        return Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "image/png")
            .body(Body::from(bytes))
            .unwrap();
    }
    (StatusCode::NOT_FOUND, "Not found").into_response()
}

async fn api_bootstrap(State(state): State<AppState>) -> impl IntoResponse {
    let settings = state.settings.lock().map(|s| s.clone()).unwrap_or_default();
    let logical = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let sys_info = SystemInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        cpu_brand: detect_cpu_brand(),
        logical_cores: logical,
        physical_cores: (logical / 2).max(2),
        total_ram_mb: detect_ram_mb(),
        portable: storage::is_portable(),
        data_dir: storage::data_dir().to_string_lossy().to_string(),
        exe_path: std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
        detected_winrar: storage::detect_external_winrar(),
        detected_7zip: storage::detect_external_7zip(),
        os_language: storage::detect_os_language(),
        formats_count: ALL_ASSOCIATED_EXTENSIONS.len(),
        extra: std::collections::HashMap::new(),
    };
    let mut s_pub = settings;
    // Strip DPAPI ciphertexts from browser payload
    for v in s_pub.password_vault.iter_mut() {
        v.secret_b64 = "***".to_string();
    }
    let (cpu_pct, ram_mb) = state.jobs.sample_sys();
    Json(json!({
        "token": state.token,
        "settings": s_pub,
        "system": sys_info,
        "all_extensions": ALL_ASSOCIATED_EXTENSIONS,
        "recommended_extensions": RECOMMENDED_EXTENSIONS,
        "format_catalog": format_catalog(),
        "telemetry": { "cpu_pct": cpu_pct, "ram_mb": ram_mb },
        "jobs": state.jobs.snapshot(),
        "drives": list_drives(),
        "update": state.last_update.lock().ok().and_then(|u| u.clone()),
    }))
}

fn detect_cpu_brand() -> String {
    let mut s = sysinfo::System::new();
    s.refresh_cpu_list(sysinfo::CpuRefreshKind::nothing());
    s.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_else(|| "x64 CPU".to_string())
}

fn detect_ram_mb() -> u64 {
    let mut s = sysinfo::System::new();
    s.refresh_memory();
    s.total_memory() / (1024 * 1024)
}

fn list_drives() -> Vec<String> {
    let mut out = Vec::new();
    #[cfg(target_os = "windows")]
    {
        for c in b'A'..=b'Z' {
            let root = format!("{}:\\", c as char);
            if Path::new(&root).exists() {
                out.push(root);
            }
        }
    }
    if out.is_empty() {
        out.push("/".to_string());
    }
    out
}

#[derive(Deserialize)]
struct FsQuery {
    #[serde(default)]
    path: String,
}

async fn api_fs_list(Query(q): Query<FsQuery>) -> impl IntoResponse {
    let dir = if q.path.trim().is_empty() {
        std::env::var("USERPROFILE").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("C:\\"))
    } else {
        PathBuf::from(&q.path)
    };
    let mut entries = Vec::new();
    if let Ok(rd) = fs::read_dir(&dir) {
        for item in rd.filter_map(|x| x.ok()) {
            let p = item.path();
            let meta = match item.metadata() {
                Ok(m) => m,
                Err(_) => continue,
            };
            let is_dir = meta.is_dir();
            let name = item.file_name().to_string_lossy().to_string();
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            let is_arch = !is_dir && detect_format(&p) != ArchiveFormat::Unknown;
            let modified = meta
                .modified()
                .ok()
                .map(|st| {
                    let dt: chrono::DateTime<chrono::Local> = st.into();
                    dt.format("%Y-%m-%d %H:%M").to_string()
                })
                .unwrap_or_default();
            entries.push(FsEntry {
                name,
                path: p.to_string_lossy().to_string(),
                is_dir,
                size: if is_dir { 0 } else { meta.len() },
                modified,
                ext,
                is_archive: is_arch,
            });
        }
    }
    entries.sort_by(|a, b| match (a.is_dir, b.is_dir) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()),
    });
    let parent = dir.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    Json(json!({
        "path": dir.to_string_lossy().to_string(),
        "parent": parent,
        "entries": entries,
    }))
}

#[derive(Deserialize)]
struct OpenArchiveReq {
    path: String,
    #[serde(default)]
    encoding: String,
    #[serde(default)]
    password: String,
}

async fn api_archive_open(State(state): State<AppState>, Json(req): Json<OpenArchiveReq>) -> impl IntoResponse {
    let p = PathBuf::from(&req.path);
    let enc = if req.encoding.is_empty() || req.encoding == "auto" { None } else { Some(req.encoding) };
    let pw = req.password.clone();
    let res = tokio::task::spawn_blocking(move || list_archive(&p, enc.as_deref(), &pw)).await;
    match res {
        Ok(Ok(info)) => {
            if let Ok(mut s) = state.settings.lock() {
                storage::push_recent(&mut s, Path::new(&info.path));
                let _ = storage::save_settings(&s);
            }
            (StatusCode::OK, Json(json!(info)))
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

#[derive(Deserialize)]
struct PreviewReq {
    archive_path: String,
    entry_path: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    encoding: String,
}

async fn api_archive_preview(Json(req): Json<PreviewReq>) -> impl IntoResponse {
    let p = PathBuf::from(&req.archive_path);
    let enc = if req.encoding.is_empty() || req.encoding == "auto" { None } else { Some(req.encoding) };
    let res = tokio::task::spawn_blocking(move || {
        preview_entry(&p, &req.entry_path, &req.password, enc.as_deref())
    })
    .await;
    match res {
        Ok(Ok(payload)) => (StatusCode::OK, Json(json!(payload))),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

async fn api_pack(State(state): State<AppState>, Json(opts): Json<PackOptions>) -> impl IntoResponse {
    if opts.separate_archives && opts.sources.len() > 1 {
        let mut ids = Vec::new();
        for src in &opts.sources {
            let p = Path::new(src);
            let stem = p.file_stem().and_then(|x| x.to_str()).unwrap_or("archive");
            let parent = p.parent().unwrap_or_else(|| Path::new("."));
            let ext = if opts.sfx { "exe" } else { opts.format.trim_start_matches('.') };
            let mut single = opts.clone();
            single.sources = vec![src.clone()];
            single.separate_archives = false;
            single.output_path = parent.join(format!("{stem}.{ext}")).to_string_lossy().to_string();
            ids.push(state.jobs.spawn_pack(single));
        }
        return Json(json!({ "job_ids": ids, "job_id": ids.first().cloned().unwrap_or_default() }));
    }
    let id = state.jobs.spawn_pack(opts);
    Json(json!({ "job_id": id }))
}

#[derive(Deserialize)]
struct CompareReq {
    path_a: String,
    path_b: String,
    #[serde(default)]
    password_a: String,
    #[serde(default)]
    password_b: String,
}

async fn api_archive_compare(Json(req): Json<CompareReq>) -> impl IntoResponse {
    match tokio::task::spawn_blocking(move || {
        compare_archives(Path::new(&req.path_a), Path::new(&req.path_b), &req.password_a, &req.password_b)
    }).await {
        Ok(Ok(rep)) => (StatusCode::OK, Json(json!(rep))),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

#[derive(Deserialize)]
struct PathPassReq {
    path: String,
    #[serde(default)]
    password: String,
}

async fn api_archive_analyze(Json(req): Json<PathPassReq>) -> impl IntoResponse {
    match tokio::task::spawn_blocking(move || analyze_archive(Path::new(&req.path), &req.password)).await {
        Ok(Ok(rep)) => (StatusCode::OK, Json(json!(rep))),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

async fn api_archive_scan(Json(req): Json<HashReq>) -> impl IntoResponse {
    match tokio::task::spawn_blocking(move || scan_archive_defender(Path::new(&req.path))).await {
        Ok(val) => (StatusCode::OK, Json(val)),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "status": "error", "details": e.to_string() }))),
    }
}

async fn api_archive_unlock_vault(State(state): State<AppState>, Json(req): Json<HashReq>) -> impl IntoResponse {
    let entries = state.settings.lock().map(|s| s.password_vault.clone()).unwrap_or_default();
    let p = PathBuf::from(&req.path);
    let res = tokio::task::spawn_blocking(move || {
        for v in entries {
            if let Some(pw) = storage::dpapi_unprotect(&v.secret_b64) {
                if let Ok(info) = list_archive(&p, None, &pw) {
                    return Ok((v.label, info));
                }
            }
        }
        Err(anyhow::anyhow!("No matching password found in vault"))
    }).await;
    match res {
        Ok(Ok((label, info))) => (StatusCode::OK, Json(json!({ "matched_label": label, "archive": info }))),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

#[derive(Deserialize)]
struct ArchiveSearchReq {
    path: String,
    #[serde(default)]
    query: String,
    #[serde(default)]
    case_sensitive: bool,
    #[serde(default)]
    search_content: bool,
    #[serde(default)]
    ext_filter: String,
    #[serde(default)]
    min_size: u64,
    #[serde(default)]
    max_size: u64,
    #[serde(default)]
    password: String,
    #[serde(default = "default_search_limit")]
    max_hits: usize,
}
fn default_search_limit() -> usize { 200 }

async fn api_archive_search(Json(req): Json<ArchiveSearchReq>) -> impl IntoResponse {
    let res = tokio::task::spawn_blocking(move || {
        search_archive_content(
            Path::new(&req.path),
            &req.query,
            req.case_sensitive,
            req.search_content,
            &req.ext_filter,
            req.min_size,
            req.max_size,
            &req.password,
            req.max_hits,
        )
    }).await;
    match res {
        Ok(Ok(rep)) => (StatusCode::OK, Json(json!(rep))),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

#[derive(Deserialize)]
struct BatchExtractReq {
    archives: Vec<String>,
    dest_dir: String,
    #[serde(default = "default_true")]
    smart_extract: bool,
    #[serde(default)]
    delete_after: bool,
    #[serde(default = "default_true")]
    auto_vault: bool,
    #[serde(default)]
    password: String,
    #[serde(default)]
    profile: ResourceProfile,
}

async fn api_batch_extract(State(state): State<AppState>, Json(req): Json<BatchExtractReq>) -> impl IntoResponse {
    let vault = if req.auto_vault && req.password.is_empty() {
        state.settings.lock().map(|s| s.password_vault.clone()).unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut ids = Vec::new();
    for arch in req.archives {
        let mut pw = req.password.clone();
        if pw.is_empty() && !vault.is_empty() {
            let p = PathBuf::from(&arch);
            if let Ok(info) = list_archive(&p, None, "") {
                if info.is_encrypted {
                    for v in &vault {
                        if let Some(cand) = storage::dpapi_unprotect(&v.secret_b64) {
                            if list_archive(&p, None, &cand).is_ok() {
                                pw = cand;
                                break;
                            }
                        }
                    }
                }
            }
        }
        let e_opts = ExtractOptions {
            archive_path: arch,
            dest_dir: req.dest_dir.clone(),
            smart_extract: req.smart_extract,
            selected_entries: Vec::new(),
            password: pw,
            encoding: "auto".to_string(),
            overwrite: true,
            profile: req.profile,
            custom_threads: 0,
            ram_limit_mb: 256,
            preserve_timestamps: true,
            delete_archive_after: req.delete_after,
        };
        ids.push(state.jobs.spawn_extract(e_opts));
    }
    Json(json!({ "started": ids.len(), "job_ids": ids }))
}

async fn api_telemetry(State(state): State<AppState>) -> impl IntoResponse {
    let (cpu_pct, ram_mb) = state.jobs.sample_sys();
    Json(json!({ "cpu_pct": cpu_pct, "ram_mb": ram_mb, "active_jobs": state.jobs.active_count() }))
}

async fn api_extract(State(state): State<AppState>, Json(opts): Json<ExtractOptions>) -> impl IntoResponse {
    let id = state.jobs.spawn_extract(opts);
    Json(json!({ "job_id": id }))
}

#[derive(Deserialize)]
struct TestReq {
    archive_path: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    profile: ResourceProfile,
}

async fn api_test(State(state): State<AppState>, Json(req): Json<TestReq>) -> impl IntoResponse {
    let id = state.jobs.spawn_test(req.archive_path, req.password, req.profile);
    Json(json!({ "job_id": id }))
}

#[derive(Deserialize)]
struct BatchConvertReq {
    archives: Vec<String>,
    output_dir: String,
    target_format: String,
    #[serde(default = "default_lvl")]
    level: u32,
    #[serde(default)]
    profile: ResourceProfile,
}
fn default_lvl() -> u32 { 3 }

async fn api_batch_convert(State(state): State<AppState>, Json(req): Json<BatchConvertReq>) -> impl IntoResponse {
    let mut ids = Vec::new();
    for arch in req.archives {
        let mgr = state.jobs.clone();
        let out_dir = PathBuf::from(&req.output_dir);
        let fmt = req.target_format.trim_start_matches('.').to_string();
        let lvl = req.level;
        let prof = req.profile;
        let arch_p = PathBuf::from(&arch);
        let stem = crate::engine::security::strip_archive_extensions(
            arch_p.file_name().and_then(|n| n.to_str()).unwrap_or("archive"),
        );
        let tmp_dir = std::env::temp_dir().join(format!("storm_conv_{}_{stem}", rand::random::<u32>()));
        let out_file = out_dir.join(format!("{stem}.{fmt}"));
        let e_opts = ExtractOptions {
            archive_path: arch.clone(),
            dest_dir: tmp_dir.to_string_lossy().to_string(),
            smart_extract: false,
            selected_entries: Vec::new(),
            password: String::new(),
            encoding: "auto".to_string(),
            overwrite: true,
            profile: prof,
            custom_threads: 0,
            ram_limit_mb: 256,
            preserve_timestamps: false,
            delete_archive_after: false,
        };
        let p_opts = PackOptions {
            sources: vec![tmp_dir.to_string_lossy().to_string()],
            output_path: out_file.to_string_lossy().to_string(),
            format: fmt,
            level: lvl,
            method: String::new(),
            profile: prof,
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
            base_dir: tmp_dir.to_string_lossy().to_string(),
            delete_sources_after: false,
            verify_after_pack: false,
            sfx: false,
            separate_archives: false,
        };
        let jid = format!("conv_{}", rand::random::<u32>());
        ids.push(jid);
        tokio::task::spawn_blocking(move || {
            let sink = Arc::new(crate::engine::zip_fast::NoopProgress);
            if crate::engine::codecs::extract_archive(&e_opts, sink).is_ok() {
                let _ = mgr.spawn_pack(p_opts);
            }
            let _ = fs::remove_dir_all(&tmp_dir);
        });
    }
    Json(json!({ "started": ids.len() }))
}

#[derive(Deserialize)]
struct EntryEditReq {
    archive_path: String,
    #[serde(default)]
    entries: Vec<String>,
    #[serde(default)]
    old_name: String,
    #[serde(default)]
    new_name: String,
    #[serde(default)]
    comment: String,
    #[serde(default = "default_lvl")]
    level: u32,
}

async fn api_zip_delete(Json(req): Json<EntryEditReq>) -> impl IntoResponse {
    match tokio::task::spawn_blocking(move || delete_zip_entries(Path::new(&req.archive_path), &req.entries)).await {
        Ok(Ok(n)) => (StatusCode::OK, Json(json!({ "removed": n }))),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

async fn api_zip_rename(Json(req): Json<EntryEditReq>) -> impl IntoResponse {
    match tokio::task::spawn_blocking(move || rename_zip_entry(Path::new(&req.archive_path), &req.old_name, &req.new_name)).await {
        Ok(Ok(())) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

async fn api_zip_comment(Json(req): Json<EntryEditReq>) -> impl IntoResponse {
    match tokio::task::spawn_blocking(move || set_zip_comment(Path::new(&req.archive_path), &req.comment)).await {
        Ok(Ok(())) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

async fn api_zip_add(Json(req): Json<EntryEditReq>) -> impl IntoResponse {
    match tokio::task::spawn_blocking(move || add_files_to_zip(Path::new(&req.archive_path), &req.entries, req.level)).await {
        Ok(Ok(n)) => (StatusCode::OK, Json(json!({ "added": n }))),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

#[derive(Deserialize)]
struct RepairReq {
    source_path: String,
    output_path: String,
}

async fn api_repair(Json(req): Json<RepairReq>) -> impl IntoResponse {
    match tokio::task::spawn_blocking(move || repair_zip(Path::new(&req.source_path), Path::new(&req.output_path))).await {
        Ok(Ok((rec, skip))) => (StatusCode::OK, Json(json!({ "recovered": rec, "skipped": skip }))),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

#[derive(Deserialize)]
struct SplitReq {
    path: String,
    #[serde(default)]
    volume_mb: u64,
    #[serde(default)]
    output_path: String,
}

async fn api_split(Json(req): Json<SplitReq>) -> impl IntoResponse {
    let bytes = req.volume_mb.max(1) * 1024 * 1024;
    match tokio::task::spawn_blocking(move || split_file_into_volumes(Path::new(&req.path), bytes)).await {
        Ok(Ok(n)) => (StatusCode::OK, Json(json!({ "volumes": n }))),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

async fn api_join(Json(req): Json<SplitReq>) -> impl IntoResponse {
    match tokio::task::spawn_blocking(move || join_split_volumes(Path::new(&req.path), Path::new(&req.output_path))).await {
        Ok(Ok(sz)) => (StatusCode::OK, Json(json!({ "bytes": sz }))),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

#[derive(Deserialize)]
struct HashReq {
    path: String,
}

async fn api_hash(Json(req): Json<HashReq>) -> impl IntoResponse {
    match tokio::task::spawn_blocking(move || compute_hashes(Path::new(&req.path))).await {
        Ok(Ok(rep)) => (StatusCode::OK, Json(json!(rep))),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

#[derive(Deserialize)]
struct BenchReq {
    #[serde(default = "default_true")]
    include_external: bool,
}
fn default_true() -> bool { true }

async fn api_bench(Json(req): Json<BenchReq>) -> impl IntoResponse {
    match tokio::task::spawn_blocking(move || run_live_benchmark(req.include_external)).await {
        Ok(Ok(rows)) => (StatusCode::OK, Json(json!({ "rows": rows }))),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

#[derive(Deserialize)]
struct JobCmdReq {
    #[serde(default)]
    id: String,
    action: String,
}

async fn api_job_control(State(state): State<AppState>, Json(req): Json<JobCmdReq>) -> impl IntoResponse {
    match req.action.as_str() {
        "pause" => state.jobs.pause_job(&req.id),
        "resume" => state.jobs.resume_job(&req.id),
        "cancel" => state.jobs.cancel_job(&req.id),
        "pause_all" => state.jobs.pause_all(),
        "resume_all" => state.jobs.resume_all(),
        "clear" => state.jobs.clear_finished(),
        _ => {}
    }
    Json(json!({ "jobs": state.jobs.snapshot() }))
}

async fn api_settings_save(State(state): State<AppState>, Json(patch): Json<Value>) -> impl IntoResponse {
    let updated = if let Ok(mut s) = state.settings.lock() {
        if let Some(v) = patch.get("theme").and_then(|x| x.as_str()) { s.theme = v.to_string(); }
        if let Some(v) = patch.get("accent").and_then(|x| x.as_str()) { s.accent = v.to_string(); }
        if let Some(v) = patch.get("font").and_then(|x| x.as_str()) { s.font = v.to_string(); }
        if let Some(v) = patch.get("language").and_then(|x| x.as_str()) { s.language = v.to_string(); }
        if let Some(v) = patch.get("ui_scale").and_then(|x| x.as_f64()) { s.ui_scale = v.clamp(0.75, 2.0); }
        if let Some(v) = patch.get("close_to_tray").and_then(|x| x.as_bool()) { s.close_to_tray = v; }
        if let Some(v) = patch.get("default_format").and_then(|x| x.as_str()) { s.default_format = v.to_string(); }
        if let Some(v) = patch.get("default_level").and_then(|x| x.as_u64()) { s.default_level = v as u32; }
        if let Some(v) = patch.get("resource_profile").and_then(|x| serde_json::from_value(x.clone()).ok()) {
            s.resource_profile = v;
        }
        if let Some(v) = patch.get("custom_threads").and_then(|x| x.as_u64()) { s.custom_threads = v as usize; }
        if let Some(v) = patch.get("ram_limit_mb").and_then(|x| x.as_u64()) { s.ram_limit_mb = v as usize; }
        if let Some(v) = patch.get("smart_auto_store").and_then(|x| x.as_bool()) { s.smart_auto_store = v; }
        if let Some(v) = patch.get("smart_extract").and_then(|x| x.as_bool()) { s.smart_extract = v; }
        if let Some(v) = patch.get("max_concurrent_jobs").and_then(|x| x.as_u64()) {
            s.max_concurrent_jobs = (v as usize).clamp(1, 8);
            state.jobs.set_max_concurrent(s.max_concurrent_jobs);
        }
        if let Some(v) = patch.get("sidebar_collapsed").and_then(|x| x.as_bool()) { s.sidebar_collapsed = v; }
        if let Some(v) = patch.get("post_queue_action").and_then(|x| x.as_str()) { s.post_queue_action = v.to_string(); }
        if let Some(v) = patch.get("aes256_default").and_then(|x| x.as_bool()) { s.aes256_default = v; }
        if let Some(v) = patch.get("verify_after_pack").and_then(|x| x.as_bool()) { s.verify_after_pack = v; }
        if let Some(v) = patch.get("settings_modal_w").and_then(|x| x.as_u64()) { s.settings_modal_w = (v as u32).clamp(720, 1800); }
        if let Some(v) = patch.get("settings_modal_h").and_then(|x| x.as_u64()) { s.settings_modal_h = (v as u32).clamp(500, 1200); }
        if let Some(v) = patch.get("skipped_version").and_then(|x| x.as_str()) { s.skipped_version = v.to_string(); }
        if let Some(v) = patch.get("last_dir").and_then(|x| x.as_str()) { s.last_dir = v.to_string(); }
        let _ = storage::save_settings(&s);
        emit_host(&state, UserEvent::TrayThemeChanged(s.theme.clone(), s.accent.clone()));
        emit_host(&state, UserEvent::TrayLangChanged(storage::resolve_language(&s.language)));
        s.clone()
    } else {
        AppSettings::default()
    };
    Json(json!({ "ok": true, "theme": updated.theme, "accent": updated.accent, "language": updated.language }))
}

#[derive(Deserialize)]
struct ShellCtxReq {
    enabled: bool,
}

async fn api_shell_context(State(state): State<AppState>, Json(req): Json<ShellCtxReq>) -> impl IntoResponse {
    let lang = state.settings.lock().map(|s| storage::resolve_language(&s.language)).unwrap_or_else(|_| "en".to_string());
    match win_shell::set_context_menu(req.enabled, &lang) {
        Ok(()) => {
            if let Ok(mut s) = state.settings.lock() {
                s.context_menu_enabled = req.enabled;
                let _ = storage::save_settings(&s);
            }
            (StatusCode::OK, Json(json!({ "ok": true, "enabled": req.enabled })))
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
    }
}

#[derive(Deserialize)]
struct AssocReq {
    extensions: Vec<String>,
    #[serde(default)]
    clear: bool,
}

async fn api_shell_assoc(State(state): State<AppState>, Json(req): Json<AssocReq>) -> impl IntoResponse {
    if req.clear {
        let _ = win_shell::clear_file_associations(
            &ALL_ASSOCIATED_EXTENSIONS.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        );
        if let Ok(mut s) = state.settings.lock() {
            s.associated_extensions.clear();
            let _ = storage::save_settings(&s);
        }
        return (StatusCode::OK, Json(json!({ "ok": true, "count": 0 })));
    }
    match win_shell::apply_file_associations(&req.extensions) {
        Ok(cnt) => {
            if let Ok(mut s) = state.settings.lock() {
                s.associated_extensions = req.extensions;
                let _ = storage::save_settings(&s);
            }
            (StatusCode::OK, Json(json!({ "ok": true, "count": cnt })))
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
    }
}

#[derive(Deserialize)]
struct VaultAddReq {
    label: String,
    password: String,
}

async fn api_vault_add(State(state): State<AppState>, Json(req): Json<VaultAddReq>) -> impl IntoResponse {
    let Some(cipher) = storage::dpapi_protect(&req.password) else {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "DPAPI encryption failed" })));
    };
    let entry = VaultEntry {
        id: format!("pw_{}", rand::random::<u32>()),
        label: req.label,
        secret_b64: cipher,
        created_at: chrono::Utc::now().to_rfc3339(),
    };
    let list = if let Ok(mut s) = state.settings.lock() {
        s.password_vault.push(entry);
        let _ = storage::save_settings(&s);
        s.password_vault.iter().map(|v| json!({ "id": v.id, "label": v.label, "created_at": v.created_at })).collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    (StatusCode::OK, Json(json!({ "vault": list })))
}

#[derive(Deserialize)]
struct VaultIdReq {
    id: String,
}

async fn api_vault_delete(State(state): State<AppState>, Json(req): Json<VaultIdReq>) -> impl IntoResponse {
    let list = if let Ok(mut s) = state.settings.lock() {
        s.password_vault.retain(|v| v.id != req.id);
        let _ = storage::save_settings(&s);
        s.password_vault.iter().map(|v| json!({ "id": v.id, "label": v.label, "created_at": v.created_at })).collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    Json(json!({ "vault": list }))
}

async fn api_update_check(State(state): State<AppState>) -> impl IntoResponse {
    let info = updater::check_for_updates(&state.http_client).await;
    if let Ok(mut g) = state.last_update.lock() {
        *g = Some(info.clone());
    }
    Json(info)
}

#[derive(Deserialize)]
struct UpdateInstallReq {
    url: String,
    asset_name: String,
    #[serde(default)]
    notes: String,
}

async fn api_update_install(State(state): State<AppState>, Json(req): Json<UpdateInstallReq>) -> impl IntoResponse {
    let exp = updater::extract_expected_sha256(&req.notes, &req.asset_name);
    match updater::download_and_verify_installer(&state.http_client, &req.url, &req.asset_name, exp).await {
        Ok(path) => {
            emit_host(&state, UserEvent::LaunchUpdate(path.to_string_lossy().to_string()));
            (StatusCode::OK, Json(json!({ "ok": true, "path": path.to_string_lossy().to_string() })))
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
    }
}

#[derive(Deserialize)]
struct WinActionReq {
    action: String,
    #[serde(default)]
    arg: String,
    #[serde(default)]
    arg2: String,
}

async fn api_window_action(State(state): State<AppState>, Json(req): Json<WinActionReq>) -> impl IntoResponse {
    match req.action.as_str() {
        "minimize" => emit_host(&state, UserEvent::MinimizeWindow),
        "maximize" => emit_host(&state, UserEvent::ToggleMaximize),
        "close" => {
            let to_tray = state.settings.lock().map(|s| s.close_to_tray).unwrap_or(true);
            if to_tray {
                emit_host(&state, UserEvent::HideToTray);
            } else {
                emit_host(&state, UserEvent::ExitApp);
            }
        }
        "exit" => emit_host(&state, UserEvent::ExitApp),
        "drag" => emit_host(&state, UserEvent::DragWindow),
        "resize" => emit_host(&state, UserEvent::DragResizeWindow(req.arg)),
        "pick_archive" => emit_host(&state, UserEvent::PickArchive),
        "pick_files" => emit_host(&state, UserEvent::PickFilesToPack),
        "pick_folder" => emit_host(&state, UserEvent::PickFolderToPack),
        "pick_extract_dir" => emit_host(&state, UserEvent::PickExtractDir(req.arg)),
        "pick_output" => emit_host(&state, UserEvent::PickOutputArchive(req.arg, req.arg2)),
        "pick_add_to_archive" => emit_host(&state, UserEvent::PickFilesToAddToArchive(req.arg)),
        "pick_file_for" => emit_host(&state, UserEvent::PickFileForInput(req.arg)),
        "show_explorer" => emit_host(&state, UserEvent::ShowInExplorer(req.arg)),
        "open_url" => {
            if req.arg.starts_with("https://") {
                let _ = open::that(&req.arg);
            }
        }
        _ => {}
    }
    Json(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct CliHandoffReq {
    action: String,
    #[serde(default)]
    paths: Vec<String>,
}

async fn api_cli_action(State(state): State<AppState>, Json(req): Json<CliHandoffReq>) -> impl IntoResponse {
    emit_host(&state, UserEvent::CliAction(req.action, req.paths));
    Json(json!({ "ok": true }))
}

async fn api_events(State(state): State<AppState>) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let rx = state.events_tx.subscribe();
    let stream = tokio_stream_from_rx(rx).map(|msg| Ok(Event::default().data(msg)));
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)).text("ping"))
}

fn tokio_stream_from_rx(rx: broadcast::Receiver<String>) -> impl futures_util::Stream<Item = String> {
    futures_util::stream::unfold(rx, |mut r| async move {
        loop {
            match r.recv().await {
                Ok(msg) => return Some((msg, r)),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    })
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/", get(serve_index))
        .route("/ui/styles.css", get(|| serve_asset("text/css; charset=utf-8", UI_STYLES_CSS.as_bytes())))
        .route("/ui/i18n.js", get(|| serve_asset("application/javascript; charset=utf-8", UI_I18N_JS.as_bytes())))
        .route("/ui/charts.js", get(|| serve_asset("application/javascript; charset=utf-8", UI_CHARTS_JS.as_bytes())))
        .route("/ui/guide.js", get(|| serve_asset("application/javascript; charset=utf-8", UI_GUIDE_JS.as_bytes())))
        .route("/ui/app.js", get(|| serve_asset("application/javascript; charset=utf-8", UI_APP_JS.as_bytes())))
        .route("/icon.png", get(|| serve_asset("image/png", ICON_PNG_BYTES)))
        .route("/assets/guide/{name}", get(api_guide_img))
        .route("/api/bootstrap", get(api_bootstrap))
        .route("/api/fs/list", get(api_fs_list))
        .route("/api/archive/open", post(api_archive_open))
        .route("/api/archive/preview", post(api_archive_preview))
        .route("/api/archive/delete", post(api_zip_delete))
        .route("/api/archive/rename", post(api_zip_rename))
        .route("/api/archive/comment", post(api_zip_comment))
        .route("/api/archive/add", post(api_zip_add))
        .route("/api/archive/compare", post(api_archive_compare))
        .route("/api/archive/analyze", post(api_archive_analyze))
        .route("/api/archive/scan", post(api_archive_scan))
        .route("/api/archive/unlock-vault", post(api_archive_unlock_vault))
        .route("/api/archive/search", post(api_archive_search))
        .route("/api/telemetry", get(api_telemetry))
        .route("/api/pack", post(api_pack))
        .route("/api/extract", post(api_extract))
        .route("/api/test", post(api_test))
        .route("/api/batch/convert", post(api_batch_convert))
        .route("/api/batch/extract", post(api_batch_extract))
        .route("/api/repair", post(api_repair))
        .route("/api/split", post(api_split))
        .route("/api/join", post(api_join))
        .route("/api/hash", post(api_hash))
        .route("/api/bench", post(api_bench))
        .route("/api/jobs/control", post(api_job_control))
        .route("/api/settings/save", post(api_settings_save))
        .route("/api/shell/context", post(api_shell_context))
        .route("/api/shell/assoc", post(api_shell_assoc))
        .route("/api/vault/add", post(api_vault_add))
        .route("/api/vault/delete", post(api_vault_delete))
        .route("/api/update/check", post(api_update_check))
        .route("/api/update/install", post(api_update_install))
        .route("/api/window", post(api_window_action))
        .route("/api/cli-action", post(api_cli_action))
        .route("/api/events", get(api_events))
        .layer(middleware::from_fn_with_state(state.clone(), auth_mw))
        .with_state(state)
}

pub async fn start_server(state: AppState, bind_port: u16) -> anyhow::Result<SocketAddr> {
    let app = build_router(state);
    let addr = SocketAddr::from(([127, 0, 0, 1], bind_port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let local = listener.local_addr()?;
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok(local)
}
